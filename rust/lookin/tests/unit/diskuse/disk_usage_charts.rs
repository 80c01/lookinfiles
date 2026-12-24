//! disk_usage_charts: the note before a folder and for a folder without
//! files, the two histograms then; a group chosen (Enter on it) asking for
//! the Deep Search of its files below the folder (sizes or dates of the
//! group, nothing for an empty group), nothing when not searchable or
//! without a handler; the search tip; a call on another widget.
//! Needs a display: skipped without one.

use crate::support::display::{self, no_display};
use crate::support::disk_tree::{TestTree, ROOT};
use crate::support::{borrowed, setenv, Suite};
use gtk4::gdk::ffi as gdk;
use glib::ffi::GType;
use glib::gobject_ffi as gobject;
use gtk4::ffi as g;
use gtk4::gio::ffi as gio;
use gtk4::ffi::GtkWidget;
use lookin::core::app_types::DeepSearchRequest;
use lookin::core::disk_scan::{DiskFolder, DiskTally, NodeId};
use lookin::core::disk_stats::{disk_age_criteria, disk_size_criteria};
use lookin::diskuse::disk_usage_charts::*;
use std::cell::RefCell;
use glib::translate::{from_glib_none, ToGlibPtr};
use std::ffi::{c_int, c_uint, CString};
use std::ptr::null_mut;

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

fn controller(w: *mut GtkWidget, t: GType) -> *mut gobject::GObject {
    // SAFETY: a live widget; the list and its items are unreferenced here,
    // the controller lives with the widget
    unsafe {
        let list = g::gtk_widget_observe_controllers(w);
        let mut found = null_mut();
        for i in 0..gio::g_list_model_get_n_items(list) {
            let c = gio::g_list_model_get_item(list, i) as *mut gobject::GObject;
            if gobject::g_type_check_instance_is_a(c.cast(), t) != 0 {
                found = c;
            }
            gobject::g_object_unref(c);
        }
        gobject::g_object_unref(list.cast());
        found
    }
}

fn is_a(w: *mut GtkWidget, t: GType) -> bool {
    // SAFETY: a live widget
    unsafe { gobject::g_type_check_instance_is_a(w.cast(), t) != 0 }
}

/// The n-th GtkDrawingArea under w (the histograms: sizes, then ages)
fn area(w: *mut GtkWidget, n: &mut i32) -> *mut GtkWidget {
    // SAFETY: GTK initialized
    if is_a(w, unsafe { g::gtk_drawing_area_get_type() }) {
        let k = *n;
        *n -= 1;
        if k == 0 {
            return w;
        }
    }
    // SAFETY: the children of a live widget
    unsafe {
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            let found = area(c, n);
            if !found.is_null() {
                return found;
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    null_mut()
}

fn histogram(charts: *mut GtkWidget, mut k: i32) -> *mut GtkWidget {
    area(charts, &mut k)
}

fn key(keys: *mut gobject::GObject, keyval: c_int) {
    let mut handled: glib::ffi::gboolean = 0;
    // SAFETY: a key controller
    unsafe { gobject::g_signal_emit_by_name(keys, c"key-pressed".as_ptr(), keyval as c_uint, 0 as c_uint, 0 as c_uint, &mut handled as *mut glib::ffi::gboolean) };
}

/// Enter on group bin of a histogram
fn choose(chart: *mut GtkWidget, bin: c_uint) {
    // SAFETY: GTK initialized
    let keys = controller(chart, unsafe { g::gtk_event_controller_key_get_type() });
    key(keys, gdk::GDK_KEY_Home);
    for _ in 0..bin {
        key(keys, gdk::GDK_KEY_Right);
    }
    key(keys, gdk::GDK_KEY_Return);
}

fn note_of(charts: *mut GtkWidget) -> *mut GtkWidget {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_first_child(charts) }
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
    let want = format!("[{} /data/photos min {} max {} after - before -]", data, min.as_deref().unwrap_or("-"), max.as_deref().unwrap_or("-"));
    assert_eq!(calls(), want);
    calls_clear();
}

fn label_text(w: *mut GtkWidget) -> Option<&'static str> {
    // SAFETY: a label
    unsafe { borrowed(g::gtk_label_get_text(w.cast())) }
}

