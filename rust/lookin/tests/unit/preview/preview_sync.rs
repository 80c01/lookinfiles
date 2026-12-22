//! Unit tests of preview_sync (rust/lookin/src/preview/preview_sync.rs): a
//! file shown again keeps the line at the top of the view (a header above
//! the lines: the first line), a line asked for opens a third down the view
//! on the next load of its file only, the preview of a file being edited
//! follows the editor's cursor, at its height in the editor; a preview
//! without lines opens at its top. Waits poll. Needs a display: skipped
//! without one.

use lookin::core::app_types::EditorTab;
use lookin::core::app_types::app_static;
use crate::support::display::no_display;
use crate::support::{cstr, iterate, Suite};
use gtk4::gdk::ffi as gdk;
use gtk4::ffi as g;
use lookin::core::app_types::{AppData};
use lookin::markup::md_out::{md_out_append, md_out_mark_source, md_out_new};
use lookin::preview::preview_state::{preview_state_free, preview_state_set_file, preview_state_set_page};
use lookin::preview::preview_sync::*;
use std::ffi::{c_char, c_int, CString};
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "preview_sync",
    display: true,
    cases: &[("kept", kept), ("goto", goto), ("editor", editor)],
    ..Suite::BASE
};

const PATH: &str = "/tmp/doc.txt";

type W = *mut g::GtkWidget;

struct Fixture {
    app: *mut AppData,
    win: W,
    view: W,
    tab: lookin::core::app_types::Tab,
    ebuf: *mut g::GtkTextBuffer,
    path_c: CString, // tab.path while it is PATH
    renamed_c: CString,
}

fn lines(n: i32, word: &str) -> String {
    (0..n).map(|i| format!("{word} {i}\n")).collect()
}

fn setup(editor: bool) -> Fixture {
    let path_c = cstr(PATH);
    // SAFETY: GTK is started; zeroed AppData and EditorTab are what g_new0() / memset gave
    let f = unsafe {
        let app: *mut AppData = crate::support::app::app_new();
        let win = g::gtk_window_new();
        g::gtk_window_set_default_size(win.cast(), 500, 300);
        (*app).window.set_ptr(win.cast());
        let bx = g::gtk_box_new(g::GTK_ORIENTATION_HORIZONTAL, 0);
        g::gtk_window_set_child(win.cast(), bx);
        let view = g::gtk_text_view_new();
        (*app).text_view.set_ptr(view);
        (*app).buffer.set_ptr(g::gtk_text_view_get_buffer(view.cast()));
        let sw = g::gtk_scrolled_window_new();
        g::gtk_widget_set_hexpand(sw, 1);
        g::gtk_scrolled_window_set_child(sw.cast(), view);
        g::gtk_box_append(bx.cast(), sw);
        let tab = EditorTab::new_tab();
        let mut ebuf = null_mut();
        if editor {
            ebuf = g::gtk_text_buffer_new(null_mut());
            let t = cstr(&lines(200, "src"));
            g::gtk_text_buffer_set_text(ebuf, t.as_ptr(), -1);
            tab.buffer.set_ptr(ebuf);
            tab.path.set(lookin::glib::cstr(path_c.as_ptr() as *mut c_char));
            tab.view.set_ptr(g::gtk_text_view_new_with_buffer(ebuf));
            let esw = g::gtk_scrolled_window_new();
            g::gtk_widget_set_hexpand(esw, 1);
            g::gtk_scrolled_window_set_child(esw.cast(), tab.view.ptr());
            g::gtk_box_append(bx.cast(), esw);
            crate::support::editor::list_set(&(*app).editors, &[tab.clone()]);
        }
        g::gtk_window_present(win.cast());
        Fixture { app, win, view, tab, ebuf, path_c, renamed_c: cstr("/tmp/renamed.txt") }
    };
    let end = Instant::now() + Duration::from_secs(5);
    // SAFETY: a live widget
    while unsafe { g::gtk_widget_get_mapped(f.view) } == 0 && Instant::now() < end {
        iterate(true);
    }
    // SAFETY: as above
    assert!(unsafe { g::gtk_widget_get_mapped(f.view) } != 0);
    set_file(f.app, PATH, "doc.txt");
    f
}

fn teardown(f: Fixture) {
    // SAFETY: the fixture's app and widgets
    unsafe {
        preview_sync_free(app_static(f.app));
        assert!(!preview_sync_made(app_static(f.app)));
        preview_state_free(app_static(f.app));
        g::gtk_window_destroy(f.win.cast());
        (*f.app).editors.borrow_mut().clear();
        if !f.ebuf.is_null() {
            gtk4::glib::gobject_ffi::g_object_unref(f.ebuf.cast());
        }
    }
    drop(f.tab);
}

