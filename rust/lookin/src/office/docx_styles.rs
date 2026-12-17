//! Formatting of Word documents (src/office/docx_styles.h): run and
//! paragraph properties, the styles with their basedOn chains and document
//! defaults (styles.xml), the theme fonts (theme1.xml) and the list
//! numbering with its labels (numbering.xml).

use crate::formats::zip_xml::{zip_xml_attr, zip_xml_local, zip_xml_parse};
use crate::glib::{self, cstr, GMarkupParser, Gboolean};
use crate::office::doc_writer::{doc_para_init, doc_run_init, DocPara, DocRun};
use crate::preview::preview_doc::{preview_color_parse, preview_symbol_text};
use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::ptr::{null, null_mut};

const MAX_PART: usize = 16 * 1024 * 1024;
const MAX_LEVELS: usize = 9;
const MAX_STYLE_CHAIN: usize = 16;
const TWIPS_PER_PT: f64 = 20.0;
const COLOR_NONE: u32 = 0xFFFF_FFFF; // DOC_COLOR_NONE

pub(crate) const RP_BOLD: c_uint = 1 << 0;
const RP_ITALIC: c_uint = 1 << 1;
const RP_UNDERLINE: c_uint = 1 << 2;
const RP_STRIKE: c_uint = 1 << 3;
const RP_CAPS: c_uint = 1 << 4;
const RP_HIDDEN: c_uint = 1 << 5;
const RP_VERT: c_uint = 1 << 6;
pub(crate) const RP_SIZE: c_uint = 1 << 7;
const RP_COLOR: c_uint = 1 << 8;
const RP_HIGHLIGHT: c_uint = 1 << 9;
const RP_FONT: c_uint = 1 << 10;

const PP_ALIGN: c_uint = 1 << 0;
const PP_LEFT: c_uint = 1 << 1;
const PP_RIGHT: c_uint = 1 << 2;
const PP_FIRST: c_uint = 1 << 3;
const PP_BEFORE: c_uint = 1 << 4;
const PP_AFTER: c_uint = 1 << 5;
pub(crate) const PP_NUM: c_uint = 1 << 6;
pub(crate) const PP_LEVEL: c_uint = 1 << 7;
const PP_PAGE_BREAK: c_uint = 1 << 8;
const PP_OUTLINE: c_uint = 1 << 9;

// PreviewAlign
const ALIGN_LEFT: c_int = 0;
const ALIGN_CENTER: c_int = 1;
const ALIGN_RIGHT: c_int = 2;
const ALIGN_JUSTIFY: c_int = 3;

/// DocxRunProps (docx_styles.h)
#[repr(C)]
pub struct DocxRunProps {
    pub(crate) set: c_uint,
    pub(crate) bold: Gboolean,
    pub(crate) italic: Gboolean,
    pub(crate) underline: Gboolean,
    pub(crate) strike: Gboolean,
    pub(crate) caps: Gboolean,
    pub(crate) hidden: Gboolean,
    pub(crate) vert: c_int,
    pub(crate) size: f64,
    pub(crate) color: u32,
    pub(crate) highlight: u32,
    pub(crate) font: *mut c_char,
}

/// DocxParaProps (docx_styles.h)
#[repr(C)]
#[derive(Clone, Copy)]
pub struct DocxParaProps {
    pub(crate) set: c_uint,
    pub(crate) align: c_int,
    pub(crate) left: f64,
    pub(crate) right: f64,
    pub(crate) first: f64,
    pub(crate) before: f64,
    pub(crate) after: f64,
    pub(crate) num_id: c_int,
    pub(crate) ilvl: c_int,
    pub(crate) page_break_before: Gboolean,
    pub(crate) outline: c_int,
}

type Names = *mut *const c_char;

fn run_zero() -> DocxRunProps {
    DocxRunProps { set: 0, bold: 0, italic: 0, underline: 0, strike: 0, caps: 0, hidden: 0, vert: 0, size: 0.0, color: 0, highlight: 0, font: null_mut() }
}

/// A cleared DocxRunProps (docx_run_props_clear() of zeroes)
fn run_new() -> DocxRunProps {
    DocxRunProps { color: COLOR_NONE, highlight: COLOR_NONE, ..run_zero() }
}

fn para_zero() -> DocxParaProps {
    DocxParaProps { set: 0, align: 0, left: 0.0, right: 0.0, first: 0.0, before: 0.0, after: 0.0, num_id: 0, ilvl: 0, page_break_before: 0, outline: 0 }
}

// ---- Attributes ----

unsafe fn attr<'a>(names: Names, values: Names, key: &[u8]) -> Option<&'a [u8]> {
    let mut i = 0;
    while !(*names.add(i)).is_null() {
        if cstr(*names.add(i)) == Some(key) {
            return cstr(*values.add(i));
        }
        i += 1;
    }
    None
}

