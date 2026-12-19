//! ipynb_doc: notebooks held for editing.

use crate::support::{borrowed, cstr, owned, Suite};
use glib::ffi::{g_bytes_get_data, g_bytes_get_size, g_error_free, g_ptr_array_unref, g_regex_split_simple, g_strfreev, g_strv_length, GBytes, GError, GPtrArray};
use lookin::jupyter::ipynb_doc::*;
use lookin::jupyter::ipynb_doc_outputs::*;
use std::ffi::{c_char, c_int, c_uint};
use std::ptr::null_mut;

pub const SUITE: Suite = Suite {
    name: "ipynb_doc",
    display: false,
    cases: &[
        ("roundtrip", roundtrip),
        ("read_cells", read_cells),
        ("edit", edit),
        ("cells_and_outputs", cells_and_outputs),
        ("new_and_invalid", new_and_invalid),
        ("long_output_and_image", long_output_and_image),
        ("rich_outputs", rich_outputs),
        ("keys", keys),
        ("split", split),
        ("copy_paste", copy_paste),
        ("merge", merge),
        ("append_outputs", append_outputs),
        ("kernel_info", kernel_info),
        ("cell_markdown", cell_markdown),
    ],
    ..Suite::BASE
};

const FIXTURE: &str = "tests/fixtures/jupyter/roundtrip.ipynb";

// IpynbCellType and IpynbOutputKind of jupyter/ipynb_doc.rs
use lookin::jupyter::ipynb_doc::{IPYNB_CELL_CODE, IPYNB_CELL_MARKDOWN, IPYNB_CELL_RAW, IPYNB_OUTPUT_ERROR,
                                 IPYNB_OUTPUT_HTML, IPYNB_OUTPUT_IMAGE, IPYNB_OUTPUT_MARKDOWN,
                                 IPYNB_OUTPUT_MATH, IPYNB_OUTPUT_TEXT};

/// IpynbOutput of ipynb_doc.rs (its Rust fields are crate-private)
#[repr(C)]
struct Output {
    kind: c_int,
    result: c_int,
    text: *mut c_char,
    image: *mut GBytes,
    mime: *mut c_char,
}

impl Output {
    fn text(&self) -> Option<&str> {
        // SAFETY: NULL or the output's text
        unsafe { borrowed(self.text) }
    }
}

/// A notebook, freed with it
struct Nb(*mut IpynbDoc);

impl Drop for Nb {
    fn drop(&mut self) {
        // SAFETY: a notebook of ours, freed once
        unsafe { ipynb_doc_free(self.0) };
    }
}

fn parse(text: &[u8], error: Option<&mut *mut GError>) -> Option<Nb> {
    // SAFETY: len bytes; NULL or an error slot of ours; the notebook handed over
    let d = unsafe { ipynb_doc_parse(text.as_ptr().cast(), text.len(), error.map_or(null_mut(), |e| (e as *mut *mut GError).cast())) };
    (!d.is_null()).then(|| Nb(d))
}

fn clear_error(e: &mut *mut GError) {
    assert!(!e.is_null());
    // SAFETY: the error of ours
    unsafe { g_error_free(*e) };
    *e = null_mut();
}