fn set_file(app: *mut AppData, path: &str, name: &str) {
    let (p, n) = (cstr(path), cstr(name));
    // SAFETY: the app; C strings
    unsafe { preview_state_set_file(app_static(app), p.as_ptr(), n.as_ptr()) };
}

fn vvalue(f: &Fixture) -> f64 {
    // SAFETY: a live text view
    unsafe { g::gtk_adjustment_get_value(g::gtk_scrollable_get_vadjustment(f.view.cast())) }
}

/// The buffer line at height fraction of the preview (0: its top)
fn line_at_y(f: &Fixture, fraction: f64, top: bool) -> c_int {
    // SAFETY: a live text view
    unsafe {
        let mut visible: gdk::GdkRectangle = std::mem::zeroed();
        g::gtk_text_view_get_visible_rect(f.view.cast(), &mut visible);
        let mut it: g::GtkTextIter = std::mem::zeroed();
        let y = if top { visible.y + 1 } else { visible.y + (visible.height as f64 * fraction) as c_int };
        g::gtk_text_view_get_iter_at_location(f.view.cast(), &mut it, visible.x, y);
        g::gtk_text_iter_get_line(&it)
    }
}

/// The buffer line at the top of the preview
fn top_line(f: &Fixture) -> c_int {
    line_at_y(f, 0.0, true)
}

/// The buffer line at height fraction of the preview
fn line_at(f: &Fixture, fraction: f64) -> c_int {
    line_at_y(f, fraction, false)
}

/// Until the preview's scroll has not changed for 10 frames (5 s at most)
fn settle(f: &Fixture) {
    // SAFETY: a live, mapped widget
    let clock = unsafe { g::gtk_widget_get_frame_clock(f.view) };
    let end = Instant::now() + Duration::from_secs(5);
    let mut last = -1.0;
    let mut same = 0;
    // SAFETY: its frame clock
    let mut frame = unsafe { gdk::gdk_frame_clock_get_frame_counter(clock) };
    while same < 10 && Instant::now() < end {
        iterate(true);
        // SAFETY: as above
        let now = unsafe { gdk::gdk_frame_clock_get_frame_counter(clock) };
        if now == frame {
            // SAFETY: a live widget
            unsafe { g::gtk_widget_queue_draw(f.view) };
            continue;
        }
        frame = now;
        let v = vvalue(f);
        same = if v == last { same + 1 } else { 0 };
        last = v;
    }
}

fn set_text(f: &Fixture, text: &str) {
    let t = cstr(text);
    // SAFETY: the app's buffer; a C string
    unsafe { g::gtk_text_buffer_set_text((*f.app).buffer.ptr(), t.as_ptr(), -1) };
}

/// The preview built as the viewer does: text lines from first_line
fn show(f: &Fixture, path: &str, text: &str, first_line: c_int, keep: bool) {
    let p = cstr(path);
    // SAFETY: the app; a C string
    unsafe { preview_sync_loading(app_static(f.app), p.as_ptr()) };
    set_text(f, text);
    // SAFETY: as above
    unsafe {
        preview_sync_showing(app_static(f.app), p.as_ptr(), None, keep as c_int);
        if first_line >= 0 {
            preview_sync_text_lines(app_static(f.app), first_line);
        }
    }
    settle(f);
}

fn scroll_to_line(f: &Fixture, line: c_int) {
    // SAFETY: the app's buffer and view
    unsafe {
        let mut it: g::GtkTextIter = std::mem::zeroed();
        g::gtk_text_buffer_get_iter_at_line((*f.app).buffer.ptr(), &mut it, line);
        let (mut y, mut h) = (0, 0);
        g::gtk_text_view_get_line_yrange(f.view.cast(), &it, &mut y, &mut h);
        g::gtk_adjustment_set_value(g::gtk_scrollable_get_vadjustment(f.view.cast()), y as f64);
    }
    settle(f);
}

fn goto_line(app: *mut AppData, path: Option<&str>, line: c_int) {
    let p = path.map(cstr);
    // SAFETY: the app; NULL or a C string
    unsafe { preview_sync_goto_line(app_static(app), p.as_ref().map_or(null(), |p| p.as_ptr()), line) };
}

