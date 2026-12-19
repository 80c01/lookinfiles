//! canvas_rough_draw: what a shape block draws into an image surface
//! (stroke, fills, colours of the palette, lines and arrows through their
//! points, pencil strokes, the hand-drawn style), the cairo state it
//! leaves, and the handles of a selected line. Run with the display tests
//! (palette from the theme).

use crate::support::app::gstr;
use crate::support::display::no_display;
use crate::support::{setenv, Suite};
use gtk4::cairo::ffi as cairo;
use lookin::canvas::canvas_doc::*;
use lookin::canvas::canvas_rough_draw::*;
use lookin::glib::{array_from, g_array_unref};
use lookin::theme::palette::palette_rgb;
use std::f64::consts::PI;
use std::ffi::c_int;
use std::ptr::null_mut;

pub const SUITE: Suite = Suite {
    name: "canvas_rough_draw",
    display: true,
    cases: &[
        ("nothing", nothing),
        ("rect", rect),
        ("colors", colors),
        ("shapes", shapes),
        ("points", points),
        ("handles", handles),
    ],
    init: Some(init),
    ..Suite::BASE
};

// PaletteRole (src/theme/palette.h)
const PAL_BG_VIEW: c_int = 2;
const PAL_FG: c_int = 17;
const PAL_FG_SUBTLE: c_int = 22;
const PAL_ACCENT: c_int = 24;
const PAL_FOCUS_RING: c_int = 28;
const PAL_ERROR: c_int = 30;
const PAL_WARNING: c_int = 31;
const PAL_SUCCESS: c_int = 32;

const SIZE: i32 = 100;

fn init() {
    setenv("LANGUAGE", "C");
}

struct Pic {
    surface: *mut cairo::cairo_surface_t,
    cr: *mut cairo::cairo_t,
}

impl Pic {
    fn new() -> Pic {
        // SAFETY: a new surface and its context
        unsafe {
            let surface = cairo::cairo_image_surface_create(cairo::FORMAT_A_RGB32, SIZE, SIZE);
            Pic { surface, cr: cairo::cairo_create(surface) }
        }
    }

    /// Pixel (x, y): alpha and colour (premultiplied, 0..255)
    fn pixel(&self, x: i32, y: i32) -> u32 {
        // SAFETY: (x, y) inside the surface
        unsafe {
            cairo::cairo_surface_flush(self.surface);
            let d = cairo::cairo_image_surface_get_data(self.surface);
            (d.add((y * cairo::cairo_image_surface_get_stride(self.surface) + 4 * x) as usize) as *const u32).read_unaligned()
        }
    }

    fn alpha(&self, x: i32, y: i32) -> u32 {
        self.pixel(x, y) >> 24
    }

    fn red(&self, x: i32, y: i32) -> u32 {
        (self.pixel(x, y) >> 16) & 0xff
    }

    fn empty(&self) -> bool {
        (0..SIZE).all(|y| (0..SIZE).all(|x| self.pixel(x, y) == 0))
    }

    fn painted(&self) -> i32 {
        (0..SIZE).map(|y| (0..SIZE).filter(|&x| self.pixel(x, y) != 0).count() as i32).sum()
    }

    fn line_width(&self) -> f64 {
        // SAFETY: the live context
        unsafe { cairo::cairo_get_line_width(self.cr) }
    }

    fn matrix(&self) -> cairo::cairo_matrix_t {
        let mut m = cairo::cairo_matrix_t { xx: 0.0, yx: 0.0, xy: 0.0, yy: 0.0, x0: 0.0, y0: 0.0 };
        // SAFETY: the live context
        unsafe { cairo::cairo_get_matrix(self.cr, &mut m) };
        m
    }

    fn context(&self) -> gtk4::cairo::Context {
        // SAFETY: the live context
        unsafe { gtk4::cairo::Context::from_raw_none(self.cr) }
    }