impl Nb {
    fn new() -> Self {
        Nb(ipynb_doc_new())
    }
    fn json(&self) -> String {
        // SAFETY: a live notebook; the text handed over
        unsafe { owned(ipynb_doc_to_json(self.0)) }.unwrap()
    }
    fn n_cells(&self) -> c_uint {
        // SAFETY: a live notebook
        unsafe { ipynb_doc_n_cells(self.0) }
    }
    fn cell_type(&self, i: c_uint) -> c_int {
        // SAFETY: a live notebook
        unsafe { ipynb_doc_cell_type(self.0, i) }
    }
    fn source(&self, i: c_uint) -> Option<String> {
        // SAFETY: a live notebook; the text handed over
        unsafe { owned(ipynb_doc_cell_source(self.0, i)) }
    }
    fn set_source(&self, i: c_uint, s: &str) {
        let c = cstr(s);
        // SAFETY: a live notebook; a C string
        unsafe { ipynb_doc_set_source(self.0, i, c.as_ptr()) };
    }
    fn set_type(&self, i: c_uint, t: c_int) {
        // SAFETY: a live notebook
        unsafe { ipynb_doc_set_type(self.0, i, t) };
    }
    fn count(&self, i: c_uint) -> c_int {
        // SAFETY: a live notebook
        unsafe { ipynb_doc_cell_execution_count(self.0, i) }
    }
    fn set_count(&self, i: c_uint, n: c_int) {
        // SAFETY: a live notebook
        unsafe { ipynb_doc_set_execution_count(self.0, i, n) };
    }
    fn outputs(&self, i: c_uint, max_lines: c_uint) -> Outputs {
        // SAFETY: a live notebook; the array handed over
        Outputs(unsafe { ipynb_doc_cell_outputs(self.0, i, max_lines).cast() })
    }
    fn insert(&self, i: c_uint, t: c_int) -> c_uint {
        // SAFETY: a live notebook
        unsafe { ipynb_doc_insert_cell(self.0, i, t) }
    }
    fn key(&self, i: c_uint) -> c_uint {
        // SAFETY: a live notebook
        unsafe { ipynb_doc_cell_key(self.0, i) }
    }
    fn find(&self, key: c_uint) -> c_int {
        // SAFETY: a live notebook
        unsafe { ipynb_doc_find_cell(self.0, key) }
    }
    fn move_cell(&self, from: c_uint, to: c_uint) {
        // SAFETY: a live notebook
        unsafe { ipynb_doc_move_cell(self.0, from, to) };
    }
    fn str_of<'a>(&self, p: *const c_char) -> Option<&'a str> {
        // SAFETY: NULL or a string the notebook keeps
        unsafe { borrowed(p) }
    }
    fn append_output(&self, i: c_uint, json: &str, error: Option<&mut *mut GError>) -> bool {
        // SAFETY: a live notebook; len bytes; NULL or an error slot of ours
        unsafe { ipynb_doc_append_output(self.0, i, json.as_ptr().cast(), json.len(), error.map_or(null_mut(), |e| (e as *mut *mut GError).cast())) != 0 }
    }
}

/// The outputs of a cell, unreffed with it
struct Outputs(*mut GPtrArray);

impl Drop for Outputs {
    fn drop(&mut self) {
        // SAFETY: our reference
        unsafe { g_ptr_array_unref(self.0) };
    }
}

impl Outputs {
    fn len(&self) -> usize {
        // SAFETY: a live array
        unsafe { (*self.0).len as usize }
    }
    fn get(&self, i: usize) -> &Output {
        assert!(i < self.len());
        // SAFETY: a live array of IpynbOutput
        unsafe { &*(*(*self.0).pdata.add(i) as *const Output) }
    }
}

fn load_fixture() -> (Nb, Vec<u8>) {
    let text = std::fs::read(FIXTURE).unwrap();
    let mut error = null_mut();
    let doc = parse(&text, Some(&mut error));
    assert!(error.is_null());
    (doc.expect("a notebook"), text)
}

/// A notebook written by Jupyter is written back byte for byte
fn roundtrip() {
    let (doc, text) = load_fixture();
    assert_eq!(doc.json().as_bytes(), &text[..]);
}

fn read_cells() {
    let (doc, _text) = load_fixture();
    // SAFETY: a live notebook
    unsafe {
        assert_eq!(doc.str_of(ipynb_doc_language(doc.0)), Some("python"));
        assert_eq!(doc.str_of(ipynb_doc_file_extension(doc.0)), Some(".py"));
        assert_eq!(doc.str_of(ipynb_doc_kernel(doc.0)), Some("Python 3"));
    }
    assert_eq!(doc.n_cells(), 2);
    assert_eq!(doc.cell_type(0), (IPYNB_CELL_MARKDOWN as c_int));
    assert_eq!(doc.cell_type(1), (IPYNB_CELL_CODE as c_int));
    assert_eq!(doc.source(0).as_deref(), Some("# Titre é\n\"quoted\" \\ tab\there"));
    assert_eq!(doc.count(0), -1);
    assert_eq!(doc.count(1), 3);

    let outs = doc.outputs(1, 0);
    assert_eq!(outs.len(), 3);
    let o = outs.get(0);
    assert_eq!(o.kind, IPYNB_OUTPUT_TEXT);
    assert_eq!(o.text(), Some("hello\nworld"));
    let o = outs.get(1);
    assert!(o.result != 0);
    assert_eq!(o.text(), Some("42"));
    let o = outs.get(2);
    assert_eq!(o.kind, IPYNB_OUTPUT_ERROR);
    assert_eq!(o.text(), Some("ZeroDivisionError: division by zero"));
}

