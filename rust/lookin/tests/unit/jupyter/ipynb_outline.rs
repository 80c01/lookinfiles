//! ipynb_outline: the tagbar of a notebook tab.

use crate::support::Suite;
use lookin::code::code_outline_tree::{code_outline_entry_at_line, CodeOutlineEntry};
use lookin::jupyter::ipynb_doc::*;
use lookin::jupyter::ipynb_outline::*;
use std::cell::RefCell;
use std::ffi::{c_int, c_uint};

pub const SUITE: Suite = Suite {
    name: "ipynb_outline",
    display: false,
    cases: &[
        ("headings", headings),
        ("same", same),
        ("empty", empty),
        ("levels", levels),
        ("sections", sections),
        ("flags", flags),
        ("older_collapsed", older_collapsed),
    ],
    ..Suite::BASE
};

// IpynbCellType and IpynbCellFlag of jupyter/ipynb_doc.rs
use lookin::jupyter::ipynb_doc::{
    IPYNB_CELL_CODE, IPYNB_CELL_MARKDOWN, IPYNB_CELL_RAW, IPYNB_FLAG_HEADING_COLLAPSED, IPYNB_FLAG_OUTPUTS_HIDDEN,
    IPYNB_FLAG_SOURCE_HIDDEN,
};

/// A notebook
struct Nb(RefCell<Box<IpynbDoc>>);

impl Nb {
    fn set_source(&self, i: c_uint, s: &str) {
        self.0.borrow_mut().set_source(i, s.as_bytes());
    }
    fn insert(&self, i: c_uint, t: c_int) -> c_uint {
        self.0.borrow_mut().insert_cell(i, t)
    }
    fn headings(&self) -> Headings {
        Headings(ipynb_outline_headings(Some(&self.0.borrow())))
    }
    fn level(&self, i: c_uint) -> c_uint {
        ipynb_outline_cell_level(Some(&self.0.borrow()), i)
    }
    fn flag(&self, i: c_uint, flag: c_int) -> bool {
        self.0.borrow().cell_flag(i, flag)
    }
    fn set_flag(&self, i: c_uint, flag: c_int, on: bool) -> bool {
        self.0.borrow_mut().set_cell_flag(i, flag, on)
    }
    fn json(&self) -> String {
        String::from_utf8(self.0.borrow().to_json()).unwrap()
    }
}

fn parse(text: &str) -> Nb {
    Nb(RefCell::new(IpynbDoc::parse(text.as_bytes()).expect("a notebook")))
}

/// Headings (CodeOutlineEntry)
struct Headings(Vec<CodeOutlineEntry>);

impl Headings {
    fn len(&self) -> u32 {
        self.0.len() as u32
    }
    fn get(&self, i: u32) -> &CodeOutlineEntry {
        assert!(i < self.len());
        &self.0[i as usize]
    }
    fn at_line(&self, line: c_int) -> c_int {
        code_outline_entry_at_line(&self.0, line)
    }
}

fn same_as(a: Option<&Headings>, b: Option<&Headings>) -> bool {
    // None: no headings
    ipynb_outline_same(a.map_or(&[], |h| &h.0), b.map_or(&[], |h| &h.0))
}

fn sample() -> Nb {
    let doc = Nb(RefCell::new(IpynbDoc::new())); // one empty code cell
    doc.set_source(0, "# Not a heading: code");
    let md = doc.insert(1, IPYNB_CELL_MARKDOWN as c_int);
    doc.set_source(md, "# Intro\nSome text\n\n## Data\n");
    let code = doc.insert(2, IPYNB_CELL_CODE as c_int);
    doc.set_source(code, "x = 1");
    let setext = doc.insert(3, IPYNB_CELL_MARKDOWN as c_int);
    doc.set_source(setext, "Results\n=======\n```\n# fenced\n```");
    doc.insert(4, IPYNB_CELL_RAW as c_int);
    doc.set_source(4, "# raw");
    doc
}

fn name(e: &CodeOutlineEntry) -> Option<&str> {
    Some(&e.name)
}

fn headings() {
    let doc = sample();
    let h = doc.headings();
    assert_eq!(h.len(), 3);
    let e = h.get(0);
    assert_eq!(name(e), Some("Intro"));
    assert_eq!(e.level, 1);
    assert_eq!(e.line, 1);
    assert_eq!(e.column, 0);
    let e = h.get(1);
    assert_eq!(name(e), Some("Data"));
    assert_eq!(e.level, 2);
    assert_eq!(e.line, 1);
    assert_eq!(e.column, 3);
    let e = h.get(2);
    assert_eq!(name(e), Some("Results"));
    assert_eq!(e.level, 1);
    assert_eq!(e.line, 3);
    // The current cell finds its heading
    assert_eq!(h.at_line(0), -1);
    assert_eq!(h.at_line(2), 1);
    assert_eq!(h.at_line(4), 2);
}

fn same() {
    let doc = sample();
    let a = doc.headings();
    let b = doc.headings();
    assert!(same_as(Some(&a), Some(&b)));
    drop(b);
    // Moving a cell moves its headings
    doc.0.borrow_mut().move_cell(2, 0);
    let b = doc.headings();
    assert!(!same_as(Some(&a), Some(&b)));
    drop(b);
    doc.set_source(1, "plain text");
    doc.set_source(2, "plain text");
    let b = doc.headings();
    assert_eq!(b.len(), 1);
    assert!(!same_as(Some(&a), Some(&b)));
    drop(b);
    assert!(same_as(None, None));
}

