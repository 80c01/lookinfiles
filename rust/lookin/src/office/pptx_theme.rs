//! PowerPoint themes and colours (office/pptx_shapes.rs, the part of
//! pptx_shapes.c before the shape trees): the colour scheme and fonts of a
//! theme, the colour changes of DrawingML (luminance, tint, shade) and the
//! merges of text styles and body properties that pptx_shapes.rs and
//! pptx_build.rs use.

#![forbid(unsafe_code)]

use crate::formats::zip_reader::ZipReader;
use crate::formats::zip_xml::{xml_attr, xml_local, zip_xml_read};
use crate::glib::{self, MarkupFlow, MarkupHandler};
use crate::office::pptx_build::{BodyProps, LevelStyle, PptxTheme, C_COUNT};
use crate::preview::preview_doc::color_parse;

const MAX_PART: usize = 32 * 1024 * 1024;

// LevelStyle.set
bitflags::bitflags! {
    /// The properties a LevelStyle sets
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct LevelSet: u32 {
        const MARL = 1 << 0;
        const INDENT = 1 << 1;
        const ALIGN = 1 << 2;
        const SIZE = 1 << 3;
        const BOLD = 1 << 4;
        const ITALIC = 1 << 5;
        const UNDERLINE = 1 << 6;
        const STRIKE = 1 << 7;
        const COLOR = 1 << 8;
        const FONT = 1 << 9;
        const BULLET = 1 << 10;
        const BULLET_FONT = 1 << 11;
        const BULLET_COLOR = 1 << 12;
        const BULLET_SCALE = 1 << 13;
        const BEFORE = 1 << 14;
        const AFTER = 1 << 15;
        const LINE = 1 << 16;
        const BASELINE = 1 << 17;
    }
}

// BodyProps.set
bitflags::bitflags! {
    /// The properties a BodyProps sets
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct BodySet: u32 {
        const ANCHOR = 1;
        const LEFT = 2;
        const TOP = 4;
        const RIGHT = 8;
        const BOTTOM = 16;
        const WRAP = 32;
        const SCALE = 64;
    }
}

// ---- Theme and colours ----

pub(crate) const SCHEME_NAMES: [&[u8]; C_COUNT] = [
    b"dk1",
    b"lt1",
    b"dk2",
    b"lt2",
    b"accent1",
    b"accent2",
    b"accent3",
    b"accent4",
    b"accent5",
    b"accent6",
    b"hlink",
    b"folHlink",
];

/// The Office theme
const OFFICE_COLORS: [u32; C_COUNT] = [
    0x000000, 0xFFFFFF, 0x44546A, 0xE7E6E6, 0x4472C4, 0xED7D31, 0xA5A5A5, 0xFFC000, 0x5B9BD5, 0x70AD47, 0x0563C1,
    0x954F72,
];

/// The attributes of an element
#[derive(Clone, Copy)]
pub(crate) struct Attrs<'a>(pub(crate) &'a [(&'a [u8], &'a [u8])]);

impl<'a> Attrs<'a> {
    /// The value of the attribute whose local name is key
    pub(crate) fn get(&self, key: &[u8]) -> Option<&'a [u8]> {
        xml_attr(self.0, key)
    }

    /// The number of an attribute, def when missing or empty
    pub(crate) fn num(&self, key: &[u8], def: f64) -> f64 {
        match self.get(key) {
            None => def,
            Some(v) if glib::until_nul(v).is_empty() => def,
            Some(v) => glib::ascii_strtod(v).0,
        }
    }

    pub(crate) fn flag(&self, key: &[u8]) -> bool {
        matches!(self.get(key).map(glib::until_nul), Some(b"1" | b"true"))
    }

    /// g_ascii_strtod() of a present attribute
    pub(crate) fn strtod(&self, key: &[u8]) -> Option<f64> {
        self.get(key).map(|v| glib::ascii_strtod(v).0)
    }
}

/// The local name of an element
pub(crate) fn local(name: &[u8]) -> &[u8] {
    xml_local(name)
}

pub(crate) fn parse_color(v: Option<&[u8]>) -> Option<u32> {
    v.and_then(color_parse)
}

struct ThemeParse {
    colors: [u32; C_COUNT],
    major: Option<Vec<u8>>,
    minor: Option<Vec<u8>>,
    /// colour being read
    scheme: Option<usize>,
    /// 1 major, 2 minor, 0
    font: i32,
}

