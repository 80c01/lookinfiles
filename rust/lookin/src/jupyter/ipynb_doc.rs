//! Jupyter notebooks held for editing (src/jupyter/ipynb_doc.h): the
//! notebook as an owned JSON tree whose members keep their order and whose
//! numbers and keywords keep their text, written back as Jupyter writes it.

use crate::formats::json_view::{json_value_dup_key, json_value_dup_string, json_value_free, json_value_get, json_value_get_item, json_value_get_length, json_value_get_number, json_value_get_type, json_value_parse, JsonValue};
use crate::formats::notebook::{notebook_data_uri, notebook_inline_attachments, notebook_strip_ansi};
use crate::gettext::{ntr, tr};
use crate::glib::{self, cstr, cstring, GPtrArray, Gboolean};
use crate::markup::html_grid::html_grid_is_static;
use std::ffi::{c_char, c_int, c_long, c_uint, c_void};
use std::ptr::{null, null_mut};

/// IpynbCellType
pub const IPYNB_CELL_CODE: std::ffi::c_int = 0;
pub const IPYNB_CELL_MARKDOWN: std::ffi::c_int = 1;
pub const IPYNB_CELL_RAW: std::ffi::c_int = 2;

/// IpynbOutputKind
pub const IPYNB_OUTPUT_TEXT: c_int = 0;
pub const IPYNB_OUTPUT_ERROR: c_int = 1;
pub const IPYNB_OUTPUT_IMAGE: c_int = 2;
pub const IPYNB_OUTPUT_MATH: c_int = 3;
pub const IPYNB_OUTPUT_HTML: c_int = 4;
pub const IPYNB_OUTPUT_MARKDOWN: c_int = 5;

/// IpynbCellFlag
pub const IPYNB_FLAG_HEADING_COLLAPSED: std::ffi::c_int = 0;
pub const IPYNB_FLAG_OUTPUTS_HIDDEN: std::ffi::c_int = 1;
pub const IPYNB_FLAG_SOURCE_HIDDEN: std::ffi::c_int = 2;

// JsonValueType
const JSON_OBJECT: c_int = 0;
const JSON_ARRAY: c_int = 1;
const JSON_STRING: c_int = 2;
// IpynbCellType
const CELL_CODE: c_int = 0;
const CELL_MARKDOWN: c_int = 1;
const CELL_RAW: c_int = 2;
// IpynbOutputKind
const OUTPUT_TEXT: c_int = 0;
const OUTPUT_ERROR: c_int = 1;
const OUTPUT_IMAGE: c_int = 2;
const OUTPUT_MATH: c_int = 3;
const OUTPUT_HTML: c_int = 4;
const OUTPUT_MARKDOWN: c_int = 5;
// IpynbCellFlag
const FLAG_HEADING_COLLAPSED: c_int = 0;
const FLAG_OUTPUTS_HIDDEN: c_int = 1;
const FLAG_SOURCE_HIDDEN: c_int = 2;
const HEADING_COLLAPSED: &[u8] = b"jp-MarkdownHeadingCollapsed";
use gtk4::glib::ffi::G_FILE_ERROR_INVAL as FILE_ERROR_INVAL;

#[derive(Clone, Copy, PartialEq)]
enum NodeType {
    Object,
    Array,
    String,
    Raw,
}

/// A JSON value of the notebook; a cell is a Node too (IpynbCell)
#[derive(Clone)]
pub struct Node {
    kind: NodeType,
    key: Option<Vec<u8>>,  // member name, None for an array item
    text: Option<Vec<u8>>, // String: unescaped value; Raw: number or keyword
    children: Vec<Node>,   // Object and Array
    cell_key: c_uint,      // a cell: its key (ipynb_doc_cell_key())
}

pub type IpynbCell = Node;

pub struct IpynbDoc {
    root: Node,
    next_key: c_uint, // key of the next cell read or added
    language: Option<std::ffi::CString>,
    extension: Option<std::ffi::CString>,
    kernel: Option<std::ffi::CString>,
}

/// IpynbOutput (ipynb_doc.h)
#[repr(C)]
struct IpynbOutput {
    kind: c_int,
    result: Gboolean,
    text: *mut c_char,
    image: *mut c_void, // GBytes
    mime: *mut c_char,
}

extern "C" {
    fn g_random_int() -> u32;
    fn g_base64_decode(text: *const c_char, out_len: *mut usize) -> *mut u8;
    fn g_bytes_new_take(data: *mut c_void, size: usize) -> *mut c_void;
    fn g_bytes_unref(bytes: *mut c_void);
    fn g_file_error_quark() -> u32;
    fn g_set_error_literal(error: *mut *mut c_void, domain: u32, code: c_int, message: *const c_char);
    fn g_utf8_strlen(p: *const c_char, max: isize) -> c_long;
    fn g_utf8_offset_to_pointer(s: *const c_char, offset: c_long) -> *const c_char;
}

fn node_new(kind: NodeType, text: Option<&[u8]>) -> Node {
    Node { kind, key: None, text: text.map(<[u8]>::to_vec), children: Vec::new(), cell_key: 0 }
}

unsafe fn owned(p: *mut c_char) -> Option<Vec<u8>> {
    glib::take(p)
}

unsafe fn node_from_json(v: *const JsonValue, key: Option<Vec<u8>>) -> Node {
    let t = json_value_get_type(v);
    let mut n = node_new(NodeType::Raw, None);
    n.key = key;
    if t == JSON_OBJECT || t == JSON_ARRAY {
        let object = t == JSON_OBJECT;
        n.kind = if object { NodeType::Object } else { NodeType::Array };
        for i in 0..json_value_get_length(v) {
            let item = json_value_get_item(v, i);
            n.children.push(node_from_json(item, if object { owned(json_value_dup_key(item)) } else { None }));
        }
    } else {
        n.kind = if t == JSON_STRING { NodeType::String } else { NodeType::Raw };
        n.text = owned(json_value_dup_string(v));
    }
    n
}

impl Node {
    fn is_object(&self) -> bool {
        self.kind == NodeType::Object
    }

