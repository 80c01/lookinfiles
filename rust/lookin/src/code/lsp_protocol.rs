//! Language Server Protocol messages (code/lsp_protocol.rs): framing,
//! JSON writing, parameters, incoming messages and positions; the results
//! are parsed in lsp_protocol_parse.rs.
#![forbid(unsafe_code)]

use crate::formats::json_view::{self as jv, JsonValue};
use crate::glib::{self, c_i64_of, path_bytes, path_from_bytes};
use std::ffi::c_int;

/// How serious a diagnostic is
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Severity {
    #[default]
    Error = 1,
    Warning,
    Info,
    Hint,
}

#[path = "lsp_protocol_parse.rs"]
mod parse;
use crate::code::code_symbol::code_lang_from_name;
pub use parse::*;

// --- Framing ---

/// body with its Content-Length header
pub fn lsp_frame_bytes(body: &[u8]) -> Vec<u8> {
    let mut msg = format!("Content-Length: {}\r\n\r\n", body.len()).into_bytes();
    msg.extend_from_slice(body);
    msg
}

/// Splits the bytes read from a server into messages
pub struct LspReader {
    buf: Vec<u8>,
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
pub fn json_string(out: &mut Vec<u8>, s: &[u8]) {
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

/// The file URI of path (up to a NUL), None when it has none
pub fn lsp_path_to_uri(path: &[u8]) -> Option<Vec<u8>> {
    gtk4::glib::filename_to_uri(path_from_bytes(glib::until_nul(path)), None).ok().map(|u| u.as_bytes().to_vec())
}

/// The path of a file: URI (up to a NUL), None for another URI
pub fn lsp_uri_to_path(uri: &[u8]) -> Option<Vec<u8>> {
    let uri = glib::until_nul(uri);
    if !uri.starts_with(b"file:") {
        return None;
    }
    let uri = std::str::from_utf8(uri).ok()?;
    gtk4::glib::filename_from_uri(uri).ok().map(|(p, _)| path_bytes(&p).into_owned())
}

/// The file URI of path as bytes ("" when it has none)
fn uri_of(path: &[u8]) -> Vec<u8> {
    lsp_path_to_uri(path).unwrap_or_default()
}

/// The languageId of a file
pub fn lsp_language_id(path: &[u8]) -> &'static str {
    let p = glib::until_nul(path);
    if let Some(d) = p.iter().rposition(|&c| c == b'.') {
        let dot = &p[d..];
        if dot == b".ts" || dot == b".mts" || dot == b".cts" {
            return "typescript";
        }
        if dot == b".tsx" {
            return "typescriptreact";
        }
        if dot == b".jsx" {
            return "javascriptreact";
        }
        if dot.eq_ignore_ascii_case(b".bib") {
            return "bibtex";
        }
    }
    const IDS: [&str; 27] = [
        "plaintext",
        "c",
        "cpp",
        "java",
        "csharp",
        "python",
        "shellscript",
        "javascript",
        "go",
        "rust",
        "lua",
        "ruby",
        "makefile",
        "objective-c",
        "php",
        "perl",
        "kotlin",
        "swift",
        "scala",
        "dart",
        "haskell",
        "elixir",
        "erlang",
        "julia",
        "r",
        "tcl",
        "latex",
    ];
    IDS.get(code_lang_from_name(p) as usize).unwrap_or(&"plaintext")
}

/// A request (params None: null)
pub fn lsp_request(id: i64, method: &str, params_json: Option<&[u8]>) -> Vec<u8> {
    let mut s = format!("{{\"jsonrpc\":\"2.0\",\"id\":{id},\"method\":").into_bytes();
    json_string(&mut s, method.as_bytes());
    params(&mut s, params_json);
    s
}

/// ,"params":<params or null>}
fn params(s: &mut Vec<u8>, params_json: Option<&[u8]>) {
    s.extend_from_slice(b",\"params\":");
    s.extend_from_slice(params_json.map(glib::until_nul).unwrap_or(b"null"));
    s.push(b'}');
}

/// A notification (params None: null)
pub fn lsp_notification(method: &str, params_json: Option<&[u8]>) -> Vec<u8> {
    let mut s = b"{\"jsonrpc\":\"2.0\",\"method\":".to_vec();
    json_string(&mut s, method.as_bytes());
    params(&mut s, params_json);
    s
}

/// The answer to a request of the server (id_json None: "(null)" as printf
/// gave, result None: null)
pub fn lsp_reply(id_json: Option<&[u8]>, result_json: Option<&[u8]>) -> Vec<u8> {
    let mut s = b"{\"jsonrpc\":\"2.0\",\"id\":".to_vec();
    s.extend_from_slice(id_json.map(glib::until_nul).unwrap_or(b"(null)"));
    s.extend_from_slice(b",\"result\":");
    s.extend_from_slice(result_json.map(glib::until_nul).unwrap_or(b"null"));
    s.push(b'}');
    s
}

/// path's URI as a JSON string
fn append_uri(s: &mut Vec<u8>, path: &[u8]) {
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

/// text with the paths (and URIs) under from as under to
pub fn lsp_map_paths(text: &[u8], from: Option<&[u8]>, to: Option<&[u8]>) -> Vec<u8> {
    let mut s = text.to_vec();
    if let (Some(from), Some(to)) = (from.map(glib::until_nul), to.map(glib::until_nul)) {
        // The URIs first (percent-encoded), then the plain paths ("rootPath")
        if let (Some(f), Some(t)) = (lsp_path_to_uri(from), lsp_path_to_uri(to)) {
            replace_prefix(&mut s, &f, &t);
        }
        replace_prefix(&mut s, from, to);
    }
    s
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

/// The parameters of initialize (pid 0: none)
pub fn lsp_params_initialize(pid: c_int, root_path: &[u8]) -> Vec<u8> {
    let root_path = glib::until_nul(root_path);
    // No pid (0): a server on another machine, where it means nothing
    let mut s = if pid > 0 { format!("{{\"processId\":{pid},").into_bytes() } else { b"{\"processId\":null,".to_vec() };
    s.extend_from_slice(b"\"clientInfo\":{\"name\":\"LookinFiles\"},\"rootPath\":");
    json_string(&mut s, root_path);
    s.extend_from_slice(b",\"rootUri\":");
    append_uri(&mut s, root_path);
    s.extend_from_slice(b",\"workspaceFolders\":[{\"uri\":");
    append_uri(&mut s, root_path);
    s.extend_from_slice(b",\"name\":");
    json_string(&mut s, glib::basename(root_path));
    s.extend_from_slice(INITIALIZE_CAPABILITIES);
    s
}

/// {"textDocument":{"uri":<uri>
fn document(path: &[u8]) -> Vec<u8> {
    let mut s = b"{\"textDocument\":{\"uri\":".to_vec();
    append_uri(&mut s, path);
    s
}

/// The parameters of textDocument/didOpen
pub fn lsp_params_did_open(path: &[u8], language_id: &str, version: c_int, text: &[u8]) -> Vec<u8> {
    let mut s = document(path);
    s.extend_from_slice(b",\"languageId\":");
    json_string(&mut s, language_id.as_bytes());
    s.extend_from_slice(format!(",\"version\":{version},\"text\":").as_bytes());
    json_string(&mut s, glib::until_nul(text));
    s.extend_from_slice(b"}}");
    s
}

/// The parameters of textDocument/didChange (the whole text)
pub fn lsp_params_did_change(path: &[u8], version: c_int, text: &[u8]) -> Vec<u8> {
    let mut s = document(path);
    s.extend_from_slice(format!(",\"version\":{version}}},\"contentChanges\":[{{\"text\":").as_bytes());
    json_string(&mut s, glib::until_nul(text));
    s.extend_from_slice(b"}]}");
    s
}

/// {"textDocument":{"uri":...}}
pub fn lsp_params_document(path: &[u8]) -> Vec<u8> {
    let mut s = document(path);
    s.extend_from_slice(b"}}");
    s
}

/// The parameters of textDocument/didClose
pub fn lsp_params_did_close(path: &[u8]) -> Vec<u8> {
    lsp_params_document(path)
}

/// {"textDocument":{"uri":...},"position":{"line":L,"character":C}
fn position(path: &[u8], line: c_int, column: c_int) -> Vec<u8> {
    let mut s = document(path);
    s.extend_from_slice(format!("}},\"position\":{{\"line\":{line},\"character\":{column}}}").as_bytes());
    s
}

/// A position in a document (include_declaration < 0: no context)
pub fn lsp_params_position(path: &[u8], line: c_int, column: c_int, include_declaration: c_int) -> Vec<u8> {
    let mut s = position(path, line, column);
    if include_declaration >= 0 {
        let v = if include_declaration != 0 { "true" } else { "false" };
        s.extend_from_slice(format!(",\"context\":{{\"includeDeclaration\":{v}}}").as_bytes());
    }
    s.push(b'}');
    s
}

/// The parameters of textDocument/completion, typed (trigger_char) or
/// asked for
pub fn lsp_params_completion(path: &[u8], line: c_int, column: c_int, trigger_char: Option<&[u8]>) -> Vec<u8> {
    let mut s = position(path, line, column);
    match trigger_char.map(glib::until_nul).filter(|t| !t.is_empty()) {
        Some(t) => {
            s.extend_from_slice(b",\"context\":{\"triggerKind\":2,\"triggerCharacter\":");
            json_string(&mut s, t);
            s.push(b'}');
        }
        None => s.extend_from_slice(b",\"context\":{\"triggerKind\":1}"),
    }
    s.push(b'}');
    s
}

/// The parameters of textDocument/rename
pub fn lsp_params_rename(path: &[u8], line: c_int, column: c_int, new_name: &[u8]) -> Vec<u8> {
    let mut s = position(path, line, column);
    s.extend_from_slice(b",\"newName\":");
    json_string(&mut s, glib::until_nul(new_name));
    s.push(b'}');
    s
}

/// The parameters of workspace/symbol
pub fn lsp_params_workspace_symbol(query: &[u8]) -> Vec<u8> {
    let mut s = b"{\"query\":".to_vec();
    json_string(&mut s, glib::until_nul(query));
    s.push(b'}');
    s
}

/// The parameters of $/cancelRequest
pub fn lsp_params_cancel(id: i64) -> Vec<u8> {
    format!("{{\"id\":{id}}}").into_bytes()
}

// --- Incoming messages ---

/// A message of a server: an answer (id >= 0), a request (method and
/// id_json) or a notification (method)
pub struct LspMessage {
    root: Box<JsonValue>,
    pub method: Option<Vec<u8>>,
    pub id: i64,
    pub id_json: Option<Vec<u8>>,
}

impl LspMessage {
    fn member(&self, key: &[u8]) -> Option<&JsonValue> {
        self.root.get(key)
    }

    pub fn result(&self) -> Option<&JsonValue> {
        self.member(b"result")
    }

    pub fn error(&self) -> Option<&JsonValue> {
        self.member(b"error")
    }

    pub fn params(&self) -> Option<&JsonValue> {
        self.member(b"params")
    }
}

/// A member of obj as a string (None for objects, arrays and null), up to
/// a NUL
pub(crate) fn member_string(obj: Option<&JsonValue>, key: &[u8]) -> Option<Vec<u8>> {
    let v = obj.and_then(|o| o.get(key))?;
    let t = v.kind();
    if t == jv::OBJECT || t == jv::ARRAY {
        return None;
    }
    match v.string() {
        Some(s) if t == jv::KEYWORD && glib::until_nul(&s) == b"null" => None,
        Some(s) => Some(glib::until_nul(&s).to_vec()),
        None => None,
    }
}

/// The message of a body, None when it is no JSON object
pub fn lsp_message_parse(body: &[u8]) -> Option<LspMessage> {
    let root = JsonValue::parse(body).ok().filter(|r| r.kind() == jv::OBJECT)?;
    let method = member_string(Some(&root), b"method");
    let mut id_num = -1;
    let mut id_json = None;
    if let Some(id) = root.get(b"id").filter(|id| id.kind() != jv::KEYWORD) {
        let raw = id.string().map(|s| glib::until_nul(&s).to_vec());
        if method.is_some() {
            if id.kind() == jv::STRING {
                let mut s = Vec::new();
                json_string(&mut s, raw.as_deref().unwrap_or_default());
                id_json = Some(s);
            } else {
                id_json = raw; // none for objects and arrays
            }
        } else if id.kind() == jv::NUMBER {
            id_num = c_i64_of(id.number());
        }
    }
    Some(LspMessage { root, method, id: id_num, id_json })
}

// --- Positions ---

/// The next character of s: Some((its length, whether it takes two UTF-16
/// units)) when valid, None when g_utf8_get_char_validated() gives -1 or
/// -2 (invalid, cut short, or a NUL)
fn next_char(s: &[u8]) -> Option<(usize, bool)> {
    let n = match *s.first()? {
        0 => return None,
        0x01..=0x7F => 1,
        0xC0..=0xDF => 2,
        0xE0..=0xEF => 3,
        0xF0..=0xF7 => 4,
        _ => return None,
    };
    let c = std::str::from_utf8(s.get(..n)?).ok()?;
    Some((n, c.len() == 4))
}

/// The byte index of a column (UTF-16 units, or bytes when utf8) of a line
/// (up to its newline)
pub fn lsp_column_to_byte(line: &[u8], column: c_int, utf8: bool) -> c_int {
    if column <= 0 {
        return 0;
    }
    // The line ends at its newline
    let len = line.iter().position(|&c| c == b'\n').unwrap_or(line.len());
    if utf8 {
        return column.min(len as c_int);
    }
    let mut p = 0usize;
    let mut units = 0;
    while p < len && units < column {
        match next_char(&line[p..len]) {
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

/// The column (UTF-16 units, or bytes when utf8) of a byte index of a line
pub fn lsp_byte_to_column(line: &[u8], byte: c_int, utf8: bool) -> c_int {
    if byte <= 0 {
        return 0;
    }
    let byte = byte.min(line.len().min(c_int::MAX as usize) as c_int);
    if utf8 {
        return byte;
    }
    let end = byte as usize;
    let mut p = 0usize;
    let mut units = 0;
    while p < end {
        match next_char(&line[p..end]) {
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