fn kept() {
    if no_display() {
        return;
    }
    let f = setup(false);
    let text = lines(300, "line");
    show(&f, PATH, &text, 0, true);
    assert_eq!(top_line(&f), 0);
    scroll_to_line(&f, 120);
    assert_eq!(top_line(&f), 120);
    // Shown again (saved): the same line at the top
    show(&f, PATH, &text, 0, true);
    assert_eq!(top_line(&f), 120);
    // A line inserted above: the source line kept, not the offset
    let more = format!("new line\n{text}");
    show(&f, PATH, &more, 1, true);
    assert_eq!(top_line(&f), 121);
    // keep FALSE: at its own place (the top)
    show(&f, PATH, &more, 1, false);
    assert_eq!(top_line(&f), 0);
    assert_eq!(vvalue(&f), 0.0);
    // The top of the view on a line before the text lines (a header):
    // kept as the first source line, the header out of view after
    let header = format!("header\nmore\n{text}");
    show(&f, PATH, &header, 2, false);
    assert_eq!(top_line(&f), 0);
    show(&f, PATH, &header, 2, true);
    assert_eq!(top_line(&f), 2);
    show(&f, PATH, &more, 1, false);
    // Another file: at its top
    scroll_to_line(&f, 80);
    show(&f, "/tmp/other.txt", &text, 0, true);
    assert_eq!(top_line(&f), 0);
    // The state naming another file, or another page: at the top
    show(&f, PATH, &text, 0, true);
    scroll_to_line(&f, 60);
    preview_state_set_page(app_static(f.app), 1, 2);
    show(&f, PATH, &text, 0, true);
    assert_eq!(top_line(&f), 0);
    scroll_to_line(&f, 60);
    show(&f, PATH, &text, 0, true);
    assert_eq!(top_line(&f), 60);
    set_file(f.app, "/tmp/x", "x");
    show(&f, PATH, &text, 0, true);
    assert_eq!(top_line(&f), 0);
    // Without lines (no text lines): the offset kept
    set_file(f.app, PATH, "doc.txt");
    show(&f, PATH, &text, -1, true);
    scroll_to_line(&f, 50);
    show(&f, PATH, &text, -1, true);
    assert_eq!(top_line(&f), 50);
    // The view unmapped while loading: not kept
    let p = cstr(PATH);
    // SAFETY: the fixture's widgets and app
    unsafe {
        let parent = g::gtk_widget_get_parent(f.view);
        g::gtk_widget_set_visible(parent, 0);
        preview_sync_loading(app_static(f.app), p.as_ptr());
        g::gtk_widget_set_visible(parent, 1);
        preview_sync_showing(app_static(f.app), p.as_ptr(), None, 1);
    }
    settle(&f);
    assert_eq!(top_line(&f), 0);
    teardown(f);
}

fn goto() {
    if no_display() {
        return;
    }
    let f = setup(false);
    let text = lines(300, "line");
    show(&f, PATH, &text, 0, true);
    goto_line(f.app, Some(PATH), 150);
    show(&f, PATH, &text, 0, true);
    // A third down the view
    let at = line_at(&f, 0.3);
    assert!((at - 150).abs() <= 1);
    let top = top_line(&f);
    assert!(top > 130);
    // Once only: a reload keeps its place
    show(&f, PATH, &text, 0, true);
    assert_eq!(top_line(&f), top);
    // For its file only: another file opens at its top and drops it
    goto_line(f.app, Some(PATH), 200);
    show(&f, "/tmp/other.txt", &text, 0, true);
    assert_eq!(top_line(&f), 0);
    show(&f, PATH, &text, 0, true);
    assert_eq!(top_line(&f), 0);
    // -1 or NULL: nothing asked
    goto_line(f.app, Some(PATH), -1);
    show(&f, PATH, &text, 0, true);
    assert_eq!(top_line(&f), 0);
    goto_line(f.app, None, 100);
    show(&f, PATH, &text, 0, true);
    assert_eq!(top_line(&f), 0);
    // A rendered document: its source line
    let p = cstr(PATH);
    // SAFETY: a new MdOut, freed here; the app and its buffer
    unsafe {
        let mut md = md_out_new();
        for i in 0..200 {
            md_out_mark_source(&mut md, i * 2);
            md_out_append(&mut md, b"para\n");
        }
        goto_line(f.app, Some(PATH), 160);
        preview_sync_loading(app_static(f.app), p.as_ptr());
        g::gtk_text_buffer_set_text((*f.app).buffer.ptr(), md.text.as_ptr().cast(), md.text.len() as i32);
        preview_sync_showing(app_static(f.app), p.as_ptr(), Some(&md), 1);
    }
    settle(&f);
    let at = line_at(&f, 0.3);
    assert!((at - 80).abs() <= 1);
    // keep FALSE: the line asked for is dropped
    goto_line(f.app, Some(PATH), 150);
    show(&f, PATH, &text, 0, false);
    assert_eq!(top_line(&f), 0);
    teardown(f);
}

