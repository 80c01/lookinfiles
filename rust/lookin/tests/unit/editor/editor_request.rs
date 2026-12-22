//! editor_request: the request path taken, a file opened in a real editor
//! tab (no notice), a missing file or a folder giving the "Cannot edit"
//! notice with the base name, nothing without a request or an app.

use lookin::core::app_types::app_static;
use crate::support::app::{app_new as zeroed_app, gstr, notice, notice_clear, spin};
use crate::support::display::{no_display, window};
use crate::support::{set_contents, setenv, tmp_dir, Suite};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use lookin::core::app_events::app_notice_get;
use lookin::core::app_types::{AppData};
use lookin::editor::editor_request::editor_edit_requested;
use std::ptr::null_mut;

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

fn app_new() -> (*mut AppData, *mut GtkWidget) {
    let app = zeroed_app();
    // SAFETY: a zeroed AppData, GTK started
    unsafe {
        (*app).buffer.set_ptr(g::gtk_text_buffer_new(null_mut()));
        crate::support::app::with_notebook(app);
        g::gtk_notebook_append_page((*app).notebook.ptr().cast(), g::gtk_label_new(c"preview".as_ptr()), g::gtk_label_new(c"Preview".as_ptr()));
        let win = window((*app).notebook.ptr());
        (*app).window.set_ptr(win.cast());
        (app, win)
    }
}

fn request(app: *mut AppData) {
    editor_edit_requested(app_static(app));
}

fn n_editors(app: *mut AppData) -> u32 {
    // SAFETY: a live AppData
    unsafe { (*app).editors.borrow().len() as u32 }
}

fn destroy(win: *mut GtkWidget) {
    // SAFETY: the window of app_new()
    unsafe { g::gtk_window_destroy(win.cast()) };
    spin(20);
}

fn missing() {
    if no_display() {
        return;
    }
    let (app, win) = app_new();
    let dir = tmp_dir("editor_request_XXXXXX");
    // SAFETY: the case's AppData
    unsafe {
        (*app).edit_request_path.set(lookin::glib::take(gstr(dir.join("gone.txt").to_str().unwrap())).as_deref());
        request(app);
        assert!(!(*app).edit_request_path.is_set());
        assert_eq!(notice(app).as_deref(), Some("Cannot edit “gone.txt”"));
        assert!((*app).editors.borrow().is_empty());
        // A folder cannot be edited either
        notice_clear(app);
        (*app).edit_request_path.set(lookin::glib::take(gstr(dir.to_str().unwrap())).as_deref());
        request(app);
        assert!(!(*app).edit_request_path.is_set());
        let base = dir.file_name().unwrap().to_str().unwrap();
        let want = format!("Cannot edit “{base}”");
        assert_eq!(notice(app).as_deref(), Some(want.as_str()));
        let mut undo = 1;
        app_notice_get(app_static(app), &mut undo, null_mut());
        assert_eq!(undo, 0);
    }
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
    let (app, win) = app_new();
    let dir = tmp_dir("editor_request_XXXXXX");
    let path = dir.join("notes.txt");
    let p = path.to_str().unwrap();
    set_contents(&path, "one\ntwo\n");
    // SAFETY: the case's AppData; its first editor is an EditorTab
    unsafe {
        (*app).edit_request_path.set(lookin::glib::take(gstr(p)).as_deref());
        request(app);
        spin(50);
        assert!(!(*app).edit_request_path.is_set());
        assert_eq!(notice(app), None);
        assert_eq!(n_editors(app), 1);
        let tab = crate::support::editor::list_tabs(&(*app).editors)[0].clone();
        assert_eq!(crate::support::text(&(*tab).path).as_deref(), Some(p));
        // Asked again: its tab, no second one
        (*app).edit_request_path.set(lookin::glib::take(gstr(p)).as_deref());
        request(app);
        spin(50);
        assert_eq!(n_editors(app), 1);
        assert_eq!(notice(app), None);
    }
    std::fs::remove_file(&path).unwrap();
    std::fs::remove_dir(&dir).unwrap();
    destroy(win);
}
