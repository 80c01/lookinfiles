//! Unit tests of diff_tab_render (rust/lookin/src/preview/diff_tab_render.rs):
//! the split render (both texts, a row per line, the line tags of each
//! kind, the word spans of a modified row, the spans out of range skipped),
//! the unified render (hunk headers with their counts, the context around a
//! change, nearby hunks merged, the source line of each line, "Files are
//! identical." alone), the gutters (wider for more digits, each side's
//! lines, no diff handled). Needs a display: skipped without one.

use crate::support::display::no_display;
use crate::support::{cstr, iterate, owned, setenv, Suite};
use gtk4::ffi as g;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use gtk4::prelude::*;
use lookin::formats::side_diff::{side_diff_compute, SideDiffDoc, SideDiffRow, SideDiffSpan};
use lookin::preview::diff_tab_render::{diff_render_split, diff_render_unified, DiffDocRef, DiffGutterPane,
                                       DiffUnified};
use std::ffi::{c_char, c_int, c_uint};
use std::ptr::{null, null_mut};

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

// SideDiffKind (formats/side_diff.rs)
use lookin::formats::side_diff::{SIDE_DIFF_ADDED, SIDE_DIFF_EQUAL, SIDE_DIFF_MODIFIED, SIDE_DIFF_REMOVED};

use gtk4::pango::ffi::PANGO_WEIGHT_BOLD;
use gtk4::pango::ffi::PANGO_UNDERLINE_SINGLE;

type Buf = *mut g::GtkTextBuffer;

/// A diff on the heap, as the diff tab keeps it (side_diff_free())
fn diff(left: &str, right: &str) -> *mut SideDiffDoc {
    Box::into_raw(Box::new(side_diff_compute(left.as_bytes(), right.as_bytes())))
}

/// # Safety
/// `doc` is a diff of diff(), freed once.
unsafe fn side_diff_free(doc: *mut SideDiffDoc) {
    drop(Box::from_raw(doc));
}

fn rows_len(doc: *mut SideDiffDoc) -> usize {
    // SAFETY: a live doc
    unsafe { (*doc).rows.len() }
}

fn row(doc: *mut SideDiffDoc, i: usize) -> *mut SideDiffRow {
    // SAFETY: a live doc owning its rows
    unsafe { &mut (*doc).rows[i] }
}

/// The buffer as a gtk4-rs object
fn rs(buf: Buf) -> gtk4::TextBuffer {
    // SAFETY: a live buffer
    unsafe { gtk4::glib::translate::from_glib_none(buf) }
}

fn new_buffer() -> Buf {
    // SAFETY: GTK is started
    unsafe { g::gtk_text_buffer_new(null_mut()) }
}

fn iter() -> g::GtkTextIter {
    // SAFETY: a plain structure, filled by GTK before use
    unsafe { std::mem::zeroed() }
}

fn text_of(b: Buf) -> String {
    let (mut s, mut e) = (iter(), iter());
    // SAFETY: a live buffer; the text is handed over
    unsafe {
        g::gtk_text_buffer_get_bounds(b, &mut s, &mut e);
        owned(g::gtk_text_buffer_get_text(b, &s, &e, 0)).unwrap()
    }
}

fn line_text(b: Buf, line: c_int) -> String {
    let mut s = iter();
    // SAFETY: a live buffer; the text is handed over
    unsafe {
        g::gtk_text_buffer_get_iter_at_line(b, &mut s, line);
        let mut e = s;
        if g::gtk_text_iter_ends_line(&e) == 0 {
            g::gtk_text_iter_forward_to_line_end(&mut e);
        }
        owned(g::gtk_text_buffer_get_text(b, &s, &e, 0)).unwrap()
    }
}

fn lookup(b: Buf, name: &str) -> *mut g::GtkTextTag {
    let n = cstr(name);
    // SAFETY: a live buffer
    unsafe { g::gtk_text_tag_table_lookup(g::gtk_text_buffer_get_tag_table(b), n.as_ptr()) }
}