/// On/off property such as <w:b/> or <w:b w:val="0"/>
unsafe fn attr_on(names: Names, values: Names) -> bool {
    !matches!(attr(names, values, b"w:val"), Some(b"0" | b"false" | b"off"))
}

/// CLAMP() of C (NaN stays NaN)
fn clamp_f(x: f64, lo: f64, hi: f64) -> f64 {
    if x > hi {
        hi
    } else if x < lo {
        lo
    } else {
        x
    }
}

unsafe fn attr_number(names: Names, values: Names, key: &[u8]) -> Option<f64> {
    let v = attr(names, values, key).filter(|v| !v.is_empty())?;
    let (n, used) = glib::ascii_strtod(v);
    if used == 0 {
        return None;
    }
    Some(clamp_f(n, -1e6, 1e6))
}

/// Twips attribute in points
unsafe fn attr_twips(names: Names, values: Names, key: &[u8]) -> Option<f64> {
    attr_number(names, values, key).map(|v| v / TWIPS_PER_PT)
}

// ---- Properties ----

/// # Safety
/// `p` is a DocxRunProps
#[no_mangle]
pub unsafe extern "C" fn docx_run_props_clear(p: *mut DocxRunProps) {
    glib::g_free((*p).font.cast());
    *p = run_new();
}

/// # Safety
/// `dst` and `src` are DocxRunProps
#[no_mangle]
pub unsafe extern "C" fn docx_run_props_merge(dst: *mut DocxRunProps, src: *const DocxRunProps) {
    let (d, src) = (&mut *dst, &*src);
    let s = src.set;
    if s & RP_BOLD != 0 {
        d.bold = src.bold;
    }
    if s & RP_ITALIC != 0 {
        d.italic = src.italic;
    }
    if s & RP_UNDERLINE != 0 {
        d.underline = src.underline;
    }
    if s & RP_STRIKE != 0 {
        d.strike = src.strike;
    }
    if s & RP_CAPS != 0 {
        d.caps = src.caps;
    }
    if s & RP_HIDDEN != 0 {
        d.hidden = src.hidden;
    }
    if s & RP_VERT != 0 {
        d.vert = src.vert;
    }
    if s & RP_SIZE != 0 {
        d.size = src.size;
    }
    if s & RP_COLOR != 0 {
        d.color = src.color;
    }
    if s & RP_HIGHLIGHT != 0 {
        d.highlight = src.highlight;
    }
    if s & RP_FONT != 0 {
        glib::g_free(d.font.cast());
        d.font = cstr(src.font).map_or(null_mut(), glib::strdup);
    }
    d.set |= s;
}

/// # Safety
/// `dst` and `src` are DocxParaProps
#[no_mangle]
pub unsafe extern "C" fn docx_para_props_merge(dst: *mut DocxParaProps, src: *const DocxParaProps) {
    let (d, src) = (&mut *dst, &*src);
    let s = src.set;
    if s & PP_ALIGN != 0 {
        d.align = src.align;
    }
    if s & PP_LEFT != 0 {
        d.left = src.left;
    }
    if s & PP_RIGHT != 0 {
        d.right = src.right;
    }
    if s & PP_FIRST != 0 {
        d.first = src.first;
    }
    if s & PP_BEFORE != 0 {
        d.before = src.before;
    }
    if s & PP_AFTER != 0 {
        d.after = src.after;
    }
    if s & PP_NUM != 0 {
        d.num_id = src.num_id;
    }
    if s & PP_LEVEL != 0 {
        d.ilvl = src.ilvl;
    }
    if s & PP_PAGE_BREAK != 0 {
        d.page_break_before = src.page_break_before;
    }
    if s & PP_OUTLINE != 0 {
        d.outline = src.outline;
    }
    d.set |= s;
}

/// # Safety
/// `p` is a DocxRunProps; `run` a DocRun
#[no_mangle]
pub unsafe extern "C" fn docx_run_props_to_run(p: *const DocxRunProps, run: *mut DocRun) {
    doc_run_init(run);
    let (p, r) = (&*p, &mut *run);
    r.font = p.font;
    r.size = p.size;
    r.bold = p.bold;
    r.italic = p.italic;
    r.underline = p.underline;
    r.strike = p.strike;
    r.caps = p.caps;
    r.vert = p.vert;
    r.color = p.color;
    r.highlight = p.highlight;
}

/// # Safety
/// `p` is a DocxParaProps; `para` a DocPara
#[no_mangle]
pub unsafe extern "C" fn docx_para_props_to_para(p: *const DocxParaProps, para: *mut DocPara) {
    doc_para_init(para);
    let (p, d) = (&*p, &mut *para);
    d.align = p.align;
    d.left = p.left;
    d.right = p.right;
    d.first = p.first;
    d.before = p.before;
    d.after = p.after;
    d.outline = p.outline;
}