    fn draw(&self, b: *const CanvasBlock, w: i32, h: i32) {
        // SAFETY: a live block, its colour a C string, its points CanvasPoints
        unsafe {
            let b = &*b;
            let color = b.stroke_color;
            let shape = RoughShape {
                kind: b.kind,
                shape_type: b.shape_type,
                stroke_color: if color.is_null() { b"" } else { std::ffi::CStr::from_ptr(color).to_bytes() },
                fill_style: b.fill_style,
                stroke_width: b.stroke_width,
                rough: b.rough != 0,
                points: lookin::glib::array_items(b.points),
            };
            canvas_rough_draw_shape(&self.context(), &shape, w, h);
        }
    }
}

impl Drop for Pic {
    fn drop(&mut self) {
        // SAFETY: freed once
        unsafe {
            cairo::cairo_destroy(self.cr);
            cairo::cairo_surface_destroy(self.surface);
        }
    }
}

/// a and b within one step of 255 (cairo's rounding)
fn assert_near(a: u32, b: u32) {
    assert!((a as i32 - b as i32).abs() <= 1, "{a} vs {b}");
}

/// Expected premultiplied red of colour r at alpha a
fn red_of(r: f64, a: f64) -> u32 {
    (r * a * 255.0 + 0.5) as u32
}

fn rgb(role: c_int) -> (f64, f64, f64) {
    palette_rgb(role)
}

fn shape(doc: *mut CanvasDoc, ty: c_int, fill: c_int, rough: bool) -> *mut CanvasBlock {
    // SAFETY: a live document; the block's strings g_malloc'd
    unsafe {
        let b = canvas_doc_add_shape(doc, 0, 0, SIZE, SIZE, ty);
        (*b).fill_style = fill;
        (*b).rough = rough.into();
        (*b).stroke_width = 2;
        glib::ffi::g_free((*b).stroke_color.cast());
        (*b).stroke_color = gstr("fg");
        if !(*b).points.is_null() {
            glib::ffi::g_array_set_size((*b).points.cast(), 0);
        }
        b
    }
}

fn set_points(b: *mut CanvasBlock, xy: &[f64], n: usize) {
    let pts: Vec<CanvasPoint> = xy.chunks(2).take(n).map(|p| CanvasPoint { x: p[0], y: p[1] }).collect();
    // SAFETY: the block's array replaced by one of CanvasPoint
    unsafe {
        if !(*b).points.is_null() {
            g_array_unref((*b).points);
        }
        (*b).points = array_from(&pts);
    }
}

fn handles_of(p: &Pic, b: *const CanvasBlock, w: i32, h: i32, active: i32) {
    // SAFETY: a live block, its points CanvasPoints
    let points = unsafe { lookin::glib::array_items((*b).points) };
    canvas_rough_draw_line_handles(&p.context(), points, w, h, active);
}

fn doc_free(doc: *mut CanvasDoc) {
    // SAFETY: a document freed once
    unsafe { canvas_doc_free(doc) };
}

fn nothing() {
    if no_display() {
        return;
    }
    let doc = canvas_doc_new();
    let p = Pic::new();
    // SAFETY: a live document, a C string
    let text = unsafe { canvas_doc_add_text(doc, 0, 0, SIZE, c"text".as_ptr()) };
    p.draw(text, SIZE, SIZE);
    let b = shape(doc, CANVAS_SHAPE_RECT, CANVAS_FILL_SOLID, false);
    // No points: no handles
    canvas_rough_draw_line_handles(&p.context(), &[], SIZE, SIZE, 0);
    // Too small inside its padding of 6 on each side: 14 wide is 2 inside
    p.draw(b, 14, SIZE);
    p.draw(b, SIZE, 14);
    assert!(p.empty());
    p.draw(b, 15, SIZE);
    assert!(!p.empty());
    drop(p);
    doc_free(doc);
}

