//! Unit tests of deep_search_request (rust/lookin/src/search/deep_search_request.rs):
//! a request of the Disk Usage tab fills the Deep Search tab (read back with
//! deep_search_tab_read_saved()) with its folder and criteria, files only,
//! hidden entries included; no request, no folder or no app: nothing opened.
//! Needs a display: skipped without one.

use crate::support::app::{app_new, label_page, notebook, spin, viewer_box};
use crate::support::display::no_display;
use crate::support::gui::window;
use crate::support::utf8::AsUtf8;
use crate::support::{setenv, tmp_dir, Suite};
use gtk4::prelude::*;
use lookin::core::app_types::App;
use lookin::core::app_types::DeepSearchRequest;
use lookin::search::deep_query::EntryFilter;
use lookin::search::deep_search_request::deep_search_request_run;
use lookin::search::deep_search_store::SavedDeepSearch;
use lookin::search::deep_search_tab::{deep_search_tab_close, deep_search_tab_read_saved};
use std::path::PathBuf;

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

struct World {
    app: App,
    win: gtk4::Window,
    dir: PathBuf,
}

fn world_new() -> World {
    let app = app_new();
    let bx = viewer_box(app);
    label_page(&notebook(app), "preview", "Preview");
    app.workspaces.count.set(1);
    let win = window(&bx);
    win.set_default_size(1000, 700);
    app.frame.window.set(Some(&win));
    let dir = tmp_dir("dsreq-XXXXXX");
    app.explorer.base_dir.set(Some(b"/"));
    World { app, win, dir }
}

fn world_free(w: World) {
    deep_search_tab_close(w.app);
    spin(100);
    w.win.destroy();
    spin(50);
    let _ = std::fs::remove_dir(&w.dir);
    w.app.explorer.base_dir.clear();
}

fn s<T: AsUtf8>(p: &Option<T>) -> Option<&str> {
    p.as_ref().and_then(AsUtf8::as_utf8)
}

fn read_saved(app: App) -> SavedDeepSearch {
    deep_search_tab_read_saved(app).expect("criteria")
}

fn run() {
    if no_display() {
        return;
    }
    let w = world_new();
    let app = w.app;
    app.preview.panel.get().unwrap().set_visible(false);
    let dir: Vec<u8> = w.dir.to_str().unwrap().into();
    let r = DeepSearchRequest {
        folder: Some(dir.clone()),
        extensions: Some(String::from("c, h")),
        min_size: Some(String::from("1024")),
        max_size: Some(String::from("10M")),
        after: Some(String::from("7d")),
        before: Some(String::from("2030-01-01")),
        exclude: Some(String::from("/build")),
    };
    app.requests.deep_search.replace(Some(r));
    deep_search_request_run(app);
    spin(100);
    assert!(app.pages.deep_search.is_set());
    assert!(app.preview.panel.get().unwrap().get_visible());
    let nb = notebook(app);
    assert_eq!(nb.current_page(), nb.page_num(&app.pages.deep_search.get().unwrap()));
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
    assert_eq!(sv.family, None);
    assert_eq!(sv.kind, EntryFilter::Files);
    assert!(sv.hidden);
    assert!(sv.one_filesystem);
    // Only a folder: the other criteria empty
    let bare = DeepSearchRequest { folder: Some(dir), ..Default::default() };
    app.requests.deep_search.replace(Some(bare.clone()));
    deep_search_request_run(app);
    spin(100);
    let sv = read_saved(app);
    assert_eq!(s(&sv.folder), w.dir.to_str());
    assert!(sv.extensions.is_none());
    assert!(sv.min_size.is_none());
    assert!(sv.max_size.is_none());
    assert!(sv.after.is_none());
    assert!(sv.before.is_none());
    assert!(sv.exclude.is_none());
    assert_eq!(sv.kind, EntryFilter::Files);
    assert!(sv.hidden);
    // The request is left as it was
    assert_eq!(*app.requests.deep_search.borrow(), Some(bare));
    world_free(w);
}

fn nothing() {
    if no_display() {
        return;
    }
    let w = world_new();
    let app = w.app;
    let r = DeepSearchRequest {
        folder: None,
        extensions: Some(String::from("c")),
        min_size: Some(String::from("1")),
        max_size: Some(String::from("2")),
        after: Some(String::from("7d")),
        before: Some(String::from("1d")),
        exclude: Some(String::from("x")),
    };
    deep_search_request_run(app); // no request
    assert!(!app.pages.deep_search.is_set());
    app.requests.deep_search.replace(Some(r));
    deep_search_request_run(app); // no folder;
    spin(30);
    assert!(!app.pages.deep_search.is_set());
    world_free(w);
}
