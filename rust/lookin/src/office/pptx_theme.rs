//! PowerPoint themes and colours (src/office/pptx_shapes.h, the part of
//! pptx_shapes.c before the shape trees): the colour scheme and fonts of a
//! theme, the colour changes of DrawingML (luminance, tint, shade) and the
//! merges of text styles and body properties that pptx_shapes.rs and
//! pptx_build.rs use.

use crate::formats::zip_reader::ZipReader;
use crate::formats::zip_xml::{zip_xml_attr, zip_xml_local, zip_xml_parse};
use crate::glib::{self, cstr, GMarkupParser};
use crate::office::pptx_build::{BodyProps, LevelStyle, PptxTheme};
use crate::preview::preview_doc::preview_color_parse;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};

const MAX_PART: usize = 32 * 1024 * 1024;
const C_COUNT: usize = 12;

extern "C" {
    fn g_ascii_strtod(s: *const c_char, end: *mut *mut c_char) -> f64;
}

// LevelStyle.set
pub(crate) const LS_MARL: c_uint = 1 << 0;
pub(crate) const LS_INDENT: c_uint = 1 << 1;
pub(crate) const LS_ALIGN: c_uint = 1 << 2;
pub(crate) const LS_SIZE: c_uint = 1 << 3;
pub(crate) const LS_BOLD: c_uint = 1 << 4;
pub(crate) const LS_ITALIC: c_uint = 1 << 5;
pub(crate) const LS_UNDERLINE: c_uint = 1 << 6;
pub(crate) const LS_STRIKE: c_uint = 1 << 7;
pub(crate) const LS_COLOR: c_uint = 1 << 8;
pub(crate) const LS_FONT: c_uint = 1 << 9;
pub(crate) const LS_BULLET: c_uint = 1 << 10;
pub(crate) const LS_BULLET_FONT: c_uint = 1 << 11;
pub(crate) const LS_BULLET_COLOR: c_uint = 1 << 12;
pub(crate) const LS_BULLET_SCALE: c_uint = 1 << 13;
pub(crate) const LS_BEFORE: c_uint = 1 << 14;
pub(crate) const LS_AFTER: c_uint = 1 << 15;
pub(crate) const LS_LINE: c_uint = 1 << 16;
pub(crate) const LS_BASELINE: c_uint = 1 << 17;

// BodyProps.set
pub(crate) const B_ANCHOR: c_uint = 1;
pub(crate) const B_LEFT: c_uint = 2;
pub(crate) const B_TOP: c_uint = 4;
pub(crate) const B_RIGHT: c_uint = 8;
pub(crate) const B_BOTTOM: c_uint = 16;
pub(crate) const B_WRAP: c_uint = 32;
pub(crate) const B_SCALE: c_uint = 64;

// ---- Theme and colours ----

pub(crate) const SCHEME_NAMES: [&[u8]; C_COUNT] = [b"dk1", b"lt1", b"dk2", b"lt2", b"accent1", b"accent2", b"accent3", b"accent4", b"accent5", b"accent6", b"hlink", b"folHlink"];


/// The Office theme
const OFFICE_COLORS: [u32; C_COUNT] = [0x000000, 0xFFFFFF, 0x44546A, 0xE7E6E6, 0x4472C4, 0xED7D31, 0xA5A5A5, 0xFFC000, 0x5B9BD5, 0x70AD47, 0x0563C1, 0x954F72];

/// The attributes of an element
#[derive(Clone, Copy)]
pub(crate) struct Attrs {
    pub(crate) names: *const *const c_char,
    pub(crate) values: *const *const c_char,
}

impl Attrs {
    pub(crate) unsafe fn raw(&self, key: &CStr) -> *const c_char {
        zip_xml_attr(self.names, self.values, key.as_ptr())
    }

    pub(crate) unsafe fn get<'a>(&self, key: &CStr) -> Option<&'a [u8]> {
        cstr(self.raw(key))
    }

    /// The number of an attribute, def when missing or empty
    pub(crate) unsafe fn num(&self, key: &CStr, def: f64) -> f64 {
        let v = self.raw(key);
        if v.is_null() || *v == 0 {
            def
        } else {
            g_ascii_strtod(v, null_mut())
        }
    }

