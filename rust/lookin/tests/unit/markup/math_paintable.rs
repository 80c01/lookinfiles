//! Unit tests of math_paintable (rust/lookin/src/markup/math_paintable.rs):
//! the size of a formula (larger with the text size, a display fraction
//! taller than an inline one, a subscript going under the baseline: the
//! descent), the flags (static size), an empty formula, the drawing in the
//! palette's text colour, a view's Pango context or none. Needs a display:
//! skipped without one.

use crate::support::display::no_display;
use crate::support::{setenv, Suite};
use gtk4::gdk;
use gtk4::prelude::*;
use lookin::markup::math_paintable::math_paintable_new;
use lookin::theme::palette::{palette_reset, palette_set, ROLES};
use std::ffi::c_int;

pub const SUITE: Suite = Suite {
    name: "math_paintable",
    display: true,
    cases: &[("sizes", sizes), ("context", context), ("colour", colour)],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

/// PAL_<NAME> (src/theme/palette.h): the index of the role in ROLES
fn pal(name: &str) -> c_int {
    ROLES.iter().position(|r| r.0.to_str() == Ok(name)).expect("a role") as c_int
}

/// A new paintable of tex (no context: the default one)
fn new(pc: Option<&gtk4::pango::Context>, tex: &str, display: bool, size: f64, descent: Option<&mut c_int>) -> gdk::Paintable {
    let (p, d) = math_paintable_new(pc, tex.as_bytes(), display, size);
    if let Some(descent) = descent {
        *descent = d;
    }
    p
}

fn w_of(p: &gdk::Paintable) -> i32 {
    p.intrinsic_width()
}

fn h_of(p: &gdk::Paintable) -> i32 {
    p.intrinsic_height()
}

fn sizes() {
    if no_display() {
        return;
    }
    let (mut d_small, mut d_big) = (-1, -1);
    let small = new(None, "x^2 + y", false, 10.0, Some(&mut d_small));
    let big = new(None, "x^2 + y", false, 30.0, Some(&mut d_big));
    assert_eq!(small.type_().name(), "MathPaintable");
    assert!(w_of(&big) > w_of(&small));
    assert!(h_of(&big) > h_of(&small));
    assert!(d_small >= 1);
    assert_eq!(small.flags(), gdk::PaintableFlags::SIZE);

    let (mut d_inline, mut d_display) = (0, 0);
    let inl = new(None, "\\frac{a+b}{c}", false, 16.0, Some(&mut d_inline));
    let disp = new(None, "\\frac{a+b}{c}", true, 16.0, Some(&mut d_display));
    assert!(h_of(&disp) > h_of(&inl));
    assert!(d_display > d_inline);

    let (mut d_plain, mut d_sub) = (0, 0);
    let _plain = new(None, "a", false, 16.0, Some(&mut d_plain));
    let _sub = new(None, "a_{i_j}", false, 16.0, Some(&mut d_sub));
    assert!(d_sub > d_plain);

    // Nothing: the smallest box (1 px wide plus padding), descent untouched NULL
    let empty = new(None, "", false, 16.0, None);
    assert!(w_of(&empty) >= 1);
    assert!(w_of(&empty) <= 4);
    assert!(h_of(&empty) >= 1);
}

fn context() {
    if no_display() {
        return;
    }
    let label = gtk4::Label::new(Some("x"));
    let (mut d1, mut d2) = (0, 0);
    let pc = label.pango_context();
    let a = new(Some(&pc), "\\sqrt[3]{x}", true, 14.0, Some(&mut d1));
    let b = new(None, "\\sqrt[3]{x}", true, 14.0, Some(&mut d2));
    assert!(w_of(&a) > 0);
    assert!(w_of(&b) > 0);
}

/// The pixels of p drawn at its size
fn draw(p: &gdk::Paintable) -> gtk4::cairo::ImageSurface {
    let (w, h) = (w_of(p), h_of(p));
    let snapshot = gtk4::Snapshot::new();
    p.snapshot(&snapshot, w as f64, h as f64);
    let node = snapshot.to_node().expect("a render node");
    let surface = gtk4::cairo::ImageSurface::create(gtk4::cairo::Format::ARgb32, w, h).expect("surface");
    let cr = gtk4::cairo::Context::new(&surface).expect("cairo context");
    node.draw(&cr);
    drop(cr);
    surface.flush();
    surface
}

fn colour() {
    if no_display() {
        return;
    }
    // SAFETY: a valid role and colour string
    assert!(unsafe { palette_set(pal("fg_text"), c"#ff0000".as_ptr()) } != 0);
    // a fraction bar: solid pixels
    let p = new(None, "\\frac{WWW}{WWW}", true, 40.0, None);
    let mut s = draw(&p);
    let (w, h, stride) = (s.width() as usize, s.height() as usize, s.stride() as usize);
    let (mut n_red, mut n_other) = (0, 0);
    {
        let data = s.data().expect("surface data");
        for y in 0..h {
            for x in 0..w {
                let o = y * stride + x * 4;
                let px = u32::from_ne_bytes([data[o], data[o + 1], data[o + 2], data[o + 3]]);
                if (px >> 24) != 0xff {
                    continue; // opaque pixels only
                }
                // red, give or take what the font rendering does to the edges
                // (antialiasing, subpixel order: #fe0000 on GitHub CI)
                let (r, g, b) = ((px >> 16) & 0xff, (px >> 8) & 0xff, px & 0xff);
                if r >= 0x80 && g <= 0x20 && b <= 0x20 {
                    n_red += 1;
                } else {
                    n_other += 1;
                }
            }
        }
    }
    assert!(n_red > 10);
    assert_eq!(n_other, 0);
    palette_reset();
}
