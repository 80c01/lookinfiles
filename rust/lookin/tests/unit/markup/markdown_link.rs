//! Unit tests of markdown_link (rust/lookin/src/markup/markdown_link.rs):
//! links off until attached, recorded with their ranges (none without a
//! URL), read back, looked up by offset, cleared; activation calling the
//! view's handler (not without a URL or handler); a table label's link
//! followed; a click on a link followed (not a double click, not at the
//! end of a selection), the hand cursor over links. Needs a display:
//! skipped without one.

use crate::support::display::{no_display, window};
use crate::support::{borrowed, cstr, iterate, setenv, Suite};
use gtk4::ffi as g;
use gtk4::glib::gobject_ffi as gobject;
use lookin::markup::markdown_link::*;
use std::cell::RefCell;
use std::ffi::{c_char, c_int, c_void, CStr};
use std::mem::MaybeUninit;
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "markdown_link",
    display: true,
    cases: &[
        ("off_until_attached", off_until_attached),
        ("record", record),
        ("label", label),
        ("click", click),
    ],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

thread_local! {
    static FOLLOWED: RefCell<String> = const { RefCell::new(String::new()) };
}

fn followed() -> String {
    FOLLOWED.with_borrow(String::clone)
}

unsafe extern "C" fn on_link(view: *mut g::GtkTextView, url: *const c_char, data: *mut c_void) {
    assert!(!view.is_null());
    // SAFETY: data is a static C string of the case, url a C string
    let (d, u) = unsafe { (CStr::from_ptr(data as *const c_char), CStr::from_ptr(url)) };
    FOLLOWED.with_borrow_mut(|f| f.push_str(&format!("{}:{};", d.to_str().unwrap(), u.to_str().unwrap())));
}

fn spin() {
    for _ in 0..200 {
        if !iterate(false) {
            break;
        }
    }
}

fn new_view(text: &str) -> *mut g::GtkTextView {
    let t = cstr(text);
    // SAFETY: GTK is started
    unsafe {
        let view = g::gtk_text_view_new().cast::<g::GtkTextView>();
        g::gtk_text_buffer_set_text(g::gtk_text_view_get_buffer(view), t.as_ptr(), -1);
        view
    }
}

fn buffer_of(view: *mut g::GtkTextView) -> *mut g::GtkTextBuffer {
    // SAFETY: a live view
    unsafe { g::gtk_text_view_get_buffer(view) }
}

fn iter_at(buf: *mut g::GtkTextBuffer, offset: i32) -> g::GtkTextIter {
    // SAFETY: a live buffer; the iterator is filled by GTK
    unsafe {
        let mut it = MaybeUninit::<g::GtkTextIter>::uninit();
        g::gtk_text_buffer_get_iter_at_offset(buf, it.as_mut_ptr(), offset);
        it.assume_init()
    }
}

fn add(buf: *mut g::GtkTextBuffer, a: i32, b: i32, url: Option<&str>) {
    let (ia, ib) = (iter_at(buf, a), iter_at(buf, b));
    let u = url.map(cstr);
    // SAFETY: iterators of the buffer, NULL or a C string
    unsafe { markdown_link_add(buf, &ia, &ib, u.as_ref().map_or(null(), |u| u.as_ptr())) };
}

fn index_at(buf: *mut g::GtkTextBuffer, offset: i32) -> i32 {
    let it = iter_at(buf, offset);
    // SAFETY: an iterator of the buffer
    unsafe { markdown_link_index_at(buf, &it) }
}

fn enabled(buf: *mut g::GtkTextBuffer) -> bool {
    // SAFETY: NULL or a live buffer
    unsafe { markdown_link_enabled(buf) != 0 }
}

fn count(buf: *mut g::GtkTextBuffer) -> u32 {
    // SAFETY: a live buffer
    unsafe { markdown_link_count(buf) }
}

fn get(buf: *mut g::GtkTextBuffer, i: u32, s: *mut g::GtkTextIter, e: *mut g::GtkTextIter) -> Option<&'static str> {
    // SAFETY: a live buffer, NULL or iterators to fill; the URL lives in the buffer's links
    unsafe { borrowed(markdown_link_get(buf, i, s, e)) }
}

fn unref<T>(p: *mut T) {
    // SAFETY: a reference the case holds
    unsafe { gobject::g_object_unref(p.cast()) };
}

