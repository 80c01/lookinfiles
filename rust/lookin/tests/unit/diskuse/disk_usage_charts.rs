//! disk_usage_charts: the note before a folder and for a folder without
//! files, the two histograms then; a group chosen (Enter on it) asking for
//! the Deep Search of its files below the folder (sizes or dates of the
//! group, nothing for an empty group), nothing when not searchable or
//! without a handler; the search tip; a call on another widget.
//! Needs a display: skipped without one.

use crate::support::disk_tree::{TestTree, ROOT};
use crate::support::display::no_display;
use crate::support::gui::{controller, first, key_to, label_text, next, nth, visible, window};
use crate::support::{setenv, Suite};
use gtk4::gdk::ffi as gdk;
use gtk4::prelude::*;
use gtk4::Widget;
use lookin::core::app_types::DeepSearchRequest;
use lookin::core::disk_scan::{DiskFolder, DiskTally, NodeId};
use lookin::core::disk_stats::{disk_age_criteria, disk_size_criteria};
use lookin::diskuse::disk_usage_charts::*;
use std::cell::RefCell;
use std::ffi::{c_int, c_uint, CString};

pub const SUITE: Suite = Suite {
    name: "disk_usage_charts",
    display: true,
    cases: &[("notes", notes), ("search", search), ("tip", tip)],
    init: Some(init),
    ..Suite::BASE
};

use lookin::core::disk_scan::DISK_SIZE_COUNT;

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

fn or_dash(s: &Option<CString>) -> &str {
    s.as_ref().map_or("-", |s| s.to_str().unwrap())
}

/// The search handler of the charts: logs its request with d
fn on_search(d: &'static str) -> Option<DiskUsageSearchFn> {
    Some(std::rc::Rc::new(move |r: DeepSearchRequest| log_search(d, &r)))
}

fn log_search(d: &str, r: &DeepSearchRequest) {
    let s = format!(
        "[{} {} min {} max {} after {} before {}]",
        d,
        or_dash(&r.folder),
        or_dash(&r.min_size),
        or_dash(&r.max_size),
        or_dash(&r.after),
        or_dash(&r.before)
    );
    CALLS.with(|c| c.borrow_mut().push_str(&s));
}

fn histogram(charts: &Widget, k: usize) -> Widget {
    nth::<gtk4::DrawingArea>(charts, k).upcast()
}

/// Enter on group bin of a histogram
fn choose(chart: &Widget, bin: c_uint) {
    let key = |keyval| key_to(&controller(chart), keyval, 0);
    key(gdk::GDK_KEY_Home);
    for _ in 0..bin {
        key(gdk::GDK_KEY_Right);
    }
    key(gdk::GDK_KEY_Return);
}

/// /data/photos: 5 files; and its node
fn tree_new() -> (TestTree, NodeId) {
    let t = TestTree::new("/data");
    let photos = t.dir(ROOT, "photos", 9000);
    t.edit(photos, |n| {
        n.n_files = 5;
        n.sizes[DISK_SIZE_COUNT - 1] = DiskTally { size: 8000, count: 2 };
        n.sizes[3] = DiskTally { size: 1000, count: 3 };
        n.ages[1] = DiskTally { size: 9000, count: 5 };
    });
    (t, photos)
}

fn expect_size(group: c_uint, data: &str) {
    let (min, max) = disk_size_criteria(group as c_int);
    let want = format!(
        "[{} /data/photos min {} max {} after - before -]",
        data,
        min.as_deref().unwrap_or("-"),
        max.as_deref().unwrap_or("-")
    );
    assert_eq!(calls(), want);
    calls_clear();
}

fn show(charts: &Widget, folder: Option<&DiskFolder>, searchable: bool) {
    disk_usage_charts_show(charts, folder, searchable);
}

/// The charts with the handler, in a window (which keeps them)
fn charts_new(handler: Option<DiskUsageSearchFn>) -> (Widget, gtk4::Window) {
    let charts = disk_usage_charts_new(handler);
    let win = window(&charts);
    (charts, win)
}

fn notes() {
    if no_display() {
        return;
    }
    let (charts, win) = &charts_new(on_search("a"));
    let note = &first(charts);
    assert!(charts.has_css_class("du-charts"));
    assert!(visible(note));
    assert_eq!(label_text(note), "The charts come once the folder is read");
    assert!(!visible(next(note)));
    let (tree, id) = tree_new();
    let n = tree.folder(id);
    tree.edit(id, |n| n.n_files = 0);
    show(charts, Some(&n), true);
    assert!(visible(note));
    assert_eq!(label_text(note), "(no file)");
    tree.edit(id, |n| n.n_files = 5);
    show(charts, Some(&n), true);
    assert!(!visible(note));
    assert!(visible(next(note)));
    let sizes = &histogram(charts, 0);
    let ages = &histogram(charts, 1);
    assert!(sizes.has_css_class("du-histogram"));
    assert!(ages.has_css_class("du-histogram"));
    show(charts, None, true);
    assert!(visible(note));
    assert_eq!(label_text(note), "The charts come once the folder is read");
    // A call on another widget
    let label = &gtk4::Label::new(Some("x")).upcast::<Widget>();
    show(label, Some(&n), true);
    win.destroy();
}

fn search() {
    if no_display() {
        return;
    }
    calls_clear();
    let (charts, win) = &charts_new(on_search("a"));
    let (tree, id) = tree_new();
    let n = tree.folder(id);
    show(charts, Some(&n), true);
    let sizes = &histogram(charts, 0);
    let ages = &histogram(charts, 1);
    assert!(sizes.is_focusable());
    choose(sizes, 3);
    expect_size(3, "a");
    choose(sizes, (DISK_SIZE_COUNT as c_uint) - 1);
    expect_size((DISK_SIZE_COUNT as c_uint) - 1, "a");
    // An empty group: nothing
    choose(sizes, 0);
    choose(ages, 0);
    assert_eq!(calls(), "");
    choose(ages, 1);
    let (after, before) = disk_age_criteria(1);
    let want = format!(
        "[a /data/photos min - max - after {} before {}]",
        after.as_deref().unwrap_or("-"),
        before.as_deref().unwrap_or("-")
    );
    assert_eq!(calls(), want);
    calls_clear();
    // Not searchable: the groups cannot be chosen
    show(charts, Some(&n), false);
    assert!(!sizes.is_focusable());
    assert!(!ages.is_focusable());
    choose(sizes, 3);
    assert_eq!(calls(), "");
    show(charts, Some(&n), true);
    assert!(ages.is_focusable());
    win.destroy();

    // Without a handler
    let (charts, win) = &charts_new(None);
    show(charts, Some(&n), true);
    assert!(!histogram(charts, 0).is_focusable());
    win.destroy();
    calls_clear();
}

fn tip() {
    let tip = disk_usage_charts_search_tip(c"3 files");
    assert_eq!(tip.to_str(), Ok("3 files\nList These Files in Deep Search (Click / Enter)"));
}
