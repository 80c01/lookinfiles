//! org_render (rust/lookin/src/org/org_render.rs): headings (TODO badge,
//! priority, tags, done text dimmed), folding by hand and by the global
//! state, lists with checkboxes and the first link kept as the line's target,
//! planning lines, the title block, drawers, source blocks, tables, a missing
//! picture as a glyph with its label, the preview banner, empty and NULL
//! texts. No display needed.

use crate::support::garray::{items, ptr_item, ptr_len};
use crate::support::{borrowed, cstr, Suite};
use glib::ffi::{
    g_direct_equal, g_direct_hash, g_hash_table_add, g_hash_table_new, g_hash_table_remove_all, g_hash_table_unref,
    g_ptr_array_unref, GHashTable, GPtrArray,
};
use lookin::markup::md_out::{md_out_free, MdObject, MdOut, MdSpan};
use lookin::org::org_render::{org_render_parse, OrgLineInfo};
use std::ffi::{c_int, CStr};
use std::ptr::{null, null_mut};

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

// OrgGlobalFold of src/org/org_render.h
use lookin::org::org_render::ORG_GLOBAL_SHOW_ALL;
const ORG_GLOBAL_OVERVIEW: c_int = 1;
const ORG_GLOBAL_CONTENTS: c_int = 2;
// MdObjectKind of src/markup/md_out.h
const MD_OBJECT_GLYPH: c_int = 1;

/// org_render_parse() with its options; *maps gets the line maps
fn parse(
    org: Option<&str>,
    doc_path: Option<&str>,
    is_preview: bool,
    file_name: Option<&str>,
    total: i64,
    folded: *mut GHashTable,
    global: c_int,
    maps: &mut *mut GPtrArray,
) -> *mut MdOut {
    let (o, d, f) = (org.map(cstr), doc_path.map(cstr), file_name.map(cstr));
    let p = |c: &Option<std::ffi::CString>| c.as_ref().map_or(null(), |c| c.as_ptr());
    let mut m: *mut glib::ffi::GPtrArray = null_mut();
    // SAFETY: C strings or NULL; folded NULL or a live table; maps handed over
    let out = unsafe {
        org_render_parse(p(&o), p(&d), is_preview as c_int, p(&f), total, folded.cast(), global, (&mut m as *mut *mut GPtrArray).cast())
    };
    *maps = m;
    out
}

fn render(org: &str, folded: *mut GHashTable, global: c_int, maps: &mut *mut GPtrArray) -> *mut MdOut {
    parse(Some(org), Some("/nonexistent/doc.org"), false, None, 0, folded, global, maps)
}

fn text(out: *const MdOut) -> &'static str {
    // SAFETY: a live MdOut; its text kept while used
    unsafe { CStr::from_ptr((*(*out).text).str as *const _).to_str().unwrap() }
}

fn range_text(out: *const MdOut, start: c_int, end: c_int) -> String {
    text(out).chars().skip(start as usize).take((end - start) as usize).collect()
}

/// The text of the n-th span of tag (None: none)
fn span_text(out: *const MdOut, tag: &str, mut n: c_int) -> Option<String> {
    // SAFETY: the spans of a live MdOut, their tags static strings
    for s in unsafe { items::<MdSpan>((*out).spans.cast()) } {
        // SAFETY: a static tag name
        if unsafe { borrowed(s.tag) } == Some(tag) {
            if n == 0 {
                return Some(range_text(out, s.start, s.end));
            }
            n -= 1;
        }
    }
    None
}

fn check_span(out: *const MdOut, tag: &str, n: c_int, expected: &str) {
    assert_eq!(span_text(out, tag, n).as_deref(), Some(expected));
}

fn has_span(out: *const MdOut, tag: &str, expected: &str) -> bool {
    let mut n = 0;
    loop {
        match span_text(out, tag, n) {
            None => return false,
            Some(t) if t == expected => return true,
            Some(_) => n += 1,
        }
    }
}

fn info(maps: *mut GPtrArray, i: usize) -> &'static OrgLineInfo {
    // SAFETY: the maps of org_render_parse(), kept while used; i checked
    unsafe { ptr_item::<OrgLineInfo>(maps, i) }
}

fn len(maps: *mut GPtrArray) -> usize {
    // SAFETY: the maps of org_render_parse()
    unsafe { ptr_len(maps) }
}

fn free(out: *mut MdOut, maps: *mut GPtrArray) {
    // SAFETY: the results of org_render_parse(), freed once
    unsafe {
        md_out_free(out);
        g_ptr_array_unref(maps);
    }
}

fn s(p: *mut std::ffi::c_char) -> Option<&'static str> {
    // SAFETY: NULL or a string of a live OrgLineInfo
    unsafe { borrowed(p) }
}

