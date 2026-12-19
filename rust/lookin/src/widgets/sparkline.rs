//! A small line chart of the last values of some series
//! (widgets/sparkline.rs): the newest value at the right edge, each
//! series a line over a translucent fill in its palette colour; the scale
//! fixed or following the largest value shown.
//!
//! Rust API: `new()`, `add_series()`, `push()`, `set_max()`, `get_max()`,
//! `set_grid()`, `clear()`; the sparkline_* functions are thin wrappers for
//! the callers holding raw pointers.

use crate::gtk_glue::{self, GtkWidget};
use crate::theme::palette::{self, PAL_BORDER};
use gtk4::cairo;
use gtk4::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;

const KEY: &str = "lookin-sparkline";
const LINE_WIDTH: f64 = 1.5;
const FILL_ALPHA: f64 = 0.22;

struct Series {
    role: i32,
    /// Ring of capacity values
    values: Vec<f64>,
    /// Values pushed, up to capacity
    count: usize,
    /// Where the next value goes
    next: usize,
}

struct Sparkline {
    capacity: usize,
    series: Vec<Series>,
    /// Fixed scale, 0: automatic
    max: f64,
    grid: bool,
}

type Shared = Rc<RefCell<Sparkline>>;

/// MAX() and CLAMP() of GLib, NaN going through as there
fn max(a: f64, b: f64) -> f64 {
    if a > b {
        a
    } else {
        b
    }
}

fn clamp(x: f64, low: f64, high: f64) -> f64 {
    if x > high {
        high
    } else if x < low {
        low
    } else {
        x
    }
}

impl Sparkline {
    /// The i-th value from the oldest one kept
    fn value_at(&self, se: &Series, i: usize) -> f64 {
        let first = if se.count < self.capacity { 0 } else { se.next };
        se.values[(first + i) % self.capacity]
    }

    fn scale_max(&self) -> f64 {
        if self.max > 0.0 {
            return self.max;
        }
        let mut top = 0.0;
        for se in &self.series {
            for i in 0..se.count {
                top = max(top, self.value_at(se, i));
            }
        }
        if top > 0.0 {
            top * 1.1
        } else {
            1.0
        }
    }

    fn trace(&self, cr: &cairo::Context, se: &Series, w: f64, h: f64, top: f64) {
        let step = w / (self.capacity - 1) as f64;
        let x0 = w - step * (se.count as f64 - 1.0);
        for i in 0..se.count {
            let v = clamp(self.value_at(se, i), 0.0, top);
            let x = x0 + step * i as f64;
            let y = h - LINE_WIDTH / 2.0 - (h - LINE_WIDTH) * v / top;
            if i == 0 {
                cr.move_to(x, y);
            } else {
                cr.line_to(x, y);
            }
        }
    }

    fn draw(&self, cr: &cairo::Context, width: i32, height: i32) {
        let (w, h) = (width as f64, height as f64);
        if self.grid {
            let (r, g, b) = palette::rgb(PAL_BORDER);
            cr.set_source_rgb(r, g, b);
            cr.set_line_width(1.0);
            for q in 1..4 {
                let y = (h * q as f64 / 4.0) as i32 as f64 + 0.5;
                cr.move_to(0.0, y);
                cr.line_to(w, y);
            }
            let _ = cr.stroke();
        }
        let top = self.scale_max();
        cr.set_line_join(cairo::LineJoin::Round);
        for se in &self.series {
            if se.count < 2 {
                continue;
            }
            let (r, g, b) = palette::rgb(se.role as usize);
            let step = w / (self.capacity - 1) as f64;
            self.trace(cr, se, w, h, top);
            cr.line_to(w, h);
            cr.line_to(w - step * (se.count as f64 - 1.0), h);
            cr.close_path();
            cr.set_source_rgba(r, g, b, FILL_ALPHA);
            let _ = cr.fill();
            self.trace(cr, se, w, h, top);
            cr.set_source_rgb(r, g, b);
            cr.set_line_width(LINE_WIDTH);
            let _ = cr.stroke();
        }
    }
}

/// The chart's state, None for a widget that is not one
fn of_chart(chart: &impl IsA<gtk4::Widget>) -> Option<Shared> {
    gtk_glue::rust_data::<_, RefCell<Sparkline>>(chart.upcast_ref::<gtk4::Widget>(), KEY)
}

fn redraw(chart: &impl IsA<gtk4::Widget>) {
    gtk_glue::adopt();
    chart.queue_draw();
}

