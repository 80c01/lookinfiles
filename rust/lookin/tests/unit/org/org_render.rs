//! org_render (rust/lookin/src/org/org_render.rs): headings (TODO badge,
//! priority, tags, done text dimmed), folding by hand and by the global
//! state, lists with checkboxes and the first link kept as the line's target,
//! planning lines, the title block, drawers, source blocks, tables, a missing
//! picture as a glyph with its label, the preview banner, empty texts. No
//! display needed.

use crate::support::Suite;
use lookin::markup::md_out::MdObjectKind;
use lookin::markup::md_out::MdOut;
use lookin::org::org_render::{org_render_parse, OrgLineInfo};
use std::ffi::c_int;

pub const SUITE: Suite = Suite {
    name: "org_render",
    display: false,
    cases: &[
        ("heading", heading),
        ("fold", fold),
        ("lists", lists),
        ("planning", planning),
        ("blocks", blocks),
        ("picture_banner", picture_banner),
    ],
    ..Suite::BASE
};

// OrgGlobalFold of org/org_render.rs
use lookin::org::org_render::ORG_GLOBAL_SHOW_ALL;
const ORG_GLOBAL_OVERVIEW: c_int = 1;
const ORG_GLOBAL_CONTENTS: c_int = 2;
// MdObjectKind of markup/md_out.rs

/// org_render_parse() with its options; *maps gets the line maps
fn parse(
    org: &str,
    doc_path: Option<&str>,
    is_preview: bool,
    file_name: Option<&str>,
    total: i64,
    folded: Option<&std::collections::HashSet<c_int>>,
    global: c_int,
    maps: &mut Vec<OrgLineInfo>,
) -> Box<MdOut> {
    let (out, m) = org_render_parse(
        org.as_bytes(),
        doc_path.map(str::as_bytes),
        is_preview,
        file_name.map(str::as_bytes),
        total,
        folded,
        global,
    );
    *maps = m;
    out
}

fn render(
    org: &str,
    folded: Option<&std::collections::HashSet<c_int>>,
    global: c_int,
    maps: &mut Vec<OrgLineInfo>,
) -> Box<MdOut> {
    parse(org, Some("/nonexistent/doc.org"), false, None, 0, folded, global, maps)
}

fn text(out: &MdOut) -> &str {
    std::str::from_utf8(&out.text).unwrap()
}

fn range_text(out: &MdOut, start: c_int, end: c_int) -> String {
    text(out).chars().skip(start as usize).take((end - start) as usize).collect()
}

/// The text of the n-th span of tag (None: none)
fn span_text(out: &MdOut, tag: &str, mut n: c_int) -> Option<String> {
    for s in &out.spans {
        if s.tag.to_str().ok() == Some(tag) {
            if n == 0 {
                return Some(range_text(out, s.start, s.end));
            }
            n -= 1;
        }
    }
    None
}

fn check_span(out: &MdOut, tag: &str, n: c_int, expected: &str) {
    assert_eq!(span_text(out, tag, n).as_deref(), Some(expected));
}

fn has_span(out: &MdOut, tag: &str, expected: &str) -> bool {
    let mut n = 0;
    loop {
        match span_text(out, tag, n) {
            None => return false,
            Some(t) if t == expected => return true,
            Some(_) => n += 1,
        }
    }
}