fn heading() {
    let mut maps = null_mut();
    let out = render(
        "* TODO [#A] Fix *it* :work:\n** DONE Old =code=\t:x:y:\n*** CANCELLED   [#B] Gone :not tags\n",
        null_mut(),
        ORG_GLOBAL_SHOW_ALL,
        &mut maps,
    );
    assert_eq!(text(out), "▼  TODO  [#A] Fix it  :work:\n▼  DONE  Old code\t:x  :y:\n▼  CANCELLED  [#B] Gone :not tags\n  \n");
    check_span(out, "org_todo", 0, " TODO ");
    check_span(out, "org_prio_a", 0, "[#A] ");
    check_span(out, "org_bold", 0, "it");
    check_span(out, "org_tag", 0, ":work:");
    check_span(out, "org_tag", 1, ":y:"); // only the last tag: the scan stops at a colon
    check_span(out, "org_h1", 0, "▼  TODO  [#A] Fix it  :work:");
    check_span(out, "org_done", 0, " DONE ");
    check_span(out, "org_code", 0, "code");
    check_span(out, "org_done_text", 0, "Old ");
    check_span(out, "org_cancelled", 0, " CANCELLED ");
    check_span(out, "org_prio_b", 0, "[#B] ");
    assert!(has_span(out, "org_done_text", "Gone :not tags"));
    assert_eq!(len(maps), 4);
    assert_eq!(info(maps, 0).heading_level, 1);
    assert_eq!(s(info(maps, 0).todo_state), Some("TODO"));
    assert_eq!(info(maps, 1).heading_level, 2);
    assert_eq!(info(maps, 1).buffer_line, 1);
    assert_eq!(s(info(maps, 2).todo_state), Some("CANCELLED"));
    assert_eq!(info(maps, 3).heading_level, 0);
    free(out, maps);
}

fn fold() {
    let doc = "* A\nbody\n** B\ntext\n* C\n- item";
    // SAFETY: a table of ours, keys GINT_TO_POINTER(line)
    let folded = unsafe { g_hash_table_new(Some(g_direct_hash), Some(g_direct_equal)) };
    // SAFETY: as above
    unsafe { g_hash_table_add(folded, null_mut()) }; // GINT_TO_POINTER(0)
    let mut maps = null_mut();
    let mut out = render(doc, folded, ORG_GLOBAL_SHOW_ALL, &mut maps);
    assert_eq!(text(out), "▶ A ...\n▼ C\n  • item\n");
    check_span(out, "org_fold_cookie", 0, " ...");
    assert_eq!(len(maps), 3);
    assert_eq!(info(maps, 1).file_line, 4);
    assert_eq!(info(maps, 2).file_line, 5);
    assert_eq!(info(maps, 2).buffer_line, 2);
    free(out, maps);

    // SAFETY: as above
    unsafe {
        g_hash_table_remove_all(folded);
        g_hash_table_add(folded, 2 as *mut _); // GINT_TO_POINTER(2)
    }
    out = render(doc, folded, ORG_GLOBAL_SHOW_ALL, &mut maps);
    assert_eq!(text(out), "▼ A\n  body\n▶ B ...\n▼ C\n  • item\n");
    free(out, maps);

    out = render(doc, null_mut(), ORG_GLOBAL_OVERVIEW, &mut maps);
    assert_eq!(text(out), "▶ A ...\n▶ C ...\n");
    free(out, maps);
    out = render(doc, null_mut(), ORG_GLOBAL_CONTENTS, &mut maps);
    assert_eq!(text(out), "▶ A ...\n▶ C ...\n");
    free(out, maps);
    // SAFETY: the table of ours, freed once
    unsafe { g_hash_table_unref(folded) };
}

fn lists() {
    let mut maps = null_mut();
    let out = render(
        "- [X] done /it/\n  2) [-] part\n\t+ [x] low\n- [[http://x.org][X]] [[file:y.org]]\n3. [ ]plain",
        null_mut(),
        ORG_GLOBAL_SHOW_ALL,
        &mut maps,
    );
    assert_eq!(text(out), "  ☑ done it\n    ⊟ part\n   ☑ low\n  • X file:y.org\n  ☐ plain\n");
    check_span(out, "org_checkbox_checked", 0, "☑ ");
    check_span(out, "org_checkbox_checked", 1, "☑ ");
    check_span(out, "org_checkbox_partial", 0, "⊟ ");
    check_span(out, "org_checkbox_unchecked", 0, "☐ ");
    check_span(out, "org_italic", 0, "it");
    check_span(out, "org_done_text", 0, "done ");
    check_span(out, "org_done_text", 1, "it");
    check_span(out, "org_link", 0, "X");
    check_span(out, "org_link", 1, "file:y.org");
    assert_eq!(len(maps), 5);
    assert!(info(maps, 0).is_checkbox != 0);
    assert!(info(maps, 0).checkbox_done != 0);
    assert!(info(maps, 1).is_checkbox != 0);
    assert!(info(maps, 1).checkbox_done == 0);
    assert!(info(maps, 2).checkbox_done != 0);
    assert!(info(maps, 3).is_checkbox == 0);
    assert_eq!(s(info(maps, 3).link_target), Some("http://x.org"));
    assert!(info(maps, 4).is_checkbox != 0);
    free(out, maps);
}