    fn get(&self, key: &[u8]) -> Option<&Node> {
        if !self.is_object() {
            return None;
        }
        self.children.iter().find(|c| c.key.as_deref() == Some(key))
    }

    fn get_mut(&mut self, key: &[u8]) -> Option<&mut Node> {
        if !self.is_object() {
            return None;
        }
        self.children.iter_mut().find(|c| c.key.as_deref() == Some(key))
    }

    fn get_string(&self, key: &[u8]) -> Option<&[u8]> {
        self.get(key).filter(|n| n.kind == NodeType::String).and_then(|n| n.text.as_deref())
    }

    /// Set member key to value: in place of the member of that name, else
    /// before the first member sorted after it (Jupyter sorts the keys)
    fn set(&mut self, key: &[u8], mut value: Node) {
        value.key = Some(key.to_vec());
        let mut at = None;
        for (i, c) in self.children.iter_mut().enumerate() {
            if c.key.as_deref() == Some(key) {
                *c = value;
                return;
            }
            // g_strcmp0(): NULL sorts first
            if at.is_none() && c.key.as_deref().is_some_and(|k| k > key) {
                at = Some(i);
            }
        }
        let at = at.unwrap_or(self.children.len());
        self.children.insert(at, value);
    }

    fn remove(&mut self, key: &[u8]) {
        if let Some(i) = self.children.iter().position(|c| c.key.as_deref() == Some(key)) {
            self.children.remove(i);
        }
    }

    /// A string, or the concatenation of an array of strings
    fn text_of(&self) -> Option<Vec<u8>> {
        match self.kind {
            NodeType::String => Some(self.text.clone().unwrap_or_default()),
            NodeType::Array => Some(self.children.iter().filter(|c| c.kind == NodeType::String).flat_map(|c| c.text.clone().unwrap_or_default()).collect()),
            _ => None,
        }
    }

    fn is_true(&self) -> bool {
        self.kind == NodeType::Raw && self.text.as_deref() == Some(b"true")
    }
}

fn get<'n>(n: Option<&'n Node>, key: &[u8]) -> Option<&'n Node> {
    n.and_then(|n| n.get(key))
}

fn text_of(n: Option<&Node>) -> Option<Vec<u8>> {
    n.and_then(Node::text_of)
}

/// Multiline text as Jupyter stores it: an array of lines, each with its
/// line break
fn node_lines(text: &[u8]) -> Node {
    let mut arr = node_new(NodeType::Array, None);
    for line in text.split_inclusive(|&c| c == b'\n') {
        arr.children.push(node_new(NodeType::String, Some(line)));
    }
    arr
}

// ---- Writing, as Python's json.dumps(indent=1, ensure_ascii=False) ----

