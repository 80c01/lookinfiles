//! Language Server Protocol messages (code/lsp_protocol.rs): framing,
//! JSON writing, parameters, incoming messages and positions; the results
//! are parsed in lsp_protocol_parse.rs. Structures that C reads are
//! repr(C) mirrors allocated with g_malloc0 (C callers and other modules
//! fill and free them too).

use crate::formats::json_view::{self as jv, JsonValue};
use crate::glib::{self, c_i64_of, cstr, strdup, Gboolean, GString};
use std::ffi::{c_char, c_int, c_void, CStr};
use std::ptr::{null, null_mut};

/// LspSeverity
pub const LSP_SEVERITY_ERROR: c_int = 1;
pub const LSP_SEVERITY_WARNING: c_int = 2;
pub const LSP_SEVERITY_INFO: c_int = 3;

#[path = "lsp_protocol_parse.rs"]
mod parse;
pub use parse::*;
use crate::code::code_symbol::code_lang_from_name;

extern "C" {
    fn g_filename_from_uri(uri: *const c_char, hostname: *mut *mut c_char, error: *mut *mut c_void) -> *mut c_char;
    fn g_path_get_basename(file_name: *const c_char) -> *mut c_char;
    fn g_utf8_get_char_validated(p: *const c_char, max_len: isize) -> u32;
}

/// The bytes of s (empty for NULL)
unsafe fn bytes<'a>(s: *const c_char) -> &'a [u8] {
    cstr(s).unwrap_or_default()
}

/// A Rust byte string as a GLib-allocated C string
fn gstr(v: &[u8]) -> *mut c_char {
    strdup(v)
}

// --- Framing ---

/// body with its Content-Length header
pub fn lsp_frame_bytes(body: &[u8]) -> Vec<u8> {
    let mut msg = format!("Content-Length: {}\r\n\r\n", body.len()).into_bytes();
    msg.extend_from_slice(body);
    msg
}

/// # Safety
/// `body` is a C string, `out_len` NULL or writable.
pub unsafe extern "C" fn lsp_frame(body: *const c_char, out_len: *mut usize) -> *mut c_char {
    let msg = lsp_frame_bytes(bytes(body));
    if !out_len.is_null() {
        *out_len = msg.len();
    }
    gstr(&msg)
}

/// LspReader (opaque to C)
pub struct LspReader {
    buf: Vec<u8>,
}

pub extern "C" fn lsp_reader_new() -> *mut LspReader {
    Box::into_raw(Box::new(LspReader::new()))
}

/// # Safety
/// `reader` is NULL or a reader, not used afterwards.
pub unsafe extern "C" fn lsp_reader_free(reader: *mut LspReader) {
    if !reader.is_null() {
        drop(Box::from_raw(reader));
    }
}

/// # Safety
/// `reader` is a reader, `data` len readable bytes.
pub unsafe extern "C" fn lsp_reader_feed(reader: *mut LspReader, data: *const c_char, len: usize) {
    let len = len as u32 as usize; // (guint)len
    if len > 0 {
        (*reader).buf.extend_from_slice(std::slice::from_raw_parts(data.cast::<u8>(), len));
    }
}

/// The bytes of s up to its first NUL (g_strndup's copy)
fn until_nul(s: &[u8]) -> &[u8] {
    &s[..s.iter().position(|&c| c == 0).unwrap_or(s.len())]
}

impl LspReader {
    pub fn new() -> LspReader {
        LspReader { buf: Vec::new() }
    }

    /// Bytes read from the other side
    pub fn feed(&mut self, data: &[u8]) {
        self.buf.extend_from_slice(data);
    }