    pub(crate) unsafe fn flag(&self, key: &CStr) -> bool {
        matches!(self.get(key), Some(b"1" | b"true"))
    }

    /// g_ascii_strtod() of a present attribute
    pub(crate) unsafe fn strtod(&self, key: &CStr) -> Option<f64> {
        let v = self.raw(key);
        (!v.is_null()).then(|| g_ascii_strtod(v, null_mut()))
    }
}

pub(crate) unsafe fn local<'a>(name: *const c_char) -> &'a [u8] {
    cstr(zip_xml_local(name)).unwrap_or_default()
}

pub(crate) unsafe fn parse_color(v: *const c_char) -> Option<u32> {
    let mut rgb = 0;
    (preview_color_parse(v, &mut rgb) != 0).then_some(rgb)
}

struct ThemeParse {
    theme: *mut PptxTheme,
    /// colour being read
    scheme: Option<usize>,
    /// 1 major, 2 minor, 0
    font: c_int,
}

unsafe extern "C" fn theme_start(_ctx: *mut c_void, name: *const c_char, names: *mut *const c_char, values: *mut *const c_char, data: *mut c_void, _error: *mut *mut c_void) {
    let tp = &mut *data.cast::<ThemeParse>();
    let a = Attrs { names, values };
    let local = local(name);
    if let Some(i) = SCHEME_NAMES.iter().position(|n| *n == local) {
        tp.scheme = Some(i);
        return;
    }
    let t = &mut *tp.theme;
    if let (Some(i), Some(rgb)) = (tp.scheme, if local == b"srgbClr" { parse_color(a.raw(c"val")) } else { None }) {
        t.colors[i] = rgb;
    } else if let (Some(i), Some(rgb)) = (tp.scheme, if local == b"sysClr" && tp.scheme.is_some() { parse_color(a.raw(c"lastClr")) } else { None }) {
        t.colors[i] = rgb;
    } else if local == b"majorFont" {
        tp.font = 1;
    } else if local == b"minorFont" {
        tp.font = 2;
    } else if local == b"latin" && tp.font > 0 {
        let face = a.raw(c"typeface");
        let slot = if tp.font == 1 { &mut t.major } else { &mut t.minor };
        if !face.is_null() && *face != 0 && slot.is_null() {
            *slot = glib::g_strdup(face);
        }
    }
}

unsafe extern "C" fn theme_end(_ctx: *mut c_void, name: *const c_char, data: *mut c_void, _error: *mut *mut c_void) {
    let tp = &mut *data.cast::<ThemeParse>();
    let local = local(name);
    if tp.scheme.is_some_and(|i| SCHEME_NAMES[i] == local) {
        tp.scheme = None;
    } else if local == b"majorFont" || local == b"minorFont" {
        tp.font = 0;
    }
}

static THEME_PARSER: GMarkupParser = GMarkupParser { start_element: Some(theme_start), end_element: Some(theme_end), ..GMarkupParser::NONE };

/// # Safety
/// `zip` is a ZipReader; `part` NULL or a C string
#[no_mangle]
pub unsafe extern "C" fn pptx_theme_read(zip: *mut ZipReader, part: *const c_char) -> *mut PptxTheme {
    let t = glib::g_malloc0(std::mem::size_of::<PptxTheme>()).cast::<PptxTheme>();
    (*t).colors = OFFICE_COLORS;
    if !part.is_null() {
        let mut tp = ThemeParse { theme: t, scheme: None, font: 0 };
        zip_xml_parse(zip.cast(), part, MAX_PART, 1, &THEME_PARSER, (&mut tp as *mut ThemeParse).cast(), null_mut());
    }
    if (*t).major.is_null() {
        (*t).major = glib::g_strdup(c"Calibri Light".as_ptr());
    }
    if (*t).minor.is_null() {
        (*t).minor = glib::g_strdup(c"Calibri".as_ptr());
    }
    t
}

