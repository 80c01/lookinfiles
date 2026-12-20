//! sparkline: series and their indices, the scale fixed or following the
//! largest value kept (×1.1), the ring forgetting the oldest values, clear,
//! the drawing (a line from the right edge, the grid), calls on what is not
//! a chart. Needs a display.

use crate::support::display::{self, no_display};
use crate::support::Suite;
use gtk4::prelude::*;
use lookin::theme::palette::{PAL_ACCENT, PAL_BORDER};
use lookin::widgets::sparkline::*;

pub const SUITE: Suite = Suite {
    name: "sparkline",
    display: true,
    cases: &[("series", series), ("capacity", capacity), ("not_chart", not_chart), ("draw", draw)],
    ..Suite::BASE
};

fn close(a: f64, b: f64) {
    assert!((a - b).abs() < 1e-9, "{a} != {b}");
}

fn series() {
    if no_display() {
        return;
    }
    let c = new(4);
    assert!(c.has_css_class("sparkline"));
    assert_eq!(add_series(&c, PAL_ACCENT as i32), 0);
    assert_eq!(add_series(&c, PAL_BORDER as i32), 1);
    // Nothing pushed: a scale of 1
    assert_eq!(get_max(&c), 1.0);
    push(&c, 0, 10.);
    push(&c, 1, 20.);
    push(&c, 7, 500.); // no such series
    close(get_max(&c), 22.0);
    // The ring keeps 4: 20 is the oldest of series 1 and goes
    for _ in 0..4 {
        push(&c, 1, 5.);
    }
    close(get_max(&c), 11.0);
    set_max(&c, 100.);
    assert_eq!(get_max(&c), 100.0);
    set_max(&c, -3.); // automatic again
    close(get_max(&c), 11.0);
    set_max(&c, 0.);
    close(get_max(&c), 11.0);
    clear(&c);
    assert_eq!(get_max(&c), 1.0);
    // Negative values do not raise the scale
    push(&c, 0, -40.);
    assert_eq!(get_max(&c), 1.0);
}

fn capacity() {
    if no_display() {
        return;
    }
    // At least 2
    let c = new(0);
    add_series(&c, PAL_ACCENT as i32);
    push(&c, 0, 50.);
    push(&c, 0, 10.);
    push(&c, 0, 20.);
    close(get_max(&c), 22.0);
}

fn not_chart() {
    if no_display() {
        return;
    }
    let other = gtk4::DrawingArea::new();
    let label = gtk4::Label::new(None);
    assert_eq!(add_series(&other, PAL_ACCENT as i32), 0);
    assert_eq!(add_series(&label, PAL_ACCENT as i32), 0);
    push(&other, 0, 1.);
    set_max(&label, 5.);
    set_grid(&label, true);
    clear(&label);
    assert_eq!(get_max(&label), 1.0);
    assert_eq!(get_max(&other), 1.0);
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
    c.set_size_request(100, 40);
    add_series(&c, PAL_ACCENT as i32);
    set_max(&c, 100.);
    let w = c.upcast_ref::<gtk4::Widget>().as_ptr();
    // SAFETY: GTK initialized; the chart lives until the window goes
    let win = unsafe { display::window(w) };
    // One value: no line yet
    push(&c, 0, 50.);
    // SAFETY: the chart, in its window
    let mut s = unsafe { display::render(w) };
    assert_eq!(display::painted(&mut s), 0);
    // Three values: the right fifth drawn (2 steps of 10), not the left
    push(&c, 0, 50.);
    push(&c, 0, 50.);
    // SAFETY: as above
    let mut s = unsafe { display::render(w) };
    assert!(column_painted(&mut s, 90) > 0);
    assert_eq!(column_painted(&mut s, 70), 0);
    // The grid: lines across the whole width
    set_grid(&c, true);
    // SAFETY: as above
    let mut s = unsafe { display::render(w) };
    assert!(column_painted(&mut s, 10) >= 3);
    // SAFETY: the case's window
    unsafe { gtk4::ffi::gtk_window_destroy(win.cast()) };
}
