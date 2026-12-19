//! Jupyter notebooks held for editing (jupyter/ipynb_doc.rs): the
//! notebook as an owned JSON tree whose members keep their order and whose
//! numbers and keywords keep their text, written back as Jupyter writes it.

use crate::formats::json_view::JsonValue;
use crate::formats::notebook::{notebook_data_uri, notebook_inline_attachments};
use crate::gettext::tr;
use crate::glib::{self, cstr, cstring, Gboolean};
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
// IpynbCellFlag
const FLAG_HEADING_COLLAPSED: c_int = 0;
const FLAG_OUTPUTS_HIDDEN: c_int = 1;
const FLAG_SOURCE_HIDDEN: c_int = 2;
const HEADING_COLLAPSED: &[u8] = b"jp-MarkdownHeadingCollapsed";
use gtk4::glib::ffi::G_FILE_ERROR_INVAL as FILE_ERROR_INVAL;

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum NodeType {
    Object,
    Array,
    String,
    Raw,
}

/// A JSON value of the notebook; a cell is a Node too (IpynbCell)
#[derive(Clone)]
pub struct Node {
    pub(crate) kind: NodeType,
    key: Option<Vec<u8>>,  // member name, None for an array item
    pub(crate) text: Option<Vec<u8>>, // String: unescaped value; Raw: number or keyword
    pub(crate) children: Vec<Node>,   // Object and Array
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

extern "C" {
    fn g_random_int() -> u32;
    fn g_file_error_quark() -> u32;
    fn g_set_error_literal(error: *mut *mut c_void, domain: u32, code: c_int, message: *const c_char);
}

fn node_new(kind: NodeType, text: Option<&[u8]>) -> Node {
    Node { kind, key: None, text: text.map(<[u8]>::to_vec), children: Vec::new(), cell_key: 0 }
}

fn node_from_json(v: &JsonValue, key: Option<Vec<u8>>) -> Node {
    let t = v.kind();
    let mut n = node_new(NodeType::Raw, None);
    n.key = key;
    if t == JSON_OBJECT || t == JSON_ARRAY {
        let object = t == JSON_OBJECT;
        n.kind = if object { NodeType::Object } else { NodeType::Array };
        for item in (0..v.len()).filter_map(|i| v.item(i)) {
            n.children.push(node_from_json(item, if object { item.key_text() } else { None }));
        }
    } else {
        n.kind = if t == JSON_STRING { NodeType::String } else { NodeType::Raw };
        n.text = v.string();
    }
    n
}

impl Node {
    fn is_object(&self) -> bool {
        self.kind == NodeType::Object
    }