fn has_tag(b: Buf, line: c_int, offset: c_int, name: &str) -> bool {
    let tag = lookup(b, name);
    if tag.is_null() {
        return false;
    }
    let mut it = iter();
    // SAFETY: a live buffer and tag
    unsafe {
        g::gtk_text_buffer_get_iter_at_line_offset(b, &mut it, line, offset);
        g::gtk_text_iter_has_tag(&it, tag) != 0
    }
}

/// The tagged text of name, in runs joined by '|'
fn tagged(b: Buf, name: &str) -> String {
    let tag = lookup(b, name);
    let mut s = String::new();
    let mut it = iter();
    // SAFETY: a live buffer and tag; the texts are handed over
    unsafe {
        g::gtk_text_buffer_get_start_iter(b, &mut it);
        loop {
            if g::gtk_text_iter_starts_tag(&it, tag) != 0 {
                let mut end = it;
                g::gtk_text_iter_forward_to_tag_toggle(&mut end, tag);
                let t = owned(g::gtk_text_iter_get_text(&it, &end)).unwrap();
                if !s.is_empty() {
                    s.push('|');
                }
                s.push_str(&t);
                it = end;
            }
            if g::gtk_text_iter_forward_to_tag_toggle(&mut it, tag) == 0 {
                break;
            }
        }
    }
    s
}