fn write_string(out: &mut Vec<u8>, s: &[u8]) {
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

fn write_node(out: &mut Vec<u8>, n: &Node, level: usize) {
    match n.kind {
        NodeType::String => return write_string(out, n.text.as_deref().unwrap_or_default()),
        NodeType::Raw => return out.extend_from_slice(n.text.as_deref().unwrap_or_default()),
        _ => {}
    }
    let object = n.is_object();
    if n.children.is_empty() {
        out.extend_from_slice(if object { b"{}" } else { b"[]" });
        return;
    }
    out.push(if object { b'{' } else { b'[' });
    for (i, c) in n.children.iter().enumerate() {
        out.extend_from_slice(if i == 0 { b"\n" } else { b",\n" });
        out.extend(std::iter::repeat(b' ').take(level + 1));
        if object {
            write_string(out, c.key.as_deref().unwrap_or_default());
            out.extend_from_slice(b": ");
        }
        write_node(out, c, level + 1);
    }
    out.push(b'\n');
    out.extend(std::iter::repeat(b' ').take(level));
    out.push(if object { b'}' } else { b']' });
}

/// # Safety
/// `doc` is an IpynbDoc.
pub unsafe extern "C" fn ipynb_doc_to_json(doc: *const IpynbDoc) -> *mut c_char {
    let mut out = Vec::new();
    write_node(&mut out, &(*doc).root, 0);
    out.push(b'\n');
    glib::strdup(&out)
}

// ---- The notebook ----

impl IpynbDoc {
    fn read_kernel(&mut self) {
        let meta = self.root.get(b"metadata");
        let info = get(meta, b"language_info");
        let spec = get(meta, b"kernelspec");
        let lang = info.and_then(|i| i.get_string(b"name")).or_else(|| spec.and_then(|s| s.get_string(b"language")));
        self.language = lang.map(cstring);
        self.extension = info.and_then(|i| i.get_string(b"file_extension")).map(cstring);
        self.kernel = spec.and_then(|s| s.get_string(b"display_name")).map(cstring);
    }

    fn cells(&self) -> Option<&Node> {
        self.root.get(b"cells")
    }

    fn cells_mut(&mut self) -> &mut Node {
        self.root.get_mut(b"cells").expect("a notebook has cells")
    }

    fn n_cells(&self) -> usize {
        self.cells().map_or(0, |c| c.children.len())
    }

    fn cell(&self, index: c_uint) -> Option<&Node> {
        self.cells().and_then(|c| c.children.get(index as usize))
    }

    fn cell_mut(&mut self, index: c_uint) -> Option<&mut Node> {
        self.root.get_mut(b"cells").and_then(|c| c.children.get_mut(index as usize))
    }

    fn cell_type(&self, index: c_uint) -> c_int {
        match self.cell(index).and_then(|c| c.get_string(b"cell_type")) {
            Some(b"code") => CELL_CODE,
            Some(b"markdown") => CELL_MARKDOWN,
            _ => CELL_RAW,
        }
    }

    fn source(&self, index: c_uint) -> Vec<u8> {
        text_of(get(self.cell(index), b"source")).unwrap_or_default()
    }
}

unsafe fn set_error(error: *mut *mut c_void, message: &[u8]) {
    let m = cstring(message);
    g_set_error_literal(error, g_file_error_quark(), FILE_ERROR_INVAL, m.as_ptr());
}

/// The JSON value in text, freed on drop
struct Json(*mut JsonValue);

impl Drop for Json {
    fn drop(&mut self) {
        // SAFETY: from json_value_parse()
        unsafe { json_value_free(self.0) }
    }
}

/// # Safety
/// `text` holds len bytes; `error` is NULL or a GError location.
pub unsafe extern "C" fn ipynb_doc_parse(text: *const c_char, len: usize, error: *mut *mut c_void) -> *mut IpynbDoc {
    let json = Json(json_value_parse(text, len, error));
    if json.0.is_null() {
        return null_mut();
    }
    let format = json_value_get(json.0, c"nbformat".as_ptr());
    let cells = json_value_get(json.0, c"cells".as_ptr());
    if json_value_get_type(json.0) != JSON_OBJECT || cells.is_null() || json_value_get_type(cells) != JSON_ARRAY || json_value_get_number(format) != 4.0 {
        set_error(error, tr("Not a Jupyter notebook (nbformat 4)").as_bytes());
        return null_mut();
    }
    let mut doc = IpynbDoc { root: node_from_json(json.0, None), next_key: 0, language: None, extension: None, kernel: None };
    // Cells that are not objects cannot be edited: dropped
    let list = doc.cells_mut();
    list.children.retain(Node::is_object);
    let mut key = 0;
    for c in &mut list.children {
        key += 1;
        c.cell_key = key;
    }
    doc.next_key = key;
    doc.read_kernel();
    Box::into_raw(Box::new(doc))
}

pub extern "C" fn ipynb_doc_new() -> *mut IpynbDoc {
    let mut root = node_new(NodeType::Object, None);
    root.set(b"cells", node_new(NodeType::Array, None));
    root.set(b"metadata", node_new(NodeType::Object, None));
    root.set(b"nbformat", node_new(NodeType::Raw, Some(b"4")));
    root.set(b"nbformat_minor", node_new(NodeType::Raw, Some(b"5")));
    let doc = Box::into_raw(Box::new(IpynbDoc { root, next_key: 0, language: None, extension: None, kernel: None }));
    // SAFETY: doc was just made
    unsafe { ipynb_doc_insert_cell(doc, 0, CELL_CODE) };
    doc
}

/// # Safety
/// `doc` is NULL or an IpynbDoc.
pub unsafe extern "C" fn ipynb_doc_free(doc: *mut IpynbDoc) {
    if !doc.is_null() {
        drop(Box::from_raw(doc));
    }
}

fn opt_ptr(s: &Option<std::ffi::CString>) -> *const c_char {
    s.as_ref().map_or(null(), |s| s.as_ptr())
}

/// # Safety
/// `doc` is an IpynbDoc.
pub unsafe extern "C" fn ipynb_doc_language(doc: *const IpynbDoc) -> *const c_char {
    opt_ptr(&(*doc).language)
}

/// # Safety
/// `doc` is an IpynbDoc.
pub unsafe extern "C" fn ipynb_doc_file_extension(doc: *const IpynbDoc) -> *const c_char {
    opt_ptr(&(*doc).extension)
}

/// # Safety
/// `doc` is an IpynbDoc.
pub unsafe extern "C" fn ipynb_doc_kernel(doc: *const IpynbDoc) -> *const c_char {
    opt_ptr(&(*doc).kernel)
}

/// # Safety
/// `doc` is an IpynbDoc.
pub unsafe extern "C" fn ipynb_doc_n_cells(doc: *const IpynbDoc) -> c_uint {
    (*doc).n_cells() as c_uint
}

fn type_name(t: c_int) -> &'static [u8] {
    match t {
        CELL_CODE => b"code",
        CELL_MARKDOWN => b"markdown",
        _ => b"raw",
    }
}

/// # Safety
/// `doc` is an IpynbDoc.
pub unsafe extern "C" fn ipynb_doc_cell_type(doc: *const IpynbDoc, index: c_uint) -> c_int {
    (*doc).cell_type(index)
}

/// # Safety
/// `doc` is an IpynbDoc.
pub unsafe extern "C" fn ipynb_doc_cell_source(doc: *const IpynbDoc, index: c_uint) -> *mut c_char {
    glib::strdup(&(*doc).source(index))
}

/// The data: URI of attachment name of a cell's attachments (data)
unsafe extern "C" fn node_attachment(name: *const c_char, data: *mut c_void) -> *mut c_char {
    let attachments = &*data.cast::<Node>();
    let Some(bundle) = attachments.get(cstr(name).unwrap_or_default()).filter(|b| b.is_object()) else {
        return null_mut();
    };
    for c in &bundle.children {
        let Some(mime) = c.key.as_deref().filter(|k| k.starts_with(b"image/")) else {
            continue;
        };
        if let Some(b64) = c.text_of() {
            let (mime, b64) = (cstring(mime), cstring(&b64));
            let uri = notebook_data_uri(mime.as_ptr(), b64.as_ptr());
            if !uri.is_null() {
                return uri;
            }
        }
    }
    null_mut()
}

/// # Safety
/// `doc` is an IpynbDoc.
pub unsafe extern "C" fn ipynb_doc_cell_markdown(doc: *const IpynbDoc, index: c_uint) -> *mut c_char {
    let source = ipynb_doc_cell_source(doc, index);
    let Some(attachments) = get((*doc).cell(index), b"attachments") else {
        return source;
    };
    let shown = notebook_inline_attachments(source, Some(node_attachment), (attachments as *const Node).cast_mut().cast());
    glib::g_free(source.cast());
    shown
}

unsafe fn set_source(doc: *mut IpynbDoc, index: c_uint, source: &[u8]) {
    if let Some(cell) = (*doc).cell_mut(index) {
        cell.set(b"source", node_lines(source));
    }
}

/// # Safety
/// `doc` is an IpynbDoc; `source` NULL or a C string.
pub unsafe extern "C" fn ipynb_doc_set_source(doc: *mut IpynbDoc, index: c_uint, source: *const c_char) {
    set_source(doc, index, cstr(source).unwrap_or_default());
}

