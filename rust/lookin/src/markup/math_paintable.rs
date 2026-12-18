//! TeX formulas laid out and drawn as paintables (src/markup/math_paintable.h)
//!
//! A formula of tex_math (its TexNode tree) laid out as TeX does into boxes
//! of drawing operations around a baseline, then drawn by a GdkPaintable
//! with Pango and Cairo in the text colour of the palette.

use crate::glib::GPtrArray;
use crate::markup::tex_math::{tex_math_parse, tex_node_class, tex_node_free, TexNode};
use crate::theme::fonts::{fonts_family, fonts_math_family};
use crate::theme::palette::{palette_rgb, PAL_FG_TEXT};
use gtk4::cairo::ffi as cairo;
use gtk4::gdk;
use gtk4::glib;
use gtk4::glib::translate::{IntoGlibPtr, ToGlibPtr};
use gtk4::pango::ffi as pango;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;

// (untyped, as the other modules declare them)
extern "C" {
    fn pango_cairo_show_layout(cr: *mut c_void, layout: *mut c_void);
    fn pango_cairo_font_map_get_default() -> *mut c_void;
}

use crate::theme::fonts::FONT_CODE;
const PANGO_SCALE: f64 = gtk4::pango::ffi::PANGO_SCALE as f64;

// TexKind
const ROW: c_int = 0;
const ATOM: c_int = 1;
const FRAC: c_int = 2;
const SQRT: c_int = 3;
const SCRIPTS: c_int = 4;
const FENCED: c_int = 5;
const ACCENT: c_int = 6;
const TABLE: c_int = 7;
const SPACE: c_int = 8;
const BOX: c_int = 9;
// TexClass
const ORD: c_int = 0;
const OP: c_int = 1;
const BIN: c_int = 2;
const REL: c_int = 3;
const OPEN: c_int = 4;
const CLOSE: c_int = 5;
const PUNCT: c_int = 6;
// TexFont
const FONT_ITALIC: c_uint = 1;
const FONT_BOLD: c_uint = 2;
const FONT_MONO: c_uint = 4;
// TexLimits
const LIMITS_DISPLAY: c_int = 1;
const LIMITS_ALWAYS: c_int = 2;
// TexFracStyle
const FRAC_DISPLAY: c_int = 1;
const FRAC_TEXT: c_int = 2;
const FRAC_NO_BAR: c_int = 3;
// TexAccent
const ACCENT_GLYPH: c_int = 0;
const ACCENT_WIDE: c_int = 1;
const ACCENT_OVERLINE: c_int = 2;
const ACCENT_UNDERLINE: c_int = 3;
const ACCENT_VEC: c_int = 4;
const ACCENT_RIGHTARROW: c_int = 5;
const ACCENT_LEFTARROW: c_int = 6;
const ACCENT_OVERBRACE: c_int = 7;
const ACCENT_UNDERBRACE: c_int = 8;
// TexBoxStyle
const BOX_PHANTOM: c_int = 1;
// TexTableStyle
const TABLE_ALIGNED: c_int = 1;

/// The fields of TexNode (tex_math.h), read as math_paintable.c did
#[repr(C)]
struct Node {
    kind: c_int,
    cls: c_int,
    font: c_uint,
    text: *mut c_char,
    left: *mut c_char,
    right: *mut c_char,
    body: *mut Node,
    under: *mut Node,
    over: *mut Node,
    items: *mut GPtrArray,
    big: c_int,
    delim: c_int,
    limits: c_int,
    style: c_int,
    em: f64,
}

unsafe fn node<'a>(p: *const Node) -> Option<&'a Node> {
    p.as_ref()
}

unsafe fn items<'a>(a: *const GPtrArray) -> &'a [*mut Node] {
    crate::glib::ptr_array_items::<Node>(a)
}

unsafe fn text_bytes<'a>(p: *const c_char) -> &'a [u8] {
    if p.is_null() {
        b""
    } else {
        CStr::from_ptr(p).to_bytes()
    }
}

// --- Boxes: drawing operations around a baseline (y = 0, down positive) ---

#[derive(Clone)]
pub enum OpKind {
    /// layout with its baseline at (x, y), scaled by sx, sy from there
    Text(Layout),
    /// from (x, y) to (x2, y2), wide wide
    Line,
}

#[derive(Clone)]
pub struct Op {
    kind: OpKind,
    baseline: f64, // Text: of the layout, from its top
    x: f64,
    y: f64,
    x2: f64,
    y2: f64,
    sx: f64,
    sy: f64,
    wide: f64,
}

/// A PangoLayout reference
pub struct Layout(*mut pango::PangoLayout);

impl Clone for Layout {
    fn clone(&self) -> Self {
        // SAFETY: a live layout
        unsafe { glib::gobject_ffi::g_object_ref(self.0.cast()) };
        Layout(self.0)
    }
}

