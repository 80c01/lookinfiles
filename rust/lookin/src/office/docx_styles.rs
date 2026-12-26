//! Formatting of Word documents (office/docx_styles.rs): run and
//! paragraph properties, the styles with their basedOn chains and document
//! defaults (styles.xml), the theme fonts (theme1.xml) and the list
//! numbering with its labels (numbering.xml).

#![forbid(unsafe_code)]

use crate::formats::zip_reader::ZipReader;
use crate::formats::zip_xml::{xml_attr, xml_local, zip_xml_read};
use crate::glib::{self, MarkupFlow, MarkupHandler};
use crate::office::doc_writer::{DocPara, DocRun};
use crate::preview::preview_doc::Align;
use crate::preview::preview_doc::{color_parse, symbol_text};
use std::collections::HashMap;

const MAX_PART: usize = 16 * 1024 * 1024;
const MAX_LEVELS: usize = 9;
const MAX_STYLE_CHAIN: usize = 16;
const TWIPS_PER_PT: f64 = 20.0;
const COLOR_NONE: u32 = 0xFFFF_FFFF; // DOC_COLOR_NONE

bitflags::bitflags! {
    /// The run properties set
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct RunSet: u32 {
        const BOLD = 1 << 0;
        const ITALIC = 1 << 1;
        const UNDERLINE = 1 << 2;
        const STRIKE = 1 << 3;
        const CAPS = 1 << 4;
        const HIDDEN = 1 << 5;
        const VERT = 1 << 6;
        const SIZE = 1 << 7;
        const COLOR = 1 << 8;
        const HIGHLIGHT = 1 << 9;
        const FONT = 1 << 10;
    }
}

bitflags::bitflags! {
    /// The paragraph properties set
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct ParaSet: u32 {
        const ALIGN = 1 << 0;
        const LEFT = 1 << 1;
        const RIGHT = 1 << 2;
        const FIRST = 1 << 3;
        const BEFORE = 1 << 4;
        const AFTER = 1 << 5;
        const NUM = 1 << 6;
        const LEVEL = 1 << 7;
        const PAGE_BREAK = 1 << 8;
        const OUTLINE = 1 << 9;
    }
}

// PreviewAlign

/// Run properties: the set ones are flagged in set
#[derive(Clone, Debug)]
pub struct DocxRunProps {
    pub set: RunSet,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub caps: bool,
    pub hidden: bool,
    pub vert: i32,
    pub size: f64,
    pub color: u32,
    pub highlight: u32,
    pub font: Option<Vec<u8>>,
}

impl Default for DocxRunProps {
    /// Cleared properties (docx_run_props_clear())
    fn default() -> DocxRunProps {
        DocxRunProps {
            set: RunSet::empty(),
            bold: false,
            italic: false,
            underline: false,
            strike: false,
            caps: false,
            hidden: false,
            vert: 0,
            size: 0.0,
            color: COLOR_NONE,
            highlight: COLOR_NONE,
            font: None,
        }
    }
}

/// Paragraph properties: the set ones are flagged in set (PP_*)
#[derive(Clone, Copy, Debug, Default)]
pub struct DocxParaProps {
    pub set: ParaSet,
    pub align: Align,
    pub left: f64,
    pub right: f64,
    pub first: f64,
    pub before: f64,
    pub after: f64,
    pub num_id: i32,
    pub ilvl: i32,
    pub page_break_before: bool,
    pub outline: i32,
}

/// The attributes of an element, by full name ("w:val")
type Attrs<'a> = &'a [(&'a [u8], &'a [u8])];

// ---- Attributes ----

fn attr<'a>(attrs: Attrs<'a>, key: &[u8]) -> Option<&'a [u8]> {
    attrs.iter().find(|(n, _)| *n == key).map(|&(_, v)| v)
}