/// Highlighter colours of w:highlight
fn highlight_color(name: &[u8]) -> Option<u32> {
    const COLORS: [(&[u8], u32); 16] = [
        (b"yellow", 0xFFFF00),
        (b"green", 0x00FF00),
        (b"cyan", 0x00FFFF),
        (b"magenta", 0xFF00FF),
        (b"blue", 0x0000FF),
        (b"red", 0xFF0000),
        (b"darkBlue", 0x000080),
        (b"darkCyan", 0x008080),
        (b"darkGreen", 0x008000),
        (b"darkMagenta", 0x800080),
        (b"darkRed", 0x800000),
        (b"darkYellow", 0x808000),
        (b"darkGray", 0x808080),
        (b"lightGray", 0xC0C0C0),
        (b"black", 0x000000),
        (b"white", 0xFFFFFF),
    ];
    COLORS.iter().find(|c| c.0 == name).map(|c| c.1)
}

/// preview_color_parse() of bytes
fn color_parse(text: &[u8]) -> Option<u32> {
    let c = glib::cstring(text);
    let mut rgb = 0u32;
    // SAFETY: c is a C string
    (unsafe { preview_color_parse(c.as_ptr(), &mut rgb) } != 0).then_some(rgb)
}

// ---- Styles and theme ----

struct Style {
    based_on: Option<Vec<u8>>,
    /// 1-9 from the name or outline level, 10 for "Title", 0
    heading: c_int,
    rpr: DocxRunProps,
    ppr: DocxParaProps,
}

impl Drop for Style {
    fn drop(&mut self) {
        // SAFETY: the font is NULL or a string of ours
        unsafe { glib::g_free(self.rpr.font.cast()) };
    }
}

/// DocxStyles (opaque in C)
pub struct DocxStyles {
    styles: HashMap<Vec<u8>, Style>,
    default_para: Option<Vec<u8>>,
    rpr: DocxRunProps,
    ppr: DocxParaProps,
    major_font: Option<Vec<u8>>,
    minor_font: Option<Vec<u8>>,
}

impl Drop for DocxStyles {
    fn drop(&mut self) {
        // SAFETY: as Style
        unsafe { glib::g_free(self.rpr.font.cast()) };
    }
}

/// The theme fonts (major, minor) a w:rFonts may name
type Fonts<'a> = Option<(Option<&'a [u8]>, Option<&'a [u8]>)>;

fn fonts_of(s: Option<&DocxStyles>) -> Fonts<'_> {
    s.map(|s| (s.major_font.as_deref(), s.minor_font.as_deref()))
}

unsafe fn run_property(fonts: Fonts, p: &mut DocxRunProps, name: &[u8], names: Names, values: Names) -> bool {
    let val = attr(names, values, b"w:val");
    let on = attr_on(names, values) as Gboolean;
    match name {
        b"w:b" => {
            p.bold = on;
            p.set |= RP_BOLD;
        }
        b"w:i" => {
            p.italic = on;
            p.set |= RP_ITALIC;
        }
        b"w:u" => {
            p.underline = (val != Some(b"none")) as Gboolean;
            p.set |= RP_UNDERLINE;
        }
        b"w:strike" | b"w:dstrike" => {
            p.strike = on;
            p.set |= RP_STRIKE;
        }
        b"w:caps" | b"w:smallCaps" => {
            p.caps = on;
            p.set |= RP_CAPS;
        }
        b"w:vanish" | b"w:webHidden" => {
            p.hidden = on;
            p.set |= RP_HIDDEN;
        }
        b"w:vertAlign" => {
            p.vert = match val {
                Some(b"superscript") => 1,
                Some(b"subscript") => -1,
                _ => 0,
            };
            p.set |= RP_VERT;
        }
        b"w:sz" if attr_number(names, values, b"w:val").is_some_and(|n| n > 0.0) => {
            p.size = attr_number(names, values, b"w:val").unwrap_or_default() / 2.0;
            p.set |= RP_SIZE;
        }
        b"w:color" if val.is_some() => {
            p.color = val.and_then(color_parse).unwrap_or(COLOR_NONE);
            p.set |= RP_COLOR;
        }
        b"w:highlight" if val.is_some() => {
            p.highlight = val.and_then(highlight_color).unwrap_or(COLOR_NONE);
            p.set |= RP_HIGHLIGHT;
        }
        b"w:shd" => {
            if let Some(rgb) = attr(names, values, b"w:fill").and_then(color_parse) {
                if p.set & RP_HIGHLIGHT == 0 {
                    p.highlight = rgb;
                    p.set |= RP_HIGHLIGHT;
                }
            }
        }
        b"w:rFonts" => {
            let mut font = attr(names, values, b"w:ascii").or_else(|| attr(names, values, b"w:hAnsi"));
            let theme = attr(names, values, b"w:asciiTheme");
            if let (None, Some(theme), Some((major, minor))) = (font, theme, fonts) {
                font = if theme.starts_with(b"major") { major } else { minor };
            }
            if let Some(f) = font.filter(|f| !f.is_empty()) {
                glib::g_free(p.font.cast());
                p.font = glib::strdup(f);
                p.set |= RP_FONT;
            }
        }
        _ => return false,
    }
    true
}