    /// The body of the next whole message (up to a NUL), and its length as
    /// its header says; None until one is whole
    pub fn next_message(&mut self) -> Option<(Vec<u8>, usize)> {
        let buf = &mut self.buf;
        loop {
            let end = buf.windows(4).position(|w| w == b"\r\n\r\n")?;
            let header_len = end + 4;
            let mut body_len: i64 = -1;
            for line in split_crlf(until_nul(&buf[..end])) {
                if line.len() >= 15 && line[..15].eq_ignore_ascii_case(b"Content-Length:") {
                    body_len = ascii_strtoll(&line[15..]);
                }
            }
            if body_len < 0 {
                // Broken header: drop it and look for the next message
                buf.drain(..header_len);
                continue;
            }
            let body_len = body_len as usize;
            if buf.len() < header_len.saturating_add(body_len) {
                return None;
            }
            let body = until_nul(&buf[header_len..header_len + body_len]).to_vec();
            buf.drain(..header_len + body_len);
            return Some((body, body_len));
        }
    }
}

impl Default for LspReader {
    fn default() -> Self {
        LspReader::new()
    }
}

/// g_ascii_strtoll(s, NULL, 10): leading blanks, a sign, digits (clamped)
fn ascii_strtoll(s: &[u8]) -> i64 {
    let mut i = s.iter().take_while(|&&c| glib::c_isspace(c)).count();
    let neg = match s.get(i) {
        Some(b'-') => {
            i += 1;
            true
        }
        Some(b'+') => {
            i += 1;
            false
        }
        _ => false,
    };
    let mut v: i128 = 0;
    for &c in s[i..].iter().take_while(|c| c.is_ascii_digit()) {
        v = (v * 10 + (c - b'0') as i128).min(i64::MAX as i128 + 1);
    }
    let v = if neg { -v } else { v };
    v.clamp(i64::MIN as i128, i64::MAX as i128) as i64
}

/// # Safety
/// `reader` is a reader, `len` NULL or writable.
pub unsafe extern "C" fn lsp_reader_next(reader: *mut LspReader, len: *mut usize) -> *mut c_char {
    let Some((body, body_len)) = (*reader).next_message() else { return null_mut() };
    if !len.is_null() {
        *len = body_len;
    }
    gstr(&body)
}

/// g_strsplit(s, "\r\n", -1)
fn split_crlf(s: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut i = 0;
    while i + 1 < s.len() {
        if s[i] == b'\r' && s[i + 1] == b'\n' {
            out.push(&s[start..i]);
            i += 2;
            start = i;
        } else {
            i += 1;
        }
    }
    out.push(&s[start..]);
    out
}

// --- JSON writing ---

/// s as a JSON string literal (quotes included)
pub(crate) fn json_string(out: &mut Vec<u8>, s: &[u8]) {
    out.push(b'"');
    for &c in s {
        match c {
            b'"' => out.extend_from_slice(b"\\\""),
            b'\\' => out.extend_from_slice(b"\\\\"),
            b'\n' => out.extend_from_slice(b"\\n"),
            b'\r' => out.extend_from_slice(b"\\r"),
            b'\t' => out.extend_from_slice(b"\\t"),
            8 => out.extend_from_slice(b"\\b"),
            12 => out.extend_from_slice(b"\\f"),
            c if c < 0x20 => out.extend_from_slice(format!("\\u{c:04x}").as_bytes()),
            c => out.push(c),
        }
    }
    out.push(b'"');
}

/// # Safety
/// `out` is a GString, `s` NULL or a C string.
pub unsafe extern "C" fn lsp_json_append_string(out: *mut GString, s: *const c_char) {
    let mut v = Vec::new();
    json_string(&mut v, bytes(s));
    glib::g_string_append_len(out, v.as_ptr().cast(), v.len() as isize);
}

/// # Safety
/// `path` is a C string.
pub unsafe extern "C" fn lsp_path_to_uri(path: *const c_char) -> *mut c_char {
    glib::g_filename_to_uri(path, null(), null_mut())
}

