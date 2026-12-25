//! disk_usage_views: the three linked buttons (labels, tooltips) over the
//! stack, the treemap first; a button showing its view, v (next) going
//! round; the folder shown in every view (the treemap's and the wheel's
//! clicks, the histograms' search, the hole of the wheel going up) and the
//! entry selected; calls on another widget. Needs a display:
//! skipped without one.

use crate::support::display::{self, no_display};
use crate::support::disk_tree::{name_of, TestTree, ROOT};
use crate::support::{borrowed, cstr, setenv, Suite};
use glib::ffi::GType;
use glib::gobject_ffi as gobject;
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use gtk4::gdk::ffi as gdk;
use gtk4::gio::ffi as gio;
use lookin::core::disk_scan::{DiskFolder, DiskTally};
use lookin::diskuse::disk_usage_views::*;
use lookin::diskuse::disk_usage_wheel::DiskUsageWheelHandlers;
use std::cell::RefCell;
use std::ffi::{c_int, c_uint, CStr};
use std::rc::Rc;
use glib::translate::from_glib_none;
use crate::support::raw_slots::to_c;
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

/// /r/a: f.c (1000 bytes)
fn folder_new() -> DiskFolder {
    let t = TestTree::new("/r");
    let a = t.dir(ROOT, "a", 1000);
    t.file(a, "f.c", 1000);
    t.edit(a, |n| n.sizes[4] = DiskTally { size: 1000, count: 1 });
    t.folder(a)
}

fn label(b: *mut GtkWidget) -> Option<&'static str> {
    // SAFETY: a button
    unsafe { borrowed(g::gtk_button_get_label(b.cast())) }
}

fn tip(w: *mut GtkWidget) -> Option<&'static str> {
    // SAFETY: a live widget
    unsafe { borrowed(g::gtk_widget_get_tooltip_text(w)) }
}

fn widget(w: *mut GtkWidget) -> gtk4::Widget {
    // SAFETY: a live widget
    unsafe { from_glib_none(w) }
}

fn next(views: *mut GtkWidget) {
    disk_usage_views_next(&widget(views));
}

fn show(views: *mut GtkWidget, folder: Option<&DiskFolder>, searchable: bool) {
    disk_usage_views_show(&widget(views), folder, searchable);
}

fn select(views: *mut GtkWidget, name: &str) {
    let n = cstr(name);
    disk_usage_views_select(&widget(views), Some(&n));
}

fn switch() {
    if no_display() {
        return;
    }
    let views = to_c(disk_usage_views_new(DiskUsageWheelHandlers::default(), None));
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
        // Calls on another widget
        let label = gobject::g_object_ref_sink(g::gtk_label_new(c"x".as_ptr()).cast()) as *mut GtkWidget;
        next(label);
        show(label, None, true);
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
    // SAFETY (the calls of the case): the views and their
    // widgets
    unsafe {
        let views = to_c(disk_usage_views_new(clicks(), Some(Rc::new(|r| call(format!("search {}", r.folder.unwrap().to_str().unwrap()))))));
        g::gtk_widget_set_size_request(views, 400, 440);
        let win = display::window(views);
        let a = folder_new();
        show(views, Some(&a), true);
        select(views, "f.c");
        // The treemap: the file takes it all
        let map = g::gtk_stack_get_child_by_name(stack_of(views), c"map".as_ptr());
        render(map);
        let click = controller(map, g::gtk_gesture_click_get_type());
        press(click, 1, 20.0, 20.0);
        press(click, 2, 20.0, 20.0);
        assert_eq!(calls(), "[selected f.c][reveal /r/a/f.c]");
        calls_clear();
        // The wheel: its hole goes up
        next(views);
        let wheel = g::gtk_stack_get_child_by_name(stack_of(views), c"wheel".as_ptr());
        render(wheel);
        let click = controller(wheel, g::gtk_gesture_click_get_type());
        let (cx, cy) = (g::gtk_widget_get_width(wheel) as f64 / 2.0, g::gtk_widget_get_height(wheel) as f64 / 2.0);
        press(click, 1, cx, cy);
        assert_eq!(calls(), "[up]");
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
        assert_eq!(calls(), "[search /r/a]");
        calls_clear();
        // Not searchable
        show(views, Some(&a), false);
        key(keys, gdk::GDK_KEY_Return);
        assert_eq!(calls(), "");
        // Nothing shown: the treemap does nothing
        show(views, None, true);
        render(map);
        press(controller(map, g::gtk_gesture_click_get_type()), 1, 20.0, 20.0);
        assert_eq!(calls(), "");
        g::gtk_window_destroy(win.cast());
    }
    calls_clear();
}
