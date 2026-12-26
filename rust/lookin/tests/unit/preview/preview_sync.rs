//! Unit tests of preview_sync (rust/lookin/src/preview/preview_sync.rs): a
//! file shown again keeps the line at the top of the view (a header above
//! the lines: the first line), a line asked for opens a third down the view
//! on the next load of its file only, the preview of a file being edited
//! follows the editor's cursor, at its height in the editor; a preview
//! without lines opens at its top. Waits poll. Needs a display: skipped
//! without one.

use crate::support::app::{app_new, text_view};
use crate::support::display::no_display;
use crate::support::editor::{list_set, tab_new};
use crate::support::gui::{parent, to};
use crate::support::{iterate, wait_for, Suite};
use gtk4::prelude::*;
use gtk4::{Adjustment, Orientation, ScrolledWindow, TextBuffer, TextView, Widget, Window};
use lookin::core::app_types::{App, Tab};
use lookin::markup::md_out::{md_out_append, md_out_mark_source, md_out_new};
use lookin::preview::preview_state::{self, preview_state_free, preview_state_set_page};
use lookin::preview::preview_sync::*;
use std::ffi::c_int;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "preview_sync",
    display: true,
    cases: &[("kept", kept), ("goto", goto), ("editor", editor)],
    ..Suite::BASE
};

const PATH: &str = "/tmp/doc.txt";

struct Fixture {
    app: App,
    win: Window,
    view: TextView,
    tab: Tab,
    ebuf: TextBuffer, // the editor's, in the tab with setup(true)
}

fn lines(n: i32, word: &str) -> String {
    (0..n).map(|i| format!("{word} {i}\n")).collect()
}

/// view in a scrolled window, sharing the width
fn scrolled(view: &TextView) -> ScrolledWindow {
    let sw = ScrolledWindow::new();
    sw.set_hexpand(true);
    sw.set_child(Some(view));
    sw
}

fn setup(editor: bool) -> Fixture {
    let app = app_new();
    let win = Window::new();
    win.set_default_size(500, 300);
    app.window.set(Some(&win));
    let bx = gtk4::Box::new(Orientation::Horizontal, 0);
    win.set_child(Some(&bx));
    let view = text_view(app);
    bx.append(&scrolled(&view));
    let tab = tab_new(None, None);
    let ebuf = TextBuffer::new(None);
    if editor {
        ebuf.set_text(&lines(200, "src"));
        tab.buffer.set(Some(&ebuf));
        tab.path.set(Some(PATH.as_bytes()));
        let eview = TextView::with_buffer(&ebuf);
        tab.view.set(Some(eview.upcast_ref()));
        bx.append(&scrolled(&eview));
        list_set(&app.editors, std::slice::from_ref(&tab));
    }
    win.present();
    assert!(wait_for(Duration::from_secs(5), || view.is_mapped()));
    set_file(app, PATH, "doc.txt");
    Fixture { app, win, view, tab, ebuf }
}

fn teardown(f: Fixture) {
    preview_sync_free(f.app);
    assert!(!preview_sync_made(f.app));
    preview_state_free(f.app);
    f.win.destroy();
    f.app.editors.borrow_mut().clear();
}

fn set_file(app: App, path: &str, name: &str) {
    preview_state::set_file(app, Some(path.as_bytes()), Some(name.as_bytes()));
}

fn editor_view(f: &Fixture) -> TextView {
    to(f.tab.view.get().expect("the editor's view"))
}

fn vadj(f: &Fixture) -> Adjustment {
    f.view.vadjustment().unwrap()
}

fn vvalue(f: &Fixture) -> f64 {
    vadj(f).value()
}

/// The buffer line at height fraction of the preview (0: its top)
fn line_at_y(f: &Fixture, fraction: f64, top: bool) -> c_int {
    let visible = f.view.visible_rect();
    let y = visible.y() + if top { 1 } else { (visible.height() as f64 * fraction) as c_int };
    f.view.line_at_y(y).0.line()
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
    let clock = f.view.frame_clock().expect("a frame clock");
    let end = Instant::now() + Duration::from_secs(5);
    let mut last = -1.0;
    let mut same = 0;
    let mut frame = clock.frame_counter();
    while same < 10 && Instant::now() < end {
        iterate(true);
        let now = clock.frame_counter();
        if now == frame {
            f.view.queue_draw();
            continue;
        }
        frame = now;
        let v = vvalue(f);
        same = if v == last { same + 1 } else { 0 };
        last = v;
    }
}