/// # Safety
/// `uri` is NULL or a C string.
pub unsafe extern "C" fn lsp_uri_to_path(uri: *const c_char) -> *mut c_char {
    if uri.is_null() || !bytes(uri).starts_with(b"file:") {
        return null_mut();
    }
    g_filename_from_uri(uri, null_mut(), null_mut())
}

/// The file URI of path as bytes ("" when it has none)
unsafe fn uri_of(path: *const c_char) -> Vec<u8> {
    glib::take(lsp_path_to_uri(path)).unwrap_or_default()
}

/// # Safety
/// `path` is NULL or a C string.
pub unsafe extern "C" fn lsp_language_id(path: *const c_char) -> *const c_char {
    if let Some(p) = cstr(path) {
        if let Some(d) = p.iter().rposition(|&c| c == b'.') {
            let dot = &p[d..];
            if dot == b".ts" || dot == b".mts" || dot == b".cts" {
                return c"typescript".as_ptr();
            }
            if dot == b".tsx" {
                return c"typescriptreact".as_ptr();
            }
            if dot == b".jsx" {
                return c"javascriptreact".as_ptr();
            }
            if dot.eq_ignore_ascii_case(b".bib") {
                return c"bibtex".as_ptr();
            }
        }
    }
    const IDS: [&CStr; 27] = [
        c"plaintext", c"c", c"cpp", c"java", c"csharp", c"python", c"shellscript", c"javascript", c"go", c"rust", c"lua",
        c"ruby", c"makefile", c"objective-c", c"php", c"perl", c"kotlin", c"swift", c"scala", c"dart", c"haskell",
        c"elixir", c"erlang", c"julia", c"r", c"tcl", c"latex",
    ];
    IDS.get(code_lang_from_name(crate::glib::cstr(path).unwrap_or_default()) as usize).unwrap_or(&c"plaintext").as_ptr()
}

/// # Safety
/// `method` is NULL or a C string, `params_json` NULL or a C string.
pub unsafe extern "C" fn lsp_request(id: i64, method: *const c_char, params_json: *const c_char) -> *mut c_char {
    let mut s = format!("{{\"jsonrpc\":\"2.0\",\"id\":{id},\"method\":").into_bytes();
    json_string(&mut s, bytes(method));
    params(&mut s, params_json);
    gstr(&s)
}

/// ,"params":<params or null>}
unsafe fn params(s: &mut Vec<u8>, params_json: *const c_char) {
    s.extend_from_slice(b",\"params\":");
    s.extend_from_slice(cstr(params_json).unwrap_or(b"null"));
    s.push(b'}');
}

/// # Safety
/// `method` is NULL or a C string, `params_json` NULL or a C string.
pub unsafe extern "C" fn lsp_notification(method: *const c_char, params_json: *const c_char) -> *mut c_char {
    let mut s = b"{\"jsonrpc\":\"2.0\",\"method\":".to_vec();
    json_string(&mut s, bytes(method));
    params(&mut s, params_json);
    gstr(&s)
}

/// # Safety
/// `id_json` is a C string (NULL prints "(null)" as printf does),
/// `result_json` NULL or a C string.
pub unsafe extern "C" fn lsp_reply(id_json: *const c_char, result_json: *const c_char) -> *mut c_char {
    let mut s = b"{\"jsonrpc\":\"2.0\",\"id\":".to_vec();
    s.extend_from_slice(cstr(id_json).unwrap_or(b"(null)"));
    s.extend_from_slice(b",\"result\":");
    s.extend_from_slice(cstr(result_json).unwrap_or(b"null"));
    s.push(b'}');
    gstr(&s)
}

/// path's URI as a JSON string
unsafe fn append_uri(s: &mut Vec<u8>, path: *const c_char) {
    json_string(s, &uri_of(path));
}