fn visible(w: *mut GtkWidget) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_visible(w) != 0 }
}

fn show(charts: *mut GtkWidget, folder: Option<&DiskFolder>, searchable: bool) {
    // SAFETY: a live widget
    disk_usage_charts_show(&unsafe { from_glib_none(charts) }, folder, searchable);
}

fn focusable(w: *mut GtkWidget) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_focusable(w) != 0 }
}

/// The charts with the handler, in a window (which keeps them)
fn charts_new(handler: Option<DiskUsageSearchFn>) -> (*mut GtkWidget, *mut GtkWidget) {
    let w = disk_usage_charts_new(handler);
    let charts: *mut GtkWidget = w.to_glib_none().0;
    // SAFETY: GTK initialized; the charts are taken by the window
    unsafe { (charts, display::window(charts)) }
}

fn destroy(win: *mut GtkWidget) {
    // SAFETY: a window of the case
    unsafe { g::gtk_window_destroy(win.cast()) };
}

fn notes() {
    if no_display() {
        return;
    }
    let (charts, win) = charts_new(on_search("a"));
    let note = note_of(charts);
    // SAFETY: live widgets
    unsafe {
        assert!(g::gtk_widget_has_css_class(charts, c"du-charts".as_ptr()) != 0);
        assert!(visible(note));
        assert_eq!(label_text(note), Some("The charts come once the folder is read"));
        assert!(!visible(g::gtk_widget_get_next_sibling(note)));
    }
    let (tree, id) = tree_new();
    let n = tree.folder(id);
    tree.edit(id, |n| n.n_files = 0);
    show(charts, Some(&n), true);
    assert!(visible(note));
    assert_eq!(label_text(note), Some("(no file)"));
    tree.edit(id, |n| n.n_files = 5);
    show(charts, Some(&n), true);
    assert!(!visible(note));
    // SAFETY: live widgets
    unsafe {
        assert!(visible(g::gtk_widget_get_next_sibling(note)));
        let sizes = histogram(charts, 0);
        let ages = histogram(charts, 1);
        assert!(!sizes.is_null());
        assert!(!ages.is_null());
        assert!(g::gtk_widget_has_css_class(sizes, c"du-histogram".as_ptr()) != 0);
        assert!(g::gtk_widget_has_css_class(ages, c"du-histogram".as_ptr()) != 0);
    }
    show(charts, None, true);
    assert!(visible(note));
    assert_eq!(label_text(note), Some("The charts come once the folder is read"));
    // A call on another widget
    // SAFETY: a label of the case, unreferenced after
    unsafe {
        let label = gobject::g_object_ref_sink(g::gtk_label_new(c"x".as_ptr()).cast()) as *mut GtkWidget;
        show(label, Some(&n), true);
        gobject::g_object_unref(label.cast());
    }
    destroy(win);
}

fn search() {
    if no_display() {
        return;
    }
    calls_clear();
    let (charts, win) = charts_new(on_search("a"));
    let (tree, id) = tree_new();
    let n = tree.folder(id);
    show(charts, Some(&n), true);
    let sizes = histogram(charts, 0);
    let ages = histogram(charts, 1);
    assert!(focusable(sizes));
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
    let want = format!("[a /data/photos min - max - after {} before {}]", after.as_deref().unwrap_or("-"), before.as_deref().unwrap_or("-"));
    assert_eq!(calls(), want);
    calls_clear();
    // Not searchable: the groups cannot be chosen
    show(charts, Some(&n), false);
    assert!(!focusable(sizes));
    assert!(!focusable(ages));
    choose(sizes, 3);
    assert_eq!(calls(), "");
    show(charts, Some(&n), true);
    assert!(focusable(ages));
    destroy(win);

    // Without a handler
    let (charts, win) = charts_new(None);
    show(charts, Some(&n), true);
    assert!(!focusable(histogram(charts, 0)));
    destroy(win);
    calls_clear();
}

fn tip() {
    let tip = disk_usage_charts_search_tip(c"3 files");
    assert_eq!(tip.to_str(), Ok("3 files\nList These Files in Deep Search (Click / Enter)"));
}