fn set_text(f: &Fixture, text: &str) {
    f.app.buffer.get().unwrap().set_text(text);
}

/// The preview built as the viewer does: text lines from first_line
fn show(f: &Fixture, path: &str, text: &str, first_line: c_int, keep: bool) {
    preview_sync_loading(f.app, path.as_bytes());
    set_text(f, text);
    preview_sync_showing(f.app, path.as_bytes(), None, keep);
    if first_line >= 0 {
        preview_sync_text_lines(f.app, first_line);
    }
    settle(f);
}

fn scroll_to_line(f: &Fixture, line: c_int) {
    let it = f.app.buffer.get().unwrap().iter_at_line(line).unwrap();
    vadj(f).set_value(f.view.line_yrange(&it).0 as f64);
    settle(f);
}

fn goto_line(app: App, path: Option<&str>, line: c_int) {
    preview_sync_goto_line(app, path.map(str::as_bytes), line);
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
    preview_state_set_page(f.app, 1, 2);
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
    let parent = parent(&f.view);
    parent.set_visible(false);
    preview_sync_loading(f.app, PATH.as_bytes());
    parent.set_visible(true);
    preview_sync_showing(f.app, PATH.as_bytes(), None, true);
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
    let mut md = md_out_new();
    for i in 0..200 {
        md_out_mark_source(&mut md, i * 2);
        md_out_append(&mut md, b"para\n");
    }
    goto_line(f.app, Some(PATH), 160);
    preview_sync_loading(f.app, PATH.as_bytes());
    set_text(&f, std::str::from_utf8(&md.text).unwrap());
    preview_sync_showing(f.app, PATH.as_bytes(), Some(&md), true);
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
    let mut it = f.ebuf.iter_at_line(line).unwrap();
    if let Some(yalign) = scroll {
        editor_view(f).scroll_to_iter(&mut it, 0.0, true, 0.0, yalign);
        settle(f);
    }
    f.ebuf.place_cursor(&f.ebuf.iter_at_line(line).unwrap());
}

fn editor_focus(f: &Fixture) {
    editor_view(f).grab_focus();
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
    f.tab.path.set(Some(b"/tmp/renamed.txt"));
    place_cursor(&f, 40, None);
    settle(&f);
    assert!((top_line(&f) - 100).abs() <= 1);
    f.tab.path.set(Some(PATH.as_bytes()));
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
    let mut it = f.ebuf.iter_at_line(150).unwrap();
    set_file(f.app, "/tmp/x", "x"); // not followed meanwhile
    f.ebuf.place_cursor(&it);
    set_file(f.app, PATH, "doc.txt");
    editor_view(&f).scroll_to_iter(&mut it, 0.0, true, 0.0, 0.5);
    settle(&f);
    assert!((top_line(&f) - 100).abs() <= 1);
    show(&f, PATH, &text, 0, false);
    assert_eq!(top_line(&f), 0);
    preview_sync_loading(f.app, b"/tmp/elsewhere");
    set_text(&f, &text);
    preview_sync_showing(f.app, PATH.as_bytes(), None, true);
    preview_sync_text_lines(f.app, 0);
    settle(&f);
    assert!((line_at(&f, 0.5) - 150).abs() <= 2);
    // The focus in the preview: the cursor no longer followed
    f.view.grab_focus();
    let top = top_line(&f);
    place_cursor(&f, 20, None);
    settle(&f);
    assert_eq!(top_line(&f), top);
    // The editor last focused: followed when shown again
    f.app.set_last_focused(Some(&f.tab));
    let mut it = f.ebuf.iter_at_line(20).unwrap();
    editor_view(&f).scroll_to_iter(&mut it, 0.0, true, 0.0, 0.0);
    settle(&f);
    GtkWindowExt::set_focus(&f.win, None::<&Widget>);
    show(&f, "/tmp/elsewhere2", &text, 0, false);
    preview_sync_loading(f.app, b"/tmp/elsewhere");
    preview_sync_showing(f.app, PATH.as_bytes(), None, true);
    preview_sync_text_lines(f.app, 0);
    settle(&f);
    assert!((top_line(&f) - 20).abs() <= 1);
    teardown(f);
}
