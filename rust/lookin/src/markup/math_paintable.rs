//! TeX formulas laid out and drawn as paintables (markup/math_paintable.rs)
//!
//! A formula of tex_math (its TexNode tree) laid out as TeX does into boxes
//! of drawing operations around a baseline, then drawn by a GdkPaintable
//! with Pango and Cairo in the text colour of the palette.

#![forbid(unsafe_code)]

use crate::gtk_glue::{pango_cairo_context, pango_cairo_show_layout};
use crate::markup::tex_math::BoxStyle;
use crate::markup::tex_math::FracStyle;
use crate::markup::tex_math::NodeKind;
use crate::markup::tex_math::TableStyle;
use crate::markup::tex_math::{tex_math_parse, tex_node_class, TexNode};
use crate::markup::tex_symbols::Accent;
use crate::markup::tex_symbols::Limits;
use crate::markup::tex_symbols::MathClass;
use crate::theme::fonts::FontRole;
use crate::theme::fonts::MATH_FAMILY;
use crate::theme::palette::{rgb, PAL_FG_TEXT};
use gtk4::cairo;
use gtk4::gdk;
use gtk4::glib;
use gtk4::pango;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use std::cell::{Cell, RefCell};

const PANGO_SCALE: f64 = gtk4::pango::SCALE as f64;

const FONT_ITALIC: u32 = 1;
const FONT_BOLD: u32 = 2;
const FONT_MONO: u32 = 4;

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
#[derive(Clone)]
pub struct Layout(pango::Layout);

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

#[derive(Clone)]
struct Ctx {
    pc: pango::Context,
    base: f64,  // text size in pixels
    level: i32, // 0 text, 1 script, 2 scriptscript
    display: bool,
    stretch: f64, // height of the \middle delimiters of the enclosing \left \right, or 0
}

impl Ctx {
    fn size(&self) -> f64 {
        // TeX's 0.7 and 0.5, a little larger: legible at interface sizes
        self.base
            * (if self.level <= 0 {
                1.0
            } else if self.level == 1 {
                0.75
            } else {
                0.6
            })
    }