/// A chart keeping the last capacity values (at least 2) of each series
pub fn new(capacity: u32) -> gtk4::DrawingArea {
    gtk_glue::adopt();
    let s: Shared = Rc::new(RefCell::new(Sparkline { capacity: capacity.max(2) as usize, series: Vec::new(), max: 0.0, grid: false }));
    let area = gtk4::DrawingArea::new();
    area.add_css_class("sparkline");
    let d = s.clone();
    area.set_draw_func(move |_, cr, w, h| d.borrow().draw(cr, w, h));
    gtk_glue::set_rust_data(&area, KEY, s);
    area
}

/// Add a series drawn in role's colour; returns its index (0 for a widget
/// that is not a chart)
pub fn add_series(chart: &impl IsA<gtk4::Widget>, role: i32) -> u32 {
    let Some(s) = of_chart(chart) else { return 0 };
    let mut s = s.borrow_mut();
    let capacity = s.capacity;
    s.series.push(Series { role, values: vec![0.0; capacity], count: 0, next: 0 });
    (s.series.len() - 1) as u32
}

/// Append a value to a series (the oldest one goes) and redraw
pub fn push(chart: &impl IsA<gtk4::Widget>, series: u32, value: f64) {
    let Some(s) = of_chart(chart) else { return };
    {
        let mut s = s.borrow_mut();
        let capacity = s.capacity;
        let Some(se) = s.series.get_mut(series as usize) else { return };
        se.values[se.next] = value;
        se.next = (se.next + 1) % capacity;
        if se.count < capacity {
            se.count += 1;
        }
    }
    redraw(chart);
}

/// Fixed top of the scale; 0: the largest value shown
pub fn set_max(chart: &impl IsA<gtk4::Widget>, max: f64) {
    let Some(s) = of_chart(chart) else { return };
    s.borrow_mut().max = if max > 0.0 { max } else { 0.0 };
    redraw(chart);
}

/// Top of the scale in use (1 for a widget that is not a chart)
pub fn get_max(chart: &impl IsA<gtk4::Widget>) -> f64 {
    of_chart(chart).map_or(1.0, |s| s.borrow().scale_max())
}

/// Horizontal lines at the quarters of the scale
pub fn set_grid(chart: &impl IsA<gtk4::Widget>, grid: bool) {
    let Some(s) = of_chart(chart) else { return };
    s.borrow_mut().grid = grid;
    redraw(chart);
}

/// Forget the values of every series
pub fn clear(chart: &impl IsA<gtk4::Widget>) {
    let Some(s) = of_chart(chart) else { return };
    for se in s.borrow_mut().series.iter_mut() {
        se.count = 0;
        se.next = 0;
    }
    redraw(chart);
}

// --- C-shaped wrappers ------------------------------------------------------

/// The chart of a caller, None for NULL
unsafe fn chart_of(chart: *mut GtkWidget) -> Option<gtk4::glib::translate::Borrowed<gtk4::Widget>> {
    (!chart.is_null()).then(|| gtk_glue::borrow_c(chart))
}

/// new() for C-shaped callers (floating)
pub extern "C" fn sparkline_new(capacity: u32) -> *mut GtkWidget {
    gtk_glue::to_c(new(capacity))
}

/// add_series()
///
/// # Safety
/// `chart` is NULL or a widget.
pub unsafe extern "C" fn sparkline_add_series(chart: *mut GtkWidget, role: i32) -> u32 {
    chart_of(chart).map_or(0, |c| add_series(&*c, role))
}

/// push()
///
/// # Safety
/// `chart` is NULL or a widget.
pub unsafe extern "C" fn sparkline_push(chart: *mut GtkWidget, series: u32, value: f64) {
    if let Some(c) = chart_of(chart) {
        push(&*c, series, value);
    }
}

/// set_max()
///
/// # Safety
/// `chart` is NULL or a widget.
pub unsafe extern "C" fn sparkline_set_max(chart: *mut GtkWidget, max: f64) {
    if let Some(c) = chart_of(chart) {
        set_max(&*c, max);
    }
}

/// get_max()
///
/// # Safety
/// `chart` is NULL or a widget.
pub unsafe extern "C" fn sparkline_get_max(chart: *mut GtkWidget) -> f64 {
    chart_of(chart).map_or(1.0, |c| get_max(&*c))
}

/// set_grid()
///
/// # Safety
/// `chart` is NULL or a widget.
pub unsafe extern "C" fn sparkline_set_grid(chart: *mut GtkWidget, grid: i32) {
    if let Some(c) = chart_of(chart) {
        set_grid(&*c, grid != 0);
    }
}

/// clear()
///
/// # Safety
/// `chart` is NULL or a widget.
pub unsafe extern "C" fn sparkline_clear(chart: *mut GtkWidget) {
    if let Some(c) = chart_of(chart) {
        clear(&*c);
    }
}
