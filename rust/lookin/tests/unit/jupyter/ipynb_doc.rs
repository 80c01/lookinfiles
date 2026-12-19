//! ipynb_doc: notebooks held for editing.

use crate::support::Suite;
use std::cell::RefCell;
use lookin::jupyter::ipynb_doc::*;
use lookin::jupyter::ipynb_doc_outputs::*;
use std::ffi::{c_int, c_uint};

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

/// The text of an output, as UTF-8
trait OutputText {
    fn text(&self) -> Option<&str>;
}

impl OutputText for IpynbOutput {
    fn text(&self) -> Option<&str> {
        self.text.as_deref().map(|t| std::str::from_utf8(t).unwrap())
    }
}

/// A notebook
struct Nb(RefCell<Box<IpynbDoc>>);

fn parse(text: &[u8]) -> Result<Nb, glib::Error> {
    IpynbDoc::parse(text).map(|d| Nb(RefCell::new(d)))
}

impl Nb {
    fn new() -> Self {
        Nb(RefCell::new(IpynbDoc::new()))
    }
    fn doc(&self) -> std::cell::Ref<'_, Box<IpynbDoc>> {
        self.0.borrow()
    }
    fn doc_mut(&self) -> std::cell::RefMut<'_, Box<IpynbDoc>> {
        self.0.borrow_mut()
    }
    fn json(&self) -> String {
        String::from_utf8(self.doc().to_json()).unwrap()
    }
    fn n_cells(&self) -> c_uint {
        self.doc().n_cells() as c_uint
    }
    fn cell_type(&self, i: c_uint) -> c_int {
        self.doc().cell_type(i)
    }
    fn source(&self, i: c_uint) -> Option<String> {
        Some(String::from_utf8(self.doc().source(i)).unwrap())
    }
    fn set_source(&self, i: c_uint, s: &str) {
        self.doc_mut().set_source(i, s.as_bytes());
    }
    fn set_type(&self, i: c_uint, t: c_int) {
        self.doc_mut().set_type(i, t);
    }
    fn count(&self, i: c_uint) -> c_int {
        self.doc().execution_count(i)
    }
    fn set_count(&self, i: c_uint, n: c_int) {
        self.doc_mut().set_execution_count(i, n);
    }
    fn outputs(&self, i: c_uint, max_lines: c_uint) -> Outputs {
        Outputs(ipynb_doc_cell_outputs(&self.doc(), i, max_lines))
    }
    fn insert(&self, i: c_uint, t: c_int) -> c_uint {
        self.doc_mut().insert_cell(i, t)
    }
    fn key(&self, i: c_uint) -> c_uint {
        self.doc().cell_key(i)
    }
    fn find(&self, key: c_uint) -> c_int {
        self.doc().find_cell(key)
    }
    fn move_cell(&self, from: c_uint, to: c_uint) {
        self.doc_mut().move_cell(from, to);
    }
    fn append_output(&self, i: c_uint, json: &str) -> bool {
        self.doc_mut().append_output(i, json.as_bytes()).is_ok()
    }
    fn take(&self, i: c_uint) -> Option<IpynbCell> {
        self.doc_mut().take_cell(i)
    }
    fn put(&self, i: c_uint, cell: IpynbCell) -> c_uint {
        self.doc_mut().put_cell(i, cell)
    }
    fn copy(&self, i: c_uint) -> Option<IpynbCell> {
        self.doc().copy_cell(i)
    }
    fn paste(&self, i: c_uint, cell: &IpynbCell) -> c_uint {
        self.doc_mut().paste_cell(i, cell)
    }
}

/// The outputs of a cell
struct Outputs(Vec<IpynbOutput>);

impl Outputs {
    fn len(&self) -> usize {
        self.0.len()
    }
    fn get(&self, i: usize) -> &IpynbOutput {
        &self.0[i]
    }
}

fn load_fixture() -> (Nb, Vec<u8>) {
    let text = std::fs::read(FIXTURE).unwrap();
    (parse(&text).expect("a notebook"), text)
}

/// A notebook written by Jupyter is written back byte for byte
fn roundtrip() {
    let (doc, text) = load_fixture();
    assert_eq!(doc.json().as_bytes(), &text[..]);
}