/// On/off property such as <w:b/> or <w:b w:val="0"/>
fn attr_on(attrs: Attrs) -> bool {
    !matches!(attr(attrs, b"w:val"), Some(b"0" | b"false" | b"off"))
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

fn attr_number(attrs: Attrs, key: &[u8]) -> Option<f64> {
    let v = attr(attrs, key).filter(|v| !v.is_empty())?;
    let (n, used) = glib::ascii_strtod(v);
    if used == 0 {
        return None;
    }
    Some(clamp_f(n, -1e6, 1e6))
}

/// Twips attribute in points
fn attr_twips(attrs: Attrs, key: &[u8]) -> Option<f64> {
    attr_number(attrs, key).map(|v| v / TWIPS_PER_PT)
}

// ---- Properties ----

impl DocxRunProps {
    /// The properties src sets, over d
    pub fn merge(&mut self, src: &DocxRunProps) {
        let s = src.set;
        if s.contains(RunSet::BOLD) {
            self.bold = src.bold;
        }
        if s.contains(RunSet::ITALIC) {
            self.italic = src.italic;
        }
        if s.contains(RunSet::UNDERLINE) {
            self.underline = src.underline;
        }
        if s.contains(RunSet::STRIKE) {
            self.strike = src.strike;
        }
        if s.contains(RunSet::CAPS) {
            self.caps = src.caps;
        }
        if s.contains(RunSet::HIDDEN) {
            self.hidden = src.hidden;
        }
        if s.contains(RunSet::VERT) {
            self.vert = src.vert;
        }
        if s.contains(RunSet::SIZE) {
            self.size = src.size;
        }
        if s.contains(RunSet::COLOR) {
            self.color = src.color;
        }
        if s.contains(RunSet::HIGHLIGHT) {
            self.highlight = src.highlight;
        }
        if s.contains(RunSet::FONT) {
            self.font = src.font.clone();
        }
        self.set |= s;
    }
}

impl DocxParaProps {
    /// The properties src sets, over d
    pub fn merge(&mut self, src: &DocxParaProps) {
        let s = src.set;
        if s.contains(ParaSet::ALIGN) {
            self.align = src.align;
        }
        if s.contains(ParaSet::LEFT) {
            self.left = src.left;
        }
        if s.contains(ParaSet::RIGHT) {
            self.right = src.right;
        }
        if s.contains(ParaSet::FIRST) {
            self.first = src.first;
        }
        if s.contains(ParaSet::BEFORE) {
            self.before = src.before;
        }
        if s.contains(ParaSet::AFTER) {
            self.after = src.after;
        }
        if s.contains(ParaSet::NUM) {
            self.num_id = src.num_id;
        }
        if s.contains(ParaSet::LEVEL) {
            self.ilvl = src.ilvl;
        }
        if s.contains(ParaSet::PAGE_BREAK) {
            self.page_break_before = src.page_break_before;
        }
        if s.contains(ParaSet::OUTLINE) {
            self.outline = src.outline;
        }
        self.set |= s;
    }
}

impl DocxRunProps {
    /// The run format of properties
    pub fn to_run(&self) -> DocRun {
        let mut r = DocRun::plain();
        r.font = self.font.clone();
        r.size = self.size;
        r.bold = self.bold;
        r.italic = self.italic;
        r.underline = self.underline;
        r.strike = self.strike;
        r.caps = self.caps;
        r.vert = self.vert;
        r.color = self.color;
        r.highlight = self.highlight;
        r
    }
}

impl DocxParaProps {
    /// The paragraph layout of properties
    pub fn to_para(&self) -> DocPara {
        let mut d = DocPara::plain();
        d.align = self.align;
        d.left = self.left;
        d.right = self.right;
        d.first = self.first;
        d.before = self.before;
        d.after = self.after;
        d.outline = self.outline;
        d
    }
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

// ---- Styles and theme ----

struct Style {
    based_on: Option<Vec<u8>>,
    /// 1-9 from the name or outline level, 10 for "Title", 0
    heading: i32,
    rpr: DocxRunProps,
    ppr: DocxParaProps,
}

/// The styles of a document, its defaults and theme fonts
pub struct DocxStyles {
    styles: HashMap<Vec<u8>, Style>,
    default_para: Option<Vec<u8>>,
    rpr: DocxRunProps,
    ppr: DocxParaProps,
    major_font: Option<Vec<u8>>,
    minor_font: Option<Vec<u8>>,
}

/// The theme fonts (major, minor) a w:rFonts may name
type Fonts<'a> = Option<(Option<&'a [u8]>, Option<&'a [u8]>)>;

fn fonts_of(s: Option<&DocxStyles>) -> Fonts<'_> {
    s.map(|s| (s.major_font.as_deref(), s.minor_font.as_deref()))
}

fn run_property(fonts: Fonts, p: &mut DocxRunProps, name: &[u8], attrs: Attrs) -> bool {
    let val = attr(attrs, b"w:val");
    let on = attr_on(attrs);
    match name {
        b"w:b" => {
            p.bold = on;
            p.set |= RunSet::BOLD;
        }
        b"w:i" => {
            p.italic = on;
            p.set |= RunSet::ITALIC;
        }
        b"w:u" => {
            p.underline = val != Some(b"none");
            p.set |= RunSet::UNDERLINE;
        }
        b"w:strike" | b"w:dstrike" => {
            p.strike = on;
            p.set |= RunSet::STRIKE;
        }
        b"w:caps" | b"w:smallCaps" => {
            p.caps = on;
            p.set |= RunSet::CAPS;
        }
        b"w:vanish" | b"w:webHidden" => {
            p.hidden = on;
            p.set |= RunSet::HIDDEN;
        }
        b"w:vertAlign" => {
            p.vert = match val {
                Some(b"superscript") => 1,
                Some(b"subscript") => -1,
                _ => 0,
            };
            p.set |= RunSet::VERT;
        }
        b"w:sz" if attr_number(attrs, b"w:val").is_some_and(|n| n > 0.0) => {
            p.size = attr_number(attrs, b"w:val").unwrap_or_default() / 2.0;
            p.set |= RunSet::SIZE;
        }
        b"w:color" if val.is_some() => {
            p.color = val.and_then(color_parse).unwrap_or(COLOR_NONE);
            p.set |= RunSet::COLOR;
        }
        b"w:highlight" if val.is_some() => {
            p.highlight = val.and_then(highlight_color).unwrap_or(COLOR_NONE);
            p.set |= RunSet::HIGHLIGHT;
        }
        b"w:shd" => {
            if let Some(rgb) = attr(attrs, b"w:fill").and_then(color_parse) {
                if !p.set.contains(RunSet::HIGHLIGHT) {
                    p.highlight = rgb;
                    p.set |= RunSet::HIGHLIGHT;
                }
            }
        }
        b"w:rFonts" => {
            let mut font = attr(attrs, b"w:ascii").or_else(|| attr(attrs, b"w:hAnsi"));
            let theme = attr(attrs, b"w:asciiTheme");
            if let (None, Some(theme), Some((major, minor))) = (font, theme, fonts) {
                font = if theme.starts_with(b"major") { major } else { minor };
            }
            if let Some(f) = font.filter(|f| !f.is_empty()) {
                p.font = Some(f.to_vec());
                p.set |= RunSet::FONT;
            }
        }
        _ => return false,
    }
    true
}

impl DocxParaProps {
    /// A paragraph property element (w:jc, w:ind...) into p: false if it is
    /// none
    pub fn set_property(&mut self, name: &[u8], attrs: Attrs) -> bool {
        let val = attr(attrs, b"w:val");
        let number = || attr_number(attrs, b"w:val");
        match name {
            b"w:jc" if val.is_some() => {
                self.align = match val.unwrap_or_default() {
                    b"center" => Align::Center,
                    b"right" | b"end" => Align::Right,
                    b"both" | b"distribute" | b"justify" => Align::Justify,
                    _ => Align::Left,
                };
                self.set |= ParaSet::ALIGN;
            }
            b"w:ind" => {
                if let Some(n) = attr_twips(attrs, b"w:left").or_else(|| attr_twips(attrs, b"w:start")) {
                    self.left = n;
                    self.set |= ParaSet::LEFT;
                }
                if let Some(n) = attr_twips(attrs, b"w:right").or_else(|| attr_twips(attrs, b"w:end")) {
                    self.right = n;
                    self.set |= ParaSet::RIGHT;
                }
                if let Some(n) = attr_twips(attrs, b"w:hanging") {
                    // black_box: LLVM would fold -(x / 20) into x / -20, which keeps
                    // the sign of a NaN (C flips it)
                    self.first = -std::hint::black_box(n);
                    self.set |= ParaSet::FIRST;
                } else if let Some(n) = attr_twips(attrs, b"w:firstLine") {
                    self.first = n;
                    self.set |= ParaSet::FIRST;
                }
            }
            b"w:spacing" => {
                if let Some(n) = attr_twips(attrs, b"w:before") {
                    self.before = n;
                    self.set |= ParaSet::BEFORE;
                }
                if let Some(n) = attr_twips(attrs, b"w:after") {
                    self.after = n;
                    self.set |= ParaSet::AFTER;
                }
            }
            b"w:numId" if number().is_some() => {
                self.num_id = glib::c_int_of(number().unwrap_or_default());
                self.set |= ParaSet::NUM;
            }
            b"w:ilvl" if number().is_some() => {
                self.ilvl = glib::c_int_of(number().unwrap_or_default()).clamp(0, MAX_LEVELS as i32 - 1);
                self.set |= ParaSet::LEVEL;
            }
            b"w:pageBreakBefore" => {
                self.page_break_before = attr_on(attrs);
                self.set |= ParaSet::PAGE_BREAK;
            }
            b"w:outlineLvl" if number().is_some() => {
                // 0-8: Heading 1-9, 9: body text
                let n = number().unwrap_or_default();
                self.outline = if (0.0..9.0).contains(&n) { glib::c_int_of(n) + 1 } else { 0 };
                self.set |= ParaSet::OUTLINE;
            }
            _ => return false,
        }
        true
    }
}

/// A run property element (w:b, w:sz...) into p: false if it is none
pub fn docx_run_property(styles: Option<&DocxStyles>, p: &mut DocxRunProps, name: &[u8], attrs: Attrs) -> bool {
    run_property(fonts_of(styles), p, name, attrs)
}

struct StylesParse<'a> {
    styles: &'a mut DocxStyles,
    /// styleId of the style being read
    cur: Option<Vec<u8>>,
    in_rpr_default: bool,
    in_ppr_default: bool,
    in_ppr: bool,
    in_rpr: bool,
    skip: i32,
}