impl MarkupHandler for ThemeParse {
    fn start(&mut self, name: &[u8], attrs: &[(&[u8], &[u8])]) -> MarkupFlow {
        let tp = self;
        let a = Attrs(attrs);
        let local = local(name);
        if let Some(i) = SCHEME_NAMES.iter().position(|n| *n == local) {
            tp.scheme = Some(i);
            return MarkupFlow::Go;
        }
        if let (Some(i), Some(rgb)) = (tp.scheme, if local == b"srgbClr" { parse_color(a.get(b"val")) } else { None }) {
            tp.colors[i] = rgb;
        } else if let (Some(i), Some(rgb)) =
            (tp.scheme, if local == b"sysClr" && tp.scheme.is_some() { parse_color(a.get(b"lastClr")) } else { None })
        {
            tp.colors[i] = rgb;
        } else if local == b"majorFont" {
            tp.font = 1;
        } else if local == b"minorFont" {
            tp.font = 2;
        } else if local == b"latin" && tp.font > 0 {
            let face = a.get(b"typeface").map(glib::until_nul);
            let slot = if tp.font == 1 { &mut tp.major } else { &mut tp.minor };
            if let (Some(face), true) = (face.filter(|f| !f.is_empty()), slot.is_none()) {
                *slot = Some(face.to_vec());
            }
        }
        MarkupFlow::Go
    }

    fn end(&mut self, name: &[u8]) -> MarkupFlow {
        let local = local(name);
        if self.scheme.is_some_and(|i| SCHEME_NAMES[i] == local) {
            self.scheme = None;
        } else if local == b"majorFont" || local == b"minorFont" {
            self.font = 0;
        }
        MarkupFlow::Go
    }
}

/// The theme of a part (None: the Office theme)
pub fn pptx_theme_read(zip: &ZipReader, part: Option<&[u8]>) -> PptxTheme {
    let mut tp = ThemeParse { colors: OFFICE_COLORS, major: None, minor: None, scheme: None, font: 0 };
    if let Some(part) = part {
        let _ = zip_xml_read(zip, glib::until_nul(part), MAX_PART, true, &mut tp);
    }
    PptxTheme {
        colors: tp.colors,
        major: tp.major.unwrap_or_else(|| b"Calibri Light".to_vec()),
        minor: tp.minor.unwrap_or_else(|| b"Calibri".to_vec()),
    }
}

/// The font of a theme's body text
pub fn pptx_theme_font(theme: Option<&PptxTheme>) -> Option<&[u8]> {
    theme.map(|t| &t.minor[..])
}

/// CLAMP() of C (NaN stays NaN)
pub(crate) fn clamp_c(x: f64, lo: f64, hi: f64) -> f64 {
    if x > hi {
        hi
    } else if x < lo {
        lo
    } else {
        x
    }
}

/// (guint32)d as x86-64 converts it (through a 64-bit integer)
pub(crate) fn u32_of(d: f64) -> u32 {
    if d > -9.223_372_036_854_776e18 && d < 9.223_372_036_854_776e18 {
        d as i64 as u32
    } else {
        0
    }
}

/// a + b as x86 computes it with a in the destination register: of two
/// NaNs the result is a's (LLVM may swap commutative operands, gcc does
/// not)
pub(crate) fn add_c(a: f64, b: f64) -> f64 {
    if a.is_nan() {
        a
    } else if b.is_nan() {
        b
    } else {
        a + b
    }
}

/// a * b, a in the destination register (see add_c())
pub(crate) fn mul_c(a: f64, b: f64) -> f64 {
    if a.is_nan() {
        a
    } else if b.is_nan() {
        b
    } else {
        a * b
    }
}

/// a - b, a in the destination register (see add_c())
pub(crate) fn sub_c(a: f64, b: f64) -> f64 {
    if a.is_nan() {
        a
    } else if b.is_nan() {
        b
    } else {
        a - b
    }
}