unsafe fn para_property(p: &mut DocxParaProps, name: &[u8], names: Names, values: Names) -> bool {
    let val = attr(names, values, b"w:val");
    let number = || attr_number(names, values, b"w:val");
    match name {
        b"w:jc" if val.is_some() => {
            p.align = match val.unwrap_or_default() {
                b"center" => ALIGN_CENTER,
                b"right" | b"end" => ALIGN_RIGHT,
                b"both" | b"distribute" | b"justify" => ALIGN_JUSTIFY,
                _ => ALIGN_LEFT,
            };
            p.set |= PP_ALIGN;
        }
        b"w:ind" => {
            if let Some(n) = attr_twips(names, values, b"w:left").or_else(|| attr_twips(names, values, b"w:start")) {
                p.left = n;
                p.set |= PP_LEFT;
            }
            if let Some(n) = attr_twips(names, values, b"w:right").or_else(|| attr_twips(names, values, b"w:end")) {
                p.right = n;
                p.set |= PP_RIGHT;
            }
            if let Some(n) = attr_twips(names, values, b"w:hanging") {
                // black_box: LLVM would fold -(x / 20) into x / -20, which keeps
                // the sign of a NaN (C flips it)
                p.first = -std::hint::black_box(n);
                p.set |= PP_FIRST;
            } else if let Some(n) = attr_twips(names, values, b"w:firstLine") {
                p.first = n;
                p.set |= PP_FIRST;
            }
        }
        b"w:spacing" => {
            if let Some(n) = attr_twips(names, values, b"w:before") {
                p.before = n;
                p.set |= PP_BEFORE;
            }
            if let Some(n) = attr_twips(names, values, b"w:after") {
                p.after = n;
                p.set |= PP_AFTER;
            }
        }
        b"w:numId" if number().is_some() => {
            p.num_id = glib::c_int_of(number().unwrap_or_default());
            p.set |= PP_NUM;
        }
        b"w:ilvl" if number().is_some() => {
            p.ilvl = glib::c_int_of(number().unwrap_or_default()).clamp(0, MAX_LEVELS as c_int - 1);
            p.set |= PP_LEVEL;
        }
        b"w:pageBreakBefore" => {
            p.page_break_before = attr_on(names, values) as Gboolean;
            p.set |= PP_PAGE_BREAK;
        }
        b"w:outlineLvl" if number().is_some() => {
            // 0-8: Heading 1-9, 9: body text
            let n = number().unwrap_or_default();
            p.outline = if (0.0..9.0).contains(&n) { glib::c_int_of(n) + 1 } else { 0 };
            p.set |= PP_OUTLINE;
        }
        _ => return false,
    }
    true
}

/// # Safety
/// `styles` is NULL or a DocxStyles; `p` a DocxRunProps; the others the
/// arguments of a GMarkup start element
#[no_mangle]
pub unsafe extern "C" fn docx_run_property(styles: *const c_void, p: *mut DocxRunProps, name: *const c_char, names: Names, values: Names) -> Gboolean {
    run_property(fonts_of(styles.cast::<DocxStyles>().as_ref()), &mut *p, cstr(name).unwrap_or_default(), names, values) as Gboolean
}

/// # Safety
/// `p` is a DocxParaProps; the others the arguments of a GMarkup start
/// element
#[no_mangle]
pub unsafe extern "C" fn docx_para_property(p: *mut DocxParaProps, name: *const c_char, names: Names, values: Names) -> Gboolean {
    para_property(&mut *p, cstr(name).unwrap_or_default(), names, values) as Gboolean
}

struct StylesParse<'a> {
    styles: &'a mut DocxStyles,
    /// styleId of the style being read
    cur: Option<Vec<u8>>,
    in_rpr_default: bool,
    in_ppr_default: bool,
    in_ppr: bool,
    in_rpr: bool,
    skip: c_int,
}