/// Replace in text each from that ends there or goes on with a path ('/',
/// a closing quote, an escape) by to. The search stops at a NUL, as
/// g_strstr_len() does.
fn replace_prefix(text: &mut Vec<u8>, from: &[u8], to: &[u8]) {
    let fl = from.len();
    if fl == 0 {
        return;
    }
    let mut at = 0;
    while at + fl <= text.len() {
        let hay = &text[at..];
        let limit = hay.iter().position(|&c| c == 0).unwrap_or(hay.len());
        let Some(rel) = (0..limit).find(|&i| hay[i..].starts_with(from)) else { break };
        let pos = at + rel;
        let next = text.get(pos + fl).copied().unwrap_or(0);
        if next == b'/' || next == b'"' || next == b'\\' || next == 0 {
            text.splice(pos..pos + fl, to.iter().copied());
            at = pos + to.len();
        } else {
            at = pos + 1;
        }
    }
}

/// # Safety
/// `text` has len readable bytes, `from` and `to` NULL or C strings,
/// `out_len` NULL or writable.
pub unsafe extern "C" fn lsp_map_paths(text: *const c_char, len: usize, from: *const c_char, to: *const c_char, out_len: *mut usize) -> *mut c_char {
    let mut s = if len == 0 || text.is_null() { Vec::new() } else { std::slice::from_raw_parts(text.cast::<u8>(), len).to_vec() };
    if !from.is_null() && !to.is_null() {
        // The URIs first (percent-encoded), then the plain paths ("rootPath")
        let from_uri = glib::take(lsp_path_to_uri(from));
        let to_uri = glib::take(lsp_path_to_uri(to));
        if let (Some(f), Some(t)) = (&from_uri, &to_uri) {
            replace_prefix(&mut s, f, t);
        }
        replace_prefix(&mut s, bytes(from), bytes(to));
    }
    if !out_len.is_null() {
        *out_len = s.len();
    }
    let p = glib::g_malloc0(s.len() + 1).cast::<u8>();
    std::ptr::copy_nonoverlapping(s.as_ptr(), p, s.len());
    p.cast()
}

const INITIALIZE_CAPABILITIES: &[u8] = b"}],\"capabilities\":{\
\"general\":{\"positionEncodings\":[\"utf-8\",\"utf-16\"]},\
\"textDocument\":{\
\"synchronization\":{\"didSave\":false,\"dynamicRegistration\":false},\
\"hover\":{\"contentFormat\":[\"markdown\",\"plaintext\"]},\
\"signatureHelp\":{\"signatureInformation\":{\"documentationFormat\":[\"markdown\",\"plaintext\"],\
\"parameterInformation\":{\"labelOffsetSupport\":true},\"activeParameterSupport\":true}},\
\"definition\":{\"linkSupport\":true},\"declaration\":{\"linkSupport\":true},\
\"implementation\":{\"linkSupport\":true},\"typeDefinition\":{\"linkSupport\":true},\
\"documentHighlight\":{},\"selectionRange\":{},\
\"references\":{},\
\"documentSymbol\":{\"hierarchicalDocumentSymbolSupport\":true},\
\"completion\":{\"completionItem\":{\"snippetSupport\":false,\
\"documentationFormat\":[\"markdown\",\"plaintext\"]}},\
\"rename\":{\"prepareSupport\":true},\
\"formatting\":{},\"rangeFormatting\":{},\
\"foldingRange\":{\"lineFoldingOnly\":true,\
\"foldingRangeKind\":{\"valueSet\":[\"comment\",\"imports\",\"region\"]}},\
\"codeAction\":{\"codeActionLiteralSupport\":{\"codeActionKind\":{\"valueSet\":[\"\",\"quickfix\",\
\"refactor\",\"refactor.extract\",\"refactor.inline\",\"refactor.rewrite\",\"source\",\
\"source.organizeImports\",\"source.fixAll\"]}},\"isPreferredSupport\":true,\
\"disabledSupport\":true,\"dataSupport\":true,\"resolveSupport\":{\"properties\":[\"edit\"]}},\
\"publishDiagnostics\":{\"relatedInformation\":true}},\
\"workspace\":{\"symbol\":{},\"workspaceEdit\":{\"documentChanges\":true},\
\"applyEdit\":true,\"executeCommand\":{},\
\"workspaceFolders\":true,\"configuration\":true,\
\"didChangeConfiguration\":{\"dynamicRegistration\":false}},\
\"window\":{\"workDoneProgress\":false}}}";