impl MarkupHandler for StylesParse<'_> {
    fn start(&mut self, name: &[u8], attrs: Attrs) -> MarkupFlow {
        let sp = self;
        if sp.skip > 0 || matches!(name, b"w:tblStylePr" | b"w:tblPr" | b"w:trPr" | b"w:tcPr") {
            sp.skip += 1;
            return MarkupFlow::Go;
        }
        let cur_set = sp.cur.is_some();
        if name == b"w:rPrDefault" {
            sp.in_rpr_default = true;
        } else if name == b"w:pPrDefault" {
            sp.in_ppr_default = true;
        } else if name == b"w:style" {
            sp.cur = None;
            if let Some(id) = attr(attrs, b"w:styleId") {
                let st =
                    Style { based_on: None, heading: 0, rpr: DocxRunProps::default(), ppr: DocxParaProps::default() };
                sp.styles.styles.insert(id.to_vec(), st);
                sp.cur = Some(id.to_vec());
                if attr(attrs, b"w:type") == Some(b"paragraph")
                    && attr(attrs, b"w:default") == Some(b"1")
                    && sp.styles.default_para.is_none()
                {
                    sp.styles.default_para = Some(id.to_vec());
                }
            }
        } else if name == b"w:name" && cur_set {
            let st = sp.cur_style();
            let v = attr(attrs, b"w:val");
            if v.unwrap_or_default().eq_ignore_ascii_case(b"title") {
                st.heading = 10;
            } else if let Some(v) = v.filter(|v| v.len() >= 8 && v[..8].eq_ignore_ascii_case(b"heading ")) {
                if let Some(&d @ b'1'..=b'9') = v.get(8) {
                    st.heading = (d - b'0') as i32;
                }
            }
        } else if sp.in_ppr && cur_set && name == b"w:outlineLvl" {
            let lvl = attr(attrs, b"w:val").map_or(9, |v| glib::ascii_strtoll(v).0 as i32);
            let st = sp.cur_style();
            if st.heading == 0 && (0..9).contains(&lvl) {
                st.heading = lvl + 1;
            }
        } else if name == b"w:basedOn" && cur_set {
            let v = attr(attrs, b"w:val").map(|v| v.to_vec());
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
                run_property(fonts, &mut st.rpr, name, attrs);
            } else if sp.in_rpr_default {
                run_property(fonts, rpr, name, attrs);
            }
        } else if sp.in_ppr {
            if cur_set {
                sp.cur_style().ppr.set_property(name, attrs);
            } else if sp.in_ppr_default {
                sp.styles.ppr.set_property(name, attrs);
            }
        }
        MarkupFlow::Go
    }

    fn end(&mut self, name: &[u8]) -> MarkupFlow {
        let sp = self;
        if sp.skip > 0 {
            sp.skip -= 1;
            return MarkupFlow::Go;
        }
        match name {
            b"w:style" => sp.cur = None,
            b"w:rPrDefault" => sp.in_rpr_default = false,
            b"w:pPrDefault" => sp.in_ppr_default = false,
            b"w:pPr" => sp.in_ppr = false,
            b"w:rPr" => sp.in_rpr = false,
            _ => {}
        }
        MarkupFlow::Go
    }
}