unsafe extern "C" fn styles_start(_ctx: *mut c_void, name: *const c_char, names: Names, values: Names, data: *mut c_void, _error: *mut *mut c_void) {
    let sp = &mut *data.cast::<StylesParse>();
    let name = cstr(name).unwrap_or_default();
    if sp.skip > 0 || matches!(name, b"w:tblStylePr" | b"w:tblPr" | b"w:trPr" | b"w:tcPr") {
        sp.skip += 1;
        return;
    }
    let cur_set = sp.cur.is_some();
    if name == b"w:rPrDefault" {
        sp.in_rpr_default = true;
    } else if name == b"w:pPrDefault" {
        sp.in_ppr_default = true;
    } else if name == b"w:style" {
        sp.cur = None;
        if let Some(id) = attr(names, values, b"w:styleId") {
            let st = Style { based_on: None, heading: 0, rpr: run_new(), ppr: para_zero() };
            sp.styles.styles.insert(id.to_vec(), st);
            sp.cur = Some(id.to_vec());
            if attr(names, values, b"w:type") == Some(b"paragraph") && attr(names, values, b"w:default") == Some(b"1") && sp.styles.default_para.is_none() {
                sp.styles.default_para = Some(id.to_vec());
            }
        }
    } else if name == b"w:name" && cur_set {
        let st = sp.cur_style();
        let v = attr(names, values, b"w:val");
        if v.unwrap_or_default().eq_ignore_ascii_case(b"title") {
            st.heading = 10;
        } else if let Some(v) = v.filter(|v| v.len() >= 8 && v[..8].eq_ignore_ascii_case(b"heading ")) {
            if let Some(&d @ b'1'..=b'9') = v.get(8) {
                st.heading = (d - b'0') as c_int;
            }
        }
    } else if sp.in_ppr && cur_set && name == b"w:outlineLvl" {
        let lvl = attr(names, values, b"w:val").map_or(9, |v| glib::ascii_strtoll(v).0 as c_int);
        let st = sp.cur_style();
        if st.heading == 0 && (0..9).contains(&lvl) {
            st.heading = lvl + 1;
        }
    } else if name == b"w:basedOn" && cur_set {
        let v = attr(names, values, b"w:val").map(|v| v.to_vec());
        sp.cur_style().based_on = v;
    } else if name == b"w:pPr" {
        sp.in_ppr = true;
    } else if name == b"w:rPr" {
        sp.in_rpr = true;
    } else if sp.in_rpr {
        let DocxStyles { styles, rpr, major_font, minor_font, .. } = &mut *sp.styles;
        let fonts = Some((major_font.as_deref(), minor_font.as_deref()));
        if let Some(id) = &sp.cur {
            let st = styles.get_mut(id).expect("the current style is in the table");
            run_property(fonts, &mut st.rpr, name, names, values);
        } else if sp.in_rpr_default {
            run_property(fonts, rpr, name, names, values);
        }
    } else if sp.in_ppr {
        if cur_set {
            para_property(&mut sp.cur_style().ppr, name, names, values);
        } else if sp.in_ppr_default {
            para_property(&mut sp.styles.ppr, name, names, values);
        }
    }
}

impl StylesParse<'_> {
    fn cur_style(&mut self) -> &mut Style {
        let id = self.cur.as_ref().expect("a current style");
        self.styles.styles.get_mut(id).expect("the current style is in the table")
    }
}

unsafe extern "C" fn styles_end(_ctx: *mut c_void, name: *const c_char, data: *mut c_void, _error: *mut *mut c_void) {
    let sp = &mut *data.cast::<StylesParse>();
    if sp.skip > 0 {
        sp.skip -= 1;
        return;
    }
    match cstr(name).unwrap_or_default() {
        b"w:style" => sp.cur = None,
        b"w:rPrDefault" => sp.in_rpr_default = false,
        b"w:pPrDefault" => sp.in_ppr_default = false,
        b"w:pPr" => sp.in_ppr = false,
        b"w:rPr" => sp.in_rpr = false,
        _ => {}
    }
}

static STYLES_PARSER: GMarkupParser = GMarkupParser { start_element: Some(styles_start), end_element: Some(styles_end), ..GMarkupParser::NONE };

struct ThemeParse<'a> {
    styles: &'a mut DocxStyles,
    /// 1 major, 2 minor, 0 elsewhere
    in_major: c_int,
}

unsafe extern "C" fn theme_start(_ctx: *mut c_void, name: *const c_char, names: Names, values: Names, data: *mut c_void, _error: *mut *mut c_void) {
    let tp = &mut *data.cast::<ThemeParse>();
    let local = cstr(zip_xml_local(name)).unwrap_or_default();
    if local == b"majorFont" {
        tp.in_major = 1;
    } else if local == b"minorFont" {
        tp.in_major = 2;
    } else if local == b"latin" && tp.in_major > 0 {
        let face = cstr(zip_xml_attr(names, values, c"typeface".as_ptr()));
        let slot = if tp.in_major == 1 { &mut tp.styles.major_font } else { &mut tp.styles.minor_font };
        if let Some(f) = face.filter(|f| !f.is_empty()) {
            if slot.is_none() {
                *slot = Some(f.to_vec());
            }
        }
    }
}

unsafe extern "C" fn theme_end(_ctx: *mut c_void, name: *const c_char, data: *mut c_void, _error: *mut *mut c_void) {
    let local = cstr(zip_xml_local(name)).unwrap_or_default();
    if local == b"majorFont" || local == b"minorFont" {
        (*data.cast::<ThemeParse>()).in_major = 0;
    }
}

static THEME_PARSER: GMarkupParser = GMarkupParser { start_element: Some(theme_start), end_element: Some(theme_end), ..GMarkupParser::NONE };