fn sink<T>(p: *mut T) -> *mut T {
    // SAFETY: a new widget
    unsafe { gobject::g_object_ref_sink(p.cast()) };
    p
}

fn attach(view: *mut g::GtkTextView, handler: bool, data: &'static CStr) {
    // SAFETY: NULL or a live view; data is a static string
    unsafe { markdown_link_attach(view, if handler { Some(on_link) } else { None }, data.as_ptr() as *mut c_void) };
}

fn module_controller(view: *mut g::GtkWidget, ty: glib::ffi::GType) -> *mut g::GtkEventController {
    // SAFETY: a live widget; the list and items are released here, the
    // controller kept by the widget
    unsafe {
        let list = g::gtk_widget_observe_controllers(view);
        let mut found: *mut g::GtkEventController = null_mut();
        let n = gtk4::gio::ffi::g_list_model_get_n_items(list);
        let mut i = 0;
        while i < n && found.is_null() {
            let c = gtk4::gio::ffi::g_list_model_get_item(list, i) as *mut g::GtkEventController;
            if gobject::g_type_check_instance_is_a(c.cast(), ty) != 0
                && (ty != g::gtk_gesture_click_get_type() || g::gtk_gesture_single_get_button(c.cast()) == gtk4::gdk::ffi::GDK_BUTTON_PRIMARY as u32)
            {
                found = c;
            }
            gobject::g_object_unref(c.cast());
            i += 1;
        }
        gobject::g_object_unref(list.cast());
        found
    }
}

fn off_until_attached() {
    if no_display() {
        return;
    }
    let view = sink(new_view("hello world"));
    let buf = buffer_of(view);
    assert!(!enabled(buf));
    assert!(!enabled(null_mut()));
    add(buf, 0, 5, Some("x"));
    assert_eq!(count(buf), 0);
    assert!(get(buf, 0, null_mut(), null_mut()).is_none());
    assert_eq!(index_at(buf, 1), -1);
    // SAFETY: a live view, NULL handler and data
    unsafe { markdown_link_attach(view, None, null_mut()) }; // no handler: still off
    assert!(!enabled(buf));
    // SAFETY: NULL view
    unsafe { markdown_link_attach(null_mut(), Some(on_link), null_mut()) };
    unref(view);
}

fn offset(it: &g::GtkTextIter) -> i32 {
    // SAFETY: a valid iterator
    unsafe { g::gtk_text_iter_get_offset(it) }
}

fn activate(view: *mut g::GtkTextView, url: Option<&str>) {
    let u = url.map(cstr);
    // SAFETY: NULL or a live view, NULL or a C string
    unsafe { markdown_link_activate(view, u.as_ref().map_or(null(), |u| u.as_ptr())) };
}

fn record() {
    if no_display() {
        return;
    }
    FOLLOWED.with_borrow_mut(String::clear);
    let view = sink(new_view("hello world, a link"));
    let buf = buffer_of(view);
    attach(view, true, c"v");
    assert!(enabled(buf));
    add(buf, 0, 5, Some("first.md"));
    add(buf, 6, 11, None); // no URL: not recorded
    add(buf, 15, 19, Some("#second"));
    assert_eq!(count(buf), 2);
    let (mut s, mut e) = (iter_at(buf, 0), iter_at(buf, 0));
    assert_eq!(get(buf, 1, &mut s, &mut e), Some("#second"));
    assert_eq!(offset(&s), 15);
    assert_eq!(offset(&e), 19);
    assert_eq!(get(buf, 0, null_mut(), &mut e), Some("first.md"));
    assert_eq!(offset(&e), 5);
    assert!(get(buf, 2, null_mut(), null_mut()).is_none());
    assert_eq!(index_at(buf, 0), 0);
    assert_eq!(index_at(buf, 4), 0);
    assert_eq!(index_at(buf, 5), -1); // end excluded
    assert_eq!(index_at(buf, 15), 1);
    assert_eq!(index_at(buf, 19), -1);

    activate(view, Some("other.md"));
    activate(view, None);
    activate(null_mut(), Some("nothing"));
    assert_eq!(followed(), "v:other.md;");

    // SAFETY: a live buffer, then NULL
    unsafe { markdown_link_clear(buf) };
    assert_eq!(count(buf), 0);
    assert!(enabled(buf));
    assert_eq!(index_at(buf, 1), -1);
    // SAFETY: NULL
    unsafe { markdown_link_clear(null_mut()) };
    unref(view);
}

