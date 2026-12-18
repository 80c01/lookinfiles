//! Unit tests of math_paintable (rust/lookin/src/markup/math_paintable.rs):
//! the size of a formula (larger with the text size, a display fraction
//! taller than an inline one, a subscript going under the baseline: the
//! descent), the flags (static size), an empty formula, the drawing in the
//! palette's text colour, a view's Pango context or none. Needs a display:
//! skipped without one.

use crate::support::display::no_display;
use crate::support::{cstr, setenv, Suite};
use gtk4::gdk::ffi as gdk;
use gtk4::ffi as g;
use gtk4::glib::gobject_ffi as gobject;
use lookin::markup::math_paintable::math_paintable_new;
use lookin::theme::palette::{palette_reset, palette_set, ROLES};
use std::ffi::{c_int, CStr};
use std::ptr::null_mut;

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

/// A new paintable of tex (NULL context: the default one)
fn new(pc: *mut gtk4::pango::ffi::PangoContext, tex: &str, display: bool, size: f64, descent: Option<&mut c_int>) -> *mut gdk::GdkPaintable {
    let t = cstr(tex);
    // SAFETY: NULL or a live context, a C string, NULL or an int location
    unsafe { math_paintable_new(pc, t.as_ptr(), display.into(), size, descent.map_or(null_mut(), |d| d as *mut c_int)) }
}

fn w_of(p: *mut gdk::GdkPaintable) -> i32 {
    // SAFETY: a live paintable
    unsafe { gdk::gdk_paintable_get_intrinsic_width(p) }
}

fn h_of(p: *mut gdk::GdkPaintable) -> i32 {
    // SAFETY: a live paintable
    unsafe { gdk::gdk_paintable_get_intrinsic_height(p) }
}

fn unref<T>(p: *mut T) {
    // SAFETY: a reference the case holds
    unsafe { gobject::g_object_unref(p.cast()) };
}

fn sizes() {
    if no_display() {
        return;
    }
    let (mut d_small, mut d_big) = (-1, -1);
    let small = new(null_mut(), "x^2 + y", false, 10.0, Some(&mut d_small));
    let big = new(null_mut(), "x^2 + y", false, 30.0, Some(&mut d_big));
    // SAFETY: a live GObject; its type name is static
    let name = unsafe { CStr::from_ptr(gobject::g_type_name_from_instance(small.cast())) };
    assert_eq!(name.to_str(), Ok("MathPaintable"));
    assert!(w_of(big) > w_of(small));
    assert!(h_of(big) > h_of(small));
    assert!(d_small >= 1);
    // SAFETY: a live paintable
    assert_eq!(unsafe { gdk::gdk_paintable_get_flags(small) }, gdk::GDK_PAINTABLE_STATIC_SIZE);
    unref(small);
    unref(big);

    let (mut d_inline, mut d_display) = (0, 0);
    let inl = new(null_mut(), "\\frac{a+b}{c}", false, 16.0, Some(&mut d_inline));
    let disp = new(null_mut(), "\\frac{a+b}{c}", true, 16.0, Some(&mut d_display));
    assert!(h_of(disp) > h_of(inl));
    assert!(d_display > d_inline);
    unref(inl);
    unref(disp);

    let (mut d_plain, mut d_sub) = (0, 0);
    let plain = new(null_mut(), "a", false, 16.0, Some(&mut d_plain));
    let sub = new(null_mut(), "a_{i_j}", false, 16.0, Some(&mut d_sub));
    assert!(d_sub > d_plain);
    unref(plain);
    unref(sub);

    // Nothing: the smallest box (1 px wide plus padding), descent untouched NULL
    let empty = new(null_mut(), "", false, 16.0, None);
    assert!(w_of(empty) >= 1);
    assert!(w_of(empty) <= 4);
    assert!(h_of(empty) >= 1);
    unref(empty);
}

fn context() {
    if no_display() {
        return;
    }
    // SAFETY: GTK is started; the label's floating reference is sunk
    let label = unsafe {
        let l = g::gtk_label_new(c"x".as_ptr());
        gobject::g_object_ref_sink(l.cast());
        l
    };
    let (mut d1, mut d2) = (0, 0);
    // SAFETY: a live widget
    let pc = unsafe { g::gtk_widget_get_pango_context(label) };
    let a = new(pc, "\\sqrt[3]{x}", true, 14.0, Some(&mut d1));
    let b = new(null_mut(), "\\sqrt[3]{x}", true, 14.0, Some(&mut d2));
    assert!(w_of(a) > 0);
    assert!(w_of(b) > 0);
    unref(a);
    unref(b);
    unref(label);
}

/// The pixels of p drawn at its size
fn draw(p: *mut gdk::GdkPaintable) -> gtk4::cairo::ImageSurface {
    let (w, h) = (w_of(p), h_of(p));
    // SAFETY: a live paintable; the node is drawn then released
    unsafe {
        let snapshot = g::gtk_snapshot_new();
        gdk::gdk_paintable_snapshot(p, snapshot.cast(), w as f64, h as f64);
        let node = g::gtk_snapshot_free_to_node(snapshot);
        assert!(!node.is_null());
        let surface = gtk4::cairo::ImageSurface::create(gtk4::cairo::Format::ARgb32, w, h).expect("surface");
        let cr = gtk4::cairo::Context::new(&surface).expect("cairo context");
        gtk4::gsk::ffi::gsk_render_node_draw(node, cr.to_raw_none());
        drop(cr);
        gtk4::gsk::ffi::gsk_render_node_unref(node);
        surface.flush();
        surface
    }
}

fn colour() {
    if no_display() {
        return;
    }
    // SAFETY: a valid role and colour string
    assert!(unsafe { palette_set(pal("fg_text"), c"#ff0000".as_ptr()) } != 0);
    // a fraction bar: solid pixels
    let p = new(null_mut(), "\\frac{WWW}{WWW}", true, 40.0, None);
    let mut s = draw(p);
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
    unref(p);
    palette_reset();
}