impl Drop for Layout {
    fn drop(&mut self) {
        // SAFETY: the reference this value holds
        unsafe { glib::gobject_ffi::g_object_unref(self.0.cast()) };
    }
}

impl Op {
    fn text(layout: Layout, baseline: f64) -> Op {
        Op { kind: OpKind::Text(layout), baseline, x: 0.0, y: 0.0, x2: 0.0, y2: 0.0, sx: 1.0, sy: 1.0, wide: 0.0 }
    }
}

#[derive(Default)]
struct MBox {
    ops: Vec<Op>,
    w: f64,
    asc: f64,
    desc: f64,
}

impl MBox {
    /// Move the operations of src into self, shifted by dx, dy
    fn put(&mut self, src: MBox, dx: f64, dy: f64) {
        for mut op in src.ops {
            op.x += dx;
            op.y += dy;
            op.x2 += dx;
            op.y2 += dy;
            self.ops.push(op);
        }
    }

    fn line(&mut self, x: f64, y: f64, x2: f64, y2: f64, wide: f64) {
        self.ops.push(Op { kind: OpKind::Line, baseline: 0.0, x, y, x2, y2, sx: 0.0, sy: 0.0, wide });
    }
}

// --- Layout context ---

#[derive(Clone, Copy)]
struct Ctx {
    pc: *mut pango::PangoContext,
    base: f64,     // text size in pixels
    level: i32,    // 0 text, 1 script, 2 scriptscript
    display: bool,
    stretch: f64,  // height of the \middle delimiters of the enclosing \left \right, or 0
}

impl Ctx {
    fn size(&self) -> f64 {
        // TeX's 0.7 and 0.5, a little larger: legible at interface sizes
        self.base * (if self.level <= 0 { 1.0 } else if self.level == 1 { 0.75 } else { 0.6 })
    }

    fn script(&self) -> Ctx {
        Ctx { level: (self.level + 1).min(2), display: false, stretch: 0.0, ..*self }
    }

    /// The math axis (fraction bars, centre of delimiters) above the baseline
    fn axis(&self) -> f64 {
        0.25 * self.size()
    }

    /// Rule thickness
    fn rule(&self) -> f64 {
        1.0f64.max(0.055 * self.size())
    }
}

fn fmax(a: f64, b: f64) -> f64 {
    if a > b {
        a
    } else {
        b
    }
}

fn fmin(a: f64, b: f64) -> f64 {
    if a < b {
        a
    } else {
        b
    }
}

fn clamp(x: f64, lo: f64, hi: f64) -> f64 {
    if x > hi {
        hi
    } else if x < lo {
        lo
    } else {
        x
    }
}

// --- Text ---

unsafe fn text_layout(c: &Ctx, text: *const c_char, font: c_uint, size: f64) -> Layout {
    let l = pango::pango_layout_new(c.pc);
    let fd = pango::pango_font_description_new();
    pango::pango_font_description_set_family(fd, if font & FONT_MONO != 0 { fonts_family(FONT_CODE) } else {
        fonts_math_family()
    });
    pango::pango_font_description_set_absolute_size(fd, fmax(size, 1.0) * PANGO_SCALE);
    if font & FONT_ITALIC != 0 {
        pango::pango_font_description_set_style(fd, pango::PANGO_STYLE_ITALIC);
    }
    if font & FONT_BOLD != 0 {
        pango::pango_font_description_set_weight(fd, pango::PANGO_WEIGHT_BOLD);
    }
    pango::pango_layout_set_font_description(l, fd);
    pango::pango_font_description_free(fd);
    pango::pango_layout_set_text(l, text, -1);
    Layout(l)
}

/// Ink of a layout around its baseline: top (negative up), bottom, left, right
struct Ink {
    top: f64,
    bottom: f64,
    left: f64,
    right: f64,
    advance: f64,
    baseline: f64,
}

unsafe fn layout_ink(l: &Layout) -> Ink {
    let mut ink: pango::PangoRectangle = std::mem::zeroed();
    let mut logical: pango::PangoRectangle = std::mem::zeroed();
    pango::pango_layout_get_extents(l.0, &mut ink, &mut logical);
    let baseline = pango::pango_layout_get_baseline(l.0) as f64 / PANGO_SCALE;
    let advance = logical.width as f64 / PANGO_SCALE;
    if ink.width <= 0 || ink.height <= 0 {
        Ink { top: 0.0, bottom: 0.0, left: 0.0, right: advance, advance, baseline }
    } else {
        Ink { top: ink.y as f64 / PANGO_SCALE - baseline,
              bottom: (ink.y + ink.height) as f64 / PANGO_SCALE - baseline,
              left: (ink.x - logical.x) as f64 / PANGO_SCALE,
              right: (ink.x + ink.width - logical.x) as f64 / PANGO_SCALE,
              advance,
              baseline }
    }
}

