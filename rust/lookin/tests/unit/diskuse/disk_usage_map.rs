//! disk_usage_map: the area built; the rectangles of a folder laid out by
//! size (a folder and a file side by side, the folder's own file nested in
//! it); a click selecting the entry of the folder shown that holds the
//! point (the folder for a point in its nested file), a double click
//! opening a folder or revealing a file by its full path; the tooltip over
//! a rectangle only; nothing before a folder, nor for an empty one; calls
//! on another widget. Needs a display: skipped without one.

use crate::support::gui::{self, click_of, is, tooltip_at, window, render};
use gtk4::prelude::*;
use gtk4::Widget;
use crate::support::display::no_display;
use crate::support::disk_tree::{name_of, TestTree, ROOT};
use crate::support::{cstr, setenv, Suite};
use lookin::core::disk_scan::DiskFolder;
use lookin::diskuse::disk_usage_map::*;
use std::cell::RefCell;
use std::ffi::CStr;
use std::rc::Rc;

pub const SUITE: Suite = Suite {
    name: "disk_usage_map",
    display: true,
    cases: &[("map", map), ("no_handlers", no_handlers)],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

thread_local! {
    static CALLS: RefCell<String> = const { RefCell::new(String::new()) };
}

fn calls() -> String {
    CALLS.with(|c| c.borrow().clone())
}

fn calls_clear() {
    CALLS.with(|c| c.borrow_mut().clear());
}

fn call(s: String) {
    CALLS.with(|c| c.borrow_mut().push_str(&s));
}

/// Handlers logging their calls
fn handlers() -> DiskUsageMapHandlers {
    DiskUsageMapHandlers {
        selected: Some(Rc::new(|name: &CStr| call(format!("[selected {}]", name.to_str().unwrap())))),
        open: Some(Rc::new(|folder: &DiskFolder| call(format!("[open {}]", name_of(folder))))),
        reveal: Some(Rc::new(|path: &CStr| call(format!("[reveal {}]", path.to_str().unwrap())))),
    }
}

fn press(map: &Widget, n: i32, x: f64, y: f64) {
    gui::press(&click_of(map, 0), n, x, y);
}

/// /r: big (600 bytes: in.txt) and f.c (400 bytes)
fn tree_new() -> TestTree {
    let t = TestTree::new("/r");
    let big = t.dir(ROOT, "big", 600);
    t.file(big, "in.txt", 600);
    t.file(ROOT, "f.c", 400);
    t.edit(ROOT, |n| (n.size, n.n_files) = (1000, 2));
    t
}

fn show(map: &Widget, folder: Option<&DiskFolder>) {
    disk_usage_map_show(map, folder);
}

fn select(map: &Widget, name: &str) {
    let n = cstr(name);
    disk_usage_map_select(map, Some(&n));
}

/// A map in a window, which keeps it
fn map_new(handlers: DiskUsageMapHandlers) -> (Widget, gtk4::Window) {
    let map = disk_usage_map_new(handlers);
    map.set_size_request(400, 200);
    let win = window(&map);
    (map, win)
}

/// 400 x 200: big takes x < 240 (its file nested below its 16 px header),
/// f.c the rest
fn map() {
    if no_display() {
        return;
    }
    calls_clear();
    let (map, win) = &map_new(handlers());
    assert!(is::<gtk4::DrawingArea>(map));
    assert!(map.has_css_class("du-map"));
    assert!(map.has_tooltip());
    render(map);
    // Nothing shown: no rectangle
    press(map, 1, 100.0, 100.0);
    assert!(!tooltip_at(map, 100, 100));
    assert_eq!(calls(), "");

    let tree = tree_new();
    let root = tree.folder(ROOT);
    show(map, Some(&root));
    select(map, "f.c");
    render(map);
    assert_eq!(map.width(), 400);
    press(map, 1, 300.0, 100.0);
    press(map, 1, 100.0, 5.0);
    press(map, 1, 100.0, 100.0); // in the nested file: its folder
    assert_eq!(calls(), "[selected f.c][selected big][selected big]");
    calls_clear();
    press(map, 2, 300.0, 100.0);
    press(map, 2, 100.0, 5.0);
    press(map, 2, 100.0, 100.0);
    press(map, 3, 100.0, 100.0);
    assert_eq!(calls(), "[reveal /r/f.c][open big][reveal /r/big/in.txt]");
    calls_clear();
    assert!(tooltip_at(map, 300, 100));
    assert!(tooltip_at(map, 100, 100));
    assert!(!tooltip_at(map, 500, 100));

    // An empty folder: no rectangle
    tree.edit(ROOT, |n| n.size = 0);
    show(map, Some(&root));
    render(map);
    press(map, 1, 300.0, 100.0);
    assert_eq!(calls(), "");
    tree.edit(ROOT, |n| n.size = 1000);

    // Back to nothing
    show(map, None);
    render(map);
    press(map, 2, 300.0, 100.0);
    assert!(!tooltip_at(map, 300, 100));
    assert_eq!(calls(), "");

    // Calls on another widget
    let label = &gtk4::Label::new(Some("x")).upcast::<Widget>();
    show(label, Some(&root));
    select(label, "x");
    win.destroy();
    calls_clear();
}

/// No handlers: the clicks do nothing
fn no_handlers() {
    if no_display() {
        return;
    }
    let (map, win) = &map_new(DiskUsageMapHandlers::default());
    let tree = tree_new();
    let root = tree.folder(ROOT);
    show(map, Some(&root));
    render(map);
    press(map, 1, 300.0, 100.0);
    press(map, 2, 300.0, 100.0);
    press(map, 2, 100.0, 5.0);
    assert!(tooltip_at(map, 300, 100));
    win.destroy();
}
