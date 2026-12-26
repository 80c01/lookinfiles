//! disk_usage_views: the three linked buttons (labels, tooltips) over the
//! stack, the treemap first; a button showing its view, v (next) going
//! round; the folder shown in every view (the treemap's and the wheel's
//! clicks, the histograms' search, the hole of the wheel going up) and the
//! entry selected; calls on another widget. Needs a display:
//! skipped without one.

use crate::support::disk_tree::{name_of, TestTree, ROOT};
use crate::support::display::no_display;
use crate::support::gui::{child, controller, first, key_to, last, nth, press, render, to, tooltip, window};
use crate::support::{cstr, setenv, Suite};
use gtk4::gdk::ffi as gdk;
use gtk4::prelude::*;
use gtk4::Widget;
use lookin::core::disk_scan::{DiskFolder, DiskTally};
use lookin::diskuse::disk_usage_views::*;
use lookin::diskuse::disk_usage_wheel::DiskUsageWheelHandlers;
use std::cell::RefCell;
use std::ffi::CStr;
use std::rc::Rc;

pub const SUITE: Suite = Suite {
    name: "disk_usage_views",
    display: true,
    cases: &[("switch", switch), ("handlers", handlers)],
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

fn call(what: String) {
    CALLS.with(|c| c.borrow_mut().push_str(&format!("[{what}]")));
}

/// Handlers logging their calls
fn clicks() -> DiskUsageWheelHandlers {
    DiskUsageWheelHandlers {
        selected: Some(Rc::new(|name: &CStr| call(format!("selected {}", name.to_str().unwrap())))),
        open: Some(Rc::new(|folder: &DiskFolder| call(format!("open {}", name_of(folder))))),
        reveal: Some(Rc::new(|path: &CStr| call(format!("reveal {}", path.to_str().unwrap())))),
        up: Some(Rc::new(|| call("up".to_string()))),
    }
}

fn button(views: &Widget, k: usize) -> gtk4::ToggleButton {
    to(child(first(views), k))
}

fn stack_of(views: &Widget) -> gtk4::Stack {
    to(last(views))
}

fn shown(views: &Widget) -> String {
    stack_of(views).visible_child_name().unwrap().into()
}

fn active(views: &Widget) -> i32 {
    (0..3).fold(0, |n, k| n * 10 + button(views, k).is_active() as i32)
}

/// /r/a: f.c (1000 bytes)
fn folder_new() -> DiskFolder {
    let t = TestTree::new("/r");
    let a = t.dir(ROOT, "a", 1000);
    t.file(a, "f.c", 1000);
    t.edit(a, |n| n.sizes[4] = DiskTally { size: 1000, count: 1 });
    t.folder(a)
}

fn label(b: gtk4::ToggleButton) -> String {
    b.label().unwrap().into()
}

fn next(views: &Widget) {
    disk_usage_views_next(views);
}

fn show(views: &Widget, folder: Option<&DiskFolder>, searchable: bool) {
    disk_usage_views_show(views, folder, searchable);
}

fn select(views: &Widget, name: &str) {
    let n = cstr(name);
    disk_usage_views_select(views, Some(&n));
}

fn switch() {
    if no_display() {
        return;
    }
    let views = &disk_usage_views_new(DiskUsageWheelHandlers::default(), None);
    let win = window(views);
    assert!(views.has_css_class("du-views"));
    let switcher = &first(views);
    assert!(switcher.has_css_class("linked"));
    assert!(switcher.has_css_class("du-switcher"));
    assert_eq!(label(button(views, 0)), "Treemap");
    assert_eq!(label(button(views, 1)), "Wheel");
    assert_eq!(label(button(views, 2)), "Histograms");
    assert_eq!(tooltip(button(views, 0)).as_deref(), Some("Nested Rectangles (v: Next View)"));
    assert_eq!(tooltip(button(views, 1)).as_deref(), Some("Rings Around the Folder (v: Next View)"));
    assert_eq!(tooltip(button(views, 2)).as_deref(), Some("Files by Size and by Age (v: Next View)"));
    assert!(!button(views, 1).gets_focus_on_click());
    assert_eq!(shown(views), "map");
    assert_eq!(active(views), 100);
    next(views);
    assert_eq!(shown(views), "wheel");
    assert_eq!(active(views), 10);
    next(views);
    assert_eq!(shown(views), "charts");
    assert_eq!(active(views), 1);
    next(views);
    assert_eq!(shown(views), "map");
    button(views, 2).set_active(true);
    assert_eq!(shown(views), "charts");
    assert_eq!(active(views), 1);
    button(views, 1).set_active(true);
    assert_eq!(shown(views), "wheel");
    // Calls on another widget
    let label = &gtk4::Label::new(Some("x")).upcast::<Widget>();
    next(label);
    show(label, None, true);
    select(label, "x");
    win.destroy();
}

fn handlers() {
    if no_display() {
        return;
    }
    calls_clear();
    let views = &disk_usage_views_new(
        clicks(),
        Some(Rc::new(|r| call(format!("search {}", r.folder.unwrap().to_str().unwrap())))),
    );
    views.set_size_request(400, 440);
    let win = window(views);
    let a = folder_new();
    show(views, Some(&a), true);
    select(views, "f.c");
    // The treemap: the file takes it all
    let map = &stack_of(views).child_by_name("map").unwrap();
    render(map);
    let click = controller::<gtk4::GestureClick>(map);
    press(&click, 1, 20.0, 20.0);
    press(&click, 2, 20.0, 20.0);
    assert_eq!(calls(), "[selected f.c][reveal /r/a/f.c]");
    calls_clear();
    // The wheel: its hole goes up
    next(views);
    let wheel = &stack_of(views).child_by_name("wheel").unwrap();
    render(wheel);
    let click = controller::<gtk4::GestureClick>(wheel);
    let (cx, cy) = (wheel.width() as f64 / 2.0, wheel.height() as f64 / 2.0);
    press(&click, 1, cx, cy);
    assert_eq!(calls(), "[up]");
    calls_clear();
    // The histograms: Enter on the group of the file
    next(views);
    let charts = &stack_of(views).child_by_name("charts").unwrap();
    let sizes = nth::<gtk4::DrawingArea>(charts, 0);
    let keys = controller::<gtk4::EventControllerKey>(sizes);
    key_to(&keys, gdk::GDK_KEY_Home, 0);
    for _ in 0..4 {
        key_to(&keys, gdk::GDK_KEY_Right, 0);
    }
    key_to(&keys, gdk::GDK_KEY_Return, 0);
    assert_eq!(calls(), "[search /r/a]");
    calls_clear();
    // Not searchable
    show(views, Some(&a), false);
    key_to(&keys, gdk::GDK_KEY_Return, 0);
    assert_eq!(calls(), "");
    // Nothing shown: the treemap does nothing
    show(views, None, true);
    render(map);
    press(&controller::<gtk4::GestureClick>(map), 1, 20.0, 20.0);
    assert_eq!(calls(), "");
    win.destroy();
    calls_clear();
}