fn heading() {
    let mut maps = Vec::new();
    let out = render(
        "* TODO [#A] Fix *it* :work:\n** DONE Old =code=\t:x:y:\n*** CANCELLED   [#B] Gone :not tags\n",
        None,
        ORG_GLOBAL_SHOW_ALL,
        &mut maps,
    );
    assert_eq!(
        text(&out),
        "▼  TODO  [#A] Fix it  :work:\n▼  DONE  Old code\t:x  :y:\n▼  CANCELLED  [#B] Gone :not tags\n  \n"
    );
    check_span(&out, "org_todo", 0, " TODO ");
    check_span(&out, "org_prio_a", 0, "[#A] ");
    check_span(&out, "org_bold", 0, "it");
    check_span(&out, "org_tag", 0, ":work:");
    check_span(&out, "org_tag", 1, ":y:"); // only the last tag: the scan stops at a colon
    check_span(&out, "org_h1", 0, "▼  TODO  [#A] Fix it  :work:");
    check_span(&out, "org_done", 0, " DONE ");
    check_span(&out, "org_code", 0, "code");
    check_span(&out, "org_done_text", 0, "Old ");
    check_span(&out, "org_cancelled", 0, " CANCELLED ");
    check_span(&out, "org_prio_b", 0, "[#B] ");
    assert!(has_span(&out, "org_done_text", "Gone :not tags"));
    assert_eq!(maps.len(), 4);
    assert_eq!(maps[0].heading_level, 1);
    assert_eq!(maps[0].todo_state.as_deref(), Some("TODO"));
    assert_eq!(maps[1].heading_level, 2);
    assert_eq!(maps[1].buffer_line, 1);
    assert_eq!(maps[2].todo_state.as_deref(), Some("CANCELLED"));
    assert_eq!(maps[3].heading_level, 0);
}

fn fold() {
    let doc = "* A\nbody\n** B\ntext\n* C\n- item";
    let mut folded = std::collections::HashSet::from([0]);
    let mut maps = Vec::new();
    let mut out = render(doc, Some(&folded), ORG_GLOBAL_SHOW_ALL, &mut maps);
    assert_eq!(text(&out), "▶ A ...\n▼ C\n  • item\n");
    check_span(&out, "org_fold_cookie", 0, " ...");
    assert_eq!(maps.len(), 3);
    assert_eq!(maps[1].file_line, 4);
    assert_eq!(maps[2].file_line, 5);
    assert_eq!(maps[2].buffer_line, 2);

    folded.clear();
    folded.insert(2);
    out = render(doc, Some(&folded), ORG_GLOBAL_SHOW_ALL, &mut maps);
    assert_eq!(text(&out), "▼ A\n  body\n▶ B ...\n▼ C\n  • item\n");

    out = render(doc, None, ORG_GLOBAL_OVERVIEW, &mut maps);
    assert_eq!(text(&out), "▶ A ...\n▶ C ...\n");
    out = render(doc, None, ORG_GLOBAL_CONTENTS, &mut maps);
    assert_eq!(text(&out), "▶ A ...\n▶ C ...\n");
}

fn lists() {
    let mut maps = Vec::new();
    let out = render(
        "- [X] done /it/\n  2) [-] part\n\t+ [x] low\n- [[http://x.org][X]] [[file:y.org]]\n3. [ ]plain",
        None,
        ORG_GLOBAL_SHOW_ALL,
        &mut maps,
    );
    assert_eq!(text(&out), "  ☑ done it\n    ⊟ part\n   ☑ low\n  • X file:y.org\n  ☐ plain\n");
    check_span(&out, "org_checkbox_checked", 0, "☑ ");
    check_span(&out, "org_checkbox_checked", 1, "☑ ");
    check_span(&out, "org_checkbox_partial", 0, "⊟ ");
    check_span(&out, "org_checkbox_unchecked", 0, "☐ ");
    check_span(&out, "org_italic", 0, "it");
    check_span(&out, "org_done_text", 0, "done ");
    check_span(&out, "org_done_text", 1, "it");
    check_span(&out, "org_link", 0, "X");
    check_span(&out, "org_link", 1, "file:y.org");
    assert_eq!(maps.len(), 5);
    assert!(maps[0].is_checkbox);
    assert!(maps[0].checkbox_done);
    assert!(maps[1].is_checkbox);
    assert!(!maps[1].checkbox_done);
    assert!(maps[2].checkbox_done);
    assert!(!maps[3].is_checkbox);
    assert_eq!(maps[3].link_target.as_deref(), Some("http://x.org"));
    assert!(maps[4].is_checkbox);
}

