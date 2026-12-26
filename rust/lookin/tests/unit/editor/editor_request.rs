//! editor_request: the request path taken, a file opened in a real editor
//! tab (no notice), a missing file or a folder giving the "Cannot edit"
//! notice with the base name, nothing without a request or an app.

use crate::support::app::{app_new, label_page, new_notebook, notice, notice_clear, spin};
use crate::support::display::no_display;
use crate::support::editor::list_tabs;
use crate::support::gui::window;
use crate::support::{set_contents, setenv, text, tmp_dir, Suite};
use gtk4::prelude::*;
use gtk4::{TextBuffer, Window};
use lookin::core::app_events::notice_get;
use lookin::core::app_types::App;
use lookin::editor::editor_request::editor_edit_requested;

pub const SUITE: Suite = Suite {
    name: "editor_request",
    display: true,
    cases: &[("missing", missing), ("open", open)],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

/// An application with a preview, its window, and app.preview.buffer (held)
fn world() -> (App, Window, TextBuffer) {
    let app = app_new();
    let buffer = TextBuffer::new(None);
    app.preview.buffer.set(Some(&buffer));
    let nb = new_notebook(app);
    label_page(&nb, "preview", "Preview");
    let win = window(&nb);
    app.frame.window.set(Some(&win));
    (app, win, buffer)
}

fn request(app: App) {
    editor_edit_requested(app);
}

fn n_editors(app: App) -> usize {
    app.editors.tabs.borrow().len()
}

fn destroy(win: Window) {
    win.destroy();
    spin(20);
}

fn missing() {
    if no_display() {
        return;
    }
    let (app, win, _buffer) = world();
    let dir = tmp_dir("editor_request_XXXXXX");
    app.requests.edit_path.set(Some(dir.join("gone.txt").to_str().unwrap().as_bytes()));
    request(app);
    assert!(!app.requests.edit_path.is_set());
    assert_eq!(notice(app).as_deref(), Some("Cannot edit “gone.txt”"));
    assert!(app.editors.tabs.borrow().is_empty());
    // A folder cannot be edited either
    notice_clear(app);
    app.requests.edit_path.set(Some(dir.to_str().unwrap().as_bytes()));
    request(app);
    assert!(!app.requests.edit_path.is_set());
    let base = dir.file_name().unwrap().to_str().unwrap();
    let want = format!("Cannot edit “{base}”");
    assert_eq!(notice(app).as_deref(), Some(want.as_str()));
    assert!(!notice_get(app).1);
    // No request: nothing
    notice_clear(app);
    request(app);
    assert_eq!(notice(app), None);
    std::fs::remove_dir(&dir).unwrap();
    destroy(win);
}

fn open() {
    if no_display() {
        return;
    }
    let (app, win, _buffer) = world();
    let dir = tmp_dir("editor_request_XXXXXX");
    let path = dir.join("notes.txt");
    let p = path.to_str().unwrap();
    set_contents(&path, "one\ntwo\n");
    app.requests.edit_path.set(Some(p.as_bytes()));
    request(app);
    spin(50);
    assert!(!app.requests.edit_path.is_set());
    assert_eq!(notice(app), None);
    assert_eq!(n_editors(app), 1);
    let tab = list_tabs(&app.editors.tabs)[0].clone();
    assert_eq!(text(&tab.path).as_deref(), Some(p));
    // Asked again: its tab, no second one
    app.requests.edit_path.set(Some(p.as_bytes()));
    request(app);
    spin(50);
    assert_eq!(n_editors(app), 1);
    assert_eq!(notice(app), None);
    std::fs::remove_file(&path).unwrap();
    std::fs::remove_dir(&dir).unwrap();
    destroy(win);
}