/// # Safety
/// `root_path` is a C string.
pub unsafe extern "C" fn lsp_params_initialize(pid: c_int, root_path: *const c_char) -> *mut c_char {
    // No pid (0): a server on another machine, where it means nothing
    let mut s = if pid > 0 { format!("{{\"processId\":{pid},").into_bytes() } else { b"{\"processId\":null,".to_vec() };
    s.extend_from_slice(b"\"clientInfo\":{\"name\":\"LookinFiles\"},\"rootPath\":");
    json_string(&mut s, bytes(root_path));
    s.extend_from_slice(b",\"rootUri\":");
    append_uri(&mut s, root_path);
    s.extend_from_slice(b",\"workspaceFolders\":[{\"uri\":");
    append_uri(&mut s, root_path);
    let base = glib::take(g_path_get_basename(root_path)).unwrap_or_default();
    s.extend_from_slice(b",\"name\":");
    json_string(&mut s, &base);
    s.extend_from_slice(INITIALIZE_CAPABILITIES);
    gstr(&s)
}

/// {"textDocument":{"uri":<uri>
unsafe fn document(path: *const c_char) -> Vec<u8> {
    let mut s = b"{\"textDocument\":{\"uri\":".to_vec();
    append_uri(&mut s, path);
    s
}

/// # Safety
/// `path` is a C string, `language_id` and `text` NULL or C strings.
pub unsafe extern "C" fn lsp_params_did_open(path: *const c_char, language_id: *const c_char, version: c_int, text: *const c_char) -> *mut c_char {
    let mut s = document(path);
    s.extend_from_slice(b",\"languageId\":");
    json_string(&mut s, bytes(language_id));
    s.extend_from_slice(format!(",\"version\":{version},\"text\":").as_bytes());
    json_string(&mut s, bytes(text));
    s.extend_from_slice(b"}}");
    gstr(&s)
}

/// # Safety
/// `path` is a C string, `text` NULL or a C string.
pub unsafe extern "C" fn lsp_params_did_change(path: *const c_char, version: c_int, text: *const c_char) -> *mut c_char {
    let mut s = document(path);
    s.extend_from_slice(format!(",\"version\":{version}}},\"contentChanges\":[{{\"text\":").as_bytes());
    json_string(&mut s, bytes(text));
    s.extend_from_slice(b"}]}");
    gstr(&s)
}

/// # Safety
/// `path` is a C string.
pub unsafe extern "C" fn lsp_params_document(path: *const c_char) -> *mut c_char {
    let mut s = document(path);
    s.extend_from_slice(b"}}");
    gstr(&s)
}

/// # Safety
/// `path` is a C string.
pub unsafe extern "C" fn lsp_params_did_close(path: *const c_char) -> *mut c_char {
    lsp_params_document(path)
}

/// {"textDocument":{"uri":...},"position":{"line":L,"character":C}
unsafe fn position(path: *const c_char, line: c_int, column: c_int) -> Vec<u8> {
    let mut s = document(path);
    s.extend_from_slice(format!("}},\"position\":{{\"line\":{line},\"character\":{column}}}").as_bytes());
    s
}

/// # Safety
/// `path` is a C string.
pub unsafe extern "C" fn lsp_params_position(path: *const c_char, line: c_int, column: c_int, include_declaration: c_int) -> *mut c_char {
    let mut s = position(path, line, column);
    if include_declaration >= 0 {
        let v = if include_declaration != 0 { "true" } else { "false" };
        s.extend_from_slice(format!(",\"context\":{{\"includeDeclaration\":{v}}}").as_bytes());
    }
    s.push(b'}');
    gstr(&s)
}

