//! Unit tests of deep_search_request (rust/lookin/src/search/deep_search_request.rs):
//! a request of the Disk Usage tab fills the Deep Search tab (read back with
//! deep_search_tab_read_saved()) with its folder and criteria, files only,
//! hidden entries included; no request, no folder or no app: nothing opened.
//! Needs a display: skipped without one.

use lookin::core::app_types::app_static;
use crate::support::display::{no_display, window};
use crate::support::{cstr, iterate, setenv, tmp_dir, Suite};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use lookin::core::app_types::AppData;
use lookin::search::deep_search_request::{deep_search_request_run, DeepSearchRequest};
use lookin::search::deep_search_store::SavedDeepSearch;
use lookin::search::deep_search_tab::{deep_search_tab_close, deep_search_tab_read_saved};
use std::ffi::{c_void, CString};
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

use lookin::search::deep_query::DEEP_KIND_FILES;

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
        let app: *mut AppData = crate::support::app::app_new();
        (*app).viewer_box.set_ptr(g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0));
        crate::support::app::with_notebook(app);
        g::gtk_widget_set_vexpand((*app).notebook.ptr(), 1);
        g::gtk_box_append((*app).viewer_box.ptr().cast(), (*app).notebook.ptr());
        g::gtk_notebook_append_page((*app).notebook.ptr().cast(), g::gtk_label_new(c"preview".as_ptr()), g::gtk_label_new(c"Preview".as_ptr()));
        (*app).num_workspaces.set(1);
        let win = window((*app).viewer_box.ptr());
        g::gtk_window_set_default_size(win.cast(), 1000, 700);
        (*app).window.set_ptr(win.cast());
        let dir = tmp_dir("dsreq-XXXXXX");
        (*app).base_dir.set(lookin::glib::cstr(c"/".as_ptr()));
        World { app, win, dir }
    }
}

fn world_free(w: &mut World) {
    deep_search_tab_close(app_static(w.app));
    spin(100);
    // SAFETY: the test's window
    unsafe { g::gtk_window_destroy(w.win.cast()) };
    spin(50);
    let _ = std::fs::remove_dir(&w.dir);
    // SAFETY: base_dir from g_strdup()
    unsafe { (*w.app).base_dir.clear() };
}

fn s(p: &Option<std::ffi::CString>) -> Option<&str> {
    p.as_deref().map(|p| p.to_str().unwrap())
}

fn read_saved(app: *mut AppData) -> SavedDeepSearch {
    deep_search_tab_read_saved(app_static(app)).expect("criteria")
}

fn run() {
    if no_display() {
        return;
    }
    let mut w = world_new();
    let app = w.app;
    // SAFETY: the world's widgets
    unsafe { g::gtk_widget_set_visible((*app).viewer_box.ptr(), 0) };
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
        (*app).deep_search_request.set((&r as *const DeepSearchRequest).cast::<c_void>());
        deep_search_request_run(app_static(app));
    }
    spin(100);
    // SAFETY: the world's widgets
    unsafe {
        assert!(!(*app).deep_search_page.ptr().is_null());
        assert!(g::gtk_widget_get_visible((*app).viewer_box.ptr()) != 0);
        let nb = (*app).notebook.ptr().cast::<g::GtkNotebook>();
        assert_eq!(g::gtk_notebook_get_current_page(nb), g::gtk_notebook_page_num(nb, (*app).deep_search_page.ptr()));
    }
    let sv = read_saved(app);
    assert_eq!(s(&sv.folder), w.dir.to_str());
    assert!(!sv.use_current_folder);
    assert_eq!(s(&sv.extensions), Some("c, h"));
    assert_eq!(s(&sv.min_size), Some("1024"));
    assert_eq!(s(&sv.max_size), Some("10M"));
    assert_eq!(s(&sv.after), Some("7d"));
    assert_eq!(s(&sv.before), Some("2030-01-01"));
    assert_eq!(s(&sv.exclude), Some("/build"));
    assert!(sv.name.is_none());
    assert!(sv.content.is_none());
    assert!(sv.depth.is_none());
    assert_eq!(sv.family, -1);
    assert_eq!(sv.kind, DEEP_KIND_FILES);
    assert!(sv.hidden);
    assert!(sv.one_filesystem);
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
        (*app).deep_search_request.set((&bare as *const DeepSearchRequest).cast::<c_void>());
        deep_search_request_run(app_static(app));
    }
    spin(100);
    let sv = read_saved(app);
    assert_eq!(s(&sv.folder), w.dir.to_str());
    assert!(sv.extensions.is_none());
    assert!(sv.min_size.is_none());
    assert!(sv.max_size.is_none());
    assert!(sv.after.is_none());
    assert!(sv.before.is_none());
    assert!(sv.exclude.is_none());
    assert_eq!(sv.kind, DEEP_KIND_FILES);
    assert!(sv.hidden);
    // The request is borrowed: left as it was
    // SAFETY: the app's field
    unsafe { assert!((*app).deep_search_request.get() == (&bare as *const DeepSearchRequest).cast::<c_void>()) };
    // SAFETY: the request's C string
    assert_eq!(unsafe { std::ffi::CStr::from_ptr(r.folder) }.to_str().ok(), w.dir.to_str());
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
        deep_search_request_run(app_static(app)); // no request
        assert!((*app).deep_search_page.ptr().is_null());
        (*app).deep_search_request.set((&r as *const DeepSearchRequest).cast::<c_void>());
        deep_search_request_run(app_static(app)); // no folder
    }
    spin(30);
    // SAFETY: the app's field
    unsafe { assert!((*app).deep_search_page.ptr().is_null()) };
    world_free(&mut w);
}