fn edit() {
    let (doc, _text) = load_fixture();
    doc.set_source(1, "a = 1\nb = 2\n");
    assert!(doc.json().contains("   \"source\": [\n    \"a = 1\\n\",\n    \"b = 2\\n\"\n   ]\n"));

    // Empty source: an empty list
    doc.set_source(0, "");
    assert!(doc.json().contains("\"metadata\": {},\n   \"source\": []\n  },"));

    // Code to Markdown: no outputs nor execution count; and back
    doc.set_type(1, IPYNB_CELL_MARKDOWN as c_int);
    let out = doc.json();
    assert!(!out.contains("\"outputs\""));
    assert!(!out.contains("\"execution_count\""));
    doc.set_type(1, IPYNB_CELL_CODE as c_int);
    let out = doc.json();
    assert!(out.contains(
        "   \"cell_type\": \"code\",\n   \"execution_count\": null,\n   \"id\": \"e5f6a7b8\",\n\
         \x20  \"metadata\": {\n"
    ));
    assert!(out.contains("   \"outputs\": [],\n   \"source\": ["));
}

fn cells_and_outputs() {
    let (doc, _text) = load_fixture();
    // SAFETY: a live notebook; cells taken out handed over, freed or put back
    unsafe {
        assert!(ipynb_doc_clear_outputs(doc.0, u32::MAX) != 0);
        assert!(ipynb_doc_clear_outputs(doc.0, 1) == 0);
        assert_eq!(doc.count(1), -1);
        assert_eq!(doc.outputs(1, 0).len(), 0);

        let at = doc.insert(99, IPYNB_CELL_RAW as c_int);
        assert_eq!(at, 2);
        assert_eq!(doc.cell_type(2), (IPYNB_CELL_RAW as c_int));
        doc.set_source(2, "raw");
        doc.move_cell(2, 0);
        assert_eq!(doc.source(0).as_deref(), Some("raw"));
        // Taken out and put back: the same cell
        let cell = ipynb_doc_take_cell(doc.0, 0);
        assert!(!cell.is_null());
        assert_eq!(doc.n_cells(), 2);
        assert_eq!(ipynb_doc_put_cell(doc.0, 1, cell), 1);
        assert_eq!(doc.source(1).as_deref(), Some("raw"));
        assert!(ipynb_doc_take_cell(doc.0, 9).is_null());
        ipynb_cell_free(ipynb_doc_take_cell(doc.0, 1));
        assert_eq!(doc.n_cells(), 2);
        assert_eq!(doc.cell_type(0), (IPYNB_CELL_MARKDOWN as c_int));
    }
}

fn new_and_invalid() {
    let doc = Nb::new();
    assert_eq!(doc.n_cells(), 1);
    let out = doc.json();
    assert!(out.starts_with(
        "{\n \"cells\": [\n  {\n   \"cell_type\": \"code\",\n\
         \x20  \"execution_count\": null,\n   \"id\": \""
    ));
    assert!(out.ends_with("\"metadata\": {},\n \"nbformat\": 4,\n \"nbformat_minor\": 5\n}\n"));
    // What it writes reads back
    let again = parse(out.as_bytes(), None).expect("read back");
    assert_eq!(again.cell_type(0), (IPYNB_CELL_CODE as c_int));
    drop(again);
    drop(doc);

    let mut error = null_mut();
    let v3 = b"{\"nbformat\": 3, \"worksheets\": []}";
    assert!(parse(v3, Some(&mut error)).is_none());
    clear_error(&mut error);
    assert!(parse(b"[1, 2", Some(&mut error)).is_none());
    clear_error(&mut error);
}

fn bytes_of<'a>(b: *mut GBytes) -> &'a [u8] {
    // SAFETY: a live GBytes
    unsafe {
        let n = g_bytes_get_size(b);
        std::slice::from_raw_parts(g_bytes_get_data(b, null_mut()) as *const u8, n)
    }
}

