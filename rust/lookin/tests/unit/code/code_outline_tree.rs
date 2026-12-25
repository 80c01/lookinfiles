//! code_outline_tree: Markdown headings, the outline tree (nesting,
//! groups) and the entry at a line.

use crate::support::Suite;
use lookin::code::code_outline_tree::*;
use lookin::code::code_symbol::SymbolKind;
use std::ffi::c_int;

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

// CodeOutlineSort (code/code_outline_tree.rs)
const CODE_OUTLINE_BY_KIND: c_int = 0;
const CODE_OUTLINE_BY_LINE: c_int = 1;

fn markdown(text: &str) -> Vec<CodeOutlineEntry> {
    code_outline_markdown(text.as_bytes())
}

/// Headings as "level:name@line" (1-based line), separated by spaces
fn headings(text: &str) -> String {
    let s: Vec<String> = markdown(text).iter().map(|e| format!("{}:{}@{}", e.level, e.name, e.line + 1)).collect();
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
    let e = markdown("intro\n  ## Two\n");
    assert_eq!(e.len(), 1);
    assert_eq!(e[0].line, 1);
    assert_eq!(e[0].column, 5);
}

/// The tree as text: "name(child child)" or "[Group](...)"
fn print_nodes(s: &mut String, nodes: &[CodeOutlineNode], entries: &[CodeOutlineEntry]) {
    for (i, n) in nodes.iter().enumerate() {
        if i > 0 {
            s.push(' ');
        }
        if n.entry < 0 {
            s.push_str(&format!("[{}]", code_outline_group_label(n.group).to_str().unwrap()));
        } else {
            s.push_str(&entries[n.entry as usize].name);
        }
        if !n.children.is_empty() {
            s.push('(');
            print_nodes(s, &n.children, entries);
            s.push(')');
        }
    }
}

fn tree_text(entries: &[CodeOutlineEntry], sort: c_int) -> String {
    let roots = code_outline_tree(entries, sort);
    let mut s = String::new();
    print_nodes(&mut s, &roots, entries);
    s
}

fn entry_new(
    name: &str,
    detail: Option<&str>,
    container: Option<&str>,
    kind: SymbolKind,
    line: c_int,
    column: c_int,
) -> CodeOutlineEntry {
    CodeOutlineEntry::new(name, detail, container, kind, line, column)
}

fn add(a: &mut Vec<CodeOutlineEntry>, e: CodeOutlineEntry) {
    a.push(e);
}

fn sample_symbols() -> Vec<CodeOutlineEntry> {
    let mut e = Vec::new();
    let e = &mut e;
    add(e, entry_new("main", Some("int main()"), None, SymbolKind::Function, 40, 4));
    add(e, entry_new("Point", None, None, SymbolKind::Type, 2, 7));
    add(e, entry_new("x", Some("int"), Some("Point"), SymbolKind::Field, 3, 8));
    add(e, entry_new("y", Some("int"), Some("Point"), SymbolKind::Field, 4, 8));
    add(e, entry_new("MAX", None, None, SymbolKind::Macro, 0, 8));
    add(e, entry_new("helper", None, None, SymbolKind::Function, 10, 5));
    add(e, entry_new("orphan", None, Some("Missing"), SymbolKind::Field, 12, 0));
    code_outline_sort(e);
    std::mem::take(e)
}

fn tree_symbols() {
    let e = sample_symbols();
    assert_eq!(tree_text(&e, CODE_OUTLINE_BY_LINE), "MAX Point(x y) helper orphan main");
    assert_eq!(
        tree_text(&e, CODE_OUTLINE_BY_KIND),
        "[Types](Point(x y)) [Functions](helper main) [Macros](MAX) [Fields](orphan)"
    );
}

fn tree_headings() {
    let e = markdown("# A\n### A1\n## A2\n# B\n## B1\n");
    assert_eq!(tree_text(&e, CODE_OUTLINE_BY_KIND), "A(A1 A2) B(B1)");
    assert_eq!(tree_text(&[], CODE_OUTLINE_BY_KIND), "");
}

fn at_line(e: &[CodeOutlineEntry], line: c_int) -> c_int {
    code_outline_entry_at_line(e, line)
}

fn entry_at_line() {
    let e = sample_symbols(); // lines 0 2 3 4 10 12 40
    assert_eq!(at_line(&e, 0), 0);
    assert_eq!(at_line(&e, 3), 2);
    assert_eq!(at_line(&e, 20), 5);
    assert_eq!(at_line(&e, 99), 6);
    let mut late = Vec::new();
    add(&mut late, entry_new("f", None, None, SymbolKind::Function, 5, 0));
    assert_eq!(at_line(&late, 2), -1);
}

fn tag_level(name: Option<&str>) -> c_int {
    // NULL: no tag name
    name.map_or(0, |n| code_outline_heading_tag_level(n.as_bytes()))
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
    let e = CodeOutlineEntry::heading(b"  Two\n  lines\t here \n", 2, 7).expect("a heading");
    assert_eq!(e.name, "Two lines here");
    assert_eq!(e.level, 2);
    assert_eq!(e.line, 7);
    assert!(CodeOutlineEntry::heading(b" \n\t", 1, 0).is_none());
}