impl StylesParse<'_> {
    fn cur_style(&mut self) -> &mut Style {
        let id = self.cur.as_ref().expect("a current style");
        self.styles.styles.get_mut(id).expect("the current style is in the table")
    }
}

struct ThemeParse<'a> {
    styles: &'a mut DocxStyles,
    /// 1 major, 2 minor, 0 elsewhere
    in_major: i32,
}

impl MarkupHandler for ThemeParse<'_> {
    fn start(&mut self, name: &[u8], attrs: Attrs) -> MarkupFlow {
        let tp = self;
        let local = xml_local(name);
        if local == b"majorFont" {
            tp.in_major = 1;
        } else if local == b"minorFont" {
            tp.in_major = 2;
        } else if local == b"latin" && tp.in_major > 0 {
            let face = xml_attr(attrs, b"typeface");
            let slot = if tp.in_major == 1 { &mut tp.styles.major_font } else { &mut tp.styles.minor_font };
            if let Some(f) = face.filter(|f| !f.is_empty()) {
                if slot.is_none() {
                    *slot = Some(f.to_vec());
                }
            }
        }
        MarkupFlow::Go
    }

    fn end(&mut self, name: &[u8]) -> MarkupFlow {
        let local = xml_local(name);
        if local == b"majorFont" || local == b"minorFont" {
            self.in_major = 0;
        }
        MarkupFlow::Go
    }
}