fn long_output_and_image() {
    let mut nb = String::from(
        "{\"nbformat\": 4, \"nbformat_minor\": 2, \"metadata\": {}, \"cells\": [\
         {\"cell_type\": \"code\", \"source\": \"\", \"outputs\": [\
         {\"output_type\": \"stream\", \"name\": \"stderr\", \"text\": \"",
    );
    for i in 0..10 {
        nb.push_str(&format!("line {i}\\n"));
    }
    nb.push_str(
        "\"}, {\"output_type\": \"display_data\", \"data\": {\"image/png\": \"iVBO\\nRw==\\n\", \
         \"text/plain\": \"<Figure>\"}}, \
         {\"output_type\": \"display_data\", \"data\": {\"text/html\": \"<b>x</b>\"}}, \
         {\"output_type\": \"execute_result\", \"data\": {\"text/latex\": \"$\\\\displaystyle \\\\frac{1}{x}$\", \
         \"text/plain\": \"1/x\"}}, \
         {\"output_type\": \"display_data\", \"data\": {\"text/latex\": \"\\\\begin{tabular}{l}\\\\end{tabular}\", \
         \"text/plain\": \"a table\"}}]}]}",
    );
    let doc = parse(nb.as_bytes(), None).expect("a notebook");
    {
        let outs = doc.outputs(0, 3);
        assert_eq!(outs.len(), 5);
        let o = outs.get(0);
        assert_eq!(o.kind, IPYNB_OUTPUT_ERROR);
        assert!(o.text().unwrap().starts_with("line 0\nline 1\nline 2\n… (7 more lines)"));
        let o = outs.get(1);
        assert_eq!(o.kind, IPYNB_OUTPUT_IMAGE);
        assert_eq!(doc.str_of(o.mime), Some("image/png"));
        assert_eq!(bytes_of(o.image).len(), 4);
        assert_eq!(bytes_of(o.image), b"\x89PNG");
        let o = outs.get(2);
        assert_eq!(o.kind, IPYNB_OUTPUT_HTML);
        assert_eq!(o.text(), Some("<b>x</b>"));
        let o = outs.get(3);
        assert_eq!(o.kind, IPYNB_OUTPUT_MATH);
        assert_eq!(o.text(), Some("\\displaystyle \\frac{1}{x}"));
        assert!(o.result != 0);
        let o = outs.get(4); // not a formula: its plain text
        assert_eq!(o.kind, IPYNB_OUTPUT_TEXT);
        assert_eq!(o.text(), Some("a table"));
    }
    // nbformat 4.2: new cells have no id
    doc.insert(0, IPYNB_CELL_MARKDOWN as c_int);
    assert!(doc.json().starts_with(
        "{\n \"nbformat\": 4,\n \"nbformat_minor\": 2,\n \"metadata\": {},\n\
         \x20\"cells\": [\n  {\n   \"cell_type\": \"markdown\",\n   \"metadata\": {},\n\
         \x20  \"source\": []\n  },"
    ));
}

/// The data of a rich output chosen as JupyterLab does: HTML that needs no
/// browser, then Markdown, before the plain text
fn rich_outputs() {
    const NB: &str = "{\"nbformat\": 4, \"nbformat_minor\": 5, \"metadata\": {}, \"cells\": [\
        {\"cell_type\": \"code\", \"source\": \"\", \"outputs\": [\
        {\"output_type\": \"execute_result\", \"data\": {\"text/html\": [\"<table>\", \"</table>\"], \
        \"text/plain\": \"   a\\n0  1\"}, \"metadata\": {}, \"execution_count\": 1}, \
        {\"output_type\": \"display_data\", \"data\": {\"text/html\": \"<div id=p></div><script>plot()</script>\", \
        \"text/plain\": \"Figure()\"}}, \
        {\"output_type\": \"display_data\", \"data\": {\"text/html\": \"<script>x()</script>\"}}, \
        {\"output_type\": \"display_data\", \"data\": {\"text/markdown\": \"**b**\", \
        \"text/plain\": \"<Markdown>\"}}]}]}";
    let doc = parse(NB.as_bytes(), None).expect("a notebook");
    let outs = doc.outputs(0, 0);
    assert_eq!(outs.len(), 4);
    let o = outs.get(0); // a DataFrame
    assert_eq!(o.kind, IPYNB_OUTPUT_HTML);
    assert_eq!(o.text(), Some("<table></table>"));
    assert!(o.result != 0);
    let o = outs.get(1); // scripted: its plain text
    assert_eq!(o.kind, IPYNB_OUTPUT_TEXT);
    assert_eq!(o.text(), Some("Figure()"));
    let o = outs.get(2); // scripted only: a note
    assert_eq!(o.kind, IPYNB_OUTPUT_TEXT);
    assert!(o.text().unwrap().contains("HTML"));
    let o = outs.get(3);
    assert_eq!(o.kind, IPYNB_OUTPUT_MARKDOWN);
    assert_eq!(o.text(), Some("**b**"));
}

