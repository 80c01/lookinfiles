//! canvas_viewport: the zoom steps (stopping at 100 % on the way, the
//! limits, the callback), the zoom box measured and the page allocated at
//! the scale, reset, the top inset (never negative) and the right one (it
//! only grows), the origin at a scale, the pan key's cursor (the page's own
//! cursor given back), the view scrolled to a focused block out of sight
//! and left alone for one in sight.

use crate::support::app::spin;
use crate::support::display::no_display;
use crate::support::widget_tree::is_type;
use crate::support::{borrowed, setenv, Suite};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use lookin::canvas::canvas_viewport::*;
use std::cell::Cell;
use std::ptr::null_mut;
use std::rc::Rc;

pub const SUITE: Suite = Suite {
    name: "canvas_viewport",
    display: true,
    cases: &[
        ("zoom_steps", zoom_steps),
        ("measure", measure),
        ("insets_origin", insets_origin),
        ("pan_cursor", pan_cursor),
        ("reveal", reveal),
    ],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

struct Fixture {
    win: *mut GtkWidget,
    surface: *mut GtkWidget,
    far: *mut GtkWidget,  // a block far down and right
    near: *mut GtkWidget, // a block at the top-left corner
    v: Option<CanvasViewport>,
    scroll: *mut GtkWidget,
    zooms: Rc<Cell<i32>>,
    last: Rc<Cell<f64>>,
}

fn approx(a: f64, b: f64, eps: f64) {
    assert!((a - b).abs() <= eps, "{a} != {b}");
}

impl Fixture {
    fn setup() -> Box<Fixture> {
        let mut f = Box::new(Fixture {
            win: null_mut(),
            surface: null_mut(),
            far: null_mut(),
            near: null_mut(),
            v: None,
            scroll: null_mut(),
            zooms: Rc::new(Cell::new(0)),
            last: Rc::new(Cell::new(0.0)),
        });
        // SAFETY: GTK started
        unsafe {
            f.surface = g::gtk_fixed_new();
            g::gtk_widget_set_focusable(f.surface, 1);
            g::gtk_widget_set_size_request(f.surface, 2000, 1500);
            f.near = g::gtk_button_new_with_label(c"near".as_ptr());
            g::gtk_fixed_put(f.surface.cast(), f.near, 10.0, 10.0);
            f.far = g::gtk_button_new_with_label(c"far".as_ptr());
            g::gtk_fixed_put(f.surface.cast(), f.far, 1800.0, 1400.0);
            let (zooms, last) = (f.zooms.clone(), f.last.clone());
            let surface = crate::support::raw_slots::borrow_c(f.surface);
            let v = CanvasViewport::new(&*surface, Some(Box::new(move |scale| {
                zooms.set(zooms.get() + 1);
                last.set(scale);
            })));
            f.scroll = glib::translate::ToGlibPtr::to_glib_none(&v.widget()).0;
            f.v = Some(v);
            assert!(is_type(f.scroll, g::gtk_scrolled_window_get_type()));
            f.win = g::gtk_window_new();
            g::gtk_window_set_default_size(f.win.cast(), 400, 300);
            g::gtk_window_set_child(f.win.cast(), f.scroll);
            g::gtk_window_present(f.win.cast());
            let end = glib::ffi::g_get_monotonic_time() + 2 * glib::ffi::G_USEC_PER_SEC as i64;
            while g::gtk_widget_get_mapped(f.scroll) == 0 && glib::ffi::g_get_monotonic_time() < end {
                glib::ffi::g_main_context_iteration(null_mut(), 0);
            }
        }
        spin(100);
        f
    }

    fn teardown(mut self: Box<Self>) {
        // SAFETY: the fixture's window, destroyed once
        unsafe { g::gtk_window_destroy(self.win.cast()) };
        spin(30);
        drop(self.v.take());
    }

    fn v(&self) -> &CanvasViewport {
        self.v.as_ref().unwrap()
    }

    fn hadj(&self) -> *mut g::GtkAdjustment {
        // SAFETY: the live scrolled window
        unsafe { g::gtk_scrolled_window_get_hadjustment(self.scroll.cast()) }
    }

    fn vadj(&self) -> *mut g::GtkAdjustment {
        // SAFETY: the live scrolled window
        unsafe { g::gtk_scrolled_window_get_vadjustment(self.scroll.cast()) }
    }

    fn zoom_box(&self) -> *mut GtkWidget {
        // SAFETY: the live scrolled window
        unsafe {
            let view = g::gtk_scrolled_window_get_child(self.scroll.cast());
            assert!(is_type(view, g::gtk_viewport_get_type()));
            g::gtk_viewport_get_child(view.cast())
        }
    }

    fn scale(&self) -> f64 {
        self.v().scale()
    }

    fn step(&self, n: i32) {
        self.v().zoom_step(n);
    }
}

fn value(a: *mut g::GtkAdjustment) -> f64 {
    // SAFETY: a live adjustment
    unsafe { g::gtk_adjustment_get_value(a) }
}

fn measure_nat(w: *mut GtkWidget, o: g::GtkOrientation) -> i32 {
    let (mut min, mut nat) = (0, 0);
    // SAFETY: a live widget
    unsafe { g::gtk_widget_measure(w, o, -1, &mut min, &mut nat, null_mut(), null_mut()) };
    nat
}

fn zoom_steps() {
    if no_display() {
        return;
    }
    let f = Fixture::setup();
    approx(f.scale(), 1.0, 1e-9);
    f.step(1);
    approx(f.scale(), 1.25, 1e-9);
    assert_eq!(f.zooms.get(), 1);
    approx(f.last.get(), 1.25, 1e-9);
    // Two steps down from 125 %: stops at 100 %
    f.step(-2);
    approx(f.scale(), 1.0, 1e-9);
    f.step(-1);
    approx(f.scale(), 0.8, 1e-9);
    // The limits
    for _ in 0..20 {
        f.step(-1);
    }
    approx(f.scale(), CANVAS_ZOOM_MIN, 1e-9);
    let before = f.zooms.get();
    f.step(-1); // no change: no callback
    assert_eq!(f.zooms.get(), before);
    for _ in 0..30 {
        f.step(1);
    }
    approx(f.scale(), CANVAS_ZOOM_MAX, 1e-9);
    f.step(0);
    approx(f.scale(), 1.0, 1e-9);
    f.teardown();
}

fn measure() {
    if no_display() {
        return;
    }
    let f = Fixture::setup();
    f.step(-1); // 80 %
    spin(100);
    let z = f.zoom_box();
    assert_eq!(measure_nat(z, g::GTK_ORIENTATION_HORIZONTAL), 1600);
    assert_eq!(measure_nat(z, g::GTK_ORIENTATION_VERTICAL), 1200);
    // SAFETY: the live page and adjustment
    unsafe {
        // The page keeps its own size, drawn scaled
        assert_eq!(g::gtk_widget_get_width(f.surface), 2000);
        assert_eq!(g::gtk_widget_get_height(f.surface), 1500);
        assert_eq!(g::gtk_adjustment_get_upper(f.hadj()), 1600.0);
    }
    // 3 x 1.25^-1 x ... : 0.512, sizes rounded up
    f.step(-2);
    spin(100);
    assert_eq!(measure_nat(z, g::GTK_ORIENTATION_HORIZONTAL), (2000.0 * f.scale()).ceil() as i32);
    f.teardown();
}

fn insets_origin() {
    if no_display() {
        return;
    }
    let f = Fixture::setup();
    let z = f.zoom_box();
    // SAFETY: the live viewport, its widgets and adjustments
    unsafe {
        f.v().set_top_inset(40);
        assert_eq!(g::gtk_widget_get_margin_top(z), 40);
        f.v().set_top_inset(-5);
        assert_eq!(g::gtk_widget_get_margin_top(z), 0);
        f.v().reserve_right(120);
        assert_eq!(g::gtk_widget_get_margin_end(z), 120);
        f.v().reserve_right(60); // only grows
        assert_eq!(g::gtk_widget_get_margin_end(z), 120);
        spin(100);
        g::gtk_adjustment_set_value(f.hadj(), 300.0);
        g::gtk_adjustment_set_value(f.vadj(), 200.0);
        let (x, y) = f.v().origin();
        assert_eq!(x, 300);
        assert_eq!(y, 200);
        f.step(3); // 1.953
        spin(100);
        let s = f.scale();
        let (x, y) = f.v().origin();
        assert_eq!(x, (value(f.hadj()) / s) as i32);
        assert_eq!(y, (value(f.vadj()) / s) as i32);
        // Zoomed around the centre: the page point there stays
        let page = g::gtk_adjustment_get_page_size(f.hadj());
        approx((value(f.hadj()) + page / 2.0) / s, 300.0 + page / 2.0, 1.0);
        f.v().reset();
    }
    spin(50);
    approx(f.scale(), 1.0, 1e-9);
    assert_eq!(value(f.hadj()), 0.0);
    assert_eq!(value(f.vadj()), 0.0);
    f.teardown();
}

fn cursor_name(w: *mut GtkWidget) -> Option<&'static str> {
    // SAFETY: a live widget; its cursor's name lives as long as the cursor
    unsafe {
        let c = g::gtk_widget_get_cursor(w);
        assert!(!c.is_null());
        borrowed(gtk4::gdk::ffi::gdk_cursor_get_name(c))
    }
}