fn label() {
    if no_display() {
        return;
    }
    FOLLOWED.with_borrow_mut(String::clear);
    let view = sink(new_view("x"));
    attach(view, true, c"t");
    // SAFETY: GTK is started; the label is held by the case; the signal
    // "activate-link" takes a URI and returns a gboolean
    unsafe {
        let label = sink(g::gtk_label_new(null()));
        g::gtk_label_set_markup(label.cast(), c"<a href=\"cell.md\">cell</a>".as_ptr());
        markdown_link_connect_label(label, view);
        let mut handled: c_int = 0;
        gobject::g_signal_emit_by_name(label.cast(), c"activate-link".as_ptr(), c"cell.md".as_ptr(), &mut handled as *mut c_int);
        assert!(handled != 0);
        assert_eq!(followed(), "t:cell.md;");
        unref(label);
    }
    unref(view);
}

fn point_of(view: *mut g::GtkTextView, offset: i32) -> (f64, f64) {
    let it = iter_at(buffer_of(view), offset);
    // SAFETY: a live, mapped view; GTK fills the rectangle and coordinates
    unsafe {
        let mut r = std::mem::zeroed::<gtk4::gdk::ffi::GdkRectangle>();
        g::gtk_text_view_get_iter_location(view, &it, &mut r);
        let (mut wx, mut wy) = (0, 0);
        g::gtk_text_view_buffer_to_window_coords(view, g::GTK_TEXT_WINDOW_WIDGET, r.x, r.y, &mut wx, &mut wy);
        ((wx + 1) as f64, wy as f64 + r.height as f64 / 2.0)
    }
}

fn released(click: *mut g::GtkEventController, n: c_int, x: f64, y: f64) {
    // SAFETY: "released" of GtkGestureClick takes (gint, gdouble, gdouble)
    unsafe { gobject::g_signal_emit_by_name(click.cast(), c"released".as_ptr(), n, x, y) };
}

fn motion(m: *mut g::GtkEventController, x: f64, y: f64) {
    // SAFETY: "motion" of GtkEventControllerMotion takes (gdouble, gdouble)
    unsafe { gobject::g_signal_emit_by_name(m.cast(), c"motion".as_ptr(), x, y) };
}

fn select_range(buf: *mut g::GtkTextBuffer, a: &g::GtkTextIter, b: &g::GtkTextIter) {
    // SAFETY: iterators of the buffer
    unsafe { g::gtk_text_buffer_select_range(buf, a, b) };
}

fn click() {
    if no_display() {
        return;
    }
    FOLLOWED.with_borrow_mut(String::clear);
    let view = new_view("plain text then a link");
    // SAFETY: a new view without a parent
    let win = unsafe { window(view.cast()) };
    let buf = buffer_of(view);
    attach(view, true, c"c");
    add(buf, 18, 22, Some("target.md"));
    spin();
    // SAFETY: GTK's types
    let (click_t, motion_t) = unsafe { (g::gtk_gesture_click_get_type(), g::gtk_event_controller_motion_get_type()) };
    let click = module_controller(view.cast(), click_t);
    let mot = module_controller(view.cast(), motion_t);
    assert!(!click.is_null());
    assert!(!mot.is_null());
    let (x, y) = point_of(view, 19);
    let (px, py) = point_of(view, 2);

    released(click, 1, px, py); // not on a link
    released(click, 2, x, y); // a double click
    assert_eq!(followed(), "");
    let (a, b) = (iter_at(buf, 0), iter_at(buf, 3));
    select_range(buf, &a, &b);
    released(click, 1, x, y); // end of a selection
    assert_eq!(followed(), "");
    select_range(buf, &a, &a);
    released(click, 1, x, y);
    assert_eq!(followed(), "c:target.md;");

    motion(mot, x, y);
    // SAFETY: a live view; the cursor is kept by it
    unsafe {
        let cursor = g::gtk_widget_get_cursor(view.cast());
        assert!(!cursor.is_null());
        assert_eq!(borrowed(gtk4::gdk::ffi::gdk_cursor_get_name(cursor)), Some("pointer"));
    }
    motion(mot, px, py);
    // SAFETY: a live view
    assert!(unsafe { g::gtk_widget_get_cursor(view.cast()) }.is_null());
    // SAFETY: the test's window
    unsafe { g::gtk_window_destroy(win.cast()) };
}
