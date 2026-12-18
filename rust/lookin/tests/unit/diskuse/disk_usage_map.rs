//! disk_usage_map: the area built; the rectangles of a folder laid out by
//! size (a folder and a file side by side, the folder's own file nested in
//! it); a click selecting the entry of the folder shown that holds the
//! point (the folder for a point in its nested file), a double click
//! opening a folder or revealing a file by its full path; the tooltip over
//! a rectangle only; nothing before a folder, nor for an empty one; calls
//! on NULL and on another widget. Needs a display: skipped without one.

use crate::support::display::{self, no_display};
use crate::support::{borrowed, cstr, setenv, Suite};
use glib::ffi::{g_array_append_vals, g_array_new, g_malloc0, g_ptr_array_add, g_ptr_array_new, g_strdup};
use glib::gobject_ffi as gobject;
use gtk4::ffi as g;
use gtk4::gio::ffi as gio;
use gtk4::ffi::GtkWidget;
use lookin::core::disk_scan::{DiskFile, DiskNode};
use lookin::diskuse::disk_usage_map::*;
use std::cell::RefCell;
use std::ffi::{c_char, c_int, c_void};
use std::ptr::{null, null_mut};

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

unsafe extern "C" fn on_selected(_data: *mut c_void, name: *const c_char) {
    // SAFETY: a C string
    call(format!("[selected {}]", unsafe { borrowed(name) }.unwrap()));
}

unsafe extern "C" fn on_open(_data: *mut c_void, folder: *mut DiskNode) {
    // SAFETY: a node with its name
    call(format!("[open {}]", unsafe { borrowed((*folder).name) }.unwrap()));
}

unsafe extern "C" fn on_reveal(_data: *mut c_void, path: *const c_char) {
    // SAFETY: a C string
    call(format!("[reveal {}]", unsafe { borrowed(path) }.unwrap()));
}

fn click_of(w: *mut GtkWidget) -> *mut gobject::GObject {
    // SAFETY: a live widget; the list and its items are unreferenced here,
    // the controller lives with the widget
    unsafe {
        let list = g::gtk_widget_observe_controllers(w);
        let mut found = null_mut();
        for i in 0..gio::g_list_model_get_n_items(list) {
            let c = gio::g_list_model_get_item(list, i) as *mut gobject::GObject;
            if gobject::g_type_check_instance_is_a(c.cast(), g::gtk_gesture_click_get_type()) != 0 {
                found = c;
            }
            gobject::g_object_unref(c);
        }
        gobject::g_object_unref(list.cast());
        found
    }
}

fn press(map: *mut GtkWidget, n: c_int, x: f64, y: f64) {
    // SAFETY: the click gesture of the map
    unsafe { gobject::g_signal_emit_by_name(click_of(map), c"pressed".as_ptr(), n, x, y) };
}

fn tooltip_at(map: *mut GtkWidget, x: c_int, y: c_int) -> bool {
    // SAFETY: a live widget; the tooltip object is dropped after the signal
    unsafe {
        let tooltip = gobject::g_object_new(g::gtk_tooltip_get_type(), null());
        let mut shown: glib::ffi::gboolean = 0;
        gobject::g_signal_emit_by_name(map.cast(), c"query-tooltip".as_ptr(), x, y, 0 as glib::ffi::gboolean, tooltip, &mut shown as *mut glib::ffi::gboolean);
        gobject::g_object_unref(tooltip);
        shown != 0
    }
}

/// # Safety
/// n is a node of tree_new()
unsafe fn file_add(n: *mut DiskNode, name: &str, size: u64) {
    unsafe {
        let n = &mut *n;
        if n.files.is_null() {
            n.files = g_array_new(0, 1, std::mem::size_of::<DiskFile>() as u32).cast();
        }
        let f = DiskFile { name: g_strdup(cstr(name).as_ptr()), size, disk: size, mtime: 1700000000 };
        g_array_append_vals(n.files.cast(), (&f as *const DiskFile).cast(), 1);
        n.files_count += 1;
        n.files_size += size;
        n.n_files += 1;
    }
}

fn node_new(name: &str) -> *mut DiskNode {
    // SAFETY: a zeroed node (as g_new0) with its name
    unsafe {
        let n = g_malloc0(std::mem::size_of::<DiskNode>()) as *mut DiskNode;
        (*n).name = g_strdup(cstr(name).as_ptr());
        n
    }
}