    fn script(&self) -> Ctx {
        Ctx { level: (self.level + 1).min(2), display: false, stretch: 0.0, ..self.clone() }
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

impl Ctx {
    fn text_layout(&self, text: &[u8], font: u32, size: f64) -> Layout {
        let l = pango::Layout::new(&self.pc);
        let mut fd = pango::FontDescription::new();
        let family = if font & FONT_MONO != 0 { FontRole::Code.family() } else { MATH_FAMILY.to_owned() };
        fd.set_family(&family);
        fd.set_absolute_size(fmax(size, 1.0) * PANGO_SCALE);
        if font & FONT_ITALIC != 0 {
            fd.set_style(pango::Style::Italic);
        }
        if font & FONT_BOLD != 0 {
            fd.set_weight(pango::Weight::Bold);
        }
        l.set_font_description(Some(&fd));
        l.set_text(&String::from_utf8_lossy(text));
        Layout(l)
    }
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

impl Layout {
    fn ink(&self) -> Ink {
        let (ink, logical) = self.0.extents();
        let baseline = self.0.baseline() as f64 / PANGO_SCALE;
        let advance = logical.width() as f64 / PANGO_SCALE;
        if ink.width() <= 0 || ink.height() <= 0 {
            Ink { top: 0.0, bottom: 0.0, left: 0.0, right: advance, advance, baseline }
        } else {
            Ink {
                top: ink.y() as f64 / PANGO_SCALE - baseline,
                bottom: (ink.y() + ink.height()) as f64 / PANGO_SCALE - baseline,
                left: (ink.x() - logical.x()) as f64 / PANGO_SCALE,
                right: (ink.x() + ink.width() - logical.x()) as f64 / PANGO_SCALE,
                advance,
                baseline,
            }
        }
    }
}

impl Ctx {
    /// Text on the baseline; italic letters keep their overhang (italic correction)
    fn text_box(&self, text: &[u8], font: u32, size: f64) -> MBox {
        let l = self.text_layout(text, font, size);
        let ink = l.ink();
        MBox {
            ops: vec![Op::text(l, ink.baseline)],
            w: fmax(ink.advance, ink.right),
            asc: fmax(0.0, -ink.top),
            desc: fmax(0.0, ink.bottom),
        }
    }

    /// Text whose ink is centred on the axis, stretched to height (0: natural)
    fn centred_box(&self, text: Option<&[u8]>, size: f64, height: f64) -> MBox {
        let mut b = MBox::default();
        let Some(text) = text.filter(|t| !t.is_empty()) else {
            b.w = 0.1 * self.size();
            return b;
        };
        let l = self.text_layout(text, 0, size);
        let ink = l.ink();
        let h = ink.bottom - ink.top;
        let sy = if height > 0.0 && h > 0.0 && height > h * 1.05 { height / h } else { 1.0 };
        let sx = fmin(1.0 + (sy - 1.0) * 0.18, 1.8);
        let centre = (ink.top + ink.bottom) / 2.0;
        let mut op = Op::text(l, ink.baseline);
        op.sx = sx;
        op.sy = sy;
        op.y = -self.axis() - sy * centre;
        b.w = sx * fmax(ink.advance, ink.right);
        b.asc = fmax(0.0, -(op.y + sy * ink.top));
        b.desc = fmax(0.0, op.y + sy * ink.bottom);
        b.ops.push(op);
        b
    }
}

fn contains(hay: &[u8], needle: &str) -> bool {
    let n = needle.as_bytes();
    hay.windows(n.len()).any(|w| w == n)
}

fn is_integral(text: Option<&[u8]>) -> bool {
    let Some(t) = text else {
        return false;
    };
    contains(t, "∫") || contains(t, "∮") || contains(t, "∬") || contains(t, "∭") || contains(t, "∯")
}

impl Ctx {
    fn atom_box(&self, n: &TexNode) -> MBox {
        let s = self.size();
        if n.delim != 0 {
            const BIG: [f64; 4] = [1.2, 1.8, 2.4, 3.0];
            let height = if n.big > 0 { s * BIG[(n.big.clamp(1, 4) - 1) as usize] } else { self.stretch };
            return self.centred_box(n.text.as_deref(), s, height);
        }
        if n.big != 0 {
            // Integrals are short in text fonts: stretched to their TeX height
            if is_integral(n.text.as_deref()) {
                return self.centred_box(
                    n.text.as_deref(),
                    s * (if self.display { 1.4 } else { 1.1 }),
                    s * (if self.display { 2.2 } else { 1.35 }),
                );
            }
            return self.centred_box(n.text.as_deref(), s * (if self.display { 1.45 } else { 1.1 }), 0.0);
        }
        self.text_box(n.text.as_deref().unwrap_or_default(), n.font, s)
    }
}

// --- Rows ---

impl MathClass {
    /// Space between two classes in mu (1/18 em); negative: not in scripts
    fn space_before(self, r: MathClass) -> i32 {
        const TABLE: [[i8; 8]; 8] = [
            //  ORD  OP  BIN  REL OPEN CLOSE PUNCT INNER
            [0, 3, -4, -5, 0, 0, 0, -3],     // ORD
            [3, 3, 0, -5, 0, 0, 0, -3],      // OP
            [-4, -4, 0, 0, -4, 0, 0, -4],    // BIN
            [-5, -5, 0, 0, -5, 0, 0, -5],    // REL
            [0, 0, 0, 0, 0, 0, 0, 0],        // OPEN
            [0, 3, -4, -5, 0, 0, 0, -3],     // CLOSE
            [-3, -3, 0, -3, -3, -3, -3, -3], // PUNCT
            [-3, 3, -4, -5, -3, 0, -3, -3],  // INNER
        ];
        TABLE[self as usize][r as usize] as i32
    }
}

impl Ctx {
    /// A row; after_ord: as if an ordinary atom came before (an aligned
    /// column after &, so that "&= b" spaces its relation)
    fn row_box(&self, list: &[Box<TexNode>], after_ord: bool) -> MBox {
        let mut b = MBox::default();
        let n = list.len();
        let mut cls = vec![MathClass::Ord; n + 1];
        // Classes, binary operators without operands made ordinary
        let mut prev = after_ord.then_some(MathClass::Ord);
        for i in 0..n {
            let item = &list[i];
            if item.kind == NodeKind::Space {
                cls[i] = MathClass::Ord;
                continue;
            }
            cls[i] = tex_node_class(Some(&list[i]));
            if cls[i] == MathClass::Bin
                && prev.is_none_or(|p| {
                    matches!(p, MathClass::Bin | MathClass::Op | MathClass::Rel | MathClass::Open | MathClass::Punct)
                })
            {
                cls[i] = MathClass::Ord;
            }
            if (cls[i] == MathClass::Rel || cls[i] == MathClass::Close || cls[i] == MathClass::Punct)
                && prev == Some(MathClass::Bin)
            {
                // the previous binary operator had no right operand
                for j in (0..i).rev() {
                    if list[j].kind == NodeKind::Space {
                        continue;
                    }
                    cls[j] = MathClass::Ord;
                    break;
                }
            }
            prev = Some(cls[i]);
        }
        // A binary operator at the end has no right operand
        for j in (0..n).rev() {
            if list[j].kind == NodeKind::Space {
                continue;
            }
            if cls[j] == MathClass::Bin {
                cls[j] = MathClass::Ord;
            }
            break;
        }

        let mut x = 0.0;
        let mu = self.size() / 18.0;
        prev = after_ord.then_some(MathClass::Ord);
        for i in 0..n {
            let item = &list[i];
            if let Some(prev) = prev.filter(|_| item.kind != NodeKind::Space) {
                let mut space = prev.space_before(cls[i]);
                if space < 0 {
                    space = if self.level > 0 { 0 } else { -space };
                }
                x += space as f64 * mu;
            }
            let child = self.layout_node(Some(&list[i]));
            let w = child.w;
            b.asc = fmax(b.asc, child.asc);
            b.desc = fmax(b.desc, child.desc);
            b.put(child, x, 0.0);
            x += w;
            if item.kind != NodeKind::Space {
                prev = Some(cls[i]);
            }
        }
        b.w = fmax(x, 0.0);
        b
    }
}

// --- Structures ---

impl Ctx {
    fn frac_box(&self, n: &TexNode) -> MBox {
        let display = n.frac == FracStyle::Display || (n.frac != FracStyle::Text && self.display);
        let mut child = self.clone();
        child.stretch = 0.0;
        if display {
            child.display = false;
        } else {
            child = self.script();
        }
        let (s, t, a) = (self.size(), self.rule(), self.axis());
        let num = child.layout_node(n.body.as_deref());
        let den = child.layout_node(n.under.as_deref());
        let pad = 0.12 * s;
        let w = fmax(num.w, den.w) + 2.0 * pad;
        let mut num_shift;
        let mut den_shift;
        let mut b = MBox::default();
        if n.frac == FracStyle::NoBar {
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

    fn sqrt_box(&self, n: &TexNode) -> MBox {
        let mut inner = self.clone();
        inner.stretch = 0.0;
        let (s, t) = (self.size(), self.rule());
        let body = inner.layout_node(n.body.as_deref());
        let clearance = t + (if self.display { 0.15 } else { 0.08 }) * s;
        let top = -(fmax(body.asc, 0.45 * s) + clearance + t / 2.0);
        let bottom = fmax(body.desc, 0.0) + 0.05 * s;
        let h = bottom - top;
        let hook = fmin(h, 1.0 * s);
        let slope = clamp(h * 0.2, 0.25 * s, 0.6 * s);

        // The index, then the sign after it
        let mut index = None;
        let mut x0 = 0.05 * s;
        if n.under.is_some() {
            let mut small = self.clone();
            small.level = 2;
            small.display = false;
            let i = small.layout_node(n.under.as_deref());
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

    fn scripts_box(&self, n: &TexNode) -> MBox {
        let (s, t) = (self.size(), self.rule());
        let base = self.layout_node(n.body.as_deref());
        let sc = self.script();
        let sup = if n.over.is_none() { None } else { Some(sc.layout_node(n.over.as_deref())) };
        let sub = if n.under.is_none() { None } else { Some(sc.layout_node(n.under.as_deref())) };
        let limits = n.limits == Limits::Always || (n.limits == Limits::Display && self.display);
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
        let integral = match n.body.as_deref() {
            Some(body) => body.kind == NodeKind::Atom && body.big != 0 && is_integral(body.text.as_deref()),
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
            down =
                if sup.is_some() { fmax(base.desc + 0.05 * s, 0.25 * s) } else { fmax(base.desc + 0.05 * s, 0.15 * s) };
            down = fmax(down, sub.asc - 0.36 * s);
            if let Some(sup) = sup.as_ref() {
                let gap = (up - sup.desc) - (sub.asc - down);
                if gap < 4.0 * t {
                    down += 4.0 * t - gap;
                }
            }
        }
        b.w =
            fmax(sup.as_ref().map_or(base.w, |x| sup_x + x.w), sub.as_ref().map_or(base.w, |x| sub_x + x.w)) + 0.05 * s;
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
}

/// true when a row of n (not inside a nested group) has a \middle
fn has_middle(n: Option<&TexNode>) -> bool {
    let Some(n) = n else { return false };
    if n.kind != NodeKind::Row {
        return n.kind == NodeKind::Atom && n.delim != 0 && n.big == 0;
    }
    n.items.iter().any(|item| item.kind == NodeKind::Atom && item.delim != 0 && item.big == 0)
}

impl Ctx {
    fn fenced_box(&self, n: &TexNode) -> MBox {
        let mut inner = self.clone();
        inner.stretch = 0.0;
        let (s, a) = (self.size(), self.axis());
        let mut body = inner.layout_node(n.body.as_deref());
        let half = fmax(body.asc - a, body.desc + a);
        let height = fmax(2.0 * half * 0.92, 2.0 * half - 0.3 * s);
        if has_middle(n.body.as_deref()) {
            inner.stretch = height;
            body = inner.layout_node(n.body.as_deref());
        }
        let left = self.centred_box(n.left.as_deref(), s, height);
        let right = self.centred_box(n.right.as_deref(), s, height);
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
}

impl MBox {
    /// An arrow from x1 to x2 at y, its head at x2
    fn add_arrow(&mut self, x1: f64, x2: f64, y: f64, s: f64, t: f64) {
        let dir = if x2 >= x1 { 1.0 } else { -1.0 };
        self.line(x1, y, x2, y, t);
        self.line(x2, y, x2 - dir * 0.13 * s, y - 0.08 * s, t);
        self.line(x2, y, x2 - dir * 0.13 * s, y + 0.08 * s, t);
    }

    /// A horizontal brace over (up) or under the width w at y
    fn add_brace(&mut self, w: f64, y: f64, d: f64, s: f64, t: f64) {
        let m = w / 2.0;
        let e = fmin(0.12 * s, w / 4.0);
        let pts = [
            [0.0, y],
            [e, y - d / 2.0],
            [m - e, y - d / 2.0],
            [m, y - d],
            [m + e, y - d / 2.0],
            [w - e, y - d / 2.0],
            [w, y],
        ];
        for i in 0..6 {
            self.line(pts[i][0], pts[i][1], pts[i + 1][0], pts[i + 1][1], t);
        }
    }
}

impl Ctx {
    fn accent_box(&self, n: &TexNode) -> MBox {
        let (s, t) = (self.size(), self.rule());
        let body = self.layout_node(n.body.as_deref());
        let italic = match n.body.as_deref() {
            Some(bn) => bn.kind == NodeKind::Atom && bn.font & FONT_ITALIC != 0,
            None => false,
        };
        let skew = if italic { 0.06 * s } else { 0.0 };
        let top = fmax(body.asc, 0.45 * s);
        let w = body.w;
        let mut b = MBox { ops: Vec::new(), w, asc: body.asc, desc: body.desc };
        match n.accent {
            Accent::Glyph | Accent::Wide => {
                let text = n.text.as_deref().unwrap_or("ˆ".as_bytes());
                let l = self.text_layout(text, 0, s);
                let ink = l.ink();
                let iw = fmax(ink.right - ink.left, 1.0);
                let sx = if n.accent == Accent::Wide { fmax(1.0, w * 0.9 / iw) } else { 1.0 };
                let sy = fmin(1.0 + (sx - 1.0) * 0.15, 1.6);
                let mut op = Op::text(l, ink.baseline);
                op.sx = sx;
                op.sy = sy;
                op.x = (w - iw * sx) / 2.0 - ink.left * sx + skew;
                op.y = -(top + 0.06 * s) - sy * ink.bottom;
                b.asc = fmax(b.asc, -(op.y + sy * ink.top));
                b.ops.push(op);
            }
            Accent::Overline => {
                let y = -(body.asc + 0.1 * s + t / 2.0);
                b.line(0.02 * s + skew, y, w - 0.02 * s + skew, y, t);
                b.asc = -y + t;
            }
            Accent::Underline => {
                let y = body.desc + 0.1 * s + t / 2.0;
                b.line(0.0, y, w, y, t);
                b.desc = y + t;
            }
            Accent::Vec => {
                let len = clamp(w, 0.35 * s, 0.5 * s);
                let x1 = (w - len) / 2.0 + skew;
                let y = -(top + 0.14 * s);
                b.add_arrow(x1, x1 + len, y, s, t);
                b.asc = -y + 0.1 * s;
            }
            Accent::Rightarrow | Accent::Leftarrow => {
                let y = -(body.asc + 0.16 * s);
                let len = fmax(w, 0.5 * s);
                if n.accent == Accent::Rightarrow {
                    b.add_arrow(0.0, len, y, s, t);
                } else {
                    b.add_arrow(len, 0.0, y, s, t);
                }
                b.w = fmax(w, len);
                b.asc = -y + 0.1 * s;
            }
            Accent::Overbrace => {
                let d = 0.2 * s;
                let y = -(body.asc + 0.08 * s);
                b.add_brace(w, y, d, s, 1.2 * t);
                b.asc = -y + d + t;
            }
            Accent::Underbrace => {
                let d = 0.2 * s;
                let y = body.desc + 0.08 * s;
                b.add_brace(w, y, -d, s, 1.2 * t);
                b.desc = y + d + t;
            }
        }
        b.put(body, 0.0, 0.0);
        b
    }

    fn table_box(&self, n: &TexNode) -> MBox {
        let mut cell_ctx = self.clone();
        cell_ctx.stretch = 0.0;
        cell_ctx.display = n.table == TableStyle::Aligned;
        let s = self.size();
        let aligns: &[u8] = match n.text.as_deref() {
            Some(t) if !t.is_empty() => t,
            _ => b"c",
        };
        let n_aligns = aligns.len();
        let pairs = aligns == b"rl";
        let compact = n.em <= 0.0;
        let row_list = &n.rows;
        let rows = row_list.len();
        let mut cols = 0usize;
        for r in row_list {
            cols = cols.max(r.len());
        }
        if rows == 0 || cols == 0 {
            return MBox::default();
        }

        let mut cells: Vec<Option<MBox>> = (0..rows * cols).map(|_| None).collect();
        let mut col_w = vec![0.0f64; cols];
        let mut row_asc = vec![0.0f64; rows];
        let mut row_desc = vec![0.0f64; rows];
        for r in 0..rows {
            let row = &row_list[r];
            row_asc[r] = if compact { 0.5 * s } else { 0.7 * s };
            row_desc[r] = if compact { 0.2 * s } else { 0.3 * s };
            for (k, cell) in row.iter().enumerate() {
                let cn: &TexNode = cell;
                let bx = if pairs && k % 2 == 1 && cn.kind == NodeKind::Row {
                    cell_ctx.row_box(&cn.items, true)
                } else {
                    cell_ctx.layout_node(Some(cn))
                };
                col_w[k] = fmax(col_w[k], bx.w);
                row_asc[r] = fmax(row_asc[r], bx.asc);
                row_desc[r] = fmax(row_desc[r], bx.desc);
                cells[r * cols + k] = Some(bx);
            }
        }
        let row_gap = if compact {
            0.05 * s
        } else if n.table == TableStyle::Aligned {
            0.3 * s
        } else {
            0.2 * s
        };
        let mut height = 0.0;
        for r in 0..rows {
            height += row_asc[r] + row_desc[r] + (if r > 0 { row_gap } else { 0.0 });
        }
        let mut col_x = vec![0.0f64; cols];
        let mut x = 0.0;
        for k in 0..cols {
            if k > 0 {
                let gap = if pairs {
                    if k % 2 == 1 {
                        0.0
                    } else {
                        n.em * s
                    }
                } else if n.table == TableStyle::Aligned && n_aligns > 1 {
                    0.3 * s
                } else {
                    n.em * s
                };
                x += gap;
            }
            col_x[k] = x;
            x += col_w[k];
        }

        let top = -self.axis() - height / 2.0;
        let mut b = MBox { w: x, asc: -top, desc: height / 2.0 - self.axis(), ..Default::default() };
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

    fn framed_box(&self, n: &TexNode) -> MBox {
        let (s, t) = (self.size(), self.rule());
        let body = self.layout_node(n.body.as_deref());
        let mut b = MBox::default();
        if n.boxed == BoxStyle::Phantom {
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

    fn layout_node(&self, n: Option<&TexNode>) -> MBox {
        let Some(n) = n else { return MBox::default() };
        match n.kind {
            NodeKind::Row => self.row_box(&n.items, false),
            NodeKind::Atom => self.atom_box(n),
            NodeKind::Frac => self.frac_box(n),
            NodeKind::Sqrt => self.sqrt_box(n),
            NodeKind::Scripts => self.scripts_box(n),
            NodeKind::Fenced => self.fenced_box(n),
            NodeKind::Accent => self.accent_box(n),
            NodeKind::Table => self.table_box(n),
            NodeKind::Space => MBox { w: n.em * self.size(), ..MBox::default() },
            NodeKind::Box => self.framed_box(n),
        }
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
            let Some(snapshot) = snapshot.downcast_ref::<gtk4::Snapshot>() else { return };
            let cr = snapshot.append_cairo(&bounds);
            cr.scale(width / w as f64, height / h as f64);
            cr.translate(ox, oy);
            let (r, g, b) = rgb(PAL_FG_TEXT);
            cr.set_source_rgb(r, g, b);
            cr.set_line_cap(cairo::LineCap::Round);
            for op in self.ops.borrow().iter() {
                match &op.kind {
                    OpKind::Text(layout) => {
                        let _ = cr.save();
                        cr.translate(op.x, op.y);
                        cr.scale(op.sx, op.sy);
                        cr.move_to(0.0, -op.baseline);
                        pango_cairo_show_layout(&cr, &layout.0);
                        let _ = cr.restore();
                    }
                    OpKind::Line => {
                        cr.set_line_width(op.wide);
                        cr.move_to(op.x, op.y);
                        cr.line_to(op.x2, op.y2);
                        let _ = cr.stroke();
                    }
                }
            }
        }
    }
}

glib::wrapper! {
    pub struct MathPaintable(ObjectSubclass<imp::MathPaintable>) @implements gdk::Paintable;
}

/// tex at size_px (the text size); display: display style. pc: the Pango
/// context of the view (None: the default font map). With the paintable:
/// how far it goes under the baseline.
pub fn math_paintable_new(
    pc: Option<&pango::Context>,
    tex: &[u8],
    display: bool,
    size_px: f64,
) -> (gdk::Paintable, i32) {
    let pc = pc.cloned().unwrap_or_else(pango_cairo_context);
    // Serif math looks smaller than the sans text around it at the same size
    let c = Ctx { pc, base: fmax(size_px, 4.0) * 1.12, level: 0, display, stretch: 0.0 };
    let tree = tex_math_parse(tex);
    let bx = c.layout_node(Some(&tree));
    drop(tree);

    let this: MathPaintable = glib::Object::new();
    let imp = this.imp();
    let pad_x = if display { 0.1 * c.base } else { 0.06 * c.base };
    let pad_y = 1.0;
    let below = (bx.desc + pad_y).ceil() as i32;
    let width = (fmax(bx.w, 1.0) + 2.0 * pad_x).ceil() as i32;
    let height = (bx.asc + pad_y).ceil() as i32 + below;
    imp.width.set(width);
    imp.height.set(height);
    imp.origin.set((pad_x, (height - below) as f64));
    imp.ops.replace(bx.ops);
    (this.upcast::<gdk::Paintable>(), below)
}