/// The styles and theme fonts of a document (parts None or missing: none)
pub fn docx_styles_read(zip: &ZipReader, styles_part: Option<&[u8]>, theme_part: Option<&[u8]>) -> DocxStyles {
    let mut s = DocxStyles {
        styles: HashMap::new(),
        default_para: None,
        rpr: DocxRunProps::default(),
        ppr: DocxParaProps::default(),
        major_font: None,
        minor_font: None,
    };
    if let Some(part) = theme_part {
        let mut tp = ThemeParse { styles: &mut s, in_major: 0 };
        let _ = zip_xml_read(zip, part, MAX_PART, true, &mut tp);
    }
    if let Some(part) = styles_part {
        let mut sp = StylesParse {
            styles: &mut s,
            cur: None,
            in_rpr_default: false,
            in_ppr_default: false,
            in_ppr: false,
            in_rpr: false,
            skip: 0,
        };
        let _ = zip_xml_read(zip, part, MAX_PART, true, &mut sp);
    }
    if !s.rpr.set.contains(RunSet::FONT) {
        if let Some(f) = &s.minor_font {
            s.rpr.font = Some(f.clone());
            s.rpr.set |= RunSet::FONT;
        }
    }
    s
}

impl DocxStyles {
    /// Styles from the base of the chain to id itself
    fn style_chain(&self, id: Option<&[u8]>) -> Vec<&Style> {
        let mut chain = Vec::new();
        let mut st = id.and_then(|id| self.styles.get(id));
        while let Some(style) = st.filter(|_| chain.len() < MAX_STYLE_CHAIN) {
            chain.insert(0, style);
            st = style.based_on.as_deref().and_then(|b| self.styles.get(b));
        }
        chain
    }

    /// The paragraph properties of a paragraph style (None: the default one)
    pub fn para_props(&self, para_style: Option<&[u8]>) -> DocxParaProps {
        let mut out = DocxParaProps::default();
        out.merge(&self.ppr);
        let id = para_style.or(self.default_para.as_deref());
        let mut heading = 0;
        for st in self.style_chain(id) {
            out.merge(&st.ppr);
            if st.heading > 0 {
                heading = st.heading;
            }
        }
        // Title (10) is no outline level in Word
        if heading > 0 && heading <= 9 {
            out.outline = heading;
            out.set |= ParaSet::OUTLINE;
        }
        out
    }