/// # Safety
/// `zip` is a ZipReader; the parts NULL or C strings
#[no_mangle]
pub unsafe extern "C" fn docx_styles_read(zip: *mut c_void, styles_part: *const c_char, theme_part: *const c_char) -> *mut c_void {
    let mut s = Box::new(DocxStyles { styles: HashMap::new(), default_para: None, rpr: run_new(), ppr: para_zero(), major_font: None, minor_font: None });
    if !theme_part.is_null() {
        let mut tp = ThemeParse { styles: &mut s, in_major: 0 };
        zip_xml_parse(zip, theme_part, MAX_PART, 1, &THEME_PARSER, (&mut tp as *mut ThemeParse).cast(), null_mut());
    }
    if !styles_part.is_null() {
        let mut sp = StylesParse { styles: &mut s, cur: None, in_rpr_default: false, in_ppr_default: false, in_ppr: false, in_rpr: false, skip: 0 };
        zip_xml_parse(zip, styles_part, MAX_PART, 1, &STYLES_PARSER, (&mut sp as *mut StylesParse).cast(), null_mut());
    }
    if s.rpr.set & RP_FONT == 0 {
        if let Some(f) = &s.minor_font {
            s.rpr.font = glib::strdup(f);
            s.rpr.set |= RP_FONT;
        }
    }
    Box::into_raw(s).cast()
}

/// # Safety
/// `s` is NULL or a DocxStyles of docx_styles_read()
#[no_mangle]
pub unsafe extern "C" fn docx_styles_free(s: *mut c_void) {
    if !s.is_null() {
        drop(Box::from_raw(s.cast::<DocxStyles>()));
    }
}

/// Styles from the base of the chain to id itself
fn style_chain<'a>(s: &'a DocxStyles, id: Option<&[u8]>) -> Vec<&'a Style> {
    let mut chain = Vec::new();
    let mut st = id.and_then(|id| s.styles.get(id));
    while let Some(style) = st.filter(|_| chain.len() < MAX_STYLE_CHAIN) {
        chain.insert(0, style);
        st = style.based_on.as_deref().and_then(|b| s.styles.get(b));
    }
    chain
}

/// # Safety
/// `styles` is a DocxStyles; `para_style` NULL or a C string; `out` a
/// DocxParaProps
#[no_mangle]
pub unsafe extern "C" fn docx_styles_para(styles: *const c_void, para_style: *const c_char, out: *mut DocxParaProps) {
    let s = &*styles.cast::<DocxStyles>();
    let out = &mut *out;
    *out = para_zero();
    docx_para_props_merge(out, &s.ppr);
    let id = cstr(para_style).or(s.default_para.as_deref());
    let mut heading = 0;
    for st in style_chain(s, id) {
        docx_para_props_merge(out, &st.ppr);
        if st.heading > 0 {
            heading = st.heading;
        }
    }
    // Title (10) is no outline level in Word
    if heading > 0 && heading <= 9 {
        out.outline = heading;
        out.set |= PP_OUTLINE;
    }
}

/// # Safety
/// `styles` is a DocxStyles; the styles NULL or C strings; `out` a
/// DocxRunProps (overwritten)
#[no_mangle]
pub unsafe extern "C" fn docx_styles_run(styles: *const c_void, para_style: *const c_char, run_style: *const c_char, out: *mut DocxRunProps) {
    const SIZES: [f64; 11] = [0.0, 16.0, 13.0, 12.0, 11.0, 11.0, 11.0, 11.0, 11.0, 11.0, 28.0];
    let s = &*styles.cast::<DocxStyles>();
    std::ptr::write(out, run_new());
    let out = &mut *out;
    docx_run_props_merge(out, &s.rpr);
    let ids = [cstr(para_style).or(s.default_para.as_deref()), cstr(run_style)];
    for (k, id) in ids.into_iter().enumerate() {
        let mut styled = 0;
        let mut heading = 0;
        for st in style_chain(s, id) {
            docx_run_props_merge(out, &st.rpr);
            styled |= st.rpr.set;
            if st.heading > 0 {
                heading = st.heading;
            }
        }
        // A heading style without formatting of its own: Word's default look
        if k == 0 && heading > 0 && styled & (RP_SIZE | RP_BOLD) == 0 {
            let size = SIZES[heading as usize];
            out.size = if size > out.size { size } else { out.size };
            out.bold = (heading <= 9) as Gboolean;
            out.set |= RP_SIZE | RP_BOLD;
        }
    }
}

// ---- Numbering ----

struct Level {
    start: c_int,
    /// numFmt: decimal, bullet, lowerLetter...
    format: Option<Vec<u8>>,
    /// lvlText: "%1.", "•"
    text: Option<Vec<u8>>,
    ppr: DocxParaProps,
    rpr: DocxRunProps,
}

impl Drop for Level {
    fn drop(&mut self) {
        // SAFETY: as Style
        unsafe { glib::g_free(self.rpr.font.cast()) };
    }
}