/// Give a code cell the members Jupyter expects of it
fn ensure_code_members(cell: &mut Node) {
    if cell.get(b"execution_count").is_none() {
        cell.set(b"execution_count", node_new(NodeType::Raw, Some(b"null")));
    }
    if cell.get(b"outputs").map_or(true, |o| o.kind != NodeType::Array) {
        cell.set(b"outputs", node_new(NodeType::Array, None));
    }
}

/// # Safety
/// `doc` is an IpynbDoc.
pub unsafe extern "C" fn ipynb_doc_set_type(doc: *mut IpynbDoc, index: c_uint, t: c_int) {
    let doc = &mut *doc;
    if doc.cell(index).is_none() || doc.cell_type(index) == t {
        return;
    }
    let cell = doc.cell_mut(index).expect("checked above");
    cell.set(b"cell_type", node_new(NodeType::String, Some(type_name(t))));
    if t == CELL_CODE {
        ensure_code_members(cell);
    } else {
        cell.remove(b"execution_count");
        cell.remove(b"outputs");
    }
}

/// # Safety
/// `doc` is an IpynbDoc.
pub unsafe extern "C" fn ipynb_doc_cell_execution_count(doc: *const IpynbDoc, index: c_uint) -> c_int {
    match get((*doc).cell(index), b"execution_count") {
        Some(n) if n.kind == NodeType::Raw && n.text.as_deref().is_some_and(|t| t.first().is_some_and(u8::is_ascii_digit)) => {
            glib::ascii_strtoll(n.text.as_deref().unwrap_or_default()).0 as c_int
        }
        _ => -1,
    }
}

/// Text cut to max_lines lines (0: all), with a note on what was left out
unsafe fn cut_lines(text: &[u8], max_lines: c_uint) -> Vec<u8> {
    let t = cstring(text);
    let clean = glib::take(notebook_strip_ansi(t.as_ptr())).unwrap_or_default();
    if max_lines == 0 {
        return clean;
    }
    let mut lines = 0;
    let mut p = 0;
    while p < clean.len() && lines < max_lines {
        p = clean[p..].iter().position(|&c| c == b'\n').map_or(clean.len(), |i| p + i + 1);
        lines += 1;
    }
    if p == clean.len() {
        return clean;
    }
    let rest = &clean[p..];
    let more = 1 + rest.iter().enumerate().filter(|&(i, &c)| c == b'\n' && i + 1 < rest.len()).count() as u32;
    let mut out = clean[..p].to_vec();
    out.extend(glib::printf_u(&ntr("… (%u more line)", "… (%u more lines)", more as u64), &[more]));
    out
}

/// Without the last line break (Jupyter's text ends with one)
fn chomp(mut text: Vec<u8>) -> Vec<u8> {
    if text.last() == Some(&b'\n') {
        text.pop();
    }
    text
}

fn output(kind: c_int, text: &[u8]) -> IpynbOutput {
    IpynbOutput { kind, result: 0, text: glib::strdup(text), image: null_mut(), mime: null_mut() }
}

unsafe fn output_text(kind: c_int, text: &[u8], max_lines: c_uint) -> IpynbOutput {
    output(kind, &chomp(cut_lines(text, max_lines)))
}

/// An image of a rich output's data, or None
unsafe fn output_image(data: Option<&Node>) -> Option<IpynbOutput> {
    for mime in [&b"image/png"[..], b"image/jpeg", b"image/gif"] {
        let Some(b64) = text_of(get(data, mime)) else {
            continue;
        };
        let b64 = cstring(&b64);
        let mut len = 0usize;
        let bytes = g_base64_decode(b64.as_ptr(), &mut len); // skips Jupyter's line breaks
        if len == 0 {
            glib::g_free(bytes.cast());
            continue;
        }
        let mut o = output(OUTPUT_IMAGE, b"");
        glib::g_free(o.text.cast());
        o.text = null_mut();
        o.image = g_bytes_new_take(bytes.cast(), len);
        o.mime = glib::strdup(mime);
        return Some(o);
    }
    let svg = text_of(get(data, b"image/svg+xml"))?;
    let svg = glib::until_nul(&svg);
    let mut o = output(OUTPUT_IMAGE, b"");
    glib::g_free(o.text.cast());
    o.text = null_mut();
    o.image = g_bytes_new_take(glib::strdup(svg).cast(), svg.len());
    o.mime = glib::strdup(b"image/svg+xml");
    Some(o)
}

/// g_ascii_isspace() (and g_strstrip()): not \v
fn is_space(c: u8) -> bool {
    glib::is_space(c)
}

/// The formula of a text/latex output: math in $...$, $$...$$, \[...\],
/// \(...\) or an equation environment, else None
fn latex_formula(latex: &[u8]) -> Option<Vec<u8>> {
    const DELIMS: [(&[u8], &[u8], bool); 7] = [
        (b"$$", b"$$", false),
        (b"\\[", b"\\]", false),
        (b"\\(", b"\\)", false),
        (b"$", b"$", false),
        (b"\\begin{equation", b"}", true),
        (b"\\begin{align", b"}", true),
        (b"\\begin{gather", b"}", true),
    ];
    let latex = glib::until_nul(latex);
    let start = latex.iter().position(|&c| !is_space(c)).unwrap_or(latex.len());
    let end = latex.iter().rposition(|&c| !is_space(c)).map_or(start, |i| i + 1);
    let text = &latex[start..end.max(start)];
    for (open, close, keep) in DELIMS {
        if text.len() < open.len() + close.len() || !text.starts_with(open) || !text.ends_with(close) {
            continue;
        }
        return Some(if keep { text.to_vec() } else { text[open.len()..text.len() - close.len()].to_vec() });
    }
    None
}

unsafe extern "C" fn output_free(data: *mut c_void) {
    let o = &*data.cast::<IpynbOutput>();
    glib::g_free(o.text.cast());
    if !o.image.is_null() {
        g_bytes_unref(o.image);
    }
    glib::g_free(o.mime.cast());
    glib::g_free(data);
}