fn planning() {
    let mut maps = null_mut();
    let out = render(
        "  SCHEDULED: <2026-10-28 Wed> DEADLINE:[2026-11-01]  \nCLOSED: <open é",
        null_mut(),
        ORG_GLOBAL_SHOW_ALL,
        &mut maps,
    );
    assert_eq!(text(out), "    SCHEDULED: <2026-10-28 Wed>  DEADLINE: [2026-11-01]\n    CLOSED: <open é\n");
    check_span(out, "org_scheduled_label", 0, "SCHEDULED: ");
    check_span(out, "org_deadline_label", 0, "DEADLINE: ");
    check_span(out, "org_closed_label", 0, "CLOSED: ");
    check_span(out, "org_timestamp", 0, "<2026-10-28 Wed>");
    check_span(out, "org_inactive_ts", 0, "[2026-11-01]");
    assert!(span_text(out, "org_timestamp", 1).is_none());
    assert_eq!(len(maps), 0);
    free(out, maps);
}

fn blocks() {
    let mut maps = null_mut();
    let mut out = render(
        "#+TITLE: The  Title \n#+author: Me\n#+DATE: today\n:PROPERTIES:\n:ID: 1\n:END:\n\
         #+begin_src c\nx *y* z\n#+END_SRC\n| a | b |\n|---+---|\n|=|\nSee <2026-01-02 Fri> and [[a][]]",
        null_mut(),
        ORG_GLOBAL_SHOW_ALL,
        &mut maps,
    );
    assert_eq!(
        text(out),
        "The  Title\nBy Me  •  today\n\n#+TITLE: The  Title\n#+author: Me\n#+DATE: today\n\
         \x20 :PROPERTIES:\n  :ID: 1\n  :END:\n  #+begin_src c\nx *y* z\n  #+END_SRC\n\n\
         \x20 | a | b |\n  |---+---|\n  |=|\n  See <2026-01-02 Fri> and a\n"
    );
    check_span(out, "org_title", 0, "The  Title\n");
    check_span(out, "org_meta", 0, "By Me  •  today\n\n");
    check_span(out, "org_drawer", 0, "  :PROPERTIES:\n");
    check_span(out, "org_drawer", 2, "  :END:\n");
    check_span(out, "org_drawer", 3, "  |---+---|\n");
    check_span(out, "org_drawer", 4, "  |=|\n");
    check_span(out, "org_src_block", 0, "x *y* z\n");
    check_span(out, "org_table", 0, "  | a | b |\n");
    assert!(span_text(out, "org_bold", 0).is_none());
    assert_eq!(len(maps), 1);
    assert_eq!(s(info(maps, 0).link_target), Some("a"));
    free(out, maps);

    // an author alone, a date alone, no title
    out = render("#+AUTHOR: A\n#+TITLE: T", null_mut(), ORG_GLOBAL_SHOW_ALL, &mut maps);
    assert!(text(out).starts_with("T\nBy A\n\n#+AUTHOR"));
    free(out, maps);
    out = render("#+TITLE: T\n#+date: D", null_mut(), ORG_GLOBAL_SHOW_ALL, &mut maps);
    assert!(text(out).starts_with("T\nBy D\n\n#+TITLE"));
    free(out, maps);
    out = render("#+TITLE:  \n#+AUTHOR: A", null_mut(), ORG_GLOBAL_SHOW_ALL, &mut maps);
    assert!(text(out).starts_with("#+TITLE:\n"));
    free(out, maps);
}

fn picture_banner() {
    let mut maps = null_mut();
    let mut out = parse(
        Some("[[file:missing.png][Pic]]"),
        Some("/nonexistent/doc.org"),
        true,
        Some("doc.org"),
        1234,
        null_mut(),
        ORG_GLOBAL_SHOW_ALL,
        &mut maps,
    );
    assert!(text(out).starts_with("  [ PREVIEW ] doc.org (1234 bytes total)  •  Org-mode\n\n  "));
    assert!(text(out).ends_with("[Pic]\n"));
    // SAFETY: the objects of a live MdOut
    let objects = unsafe { items::<MdObject>((*out).objects.cast()) };
    assert_eq!(objects.len(), 1);
    assert_eq!(objects[0].kind, MD_OBJECT_GLYPH);
    assert!(info(maps, 0).link_target.is_null());
    free(out, maps);

    out = parse(Some(""), None, true, None, 5, null_mut(), ORG_GLOBAL_SHOW_ALL, &mut maps);
    assert_eq!(text(out), "");
    assert_eq!(len(maps), 0);
    free(out, maps);
    out = parse(None, None, false, None, 0, null_mut(), ORG_GLOBAL_SHOW_ALL, &mut maps);
    assert_eq!(text(out), "");
    assert!(!maps.is_null());
    free(out, maps);
}
