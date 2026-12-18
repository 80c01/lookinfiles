//! code_outline_tree: Markdown headings, the outline tree (nesting,
//! groups) and the entry at a line.

use crate::support::code_types::*;
use crate::support::{borrowed, cstr, Suite};
use lookin::code::code_outline_tree::*;
use lookin::glib::{ptr_array_items, GPtrArray};
use std::ffi::c_int;
use std::ptr::null;

pub const SUITE: Suite = Suite {
    name: "code_outline_tree",
    display: false,
    cases: &[
        ("markdown_atx", markdown_atx),
        ("markdown_setext", markdown_setext),
        ("markdown_skips", markdown_skips),
        ("markdown_column", markdown_column),
        ("tree_symbols", tree_symbols),
        ("tree_headings", tree_headings),
        ("entry_at_line", entry_at_line),
        ("heading_tags", heading_tags),
    ],
    ..Suite::BASE
};

// CodeOutlineSort (src/code/code_outline_tree.h)
const CODE_OUTLINE_BY_KIND: c_int = 0;
const CODE_OUTLINE_BY_LINE: c_int = 1;

fn unref(a: *mut GPtrArray) {
    // SAFETY: an array the case owns
    unsafe { glib::ffi::g_ptr_array_unref(a.cast()) };
}

fn markdown(text: &str) -> *mut GPtrArray {
    // SAFETY: text holds text.len() bytes
    unsafe { code_outline_markdown(text.as_ptr().cast(), text.len()) }
}

fn entries_of<'a>(a: *mut GPtrArray) -> Vec<&'a CodeOutlineEntry> {
    // SAFETY: an array of CodeOutlineEntry alive while the case reads it
    unsafe { ptr_array_items::<CodeOutlineEntry>(a).iter().map(|&e| &*e).collect() }
}

fn name(e: &CodeOutlineEntry) -> &str {
    // SAFETY: the entry's name
    unsafe { borrowed(e.name) }.unwrap()
}

/// Headings as "level:name@line" (1-based line), separated by spaces
fn headings(text: &str) -> String {
    let a = markdown(text);
    let s: Vec<String> = entries_of(a).iter().map(|e| format!("{}:{}@{}", e.level, name(e), e.line + 1)).collect();
    unref(a);
    s.join(" ")
}

fn markdown_atx() {
    assert_eq!(headings("# Title\ntext\n## Part one ##\n### Deep\n"), "1:Title@1 2:Part one@3 3:Deep@4");
    assert_eq!(headings("#NoSpace\n####### seven\n    # indented code\n"), "");
    assert_eq!(headings("  ## Indented a little\n"), "2:Indented a little@1");
    assert_eq!(headings("# C# notes\n"), "1:C# notes@1");
    assert_eq!(headings("#\n# \n"), "");
    assert_eq!(headings("# Windows\r\n## Line ends\r\n"), "1:Windows@1 2:Line ends@2");
}

fn markdown_setext() {
    assert_eq!(headings("Title\n=====\n\nPart\n----\n"), "1:Title@1 2:Part@4");
    // A rule after a blank line, a list item or a heading is no underline
    assert_eq!(headings("text\n\n---\n- item\n---\n# H\n---\n"), "1:H@6");
}

fn markdown_skips() {
    assert_eq!(headings("```c\n# include\n```\n# After\n"), "1:After@4");
    assert_eq!(headings("~~~~\n```\n# still code\n~~~~\n# Out\n"), "1:Out@5");
    assert_eq!(headings("---\ntitle: x\n# not a heading\n---\n# Real\n"), "1:Real@5");
}

fn markdown_column() {
    let a = markdown("intro\n  ## Two\n");
    let e = entries_of(a);
    assert_eq!(e.len(), 1);
    assert_eq!(e[0].line, 1);
    assert_eq!(e[0].column, 5);
    unref(a);
}

/// The tree as text: "name(child child)" or "[Group](...)"
fn print_nodes(s: &mut String, nodes: *const GPtrArray, entries: &[&CodeOutlineEntry]) {
    // SAFETY: an array of CodeOutlineNode
    let nodes = unsafe { ptr_array_items::<CodeOutlineNode>(nodes) };
    for (i, &n) in nodes.iter().enumerate() {
        // SAFETY: a node of the tree
        let n = unsafe { &*n };
        if i > 0 {
            s.push(' ');
        }
        if n.entry < 0 {
            // SAFETY: a static label
            s.push_str(&format!("[{}]", unsafe { borrowed(code_outline_group_label(n.group)) }.unwrap()));
        } else {
            s.push_str(name(entries[n.entry as usize]));
        }
        // SAFETY: the node's children
        if unsafe { (*n.children).len } > 0 {
            s.push('(');
            print_nodes(s, n.children, entries);
            s.push(')');
        }
    }
}