/// # Safety
/// `path` is a C string, `trigger_char` NULL or a C string.
pub unsafe extern "C" fn lsp_params_completion(path: *const c_char, line: c_int, column: c_int, trigger_char: *const c_char) -> *mut c_char {
    let mut s = position(path, line, column);
    match cstr(trigger_char).filter(|t| !t.is_empty()) {
        Some(t) => {
            s.extend_from_slice(b",\"context\":{\"triggerKind\":2,\"triggerCharacter\":");
            json_string(&mut s, t);
            s.push(b'}');
        }
        None => s.extend_from_slice(b",\"context\":{\"triggerKind\":1}"),
    }
    s.push(b'}');
    gstr(&s)
}

/// # Safety
/// `path` is a C string, `new_name` NULL or a C string.
pub unsafe extern "C" fn lsp_params_rename(path: *const c_char, line: c_int, column: c_int, new_name: *const c_char) -> *mut c_char {
    let mut s = position(path, line, column);
    s.extend_from_slice(b",\"newName\":");
    json_string(&mut s, bytes(new_name));
    s.push(b'}');
    gstr(&s)
}

/// # Safety
/// `query` is NULL or a C string.
pub unsafe extern "C" fn lsp_params_workspace_symbol(query: *const c_char) -> *mut c_char {
    let mut s = b"{\"query\":".to_vec();
    json_string(&mut s, bytes(query));
    s.push(b'}');
    gstr(&s)
}

pub extern "C" fn lsp_params_cancel(id: i64) -> *mut c_char {
    gstr(format!("{{\"id\":{id}}}").as_bytes())
}

// --- Incoming messages ---

/// LspMessage
#[repr(C)]
pub struct LspMessage {
    pub body: *mut c_char,
    pub root: *mut JsonValue,
    pub method: *mut c_char,
    pub id: i64,
    pub id_json: *mut c_char,
    pub result: *const JsonValue,
    pub error: *const JsonValue,
    pub params: *const JsonValue,
}

/// A member of obj as a string (NULL for objects, arrays and null)
pub(crate) fn dup_member(obj: Option<&JsonValue>, key: &CStr) -> *mut c_char {
    let Some(v) = obj.and_then(|o| o.get(key.to_bytes())) else { return null_mut() };
    let t = v.kind();
    if t == jv::OBJECT || t == jv::ARRAY {
        return null_mut();
    }
    match v.string() {
        Some(s) if t == jv::KEYWORD && glib::until_nul(&s) == b"null" => null_mut(),
        Some(s) => glib::strdup(&s),
        None => null_mut(),
    }
}

/// # Safety
/// `body` is a GLib-allocated string of len bytes (taken).
pub unsafe extern "C" fn lsp_message_parse(body: *mut c_char, len: usize) -> *mut LspMessage {
    let text: &[u8] = if body.is_null() || len == 0 { &[] } else { std::slice::from_raw_parts(body.cast(), len) };
    let Some(root_box) = JsonValue::parse(text).ok().filter(|r| r.kind() == jv::OBJECT) else {
        glib::g_free(body.cast());
        return null_mut();
    };
    let m = glib::g_malloc0(std::mem::size_of::<LspMessage>()).cast::<LspMessage>();
    (*m).body = body;
    (*m).root = Box::into_raw(root_box);
    let root = (*m).root.as_ref();
    (*m).method = dup_member(root, c"method");
    (*m).id = -1;
    let id = root.and_then(|r| r.get(b"id"));
    if let Some(id) = id.filter(|id| id.kind() != jv::KEYWORD) {
        let raw = id.string().map_or(null_mut(), |s| glib::strdup(&s));
        if !(*m).method.is_null() {
            if id.kind() == jv::STRING {
                let mut s = Vec::new();
                json_string(&mut s, bytes(raw));
                (*m).id_json = gstr(&s);
            } else {
                (*m).id_json = cstr(raw).map_or(null_mut(), gstr); // g_strdup(NULL) for objects and arrays
            }
        } else if id.kind() == jv::NUMBER {
            (*m).id = c_i64_of(id.number());
        }
        glib::g_free(raw.cast());
    }
    let get = |key: &[u8]| root.and_then(|r| r.get(key)).map_or(std::ptr::null(), |v| v as *const JsonValue);
    (*m).result = get(b"result");
    (*m).error = get(b"error");
    (*m).params = get(b"params");
    m
}

