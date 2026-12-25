//! Unit tests of diff_tab_render (rust/lookin/src/preview/diff_tab_render.rs):
//! the split render (both texts, a row per line, the line tags of each
//! kind, the word spans of a modified row, the spans out of range skipped),
//! the unified render (hunk headers with their counts, the context around a
//! change, nearby hunks merged, the source line of each line, "Files are
//! identical." alone), the gutters (wider for more digits, each side's
//! lines, no diff handled). Needs a display: skipped without one.

use crate::support::app::spin;
use crate::support::display::no_display;
use crate::support::gui::buffer_text;
use crate::support::{setenv, Suite};
use gtk4::pango::Underline;
use gtk4::prelude::*;
use gtk4::{ScrolledWindow, TextBuffer, TextTag, TextView, Window};
use lookin::formats::side_diff::{side_diff_compute, SideDiffDoc, SideDiffSpan, SIDE_DIFF_ADDED, SIDE_DIFF_EQUAL,
                                 SIDE_DIFF_MODIFIED, SIDE_DIFF_REMOVED};
use lookin::preview::diff_tab_render::{diff_render_split, diff_render_unified, DiffDocRef, DiffGutterPane,
                                       DiffUnified};
use std::ffi::c_int;

pub const SUITE: Suite = Suite {
    name: "diff_tab_render",
    display: true,
    cases: &[("split", split), ("unified", unified), ("gutter", gutter)],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

fn diff(left: &str, right: &str) -> SideDiffDoc {
    side_diff_compute(left.as_bytes(), right.as_bytes())
}

fn text_of(b: &TextBuffer) -> String {
    buffer_text(b, false)
}

fn line_text(b: &TextBuffer, line: c_int) -> String {
    let start = b.iter_at_line(line).unwrap();
    let mut end = start;
    if !end.ends_line() {
        end.forward_to_line_end();
    }
    b.text(&start, &end, false).into()
}

fn lookup(b: &TextBuffer, name: &str) -> Option<TextTag> {
    b.tag_table().lookup(name)
}

fn has_tag(b: &TextBuffer, line: c_int, offset: c_int, name: &str) -> bool {
    lookup(b, name).is_some_and(|t| b.iter_at_line_offset(line, offset).unwrap().has_tag(&t))
}

/// The tagged text of name, in runs joined by '|'
fn tagged(b: &TextBuffer, name: &str) -> String {
    let tag = lookup(b, name);
    let mut runs = Vec::new();
    let mut it = b.start_iter();
    loop {
        if it.starts_tag(tag.as_ref()) {
            let start = it;
            it.forward_to_tag_toggle(tag.as_ref());
            runs.push(start.text(&it).to_string());
        }
        if !it.forward_to_tag_toggle(tag.as_ref()) {
            break;
        }
    }
    runs.join("|")
}

fn split() {
    if no_display() {
        return;
    }
    let mut doc = diff("same\nold word\ngone\nend\nlast\n", "same\nnew word\nend\nadded\nlast\n");
    let (l, r) = (&TextBuffer::new(None), &TextBuffer::new(None));
    diff_render_split(&doc, l, r, None, None);
    let n = doc.rows.len();
    assert_eq!(l.line_count(), n as c_int);
    assert_eq!(r.line_count(), n as c_int);
    let (mut seen_mod, mut seen_add, mut seen_rem) = (false, false, false);
    for i in 0..n {
        let rw = &doc.rows[i];
        let line = i as c_int;
        assert_eq!(line_text(l, line).as_bytes(), &rw.left_text);
        assert_eq!(line_text(r, line).as_bytes(), &rw.right_text);
        match rw.kind {
            SIDE_DIFF_EQUAL => {
                assert!(!has_tag(l, line, 0, "diff-removed"));
                assert!(!has_tag(r, line, 0, "diff-added"));
                assert!(!has_tag(l, line, 0, "diff-filler"));
            }
            SIDE_DIFF_ADDED => {
                seen_add = true;
                assert!(has_tag(l, line, 0, "diff-filler"));
                assert!(has_tag(r, line, 0, "diff-added"));
            }
            SIDE_DIFF_REMOVED => {
                seen_rem = true;
                assert!(has_tag(l, line, 0, "diff-removed"));
                assert!(has_tag(r, line, 0, "diff-filler"));
            }
            _ => {
                seen_mod = true;
                assert!(has_tag(l, line, 0, "diff-removed"));
                assert!(has_tag(r, line, 0, "diff-added"));
            }
        }
    }
    assert!(seen_mod && seen_add && seen_rem);
    // The changed word of the modified row
    assert_eq!(tagged(l, "diff-removed-word"), "old");
    assert_eq!(tagged(r, "diff-added-word"), "new");
    // The tags made with their roles
    assert_eq!(lookup(l, "diff-hunk").unwrap().weight(), 700);
    assert_eq!(lookup(r, "diff-added-word").unwrap().underline(), Underline::Single);
    assert!(lookup(r, "diff-subtle").is_some());

    // Spans: one valid on a multi-byte line, the others skipped
    for rw in doc.rows.iter_mut().filter(|r| r.kind == SIDE_DIFF_MODIFIED) {
        rw.left_text = "éé abc".as_bytes().to_vec();
        // "a" (bytes 5 to 6, characters 3 to 4); empty, reversed, past
        // the line's 8 bytes
        rw.left_spans = vec![
            SideDiffSpan { start: 5, end: 6 },
            SideDiffSpan { start: 3, end: 3 },
            SideDiffSpan { start: 4, end: 2 },
            SideDiffSpan { start: 6, end: 99 },
            SideDiffSpan { start: 7, end: 10 },
        ];
    }
    diff_render_split(&doc, l, r, None, None);
    assert_eq!(tagged(l, "diff-removed-word"), "a");
}

fn unified() {
    if no_display() {
        return;
    }
    let u = &TextBuffer::new(None);
    let mut last = DiffUnified { src_lines: vec![42], ..DiffUnified::default() };
    assert_eq!(last.src_lines.len(), 1);

    // Identical: the message alone, subtle
    let doc = diff("a\nb\n", "a\nb\n");
    last = diff_render_unified(&doc, u);
    assert_eq!(text_of(u), "Files are identical.");
    assert!(has_tag(u, 0, 0, "diff-subtle"));
    assert_eq!(last.hunks.len(), 0);
    assert_eq!(last.src_lines.len(), 0);

    // One change in 20 lines: 3 lines of context each side
    let mut a = String::new();
    let mut b = String::new();
    for i in 1..=20 {
        a.push_str(&format!("l{i}\n"));
        b.push_str(&if i == 10 { format!("L{i}\n") } else { format!("l{i}\n") });
    }
    let doc = diff(&a, &b);
    last = diff_render_unified(&doc, u);
    assert_eq!(
        text_of(u),
        "@@ -7,7 +7,7 @@\n\
         \x20   7     7   l7\n\
         \x20   8     8   l8\n\
         \x20   9     9   l9\n\
         \x20  10       - l10\n\
         \x20        10 + L10\n\
         \x20  11    11   l11\n\
         \x20  12    12   l12\n\
         \x20  13    13   l13"
    );
    assert_eq!(last.hunks.len(), 1);
    assert_eq!(last.hunks[0], 0);
    assert_eq!(last.src_lines.len(), 9);
    assert_eq!(last.src_right.len(), 9);
    let want_lines: [c_int; 9] = [7, 7, 8, 9, 10, 10, 11, 12, 13];
    let want_right: [bool; 9] = [true, true, true, true, false, true, true, true, true];
    for i in 0..9 {
        assert_eq!(last.src_lines[i], want_lines[i]);
        assert_eq!(last.src_right[i], want_right[i]);
    }
    assert!(has_tag(u, 0, 0, "diff-hunk"));
    assert!(has_tag(u, 4, 0, "diff-removed"));
    assert!(has_tag(u, 5, 0, "diff-added"));
    assert!(!has_tag(u, 3, 0, "diff-removed"));
    assert!(!has_tag(u, 6, 0, "diff-added"));

    // Two changes 6 lines apart: one hunk; 7 apart: two
    for gap in 6..=7 {
        a.clear();
        b.clear();
        for i in 1..=30 {
            a.push_str(&format!("l{i}\n"));
            let changed = i == 5 || i == 5 + gap + 1;
            b.push_str(&if changed { format!("L{i}\n") } else { format!("l{i}\n") });
        }
        let doc = diff(&a, &b);
        last = diff_render_unified(&doc, u);
        assert_eq!(last.hunks.len(), if gap == 6 { 1 } else { 2 });
        if gap == 7 {
            assert_eq!(line_text(u, last.hunks[1] as c_int), "@@ -10,7 +10,7 @@");
        }
    }

    // Two lines added at the top shift the second hunk: its line is the
    // right side's
    a.clear();
    b = "A\nB\n".to_string();
    for i in 1..=30 {
        a.push_str(&format!("l{i}\n"));
        b.push_str(&if i == 20 { format!("L{i}\n") } else { format!("l{i}\n") });
    }
    let doc = diff(&a, &b);
    last = diff_render_unified(&doc, u);
    assert_eq!(last.hunks.len(), 2);
    let second = last.hunks[1];
    assert_eq!(line_text(u, second as c_int), "@@ -17,7 +19,7 @@");
    assert_eq!(last.src_lines[second as usize], 19);
    assert!(last.src_right[second as usize]);
    // Its first context line: right line 19 (left 17)
    assert_eq!(last.src_lines[second as usize + 1], 19);

    // Only added lines at the start: the hunk's line is the right one
    let doc = diff("x\n", "new\nx\n");
    last = diff_render_unified(&doc, u);
    assert_eq!(text_of(u), "@@ -1,1 +1,2 @@\n          1 + new\n    1     2   x");
    assert_eq!(last.src_lines[0], 1);
    assert!(last.src_right[0]);
    // Only removed lines, nothing left: the left one
    let doc = diff("gone\n", "");
    last = diff_render_unified(&doc, u);
    assert_eq!(last.src_lines[0], 1);
    assert!(!last.src_right[0]);

}

fn gutter() {
    if no_display() {
        return;
    }
    let win = Window::new();
    win.set_default_size(400, 300);
    let view = TextView::new();
    let scroll = ScrolledWindow::new();
    scroll.set_child(Some(&view));
    win.set_child(Some(&scroll));
    let (buf, other) = (view.buffer(), TextBuffer::new(None));
    // The pane reads the doc it shares with its tab
    let doc_ref = DiffDocRef::default();
    let right_gp = DiffGutterPane::new(&doc_ref, &view, &scroll, true);
    let area = right_gp.area();
    assert!(area.is_ancestor(&view));
    // No doc: two digits
    let digit = view.create_pango_layout(Some("0")).pixel_size().0.max(6);
    // 8 before, the digits, 8 after, the 3-pixel bar
    let two = right_gp.width();
    assert_eq!(two, 8 + 2 * digit + 8 + 3);
    assert_eq!(area.content_width(), two);
    assert_eq!(area.size_request().0, two);

    // 1000 lines on the right: four digits; the left side's 1 line: two
    let mut a = String::new();
    for i in 0..1000 {
        a.push_str(&format!("line {i}\n"));
    }
    *doc_ref.borrow_mut() = Some(side_diff_compute(b"x\n", a.as_bytes()));
    win.present();
    diff_render_split(doc_ref.borrow().as_ref().unwrap(), &other, &buf, None, Some(&right_gp));
    let four = right_gp.width();
    assert_eq!(four, 8 + 4 * digit + 8 + 3);
    assert_eq!(area.content_width(), four);
    // The left side of the same view: two digits
    let left_view = TextView::new();
    let left_scroll = ScrolledWindow::new();
    left_scroll.set_child(Some(&left_view));
    let left_gp = DiffGutterPane::new(&doc_ref, &left_view, &left_scroll, false);
    assert_eq!(left_gp.width(), two);
    right_gp.refresh();
    assert_eq!(right_gp.width(), four);
    // Drawn while scrolling (nothing to check but no crash)
    spin(100);
    scroll.vadjustment().set_value(500.0);
    spin(100);
    // The diff gone: two digits again
    *doc_ref.borrow_mut() = None;
    right_gp.refresh();
    assert_eq!(right_gp.width(), two);

    win.destroy();
    spin(20);
    drop(right_gp);
}