/// Text on the baseline; italic letters keep their overhang (italic correction)
unsafe fn text_box(c: &Ctx, text: *const c_char, font: c_uint, size: f64) -> MBox {
    let l = text_layout(c, text, font, size);
    let ink = layout_ink(&l);
    MBox { ops: vec![Op::text(l, ink.baseline)], w: fmax(ink.advance, ink.right), asc: fmax(0.0, -ink.top),
           desc: fmax(0.0, ink.bottom) }
}

/// Text whose ink is centred on the axis, stretched to height (0: natural)
unsafe fn centred_box(c: &Ctx, text: *const c_char, size: f64, height: f64) -> MBox {
    let mut b = MBox::default();
    if text.is_null() || *text == 0 {
        b.w = 0.1 * c.size();
        return b;
    }
    let l = text_layout(c, text, 0, size);
    let ink = layout_ink(&l);
    let h = ink.bottom - ink.top;
    let sy = if height > 0.0 && h > 0.0 && height > h * 1.05 { height / h } else { 1.0 };
    let sx = fmin(1.0 + (sy - 1.0) * 0.18, 1.8);
    let centre = (ink.top + ink.bottom) / 2.0;
    let mut op = Op::text(l, ink.baseline);
    op.sx = sx;
    op.sy = sy;
    op.y = -c.axis() - sy * centre;
    b.w = sx * fmax(ink.advance, ink.right);
    b.asc = fmax(0.0, -(op.y + sy * ink.top));
    b.desc = fmax(0.0, op.y + sy * ink.bottom);
    b.ops.push(op);
    b
}

fn contains(hay: &[u8], needle: &str) -> bool {
    let n = needle.as_bytes();
    hay.windows(n.len()).any(|w| w == n)
}

unsafe fn is_integral(text: *const c_char) -> bool {
    if text.is_null() {
        return false;
    }
    let t = text_bytes(text);
    contains(t, "∫") || contains(t, "∮") || contains(t, "∬") || contains(t, "∭") || contains(t, "∯")
}

unsafe fn atom_box(c: &Ctx, n: &Node) -> MBox {
    let s = c.size();
    if n.delim != 0 {
        const BIG: [f64; 4] = [1.2, 1.8, 2.4, 3.0];
        let height = if n.big > 0 { s * BIG[(n.big.clamp(1, 4) - 1) as usize] } else { c.stretch };
        return centred_box(c, n.text, s, height);
    }
    if n.big != 0 {
        // Integrals are short in text fonts: stretched to their TeX height
        if is_integral(n.text) {
            return centred_box(c, n.text, s * (if c.display { 1.4 } else { 1.1 }),
                               s * (if c.display { 2.2 } else { 1.35 }));
        }
        return centred_box(c, n.text, s * (if c.display { 1.45 } else { 1.1 }), 0.0);
    }
    text_box(c, n.text, n.font, s)
}

// --- Rows ---

/// Space between two classes in mu (1/18 em); negative: not in scripts
fn mu_space(l: c_int, r: c_int) -> i32 {
    const TABLE: [[i8; 8]; 8] = [
        //  ORD  OP  BIN  REL OPEN CLOSE PUNCT INNER
        [0, 3, -4, -5, 0, 0, 0, -3],         // ORD
        [3, 3, 0, -5, 0, 0, 0, -3],          // OP
        [-4, -4, 0, 0, -4, 0, 0, -4],        // BIN
        [-5, -5, 0, 0, -5, 0, 0, -5],        // REL
        [0, 0, 0, 0, 0, 0, 0, 0],            // OPEN
        [0, 3, -4, -5, 0, 0, 0, -3],         // CLOSE
        [-3, -3, 0, -3, -3, -3, -3, -3],     // PUNCT
        [-3, 3, -4, -5, -3, 0, -3, -3],      // INNER
    ];
    TABLE[(l & 7) as usize][(r & 7) as usize] as i32
}