fn split() {
    if no_display() {
        return;
    }
    let doc = diff("same\nold word\ngone\nend\nlast\n", "same\nnew word\nend\nadded\nlast\n");
    let l = new_buffer();
    let r = new_buffer();
    // SAFETY: a doc and two buffers; no gutters
    unsafe { diff_render_split(&*doc, &rs(l), &rs(r), None, None) };
    let n = rows_len(doc);
    // SAFETY: live buffers
    unsafe {
        assert_eq!(g::gtk_text_buffer_get_line_count(l), n as c_int);
        assert_eq!(g::gtk_text_buffer_get_line_count(r), n as c_int);
    }
    let (mut seen_mod, mut seen_add, mut seen_rem) = (false, false, false);
    for i in 0..n {
        let rw = row(doc, i);
        let line = i as c_int;
        // SAFETY: a live row
        unsafe {
            assert_eq!(line_text(l, line).as_bytes(), &(*rw).left_text[..]);
            assert_eq!(line_text(r, line).as_bytes(), &(*rw).right_text[..]);
        }
        // SAFETY: a live row
        match unsafe { (*rw).kind } {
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
    let hunk = lookup(l, "diff-hunk");
    assert!(!hunk.is_null());
    let mut weight: c_int = 0;
    // SAFETY: a live tag; an int property read into an int, NULL-terminated
    unsafe { gobject::g_object_get(hunk.cast(), c"weight".as_ptr(), &mut weight as *mut c_int, null::<c_char>()) };
    assert_eq!(weight, PANGO_WEIGHT_BOLD);
    let word = lookup(r, "diff-added-word");
    let mut underline: c_int = 0;
    // SAFETY: a live tag; an enum property read into an int, NULL-terminated
    unsafe {
        gobject::g_object_get(word.cast(), c"underline".as_ptr(), &mut underline as *mut c_int, null::<c_char>())
    };
    assert_eq!(underline, PANGO_UNDERLINE_SINGLE);
    assert!(!lookup(r, "diff-subtle").is_null());

    // Spans: one valid on a multi-byte line, the others skipped
    for i in 0..n {
        let rw = row(doc, i);
        // SAFETY: a live row of the doc, its text and spans owned by it
        unsafe {
            if (*rw).kind != SIDE_DIFF_MODIFIED {
                continue;
            }
            (*rw).left_text = "éé abc".as_bytes().to_vec();
            // "a" (bytes 5 to 6, characters 3 to 4); empty, reversed, past
            // the line's 8 bytes
            let spans = [
                SideDiffSpan { start: 5, end: 6 },
                SideDiffSpan { start: 3, end: 3 },
                SideDiffSpan { start: 4, end: 2 },
                SideDiffSpan { start: 6, end: 99 },
                SideDiffSpan { start: 7, end: 10 },
            ];
            (*rw).left_spans = spans.to_vec();
        }
    }
    // SAFETY: as above
    unsafe { diff_render_split(&*doc, &rs(l), &rs(r), None, None) };
    assert_eq!(tagged(l, "diff-removed-word"), "a");
    // SAFETY: owned here, freed once
    unsafe {
        side_diff_free(doc);
        gobject::g_object_unref(l.cast());
        gobject::g_object_unref(r.cast());
    }
}

fn unified() {
    if no_display() {
        return;
    }
    let u = new_buffer();
    let last = std::cell::RefCell::new(DiffUnified { src_lines: vec![42], ..DiffUnified::default() });
    let render = |doc: *mut SideDiffDoc| {
        // SAFETY: a live doc
        *last.borrow_mut() = diff_render_unified(unsafe { &*doc }, &rs(u));
    };
    let free = |doc: *mut SideDiffDoc| {
        // SAFETY: a doc of side_diff_compute(), freed once
        unsafe { side_diff_free(doc) }
    };

    // Identical: the message alone, subtle
    let doc = diff("a\nb\n", "a\nb\n");
    render(doc);
    assert_eq!(text_of(u), "Files are identical.");
    assert!(has_tag(u, 0, 0, "diff-subtle"));
    assert_eq!(last.borrow().hunks.len() as c_uint, 0);
    assert_eq!(last.borrow().src_lines.len() as c_uint, 0);
    free(doc);

    // One change in 20 lines: 3 lines of context each side
    let mut a = String::new();
    let mut b = String::new();
    for i in 1..=20 {
        a.push_str(&format!("l{i}\n"));
        b.push_str(&if i == 10 { format!("L{i}\n") } else { format!("l{i}\n") });
    }
    let doc = diff(&a, &b);
    render(doc);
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
    assert_eq!(last.borrow().hunks.len() as c_uint, 1);
    assert_eq!(last.borrow().hunks[0], 0);
    assert_eq!(last.borrow().src_lines.len() as c_uint, 9);
    assert_eq!(last.borrow().src_right.len() as c_uint, 9);
    let want_lines: [c_int; 9] = [7, 7, 8, 9, 10, 10, 11, 12, 13];
    let want_right: [glib::gboolean; 9] = [1, 1, 1, 1, 0, 1, 1, 1, 1];
    for i in 0..9 {
        assert_eq!(last.borrow().src_lines[i], want_lines[i]);
        assert_eq!((last.borrow().src_right[i] as glib::gboolean), want_right[i]);
    }
    assert!(has_tag(u, 0, 0, "diff-hunk"));
    assert!(has_tag(u, 4, 0, "diff-removed"));
    assert!(has_tag(u, 5, 0, "diff-added"));
    assert!(!has_tag(u, 3, 0, "diff-removed"));
    assert!(!has_tag(u, 6, 0, "diff-added"));
    free(doc);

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
        render(doc);
        assert_eq!(last.borrow().hunks.len() as c_uint, if gap == 6 { 1 } else { 2 });
        if gap == 7 {
            assert_eq!(line_text(u, last.borrow().hunks[1] as c_int), "@@ -10,7 +10,7 @@");
        }
        free(doc);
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
    render(doc);
    assert_eq!(last.borrow().hunks.len() as c_uint, 2);
    let second = last.borrow().hunks[1];
    assert_eq!(line_text(u, second as c_int), "@@ -17,7 +19,7 @@");
    assert_eq!(last.borrow().src_lines[second as usize], 19);
    assert_ne!((last.borrow().src_right[second as usize] as glib::gboolean), 0);
    // Its first context line: right line 19 (left 17)
    assert_eq!(last.borrow().src_lines[second as usize + 1], 19);
    free(doc);

    // Only added lines at the start: the hunk's line is the right one
    let doc = diff("x\n", "new\nx\n");
    render(doc);
    assert_eq!(text_of(u), "@@ -1,1 +1,2 @@\n          1 + new\n    1     2   x");
    assert_eq!(last.borrow().src_lines[0], 1);
    assert_ne!((last.borrow().src_right[0] as glib::gboolean), 0);
    free(doc);
    // Only removed lines, nothing left: the left one
    let doc = diff("gone\n", "");
    render(doc);
    assert_eq!(last.borrow().src_lines[0], 1);
    assert_eq!((last.borrow().src_right[0] as glib::gboolean), 0);
    free(doc);

    // SAFETY: owned here, freed once
    unsafe {
        gobject::g_object_unref(u.cast());
    }
}

fn spin(ms: i64) {
    // SAFETY: plain GLib calls
    let end = unsafe { glib::g_get_monotonic_time() } + ms * 1000;
    // SAFETY: as above
    while unsafe { glib::g_get_monotonic_time() } < end {
        if !iterate(false) {
            // SAFETY: as above
            unsafe { glib::g_usleep(1000) };
        }
    }
}

fn gutter() {
    if no_display() {
        return;
    }
    // SAFETY: GTK is started; the pane and the doc pointer outlive the
    // window (destroyed before the end of this function)
    unsafe {
        let win = g::gtk_window_new();
        g::gtk_window_set_default_size(win.cast(), 400, 300);
        let view = g::gtk_text_view_new();
        let scroll = g::gtk_scrolled_window_new();
        g::gtk_scrolled_window_set_child(scroll.cast(), view);
        g::gtk_window_set_child(win.cast(), scroll);
        let buf = g::gtk_text_view_get_buffer(view.cast());
        let other = new_buffer();
        // The pane reads the doc it shares with its tab
        let doc_ref = DiffDocRef::default();
        let view_rs: gtk4::TextView = gtk4::glib::translate::from_glib_none(view.cast::<g::GtkTextView>());
        let scroll_rs: gtk4::ScrolledWindow = gtk4::glib::translate::from_glib_none(scroll.cast::<g::GtkScrolledWindow>());
        let right_gp = DiffGutterPane::new(&doc_ref, &view_rs, &scroll_rs, true);
        let area: *mut g::GtkWidget = gtk4::glib::translate::ToGlibPtr::to_glib_none(right_gp.area().upcast_ref::<gtk4::Widget>()).0;
        assert_ne!(g::gtk_widget_is_ancestor(area, view), 0);
        // No doc: two digits
        let layout = g::gtk_widget_create_pango_layout(view, c"0".as_ptr());
        let mut digit: c_int = 0;
        gtk4::pango::ffi::pango_layout_get_pixel_size(layout, &mut digit, null_mut());
        gobject::g_object_unref(layout.cast());
        let digit = digit.max(6);
        // 8 before, the digits, 8 after, the 3-pixel bar
        let two = right_gp.width();
        assert_eq!(two, 8 + 2 * digit + 8 + 3);
        assert_eq!(g::gtk_drawing_area_get_content_width(area.cast()), two);
        let mut rw: c_int = 0;
        g::gtk_widget_get_size_request(area, &mut rw, null_mut());
        assert_eq!(rw, two);

        // 1000 lines on the right: four digits; the left side's 1 line: two
        let mut a = String::new();
        for i in 0..1000 {
            a.push_str(&format!("line {i}\n"));
        }
        *doc_ref.borrow_mut() = Some(side_diff_compute(b"x\n", a.as_bytes()));
        g::gtk_window_present(win.cast());
        diff_render_split(doc_ref.borrow().as_ref().unwrap(), &rs(other), &rs(buf), None, Some(&right_gp));
        let four = right_gp.width();
        assert_eq!(four, 8 + 4 * digit + 8 + 3);
        assert_eq!(g::gtk_drawing_area_get_content_width(area.cast()), four);
        // The left side of the same view: two digits
        let left_view: gtk4::TextView = gtk4::TextView::new();
        let left_scroll = gtk4::ScrolledWindow::new();
        left_scroll.set_child(Some(&left_view));
        let left_gp = DiffGutterPane::new(&doc_ref, &left_view, &left_scroll, false);
        assert_eq!(left_gp.width(), two);
        right_gp.refresh();
        assert_eq!(right_gp.width(), four);
        // Drawn while scrolling (nothing to check but no crash)
        spin(100);
        scroll_rs.vadjustment().set_value(500.0);
        spin(100);
        // The diff gone: two digits again
        *doc_ref.borrow_mut() = None;
        right_gp.refresh();
        assert_eq!(right_gp.width(), two);

        g::gtk_window_destroy(win.cast());
        spin(20);
        drop(right_gp);
        gobject::g_object_unref(other.cast());
    }
}
