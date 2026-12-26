//! disk_usage_wheel: the area built; the arcs of a folder (a folder and a
//! file in the first ring, the folder's own file in the second); a click
//! selecting the entry of the folder shown that holds the point (the
//! folder for a point in its file), a double click opening a folder or
//! revealing a file by its full path, a click in the hole going up (not
//! from the root, not a double click); the tooltips (the hole's only below
//! the root); nothing before a folder, nor for an empty one; calls on
//! another widget. Needs a display: skipped without one.

use crate::support::disk_tree::{name_of, TestTree, ROOT};
use crate::support::display::no_display;
use crate::support::gui::{self, click_of, is, render, tooltip_at, window};
use crate::support::{cstr, setenv, Suite};
use gtk4::prelude::*;
use gtk4::Widget;
use lookin::core::disk_scan::{DiskFolder, NodeId};
use lookin::diskuse::disk_usage_wheel::*;
use std::cell::RefCell;
use std::ffi::CStr;
use std::rc::Rc;

pub const SUITE: Suite = Suite {
    name: "disk_usage_wheel",
    display: true,
    cases: &[("wheel", wheel), ("no_handlers", no_handlers)],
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
fn handlers() -> DiskUsageWheelHandlers {
    DiskUsageWheelHandlers {
        selected: Some(Rc::new(|name: &CStr| call(format!("[selected {}]", name.to_str().unwrap())))),
        open: Some(Rc::new(|folder: &DiskFolder| call(format!("[open {}]", name_of(folder))))),
        reveal: Some(Rc::new(|path: &CStr| call(format!("[reveal {}]", path.to_str().unwrap())))),
        up: Some(Rc::new(|| call("[up]".to_string()))),
    }
}

fn press(wheel: &Widget, n: i32, x: f64, y: f64) {
    gui::press(&click_of(wheel, 0), n, x, y);
}

/// /r/a: big (600 bytes: in.txt) and f.c (400 bytes); and the node of a
fn tree_new() -> (TestTree, NodeId) {
    let t = TestTree::new("/r");
    let a = t.dir(ROOT, "a", 1000);
    let big = t.dir(a, "big", 600);
    t.file(big, "in.txt", 600);
    t.file(a, "f.c", 400);
    t.edit(a, |n| n.n_files = 2);
    t.edit(ROOT, |n| (n.size, n.n_files) = (1000, 2));
    (t, a)
}

fn show(wheel: &Widget, folder: Option<&DiskFolder>) {
    disk_usage_wheel_show(wheel, folder);
}

fn select(wheel: &Widget, name: &str) {
    let n = cstr(name);
    disk_usage_wheel_select(wheel, Some(&n));
}

/// A wheel in a window, which keeps it
fn wheel_new(handlers: DiskUsageWheelHandlers) -> (Widget, gtk4::Window) {
    let wheel = disk_usage_wheel_new(handlers);
    wheel.set_size_request(400, 400);
    let win = window(&wheel);
    (wheel, win)
}

/// 400 x 400: the hole within 52 px of the centre, the first ring from 53
/// to 88 px, the second to 123; big from 12 o'clock clockwise over 60 %
/// (3 o'clock in it), f.c the rest (9 o'clock)
fn wheel() {
    if no_display() {
        return;
    }
    calls_clear();
    let (wheel, win) = &wheel_new(handlers());
    assert!(is::<gtk4::DrawingArea>(wheel));
    assert!(wheel.has_tooltip());
    render(wheel);
    // Nothing shown
    press(wheel, 1, 200.0, 200.0);
    press(wheel, 1, 270.0, 200.0);
    assert!(!tooltip_at(wheel, 270, 200));
    assert_eq!(calls(), "");

    let (tree, id) = tree_new();
    let a = tree.folder(id);
    show(wheel, Some(&a));
    select(wheel, "big");
    render(wheel);
    assert_eq!(wheel.width(), 400);
    assert_eq!(wheel.height(), 400);
    press(wheel, 1, 270.0, 200.0);
    press(wheel, 1, 130.0, 200.0);
    press(wheel, 1, 305.0, 200.0); // in big's file: big
    assert_eq!(calls(), "[selected big][selected f.c][selected big]");
    calls_clear();
    press(wheel, 2, 130.0, 200.0);
    press(wheel, 2, 270.0, 200.0);
    press(wheel, 2, 305.0, 200.0);
    press(wheel, 3, 305.0, 200.0);
    assert_eq!(calls(), "[reveal /r/a/f.c][open big][reveal /r/a/big/in.txt]");
    calls_clear();
    // The hole: up on a click, not a double one; off the wheel: nothing
    press(wheel, 1, 200.0, 200.0);
    press(wheel, 2, 200.0, 200.0);
    press(wheel, 1, 5.0, 5.0);
    assert_eq!(calls(), "[up]");
    calls_clear();
    assert!(tooltip_at(wheel, 200, 200));
    assert!(tooltip_at(wheel, 270, 200));
    assert!(tooltip_at(wheel, 305, 200));
    assert!(!tooltip_at(wheel, 5, 5));
    assert!(!tooltip_at(wheel, 200, 70)); // the third ring: empty

    // The root: no parent to go up to
    show(wheel, Some(&tree.folder(ROOT)));
    render(wheel);
    press(wheel, 1, 200.0, 200.0);
    assert!(!tooltip_at(wheel, 200, 200));
    press(wheel, 1, 270.0, 200.0);
    assert_eq!(calls(), "[selected a]");
    calls_clear();

    // An empty folder: nothing
    tree.edit(id, |n| n.size = 0);
    show(wheel, Some(&a));
    render(wheel);
    press(wheel, 1, 200.0, 200.0);
    press(wheel, 1, 270.0, 200.0);
    assert!(!tooltip_at(wheel, 270, 200));
    assert_eq!(calls(), "");
    tree.edit(id, |n| n.size = 1000);

    show(wheel, None);
    render(wheel);
    press(wheel, 2, 270.0, 200.0);
    assert_eq!(calls(), "");
    let label = &gtk4::Label::new(Some("x")).upcast::<Widget>();
    show(label, Some(&a));
    select(label, "x");
    win.destroy();
    calls_clear();
}

/// No handlers: the clicks do nothing
fn no_handlers() {
    if no_display() {
        return;
    }
    let (wheel, win) = &wheel_new(DiskUsageWheelHandlers::default());
    let (tree, id) = tree_new();
    let a = tree.folder(id);
    show(wheel, Some(&a));
    render(wheel);
    press(wheel, 1, 200.0, 200.0);
    press(wheel, 1, 270.0, 200.0);
    press(wheel, 2, 270.0, 200.0);
    press(wheel, 2, 130.0, 200.0);
    assert!(tooltip_at(wheel, 270, 200));
    win.destroy();
}
