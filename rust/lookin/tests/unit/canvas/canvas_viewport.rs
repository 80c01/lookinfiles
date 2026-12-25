//! canvas_viewport: the zoom steps (stopping at 100 % on the way, the
//! limits, the callback), the zoom box measured and the page allocated at
//! the scale, reset, the top inset (never negative) and the right one (it
//! only grows), the origin at a scale, the pan key's cursor (the page's own
//! cursor given back), the view scrolled to a focused block out of sight
//! and left alone for one in sight.

use crate::support::app::spin;
use crate::support::display::no_display;
use crate::support::gui::to;
use crate::support::{setenv, wait_for, Suite};
use gtk4::gdk::Cursor;
use gtk4::prelude::*;
use gtk4::{Adjustment, Button, Fixed, Orientation, ScrolledWindow, Viewport, Widget, Window};
use lookin::canvas::canvas_viewport::*;
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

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
    win: Window,
    surface: Fixed,
    far: Button,  // a block far down and right
    near: Button, // a block at the top-left corner
    v: CanvasViewport,
    scroll: ScrolledWindow,
    zooms: Rc<Cell<i32>>,
    last: Rc<Cell<f64>>,
}

fn approx(a: f64, b: f64, eps: f64) {
    assert!((a - b).abs() <= eps, "{a} != {b}");
}

impl Fixture {
    fn setup() -> Fixture {
        let surface = Fixed::new();
        surface.set_focusable(true);
        surface.set_size_request(2000, 1500);
        let near = Button::with_label("near");
        surface.put(&near, 10.0, 10.0);
        let far = Button::with_label("far");
        surface.put(&far, 1800.0, 1400.0);
        let (zooms, last) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0.0)));
        let (n, scale_seen) = (zooms.clone(), last.clone());
        let v = CanvasViewport::new(
            &surface,
            Some(Box::new(move |scale| {
                n.set(n.get() + 1);
                scale_seen.set(scale);
            })),
        );
        let scroll: ScrolledWindow = to(v.widget());
        let win = Window::new();
        win.set_default_size(400, 300);
        win.set_child(Some(&scroll));
        win.present();
        wait_for(Duration::from_secs(2), || scroll.is_mapped());
        spin(100);
        Fixture { win, surface, far, near, v, scroll, zooms, last }
    }

    fn teardown(self) {
        self.win.destroy();
        spin(30);
    }

    fn hadj(&self) -> Adjustment {
        self.scroll.hadjustment()
    }

    fn vadj(&self) -> Adjustment {
        self.scroll.vadjustment()
    }

    fn view(&self) -> Viewport {
        to(self.scroll.child().unwrap())
    }

    fn zoom_box(&self) -> Widget {
        self.view().child().unwrap()
    }

    fn scale(&self) -> f64 {
        self.v.scale()
    }

    fn step(&self, n: i32) {
        self.v.zoom_step(n);
    }
}

fn measure_nat(w: &Widget, o: Orientation) -> i32 {
    w.measure(o, -1).1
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
    let z = &f.zoom_box();
    assert_eq!(measure_nat(z, Orientation::Horizontal), 1600);
    assert_eq!(measure_nat(z, Orientation::Vertical), 1200);
    // The page keeps its own size, drawn scaled
    assert_eq!(f.surface.width(), 2000);
    assert_eq!(f.surface.height(), 1500);
    assert_eq!(f.hadj().upper(), 1600.0);
    // 3 x 1.25^-1 x ... : 0.512, sizes rounded up
    f.step(-2);
    spin(100);
    assert_eq!(measure_nat(z, Orientation::Horizontal), (2000.0 * f.scale()).ceil() as i32);
    f.teardown();
}

fn insets_origin() {
    if no_display() {
        return;
    }
    let f = Fixture::setup();
    let z = &f.zoom_box();
    f.v.set_top_inset(40);
    assert_eq!(z.margin_top(), 40);
    f.v.set_top_inset(-5);
    assert_eq!(z.margin_top(), 0);
    f.v.reserve_right(120);
    assert_eq!(z.margin_end(), 120);
    f.v.reserve_right(60); // only grows
    assert_eq!(z.margin_end(), 120);
    spin(100);
    f.hadj().set_value(300.0);
    f.vadj().set_value(200.0);
    let (x, y) = f.v.origin();
    assert_eq!(x, 300);
    assert_eq!(y, 200);
    f.step(3); // 1.953
    spin(100);
    let s = f.scale();
    let (x, y) = f.v.origin();
    assert_eq!(x, (f.hadj().value() / s) as i32);
    assert_eq!(y, (f.vadj().value() / s) as i32);
    // Zoomed around the centre: the page point there stays
    let page = f.hadj().page_size();
    approx((f.hadj().value() + page / 2.0) / s, 300.0 + page / 2.0, 1.0);
    f.v.reset();
    spin(50);
    approx(f.scale(), 1.0, 1e-9);
    assert_eq!(f.hadj().value(), 0.0);
    assert_eq!(f.vadj().value(), 0.0);
    f.teardown();
}

fn cursor_name(f: &Fixture) -> Option<String> {
    f.surface.cursor().as_ref().and_then(Cursor::name).map(Into::into)
}

fn pan_cursor() {
    if no_display() {
        return;
    }
    let f = Fixture::setup();
    f.surface.set_cursor_from_name(Some("crosshair"));
    f.v.set_pan_key(true);
    assert_eq!(cursor_name(&f).as_deref(), Some("grab"));
    f.v.set_pan_key(true);
    assert_eq!(cursor_name(&f).as_deref(), Some("grab"));
    f.v.set_pan_key(false);
    assert_eq!(cursor_name(&f).as_deref(), Some("crosshair"));
    f.surface.set_cursor(None);
    f.v.set_pan_key(true);
    f.v.set_pan_key(false);
    assert!(f.surface.cursor().is_none());
    f.teardown();
}

fn reveal() {
    if no_display() {
        return;
    }
    let f = Fixture::setup();
    f.near.grab_focus();
    spin(100);
    assert_eq!(f.hadj().value(), 0.0);
    assert_eq!(f.vadj().value(), 0.0);
    // Wholly out of sight: brought in at the bottom-right
    f.far.grab_focus();
    spin(150);
    let (h, v) = (f.hadj().value(), f.vadj().value());
    assert!(h > 1000.0);
    assert!(v > 1000.0);
    let view = f.view();
    let r = f.far.compute_bounds(&view).expect("a place");
    assert!(r.x() + r.width() <= (view.width() + 1) as f32);
    assert!(r.y() + r.height() <= (view.height() + 1) as f32);
    // The page taking the focus leaves the view where it is
    f.surface.grab_focus();
    spin(100);
    assert_eq!(f.hadj().value(), h);
    assert_eq!(f.vadj().value(), v);
    // Back to the corner block: the view goes back left and up
    f.near.grab_focus();
    spin(150);
    assert!(f.hadj().value() < 20.0);
    assert!(f.vadj().value() < 20.0);
    f.teardown();
}
