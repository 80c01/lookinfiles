//! Unit tests of deep_search_request (rust/lookin/src/search/deep_search_request.rs):
//! a request of the Disk Usage tab fills the Deep Search tab (read back with
//! deep_search_tab_read_saved()) with its folder and criteria, files only,
//! hidden entries included; no request, no folder or no app: nothing opened.
//! Needs a display: skipped without one.

use crate::support::display::{no_display, window};
use crate::support::{borrowed, cstr, iterate, setenv, tmp_dir, Suite};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use lookin::core::app_types::AppData;
use lookin::search::deep_search_request::{deep_search_request_run, DeepSearchRequest};
use lookin::search::deep_search_store::{saved_deep_search_clear, SavedDeepSearch};
use lookin::search::deep_search_tab::{deep_search_tab_close, deep_search_tab_read_saved};
use std::ffi::{c_int, c_void, CString};
use std::path::PathBuf;
use std::ptr::null;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "deep_search_request",
    display: true,
    cases: &[("run", run), ("nothing", nothing)],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

/// DEEP_KIND_FILES of deep_query.h (private in the Rust)
const DEEP_KIND_FILES: c_int = 1;

fn spin(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        if !iterate(false) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

struct World {
    app: *mut AppData,
    win: *mut GtkWidget,
    dir: PathBuf,
}

fn world_new() -> World {
    // SAFETY: GTK is started (no_display() was false); a zeroed AppData is
    // what g_new0() gave; the widgets go into the test's window
    unsafe {
        let app: *mut AppData = Box::into_raw(Box::new(std::mem::zeroed()));
        (*app).viewer_box = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
        (*app).notebook = g::gtk_notebook_new();
        g::gtk_widget_set_vexpand((*app).notebook, 1);
        g::gtk_box_append((*app).viewer_box.cast(), (*app).notebook);
        g::gtk_notebook_append_page((*app).notebook.cast(), g::gtk_label_new(c"preview".as_ptr()), g::gtk_label_new(c"Preview".as_ptr()));
        (*app).num_workspaces = 1;
        let win = window((*app).viewer_box);
        g::gtk_window_set_default_size(win.cast(), 1000, 700);
        (*app).window = win.cast();
        let dir = tmp_dir("dsreq-XXXXXX");
        (*app).base_dir = glib::ffi::g_strdup(c"/".as_ptr());
        World { app, win, dir }
    }
}

fn world_free(w: &mut World) {
    // SAFETY: the world of world_new()
    unsafe { deep_search_tab_close(w.app) };
    spin(100);
    // SAFETY: the test's window
    unsafe { g::gtk_window_destroy(w.win.cast()) };
    spin(50);
    let _ = std::fs::remove_dir(&w.dir);
    // SAFETY: base_dir from g_strdup()
    unsafe { glib::ffi::g_free((*w.app).base_dir.cast()) };
}

fn s(p: *const std::ffi::c_char) -> Option<&'static str> {
    // SAFETY: NULL or a string of the SavedDeepSearch, read before it is cleared
    unsafe { borrowed(p) }
}

fn read_saved(app: *mut AppData) -> SavedDeepSearch {
    // SAFETY: zeroed is a valid SavedDeepSearch to fill; app is the world's
    unsafe {
        let mut s: SavedDeepSearch = std::mem::zeroed();
        assert!(deep_search_tab_read_saved(app, &mut s) != 0);
        s
    }
}