/// A row; after_ord: as if an ordinary atom came before (an aligned
/// column after &, so that "&= b" spaces its relation)
unsafe fn row_box(c: &Ctx, list: *const GPtrArray, after_ord: bool) -> MBox {
    let mut b = MBox::default();
    let list = if list.is_null() { &[][..] } else { items(list) };
    let n = list.len();
    let mut cls = vec![0 as c_int; n + 1];
    // Classes, binary operators without operands made ordinary
    let mut prev: c_int = if after_ord { ORD } else { -1 };
    for i in 0..n {
        let item = &*list[i];
        if item.kind == SPACE {
            cls[i] = ORD;
            continue;
        }
        cls[i] = tex_node_class(list[i] as *const TexNode);
        if cls[i] == BIN && (prev < 0 || prev == BIN || prev == OP || prev == REL || prev == OPEN || prev == PUNCT) {
            cls[i] = ORD;
        }
        if (cls[i] == REL || cls[i] == CLOSE || cls[i] == PUNCT) && prev == BIN {
            // the previous binary operator had no right operand
            for j in (0..i).rev() {
                if (*list[j]).kind == SPACE {
                    continue;
                }
                cls[j] = ORD;
                break;
            }
        }
        prev = cls[i];
    }
    // A binary operator at the end has no right operand
    for j in (0..n).rev() {
        if (*list[j]).kind == SPACE {
            continue;
        }
        if cls[j] == BIN {
            cls[j] = ORD;
        }
        break;
    }

    let mut x = 0.0;
    let mu = c.size() / 18.0;
    prev = if after_ord { ORD } else { -1 };
    for i in 0..n {
        let item = &*list[i];
        if item.kind != SPACE && prev >= 0 {
            let mut space = mu_space(prev, cls[i]);
            if space < 0 {
                space = if c.level > 0 { 0 } else { -space };
            }
            x += space as f64 * mu;
        }
        let child = layout_node(c, list[i]);
        let w = child.w;
        b.asc = fmax(b.asc, child.asc);
        b.desc = fmax(b.desc, child.desc);
        b.put(child, x, 0.0);
        x += w;
        if item.kind != SPACE {
            prev = cls[i];
        }
    }
    b.w = fmax(x, 0.0);
    b
}

// --- Structures ---

unsafe fn frac_box(c: &Ctx, n: &Node) -> MBox {
    let display = n.style == FRAC_DISPLAY || (n.style != FRAC_TEXT && c.display);
    let mut child = *c;
    child.stretch = 0.0;
    if display {
        child.display = false;
    } else {
        child = c.script();
    }
    let (s, t, a) = (c.size(), c.rule(), c.axis());
    let num = layout_node(&child, n.body);
    let den = layout_node(&child, n.under);
    let pad = 0.12 * s;
    let w = fmax(num.w, den.w) + 2.0 * pad;
    let mut num_shift;
    let mut den_shift;
    let mut b = MBox::default();
    if n.style == FRAC_NO_BAR {
        num_shift = fmax(if display { 0.68 * s } else { 0.44 * s }, num.desc + 0.1 * s);
        den_shift = fmax(if display { 0.69 * s } else { 0.35 * s }, den.asc);
        let clearance = if display { 7.0 * t } else { 3.0 * t };
        let gap = (num_shift - num.desc) - (den.asc - den_shift);
        if gap < clearance {
            num_shift += (clearance - gap) / 2.0;
            den_shift += (clearance - gap) / 2.0;
        }
    } else {
        let gap = if display { fmax(3.0 * t, 0.15 * s) } else { fmax(t, 0.08 * s) };
        num_shift = fmax(if display { 0.68 * s } else { 0.39 * s }, a + t / 2.0 + gap + num.desc);
        den_shift = fmax(if display { 0.69 * s } else { 0.34 * s }, -a + t / 2.0 + gap + den.asc);
        b.line(pad / 2.0, -a, w - pad / 2.0, -a, t);
    }
    b.w = w;
    b.asc = fmax(num_shift + num.asc, a + t);
    b.desc = fmax(den_shift + den.desc, 0.0);
    let (nw, dw) = (num.w, den.w);
    b.put(num, (w - nw) / 2.0, -num_shift);
    b.put(den, (w - dw) / 2.0, den_shift);
    b
}

unsafe fn sqrt_box(c: &Ctx, n: &Node) -> MBox {
    let mut inner = *c;
    inner.stretch = 0.0;
    let (s, t) = (c.size(), c.rule());
    let body = layout_node(&inner, n.body);
    let clearance = t + (if c.display { 0.15 } else { 0.08 }) * s;
    let top = -(fmax(body.asc, 0.45 * s) + clearance + t / 2.0);
    let bottom = fmax(body.desc, 0.0) + 0.05 * s;
    let h = bottom - top;
    let hook = fmin(h, 1.0 * s);
    let slope = clamp(h * 0.2, 0.25 * s, 0.6 * s);

    // The index, then the sign after it
    let mut index = None;
    let mut x0 = 0.05 * s;
    if !n.under.is_null() {
        let mut small = *c;
        small.level = 2;
        small.display = false;
        let i = layout_node(&small, n.under);
        x0 = fmax(x0, i.w - 0.08 * s);
        index = Some(i);
    }
    let (p0x, p0y) = (x0, bottom - 0.42 * hook);
    let (p1x, p1y) = (x0 + 0.1 * s, bottom - 0.5 * hook);
    let (p2x, p2y) = (x0 + 0.27 * s, bottom);
    let (p3x, p3y) = (p2x + slope, top);
    let body_x = p3x + 0.08 * s;
    let end_x = body_x + body.w + 0.08 * s;

    let mut b = MBox::default();
    b.line(p0x, p0y, p1x, p1y, t);
    b.line(p1x, p1y, p2x, p2y, 1.8 * t);
    b.line(p2x, p2y, p3x, p3y, t);
    b.line(p3x, p3y, end_x, top, t);
    b.w = end_x + 0.05 * s;
    b.asc = -top + t;
    b.desc = fmax(body.desc, bottom + t);
    b.put(body, body_x, 0.0);
    if let Some(index) = index {
        let iy = p1y - 0.1 * s - index.desc;
        b.asc = fmax(b.asc, -iy + index.asc);
        let iw = index.w;
        b.put(index, p1x - iw + 0.02 * s, iy);
    }
    b
}