/// /r: big (600 bytes: in.txt) and f.c (400 bytes)
fn tree_new() -> *mut DiskNode {
    let root = node_new("/r");
    let big = node_new("big");
    // SAFETY: the nodes made above (kept to the end, as in C)
    unsafe {
        (*big).parent = root;
        file_add(big, "in.txt", 600);
        (*big).size = 600;
        (*root).children = g_ptr_array_new().cast();
        g_ptr_array_add((*root).children.cast(), big.cast());
        file_add(root, "f.c", 400);
        (*root).size = 1000;
        (*root).n_files = 2;
    }
    root
}

fn render(w: *mut GtkWidget) {
    // SAFETY: a widget in its window
    drop(unsafe { display::render(w) });
}

fn show(map: *mut GtkWidget, node: *mut DiskNode) {
    // SAFETY: NULL or a widget, NULL or a node
    unsafe { disk_usage_map_show(map.cast(), node) };
}

fn select(map: *mut GtkWidget, name: &str) {
    let n = cstr(name);
    // SAFETY: NULL or a widget, a C string
    unsafe { disk_usage_map_select(map.cast(), n.as_ptr()) };
}

/// 400 x 200: big takes x < 240 (its file nested below its 16 px header),
/// f.c the rest
fn map() {
    if no_display() {
        return;
    }
    calls_clear();
    let h = DiskUsageMapHandlers { selected: Some(on_selected), open: Some(on_open), reveal: Some(on_reveal), data: null_mut() };
    // SAFETY: handlers copied by the map; GTK initialized
    let map: *mut GtkWidget = unsafe { disk_usage_map_new(&h) }.cast();
    // SAFETY: live widgets of the case
    unsafe {
        assert!(gobject::g_type_check_instance_is_a(map.cast(), g::gtk_drawing_area_get_type()) != 0);
        assert!(g::gtk_widget_has_css_class(map, c"du-map".as_ptr()) != 0);
        assert!(g::gtk_widget_get_has_tooltip(map) != 0);
        g::gtk_widget_set_size_request(map, 400, 200);
    }
    // SAFETY: the map, floating
    let win = unsafe { display::window(map) };
    render(map);
    // Nothing shown: no rectangle
    press(map, 1, 100.0, 100.0);
    assert!(!tooltip_at(map, 100, 100));
    assert_eq!(calls(), "");

    let root = tree_new();
    show(map, root);
    select(map, "f.c");
    render(map);
    // SAFETY: a live widget
    assert_eq!(unsafe { g::gtk_widget_get_width(map) }, 400);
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
    // SAFETY (the three size changes): the root of the case
    unsafe { (*root).size = 0 };
    show(map, root);
    render(map);
    press(map, 1, 300.0, 100.0);
    assert_eq!(calls(), "");
    unsafe { (*root).size = 1000 };

    // Back to nothing
    show(map, null_mut());
    render(map);
    press(map, 2, 300.0, 100.0);
    assert!(!tooltip_at(map, 300, 100));
    assert_eq!(calls(), "");

    // Calls on NULL and on another widget
    show(null_mut(), root);
    select(null_mut(), "x");
    // SAFETY: a label of the case, unreferenced at the end
    unsafe {
        let label = gobject::g_object_ref_sink(g::gtk_label_new(c"x".as_ptr()).cast()) as *mut GtkWidget;
        show(label, root);
        select(label, "x");
        gobject::g_object_unref(label.cast());
        g::gtk_window_destroy(win.cast());
    }
    calls_clear();
}

/// No handlers: the clicks do nothing
fn no_handlers() {
    if no_display() {
        return;
    }
    // SAFETY: GTK initialized; no handlers
    let map: *mut GtkWidget = unsafe { disk_usage_map_new(null()) }.cast();
    // SAFETY: a live widget
    unsafe { g::gtk_widget_set_size_request(map, 400, 200) };
    // SAFETY: the map, floating
    let win = unsafe { display::window(map) };
    let root = tree_new();
    show(map, root);
    render(map);
    press(map, 1, 300.0, 100.0);
    press(map, 2, 300.0, 100.0);
    press(map, 2, 100.0, 5.0);
    assert!(tooltip_at(map, 300, 100));
    // SAFETY: the window of the case
    unsafe { g::gtk_window_destroy(win.cast()) };
}