unsafe fn rich_output(out: &Node, max_lines: c_uint) -> IpynbOutput {
    let data = out.get(b"data");
    let html = text_of(get(data, b"text/html"));
    let markdown = text_of(get(data, b"text/markdown"));
    let live = html.as_ref().is_some_and(|h| html_grid_is_static(cstring(h).as_ptr()) == 0);
    let mut o = match (html, markdown) {
        (Some(h), _) if !live => Some(output(OUTPUT_HTML, glib::until_nul(&h))),
        (_, Some(m)) => Some(output(OUTPUT_MARKDOWN, glib::until_nul(&m))),
        _ => None,
    };
    if o.is_none() {
        o = output_image(data);
    }
    if o.is_none() {
        if let Some(tex) = text_of(get(data, b"text/latex")).and_then(|l| latex_formula(&l)) {
            o = Some(output(OUTPUT_MATH, &tex));
        }
    }
    match o {
        Some(o) => o,
        None => match text_of(get(data, b"text/plain")) {
            Some(plain) => output_text(OUTPUT_TEXT, glib::until_nul(&plain), max_lines),
            None => {
                let note = if live { tr("(interactive HTML output, not shown)") } else { tr("(output not shown)") };
                output_text(OUTPUT_TEXT, note.as_bytes(), 0)
            }
        },
    }
}

/// # Safety
/// `doc` is an IpynbDoc.
pub unsafe extern "C" fn ipynb_doc_cell_outputs(doc: *const IpynbDoc, index: c_uint, max_lines: c_uint) -> *mut GPtrArray {
    let list = glib::g_ptr_array_new_with_free_func(Some(output_free));
    let outputs = get((*doc).cell(index), b"outputs").filter(|o| o.kind == NodeType::Array);
    for out in outputs.map_or(&[][..], |o| &o.children[..]) {
        let t = out.get_string(b"output_type");
        let o = match t {
            Some(b"stream") => {
                let err = out.get_string(b"name") == Some(b"stderr");
                text_of(out.get(b"text")).map(|text| output_text(if err { OUTPUT_ERROR } else { OUTPUT_TEXT }, glib::until_nul(&text), max_lines))
            }
            Some(b"error") => {
                let mut text = Vec::new();
                let tb = out.get(b"traceback").filter(|t| t.kind == NodeType::Array);
                for line in tb.map_or(&[][..], |t| &t.children[..]).iter().filter(|l| l.kind == NodeType::String) {
                    let line = glib::until_nul(line.text.as_deref().unwrap_or_default());
                    if !text.is_empty() {
                        text.push(b'\n');
                    }
                    text.extend_from_slice(line);
                }
                if text.is_empty() {
                    text = [out.get_string(b"ename").unwrap_or(b"Error"), b": ", out.get_string(b"evalue").unwrap_or_default()].concat();
                }
                Some(output_text(OUTPUT_ERROR, &text, max_lines))
            }
            Some(b"execute_result" | b"display_data") => {
                let mut o = rich_output(out, max_lines);
                o.result = (t == Some(b"execute_result")) as Gboolean;
                Some(o)
            }
            _ => None,
        };
        if let Some(o) = o {
            let p = glib::g_malloc0(std::mem::size_of::<IpynbOutput>()).cast::<IpynbOutput>();
            p.write(o);
            glib::g_ptr_array_add(list, p.cast());
        }
    }
    list
}

// ---- Folding flags ----

/// The metadata object of a cell, if it has one
fn cell_metadata(cell: &Node) -> Option<&Node> {
    cell.get(b"metadata").filter(|m| m.is_object())
}

/// # Safety
/// `doc` is an IpynbDoc.
pub unsafe extern "C" fn ipynb_doc_cell_flag(doc: *const IpynbDoc, index: c_uint, flag: c_int) -> Gboolean {
    let doc = &*doc;
    let Some(meta) = doc.cell(index).and_then(cell_metadata) else {
        return 0;
    };
    let is_true = |n: Option<&Node>| n.is_some_and(Node::is_true);
    let on = if flag == FLAG_HEADING_COLLAPSED {
        doc.cell_type(index) == CELL_MARKDOWN && is_true(meta.get(HEADING_COLLAPSED))
    } else if doc.cell_type(index) != CELL_CODE {
        false
    } else if flag == FLAG_SOURCE_HIDDEN {
        is_true(get(meta.get(b"jupyter"), b"source_hidden"))
    } else {
        is_true(get(meta.get(b"jupyter"), b"outputs_hidden")) || is_true(meta.get(b"collapsed"))
    };
    on as Gboolean
}

/// # Safety
/// `doc` is an IpynbDoc.
pub unsafe extern "C" fn ipynb_doc_set_cell_flag(doc: *mut IpynbDoc, index: c_uint, flag: c_int, on: Gboolean) -> Gboolean {
    let want = if flag == FLAG_HEADING_COLLAPSED { CELL_MARKDOWN } else { CELL_CODE };
    if (*doc).cell(index).is_none() || (*doc).cell_type(index) != want {
        return 0;
    }
    let is_on = ipynb_doc_cell_flag(doc, index, flag) != 0;
    if (on != 0) == is_on {
        return 0;
    }
    let cell = (*doc).cell_mut(index).expect("checked above");
    if on != 0 && cell_metadata(cell).is_none() {
        cell.set(b"metadata", node_new(NodeType::Object, None));
    }
    let meta = cell.get_mut(b"metadata").expect("a flag is in the metadata");
    if flag == FLAG_HEADING_COLLAPSED {
        if on != 0 {
            meta.set(HEADING_COLLAPSED, node_new(NodeType::Raw, Some(b"true")));
        } else {
            meta.remove(HEADING_COLLAPSED);
        }
        return 1;
    }
    let member: &[u8] = if flag == FLAG_SOURCE_HIDDEN { b"source_hidden" } else { b"outputs_hidden" };
    if on != 0 {
        if meta.get(b"jupyter").map_or(true, |j| !j.is_object()) {
            meta.set(b"jupyter", node_new(NodeType::Object, None));
        }
        meta.get_mut(b"jupyter").expect("just set").set(member, node_new(NodeType::Raw, Some(b"true")));
        if flag == FLAG_OUTPUTS_HIDDEN {
            meta.set(b"collapsed", node_new(NodeType::Raw, Some(b"true")));
        }
        return 1;
    }
    if flag == FLAG_OUTPUTS_HIDDEN {
        meta.remove(b"collapsed");
    }
    if let Some(jupyter) = meta.get_mut(b"jupyter").filter(|j| j.is_object()) {
        jupyter.remove(member);
        if jupyter.children.is_empty() {
            meta.remove(b"jupyter");
        }
    }
    1
}

