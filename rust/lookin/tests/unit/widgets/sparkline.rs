//! sparkline: series and their indices, the scale fixed or following the
//! largest value kept (×1.1), the ring forgetting the oldest values, clear,
//! the drawing (a line from the right edge, the grid), calls on what is not
//! a chart. Needs a display.

use crate::support::display::{self, no_display};
use crate::support::Suite;
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use lookin::theme::palette::{PAL_ACCENT, PAL_BORDER};
use lookin::widgets::sparkline::*;
use std::ptr::null_mut;

pub const SUITE: Suite = Suite {
    name: "sparkline",
    display: true,
    cases: &[("series", series), ("capacity", capacity), ("not_chart", not_chart), ("draw", draw), ("safe_api", safe_api)],
    ..Suite::BASE
};

fn new(capacity: u32) -> *mut GtkWidget {
    sparkline_new(capacity).cast()
}

fn add_series(c: *mut GtkWidget, role: usize) -> u32 {
    // SAFETY: c is NULL or a widget
    unsafe { sparkline_add_series(c.cast(), role as i32) }
}

fn push(c: *mut GtkWidget, series: u32, value: f64) {
    // SAFETY: c is NULL or a widget
    unsafe { sparkline_push(c.cast(), series, value) };
}

fn max(c: *mut GtkWidget) -> f64 {
    // SAFETY: c is NULL or a widget
    unsafe { sparkline_get_max(c.cast()) }
}

fn set_max(c: *mut GtkWidget, m: f64) {
    // SAFETY: c is NULL or a widget
    unsafe { sparkline_set_max(c.cast(), m) };
}

fn close(a: f64, b: f64) {
    assert!((a - b).abs() < 1e-9, "{a} != {b}");
}

fn sink(c: *mut GtkWidget) -> *mut GtkWidget {
    // SAFETY: a new widget
    unsafe { glib::gobject_ffi::g_object_ref_sink(c.cast()) };
    c
}

fn unref(c: *mut GtkWidget) {
    // SAFETY: the reference sink() took
    unsafe { glib::gobject_ffi::g_object_unref(c.cast()) };
}

fn series() {
    if no_display() {
        return;
    }
    let c = new(4);
    // SAFETY: a new widget
    unsafe {
        assert!(glib::gobject_ffi::g_object_is_floating(c.cast()) != 0);
        sink(c);
        assert!(glib::gobject_ffi::g_type_check_instance_is_a(c.cast(), g::gtk_drawing_area_get_type()) != 0);
        assert!(g::gtk_widget_has_css_class(c, c"sparkline".as_ptr()) != 0);
    }
    assert_eq!(add_series(c, PAL_ACCENT), 0);
    assert_eq!(add_series(c, PAL_BORDER), 1);
    // Nothing pushed: a scale of 1
    assert_eq!(max(c), 1.0);
    push(c, 0, 10.);
    push(c, 1, 20.);
    push(c, 7, 500.); // no such series
    close(max(c), 22.0);
    // The ring keeps 4: 20 is the oldest of series 1 and goes
    for _ in 0..4 {
        push(c, 1, 5.);
    }
    close(max(c), 11.0);
    set_max(c, 100.);
    assert_eq!(max(c), 100.0);
    set_max(c, -3.); // automatic again
    close(max(c), 11.0);
    // SAFETY: a chart
    unsafe { sparkline_clear(c.cast()) };
    assert_eq!(max(c), 1.0);
    // Negative values do not raise the scale
    push(c, 0, -40.);
    assert_eq!(max(c), 1.0);
    unref(c);
}

fn capacity() {
    if no_display() {
        return;
    }
    // At least 2
    let c = sink(new(0));
    add_series(c, PAL_ACCENT);
    push(c, 0, 50.);
    push(c, 0, 10.);
    push(c, 0, 20.);
    close(max(c), 22.0);
    unref(c);
}

fn not_chart() {
    if no_display() {
        return;
    }
    // SAFETY: GTK initialized
    let other = sink(unsafe { g::gtk_drawing_area_new() });
    assert_eq!(add_series(other, PAL_ACCENT), 0);
    assert_eq!(add_series(null_mut(), PAL_ACCENT), 0);
    push(other, 0, 1.);
    push(null_mut(), 0, 1.);
    set_max(null_mut(), 5.);
    // SAFETY: NULL is allowed
    unsafe {
        sparkline_set_grid(null_mut(), 1);
        sparkline_clear(null_mut());
    }
    assert_eq!(max(null_mut()), 1.0);
    assert_eq!(max(other), 1.0);
    unref(other);
}

/// Painted pixels of column x
fn column_painted(s: &mut gtk4::cairo::ImageSurface, x: usize) -> usize {
    let (h, stride) = (s.height() as usize, s.stride() as usize);
    let data = s.data().expect("surface data");
    (0..h)
        .filter(|y| {
            let o = y * stride + x * 4;
            u32::from_ne_bytes([data[o], data[o + 1], data[o + 2], data[o + 3]]) >> 24 != 0
        })
        .count()
}

fn draw() {
    if no_display() {
        return;
    }
    let c = new(11);
    // SAFETY: GTK initialized; the chart lives until the window goes
    unsafe {
        g::gtk_widget_set_size_request(c, 100, 40);
        add_series(c, PAL_ACCENT);
        set_max(c, 100.);
        let win = display::window(c);
        // One value: no line yet
        push(c, 0, 50.);
        let mut s = display::render(c);
        assert_eq!(display::painted(&mut s), 0);
        // Three values: the right fifth drawn (2 steps of 10), not the left
        push(c, 0, 50.);
        push(c, 0, 50.);
        let mut s = display::render(c);
        assert!(column_painted(&mut s, 90) > 0);
        assert_eq!(column_painted(&mut s, 70), 0);
        // The grid: lines across the whole width
        sparkline_set_grid(c.cast(), 1);
        let mut s = display::render(c);
        assert!(column_painted(&mut s, 10) >= 3);
        g::gtk_window_destroy(win.cast());
    }
}

/// The Rust API on a gtk4-rs chart
fn safe_api() {
    use lookin::widgets::sparkline as sl;
    if no_display() {
        return;
    }
    let chart = sl::new(4);
    let a = sl::add_series(&chart, 0);
    let b = sl::add_series(&chart, 1);
    assert_eq!((a, b), (0, 1));
    sl::push(&chart, a, 10.0);
    sl::push(&chart, b, 30.0);
    sl::push(&chart, 7, 99.0); // no such series
    assert!((sl::get_max(&chart) - 33.0).abs() < 1e-9);
    sl::set_max(&chart, 100.0);
    assert_eq!(sl::get_max(&chart), 100.0);
    sl::set_grid(&chart, true);
    sl::set_max(&chart, 0.0);
    sl::clear(&chart);
    let label = gtk4::Label::new(None);
    assert_eq!(sl::add_series(&label, 0), 0);
    assert_eq!(sl::get_max(&label), 1.0);
}