/// # Safety
/// `theme` is NULL or a theme of pptx_theme_read()
#[no_mangle]
pub unsafe extern "C" fn pptx_theme_free(theme: *mut PptxTheme) {
    let Some(t) = theme.as_mut() else { return };
    glib::g_free(t.major.cast());
    glib::g_free(t.minor.cast());
    glib::g_free(theme.cast());
}

/// # Safety
/// `theme` is NULL or a PptxTheme
#[no_mangle]
pub unsafe extern "C" fn pptx_theme_font(theme: *const PptxTheme) -> *const c_char {
    theme.as_ref().map_or(null(), |t| t.minor)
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
    let (r, g, b) = (((rgb >> 16) & 0xFF) as f64 / 255.0, ((rgb >> 8) & 0xFF) as f64 / 255.0, (rgb & 0xFF) as f64 / 255.0);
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
#[no_mangle]
pub extern "C" fn pptx_tint(rgb: u32, v: f64) -> u32 {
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

/// # Safety
/// `s` is a LevelStyle whose strings are owned
#[no_mangle]
pub unsafe extern "C" fn pptx_ls_clear(s: *mut LevelStyle) {
    let s = &mut *s;
    glib::g_free(s.font.cast());
    glib::g_free(s.bullet.cast());
    glib::g_free(s.bullet_font.cast());
    std::ptr::write_bytes(s as *mut LevelStyle, 0, 1);
}

/// # Safety
/// `d` and `s` are LevelStyles
#[no_mangle]
pub unsafe extern "C" fn pptx_ls_merge(d: *mut LevelStyle, s: *const LevelStyle) {
    let (d, s) = (&mut *d, &*s);
    let f = s.set;
    if f & LS_MARL != 0 {
        d.marl = s.marl;
    }
    if f & LS_INDENT != 0 {
        d.indent = s.indent;
    }
    if f & LS_ALIGN != 0 {
        d.align = s.align;
    }
    if f & LS_SIZE != 0 {
        d.size = s.size;
    }
    if f & LS_BOLD != 0 {
        d.bold = s.bold;
    }
    if f & LS_ITALIC != 0 {
        d.italic = s.italic;
    }
    if f & LS_UNDERLINE != 0 {
        d.underline = s.underline;
    }
    if f & LS_STRIKE != 0 {
        d.strike = s.strike;
    }
    if f & LS_BASELINE != 0 {
        d.baseline = s.baseline;
    }
    if f & LS_COLOR != 0 {
        d.color = s.color;
    }
    for (bit, dst, src) in [(LS_FONT, &mut d.font, s.font), (LS_BULLET, &mut d.bullet, s.bullet), (LS_BULLET_FONT, &mut d.bullet_font, s.bullet_font)] {
        if f & bit != 0 {
            glib::g_free(dst.cast());
            *dst = glib::g_strdup(src);
        }
    }
    if f & LS_BULLET_COLOR != 0 {
        d.bullet_color = s.bullet_color;
    }
    if f & LS_BULLET_SCALE != 0 {
        d.bullet_scale = s.bullet_scale;
    }
    if f & LS_BEFORE != 0 {
        d.before = s.before;
    }
    if f & LS_AFTER != 0 {
        d.after = s.after;
    }
    if f & LS_LINE != 0 {
        d.line = s.line;
    }
    d.set |= f;
}

/// # Safety
/// `d` and `s` are BodyProps
#[no_mangle]
pub unsafe extern "C" fn pptx_body_merge(d: *mut BodyProps, s: *const BodyProps) {
    let (d, s) = (&mut *d, &*s);
    if s.set & B_ANCHOR != 0 {
        d.anchor = s.anchor;
    }
    if s.set & B_LEFT != 0 {
        d.left = s.left;
    }
    if s.set & B_TOP != 0 {
        d.top = s.top;
    }
    if s.set & B_RIGHT != 0 {
        d.right = s.right;
    }
    if s.set & B_BOTTOM != 0 {
        d.bottom = s.bottom;
    }
    if s.set & B_WRAP != 0 {
        d.no_wrap = s.no_wrap;
    }
    if s.set & B_SCALE != 0 {
        d.font_scale = s.font_scale;
    }
    d.set |= s.set;
}