fn place_cursor(f: &Fixture, line: c_int, scroll: Option<f64>) {
    // SAFETY: the editor's buffer and view
    unsafe {
        let mut it: g::GtkTextIter = std::mem::zeroed();
        g::gtk_text_buffer_get_iter_at_line(f.ebuf, &mut it, line);
        if let Some(yalign) = scroll {
            g::gtk_text_view_scroll_to_iter(f.tab.view.ptr().cast(), &mut it, 0.0, 1, 0.0, yalign);
            settle(f);
        }
        g::gtk_text_buffer_place_cursor(f.ebuf, &it);
    }
}

fn editor_focus(f: &Fixture) {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_grab_focus(f.tab.view.ptr()) };
}

fn editor() {
    if no_display() {
        return;
    }
    let f = setup(true);
    let text = lines(300, "line");
    show(&f, PATH, &text, 0, true);
    editor_focus(&f);
    // The cursor moved in the editor, its line at the top of the editor
    place_cursor(&f, 100, Some(0.0));
    settle(&f);
    assert!((top_line(&f) - 100).abs() <= 1);
    // The tab saved under another name: no longer followed
    f.tab.path.set(Some(f.renamed_c.to_bytes()));
    place_cursor(&f, 40, None);
    settle(&f);
    assert!((top_line(&f) - 100).abs() <= 1);
    f.tab.path.set(Some(f.path_c.to_bytes()));
    // A preview opened at its own place (keep FALSE): not followed
    show(&f, PATH, &text, 0, false);
    editor_focus(&f);
    place_cursor(&f, 60, None);
    settle(&f);
    assert_eq!(top_line(&f), 0);
    show(&f, PATH, &text, 0, true);
    place_cursor(&f, 100, Some(0.0));
    settle(&f);
    assert!((top_line(&f) - 100).abs() <= 1);
    // Shown again while editing (the editor has the focus): the cursor's
    // line, at its height in the editor
    // SAFETY: the editor's buffer and view
    unsafe {
        let mut it: g::GtkTextIter = std::mem::zeroed();
        g::gtk_text_buffer_get_iter_at_line(f.ebuf, &mut it, 150);
        set_file(f.app, "/tmp/x", "x"); // not followed meanwhile
        g::gtk_text_buffer_place_cursor(f.ebuf, &it);
        set_file(f.app, PATH, "doc.txt");
        g::gtk_text_view_scroll_to_iter(f.tab.view.ptr().cast(), &mut it, 0.0, 1, 0.0, 0.5);
    }
    settle(&f);
    assert!((top_line(&f) - 100).abs() <= 1);
    show(&f, PATH, &text, 0, false);
    assert_eq!(top_line(&f), 0);
    let (p, elsewhere) = (cstr(PATH), cstr("/tmp/elsewhere"));
    // SAFETY: the app; C strings
    unsafe { preview_sync_loading(app_static(f.app), elsewhere.as_ptr()) };
    set_text(&f, &text);
    // SAFETY: as above
    unsafe {
        preview_sync_showing(app_static(f.app), p.as_ptr(), None, 1);
        preview_sync_text_lines(app_static(f.app), 0);
    }
    settle(&f);
    assert!((line_at(&f, 0.5) - 150).abs() <= 2);
    // The focus in the preview: the cursor no longer followed
    // SAFETY: a live widget
    unsafe { g::gtk_widget_grab_focus(f.view) };
    let top = top_line(&f);
    place_cursor(&f, 20, None);
    settle(&f);
    assert_eq!(top_line(&f), top);
    // The editor last focused: followed when shown again
    // SAFETY: the app; the tab outlives it in the fixture; the editor's view
    unsafe {
        (*f.app).set_last_focused(Some(&f.tab));
        let mut it: g::GtkTextIter = std::mem::zeroed();
        g::gtk_text_buffer_get_iter_at_line(f.ebuf, &mut it, 20);
        g::gtk_text_view_scroll_to_iter(f.tab.view.ptr().cast(), &mut it, 0.0, 1, 0.0, 0.0);
    }
    settle(&f);
    // SAFETY: the fixture's window
    unsafe { g::gtk_window_set_focus(f.win.cast(), null_mut()) };
    show(&f, "/tmp/elsewhere2", &text, 0, false);
    // SAFETY: the app; C strings
    unsafe {
        preview_sync_loading(app_static(f.app), elsewhere.as_ptr());
        preview_sync_showing(app_static(f.app), p.as_ptr(), None, 1);
        preview_sync_text_lines(app_static(f.app), 0);
    }
    settle(&f);
    assert!((top_line(&f) - 20).abs() <= 1);
    teardown(f);
}