fn rect() {
    if no_display() {
        return;
    }
    let doc = canvas_doc_new();
    let (r, _, _) = rgb(PAL_FG);
    // Clean, no fill: a stroke 6 in from the sides, the inside empty
    let p = Pic::new();
    let b = shape(doc, CANVAS_SHAPE_RECT, CANVAS_FILL_NONE, false);
    p.draw(b, SIZE, SIZE);
    assert_near(p.alpha(6, 50), red_of(1.0, 0.95));
    assert_near(p.alpha(50, 93), red_of(1.0, 0.95));
    assert_eq!(p.alpha(4, 50), 0);
    assert_eq!(p.alpha(50, 50), 0);
    assert_near(p.red(6, 50), red_of(r, 0.95));
    // The state left: the stroke width, round caps and joins
    assert_eq!(p.line_width(), 2.0);
    // SAFETY: the live context
    unsafe {
        assert_eq!(cairo::cairo_get_line_cap(p.cr), cairo::LINE_CAP_ROUND);
        assert_eq!(cairo::cairo_get_line_join(p.cr), cairo::LINE_JOIN_ROUND);
    }
    drop(p);
    // SAFETY: the document's block
    let bm = unsafe { &mut *b };
    // No stroke width: 2; a width of 5
    let p = Pic::new();
    bm.stroke_width = 0;
    p.draw(b, SIZE, SIZE);
    assert_eq!(p.line_width(), 2.0);
    bm.stroke_width = 5;
    p.draw(b, SIZE, SIZE);
    assert_eq!(p.line_width(), 5.0);
    drop(p);
    // Solid fill: the inside at 0.20
    let p = Pic::new();
    bm.stroke_width = 2;
    bm.fill_style = CANVAS_FILL_SOLID;
    p.draw(b, SIZE, SIZE);
    assert_near(p.alpha(50, 50), red_of(1.0, 0.20));
    drop(p);
    // Sketch fill: lines 8 apart at 0.45, some of the inside left empty
    let p = Pic::new();
    bm.fill_style = CANVAS_FILL_SKETCH;
    p.draw(b, SIZE, SIZE);
    let (mut drawn, mut blank) = (0, 0);
    for x in 20..80 {
        if p.alpha(x, 50) != 0 {
            drawn += 1;
        } else {
            blank += 1;
        }
    }
    assert!(drawn > 5);
    assert!(blank > 20);
    // Every 8 pixels along a row, the same
    for x in 20..72 {
        assert_eq!(p.alpha(x, 50), p.alpha(x + 8, 50));
    }
    drop(p);
    doc_free(doc);
}

fn colors() {
    if no_display() {
        return;
    }
    let cases: [(Option<&str>, c_int); 11] = [
        (Some("accent"), PAL_ACCENT),
        (Some("@accent"), PAL_ACCENT),
        (Some("danger"), PAL_ERROR),
        (Some("error"), PAL_ERROR),
        (Some("warning"), PAL_WARNING),
        (Some("success"), PAL_SUCCESS),
        (Some("muted"), PAL_FG_SUBTLE),
        (Some("@fg_subtle"), PAL_FG_SUBTLE),
        (Some("bogus"), PAL_FG),
        (Some(""), PAL_FG),
        (None, PAL_FG),
    ];
    let doc = canvas_doc_new();
    let b = shape(doc, CANVAS_SHAPE_RECT, CANVAS_FILL_NONE, false);
    for (name, role) in cases {
        // SAFETY: the block's string field, g_malloc'd
        unsafe {
            glib::ffi::g_free((*b).stroke_color.cast());
            (*b).stroke_color = name.map_or(null_mut(), gstr);
        }
        let p = Pic::new();
        p.draw(b, SIZE, SIZE);
        let (r, g, bl) = rgb(role);
        let (mut sr, mut sg, mut sb, mut sa) = (0.0, 0.0, 0.0, 0.0);
        // SAFETY: the live context's source
        unsafe { cairo::cairo_pattern_get_rgba(cairo::cairo_get_source(p.cr), &mut sr, &mut sg, &mut sb, &mut sa) };
        assert!((sr - r).abs() <= 1e-9);
        assert!((sg - g).abs() <= 1e-9);
        assert!((sb - bl).abs() <= 1e-9);
        assert!((sa - 0.95).abs() <= 1e-9);
    }
    doc_free(doc);
}