fn keys() {
    let (doc, _text) = load_fixture();
    let k0 = doc.key(0);
    let k1 = doc.key(1);
    assert_ne!(k0, 0);
    assert_ne!(k0, k1);
    assert_eq!(doc.key(9), 0);
    let k2 = doc.key(doc.insert(0, IPYNB_CELL_CODE as c_int));
    assert_eq!(doc.find(k1), 2);
    doc.move_cell(2, 0);
    assert_eq!(doc.find(k1), 0);
    assert_eq!(doc.find(k2), 1);
    // SAFETY: a live notebook; the cell taken out put back
    unsafe {
        let cell = ipynb_doc_take_cell(doc.0, 0);
        assert_eq!(doc.find(k1), -1);
        ipynb_doc_put_cell(doc.0, 2, cell);
    }
    assert_eq!(doc.find(k1), 2);
    assert_eq!(doc.find(0), -1);
}

/// ipynb_split_source: None or its parts (the vector kept for split_cell)
struct Parts(*mut *mut c_char);

impl Drop for Parts {
    fn drop(&mut self) {
        // SAFETY: NULL or a vector of ours
        unsafe { g_strfreev(self.0) };
    }
}

impl Parts {
    fn list(&self) -> Vec<&str> {
        // SAFETY: a NULL-terminated vector
        unsafe { (0..g_strv_length(self.0) as usize).map(|i| borrowed(*self.0.add(i)).unwrap()).collect() }
    }
}

fn split_source(s: &str, start: i64, end: i64) -> Option<Parts> {
    let c = cstr(s);
    // SAFETY: a C string; the vector handed over
    let p = unsafe { ipynb_split_source(c.as_ptr(), start as _, end as _) };
    (!p.is_null()).then(|| Parts(p))
}

fn split() {
    // At the cursor, end newlines dropped; around a selection; nothing to split
    let p = split_source("a = 1\n\nb = 2\n", 6, 6).expect("parts");
    assert_eq!(p.list(), ["a = 1", "b = 2"]);
    drop(p);
    let p = split_source("é1\né2\né3", 3, 5).expect("parts");
    assert_eq!(p.list(), ["é1", "é2", "é3"]);
    drop(p);
    assert!(split_source("abc", 0, 0).is_none());
    assert!(split_source("abc\n", 3, 3).is_none());
    assert!(split_source("", 0, 0).is_none());

    // The cell keeps the last part (and its key, outputs); new cells before
    let doc = Nb::new();
    doc.set_source(0, "x = 1\ny = 2");
    doc.set_count(0, 3);
    let key = doc.key(0);
    let p = split_source("x = 1\ny = 2", 6, 6).expect("parts");
    // SAFETY: a live notebook; the parts of ours
    assert_eq!(unsafe { ipynb_doc_split_cell(doc.0, 0, p.0) }, 1);
    drop(p);
    assert_eq!(doc.n_cells(), 2);
    assert_eq!(doc.source(0).as_deref(), Some("x = 1"));
    assert_eq!(doc.source(1).as_deref(), Some("y = 2"));
    assert_eq!(doc.cell_type(0), (IPYNB_CELL_CODE as c_int));
    assert_eq!(doc.count(0), -1);
    assert_eq!(doc.count(1), 3);
    assert_eq!(doc.find(key), 1);
}

/// The source of the cell at index is expected
fn assert_source(doc: &Nb, index: c_uint, expected: &str) {
    assert_eq!(doc.source(index).as_deref(), Some(expected));
}