    /// The run properties of a paragraph style (None: the default one) and
    /// a run style
    pub fn run_props(&self, para_style: Option<&[u8]>, run_style: Option<&[u8]>) -> DocxRunProps {
        const SIZES: [f64; 11] = [0.0, 16.0, 13.0, 12.0, 11.0, 11.0, 11.0, 11.0, 11.0, 11.0, 28.0];
        let mut out = DocxRunProps::default();
        out.merge(&self.rpr);
        let ids = [para_style.or(self.default_para.as_deref()), run_style];
        for (k, id) in ids.into_iter().enumerate() {
            let mut styled = RunSet::empty();
            let mut heading = 0;
            for st in self.style_chain(id) {
                out.merge(&st.rpr);
                styled |= st.rpr.set;
                if st.heading > 0 {
                    heading = st.heading;
                }
            }
            // A heading style without formatting of its own: Word's default look
            if k == 0 && heading > 0 && !styled.intersects(RunSet::SIZE | RunSet::BOLD) {
                let size = SIZES[heading as usize];
                out.size = if size > out.size { size } else { out.size };
                out.bold = heading <= 9;
                out.set |= RunSet::SIZE | RunSet::BOLD;
            }
        }
        out
    }
}

// ---- Numbering ----

struct Level {
    start: i32,
    /// numFmt: decimal, bullet, lowerLetter...
    format: Option<Vec<u8>>,
    /// lvlText: "%1.", "•"
    text: Option<Vec<u8>>,
    ppr: DocxParaProps,
    rpr: DocxRunProps,
}

struct AbstractNum {
    levels: [Level; MAX_LEVELS],
}

struct Num {
    abstract_id: i32,
    /// -1: none
    start_override: [i32; MAX_LEVELS],
    /// items seen per level
    counts: [i32; MAX_LEVELS],
}

/// The list numbering of a document, with the items counted so far
pub struct DocxNumbering {
    /// abstractNumId + 1 -> levels
    abstracts: HashMap<i32, AbstractNum>,
    nums: HashMap<i32, Num>,
}

struct NumParse<'a> {
    num: &'a mut DocxNumbering,
    styles: Option<&'a DocxStyles>,
    /// key of the abstract being read
    abs: Option<i32>,
    lvl: Option<usize>,
    cur_num: Option<i32>,
    override_lvl: Option<usize>,
    in_ppr: bool,
    in_rpr: bool,
}

/// A level index of an attribute, None when absent or out of range
fn level_attr(attrs: Attrs, key: &[u8]) -> Option<usize> {
    match attr_number(attrs, key) {
        Some(n) if n >= 0.0 && n < MAX_LEVELS as f64 => Some(n as usize),
        _ => None,
    }
}

impl MarkupHandler for NumParse<'_> {
    fn start(&mut self, name: &[u8], attrs: Attrs) -> MarkupFlow {
        let np = self;
        let val = attr(attrs, b"w:val");
        let number = |key: &[u8]| attr_number(attrs, key);
        if name == b"w:abstractNum" {
            np.abs = None;
            np.lvl = None;
            if let Some(n) = number(b"w:abstractNumId") {
                let key = glib::c_int_of(n).wrapping_add(1);
                let levels = std::array::from_fn(|_| Level {
                    start: 1,
                    format: None,
                    text: None,
                    ppr: DocxParaProps::default(),
                    rpr: DocxRunProps::default(),
                });
                np.num.abstracts.insert(key, AbstractNum { levels });
                np.abs = Some(key);
            }
        } else if np.abs.is_some() && name == b"w:lvl" {
            np.lvl = level_attr(attrs, b"w:ilvl");
        } else if let (Some(key), Some(lvl)) = (np.abs, np.lvl) {
            let fonts = fonts_of(np.styles);
            let l = &mut np.num.abstracts.get_mut(&key).expect("the current abstract is in the table").levels[lvl];
            if name == b"w:pPr" {
                np.in_ppr = true;
            } else if name == b"w:rPr" {
                np.in_rpr = true;
            } else if np.in_ppr {
                l.ppr.set_property(name, attrs);
            } else if np.in_rpr {
                run_property(fonts, &mut l.rpr, name, attrs);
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
                np.override_lvl = level_attr(attrs, b"w:ilvl");
            } else if let (Some(lvl), b"w:startOverride", Some(start)) = (np.override_lvl, name, number(b"w:val")) {
                n.start_override[lvl] = glib::c_int_of(start);
            }
        }
        MarkupFlow::Go
    }

    fn end(&mut self, name: &[u8]) -> MarkupFlow {
        let np = self;
        match name {
            b"w:abstractNum" => np.abs = None,
            b"w:lvl" => np.lvl = None,
            b"w:num" => np.cur_num = None,
            b"w:lvlOverride" => np.override_lvl = None,
            b"w:pPr" => np.in_ppr = false,
            b"w:rPr" => np.in_rpr = false,
            _ => {}
        }
        MarkupFlow::Go
    }
}