fn clear_cell(cell: &mut Node) -> bool {
    if cell.get_string(b"cell_type") != Some(b"code") {
        return false;
    }
    let had = cell.get(b"outputs").is_some_and(|o| !o.children.is_empty()) || cell.get(b"execution_count").is_some_and(|c| c.text.as_deref() != Some(b"null"));
    if had {
        cell.set(b"outputs", node_new(NodeType::Array, None));
        cell.set(b"execution_count", node_new(NodeType::Raw, Some(b"null")));
    }
    had
}

/// # Safety
/// `doc` is an IpynbDoc.
pub unsafe extern "C" fn ipynb_doc_clear_outputs(doc: *mut IpynbDoc, index: c_uint) -> Gboolean {
    let doc = &mut *doc;
    if index != c_uint::MAX {
        return doc.cell_mut(index).is_some_and(clear_cell) as Gboolean;
    }
    let mut any = false;
    for i in 0..doc.n_cells() {
        any = clear_cell(doc.cell_mut(i as c_uint).expect("in range")) || any;
    }
    any as Gboolean
}

impl IpynbDoc {
    /// A cell id as Jupyter makes them (nbformat 4.5): 8 hexadecimal
    /// digits, not used by another cell
    fn new_cell_id(&self) -> Vec<u8> {
        loop {
            // SAFETY: GLib's random generator
            let id = format!("{:08x}", unsafe { g_random_int() }).into_bytes();
            let cells = self.cells().map_or(&[][..], |c| &c.children[..]);
            if !cells.iter().any(|c| c.get_string(b"id") == Some(&id[..])) {
                return id;
            }
        }
    }

    /// The notebook gives its cells an id (nbformat 4.5 and later)
    fn has_cell_ids(&self) -> bool {
        self.root.get(b"nbformat_minor").is_some_and(|m| m.kind == NodeType::Raw && glib::ascii_strtoll(m.text.as_deref().unwrap_or_default()).0 >= 5)
    }
}

/// # Safety
/// `doc` is an IpynbDoc.
pub unsafe extern "C" fn ipynb_doc_insert_cell(doc: *mut IpynbDoc, index: c_uint, t: c_int) -> c_uint {
    let doc = &mut *doc;
    let index = (index as usize).min(doc.n_cells());
    let mut cell = node_new(NodeType::Object, None);
    cell.set(b"cell_type", node_new(NodeType::String, Some(type_name(t))));
    if doc.has_cell_ids() {
        let id = doc.new_cell_id();
        cell.set(b"id", node_new(NodeType::String, Some(&id)));
    }
    cell.set(b"metadata", node_new(NodeType::Object, None));
    if t == CELL_CODE {
        ensure_code_members(&mut cell);
    }
    cell.set(b"source", node_new(NodeType::Array, None));
    doc.next_key = doc.next_key.wrapping_add(1);
    cell.cell_key = doc.next_key;
    doc.cells_mut().children.insert(index, cell);
    index as c_uint
}

/// # Safety
/// `doc` is an IpynbDoc.
pub unsafe extern "C" fn ipynb_doc_remove_cell(doc: *mut IpynbDoc, index: c_uint) {
    let cells = &mut (*doc).cells_mut().children;
    if (index as usize) < cells.len() {
        cells.remove(index as usize);
    }
}

/// # Safety
/// `doc` is an IpynbDoc.
pub unsafe extern "C" fn ipynb_doc_take_cell(doc: *mut IpynbDoc, index: c_uint) -> *mut IpynbCell {
    let cells = &mut (*doc).cells_mut().children;
    if (index as usize) < cells.len() {
        Box::into_raw(Box::new(cells.remove(index as usize)))
    } else {
        null_mut()
    }
}

/// # Safety
/// `doc` is an IpynbDoc; `cell` a cell taken or copied (owned here).
pub unsafe extern "C" fn ipynb_doc_put_cell(doc: *mut IpynbDoc, index: c_uint, cell: *mut IpynbCell) -> c_uint {
    let cells = &mut (*doc).cells_mut().children;
    let index = (index as usize).min(cells.len());
    cells.insert(index, *Box::from_raw(cell));
    index as c_uint
}

/// # Safety
/// `cell` is NULL or a cell taken or copied.
pub unsafe extern "C" fn ipynb_cell_free(cell: *mut IpynbCell) {
    if !cell.is_null() {
        drop(Box::from_raw(cell));
    }
}

/// # Safety
/// `doc` is an IpynbDoc.
pub unsafe extern "C" fn ipynb_doc_copy_cell(doc: *const IpynbDoc, index: c_uint) -> *mut IpynbCell {
    (*doc).cell(index).map_or(null_mut(), |c| Box::into_raw(Box::new(c.clone())))
}

/// # Safety
/// `doc` is an IpynbDoc; `cell` a cell taken or copied.
pub unsafe extern "C" fn ipynb_doc_paste_cell(doc: *mut IpynbDoc, index: c_uint, cell: *const IpynbCell) -> c_uint {
    let d = &mut *doc;
    let mut copy = (*cell).clone();
    d.next_key = d.next_key.wrapping_add(1);
    copy.cell_key = d.next_key;
    if d.has_cell_ids() {
        let id = d.new_cell_id();
        copy.set(b"id", node_new(NodeType::String, Some(&id)));
    } else {
        copy.remove(b"id");
    }
    ipynb_doc_put_cell(doc, index, Box::into_raw(Box::new(copy)))
}