fn shapes() {
    if no_display() {
        return;
    }
    let doc = canvas_doc_new();
    // Ellipse: through the middles of the sides, not the corners
    let p = Pic::new();
    let b = shape(doc, CANVAS_SHAPE_ELLIPSE, CANVAS_FILL_NONE, false);
    p.draw(b, SIZE, SIZE);
    assert!(p.alpha(50, 6) > 100);
    assert!(p.alpha(6, 50) > 100);
    assert_eq!(p.alpha(8, 8), 0);
    // Its scale undone
    let m = p.matrix();
    assert_eq!(m.xx, 1.0);
    assert_eq!(m.x0, 0.0);
    drop(p);
    // On a moved context: moved back as it was
    let p = Pic::new();
    // SAFETY: the live context
    unsafe { cairo::cairo_translate(p.cr, 10.0, 5.0) };
    p.draw(b, SIZE - 10, SIZE - 5);
    let m = p.matrix();
    assert_eq!(m.x0, 10.0);
    assert_eq!(m.y0, 5.0);
    assert_eq!(m.yy, 1.0);
    // SAFETY: the document's block
    unsafe { (*b).rough = 1 };
    p.draw(b, SIZE - 10, SIZE - 5);
    let m = p.matrix();
    assert_eq!(m.x0, 10.0);
    assert_eq!(m.xx, 1.0);
    // SAFETY: the document's block
    unsafe { (*b).rough = 0 };
    drop(p);
    // Diamond: closed (its last side drawn up to the top)
    let p = Pic::new();
    let b = shape(doc, CANVAS_SHAPE_DIAMOND, CANVAS_FILL_NONE, false);
    p.draw(b, SIZE, SIZE);
    assert!(p.alpha(28, 28) > 100);
    assert!(p.alpha(72, 72) > 100);
    assert_eq!(p.alpha(50, 50), 0);
    drop(p);
    // Line without points: the diagonal of the block; an arrow, its head
    let (line, arrow) = (Pic::new(), Pic::new());
    let b = shape(doc, CANVAS_SHAPE_LINE, CANVAS_FILL_NONE, false);
    line.draw(b, SIZE, SIZE);
    // SAFETY: the document's block
    unsafe { (*b).shape_type = CANVAS_SHAPE_ARROW };
    arrow.draw(b, SIZE, SIZE);
    assert!(line.alpha(50, 50) > 100);
    assert!(arrow.alpha(50, 50) > 100);
    assert!(arrow.painted() > line.painted() + 20);
    drop(line);
    drop(arrow);
    // Rough: not the clean drawing
    let (clean, rough) = (Pic::new(), Pic::new());
    let b = shape(doc, CANVAS_SHAPE_RECT, CANVAS_FILL_NONE, false);
    clean.draw(b, SIZE, SIZE);
    // SAFETY: the document's block
    unsafe { (*b).rough = 1 };
    rough.draw(b, SIZE, SIZE);
    // SAFETY: two surfaces of the same size
    unsafe {
        cairo::cairo_surface_flush(clean.surface);
        cairo::cairo_surface_flush(rough.surface);
        let n = (cairo::cairo_image_surface_get_stride(clean.surface) * SIZE) as usize;
        let a = std::slice::from_raw_parts(cairo::cairo_image_surface_get_data(clean.surface), n);
        let c = std::slice::from_raw_parts(cairo::cairo_image_surface_get_data(rough.surface), n);
        assert_ne!(a, c);
    }
    drop(clean);
    drop(rough);
    doc_free(doc);
}

fn at(r: f64, a: f64, sign: f64) -> (i32, i32) {
    ((84.0 + r * a.cos()) as i32, (50.0 + sign * r * a.sin()) as i32)
}