unsafe fn scripts_box(c: &Ctx, n: &Node) -> MBox {
    let (s, t) = (c.size(), c.rule());
    let base = layout_node(c, n.body);
    let sc = c.script();
    let sup = if n.over.is_null() { None } else { Some(layout_node(&sc, n.over)) };
    let sub = if n.under.is_null() { None } else { Some(layout_node(&sc, n.under)) };
    let limits = n.limits == LIMITS_ALWAYS || (n.limits == LIMITS_DISPLAY && c.display);
    let mut b = MBox::default();
    if limits {
        let gap = 0.15 * s;
        let w = fmax(base.w, fmax(sup.as_ref().map_or(0.0, |x| x.w), sub.as_ref().map_or(0.0, |x| x.w)));
        b.w = w;
        b.asc = base.asc;
        b.desc = base.desc;
        if let Some(sup) = sup {
            let y = -(base.asc + gap + sup.desc);
            b.asc = -y + sup.asc;
            let sw = sup.w;
            b.put(sup, (w - sw) / 2.0, y);
        }
        if let Some(sub) = sub {
            let y = base.desc + gap + sub.asc;
            b.desc = y + sub.desc;
            let sw = sub.w;
            b.put(sub, (w - sw) / 2.0, y);
        }
        let bw = base.w;
        b.put(base, (w - bw) / 2.0, 0.0);
        return b;
    }
    let integral = match node(n.body) {
        Some(body) => body.kind == ATOM && body.big != 0 && is_integral(body.text),
        None => false,
    };
    let sup_x = base.w;
    let sub_x = if integral { base.w * 0.55 } else { base.w };
    let mut up = 0.0;
    let mut down = 0.0;
    if let Some(sup) = sup.as_ref() {
        up = fmax(0.36 * s, base.asc - 0.27 * s);
        up = fmax(up, sup.desc + 0.11 * s);
    }
    if let Some(sub) = sub.as_ref() {
        down = if sup.is_some() { fmax(base.desc + 0.05 * s, 0.25 * s) } else { fmax(base.desc + 0.05 * s, 0.15 * s) };
        down = fmax(down, sub.asc - 0.36 * s);
        if let Some(sup) = sup.as_ref() {
            let gap = (up - sup.desc) - (sub.asc - down);
            if gap < 4.0 * t {
                down += 4.0 * t - gap;
            }
        }
    }
    b.w = fmax(sup.as_ref().map_or(base.w, |x| sup_x + x.w), sub.as_ref().map_or(base.w, |x| sub_x + x.w)) + 0.05 * s;
    b.asc = fmax(base.asc, sup.as_ref().map_or(0.0, |x| up + x.asc));
    b.desc = fmax(base.desc, sub.as_ref().map_or(0.0, |x| down + x.desc));
    b.put(base, 0.0, 0.0);
    if let Some(sup) = sup {
        b.put(sup, sup_x, -up);
    }
    if let Some(sub) = sub {
        b.put(sub, sub_x, down);
    }
    b
}

/// TRUE when a row of n (not inside a nested group) has a \middle
unsafe fn has_middle(n: *const Node) -> bool {
    let Some(n) = node(n) else { return false };
    if n.kind != ROW {
        return n.kind == ATOM && n.delim != 0 && n.big == 0;
    }
    items(n.items).iter().any(|&item| {
        let item = &*item;
        item.kind == ATOM && item.delim != 0 && item.big == 0
    })
}

unsafe fn fenced_box(c: &Ctx, n: &Node) -> MBox {
    let mut inner = *c;
    inner.stretch = 0.0;
    let (s, a) = (c.size(), c.axis());
    let mut body = layout_node(&inner, n.body);
    let half = fmax(body.asc - a, body.desc + a);
    let height = fmax(2.0 * half * 0.92, 2.0 * half - 0.3 * s);
    if has_middle(n.body) {
        inner.stretch = height;
        body = layout_node(&inner, n.body);
    }
    let left = centred_box(c, n.left, s, height);
    let right = centred_box(c, n.right, s, height);
    let mut b = MBox::default();
    let (lw, bw, rw) = (left.w, body.w, right.w);
    b.asc = fmax(body.asc, fmax(left.asc, right.asc));
    b.desc = fmax(body.desc, fmax(left.desc, right.desc));
    b.put(left, 0.0, 0.0);
    b.put(body, lw, 0.0);
    b.put(right, lw + bw, 0.0);
    b.w = lw + bw + rw;
    b
}

