//! disk_usage_views: the three linked buttons (labels, tooltips) over the
//! stack, the treemap first; a button showing its view, v (next) going
//! round; the folder shown in every view (the treemap's and the wheel's
//! clicks, the histograms' search, the hole of the wheel going up) and the
//! entry selected; calls on NULL and on another widget. Needs a display:
//! skipped without one.

use crate::support::display::{self, no_display};
use crate::support::{borrowed, cstr, setenv, Suite};
use glib::ffi::{g_array_append_vals, g_array_new, g_malloc0, g_strdup, GType};
use glib::gobject_ffi as gobject;
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use gtk4::gdk::ffi as gdk;
use gtk4::gio::ffi as gio;
use lookin::core::disk_scan::{DiskFile, DiskNode, DiskTally};
use lookin::diskuse::disk_usage_charts::DeepSearchRequest;
use lookin::diskuse::disk_usage_views::*;
use std::cell::RefCell;
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::ptr::null_mut;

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

fn call(data: *mut c_void, what: String) {
    // SAFETY: data is the suite's C string
    let d = unsafe { borrowed(data as *const c_char) }.unwrap();
    CALLS.with(|c| c.borrow_mut().push_str(&format!("[{d} {what}]")));
}

fn text(p: *const c_char) -> &'static str {
    // SAFETY: a C string
    unsafe { borrowed(p) }.unwrap()
}

unsafe extern "C" fn on_selected(data: *mut c_void, name: *const c_char) {
    call(data, format!("selected {}", text(name)));
}

unsafe extern "C" fn on_open(data: *mut c_void, folder: *mut DiskNode) {
    // SAFETY: a node
    call(data, format!("open {}", text(unsafe { (*folder).name })));
}

unsafe extern "C" fn on_reveal(data: *mut c_void, path: *const c_char) {
    call(data, format!("reveal {}", text(path)));
}

unsafe extern "C" fn on_up(data: *mut c_void) {
    call(data, "up".to_string());
}

unsafe extern "C" fn on_search(data: *mut c_void, r: *mut DeepSearchRequest) {
    // SAFETY: a request
    call(data, format!("search {}", text(unsafe { (*r).folder })));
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

/// The first GtkDrawingArea under w (of the histograms: the sizes)
fn first_area(w: *mut GtkWidget) -> *mut GtkWidget {
    // SAFETY: a live widget and its children
    unsafe {
        if gobject::g_type_check_instance_is_a(w.cast(), g::gtk_drawing_area_get_type()) != 0 {
            return w;
        }
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            let found = first_area(c);
            if !found.is_null() {
                return found;
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    null_mut()
}

fn button(views: *mut GtkWidget, k: i32) -> *mut GtkWidget {
    // SAFETY: the children of a live widget
    unsafe {
        let mut b = g::gtk_widget_get_first_child(g::gtk_widget_get_first_child(views));
        for _ in 0..k {
            b = g::gtk_widget_get_next_sibling(b);
        }
        b
    }
}

fn stack_of(views: *mut GtkWidget) -> *mut g::GtkStack {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_last_child(views).cast() }
}

fn shown(views: *mut GtkWidget) -> Option<&'static str> {
    // SAFETY: the stack of the views
    unsafe { borrowed(g::gtk_stack_get_visible_child_name(stack_of(views))) }
}

fn active(views: *mut GtkWidget) -> i32 {
    let mut n = 0;
    for k in 0..3 {
        // SAFETY: a toggle button of the views
        n = n * 10 + unsafe { g::gtk_toggle_button_get_active(button(views, k).cast()) };
    }
    n
}

fn tree_new() -> *mut DiskNode {
    // SAFETY: zeroed nodes (as g_new0) filled as in C
    unsafe {
        let root = g_malloc0(std::mem::size_of::<DiskNode>()) as *mut DiskNode;
        (*root).name = g_strdup(c"/r".as_ptr());
        let a = g_malloc0(std::mem::size_of::<DiskNode>()) as *mut DiskNode;
        (*a).name = g_strdup(c"a".as_ptr());
        (*a).parent = root;
        (*a).files = g_array_new(0, 1, std::mem::size_of::<DiskFile>() as u32).cast();
        let f = DiskFile { name: g_strdup(c"f.c".as_ptr()), size: 1000, disk: 1000, mtime: 1700000000 };
        g_array_append_vals((*a).files.cast(), (&f as *const DiskFile).cast(), 1);
        (*a).files_count = 1;
        (*a).files_size = 1000;
        (*a).size = 1000;
        (*a).n_files = 1;
        (*a).sizes[4] = DiskTally { size: 1000, count: 1 };
        a
    }
}

fn label(b: *mut GtkWidget) -> Option<&'static str> {
    // SAFETY: a button
    unsafe { borrowed(g::gtk_button_get_label(b.cast())) }
}

fn tip(w: *mut GtkWidget) -> Option<&'static str> {
    // SAFETY: a live widget
    unsafe { borrowed(g::gtk_widget_get_tooltip_text(w)) }
}

fn next(views: *mut GtkWidget) {
    // SAFETY: NULL or a widget
    unsafe { disk_usage_views_next(views.cast()) };
}

fn show(views: *mut GtkWidget, node: *mut DiskNode, searchable: bool) {
    // SAFETY: NULL or a widget, NULL or a node
    unsafe { disk_usage_views_show(views.cast(), node, searchable.into()) };
}

fn select(views: *mut GtkWidget, name: &str) {
    let n = cstr(name);
    // SAFETY: NULL or a widget, a C string
    unsafe { disk_usage_views_select(views.cast(), n.as_ptr()) };
}