fn run() {
    if no_display() {
        return;
    }
    let mut w = world_new();
    let app = w.app;
    // SAFETY: the world's widgets
    unsafe { g::gtk_widget_set_visible((*app).viewer_box, 0) };
    let dir = cstr(w.dir.to_str().unwrap());
    let strs: Vec<CString> = ["c, h", "1024", "10M", "7d", "2030-01-01", "/build"].iter().map(|t| cstr(t)).collect();
    let r = DeepSearchRequest {
        folder: dir.as_ptr(),
        extensions: strs[0].as_ptr(),
        min_size: strs[1].as_ptr(),
        max_size: strs[2].as_ptr(),
        after: strs[3].as_ptr(),
        before: strs[4].as_ptr(),
        exclude: strs[5].as_ptr(),
    };
    // SAFETY: r outlives its use by the app
    unsafe {
        (*app).deep_search_request = (&r as *const DeepSearchRequest).cast::<c_void>();
        deep_search_request_run(app);
    }
    spin(100);
    // SAFETY: the world's widgets
    unsafe {
        assert!(!(*app).deep_search_page.is_null());
        assert!(g::gtk_widget_get_visible((*app).viewer_box) != 0);
        let nb = (*app).notebook.cast::<g::GtkNotebook>();
        assert_eq!(g::gtk_notebook_get_current_page(nb), g::gtk_notebook_page_num(nb, (*app).deep_search_page));
    }
    let mut sv = read_saved(app);
    assert_eq!(s(sv.folder), w.dir.to_str());
    assert_eq!(sv.use_current_folder, 0);
    assert_eq!(s(sv.extensions), Some("c, h"));
    assert_eq!(s(sv.min_size), Some("1024"));
    assert_eq!(s(sv.max_size), Some("10M"));
    assert_eq!(s(sv.after), Some("7d"));
    assert_eq!(s(sv.before), Some("2030-01-01"));
    assert_eq!(s(sv.exclude), Some("/build"));
    assert!(sv.name.is_null());
    assert!(sv.content.is_null());
    assert!(sv.depth.is_null());
    assert_eq!(sv.family, -1);
    assert_eq!(sv.kind, DEEP_KIND_FILES);
    assert!(sv.hidden != 0);
    assert!(sv.one_filesystem != 0);
    // SAFETY: filled by deep_search_tab_read_saved()
    unsafe { saved_deep_search_clear(&mut sv) };
    // Only a folder: the other criteria empty
    let bare = DeepSearchRequest {
        folder: dir.as_ptr(),
        extensions: null(),
        min_size: null(),
        max_size: null(),
        after: null(),
        before: null(),
        exclude: null(),
    };
    // SAFETY: bare outlives its use by the app
    unsafe {
        (*app).deep_search_request = (&bare as *const DeepSearchRequest).cast::<c_void>();
        deep_search_request_run(app);
    }
    spin(100);
    let mut sv = read_saved(app);
    assert_eq!(s(sv.folder), w.dir.to_str());
    assert!(sv.extensions.is_null());
    assert!(sv.min_size.is_null());
    assert!(sv.max_size.is_null());
    assert!(sv.after.is_null());
    assert!(sv.before.is_null());
    assert!(sv.exclude.is_null());
    assert_eq!(sv.kind, DEEP_KIND_FILES);
    assert!(sv.hidden != 0);
    // SAFETY: filled by deep_search_tab_read_saved()
    unsafe { saved_deep_search_clear(&mut sv) };
    // The request is borrowed: left as it was
    // SAFETY: the app's field
    unsafe { assert!((*app).deep_search_request == (&bare as *const DeepSearchRequest).cast::<c_void>()) };
    assert_eq!(s(r.folder), w.dir.to_str());
    world_free(&mut w);
}

fn nothing() {
    if no_display() {
        return;
    }
    let mut w = world_new();
    let app = w.app;
    let strs: Vec<CString> = ["c", "1", "2", "7d", "1d", "x"].iter().map(|t| cstr(t)).collect();
    let r = DeepSearchRequest {
        folder: null(),
        extensions: strs[0].as_ptr(),
        min_size: strs[1].as_ptr(),
        max_size: strs[2].as_ptr(),
        after: strs[3].as_ptr(),
        before: strs[4].as_ptr(),
        exclude: strs[5].as_ptr(),
    };
    // SAFETY: NULL and the world's app; r outlives its use
    unsafe {
        deep_search_request_run(std::ptr::null_mut());
        deep_search_request_run(app); // no request
        assert!((*app).deep_search_page.is_null());
        (*app).deep_search_request = (&r as *const DeepSearchRequest).cast::<c_void>();
        deep_search_request_run(app); // no folder
    }
    spin(30);
    // SAFETY: the app's field
    unsafe { assert!((*app).deep_search_page.is_null()) };
    world_free(&mut w);
}