fn copy_paste() {
    let doc = Nb::new();
    doc.set_source(0, "x = 1");
    doc.set_count(0, 4);
    let key = doc.key(0);
    // SAFETY: a live notebook; the copies of ours, freed or put back
    unsafe {
        let copy = ipynb_doc_copy_cell(doc.0, 0);
        assert!(!copy.is_null());
        assert!(ipynb_doc_copy_cell(doc.0, 5).is_null());
        // Pasted twice: two new cells, each its own key and id, outputs kept
        assert_eq!(ipynb_doc_paste_cell(doc.0, 1, copy), 1);
        assert_eq!(ipynb_doc_paste_cell(doc.0, 9, copy), 2);
        ipynb_cell_free(copy);
    }
    assert_eq!(doc.n_cells(), 3);
    assert_source(&doc, 2, "x = 1");
    assert_eq!(doc.count(1), 4);
    assert_eq!(doc.key(0), key);
    assert_ne!(doc.key(1), key);
    assert_ne!(doc.key(2), doc.key(1));
    let json = cstr(&doc.json());
    // SAFETY: C strings; the vector freed
    let ids = Parts(unsafe { g_regex_split_simple(c"\"id\": \"".as_ptr(), json.as_ptr(), 0, 0) });
    let ids = ids.list().into_iter().map(String::from).collect::<Vec<_>>();
    assert_eq!(ids.len(), 4); // three ids
    assert_ne!(ids[1], ids[2]);
    let head = |s: &str| s.as_bytes()[..s.len().min(8)].to_vec();
    assert!(!(head(&ids[1]) == head(&ids[2]) || head(&ids[2]) == head(&ids[3]) || head(&ids[1]) == head(&ids[3])));
    // A copy put back in place of its cell keeps the key
    // SAFETY: as above
    unsafe {
        let copy = ipynb_doc_copy_cell(doc.0, 0);
        ipynb_doc_remove_cell(doc.0, 0);
        ipynb_doc_put_cell(doc.0, 0, copy);
    }
    assert_eq!(doc.find(key), 0);
}

fn merge_cells(doc: &Nb, first: c_uint, last: c_uint) -> bool {
    // SAFETY: a live notebook
    unsafe { ipynb_doc_merge_cells(doc.0, first, last) != 0 }
}

fn merge() {
    let doc = Nb::new();
    doc.set_source(0, "a = 1\n");
    doc.set_count(0, 2);
    doc.set_source(doc.insert(1, IPYNB_CELL_MARKDOWN as c_int), "  \n");
    doc.set_source(doc.insert(2, IPYNB_CELL_CODE as c_int), "b = 2");
    doc.set_source(doc.insert(3, IPYNB_CELL_CODE as c_int), "c");
    let key = doc.key(0);
    assert!(!merge_cells(&doc, 1, 1));
    assert!(!merge_cells(&doc, 2, 9));
    assert!(merge_cells(&doc, 0, 2));
    assert_eq!(doc.n_cells(), 2);
    assert_source(&doc, 0, "a = 1\n\nb = 2");
    assert_source(&doc, 1, "c");
    assert_eq!(doc.cell_type(0), (IPYNB_CELL_CODE as c_int));
    assert_eq!(doc.count(0), -1);
    assert_eq!(doc.key(0), key);
    drop(doc);

    // Markdown: the attachments of the others join the first's
    let text = "{\"cells\": [\
        {\"cell_type\": \"markdown\", \"metadata\": {}, \"source\": [\"# A\"]},\
        {\"attachments\": {\"p.png\": {\"image/png\": \"iVBO\"}},\
        \x20\"cell_type\": \"markdown\", \"metadata\": {}, \"source\": [\"![](attachment:p.png)\"]}],\
        \x20\"metadata\": {}, \"nbformat\": 4, \"nbformat_minor\": 4}";
    let doc = parse(text.as_bytes(), None).expect("a notebook");
    assert!(merge_cells(&doc, 0, 1));
    assert_source(&doc, 0, "# A\n\n![](attachment:p.png)");
    assert!(doc.json().contains("\"p.png\""));
    // Pasted in a notebook without ids: none added
    // SAFETY: a live notebook; the copy of ours, freed
    unsafe {
        let copy = ipynb_doc_copy_cell(doc.0, 0);
        ipynb_doc_paste_cell(doc.0, 1, copy);
        ipynb_cell_free(copy);
    }
    assert!(!doc.json().contains("\"id\""));
}