fn switch() {
    if no_display() {
        return;
    }
    // SAFETY: GTK initialized; no handlers
    let views: *mut GtkWidget = unsafe { disk_usage_views_new(std::ptr::null()) }.cast();
    // SAFETY (the calls of the case): the views and their widgets
    unsafe {
        let win = display::window(views);
        assert!(g::gtk_widget_has_css_class(views, c"du-views".as_ptr()) != 0);
        let switcher = g::gtk_widget_get_first_child(views);
        assert!(g::gtk_widget_has_css_class(switcher, c"linked".as_ptr()) != 0);
        assert!(g::gtk_widget_has_css_class(switcher, c"du-switcher".as_ptr()) != 0);
        assert_eq!(label(button(views, 0)), Some("Treemap"));
        assert_eq!(label(button(views, 1)), Some("Wheel"));
        assert_eq!(label(button(views, 2)), Some("Histograms"));
        assert_eq!(tip(button(views, 0)), Some("Nested Rectangles (v: Next View)"));
        assert_eq!(tip(button(views, 1)), Some("Rings Around the Folder (v: Next View)"));
        assert_eq!(tip(button(views, 2)), Some("Files by Size and by Age (v: Next View)"));
        assert!(g::gtk_widget_get_focus_on_click(button(views, 1)) == 0);
        assert_eq!(shown(views), Some("map"));
        assert_eq!(active(views), 100);
        next(views);
        assert_eq!(shown(views), Some("wheel"));
        assert_eq!(active(views), 10);
        next(views);
        assert_eq!(shown(views), Some("charts"));
        assert_eq!(active(views), 1);
        next(views);
        assert_eq!(shown(views), Some("map"));
        g::gtk_toggle_button_set_active(button(views, 2).cast(), 1);
        assert_eq!(shown(views), Some("charts"));
        assert_eq!(active(views), 1);
        g::gtk_toggle_button_set_active(button(views, 1).cast(), 1);
        assert_eq!(shown(views), Some("wheel"));
        // Calls on NULL and on another widget
        next(null_mut());
        show(null_mut(), null_mut(), true);
        select(null_mut(), "x");
        let label = gobject::g_object_ref_sink(g::gtk_label_new(c"x".as_ptr()).cast()) as *mut GtkWidget;
        next(label);
        show(label, null_mut(), true);
        select(label, "x");
        gobject::g_object_unref(label.cast());
        g::gtk_window_destroy(win.cast());
    }
}

fn key(keys: *mut gobject::GObject, keyval: c_int) {
    let mut handled: glib::ffi::gboolean = 0;
    // SAFETY: a key controller
    unsafe { gobject::g_signal_emit_by_name(keys, c"key-pressed".as_ptr(), keyval as c_uint, 0 as c_uint, 0 as c_uint, &mut handled as *mut glib::ffi::gboolean) };
}

fn press(click: *mut gobject::GObject, n: c_int, x: f64, y: f64) {
    // SAFETY: a click gesture
    unsafe { gobject::g_signal_emit_by_name(click, c"pressed".as_ptr(), n, x, y) };
}

fn render(w: *mut GtkWidget) {
    // SAFETY: a widget in its window
    drop(unsafe { display::render(w) });
}

fn handlers() {
    if no_display() {
        return;
    }
    calls_clear();
    let h = DiskUsageViewsHandlers {
        selected: Some(on_selected),
        open: Some(on_open),
        reveal: Some(on_reveal),
        up: Some(on_up),
        search: Some(on_search),
        data: c"v".as_ptr() as *mut c_void,
    };
    // SAFETY (the calls of the case): handlers copied by the views; the
    // views and their widgets
    unsafe {
        let views: *mut GtkWidget = disk_usage_views_new(&h).cast();
        g::gtk_widget_set_size_request(views, 400, 440);
        let win = display::window(views);
        let a = tree_new();
        show(views, a, true);
        select(views, "f.c");
        // The treemap: the file takes it all
        let map = g::gtk_stack_get_child_by_name(stack_of(views), c"map".as_ptr());
        render(map);
        let click = controller(map, g::gtk_gesture_click_get_type());
        press(click, 1, 20.0, 20.0);
        press(click, 2, 20.0, 20.0);
        assert_eq!(calls(), "[v selected f.c][v reveal /r/a/f.c]");
        calls_clear();
        // The wheel: its hole goes up
        next(views);
        let wheel = g::gtk_stack_get_child_by_name(stack_of(views), c"wheel".as_ptr());
        render(wheel);
        let click = controller(wheel, g::gtk_gesture_click_get_type());
        let (cx, cy) = (g::gtk_widget_get_width(wheel) as f64 / 2.0, g::gtk_widget_get_height(wheel) as f64 / 2.0);
        press(click, 1, cx, cy);
        assert_eq!(calls(), "[v up]");
        calls_clear();
        // The histograms: Enter on the group of the file
        next(views);
        let charts = g::gtk_stack_get_child_by_name(stack_of(views), c"charts".as_ptr());
        let sizes = first_area(charts);
        assert!(!sizes.is_null());
        let keys = controller(sizes, g::gtk_event_controller_key_get_type());
        key(keys, gdk::GDK_KEY_Home);
        for _ in 0..4 {
            key(keys, gdk::GDK_KEY_Right);
        }
        key(keys, gdk::GDK_KEY_Return);
        assert_eq!(calls(), "[v search /r/a]");
        calls_clear();
        // Not searchable
        show(views, a, false);
        key(keys, gdk::GDK_KEY_Return);
        assert_eq!(calls(), "");
        // Nothing shown: the treemap does nothing
        show(views, null_mut(), true);
        render(map);
        press(controller(map, g::gtk_gesture_click_get_type()), 1, 20.0, 20.0);
        assert_eq!(calls(), "");
        g::gtk_window_destroy(win.cast());
    }
    calls_clear();
}
