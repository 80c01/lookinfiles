//! filler_lines: the overlay over the view's scrolled window, the "~" lines
//! below a short text when shown, none when hidden or past a long text,
//! nothing for a view not wrapped. Needs a display.

use crate::support::display::{self, no_display};
use crate::support::{cstr, Suite};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use lookin::widgets::filler_lines::{filler_lines_set, filler_lines_wrap};
use std::ptr::null_mut;

pub const SUITE: Suite = Suite {
    name: "filler_lines",
    display: true,
    cases: &[("wrap", wrap), ("lines", lines), ("long_text", long_text), ("not_wrapped", not_wrapped), ("safe_api", safe_api)],
    ..Suite::BASE
};

struct Wrapped {
    view: *mut GtkWidget,
    overlay: *mut GtkWidget,
    area: *mut GtkWidget,
    win: *mut GtkWidget,
}

fn set_text(view: *mut GtkWidget, text: &str) {
    let t = cstr(text);
    // SAFETY: view is a text view
    unsafe { g::gtk_text_buffer_set_text(g::gtk_text_view_get_buffer(view.cast()), t.as_ptr(), -1) };
}

fn wrapped(text: &str) -> Wrapped {
    // SAFETY: GTK initialized; the widgets live until the window goes
    unsafe {
        let view = g::gtk_text_view_new();
        set_text(view, text);
        let scroll = g::gtk_scrolled_window_new();
        g::gtk_scrolled_window_set_child(scroll.cast(), view);
        g::gtk_widget_set_size_request(scroll, 200, 200);
        let overlay: *mut GtkWidget = filler_lines_wrap(scroll.cast(), view.cast()).cast();
        assert!(glib::gobject_ffi::g_object_is_floating(overlay.cast()) != 0);
        let area = g::gtk_widget_get_last_child(overlay);
        let win = display::window(overlay);
        Wrapped { view, overlay, area, win }
    }
}

fn painted(area: *mut GtkWidget) -> usize {
    // SAFETY: area is mapped (or its window is)
    let mut s = unsafe { display::render(area) };
    display::painted(&mut s)
}

fn is_type(w: *mut GtkWidget, t: glib::ffi::GType) -> bool {
    // SAFETY: w is NULL or a GObject
    !w.is_null() && unsafe { glib::gobject_ffi::g_type_check_instance_is_a(w.cast(), t) } != 0
}

fn set(view: *mut GtkWidget, shown: bool) {
    // SAFETY: view is NULL or a text view
    unsafe { filler_lines_set(view.cast(), shown.into()) };
}

fn visible(w: *mut GtkWidget) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_visible(w) != 0 }
}

fn destroy(win: *mut GtkWidget) {
    // SAFETY: the window of the case
    unsafe { g::gtk_window_destroy(win.cast()) };
}

fn wrap() {
    if no_display() {
        return;
    }
    let w = wrapped("a\nb\n");
    // SAFETY: live widgets
    unsafe {
        assert!(is_type(w.overlay, g::gtk_overlay_get_type()));
        assert!(g::gtk_widget_get_hexpand(w.overlay) != 0);
        assert!(g::gtk_widget_get_vexpand(w.overlay) != 0);
        assert!(is_type(g::gtk_overlay_get_child(w.overlay.cast()), g::gtk_scrolled_window_get_type()));
        assert!(is_type(w.area, g::gtk_drawing_area_get_type()));
        assert!(g::gtk_widget_get_can_target(w.area) == 0);
    }
    assert!(!visible(w.area));
    destroy(w.win);
}

fn lines() {
    if no_display() {
        return;
    }
    let w = wrapped("a\nb\n");
    set(w.view, true);
    assert!(visible(w.area));
    let shown = painted(w.area);
    assert!(shown > 0);
    // More text: fewer lines below it, redrawn
    set_text(w.view, "a\nb\nc\nd\ne\nf\ng\n");
    let fewer = painted(w.area);
    assert!(fewer > 0);
    assert!(fewer < shown);
    set(w.view, false);
    assert!(!visible(w.area));
    destroy(w.win);
}

fn long_text() {
    if no_display() {
        return;
    }
    let text = "line\n".repeat(100);
    let w = wrapped(&text);
    set(w.view, true);
    assert_eq!(painted(w.area), 0);
    destroy(w.win);
}

fn not_wrapped() {
    if no_display() {
        return;
    }
    // SAFETY: GTK initialized; the reference is dropped at the end
    unsafe {
        let view = g::gtk_text_view_new();
        glib::gobject_ffi::g_object_ref_sink(view.cast());
        set(view, true);
        set(null_mut(), true);
        glib::gobject_ffi::g_object_unref(view.cast());
    }
}

/// The Rust API: wrap() and set()
fn safe_api() {
    use gtk4::prelude::*;
    use lookin::widgets::filler_lines as fl;
    if no_display() {
        return;
    }
    let view = gtk4::TextView::new();
    let scroll = gtk4::ScrolledWindow::new();
    scroll.set_child(Some(&view));
    let overlay = fl::wrap(&scroll, &view);
    assert!(overlay.child().as_ref() == Some(scroll.upcast_ref()));
    let area = overlay.last_child().expect("the drawing area");
    assert!(!area.get_visible());
    fl::set(&view, true);
    assert!(area.get_visible());
    fl::set(&view, false);
    assert!(!area.get_visible());
    fl::set(&gtk4::TextView::new(), true);
}