/// # Safety
/// `doc` is an IpynbDoc.
pub unsafe extern "C" fn ipynb_doc_merge_cells(doc: *mut IpynbDoc, first: c_uint, last: c_uint) -> Gboolean {
    let doc = &mut *doc;
    if last as usize >= doc.n_cells() || first >= last {
        return 0;
    }
    let markdown = doc.cell_type(first) == CELL_MARKDOWN;
    let mut source = Vec::new();
    let mut pictures: Option<Vec<Node>> = None; // None: no Markdown attachments
    for i in first..=last {
        let part = doc.source(i);
        let part = glib::until_nul(&part);
        let n = part.iter().rposition(|&c| c != b'\n' && c != b'\r').map_or(0, |p| p + 1);
        let part = &part[..n];
        if !part.iter().all(|&c| is_space(c)) {
            if !source.is_empty() {
                source.extend_from_slice(b"\n\n");
            }
            source.extend_from_slice(part);
        }
        // The pictures the merged Markdown shows
        let attachments = get(doc.cell(i), b"attachments").filter(|a| a.is_object());
        if !markdown || i == first || doc.cell_type(i) != CELL_MARKDOWN {
            continue;
        }
        if let Some(a) = attachments {
            pictures.get_or_insert_with(Vec::new).extend(a.children.iter().cloned());
        }
    }
    let into = doc.cell_mut(first).expect("in range");
    if let Some(pictures) = pictures {
        if into.get(b"attachments").map_or(true, |t| !t.is_object()) {
            into.set(b"attachments", node_new(NodeType::Object, None));
        }
        let to = into.get_mut(b"attachments").expect("just set");
        for a in pictures {
            let key = a.key.clone().unwrap_or_default();
            if to.get(&key).is_none() {
                to.set(&key, a);
            }
        }
    }
    into.set(b"source", node_lines(&source));
    clear_cell(into);
    for i in (first + 1..=last).rev() {
        doc.cells_mut().children.remove(i as usize);
    }
    1
}

/// source[from..to) without its end newlines, if any is left
fn add_part(parts: &mut Vec<Vec<u8>>, source: &[u8], mut from: usize, mut to: usize) {
    while from < to && (source[from] == b'\n' || source[from] == b'\r') {
        from += 1;
    }
    while to > from && (source[to - 1] == b'\n' || source[to - 1] == b'\r') {
        to -= 1;
    }
    if to > from {
        parts.push(source[from..to].to_vec());
    }
}

/// # Safety
/// `source` is NULL or a C string.
pub unsafe extern "C" fn ipynb_split_source(source: *const c_char, start: c_long, end: c_long) -> *mut *mut c_char {
    let Some(src) = cstr(source) else {
        return null_mut();
    };
    let n = g_utf8_strlen(source, -1);
    let (mut start, mut end) = (start.clamp(0, n), end.clamp(0, n));
    if end < start {
        std::mem::swap(&mut start, &mut end);
    }
    let a = g_utf8_offset_to_pointer(source, start).offset_from(source) as usize;
    let b = g_utf8_offset_to_pointer(source, end).offset_from(source) as usize;
    let mut parts = Vec::new();
    add_part(&mut parts, src, 0, a);
    if b > a {
        add_part(&mut parts, src, a, b);
    }
    add_part(&mut parts, src, b, src.len());
    if parts.len() < 2 {
        return null_mut();
    }
    let items: Vec<&[u8]> = parts.iter().map(Vec::as_slice).collect();
    glib::strv(&items)
}

/// # Safety
/// `doc` is an IpynbDoc; `parts` NULL or a NULL-terminated string array.
pub unsafe extern "C" fn ipynb_doc_split_cell(doc: *mut IpynbDoc, index: c_uint, parts: *mut *mut c_char) -> c_uint {
    let parts = glib::strv_items(parts);
    let n = parts.len() as c_uint;
    if index as usize >= (*doc).n_cells() || n < 2 {
        return index;
    }
    let t = (*doc).cell_type(index);
    for i in 0..n - 1 {
        let at = ipynb_doc_insert_cell(doc, index + i, t);
        set_source(doc, at, &parts[i as usize]);
    }
    let index = index + n - 1;
    set_source(doc, index, &parts[n as usize - 1]);
    index
}

/// # Safety
/// `doc` is an IpynbDoc.
pub unsafe extern "C" fn ipynb_doc_move_cell(doc: *mut IpynbDoc, from: c_uint, to: c_uint) {
    let cells = &mut (*doc).cells_mut().children;
    let n = cells.len();
    if n == 0 {
        return;
    }
    let (from, to) = ((from as usize).min(n - 1), (to as usize).min(n - 1));
    if from != to {
        let cell = cells.remove(from);
        cells.insert(to, cell);
    }
}

/// # Safety
/// `doc` is an IpynbDoc.
pub unsafe extern "C" fn ipynb_doc_cell_key(doc: *const IpynbDoc, index: c_uint) -> c_uint {
    (*doc).cell(index).map_or(0, |c| c.cell_key)
}

/// # Safety
/// `doc` is an IpynbDoc.
pub unsafe extern "C" fn ipynb_doc_find_cell(doc: *const IpynbDoc, key: c_uint) -> c_int {
    if key == 0 {
        return -1;
    }
    let cells = (*doc).cells().map_or(&[][..], |c| &c.children[..]);
    cells.iter().position(|c| c.cell_key == key).map_or(-1, |i| i as c_int)
}

/// # Safety
/// `doc` is an IpynbDoc.
pub unsafe extern "C" fn ipynb_doc_set_execution_count(doc: *mut IpynbDoc, index: c_uint, count: c_int) {
    if (*doc).cell(index).is_none() || (*doc).cell_type(index) != CELL_CODE {
        return;
    }
    let text = if count >= 0 { count.to_string().into_bytes() } else { b"null".to_vec() };
    (*doc).cell_mut(index).expect("checked above").set(b"execution_count", node_new(NodeType::Raw, Some(&text)));
}

/// The JSON object in text as a tree, or None with error set
unsafe fn node_parse_object(text: *const c_char, len: usize, error: *mut *mut c_void) -> Option<Node> {
    let json = Json(json_value_parse(text, len, error));
    if json.0.is_null() {
        return None;
    }
    if json_value_get_type(json.0) != JSON_OBJECT {
        set_error(error, b"not a JSON object");
        return None;
    }
    Some(node_from_json(json.0, None))
}