/// The numbering of a document (part None or missing: none); styles give
/// the theme fonts
pub fn docx_numbering_read(zip: &ZipReader, part: Option<&[u8]>, styles: Option<&DocxStyles>) -> DocxNumbering {
    let mut num = DocxNumbering { abstracts: HashMap::new(), nums: HashMap::new() };
    if let Some(part) = part {
        let mut np = NumParse {
            num: &mut num,
            styles,
            abs: None,
            lvl: None,
            cur_num: None,
            override_lvl: None,
            in_ppr: false,
            in_rpr: false,
        };
        let _ = zip_xml_read(zip, part, MAX_PART, true, &mut np);
    }
    num
}

/// a..z, then aa..zz like Word
fn append_letters(out: &mut Vec<u8>, n: i32, base: u8) {
    let n = n.max(1);
    let repeat = (n - 1) / 26 + 1;
    for _ in 0..repeat.min(8) {
        out.push(base + ((n - 1) % 26) as u8);
    }
}

fn append_roman(out: &mut Vec<u8>, n: i32, upper: bool) {
    const ROMAN: [(i32, &[u8]); 13] = [
        (1000, b"m"),
        (900, b"cm"),
        (500, b"d"),
        (400, b"cd"),
        (100, b"c"),
        (90, b"xc"),
        (50, b"l"),
        (40, b"xl"),
        (10, b"x"),
        (9, b"ix"),
        (5, b"v"),
        (4, b"iv"),
        (1, b"i"),
    ];
    let mut n = n.clamp(1, 3999);
    for (value, digits) in ROMAN {
        while n >= value {
            out.extend(digits.iter().map(|&d| if upper { d.to_ascii_uppercase() } else { d }));
            n -= value;
        }
    }
}

fn append_number(out: &mut Vec<u8>, n: i32, format: Option<&[u8]>) {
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

impl DocxNumbering {
    /// The label of the next item of a list (None: no list or no label); its
    /// level's properties go into para and label_run
    pub fn label(
        &mut self,
        num_id: i32,
        ilvl: i32,
        para: &mut DocxParaProps,
        label_run: &mut DocxRunProps,
    ) -> Option<Vec<u8>> {
        let n = self.nums.get_mut(&num_id)?;
        let a = self.abstracts.get(&n.abstract_id.wrapping_add(1))?;
        let ilvl = ilvl.clamp(0, MAX_LEVELS as i32 - 1) as usize;
        n.counts[ilvl] = n.counts[ilvl].wrapping_add(1);
        for c in &mut n.counts[ilvl + 1..] {
            *c = 0;
        }
        let level = &a.levels[ilvl];
        para.merge(&level.ppr);
        label_run.merge(&level.rpr);
        if level.format.as_deref() == Some(b"bullet") {
            return Some(symbol_text(level.text.as_deref(), level.rpr.font.as_deref()));
        }
        let fallback = [b'%', b'1' + ilvl as u8, b'.'];
        let text = level.text.as_deref().unwrap_or(&fallback);
        let mut out = Vec::new();
        let mut i = 0;
        while i < text.len() {
            if text[i] == b'%' && matches!(text.get(i + 1), Some(b'1'..=b'9')) {
                let l = (text[i + 1] - b'1') as usize;
                let start = if n.start_override[l] >= 0 { n.start_override[l] } else { a.levels[l].start };
                append_number(
                    &mut out,
                    start.wrapping_add(n.counts[l].max(1)).wrapping_sub(1),
                    a.levels[l].format.as_deref(),
                );
                i += 2;
            } else {
                out.push(text[i]);
                i += 1;
            }
        }
        (!out.is_empty()).then_some(out)
    }
}