fn pan_cursor() {
    if no_display() {
        return;
    }
    let f = Fixture::setup();
    // SAFETY: the live viewport and page
    unsafe {
        g::gtk_widget_set_cursor_from_name(f.surface, c"crosshair".as_ptr());
        f.v().set_pan_key(true);
        assert_eq!(cursor_name(f.surface), Some("grab"));
        f.v().set_pan_key(true);
        assert_eq!(cursor_name(f.surface), Some("grab"));
        f.v().set_pan_key(false);
        assert_eq!(cursor_name(f.surface), Some("crosshair"));
        g::gtk_widget_set_cursor(f.surface, null_mut());
        f.v().set_pan_key(true);
        f.v().set_pan_key(false);
        assert!(g::gtk_widget_get_cursor(f.surface).is_null());
    }
    f.teardown();
}

fn focus(w: *mut GtkWidget) {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_grab_focus(w) };
}

fn reveal() {
    if no_display() {
        return;
    }
    let f = Fixture::setup();
    focus(f.near);
    spin(100);
    assert_eq!(value(f.hadj()), 0.0);
    assert_eq!(value(f.vadj()), 0.0);
    // Wholly out of sight: brought in at the bottom-right
    focus(f.far);
    spin(150);
    let (h, v) = (value(f.hadj()), value(f.vadj()));
    assert!(h > 1000.0);
    assert!(v > 1000.0);
    // SAFETY: the live widgets
    unsafe {
        let mut r: gtk4::graphene::ffi::graphene_rect_t = std::mem::zeroed();
        let view = g::gtk_scrolled_window_get_child(f.scroll.cast());
        assert_ne!(g::gtk_widget_compute_bounds(f.far, view, &mut r), 0);
        assert!(r.origin.x + r.size.width <= (g::gtk_widget_get_width(view) + 1) as f32);
        assert!(r.origin.y + r.size.height <= (g::gtk_widget_get_height(view) + 1) as f32);
    }
    // The page taking the focus leaves the view where it is
    focus(f.surface);
    spin(100);
    assert_eq!(value(f.hadj()), h);
    assert_eq!(value(f.vadj()), v);
    // Back to the corner block: the view goes back left and up
    focus(f.near);
    spin(150);
    assert!(value(f.hadj()) < 20.0);
    assert!(value(f.vadj()) < 20.0);
    f.teardown();
}
