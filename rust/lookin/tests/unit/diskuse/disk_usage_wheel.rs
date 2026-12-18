//! disk_usage_wheel: the area built; the arcs of a folder (a folder and a
//! file in the first ring, the folder's own file in the second); a click
//! selecting the entry of the folder shown that holds the point (the
//! folder for a point in its file), a double click opening a folder or
//! revealing a file by its full path, a click in the hole going up (not
//! from the root, not a double click); the tooltips (the hole's only below
//! the root); nothing before a folder, nor for an empty one; calls on NULL
//! and on another widget. Needs a display: skipped without one.

use crate::support::display::{self, no_display};
use crate::support::{borrowed, cstr, setenv, Suite};
use glib::ffi::{g_array_append_vals, g_array_new, g_malloc0, g_ptr_array_add, g_ptr_array_new, g_strdup};
use glib::gobject_ffi as gobject;
use gtk4::ffi as g;
use gtk4::gio::ffi as gio;
use gtk4::ffi::GtkWidget;
use lookin::core::disk_scan::{DiskFile, DiskNode};
use lookin::diskuse::disk_usage_wheel::*;
use std::cell::RefCell;
use std::ffi::{c_char, c_int, c_void};
use std::ptr::{null, null_mut};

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

unsafe extern "C" fn on_up(_data: *mut c_void) {
    call("[up]".to_string());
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

fn press(wheel: *mut GtkWidget, n: c_int, x: f64, y: f64) {
    // SAFETY: the click gesture of the wheel
    unsafe { gobject::g_signal_emit_by_name(click_of(wheel), c"pressed".as_ptr(), n, x, y) };
}

fn tooltip_at(wheel: *mut GtkWidget, x: c_int, y: c_int) -> bool {
    // SAFETY: a live widget; the tooltip object is dropped after the signal
    unsafe {
        let tooltip = gobject::g_object_new(g::gtk_tooltip_get_type(), null());
        let mut shown: glib::ffi::gboolean = 0;
        gobject::g_signal_emit_by_name(wheel.cast(), c"query-tooltip".as_ptr(), x, y, 0 as glib::ffi::gboolean, tooltip, &mut shown as *mut glib::ffi::gboolean);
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

fn dir_new(parent: *mut DiskNode, name: &str) -> *mut DiskNode {
    // SAFETY: a zeroed node (as g_new0) with its name, added to its parent
    unsafe {
        let n = g_malloc0(std::mem::size_of::<DiskNode>()) as *mut DiskNode;
        (*n).name = g_strdup(cstr(name).as_ptr());
        (*n).parent = parent;
        if !parent.is_null() {
            if (*parent).children.is_null() {
                (*parent).children = g_ptr_array_new().cast();
            }
            g_ptr_array_add((*parent).children.cast(), n.cast());
        }
        n
    }
}

/// /r/a: big (600 bytes: in.txt) and f.c (400 bytes)
fn tree_new() -> *mut DiskNode {
    let root = dir_new(null_mut(), "/r");
    let a = dir_new(root, "a");
    let big = dir_new(a, "big");
    // SAFETY: the nodes made above (kept to the end, as in C)
    unsafe {
        file_add(big, "in.txt", 600);
        (*big).size = 600;
        file_add(a, "f.c", 400);
        (*a).size = 1000;
        (*a).n_files = 2;
        (*root).size = 1000;
        (*root).n_files = 2;
    }
    a
}

fn render(w: *mut GtkWidget) {
    // SAFETY: a widget in its window
    drop(unsafe { display::render(w) });
}

fn show(wheel: *mut GtkWidget, node: *mut DiskNode) {
    // SAFETY: NULL or a widget, NULL or a node
    unsafe { disk_usage_wheel_show(wheel.cast(), node) };
}

fn select(wheel: *mut GtkWidget, name: &str) {
    let n = cstr(name);
    // SAFETY: NULL or a widget, a C string
    unsafe { disk_usage_wheel_select(wheel.cast(), n.as_ptr()) };
}

/// 400 x 400: the hole within 52 px of the centre, the first ring from 53
/// to 88 px, the second to 123; big from 12 o'clock clockwise over 60 %
/// (3 o'clock in it), f.c the rest (9 o'clock)
fn wheel() {
    if no_display() {
        return;
    }
    calls_clear();
    let h = DiskUsageWheelHandlers { selected: Some(on_selected), open: Some(on_open), reveal: Some(on_reveal), up: Some(on_up), data: null_mut() };
    // SAFETY: handlers copied by the wheel; GTK initialized
    let wheel: *mut GtkWidget = unsafe { disk_usage_wheel_new(&h) }.cast();
    // SAFETY: live widgets of the case
    unsafe {
        assert!(gobject::g_type_check_instance_is_a(wheel.cast(), g::gtk_drawing_area_get_type()) != 0);
        assert!(g::gtk_widget_get_has_tooltip(wheel) != 0);
        g::gtk_widget_set_size_request(wheel, 400, 400);
    }
    // SAFETY: the wheel, floating
    let win = unsafe { display::window(wheel) };
    render(wheel);
    // Nothing shown
    press(wheel, 1, 200.0, 200.0);
    press(wheel, 1, 270.0, 200.0);
    assert!(!tooltip_at(wheel, 270, 200));
    assert_eq!(calls(), "");

    let a = tree_new();
    show(wheel, a);
    select(wheel, "big");
    render(wheel);
    // SAFETY: a live widget
    unsafe {
        assert_eq!(g::gtk_widget_get_width(wheel), 400);
        assert_eq!(g::gtk_widget_get_height(wheel), 400);
    }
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
    // SAFETY: the node of the case
    show(wheel, unsafe { (*a).parent });
    render(wheel);
    press(wheel, 1, 200.0, 200.0);
    assert!(!tooltip_at(wheel, 200, 200));
    press(wheel, 1, 270.0, 200.0);
    assert_eq!(calls(), "[selected a]");
    calls_clear();

    // An empty folder: nothing
    // SAFETY (the two size changes): the node of the case
    unsafe { (*a).size = 0 };
    show(wheel, a);
    render(wheel);
    press(wheel, 1, 200.0, 200.0);
    press(wheel, 1, 270.0, 200.0);
    assert!(!tooltip_at(wheel, 270, 200));
    assert_eq!(calls(), "");
    unsafe { (*a).size = 1000 };

    show(wheel, null_mut());
    render(wheel);
    press(wheel, 2, 270.0, 200.0);
    assert_eq!(calls(), "");

    show(null_mut(), a);
    select(null_mut(), "x");
    // SAFETY: a label of the case, unreferenced after
    unsafe {
        let label = gobject::g_object_ref_sink(g::gtk_label_new(c"x".as_ptr()).cast()) as *mut GtkWidget;
        show(label, a);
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
    let wheel: *mut GtkWidget = unsafe { disk_usage_wheel_new(null()) }.cast();
    // SAFETY: a live widget
    unsafe { g::gtk_widget_set_size_request(wheel, 400, 400) };
    // SAFETY: the wheel, floating
    let win = unsafe { display::window(wheel) };
    let a = tree_new();
    show(wheel, a);
    render(wheel);
    press(wheel, 1, 200.0, 200.0);
    press(wheel, 1, 270.0, 200.0);
    press(wheel, 2, 270.0, 200.0);
    press(wheel, 2, 130.0, 200.0);
    assert!(tooltip_at(wheel, 270, 200));
    // SAFETY: the window of the case
    unsafe { g::gtk_window_destroy(win.cast()) };
}
