//! ipynb_outline: the tagbar of a notebook tab.

use crate::support::{borrowed, cstr, owned, Suite};
use lookin::code::code_outline_tree::{code_outline_entry_at_line, CodeOutlineEntry};
use lookin::glib::GPtrArray;
use lookin::jupyter::ipynb_doc::*;
use lookin::jupyter::ipynb_outline::*;
use std::ffi::{c_int, c_uint};
use std::ptr::{null, null_mut};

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

// IpynbCellType and IpynbCellFlag of src/jupyter/ipynb_doc.h
use lookin::jupyter::ipynb_doc::{IPYNB_CELL_CODE, IPYNB_CELL_MARKDOWN, IPYNB_CELL_RAW,
                                 IPYNB_FLAG_HEADING_COLLAPSED, IPYNB_FLAG_OUTPUTS_HIDDEN,
                                 IPYNB_FLAG_SOURCE_HIDDEN};

/// A notebook, freed with it
struct Nb(*mut IpynbDoc);

impl Drop for Nb {
    fn drop(&mut self) {
        // SAFETY: a notebook of ours, freed once
        unsafe { ipynb_doc_free(self.0) };
    }
}

impl Nb {
    fn set_source(&self, i: c_uint, s: &str) {
        let c = cstr(s);
        // SAFETY: a live notebook; a C string
        unsafe { ipynb_doc_set_source(self.0, i, c.as_ptr()) };
    }
    fn insert(&self, i: c_uint, t: c_int) -> c_uint {
        // SAFETY: a live notebook
        unsafe { ipynb_doc_insert_cell(self.0, i, t) }
    }
    fn headings(&self) -> Headings {
        // SAFETY: a live notebook; the array handed over
        Headings(unsafe { ipynb_outline_headings(self.0.cast()) })
    }
    fn level(&self, i: c_uint) -> c_uint {
        // SAFETY: a live notebook
        unsafe { ipynb_outline_cell_level(self.0.cast(), i) }
    }
    fn flag(&self, i: c_uint, flag: c_int) -> bool {
        // SAFETY: a live notebook
        unsafe { ipynb_doc_cell_flag(self.0, i, flag) != 0 }
    }
    fn set_flag(&self, i: c_uint, flag: c_int, on: bool) -> bool {
        // SAFETY: a live notebook
        unsafe { ipynb_doc_set_cell_flag(self.0, i, flag, on as i32) != 0 }
    }
    fn json(&self) -> String {
        // SAFETY: a live notebook; the text handed over
        unsafe { owned(ipynb_doc_to_json(self.0)) }.unwrap()
    }
}

fn parse(text: &str) -> Nb {
    // SAFETY: len bytes; the notebook handed over
    let d = unsafe { ipynb_doc_parse(text.as_ptr().cast(), text.len(), null_mut()) };
    assert!(!d.is_null());
    Nb(d)
}

/// Headings (CodeOutlineEntry), unreffed with it
struct Headings(*mut GPtrArray);

impl Drop for Headings {
    fn drop(&mut self) {
        // SAFETY: our reference
        unsafe { glib::ffi::g_ptr_array_unref(self.0.cast()) };
    }
}

impl Headings {
    fn len(&self) -> u32 {
        // SAFETY: a live array
        unsafe { (*self.0).len }
    }
    fn get(&self, i: u32) -> &CodeOutlineEntry {
        assert!(i < self.len());
        // SAFETY: a live array of entries
        unsafe { &*(*(*self.0).pdata.add(i as usize) as *const CodeOutlineEntry) }
    }
    fn at_line(&self, line: c_int) -> c_int {
        // SAFETY: a live array of entries
        unsafe { code_outline_entry_at_line(self.0, line) }
    }
}

fn same_as(a: Option<&Headings>, b: Option<&Headings>) -> bool {
    // SAFETY: NULL or live arrays
    unsafe { ipynb_outline_same(a.map_or(null(), |h| h.0), b.map_or(null(), |h| h.0)) != 0 }
}

fn sample() -> Nb {
    let doc = Nb(ipynb_doc_new()); // one empty code cell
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
    // SAFETY: the entry's name
    unsafe { borrowed(e.name) }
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
    // SAFETY: a live notebook
    unsafe { ipynb_doc_move_cell(doc.0, 2, 0) };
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
    // SAFETY: NULL notebook; the array handed over
    let h = Headings(unsafe { ipynb_outline_headings(null()) });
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
    // SAFETY: n levels
    unsafe { ipynb_outline_section_end(levels.as_ptr(), levels.len() as c_uint, index) }
}

fn hidden_of(levels: &[c_uint], collapsed: &[i32; 8]) -> [i32; 8] {
    let mut hidden = [0x55i32; 8];
    // SAFETY: n levels, flags and slots
    unsafe { ipynb_outline_hidden(levels.as_ptr(), collapsed.as_ptr(), levels.len() as c_uint, hidden.as_mut_ptr()) };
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

    let mut collapsed = [0i32; 8];
    let hidden = hidden_of(&levels, &collapsed);
    for h in hidden {
        assert_eq!(h, 0);
    }

    collapsed[2] = 1; // ## B: hides code, ### C, code
    assert_eq!(hidden_of(&levels, &collapsed), [0, 0, 0, 1, 1, 1, 0, 0]);

    collapsed[0] = 1; // # A as well: everything up to # D
    collapsed[1] = 1; // a flag on a cell without headings does nothing
    assert_eq!(hidden_of(&levels, &collapsed), [0, 1, 1, 1, 1, 1, 0, 0]);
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