/// An arrow from x1 to x2 at y, its head at x2
fn arrow(b: &mut MBox, x1: f64, x2: f64, y: f64, s: f64, t: f64) {
    let dir = if x2 >= x1 { 1.0 } else { -1.0 };
    b.line(x1, y, x2, y, t);
    b.line(x2, y, x2 - dir * 0.13 * s, y - 0.08 * s, t);
    b.line(x2, y, x2 - dir * 0.13 * s, y + 0.08 * s, t);
}

/// A horizontal brace over (up) or under the width w at y
fn brace(b: &mut MBox, w: f64, y: f64, d: f64, s: f64, t: f64) {
    let m = w / 2.0;
    let e = fmin(0.12 * s, w / 4.0);
    let pts = [[0.0, y], [e, y - d / 2.0], [m - e, y - d / 2.0], [m, y - d], [m + e, y - d / 2.0],
               [w - e, y - d / 2.0], [w, y]];
    for i in 0..6 {
        b.line(pts[i][0], pts[i][1], pts[i + 1][0], pts[i + 1][1], t);
    }
}

unsafe fn accent_box(c: &Ctx, n: &Node) -> MBox {
    let (s, t) = (c.size(), c.rule());
    let body = layout_node(c, n.body);
    let italic = match node(n.body) {
        Some(bn) => bn.kind == ATOM && bn.font & FONT_ITALIC != 0,
        None => false,
    };
    let skew = if italic { 0.06 * s } else { 0.0 };
    let top = fmax(body.asc, 0.45 * s);
    let w = body.w;
    let mut b = MBox { ops: Vec::new(), w, asc: body.asc, desc: body.desc };
    match n.style {
        ACCENT_GLYPH | ACCENT_WIDE => {
            let text = if n.text.is_null() { c"ˆ".as_ptr() } else { n.text as *const c_char };
            let l = text_layout(c, text, 0, s);
            let ink = layout_ink(&l);
            let iw = fmax(ink.right - ink.left, 1.0);
            let sx = if n.style == ACCENT_WIDE { fmax(1.0, w * 0.9 / iw) } else { 1.0 };
            let sy = fmin(1.0 + (sx - 1.0) * 0.15, 1.6);
            let mut op = Op::text(l, ink.baseline);
            op.sx = sx;
            op.sy = sy;
            op.x = (w - iw * sx) / 2.0 - ink.left * sx + skew;
            op.y = -(top + 0.06 * s) - sy * ink.bottom;
            b.asc = fmax(b.asc, -(op.y + sy * ink.top));
            b.ops.push(op);
        }
        ACCENT_OVERLINE => {
            let y = -(body.asc + 0.1 * s + t / 2.0);
            b.line(0.02 * s + skew, y, w - 0.02 * s + skew, y, t);
            b.asc = -y + t;
        }
        ACCENT_UNDERLINE => {
            let y = body.desc + 0.1 * s + t / 2.0;
            b.line(0.0, y, w, y, t);
            b.desc = y + t;
        }
        ACCENT_VEC => {
            let len = clamp(w, 0.35 * s, 0.5 * s);
            let x1 = (w - len) / 2.0 + skew;
            let y = -(top + 0.14 * s);
            arrow(&mut b, x1, x1 + len, y, s, t);
            b.asc = -y + 0.1 * s;
        }
        ACCENT_RIGHTARROW | ACCENT_LEFTARROW => {
            let y = -(body.asc + 0.16 * s);
            let len = fmax(w, 0.5 * s);
            if n.style == ACCENT_RIGHTARROW {
                arrow(&mut b, 0.0, len, y, s, t);
            } else {
                arrow(&mut b, len, 0.0, y, s, t);
            }
            b.w = fmax(w, len);
            b.asc = -y + 0.1 * s;
        }
        ACCENT_OVERBRACE => {
            let d = 0.2 * s;
            let y = -(body.asc + 0.08 * s);
            brace(&mut b, w, y, d, s, 1.2 * t);
            b.asc = -y + d + t;
        }
        ACCENT_UNDERBRACE => {
            let d = 0.2 * s;
            let y = body.desc + 0.08 * s;
            brace(&mut b, w, y, -d, s, 1.2 * t);
            b.desc = y + d + t;
        }
        _ => {}
    }
    b.put(body, 0.0, 0.0);
    b
}