fn append_outputs() {
    let doc = Nb::new();
    doc.set_source(0, "print(1)");
    let s1 = "{\"name\": \"stdout\", \"output_type\": \"stream\", \"text\": \"a\\nb\"}";
    let s2 = "{\"name\": \"stdout\", \"output_type\": \"stream\", \"text\": \"c\\n\"}";
    let r = "{\"data\": {\"image/png\": \"iVBORw==\", \"text/plain\": \"<Figure>\\nsize\"}, \
             \"execution_count\": 4, \"metadata\": {}, \"output_type\": \"execute_result\"}";
    assert!(doc.append_output(0, s1, None));
    assert!(doc.append_output(0, s2, None));
    assert!(doc.append_output(0, r, None));
    doc.set_count(0, 4);
    assert_eq!(doc.count(0), 4);
    {
        let outs = doc.outputs(0, 0);
        assert_eq!(outs.len(), 2);
        assert_eq!(outs.get(0).text(), Some("a\nbc"));
        assert_eq!(outs.get(1).kind, IPYNB_OUTPUT_IMAGE);
    }
    let out = doc.json();
    // Stored as Jupyter stores them: the stream joined, text split in lines,
    // base64 data as one string
    assert!(out.contains(
        "     \"name\": \"stdout\",\n     \"output_type\": \"stream\",\n\
         \x20    \"text\": [\n      \"a\\n\",\n      \"bc\\n\"\n     ]\n"
    ));
    assert!(out.contains(
        "      \"image/png\": \"iVBORw==\",\n      \"text/plain\": [\n\
         \x20      \"<Figure>\\n\",\n       \"size\"\n      ]\n"
    ));
    assert!(out.contains("   \"execution_count\": 4,\n"));

    let mut error = null_mut();
    assert!(!doc.append_output(0, "[1]", Some(&mut error)));
    clear_error(&mut error);
    doc.set_type(0, IPYNB_CELL_MARKDOWN as c_int);
    assert!(!doc.append_output(0, s1, Some(&mut error)));
    clear_error(&mut error);
}

fn kernel_info() {
    let doc = Nb::new();
    // SAFETY: a live notebook; C strings
    unsafe {
        assert!(ipynb_doc_kernel_name(doc.0).is_null());
        let spec = c"{\"display_name\": \"Python 3 (ipykernel)\", \"language\": \"python\", \"name\": \"python3\"}";
        let info = c"{\"file_extension\": \".py\", \"name\": \"python\", \"version\": \"3.12.1\"}";
        assert!(ipynb_doc_set_kernel_info(doc.0, spec.as_ptr(), info.as_ptr()) != 0);
        assert!(ipynb_doc_set_kernel_info(doc.0, spec.as_ptr(), info.as_ptr()) == 0);
        assert_eq!(doc.str_of(ipynb_doc_kernel_name(doc.0)), Some("python3"));
        assert_eq!(doc.str_of(ipynb_doc_kernel(doc.0)), Some("Python 3 (ipykernel)"));
        assert_eq!(doc.str_of(ipynb_doc_file_extension(doc.0)), Some(".py"));
    }
    assert!(doc.json().contains(" \"metadata\": {\n  \"kernelspec\": {\n   \"display_name\": \"Python 3 (ipykernel)\",\n"));
}

fn cell_markdown() {
    let nb = "{\"cells\": [{\"cell_type\": \"markdown\", \"metadata\": {}, \"source\": [\"![p](attachment:shot.png)\"], \
              \"attachments\": {\"shot.png\": {\"image/png\": \"iVBORw==\\n\"}}}], \
              \"metadata\": {}, \"nbformat\": 4, \"nbformat_minor\": 5}";
    let doc = parse(nb.as_bytes(), None).expect("a notebook");
    // SAFETY: a live notebook; the text handed over
    let md = unsafe { owned(ipynb_doc_cell_markdown(doc.0, 0)) };
    assert_eq!(md.as_deref(), Some("![p](data:image/png;base64,iVBORw==)"));
    assert_eq!(doc.source(0).as_deref(), Some("![p](attachment:shot.png)"));
}