fn planning() {
    let mut maps = Vec::new();
    let out = render(
        "  SCHEDULED: <2026-10-28 Wed> DEADLINE:[2026-11-01]  \nCLOSED: <open é",
        None,
        ORG_GLOBAL_SHOW_ALL,
        &mut maps,
    );
    assert_eq!(text(&out), "    SCHEDULED: <2026-10-28 Wed>  DEADLINE: [2026-11-01]\n    CLOSED: <open é\n");
    check_span(&out, "org_scheduled_label", 0, "SCHEDULED: ");
    check_span(&out, "org_deadline_label", 0, "DEADLINE: ");
    check_span(&out, "org_closed_label", 0, "CLOSED: ");
    check_span(&out, "org_timestamp", 0, "<2026-10-28 Wed>");
    check_span(&out, "org_inactive_ts", 0, "[2026-11-01]");
    assert!(span_text(&out, "org_timestamp", 1).is_none());
    assert_eq!(maps.len(), 0);
}

fn blocks() {
    let mut maps = Vec::new();
    let mut out = render(
        "#+TITLE: The  Title \n#+author: Me\n#+DATE: today\n:PROPERTIES:\n:ID: 1\n:END:\n\
         #+begin_src c\nx *y* z\n#+END_SRC\n| a | b |\n|---+---|\n|=|\nSee <2026-01-02 Fri> and [[a][]]",
        None,
        ORG_GLOBAL_SHOW_ALL,
        &mut maps,
    );
    assert_eq!(
        text(&out),
        "The  Title\nBy Me  •  today\n\n#+TITLE: The  Title\n#+author: Me\n#+DATE: today\n\
         \x20 :PROPERTIES:\n  :ID: 1\n  :END:\n  #+begin_src c\nx *y* z\n  #+END_SRC\n\n\
         \x20 | a | b |\n  |---+---|\n  |=|\n  See <2026-01-02 Fri> and a\n"
    );
    check_span(&out, "org_title", 0, "The  Title\n");
    check_span(&out, "org_meta", 0, "By Me  •  today\n\n");
    check_span(&out, "org_drawer", 0, "  :PROPERTIES:\n");
    check_span(&out, "org_drawer", 2, "  :END:\n");
    check_span(&out, "org_drawer", 3, "  |---+---|\n");
    check_span(&out, "org_drawer", 4, "  |=|\n");
    check_span(&out, "org_src_block", 0, "x *y* z\n");
    check_span(&out, "org_table", 0, "  | a | b |\n");
    assert!(span_text(&out, "org_bold", 0).is_none());
    assert_eq!(maps.len(), 1);
    assert_eq!(maps[0].link_target.as_deref(), Some("a"));

    // an author alone, a date alone, no title
    out = render("#+AUTHOR: A\n#+TITLE: T", None, ORG_GLOBAL_SHOW_ALL, &mut maps);
    assert!(text(&out).starts_with("T\nBy A\n\n#+AUTHOR"));
    out = render("#+TITLE: T\n#+date: D", None, ORG_GLOBAL_SHOW_ALL, &mut maps);
    assert!(text(&out).starts_with("T\nBy D\n\n#+TITLE"));
    out = render("#+TITLE:  \n#+AUTHOR: A", None, ORG_GLOBAL_SHOW_ALL, &mut maps);
    assert!(text(&out).starts_with("#+TITLE:\n"));
}

fn picture_banner() {
    let mut maps = Vec::new();
    let mut out = parse(
        "[[file:missing.png][Pic]]",
        Some("/nonexistent/doc.org"),
        true,
        Some("doc.org"),
        1234,
        None,
        ORG_GLOBAL_SHOW_ALL,
        &mut maps,
    );
    assert!(text(&out).starts_with("  [ PREVIEW ] doc.org (1234 bytes total)  •  Org-mode\n\n  "));
    assert!(text(&out).ends_with("[Pic]\n"));
    let objects = &out.objects;
    assert_eq!(objects.len(), 1);
    assert_eq!(objects[0].kind, MdObjectKind::Glyph);
    assert!(maps[0].link_target.is_none());

    out = parse("", None, true, None, 5, None, ORG_GLOBAL_SHOW_ALL, &mut maps);
    assert_eq!(text(&out), "");
    assert_eq!(maps.len(), 0);
    out = parse("", None, false, None, 0, None, ORG_GLOBAL_SHOW_ALL, &mut maps);
    assert_eq!(text(&out), "");
    assert!(maps.is_empty());
}