/// A string member as lines, as nbformat stores multiline text
fn split_member(obj: &mut Node, key: &[u8]) {
    let lines = obj.get(key).filter(|n| n.kind == NodeType::String).map(|n| node_lines(glib::until_nul(n.text.as_deref().unwrap_or_default())));
    if let Some(lines) = lines {
        obj.set(key, lines);
    }
}

/// # Safety
/// `doc` is an IpynbDoc; `json` holds len bytes; `error` NULL or a GError
/// location.
pub unsafe extern "C" fn ipynb_doc_append_output(doc: *mut IpynbDoc, index: c_uint, json: *const c_char, len: usize, error: *mut *mut c_void) -> Gboolean {
    if (*doc).cell(index).is_none() || (*doc).cell_type(index) != CELL_CODE {
        set_error(error, b"not a code cell");
        return 0;
    }
    let Some(mut out) = node_parse_object(json, len, error) else {
        return 0;
    };
    let cell = (*doc).cell_mut(index).expect("checked above");
    ensure_code_members(cell);
    let outputs = cell.get_mut(b"outputs").expect("a code cell has outputs");
    let t = out.get_string(b"output_type").map(<[u8]>::to_vec);
    match t.as_deref() {
        Some(b"stream") => {
            // Jupyter shows a stream written in pieces as one output
            if let Some(last) = outputs.children.last_mut() {
                if last.get_string(b"output_type") == Some(b"stream") && last.get_string(b"name") == out.get_string(b"name") {
                    let before = text_of(last.get(b"text")).unwrap_or_default();
                    let more = text_of(out.get(b"text")).unwrap_or_default();
                    let text = [glib::until_nul(&before), glib::until_nul(&more)].concat();
                    last.set(b"text", node_lines(&text));
                    return 1;
                }
            }
            split_member(&mut out, b"text");
        }
        Some(b"execute_result" | b"display_data") => {
            if let Some(data) = out.get_mut(b"data").filter(|d| d.is_object()) {
                let keys: Vec<Vec<u8>> = data.children.iter().filter_map(|c| c.key.clone()).collect();
                for key in keys {
                    if key.starts_with(b"text/") || key == b"application/javascript" || key == b"image/svg+xml" {
                        split_member(data, &key);
                    }
                }
            }
        }
        _ => {}
    }
    outputs.children.push(out);
    1
}

/// # Safety
/// `doc` is an IpynbDoc.
pub unsafe extern "C" fn ipynb_doc_kernel_name(doc: *const IpynbDoc) -> *const c_char {
    let spec = get((*doc).root.get(b"metadata"), b"kernelspec");
    match spec.and_then(|s| s.get(b"name")).filter(|n| n.kind == NodeType::String) {
        // The text of a node lives as long as the node; it has no NUL inside
        Some(n) => n.text.as_ref().map_or(null(), |t| {
            let mut t = t.clone();
            t.push(0);
            kernel_name_cache(t)
        }),
        None => null(),
    }
}

/// The kernel names handed out, kept for the program (they are few)
fn kernel_name_cache(name: Vec<u8>) -> *const c_char {
    use std::sync::Mutex;
    static NAMES: Mutex<Vec<Box<[u8]>>> = Mutex::new(Vec::new());
    let mut names = NAMES.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(n) = names.iter().find(|n| n[..] == name[..]) {
        return n.as_ptr().cast();
    }
    names.push(name.into_boxed_slice());
    names.last().expect("just pushed").as_ptr().cast()
}

/// Text of member key of obj, "" when missing
fn member_json(obj: &Node, key: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    if let Some(n) = obj.get(key) {
        write_node(&mut out, n, 0);
    }
    out
}

/// # Safety
/// `doc` is an IpynbDoc; `kernelspec` and `language_info` NULL or C strings.
pub unsafe extern "C" fn ipynb_doc_set_kernel_info(doc: *mut IpynbDoc, kernelspec: *const c_char, language_info: *const c_char) -> Gboolean {
    let doc = &mut *doc;
    if doc.root.get(b"metadata").map_or(true, |m| !m.is_object()) {
        doc.root.set(b"metadata", node_new(NodeType::Object, None));
    }
    let meta = doc.root.get_mut(b"metadata").expect("just set");
    let mut changed = false;
    for (key, value) in [(&b"kernelspec"[..], kernelspec), (b"language_info", language_info)] {
        let Some(v) = cstr(value) else {
            continue;
        };
        let Some(n) = node_parse_object(value, v.len(), null_mut()) else {
            continue;
        };
        let before = member_json(meta, key);
        meta.set(key, n);
        changed = changed || before != member_json(meta, key);
    }
    if changed {
        doc.read_kernel();
    }
    changed as Gboolean
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_and_strings() {
        let n = node_lines(b"a\nb\n\nc");
        let texts: Vec<_> = n.children.iter().map(|c| c.text.clone().unwrap()).collect();
        assert_eq!(texts, [b"a\n".to_vec(), b"b\n".to_vec(), b"\n".to_vec(), b"c".to_vec()]);
        let mut out = Vec::new();
        write_string(&mut out, b"q\"\x01\x7f\x08");
        assert_eq!(out, b"\"q\\\"\\u0001\x7f\\b\"");
    }

    #[test]
    fn formulas() {
        assert_eq!(latex_formula(b" $$x^2$$\n"), Some(b"x^2".to_vec()));
        assert_eq!(latex_formula(b"\\begin{align}a\\end{align}"), Some(b"\\begin{align}a\\end{align}".to_vec()));
        assert_eq!(latex_formula(b"\\begin{tabular}"), None);
        assert_eq!(latex_formula(b"$"), None);
        // g_strstrip() keeps \v (not ASCII space for GLib), strips \f
        assert_eq!(latex_formula(b"\x0b$a$\x0b"), None);
        assert_eq!(latex_formula(b"\x0c$a$ "), Some(b"a".to_vec()));
    }
}