fn points() {
    if no_display() {
        return;
    }
    let doc = canvas_doc_new();
    // Two points on a row: a level line through the middle, 16 in from the
    // sides (the box of the points fills the block)
    const FLAT: [f64; 4] = [0.0, 10.0, 10.0, 10.0];
    let p = Pic::new();
    let b = shape(doc, CANVAS_SHAPE_LINE, CANVAS_FILL_NONE, false);
    set_points(b, &FLAT, 2);
    p.draw(b, SIZE, SIZE);
    assert!(p.alpha(20, 50) > 100);
    assert!(p.alpha(82, 50) > 100);
    assert_eq!(p.alpha(12, 50), 0);
    assert_eq!(p.alpha(50, 45), 0);
    assert_eq!(p.alpha(8, 8), 0); // not the diagonal
    drop(p);
    // One point: the diagonal
    let p = Pic::new();
    set_points(b, &FLAT, 1);
    p.draw(b, SIZE, SIZE);
    assert!(p.alpha(8, 8) > 100);
    drop(p);
    // The arrow's head at the end of the line, 12 long (6 times the width,
    // 10 at least, 24 at most), 0.85 half-turn back from it
    let p = Pic::new();
    set_points(b, &FLAT, 2);
    // SAFETY: the document's block
    let bm = unsafe { &mut *b };
    bm.shape_type = CANVAS_SHAPE_ARROW;
    p.draw(b, SIZE, SIZE);
    let a = PI * 0.85;
    let (hx, hy1) = at(9.0, a, 1.0);
    let (_, hy2) = at(9.0, a, -1.0);
    assert!(p.alpha(hx, hy1) > 60);
    assert!(p.alpha(hx, hy2) > 60);
    let (x, y) = at(16.0, a, -1.0);
    assert_eq!(p.alpha(x, y), 0);
    drop(p);
    let p = Pic::new();
    bm.stroke_width = 8; // 48: 24
    p.draw(b, SIZE, SIZE);
    let (x, y) = at(22.0, a, 1.0);
    assert!(p.alpha(x, y) > 60);
    let (x, y) = at(29.0, a, 1.0);
    assert_eq!(p.alpha(x, y), 0);
    drop(p);
    let p = Pic::new();
    bm.stroke_width = 4; // 24: 24
    p.draw(b, SIZE, SIZE);
    let round = |r: f64| ((84.0 + r * a.cos()).round() as i32, (50.0 + r * a.sin()).round() as i32);
    let (x, y) = round(23.5);
    assert!(p.alpha(x, y) > 60);
    let (x, y) = round(28.0);
    assert_eq!(p.alpha(x, y), 0);
    drop(p);
    bm.stroke_width = 2;
    // Pencil stroke: from its first point to its last, through the middles
    const PENCIL: [f64; 6] = [0.0, 0.0, 10.0, 0.0, 10.0, 10.0];
    let p = Pic::new();
    bm.shape_type = CANVAS_SHAPE_FREEHAND;
    set_points(b, &PENCIL, 3);
    p.draw(b, SIZE, SIZE);
    assert!(p.alpha(17, 16) > 100);
    assert!(p.alpha(83, 80) > 100); // the last segment, to the end
    assert!(p.alpha(50, 16) > 100);
    assert_eq!(p.alpha(16, 83), 0);
    drop(p);
    doc_free(doc);
}

fn handles() {
    if no_display() {
        return;
    }
    let doc = canvas_doc_new();
    let (fr, _, _) = rgb(PAL_FOCUS_RING);
    let (br, _, _) = rgb(PAL_BG_VIEW);
    const FLAT: [f64; 4] = [0.0, 10.0, 10.0, 10.0];
    let b = shape(doc, CANVAS_SHAPE_LINE, CANVAS_FILL_NONE, false);
    // Fewer than two points: none
    let p = Pic::new();
    set_points(b, &FLAT, 1);
    handles_of(&p, b, SIZE, SIZE, 0);
    assert!(p.empty());
    drop(p);
    // A dot on each point (the active one filled with the focus colour, the
    // other with the background), a fainter one in the middle
    let p = Pic::new();
    set_points(b, &FLAT, 2);
    handles_of(&p, b, SIZE, SIZE, 1);
    assert_eq!(p.alpha(16, 50), 255);
    assert_near(p.red(16, 50), red_of(br, 1.0));
    assert_near(p.red(84, 50), red_of(fr, 1.0));
    assert_near(p.alpha(50, 50), red_of(1.0, 0.45));
    assert_eq!(p.line_width(), 1.5);
    drop(p);
    // None active; a short segment (under 32): no middle dot
    let p = Pic::new();
    handles_of(&p, b, 60, SIZE, -1);
    assert_near(p.red(16, 50), red_of(br, 1.0));
    assert_near(p.red(44, 50), red_of(br, 1.0));
    assert_eq!(p.alpha(30, 50), 0);
    drop(p);
    doc_free(doc);
}