struct AbstractNum {
    levels: [Level; MAX_LEVELS],
}

struct Num {
    abstract_id: c_int,
    /// -1: none
    start_override: [c_int; MAX_LEVELS],
    /// items seen per level
    counts: [c_int; MAX_LEVELS],
}

/// DocxNumbering (opaque in C)
pub struct DocxNumbering {
    /// abstractNumId + 1 -> levels
    abstracts: HashMap<c_int, AbstractNum>,
    nums: HashMap<c_int, Num>,
}

struct NumParse<'a> {
    num: &'a mut DocxNumbering,
    styles: Option<&'a DocxStyles>,
    /// key of the abstract being read
    abs: Option<c_int>,
    lvl: c_int,
    cur_num: Option<c_int>,
    override_lvl: c_int,
    in_ppr: bool,
    in_rpr: bool,
}

/// A level index of an attribute, -1 when absent or out of range
unsafe fn level_attr(names: Names, values: Names, key: &[u8]) -> c_int {
    match attr_number(names, values, key) {
        Some(n) if n >= 0.0 && n < MAX_LEVELS as f64 => glib::c_int_of(n),
        _ => -1,
    }
}

unsafe extern "C" fn num_start(_ctx: *mut c_void, name: *const c_char, names: Names, values: Names, data: *mut c_void, _error: *mut *mut c_void) {
    let np = &mut *data.cast::<NumParse>();
    let name = cstr(name).unwrap_or_default();
    let val = attr(names, values, b"w:val");
    let number = |key: &[u8]| attr_number(names, values, key);
    if name == b"w:abstractNum" {
        np.abs = None;
        np.lvl = -1;
        if let Some(n) = number(b"w:abstractNumId") {
            let key = glib::c_int_of(n).wrapping_add(1);
            let levels = std::array::from_fn(|_| Level { start: 1, format: None, text: None, ppr: para_zero(), rpr: run_new() });
            np.num.abstracts.insert(key, AbstractNum { levels });
            np.abs = Some(key);
        }
    } else if np.abs.is_some() && name == b"w:lvl" {
        np.lvl = level_attr(names, values, b"w:ilvl");
    } else if let (Some(key), true) = (np.abs, np.lvl >= 0) {
        let fonts = fonts_of(np.styles);
        let l = &mut np.num.abstracts.get_mut(&key).expect("the current abstract is in the table").levels[np.lvl as usize];
        if name == b"w:pPr" {
            np.in_ppr = true;
        } else if name == b"w:rPr" {
            np.in_rpr = true;
        } else if np.in_ppr {
            para_property(&mut l.ppr, name, names, values);
        } else if np.in_rpr {
            run_property(fonts, &mut l.rpr, name, names, values);
        } else if name == b"w:start" && number(b"w:val").is_some() {
            l.start = glib::c_int_of(number(b"w:val").unwrap_or_default());
        } else if name == b"w:numFmt" && val.is_some() {
            l.format = val.map(|v| v.to_vec());
        } else if name == b"w:lvlText" && val.is_some() {
            l.text = val.map(|v| v.to_vec());
        }
    } else if name == b"w:num" && number(b"w:numId").is_some() {
        let key = glib::c_int_of(number(b"w:numId").unwrap_or_default());
        np.num.nums.insert(key, Num { abstract_id: -1, start_override: [-1; MAX_LEVELS], counts: [0; MAX_LEVELS] });
        np.cur_num = Some(key);
    } else if let Some(key) = np.cur_num {
        let n = np.num.nums.get_mut(&key).expect("the current num is in the table");
        if name == b"w:abstractNumId" && number(b"w:val").is_some() {
            n.abstract_id = glib::c_int_of(number(b"w:val").unwrap_or_default());
        } else if name == b"w:lvlOverride" {
            np.override_lvl = level_attr(names, values, b"w:ilvl");
        } else if np.override_lvl >= 0 && name == b"w:startOverride" && number(b"w:val").is_some() {
            n.start_override[np.override_lvl as usize] = glib::c_int_of(number(b"w:val").unwrap_or_default());
        }
    }
}

unsafe extern "C" fn num_end(_ctx: *mut c_void, name: *const c_char, data: *mut c_void, _error: *mut *mut c_void) {
    let np = &mut *data.cast::<NumParse>();
    match cstr(name).unwrap_or_default() {
        b"w:abstractNum" => np.abs = None,
        b"w:lvl" => np.lvl = -1,
        b"w:num" => np.cur_num = None,
        b"w:lvlOverride" => np.override_lvl = -1,
        b"w:pPr" => np.in_ppr = false,
        b"w:rPr" => np.in_rpr = false,
        _ => {}
    }
}

static NUM_PARSER: GMarkupParser = GMarkupParser { start_element: Some(num_start), end_element: Some(num_end), ..GMarkupParser::NONE };