fn empty() {
    let h = Headings(ipynb_outline_headings(None));
    assert_eq!(h.len(), 0);
}

fn levels() {
    let doc = sample();
    assert_eq!(doc.level(0), 0); // code
    assert_eq!(doc.level(1), 1); // # and ##: the highest
    assert_eq!(doc.level(2), 0);
    assert_eq!(doc.level(3), 1); // Setext
    assert_eq!(doc.level(4), 0); // raw
    doc.set_source(1, "Plain text");
    assert_eq!(doc.level(1), 0);
    doc.set_source(1, "### Deep\n## Less deep");
    assert_eq!(doc.level(1), 2);
}

fn section_end(levels: &[c_uint], index: c_uint) -> c_uint {
    ipynb_outline_section_end(levels, index)
}

fn hidden_of(levels: &[c_uint], collapsed: &[bool; 8]) -> [bool; 8] {
    let mut hidden = [false; 8];
    let n = levels.len();
    ipynb_outline_hidden(levels, &collapsed[..n], &mut hidden[..n]);
    hidden
}

fn sections() {
    // # A, code, ## B, code, ### C, code, # D, code
    let levels: [c_uint; 8] = [1, 0, 2, 0, 3, 0, 1, 0];
    assert_eq!(section_end(&levels, 0), 6);
    assert_eq!(section_end(&levels, 2), 6);
    assert_eq!(section_end(&levels, 4), 6);
    assert_eq!(section_end(&levels, 6), 8);
    assert_eq!(section_end(&levels, 1), 2); // no section
    assert_eq!(section_end(&levels, 9), 8);

    let mut collapsed = [false; 8];
    let hidden = hidden_of(&levels, &collapsed);
    for h in hidden {
        assert!(!h);
    }

    collapsed[2] = true; // ## B: hides code, ### C, code
    assert_eq!(hidden_of(&levels, &collapsed), [false, false, false, true, true, true, false, false]);

    collapsed[0] = true; // # A as well: everything up to # D
    collapsed[1] = true; // a flag on a cell without headings does nothing
    assert_eq!(hidden_of(&levels, &collapsed), [false, true, true, true, true, true, false, false]);
}

fn flags() {
    let doc = sample();
    let before = doc.json();
    assert!(!doc.flag(1, IPYNB_FLAG_HEADING_COLLAPSED as c_int));
    // Each flag goes on its type of cell only
    assert!(!doc.set_flag(0, IPYNB_FLAG_HEADING_COLLAPSED as c_int, true));
    assert!(!doc.set_flag(1, IPYNB_FLAG_OUTPUTS_HIDDEN as c_int, true));
    assert!(doc.set_flag(1, IPYNB_FLAG_HEADING_COLLAPSED as c_int, true));
    assert!(!doc.set_flag(1, IPYNB_FLAG_HEADING_COLLAPSED as c_int, true));
    assert!(doc.flag(1, IPYNB_FLAG_HEADING_COLLAPSED as c_int));
    assert!(doc.set_flag(2, IPYNB_FLAG_OUTPUTS_HIDDEN as c_int, true));
    assert!(doc.flag(2, IPYNB_FLAG_OUTPUTS_HIDDEN as c_int));
    let json = doc.json();
    assert!(json.contains("\"jp-MarkdownHeadingCollapsed\": true"));
    assert!(json.contains("\"outputs_hidden\": true"));
    assert!(json.contains("\"collapsed\": true"));
    // Read back as saved
    let again = parse(&json);
    assert!(again.flag(1, IPYNB_FLAG_HEADING_COLLAPSED as c_int));
    assert!(again.flag(2, IPYNB_FLAG_OUTPUTS_HIDDEN as c_int));
    drop(again);
    // The source too, beside the outputs in "jupyter"
    assert!(!doc.set_flag(1, IPYNB_FLAG_SOURCE_HIDDEN as c_int, true));
    assert!(doc.set_flag(2, IPYNB_FLAG_SOURCE_HIDDEN as c_int, true));
    assert!(doc.flag(2, IPYNB_FLAG_SOURCE_HIDDEN as c_int));
    assert!(doc.json().contains("\"source_hidden\": true"));
    assert!(doc.set_flag(2, IPYNB_FLAG_SOURCE_HIDDEN as c_int, false));
    assert!(doc.flag(2, IPYNB_FLAG_OUTPUTS_HIDDEN as c_int)); // left alone
                                                              // Cleared: the notebook as it was
    assert!(doc.set_flag(1, IPYNB_FLAG_HEADING_COLLAPSED as c_int, false));
    assert!(doc.set_flag(2, IPYNB_FLAG_OUTPUTS_HIDDEN as c_int, false));
    assert!(!doc.set_flag(2, IPYNB_FLAG_OUTPUTS_HIDDEN as c_int, false));
    assert_eq!(doc.json(), before);
}

fn older_collapsed() {
    let text = "{\"cells\": [{\"cell_type\": \"code\", \"metadata\": {\"collapsed\": true},\
                \x20\"source\": [], \"outputs\": [], \"execution_count\": null}],\
                \x20\"metadata\": {}, \"nbformat\": 4, \"nbformat_minor\": 2}";
    let doc = parse(text);
    assert!(doc.flag(0, IPYNB_FLAG_OUTPUTS_HIDDEN as c_int));
    assert!(doc.set_flag(0, IPYNB_FLAG_OUTPUTS_HIDDEN as c_int, false));
    assert!(!doc.flag(0, IPYNB_FLAG_OUTPUTS_HIDDEN as c_int));
}