fn read_cells() {
    let (doc, _text) = load_fixture();
    assert_eq!(doc.doc().language().map(|s| s.to_str().unwrap()), Some("python"));
    assert_eq!(doc.doc().file_extension().map(|s| s.to_str().unwrap()), Some(".py"));
    assert_eq!(doc.doc().kernel().map(|s| s.to_str().unwrap()), Some("Python 3"));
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
    assert!(o.result);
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
    {
        assert!(doc.doc_mut().clear_outputs(u32::MAX));
        assert!(!doc.doc_mut().clear_outputs(1));
        assert_eq!(doc.count(1), -1);
        assert_eq!(doc.outputs(1, 0).len(), 0);

        let at = doc.insert(99, IPYNB_CELL_RAW as c_int);
        assert_eq!(at, 2);
        assert_eq!(doc.cell_type(2), (IPYNB_CELL_RAW as c_int));
        doc.set_source(2, "raw");
        doc.move_cell(2, 0);
        assert_eq!(doc.source(0).as_deref(), Some("raw"));
        // Taken out and put back: the same cell
        let cell = doc.take(0).expect("a cell");
        assert_eq!(doc.n_cells(), 2);
        assert_eq!(doc.put(1, cell), 1);
        assert_eq!(doc.source(1).as_deref(), Some("raw"));
        assert!(doc.take(9).is_none());
        drop(doc.take(1));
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
    let again = parse(out.as_bytes()).expect("read back");
    assert_eq!(again.cell_type(0), (IPYNB_CELL_CODE as c_int));
    drop(again);
    drop(doc);

    let v3 = b"{\"nbformat\": 3, \"worksheets\": []}";
    assert!(parse(v3).is_err());
    assert!(parse(b"[1, 2").is_err());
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
    let doc = parse(nb.as_bytes()).expect("a notebook");
    {
        let outs = doc.outputs(0, 3);
        assert_eq!(outs.len(), 5);
        let o = outs.get(0);
        assert_eq!(o.kind, IPYNB_OUTPUT_ERROR);
        assert!(o.text().unwrap().starts_with("line 0\nline 1\nline 2\n… (7 more lines)"));
        let o = outs.get(1);
        assert_eq!(o.kind, IPYNB_OUTPUT_IMAGE);
        assert_eq!(o.mime.as_deref(), Some(&b"image/png"[..]));
        assert_eq!(o.image.as_ref().unwrap().len(), 4);
        assert_eq!(&o.image.as_ref().unwrap()[..], b"\x89PNG");
        let o = outs.get(2);
        assert_eq!(o.kind, IPYNB_OUTPUT_HTML);
        assert_eq!(o.text(), Some("<b>x</b>"));
        let o = outs.get(3);
        assert_eq!(o.kind, IPYNB_OUTPUT_MATH);
        assert_eq!(o.text(), Some("\\displaystyle \\frac{1}{x}"));
        assert!(o.result);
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
    let doc = parse(NB.as_bytes()).expect("a notebook");
    let outs = doc.outputs(0, 0);
    assert_eq!(outs.len(), 4);
    let o = outs.get(0); // a DataFrame
    assert_eq!(o.kind, IPYNB_OUTPUT_HTML);
    assert_eq!(o.text(), Some("<table></table>"));
    assert!(o.result);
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
    let cell = doc.take(0).expect("a cell");
    assert_eq!(doc.find(k1), -1);
    doc.put(2, cell);
    assert_eq!(doc.find(k1), 2);
    assert_eq!(doc.find(0), -1);
}

fn split_source(s: &str, start: i64, end: i64) -> Option<Vec<Vec<u8>>> {
    lookin::jupyter::ipynb_doc::split_source(s.as_bytes(), start, end)
}

/// The parts as text
fn list(parts: &[Vec<u8>]) -> Vec<&str> {
    parts.iter().map(|p| std::str::from_utf8(p).unwrap()).collect()
}

fn split() {
    // At the cursor, end newlines dropped; around a selection; nothing to split
    let p = split_source("a = 1\n\nb = 2\n", 6, 6).expect("parts");
    assert_eq!(list(&p), ["a = 1", "b = 2"]);
    drop(p);
    let p = split_source("é1\né2\né3", 3, 5).expect("parts");
    assert_eq!(list(&p), ["é1", "é2", "é3"]);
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
    assert_eq!(doc.doc_mut().split_cell(0, &p), 1);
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
    {
        let copy = doc.copy(0).expect("a copy");
        assert!(doc.copy(5).is_none());
        // Pasted twice: two new cells, each its own key and id, outputs kept
        assert_eq!(doc.paste(1, &copy), 1);
        assert_eq!(doc.paste(9, &copy), 2);
    }
    assert_eq!(doc.n_cells(), 3);
    assert_source(&doc, 2, "x = 1");
    assert_eq!(doc.count(1), 4);
    assert_eq!(doc.key(0), key);
    assert_ne!(doc.key(1), key);
    assert_ne!(doc.key(2), doc.key(1));
    let ids = glib::Regex::split_simple("\"id\": \"", &doc.json(), glib::RegexCompileFlags::empty(), glib::RegexMatchFlags::empty())
        .iter()
        .map(|s| s.to_string())
        .collect::<Vec<_>>();
    assert_eq!(ids.len(), 4); // three ids
    assert_ne!(ids[1], ids[2]);
    let head = |s: &str| s.as_bytes()[..s.len().min(8)].to_vec();
    assert!(!(head(&ids[1]) == head(&ids[2]) || head(&ids[2]) == head(&ids[3]) || head(&ids[1]) == head(&ids[3])));
    // A copy put back in place of its cell keeps the key
    {
        let copy = doc.copy(0).expect("a copy");
        doc.doc_mut().remove_cell(0);
        doc.put(0, copy);
    }
    assert_eq!(doc.find(key), 0);
}

fn merge_cells(doc: &Nb, first: c_uint, last: c_uint) -> bool {
    doc.doc_mut().merge_cells(first, last)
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
    let doc = parse(text.as_bytes()).expect("a notebook");
    assert!(merge_cells(&doc, 0, 1));
    assert_source(&doc, 0, "# A\n\n![](attachment:p.png)");
    assert!(doc.json().contains("\"p.png\""));
    // Pasted in a notebook without ids: none added
    {
        let copy = doc.copy(0).expect("a copy");
        doc.paste(1, &copy);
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
    assert!(doc.append_output(0, s1));
    assert!(doc.append_output(0, s2));
    assert!(doc.append_output(0, r));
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

    assert!(doc.doc_mut().append_output(0, b"[1]").is_err());
    doc.set_type(0, IPYNB_CELL_MARKDOWN as c_int);
    assert!(doc.doc_mut().append_output(0, s1.as_bytes()).is_err());
}

fn kernel_info() {
    let doc = Nb::new();
    {
        assert!(doc.doc().kernel_name().is_none());
        let spec = b"{\"display_name\": \"Python 3 (ipykernel)\", \"language\": \"python\", \"name\": \"python3\"}";
        let info = b"{\"file_extension\": \".py\", \"name\": \"python\", \"version\": \"3.12.1\"}";
        assert!(doc.doc_mut().set_kernel_info(Some(spec), Some(info)));
        assert!(!doc.doc_mut().set_kernel_info(Some(spec), Some(info)));
        assert_eq!(doc.doc().kernel_name(), Some(&b"python3"[..]));
        assert_eq!(doc.doc().kernel().map(|s| s.to_str().unwrap()), Some("Python 3 (ipykernel)"));
        assert_eq!(doc.doc().file_extension().map(|s| s.to_str().unwrap()), Some(".py"));
    }
    assert!(doc.json().contains(" \"metadata\": {\n  \"kernelspec\": {\n   \"display_name\": \"Python 3 (ipykernel)\",\n"));
}

fn cell_markdown() {
    let nb = "{\"cells\": [{\"cell_type\": \"markdown\", \"metadata\": {}, \"source\": [\"![p](attachment:shot.png)\"], \
              \"attachments\": {\"shot.png\": {\"image/png\": \"iVBORw==\\n\"}}}], \
              \"metadata\": {}, \"nbformat\": 4, \"nbformat_minor\": 5}";
    let doc = parse(nb.as_bytes()).expect("a notebook");
    let md = Some(String::from_utf8(doc.doc().cell_markdown(0)).unwrap());
    assert_eq!(md.as_deref(), Some("![p](data:image/png;base64,iVBORw==)"));
    assert_eq!(doc.source(0).as_deref(), Some("![p](attachment:shot.png)"));
}