/// # Safety
/// `zip` is a ZipReader; `part` NULL or a C string; `styles` NULL or a
/// DocxStyles
#[no_mangle]
pub unsafe extern "C" fn docx_numbering_read(zip: *mut c_void, part: *const c_char, styles: *const c_void) -> *mut c_void {
    let mut num = Box::new(DocxNumbering { abstracts: HashMap::new(), nums: HashMap::new() });
    if !part.is_null() {
        let mut np = NumParse { num: &mut num, styles: styles.cast::<DocxStyles>().as_ref(), abs: None, lvl: -1, cur_num: None, override_lvl: -1, in_ppr: false, in_rpr: false };
        zip_xml_parse(zip, part, MAX_PART, 1, &NUM_PARSER, (&mut np as *mut NumParse).cast(), null_mut());
    }
    Box::into_raw(num).cast()
}

/// # Safety
/// `num` is NULL or a DocxNumbering of docx_numbering_read()
#[no_mangle]
pub unsafe extern "C" fn docx_numbering_free(num: *mut c_void) {
    if !num.is_null() {
        drop(Box::from_raw(num.cast::<DocxNumbering>()));
    }
}

/// a..z, then aa..zz like Word
fn append_letters(out: &mut Vec<u8>, n: c_int, base: u8) {
    let n = n.max(1);
    let repeat = (n - 1) / 26 + 1;
    for _ in 0..repeat.min(8) {
        out.push(base + ((n - 1) % 26) as u8);
    }
}

fn append_roman(out: &mut Vec<u8>, n: c_int, upper: bool) {
    const ROMAN: [(c_int, &[u8]); 13] = [(1000, b"m"), (900, b"cm"), (500, b"d"), (400, b"cd"), (100, b"c"), (90, b"xc"), (50, b"l"), (40, b"xl"), (10, b"x"), (9, b"ix"), (5, b"v"), (4, b"iv"), (1, b"i")];
    let mut n = n.clamp(1, 3999);
    for (value, digits) in ROMAN {
        while n >= value {
            out.extend(digits.iter().map(|&d| if upper { d.to_ascii_uppercase() } else { d }));
            n -= value;
        }
    }
}

fn append_number(out: &mut Vec<u8>, n: c_int, format: Option<&[u8]>) {
    match format {
        Some(b"lowerLetter") => append_letters(out, n, b'a'),
        Some(b"upperLetter") => append_letters(out, n, b'A'),
        Some(b"lowerRoman") => append_roman(out, n, false),
        Some(b"upperRoman") => append_roman(out, n, true),
        Some(b"decimalZero") => out.extend_from_slice(format!("{n:02}").as_bytes()),
        Some(b"none") => {}
        _ => out.extend_from_slice(n.to_string().as_bytes()),
    }
}

/// # Safety
/// `num` is NULL or a DocxNumbering; `para` a DocxParaProps; `label_run`
/// a DocxRunProps
#[no_mangle]
pub unsafe extern "C" fn docx_numbering_label(num: *mut c_void, num_id: c_int, ilvl: c_int, para: *mut DocxParaProps, label_run: *mut DocxRunProps) -> *mut c_char {
    let Some(num) = num.cast::<DocxNumbering>().as_mut() else { return null_mut() };
    let Some(n) = num.nums.get_mut(&num_id) else { return null_mut() };
    let Some(a) = num.abstracts.get(&n.abstract_id.wrapping_add(1)) else { return null_mut() };
    let ilvl = ilvl.clamp(0, MAX_LEVELS as c_int - 1) as usize;
    n.counts[ilvl] = n.counts[ilvl].wrapping_add(1);
    for c in &mut n.counts[ilvl + 1..] {
        *c = 0;
    }
    let level = &a.levels[ilvl];
    docx_para_props_merge(para, &level.ppr);
    docx_run_props_merge(label_run, &level.rpr);
    if level.format.as_deref() == Some(b"bullet") {
        let text = level.text.as_deref().map(glib::cstring);
        return preview_symbol_text(text.as_ref().map_or(null(), |t| t.as_ptr()), level.rpr.font);
    }
    let fallback = [b'%', b'1' + ilvl as u8, b'.'];
    let text = level.text.as_deref().unwrap_or(&fallback);
    let mut out = Vec::new();
    let mut i = 0;
    while i < text.len() {
        if text[i] == b'%' && matches!(text.get(i + 1), Some(b'1'..=b'9')) {
            let l = (text[i + 1] - b'1') as usize;
            let start = if n.start_override[l] >= 0 { n.start_override[l] } else { a.levels[l].start };
            append_number(&mut out, start.wrapping_add(n.counts[l].max(1)).wrapping_sub(1), a.levels[l].format.as_deref());
            i += 2;
        } else {
            out.push(text[i]);
            i += 1;
        }
    }
    if out.is_empty() {
        null_mut()
    } else {
        glib::strdup(&out)
    }
}
