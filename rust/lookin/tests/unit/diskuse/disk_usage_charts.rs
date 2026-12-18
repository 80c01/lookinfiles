//! disk_usage_charts: the note before a folder and for a folder without
//! files, the two histograms then; a group chosen (Enter on it) asking for
//! the Deep Search of its files below the folder (sizes or dates of the
//! group, nothing for an empty group), nothing when not searchable or
//! without a handler; the search tip; calls on NULL and on another widget.
//! Needs a display: skipped without one.

use crate::support::display::{self, no_display};
use crate::support::{borrowed, owned, setenv, Suite};
use gtk4::gdk::ffi as gdk;
use glib::ffi::{g_free, g_malloc0, g_strdup, GType};
use glib::gobject_ffi as gobject;
use gtk4::ffi as g;
use gtk4::gio::ffi as gio;
use gtk4::ffi::GtkWidget;
use lookin::core::disk_scan::{DiskNode, DiskTally};
use lookin::core::disk_stats::{disk_age_criteria, disk_size_criteria};
use lookin::diskuse::disk_usage_charts::*;
use std::cell::RefCell;
use std::ffi::{c_char, c_int, c_uint, c_void};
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

fn or_dash(p: *const c_char) -> &'static str {
    // SAFETY: NULL or a C string of the request
    unsafe { borrowed(p) }.unwrap_or("-")
}

unsafe extern "C" fn on_search(data: *mut c_void, r: *mut DeepSearchRequest) {
    // SAFETY: data is the suite's C string, r a request
    let (d, r) = unsafe { (borrowed(data as *const c_char).unwrap(), &*r) };
    let s = format!(
        "[{} {} min {} max {} after {} before {}]",
        d,
        or_dash(r.folder),
        or_dash(r.min_size),
        or_dash(r.max_size),
        or_dash(r.after),
        or_dash(r.before)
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

fn node_new() -> *mut DiskNode {
    // SAFETY: zeroed nodes (as g_new0) filled as in C
    unsafe {
        let root = g_malloc0(std::mem::size_of::<DiskNode>()) as *mut DiskNode;
        (*root).name = g_strdup(c"/data".as_ptr());
        let n = g_malloc0(std::mem::size_of::<DiskNode>()) as *mut DiskNode;
        (*n).name = g_strdup(c"photos".as_ptr());
        (*n).parent = root;
        (*n).n_files = 5;
        (*n).size = 9000;
        (*n).sizes[(DISK_SIZE_COUNT as c_uint) as usize - 1] = DiskTally { size: 8000, count: 2 };
        (*n).sizes[3] = DiskTally { size: 1000, count: 3 };
        (*n).ages[1] = DiskTally { size: 9000, count: 5 };
        n
    }
}

fn node_free(n: *mut DiskNode) {
    // SAFETY: the nodes of node_new()
    unsafe {
        g_free((*(*n).parent).name.cast());
        g_free((*n).parent.cast());
        g_free((*n).name.cast());
        g_free(n.cast());
    }
}

fn expect_size(group: c_uint, data: &str) {
    let (mut min, mut max): (*mut c_char, *mut c_char) = (null_mut(), null_mut());
    // SAFETY: out locations; the strings are handed over
    let (min, max) = unsafe {
        disk_size_criteria(group as c_int, &mut min, &mut max);
        (owned(min), owned(max))
    };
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

fn show(charts: *mut GtkWidget, n: *const DiskNode, searchable: bool) {
    // SAFETY: NULL or a widget, NULL or a node
    unsafe { disk_usage_charts_show(charts.cast(), n, searchable.into()) };
}

fn focusable(w: *mut GtkWidget) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_focusable(w) != 0 }
}

/// The charts with the handler and its data, in a window
fn charts_new(handler: DiskUsageSearch, data: *mut c_void) -> (*mut GtkWidget, *mut GtkWidget) {
    // SAFETY: GTK initialized; the data outlives the charts
    unsafe {
        let charts: *mut GtkWidget = disk_usage_charts_new(handler, data).cast();
        (charts, display::window(charts))
    }
}

fn destroy(win: *mut GtkWidget) {
    // SAFETY: a window of the case
    unsafe { g::gtk_window_destroy(win.cast()) };
}

fn notes() {
    if no_display() {
        return;
    }
    let (charts, win) = charts_new(Some(on_search), c"a".as_ptr() as *mut c_void);
    let note = note_of(charts);
    // SAFETY: live widgets
    unsafe {
        assert!(g::gtk_widget_has_css_class(charts, c"du-charts".as_ptr()) != 0);
        assert!(visible(note));
        assert_eq!(label_text(note), Some("The charts come once the folder is read"));
        assert!(!visible(g::gtk_widget_get_next_sibling(note)));
    }
    let n = node_new();
    // SAFETY (the n_files changes): the node of the case
    unsafe { (*n).n_files = 0 };
    show(charts, n, true);
    assert!(visible(note));
    assert_eq!(label_text(note), Some("(no file)"));
    unsafe { (*n).n_files = 5 };
    show(charts, n, true);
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
    show(charts, std::ptr::null(), true);
    assert!(visible(note));
    assert_eq!(label_text(note), Some("The charts come once the folder is read"));
    // Calls on NULL and on another widget
    show(null_mut(), n, true);
    // SAFETY: a label of the case, unreferenced after
    unsafe {
        let label = gobject::g_object_ref_sink(g::gtk_label_new(c"x".as_ptr()).cast()) as *mut GtkWidget;
        show(label, n, true);
        gobject::g_object_unref(label.cast());
    }
    destroy(win);
    node_free(n);
}

fn search() {
    if no_display() {
        return;
    }
    calls_clear();
    let (charts, win) = charts_new(Some(on_search), c"a".as_ptr() as *mut c_void);
    let n = node_new();
    show(charts, n, true);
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
    let (mut after, mut before): (*mut c_char, *mut c_char) = (null_mut(), null_mut());
    // SAFETY: out locations; the strings are handed over
    let (after, before) = unsafe {
        disk_age_criteria(1, &mut after, &mut before);
        (owned(after), owned(before))
    };
    let want = format!("[a /data/photos min - max - after {} before {}]", after.as_deref().unwrap_or("-"), before.as_deref().unwrap_or("-"));
    assert_eq!(calls(), want);
    calls_clear();
    // Not searchable: the groups cannot be chosen
    show(charts, n, false);
    assert!(!focusable(sizes));
    assert!(!focusable(ages));
    choose(sizes, 3);
    assert_eq!(calls(), "");
    show(charts, n, true);
    assert!(focusable(ages));
    destroy(win);

    // Without a handler
    let (charts, win) = charts_new(None, null_mut());
    show(charts, n, true);
    assert!(!focusable(histogram(charts, 0)));
    destroy(win);
    node_free(n);
    calls_clear();
}

fn tip() {
    // SAFETY: a C string; the tip is handed over
    let tip = unsafe { owned(disk_usage_charts_search_tip(c"3 files".as_ptr())) };
    assert_eq!(tip.as_deref(), Some("3 files\nList These Files in Deep Search (Click / Enter)"));
}