/// HSL luminance changes of lumMod / lumOff
pub(crate) fn change_luminance(rgb: u32, mod_: f64, off: f64) -> u32 {
    let (r, g, b) =
        (((rgb >> 16) & 0xFF) as f64 / 255.0, ((rgb >> 8) & 0xFF) as f64 / 255.0, (rgb & 0xFF) as f64 / 255.0);
    let hi = r.max(g.max(b));
    let lo = r.min(g.min(b));
    let mut l = (hi + lo) / 2.0;
    let (mut h, mut s) = (0.0, 0.0);
    if hi > lo {
        let d = hi - lo;
        s = if l > 0.5 { d / (2.0 - hi - lo) } else { d / (hi + lo) };
        h = if hi == r {
            (g - b) / d + if g < b { 6.0 } else { 0.0 }
        } else if hi == g {
            (b - r) / d + 2.0
        } else {
            (r - g) / d + 4.0
        };
        h /= 6.0;
    }
    l = clamp_c(l * mod_ + off, 0.0, 1.0);
    let mut out = [l; 3];
    if s != 0.0 {
        let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
        let p = 2.0 * l - q;
        for (i, o) in out.iter_mut().enumerate() {
            let mut t = h + (1 - i as i32) as f64 / 3.0;
            t = if t < 0.0 {
                t + 1.0
            } else if t > 1.0 {
                t - 1.0
            } else {
                t
            };
            *o = if t < 1.0 / 6.0 {
                p + (q - p) * 6.0 * t
            } else if t < 0.5 {
                q
            } else if t < 2.0 / 3.0 {
                p + (q - p) * (2.0 / 3.0 - t) * 6.0
            } else {
                p
            };
        }
    }
    (u32_of(out[0] * 255.0 + 0.5) << 16) | (u32_of(out[1] * 255.0 + 0.5) << 8) | u32_of(out[2] * 255.0 + 0.5)
}

/// Colour lightened towards white (tint, v = 1: unchanged)
pub fn pptx_tint(rgb: u32, v: f64) -> u32 {
    let mut out = 0;
    for sh in [16, 8, 0] {
        let c = ((rgb >> sh) & 0xFF) as f64;
        out |= u32_of(clamp_c(c + (255.0 - c) * (1.0 - v) + 0.5, 0.0, 255.0)) << sh;
    }
    out
}

pub(crate) fn shade(rgb: u32, v: f64) -> u32 {
    let mut out = 0;
    for sh in [16, 8, 0] {
        out |= u32_of(clamp_c(((rgb >> sh) & 0xFF) as f64 * v + 0.5, 0.0, 255.0)) << sh;
    }
    out
}

// ---- Text styles ----

impl LevelStyle {
    /// The properties s sets, over d
    pub fn merge(&mut self, s: &LevelStyle) {
        let f = s.set;
        if f.contains(LevelSet::MARL) {
            self.marl = s.marl;
        }
        if f.contains(LevelSet::INDENT) {
            self.indent = s.indent;
        }
        if f.contains(LevelSet::ALIGN) {
            self.align = s.align;
        }
        if f.contains(LevelSet::SIZE) {
            self.size = s.size;
        }
        if f.contains(LevelSet::BOLD) {
            self.bold = s.bold;
        }
        if f.contains(LevelSet::ITALIC) {
            self.italic = s.italic;
        }
        if f.contains(LevelSet::UNDERLINE) {
            self.underline = s.underline;
        }
        if f.contains(LevelSet::STRIKE) {
            self.strike = s.strike;
        }
        if f.contains(LevelSet::BASELINE) {
            self.baseline = s.baseline;
        }
        if f.contains(LevelSet::COLOR) {
            self.color = s.color;
        }
        if f.contains(LevelSet::FONT) {
            self.font = s.font.clone();
        }
        if f.contains(LevelSet::BULLET) {
            self.bullet = s.bullet.clone();
        }
        if f.contains(LevelSet::BULLET_FONT) {
            self.bullet_font = s.bullet_font.clone();
        }
        if f.contains(LevelSet::BULLET_COLOR) {
            self.bullet_color = s.bullet_color;
        }
        if f.contains(LevelSet::BULLET_SCALE) {
            self.bullet_scale = s.bullet_scale;
        }
        if f.contains(LevelSet::BEFORE) {
            self.before = s.before;
        }
        if f.contains(LevelSet::AFTER) {
            self.after = s.after;
        }
        if f.contains(LevelSet::LINE) {
            self.line = s.line;
        }
        self.set |= f;
    }
}

impl BodyProps {
    /// The body properties s sets, over d
    pub fn merge(&mut self, s: &BodyProps) {
        if s.set.contains(BodySet::ANCHOR) {
            self.anchor = s.anchor;
        }
        if s.set.contains(BodySet::LEFT) {
            self.left = s.left;
        }
        if s.set.contains(BodySet::TOP) {
            self.top = s.top;
        }
        if s.set.contains(BodySet::RIGHT) {
            self.right = s.right;
        }
        if s.set.contains(BodySet::BOTTOM) {
            self.bottom = s.bottom;
        }
        if s.set.contains(BodySet::WRAP) {
            self.no_wrap = s.no_wrap;
        }
        if s.set.contains(BodySet::SCALE) {
            self.font_scale = s.font_scale;
        }
        self.set |= s.set;
    }
}