unsafe fn table_box(c: &Ctx, n: &Node) -> MBox {
    let mut cell_ctx = *c;
    cell_ctx.stretch = 0.0;
    cell_ctx.display = n.style == TABLE_ALIGNED;
    let s = c.size();
    let aligns: &[u8] = if !n.text.is_null() && *n.text != 0 { text_bytes(n.text) } else { b"c" };
    let n_aligns = aligns.len();
    let pairs = aligns == b"rl";
    let compact = n.em <= 0.0;
    let row_list = items(n.items);
    let rows = row_list.len();
    let mut cols = 0usize;
    for &r in row_list {
        cols = cols.max((*(r as *const GPtrArray)).len as usize);
    }
    if rows == 0 || cols == 0 {
        return MBox::default();
    }

    let mut cells: Vec<Option<MBox>> = (0..rows * cols).map(|_| None).collect();
    let mut col_w = vec![0.0f64; cols];
    let mut row_asc = vec![0.0f64; rows];
    let mut row_desc = vec![0.0f64; rows];
    for r in 0..rows {
        let row = items(row_list[r] as *const GPtrArray);
        row_asc[r] = if compact { 0.5 * s } else { 0.7 * s };
        row_desc[r] = if compact { 0.2 * s } else { 0.3 * s };
        for (k, &cell) in row.iter().enumerate() {
            let cn = &*cell;
            let bx = if pairs && k % 2 == 1 && cn.kind == ROW { row_box(&cell_ctx, cn.items, true) } else {
                layout_node(&cell_ctx, cell)
            };
            col_w[k] = fmax(col_w[k], bx.w);
            row_asc[r] = fmax(row_asc[r], bx.asc);
            row_desc[r] = fmax(row_desc[r], bx.desc);
            cells[r * cols + k] = Some(bx);
        }
    }
    let row_gap = if compact { 0.05 * s } else if n.style == TABLE_ALIGNED { 0.3 * s } else { 0.2 * s };
    let mut height = 0.0;
    for r in 0..rows {
        height += row_asc[r] + row_desc[r] + (if r > 0 { row_gap } else { 0.0 });
    }
    let mut col_x = vec![0.0f64; cols];
    let mut x = 0.0;
    for k in 0..cols {
        if k > 0 {
            let gap = if pairs {
                if k % 2 == 1 { 0.0 } else { n.em * s }
            } else if n.style == TABLE_ALIGNED && n_aligns > 1 {
                0.3 * s
            } else {
                n.em * s
            };
            x += gap;
        }
        col_x[k] = x;
        x += col_w[k];
    }

    let mut b = MBox::default();
    b.w = x;
    let top = -c.axis() - height / 2.0;
    b.asc = -top;
    b.desc = height / 2.0 - c.axis();
    let mut y = top;
    for r in 0..rows {
        y += row_asc[r];
        for k in 0..cols {
            let Some(bx) = cells[r * cols + k].take() else { continue };
            let mut align = aligns[k.min(n_aligns - 1)];
            if pairs {
                align = if k % 2 == 0 { b'r' } else { b'l' };
            } else if n_aligns > 1 {
                align = aligns[k % n_aligns];
            }
            let mut cx = col_x[k];
            if align == b'r' {
                cx += col_w[k] - bx.w;
            } else if align == b'c' {
                cx += (col_w[k] - bx.w) / 2.0;
            }
            b.put(bx, cx, y);
        }
        y += row_desc[r] + row_gap;
    }
    b
}

unsafe fn framed_box(c: &Ctx, n: &Node) -> MBox {
    let (s, t) = (c.size(), c.rule());
    let body = layout_node(c, n.body);
    let mut b = MBox::default();
    if n.style == BOX_PHANTOM {
        b.w = body.w;
        b.asc = body.asc;
        b.desc = body.desc;
        return b;
    }
    let pad = 0.25 * s;
    let (x1, x2) = (t / 2.0, body.w + 2.0 * pad + t / 2.0);
    let (y1, y2) = (-(body.asc + pad), body.desc + pad);
    b.line(x1, y1, x2, y1, t);
    b.line(x2, y1, x2, y2, t);
    b.line(x2, y2, x1, y2, t);
    b.line(x1, y2, x1, y1, t);
    b.w = x2 + t / 2.0;
    b.asc = -y1 + t;
    b.desc = y2 + t;
    b.put(body, pad + t / 2.0, 0.0);
    b
}

unsafe fn layout_node(c: &Ctx, n: *const Node) -> MBox {
    let Some(n) = node(n) else { return MBox::default() };
    match n.kind {
        ROW => row_box(c, n.items, false),
        ATOM => atom_box(c, n),
        FRAC => frac_box(c, n),
        SQRT => sqrt_box(c, n),
        SCRIPTS => scripts_box(c, n),
        FENCED => fenced_box(c, n),
        ACCENT => accent_box(c, n),
        TABLE => table_box(c, n),
        SPACE => MBox { w: n.em * c.size(), ..MBox::default() },
        BOX => framed_box(c, n),
        _ => MBox::default(),
    }
}