fn tree_text(entries: *mut GPtrArray, sort: c_int) -> String {
    // SAFETY: an array of CodeOutlineEntry
    let roots = unsafe { code_outline_tree(entries, sort) };
    let mut s = String::new();
    print_nodes(&mut s, roots, &entries_of(entries));
    unref(roots);
    s
}

fn entry_new(name: &str, detail: Option<&str>, container: Option<&str>, kind: c_int, line: c_int, column: c_int) -> *mut CodeOutlineEntry {
    let (n, d, c) = (cstr(name), detail.map(cstr), container.map(cstr));
    // SAFETY: C strings or NULL
    unsafe {
        code_outline_entry_new(
            n.as_ptr(),
            d.as_ref().map_or(null(), |d| d.as_ptr()),
            c.as_ref().map_or(null(), |c| c.as_ptr()),
            kind,
            line,
            column,
        )
    }
}

fn add(a: *mut GPtrArray, e: *mut CodeOutlineEntry) {
    // SAFETY: an array of entries taking the entry
    unsafe { glib::ffi::g_ptr_array_add(a.cast(), e.cast()) };
}

fn sample_symbols() -> *mut GPtrArray {
    let e = code_outline_entries_new();
    add(e, entry_new("main", Some("int main()"), None, CODE_SYM_FUNCTION, 40, 4));
    add(e, entry_new("Point", None, None, CODE_SYM_TYPE, 2, 7));
    add(e, entry_new("x", Some("int"), Some("Point"), CODE_SYM_FIELD, 3, 8));
    add(e, entry_new("y", Some("int"), Some("Point"), CODE_SYM_FIELD, 4, 8));
    add(e, entry_new("MAX", None, None, CODE_SYM_MACRO, 0, 8));
    add(e, entry_new("helper", None, None, CODE_SYM_FUNCTION, 10, 5));
    add(e, entry_new("orphan", None, Some("Missing"), CODE_SYM_FIELD, 12, 0));
    // SAFETY: an array of entries
    unsafe { code_outline_sort(e) };
    e
}

fn tree_symbols() {
    let e = sample_symbols();
    assert_eq!(tree_text(e, CODE_OUTLINE_BY_LINE), "MAX Point(x y) helper orphan main");
    assert_eq!(tree_text(e, CODE_OUTLINE_BY_KIND), "[Types](Point(x y)) [Functions](helper main) [Macros](MAX) [Fields](orphan)");
    unref(e);
}

fn tree_headings() {
    let e = markdown("# A\n### A1\n## A2\n# B\n## B1\n");
    assert_eq!(tree_text(e, CODE_OUTLINE_BY_KIND), "A(A1 A2) B(B1)");
    unref(e);
    let none = code_outline_entries_new();
    assert_eq!(tree_text(none, CODE_OUTLINE_BY_KIND), "");
    unref(none);
}

fn at_line(e: *mut GPtrArray, line: c_int) -> c_int {
    // SAFETY: an array of entries
    unsafe { code_outline_entry_at_line(e, line) }
}

fn entry_at_line() {
    let e = sample_symbols(); // lines 0 2 3 4 10 12 40
    assert_eq!(at_line(e, 0), 0);
    assert_eq!(at_line(e, 3), 2);
    assert_eq!(at_line(e, 20), 5);
    assert_eq!(at_line(e, 99), 6);
    unref(e);
    let late = code_outline_entries_new();
    add(late, entry_new("f", None, None, CODE_SYM_FUNCTION, 5, 0));
    assert_eq!(at_line(late, 2), -1);
    unref(late);
}

fn tag_level(name: Option<&str>) -> c_int {
    let n = name.map(cstr);
    // SAFETY: NULL or a C string
    unsafe { code_outline_heading_tag_level(n.as_ref().map_or(null(), |n| n.as_ptr())) }
}

fn heading_tags() {
    assert_eq!(tag_level(Some("md_h1")), 1);
    assert_eq!(tag_level(Some("html_h6")), 6);
    assert_eq!(tag_level(Some("org_h3")), 3);
    assert_eq!(tag_level(Some("pd_h2")), 2);
    assert_eq!(tag_level(Some("pd_outline_h4")), 4);
    assert_eq!(tag_level(Some("md_h7")), 0);
    assert_eq!(tag_level(Some("md_h1x")), 0);
    assert_eq!(tag_level(Some("md_hr")), 0);
    assert_eq!(tag_level(Some("md_hl_ffffff")), 0);
    assert_eq!(tag_level(None), 0);
    // SAFETY: C strings; the entry handed over
    unsafe {
        let e = code_outline_heading_new(c"  Two\n  lines\t here \n".as_ptr(), 2, 7);
        assert!(!e.is_null());
        assert_eq!(name(&*e), "Two lines here");
        assert_eq!((*e).level, 2);
        assert_eq!((*e).line, 7);
        code_outline_entry_free(e);
        assert!(code_outline_heading_new(c" \n\t".as_ptr(), 1, 0).is_null());
    }
}