    pub(crate) fn get(&self, key: &[u8]) -> Option<&Node> {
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

    pub(crate) fn get_string(&self, key: &[u8]) -> Option<&[u8]> {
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

pub(crate) fn get<'n>(n: Option<&'n Node>, key: &[u8]) -> Option<&'n Node> {
    n.and_then(|n| n.get(key))
}

pub(crate) fn text_of(n: Option<&Node>) -> Option<Vec<u8>> {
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
    glib::strdup(&(*doc).to_json())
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

    /// Cells of the notebook
    pub fn n_cells(&self) -> usize {
        self.cells().map_or(0, |c| c.children.len())
    }

    pub(crate) fn cell(&self, index: c_uint) -> Option<&Node> {
        self.cells().and_then(|c| c.children.get(index as usize))
    }

    fn cell_mut(&mut self, index: c_uint) -> Option<&mut Node> {
        self.root.get_mut(b"cells").and_then(|c| c.children.get_mut(index as usize))
    }

    /// IPYNB_CELL_CODE, _MARKDOWN or _RAW of the cell at index
    pub fn cell_type(&self, index: c_uint) -> c_int {
        match self.cell(index).and_then(|c| c.get_string(b"cell_type")) {
            Some(b"code") => CELL_CODE,
            Some(b"markdown") => CELL_MARKDOWN,
            _ => CELL_RAW,
        }
    }

    /// The source of the cell at index
    pub fn source(&self, index: c_uint) -> Vec<u8> {
        text_of(get(self.cell(index), b"source")).unwrap_or_default()
    }

    /// The key of the cell at index, unique in the notebook (0: no cell)
    pub fn cell_key(&self, index: c_uint) -> c_uint {
        self.cell(index).map_or(0, |c| c.cell_key)
    }

    /// A new empty cell of type t at index (clamped): its index
    pub fn insert_cell(&mut self, index: c_uint, t: c_int) -> c_uint {
        let index = (index as usize).min(self.n_cells());
        let mut cell = node_new(NodeType::Object, None);
        cell.set(b"cell_type", node_new(NodeType::String, Some(type_name(t))));
        if self.has_cell_ids() {
            let id = self.new_cell_id();
            cell.set(b"id", node_new(NodeType::String, Some(&id)));
        }
        cell.set(b"metadata", node_new(NodeType::Object, None));
        if t == CELL_CODE {
            ensure_code_members(&mut cell);
        }
        cell.set(b"source", node_new(NodeType::Array, None));
        self.next_key = self.next_key.wrapping_add(1);
        cell.cell_key = self.next_key;
        self.cells_mut().children.insert(index, cell);
        index as c_uint
    }

    /// The cell at index split in parts (split_source()): the cells
    /// inserted above it take the first parts, the cell kept the last; its
    /// new index
    pub fn split_cell(&mut self, index: c_uint, parts: &[Vec<u8>]) -> c_uint {
        let n = parts.len() as c_uint;
        if index as usize >= self.n_cells() || n < 2 {
            return index;
        }
        let t = self.cell_type(index);
        for i in 0..n - 1 {
            let at = self.insert_cell(index + i, t);
            self.set_source(at, &parts[i as usize]);
        }
        let index = index + n - 1;
        self.set_source(index, &parts[n as usize - 1]);
        index
    }

    /// The source of the cell at index set to source
    pub fn set_source(&mut self, index: c_uint, source: &[u8]) {
        if let Some(cell) = self.cell_mut(index) {
            cell.set(b"source", node_lines(source));
        }
    }
}

unsafe fn set_error(error: *mut *mut c_void, message: &[u8]) {
    let m = cstring(message);
    g_set_error_literal(error, g_file_error_quark(), FILE_ERROR_INVAL, m.as_ptr());
}

/// The JSON value in the len bytes of text, or None with error set
///
/// # Safety
/// `text` is NULL or holds len bytes; `error` is NULL or a GError location.
unsafe fn parse_json(text: *const c_char, len: usize, error: *mut *mut c_void) -> Option<Box<JsonValue>> {
    let bytes: &[u8] = if text.is_null() || len == 0 { &[] } else { std::slice::from_raw_parts(text.cast(), len) };
    match JsonValue::parse(bytes) {
        Ok(v) => Some(v),
        Err(message) => {
            glib::set_gerror(error, glib::io_error(gtk4::gio::IOErrorEnum::InvalidData, &message));
            None
        }
    }
}

/// # Safety
/// `text` holds len bytes; `error` is NULL or a GError location.
pub unsafe extern "C" fn ipynb_doc_parse(text: *const c_char, len: usize, error: *mut *mut c_void) -> *mut IpynbDoc {
    let Some(json) = parse_json(text, len, error) else { return null_mut() };
    let format = json.get(b"nbformat").map_or(0.0, JsonValue::number);
    let cells = json.get(b"cells");
    if json.kind() != JSON_OBJECT || cells.is_none_or(|c| c.kind() != JSON_ARRAY) || format != 4.0 {
        set_error(error, tr("Not a Jupyter notebook (nbformat 4)").as_bytes());
        return null_mut();
    }
    let mut doc = IpynbDoc { root: node_from_json(&json, None), next_key: 0, language: None, extension: None, kernel: None };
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
    Box::into_raw(IpynbDoc::new())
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

impl IpynbDoc {
    /// A new notebook: one empty code cell
    pub fn new() -> Box<IpynbDoc> {
        let mut root = node_new(NodeType::Object, None);
        root.set(b"cells", node_new(NodeType::Array, None));
        root.set(b"metadata", node_new(NodeType::Object, None));
        root.set(b"nbformat", node_new(NodeType::Raw, Some(b"4")));
        root.set(b"nbformat_minor", node_new(NodeType::Raw, Some(b"5")));
        let mut doc = Box::new(IpynbDoc { root, next_key: 0, language: None, extension: None, kernel: None });
        doc.insert_cell(0, CELL_CODE);
        doc
    }

    /// The notebook as JSON (with a newline at the end)
    pub fn to_json(&self) -> Vec<u8> {
        let mut out = Vec::new();
        write_node(&mut out, &self.root, 0);
        out.push(b'\n');
        out
    }

    /// The language of the notebook, if it says
    pub fn language(&self) -> Option<&std::ffi::CStr> {
        self.language.as_deref()
    }

    /// The file extension of its language, if it says
    pub fn file_extension(&self) -> Option<&std::ffi::CStr> {
        self.extension.as_deref()
    }

    /// The display name of its kernel, if it says
    pub fn kernel(&self) -> Option<&std::ffi::CStr> {
        self.kernel.as_deref()
    }

    /// The source of the cell at index, its attachments inlined
    pub fn cell_markdown(&self, index: c_uint) -> Vec<u8> {
        let source = self.source(index);
        let source = glib::until_nul(&source);
        let Some(attachments) = get(self.cell(index), b"attachments") else {
            return source.to_vec();
        };
        notebook_inline_attachments(source, |name| node_attachment(attachments, name))
    }

    /// Give the cell at index type t
    pub fn set_type(&mut self, index: c_uint, t: c_int) {
        if self.cell(index).is_none() || self.cell_type(index) == t {
            return;
        }
        let cell = self.cell_mut(index).expect("checked above");
        cell.set(b"cell_type", node_new(NodeType::String, Some(type_name(t))));
        if t == CELL_CODE {
            ensure_code_members(cell);
        } else {
            cell.remove(b"execution_count");
            cell.remove(b"outputs");
        }
    }

    /// The execution count of the cell at index, -1 for none
    pub fn execution_count(&self, index: c_uint) -> c_int {
        match get(self.cell(index), b"execution_count") {
            Some(n) if n.kind == NodeType::Raw && n.text.as_deref().is_some_and(|t| t.first().is_some_and(u8::is_ascii_digit)) => {
                glib::ascii_strtoll(n.text.as_deref().unwrap_or_default()).0 as c_int
            }
            _ => -1,
        }
    }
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

/// The data: URI of attachment name of a cell's attachments
fn node_attachment(attachments: &Node, name: &[u8]) -> Option<Vec<u8>> {
    let bundle = attachments.get(glib::until_nul(name)).filter(|b| b.is_object())?;
    for c in &bundle.children {
        let Some(mime) = c.key.as_deref().filter(|k| k.starts_with(b"image/")) else {
            continue;
        };
        if let Some(b64) = c.text_of() {
            return Some(notebook_data_uri(glib::until_nul(mime), glib::until_nul(&b64)));
        }
    }
    None
}

/// # Safety
/// `doc` is an IpynbDoc.
pub unsafe extern "C" fn ipynb_doc_cell_markdown(doc: *const IpynbDoc, index: c_uint) -> *mut c_char {
    glib::strdup(&(*doc).cell_markdown(index))
}

unsafe fn set_source(doc: *mut IpynbDoc, index: c_uint, source: &[u8]) {
    (*doc).set_source(index, source);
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
    (*doc).set_type(index, t);
}

/// # Safety
/// `doc` is an IpynbDoc.
pub unsafe extern "C" fn ipynb_doc_cell_execution_count(doc: *const IpynbDoc, index: c_uint) -> c_int {
    (*doc).execution_count(index)
}

/// g_ascii_isspace() (and g_strstrip()): not \v
fn is_space(c: u8) -> bool {
    glib::is_space(c)
}

// ---- Folding flags ----

/// The metadata object of a cell, if it has one
fn cell_metadata(cell: &Node) -> Option<&Node> {
    cell.get(b"metadata").filter(|m| m.is_object())
}

/// # Safety
/// `doc` is an IpynbDoc.
pub unsafe extern "C" fn ipynb_doc_cell_flag(doc: *const IpynbDoc, index: c_uint, flag: c_int) -> Gboolean {
    (*doc).cell_flag(index, flag) as Gboolean
}

/// # Safety
/// `doc` is an IpynbDoc.
pub unsafe extern "C" fn ipynb_doc_set_cell_flag(doc: *mut IpynbDoc, index: c_uint, flag: c_int, on: Gboolean) -> Gboolean {
    (*doc).set_cell_flag(index, flag, on != 0) as Gboolean
}

impl IpynbDoc {
    /// Whether flag (IPYNB_FLAG_...) is set on the cell at index
    pub fn cell_flag(&self, index: c_uint, flag: c_int) -> bool {
        let Some(meta) = self.cell(index).and_then(cell_metadata) else {
            return false;
        };
        let is_true = |n: Option<&Node>| n.is_some_and(Node::is_true);
        let on = if flag == FLAG_HEADING_COLLAPSED {
            self.cell_type(index) == CELL_MARKDOWN && is_true(meta.get(HEADING_COLLAPSED))
        } else if self.cell_type(index) != CELL_CODE {
            false
        } else if flag == FLAG_SOURCE_HIDDEN {
            is_true(get(meta.get(b"jupyter"), b"source_hidden"))
        } else {
            is_true(get(meta.get(b"jupyter"), b"outputs_hidden")) || is_true(meta.get(b"collapsed"))
        };
        on
    }

    /// Set flag on the cell at index on or off: false when it was already so
    /// (or the cell cannot have it)
    pub fn set_cell_flag(&mut self, index: c_uint, flag: c_int, on: bool) -> bool {
        let want = if flag == FLAG_HEADING_COLLAPSED { CELL_MARKDOWN } else { CELL_CODE };
        if self.cell(index).is_none() || self.cell_type(index) != want {
            return false;
        }
        let is_on = self.cell_flag(index, flag);
        if on == is_on {
            return false;
        }
        let cell = self.cell_mut(index).expect("checked above");
        if on && cell_metadata(cell).is_none() {
            cell.set(b"metadata", node_new(NodeType::Object, None));
        }
        let meta = cell.get_mut(b"metadata").expect("a flag is in the metadata");
        if flag == FLAG_HEADING_COLLAPSED {
            if on {
                meta.set(HEADING_COLLAPSED, node_new(NodeType::Raw, Some(b"true")));
            } else {
                meta.remove(HEADING_COLLAPSED);
            }
            return true;
        }
        let member: &[u8] = if flag == FLAG_SOURCE_HIDDEN { b"source_hidden" } else { b"outputs_hidden" };
        if on {
            if meta.get(b"jupyter").map_or(true, |j| !j.is_object()) {
                meta.set(b"jupyter", node_new(NodeType::Object, None));
            }
            meta.get_mut(b"jupyter").expect("just set").set(member, node_new(NodeType::Raw, Some(b"true")));
            if flag == FLAG_OUTPUTS_HIDDEN {
                meta.set(b"collapsed", node_new(NodeType::Raw, Some(b"true")));
            }
            return true;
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
        true
    }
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
    (*doc).clear_outputs(index) as Gboolean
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
    (*doc).insert_cell(index, t)
}

/// # Safety
/// `doc` is an IpynbDoc.
pub unsafe extern "C" fn ipynb_doc_remove_cell(doc: *mut IpynbDoc, index: c_uint) {
    (*doc).remove_cell(index);
}

/// # Safety
/// `doc` is an IpynbDoc.
pub unsafe extern "C" fn ipynb_doc_take_cell(doc: *mut IpynbDoc, index: c_uint) -> *mut IpynbCell {
    (*doc).take_cell(index).map_or(null_mut(), |c| Box::into_raw(Box::new(c)))
}

/// # Safety
/// `doc` is an IpynbDoc; `cell` a cell taken or copied (owned here).
pub unsafe extern "C" fn ipynb_doc_put_cell(doc: *mut IpynbDoc, index: c_uint, cell: *mut IpynbCell) -> c_uint {
    (*doc).put_cell(index, *Box::from_raw(cell))
}

impl IpynbDoc {
    /// Clear the outputs and execution count of the code cell at index
    /// (c_uint::MAX: of every cell): whether it had any
    pub fn clear_outputs(&mut self, index: c_uint) -> bool {
        if index != c_uint::MAX {
            return self.cell_mut(index).is_some_and(clear_cell);
        }
        let mut any = false;
        for i in 0..self.n_cells() {
            any = clear_cell(self.cell_mut(i as c_uint).expect("in range")) || any;
        }
        any
    }

    pub fn remove_cell(&mut self, index: c_uint) {
        let cells = &mut self.cells_mut().children;
        if (index as usize) < cells.len() {
            cells.remove(index as usize);
        }
    }

    /// The cell at index taken out of the notebook
    pub fn take_cell(&mut self, index: c_uint) -> Option<IpynbCell> {
        let cells = &mut self.cells_mut().children;
        ((index as usize) < cells.len()).then(|| cells.remove(index as usize))
    }

    /// A cell taken or copied put at index (clamped): its index
    pub fn put_cell(&mut self, index: c_uint, cell: IpynbCell) -> c_uint {
        let cells = &mut self.cells_mut().children;
        let index = (index as usize).min(cells.len());
        cells.insert(index, cell);
        index as c_uint
    }

    /// A copy of the cell at index
    pub fn copy_cell(&self, index: c_uint) -> Option<IpynbCell> {
        self.cell(index).cloned()
    }

    /// A copy of cell (a new key and id) put at index: its index
    pub fn paste_cell(&mut self, index: c_uint, cell: &IpynbCell) -> c_uint {
        let mut copy = cell.clone();
        self.next_key = self.next_key.wrapping_add(1);
        copy.cell_key = self.next_key;
        if self.has_cell_ids() {
            let id = self.new_cell_id();
            copy.set(b"id", node_new(NodeType::String, Some(&id)));
        } else {
            copy.remove(b"id");
        }
        self.put_cell(index, copy)
    }

    /// Move the cell at from to to (both clamped)
    pub fn move_cell(&mut self, from: c_uint, to: c_uint) {
        let cells = &mut self.cells_mut().children;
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

    /// The index of the cell with key, -1 when none has it
    pub fn find_cell(&self, key: c_uint) -> c_int {
        if key == 0 {
            return -1;
        }
        let cells = self.cells().map_or(&[][..], |c| &c.children[..]);
        cells.iter().position(|c| c.cell_key == key).map_or(-1, |i| i as c_int)
    }

    /// The execution count of the code cell at index (-1: none)
    pub fn set_execution_count(&mut self, index: c_uint, count: c_int) {
        if self.cell(index).is_none() || self.cell_type(index) != CELL_CODE {
            return;
        }
        let text = if count >= 0 { count.to_string().into_bytes() } else { b"null".to_vec() };
        self.cell_mut(index).expect("checked above").set(b"execution_count", node_new(NodeType::Raw, Some(&text)));
    }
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
    (*doc).copy_cell(index).map_or(null_mut(), |c| Box::into_raw(Box::new(c)))
}

/// # Safety
/// `doc` is an IpynbDoc; `cell` a cell taken or copied.
pub unsafe extern "C" fn ipynb_doc_paste_cell(doc: *mut IpynbDoc, index: c_uint, cell: *const IpynbCell) -> c_uint {
    (*doc).paste_cell(index, &*cell)
}

/// # Safety
/// `doc` is an IpynbDoc.
pub unsafe extern "C" fn ipynb_doc_merge_cells(doc: *mut IpynbDoc, first: c_uint, last: c_uint) -> Gboolean {
    (*doc).merge_cells(first, last) as Gboolean
}

impl IpynbDoc {
    /// The cells first..=last merged into the first one (their sources
    /// joined, its outputs cleared): false when there is nothing to merge
    pub fn merge_cells(&mut self, first: c_uint, last: c_uint) -> bool {
        if last as usize >= self.n_cells() || first >= last {
            return false;
        }
        let markdown = self.cell_type(first) == CELL_MARKDOWN;
        let mut source = Vec::new();
        let mut pictures: Option<Vec<Node>> = None; // None: no Markdown attachments
        for i in first..=last {
            let part = self.source(i);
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
            let attachments = get(self.cell(i), b"attachments").filter(|a| a.is_object());
            if !markdown || i == first || self.cell_type(i) != CELL_MARKDOWN {
                continue;
            }
            if let Some(a) = attachments {
                pictures.get_or_insert_with(Vec::new).extend(a.children.iter().cloned());
            }
        }
        let into = self.cell_mut(first).expect("in range");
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
            self.cells_mut().children.remove(i as usize);
        }
        true
    }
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

/// The byte of the UTF-8 text at a character offset (its end past the last)
fn utf8_offset(src: &[u8], chars: usize) -> usize {
    src.iter().enumerate().filter(|(_, &b)| b & 0xC0 != 0x80).nth(chars).map_or(src.len(), |(i, _)| i)
}

/// The parts of a cell's source split at the character offsets start and
/// end (a cursor, or a selection taken apart): None for fewer than two
pub fn split_source(src: &[u8], start: i64, end: i64) -> Option<Vec<Vec<u8>>> {
    let n = src.iter().filter(|&&b| b & 0xC0 != 0x80).count() as i64;
    let (mut start, mut end) = (start.clamp(0, n), end.clamp(0, n));
    if end < start {
        std::mem::swap(&mut start, &mut end);
    }
    let a = utf8_offset(src, start as usize);
    let b = utf8_offset(src, end as usize);
    let mut parts = Vec::new();
    add_part(&mut parts, src, 0, a);
    if b > a {
        add_part(&mut parts, src, a, b);
    }
    add_part(&mut parts, src, b, src.len());
    (parts.len() >= 2).then_some(parts)
}

/// # Safety
/// `source` is NULL or a C string.
pub unsafe extern "C" fn ipynb_split_source(source: *const c_char, start: c_long, end: c_long) -> *mut *mut c_char {
    let Some(parts) = cstr(source).and_then(|src| split_source(src, start as i64, end as i64)) else {
        return null_mut();
    };
    let items: Vec<&[u8]> = parts.iter().map(Vec::as_slice).collect();
    glib::strv(&items)
}

/// # Safety
/// `doc` is an IpynbDoc; `parts` NULL or a NULL-terminated string array.
pub unsafe extern "C" fn ipynb_doc_split_cell(doc: *mut IpynbDoc, index: c_uint, parts: *mut *mut c_char) -> c_uint {
    let parts: Vec<Vec<u8>> = glib::strv_items(parts).iter().map(|p| p.to_vec()).collect();
    (*doc).split_cell(index, &parts)
}

/// # Safety
/// `doc` is an IpynbDoc.
pub unsafe extern "C" fn ipynb_doc_move_cell(doc: *mut IpynbDoc, from: c_uint, to: c_uint) {
    (*doc).move_cell(from, to);
}

/// # Safety
/// `doc` is an IpynbDoc.
pub unsafe extern "C" fn ipynb_doc_cell_key(doc: *const IpynbDoc, index: c_uint) -> c_uint {
    (*doc).cell_key(index)
}

/// # Safety
/// `doc` is an IpynbDoc.
pub unsafe extern "C" fn ipynb_doc_find_cell(doc: *const IpynbDoc, key: c_uint) -> c_int {
    (*doc).find_cell(key)
}

/// # Safety
/// `doc` is an IpynbDoc.
pub unsafe extern "C" fn ipynb_doc_set_execution_count(doc: *mut IpynbDoc, index: c_uint, count: c_int) {
    (*doc).set_execution_count(index, count);
}

/// A string member as lines, as nbformat stores multiline text
fn split_member(obj: &mut Node, key: &[u8]) {
    let lines = obj.get(key).filter(|n| n.kind == NodeType::String).map(|n| node_lines(glib::until_nul(n.text.as_deref().unwrap_or_default())));
    if let Some(lines) = lines {
        obj.set(key, lines);
    }
}

/// The JSON object in json as a tree
fn object_parse(json: &[u8]) -> Result<Node, gtk4::glib::Error> {
    let v = JsonValue::parse(json).map_err(|message| glib::io_error(gtk4::gio::IOErrorEnum::InvalidData, &message))?;
    if v.kind() != JSON_OBJECT {
        return Err(gtk4::glib::Error::new(gtk4::glib::FileError::Inval, "not a JSON object"));
    }
    Ok(node_from_json(&v, None))
}

impl IpynbDoc {
    /// Add an output (an nbformat output in JSON) to the code cell at index;
    /// a stream continues the stream before it
    pub fn append_output(&mut self, index: c_uint, json: &[u8]) -> Result<(), gtk4::glib::Error> {
        if self.cell(index).is_none() || self.cell_type(index) != CELL_CODE {
            return Err(gtk4::glib::Error::new(gtk4::glib::FileError::Inval, "not a code cell"));
        }
        let mut out = object_parse(json)?;
        let cell = self.cell_mut(index).expect("checked above");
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
                        return Ok(());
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
        Ok(())
    }

    /// The name of its kernel (metadata.kernelspec.name), if it says
    pub fn kernel_name(&self) -> Option<&[u8]> {
        let spec = get(self.root.get(b"metadata"), b"kernelspec");
        spec.and_then(|s| s.get(b"name")).filter(|n| n.kind == NodeType::String).and_then(|n| n.text.as_deref())
    }

    /// Set metadata.kernelspec and metadata.language_info to the JSON objects
    /// given (None, or not an object: left as they are); true when the
    /// notebook changed
    pub fn set_kernel_info(&mut self, kernelspec: Option<&[u8]>, language_info: Option<&[u8]>) -> bool {
        if self.root.get(b"metadata").map_or(true, |m| !m.is_object()) {
            self.root.set(b"metadata", node_new(NodeType::Object, None));
        }
        let meta = self.root.get_mut(b"metadata").expect("just set");
        let mut changed = false;
        for (key, value) in [(&b"kernelspec"[..], kernelspec), (b"language_info", language_info)] {
            let Some(n) = value.and_then(|v| object_parse(glib::until_nul(v)).ok()) else {
                continue;
            };
            let before = member_json(meta, key);
            meta.set(key, n);
            changed = changed || before != member_json(meta, key);
        }
        if changed {
            self.read_kernel();
        }
        changed
    }
}

/// # Safety
/// `doc` is an IpynbDoc; `json` holds len bytes; `error` NULL or a GError
/// location.
pub unsafe extern "C" fn ipynb_doc_append_output(doc: *mut IpynbDoc, index: c_uint, json: *const c_char, len: usize, error: *mut *mut c_void) -> Gboolean {
    let bytes: &[u8] = if json.is_null() || len == 0 { &[] } else { std::slice::from_raw_parts(json.cast(), len) };
    match (*doc).append_output(index, bytes) {
        Ok(()) => 1,
        Err(e) => {
            glib::set_gerror(error, e);
            0
        }
    }
}

/// # Safety
/// `doc` is an IpynbDoc.
pub unsafe extern "C" fn ipynb_doc_kernel_name(doc: *const IpynbDoc) -> *const c_char {
    match (*doc).kernel_name() {
        // The text of a node has no NUL inside
        Some(t) => {
            let mut t = t.to_vec();
            t.push(0);
            kernel_name_cache(t)
        }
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
    (*doc).set_kernel_info(cstr(kernelspec), cstr(language_info)) as Gboolean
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
}