/// # Safety
/// `msg` is NULL or a message, not used afterwards.
pub unsafe extern "C" fn lsp_message_free(msg: *mut LspMessage) {
    if msg.is_null() {
        return;
    }
    if !(*msg).root.is_null() {
        drop(Box::from_raw((*msg).root));
    }
    glib::g_free((*msg).body.cast());
    glib::g_free((*msg).method.cast());
    glib::g_free((*msg).id_json.cast());
    glib::g_free(msg.cast());
}

// --- Positions ---

/// The next character of p[..max]: Some((its length, whether it takes two
/// UTF-16 units)) when valid, None when g_utf8_get_char_validated() gives
/// -1 or -2
unsafe fn next_char(p: *const u8, max: usize) -> Option<(usize, bool)> {
    let c = g_utf8_get_char_validated(p.cast(), max as isize);
    if c == u32::MAX || c == u32::MAX - 1 {
        return None;
    }
    // g_utf8_next_char(): the length its first byte announces
    let n = match *p {
        0..=0x7F => 1,
        0x80..=0xDF => 2,
        0xE0..=0xEF => 3,
        _ => 4,
    };
    Some((n, c >= 0x10000))
}

/// # Safety
/// `line` is NULL, or a C string when len < 0, else len readable bytes.
pub unsafe extern "C" fn lsp_column_to_byte(line: *const c_char, len: isize, column: c_int, utf8: Gboolean) -> c_int {
    if line.is_null() || column <= 0 {
        return 0;
    }
    let mut len = if len < 0 { CStr::from_ptr(line).to_bytes().len() } else { len as usize };
    // The line ends at its newline
    if let Some(nl) = std::slice::from_raw_parts(line.cast::<u8>(), len).iter().position(|&c| c == b'\n') {
        len = nl;
    }
    if utf8 != 0 {
        return column.min(len as c_int);
    }
    let base = line.cast::<u8>();
    let mut p = 0usize;
    let mut units = 0;
    while p < len && units < column {
        match next_char(base.add(p), len - p) {
            None => {
                p += 1;
                units += 1;
            }
            Some((n, wide)) => {
                units += if wide { 2 } else { 1 };
                p += n;
            }
        }
    }
    p.min(len) as c_int
}

/// # Safety
/// `line` is NULL, or a C string when len < 0, else len readable bytes.
pub unsafe extern "C" fn lsp_byte_to_column(line: *const c_char, len: isize, byte: c_int, utf8: Gboolean) -> c_int {
    if line.is_null() || byte <= 0 {
        return 0;
    }
    let len = if len < 0 { CStr::from_ptr(line).to_bytes().len() as isize } else { len };
    let byte = if byte as isize > len { len as c_int } else { byte };
    if utf8 != 0 {
        return byte;
    }
    let base = line.cast::<u8>();
    let end = byte.max(0) as usize;
    let mut p = 0usize;
    let mut units = 0;
    while p < end {
        match next_char(base.add(p), end - p) {
            None => {
                p += 1;
                units += 1;
            }
            Some((n, wide)) => {
                units += if wide { 2 } else { 1 };
                p += n;
            }
        }
    }
    units
}
