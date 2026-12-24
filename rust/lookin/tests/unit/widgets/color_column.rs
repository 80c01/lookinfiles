//! color_column: the overlay over the scrolled window, the column set, read
//! and cleared, the line drawn at the column (further right for a larger
//! column), none at 0 or past the view, hidden on a buffer change when
//! asked, nothing for a view not wrapped. Needs a display.

use crate::support::raw::{color_column_wrap, color_column_set, color_column_get};
use crate::support::display::{self, no_display};
use crate::support::{cstr, Suite};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use std::ptr::null_mut;

pub const SUITE: Suite = Suite {
    name: "color_column",
    display: true,
    cases: &[("wrap", wrap), ("column", column), ("hide_on_change", hide_on_change), ("not_wrapped", not_wrapped), ("safe_api", safe_api)],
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

fn wrapped() -> Wrapped {
    // SAFETY: GTK initialized; the widgets live until the window goes
    unsafe {
        let view = g::gtk_text_view_new();
        g::gtk_text_view_set_monospace(view.cast(), 1);
        set_text(view, "int main(void) {\n}\n");
        let scroll = g::gtk_scrolled_window_new();
        g::gtk_scrolled_window_set_child(scroll.cast(), view);
        g::gtk_widget_set_size_request(scroll, 300, 120);
        let overlay: *mut GtkWidget = color_column_wrap(scroll.cast(), view.cast()).cast();
        assert!(glib::gobject_ffi::g_object_is_floating(overlay.cast()) != 0);
        let area = g::gtk_widget_get_last_child(overlay);
        let win = display::window(overlay);
        Wrapped { view, overlay, area, win }
    }
}

/// The x of the line drawn (its first painted column), -1 if none
fn line_x(area: *mut GtkWidget) -> i32 {
    // SAFETY: a mapped widget
    let mut s = unsafe { display::render(area) };
    let (w, h, stride) = (s.width() as usize, s.height() as usize, s.stride() as usize);
    let data = s.data().expect("surface data");
    let y = h / 2;
    (0..w)
        .find(|x| {
            let o = y * stride + x * 4;
            u32::from_ne_bytes([data[o], data[o + 1], data[o + 2], data[o + 3]]) >> 24 != 0
        })
        .map_or(-1, |x| x as i32)
}

fn is_type(w: *mut GtkWidget, t: glib::ffi::GType) -> bool {
    // SAFETY: w is NULL or a GObject
    !w.is_null() && unsafe { glib::gobject_ffi::g_type_check_instance_is_a(w.cast(), t) } != 0
}

fn set(view: *mut GtkWidget, column: i32) {
    // SAFETY: view NULL or a text view
    unsafe { color_column_set(view.cast(), column) };
}

fn get(view: *mut GtkWidget) -> i32 {
    // SAFETY: view NULL or a text view
    unsafe { color_column_get(view.cast()) }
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
    let w = wrapped();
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
    assert_eq!(get(w.view), 0);
    destroy(w.win);
}

fn column() {
    if no_display() {
        return;
    }
    let w = wrapped();
    set(w.view, 5);
    assert_eq!(get(w.view), 5);
    assert!(visible(w.area));
    let x5 = line_x(w.area);
    assert!(x5 > 0);
    set(w.view, 11);
    let x11 = line_x(w.area);
    assert!(x11 > x5);
    // Six characters further (in the font of the view's layout)
    let mut ten = 0;
    // SAFETY: a live widget; the layout is dropped after
    unsafe {
        let layout = g::gtk_widget_create_pango_layout(w.view, c"0000000000".as_ptr());
        gtk4::pango::ffi::pango_layout_get_pixel_size(layout, &mut ten, null_mut());
        glib::gobject_ffi::g_object_unref(layout.cast());
    }
    assert!((x11 - x5 - ten * 6 / 10).abs() <= 1);
    // Past the view: not drawn
    set(w.view, 500);
    assert_eq!(line_x(w.area), -1);
    set(w.view, -3);
    assert_eq!(get(w.view), 0);
    assert!(!visible(w.area));
    destroy(w.win);
}

fn hide_on_change() {
    if no_display() {
        return;
    }
    let w = wrapped();
    set(w.view, 8);
    // SAFETY: a live text view
    let view: gtk4::TextView = unsafe { glib::translate::from_glib_none(w.view.cast::<g::GtkTextView>()) };
    lookin::widgets::color_column::hide_on_change(&view);
    assert_eq!(get(w.view), 8);
    set_text(w.view, "other text");
    assert_eq!(get(w.view), 0);
    assert!(!visible(w.area));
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
        set(view, 40);
        assert_eq!(get(view), 0);
        lookin::widgets::color_column::hide_on_change(&glib::translate::from_glib_none(view.cast::<g::GtkTextView>()));
        set_text(view, "x");
        set(null_mut(), 40);
        assert_eq!(get(null_mut()), 0);
        glib::gobject_ffi::g_object_unref(view.cast());
    }
}

/// The Rust API: wrap(), set(), get(), hide_on_change()
fn safe_api() {
    use gtk4::prelude::*;
    use lookin::widgets::color_column as cc;
    if no_display() {
        return;
    }
    let view = gtk4::TextView::new();
    let scroll = gtk4::ScrolledWindow::new();
    scroll.set_child(Some(&view));
    let overlay = cc::wrap(&scroll, &view);
    assert!(overlay.child().as_ref() == Some(scroll.upcast_ref()));
    assert_eq!(cc::get(&view), 0);
    cc::set(&view, 80);
    assert_eq!(cc::get(&view), 80);
    cc::set(&view, -3);
    assert_eq!(cc::get(&view), 0);
    cc::set(&view, 80);
    cc::hide_on_change(&view);
    view.buffer().set_text("x");
    assert_eq!(cc::get(&view), 0);
    let other = gtk4::TextView::new();
    cc::set(&other, 80);
    assert_eq!(cc::get(&other), 0);
}