// --- The paintable ---

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct MathPaintable {
        pub ops: RefCell<Vec<Op>>,
        pub width: Cell<i32>,
        pub height: Cell<i32>,
        pub origin: Cell<(f64, f64)>, // the formula's baseline start in the paintable
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MathPaintable {
        const NAME: &'static str = "MathPaintable";
        type Type = super::MathPaintable;
        type ParentType = glib::Object;
        type Interfaces = (gdk::Paintable,);
    }

    impl ObjectImpl for MathPaintable {}

    impl PaintableImpl for MathPaintable {
        fn intrinsic_width(&self) -> i32 {
            self.width.get()
        }

        fn intrinsic_height(&self) -> i32 {
            self.height.get()
        }

        fn flags(&self) -> gdk::PaintableFlags {
            gdk::PaintableFlags::SIZE // the colour follows the theme
        }

        fn snapshot(&self, snapshot: &gdk::Snapshot, width: f64, height: f64) {
            let (w, h) = (self.width.get(), self.height.get());
            if w <= 0 || h <= 0 {
                return;
            }
            let bounds = gtk4::graphene::Rect::new(0.0, 0.0, width as f32, height as f32);
            let (ox, oy) = self.origin.get();
            // SAFETY: a GtkSnapshot, the cairo context it gives, live layouts
            unsafe {
                let cr = gtk4::ffi::gtk_snapshot_append_cairo(snapshot.as_ptr().cast(), bounds.to_glib_none().0);
                cairo::cairo_scale(cr, width / w as f64, height / h as f64);
                cairo::cairo_translate(cr, ox, oy);
                let (mut r, mut g, mut b) = (0.0, 0.0, 0.0);
                palette_rgb(PAL_FG_TEXT as c_int, &mut r, &mut g, &mut b);
                cairo::cairo_set_source_rgb(cr, r, g, b);
                cairo::cairo_set_line_cap(cr, cairo::LINE_CAP_ROUND);
                for op in self.ops.borrow().iter() {
                    match &op.kind {
                        OpKind::Text(layout) => {
                            cairo::cairo_save(cr);
                            cairo::cairo_translate(cr, op.x, op.y);
                            cairo::cairo_scale(cr, op.sx, op.sy);
                            cairo::cairo_move_to(cr, 0.0, -op.baseline);
                            pango_cairo_show_layout(cr.cast(), layout.0.cast());
                            cairo::cairo_restore(cr);
                        }
                        OpKind::Line => {
                            cairo::cairo_set_line_width(cr, op.wide);
                            cairo::cairo_move_to(cr, op.x, op.y);
                            cairo::cairo_line_to(cr, op.x2, op.y2);
                            cairo::cairo_stroke(cr);
                        }
                    }
                }
                cairo::cairo_destroy(cr);
            }
        }
    }
}

glib::wrapper! {
    pub struct MathPaintable(ObjectSubclass<imp::MathPaintable>) @implements gdk::Paintable;
}

/// tex at size_px (the text size); display: display style. pc: the Pango
/// context of the view (NULL: the default font map). *descent: how far the
/// paintable goes under the baseline.
///
/// # Safety
/// `pc` is NULL or a PangoContext, `tex` NULL or a C string, `descent` NULL
/// or an int to fill.
pub unsafe extern "C" fn math_paintable_new(pc: *mut pango::PangoContext, tex: *const c_char, display: glib::ffi::gboolean,
                                            size_px: f64, descent: *mut c_int) -> *mut gdk::ffi::GdkPaintable {
    let mut own = null_mut();
    let mut pc = pc;
    if pc.is_null() {
        own = pango::pango_font_map_create_context(pango_cairo_font_map_get_default().cast());
        pc = own;
    }
    // Serif math looks smaller than the sans text around it at the same size
    let c = Ctx { pc, base: fmax(size_px, 4.0) * 1.12, level: 0, display: display != 0, stretch: 0.0 };
    let tree = tex_math_parse(tex);
    let bx = layout_node(&c, tree as *const Node);
    tex_node_free(tree);

    let this: MathPaintable = glib::Object::new();
    let imp = this.imp();
    let pad_x = if display != 0 { 0.1 * c.base } else { 0.06 * c.base };
    let pad_y = 1.0;
    let below = (bx.desc + pad_y).ceil() as i32;
    let width = (fmax(bx.w, 1.0) + 2.0 * pad_x).ceil() as i32;
    let height = (bx.asc + pad_y).ceil() as i32 + below;
    imp.width.set(width);
    imp.height.set(height);
    imp.origin.set((pad_x, (height - below) as f64));
    imp.ops.replace(bx.ops);
    if !descent.is_null() {
        *descent = below;
    }
    if !own.is_null() {
        glib::gobject_ffi::g_object_unref(own.cast());
    }
    this.upcast::<gdk::Paintable>().into_glib_ptr()
}
