//! PowerPoint 97-2003 presentations (.ppt, .pps) read into slides
//! (office/ppt_reader.rs): the records of the "PowerPoint Document"
//! stream (document, environment, slide lists, persist directory, masters,
//! slides, notes), their OfficeArt drawings (anchors, groups, geometry,
//! fill, outline, pictures from the Pictures stream, placeholders) and
//! their text styled by StyleTextPropAtom runs over the master's styles.

#![forbid(unsafe_code)]

use crate::gettext::tr;
use crate::glib;
use crate::office::ole_reader::OleReader;
use crate::office::ppt_text::{
    atom_chars, default_styles, parse_cf, parse_pf, read_master_style, rec_at, records, style_type, u16_at, u32_at,
    unichar_utf8, CRun, Cf, Look, PRun, Pf, LEVELS, MASTER_PER_PT, RT_TEXT_BYTES, RT_TEXT_CHARS, TEXT_TYPES,
    TT_CENTER_TITLE, TT_OTHER, TT_TITLE,
};
use crate::office::slide_render::Anchor;
use crate::office::slide_render::Geom;
use crate::office::slide_render::{Slide, SlideDeck, SlideParagraph, SlideShape};
use crate::preview::preview_doc::symbol_text;
use crate::preview::preview_doc::Align;
use std::collections::HashMap;

const PPT_MAX_STREAM: usize = 64 * 1024 * 1024;
const PICTURES_MAX_STREAM: usize = 64 * 1024 * 1024;
const MAX_DEPTH: i32 = 16;
const MAX_SLIDES: usize = 2000;
const EMU_PER_PT: f64 = 12700.0;
use crate::office::slide_render::SLIDE_NO_COLOR;

const RT_DOCUMENT: u32 = 0x03E8;
const RT_DOCUMENT_ATOM: u32 = 0x03E9;
const RT_SLIDE: u32 = 0x03EE;
const RT_SLIDE_ATOM: u32 = 0x03EF;
const RT_NOTES: u32 = 0x03F0;
const RT_ENVIRONMENT: u32 = 0x03F2;
const RT_SLIDE_PERSIST: u32 = 0x03F3;
const RT_MAIN_MASTER: u32 = 0x03F8;
const RT_PPDRAWING_GROUP: u32 = 0x040B;
const RT_PPDRAWING: u32 = 0x040C;
const RT_COLOR_SCHEME: u32 = 0x07F0;
const RT_FONT_COLLECTION: u32 = 0x07D5;
const RT_FONT_ENTITY: u32 = 0x0FB7;
const RT_OUTLINE_TEXT_REF: u32 = 0x0F9E;
const RT_TEXT_HEADER: u32 = 0x0F9F;
const RT_STYLE_TEXT_PROP: u32 = 0x0FA1;
const RT_TX_MASTER_STYLE: u32 = 0x0FA3;
const RT_SLIDE_LIST_WITH_TEXT: u32 = 0x0FF0;
const RT_USER_EDIT: u32 = 0x0FF5;
const RT_PERSIST_DIRECTORY: u32 = 0x1772;
const RT_PLACEHOLDER: u32 = 0x0BC3;
const RT_DOCUMENT_ENCRYPTION: u32 = 0x2F14;

const ART_DGG: u32 = 0xF000;
const ART_BSTORE: u32 = 0xF001;
const ART_DG: u32 = 0xF002;
const ART_SPGR: u32 = 0xF003;
const ART_SP: u32 = 0xF004;
const ART_FBSE: u32 = 0xF007;
const ART_FSPGR: u32 = 0xF009;
const ART_FSP: u32 = 0xF00A;
const ART_OPT: u32 = 0xF00B;
const ART_TEXTBOX: u32 = 0xF00D;
const ART_CHILD_ANCHOR: u32 = 0xF00F;
const ART_CLIENT_ANCHOR: u32 = 0xF010;
const ART_CLIENT_DATA: u32 = 0xF011;

// Text types of TextHeaderAtom

// SlideAlign, SlideAnchor, SlideGeometry (slide_render.rs)

// ---- Presentation ----

struct TextBlock {
    ty: i32,
    chars: Vec<u32>,               // CR between paragraphs
    style: Option<(usize, usize)>, // StyleTextPropAtom body in the stream
}

struct Ppt<'a> {
    d: &'a [u8],
    encrypted: bool,
    width: f64,
    height: f64,
    fonts: Vec<Vec<u8>>,
    master_scheme: [u32; 8],
    styles: [[Look; LEVELS]; TEXT_TYPES],
    persist: HashMap<u32, usize>, // persist id -> stream offset
    slide_refs: Vec<u32>,         // persist ids of the slides, in order (SLWT 0)
    slide_texts: Vec<Vec<TextBlock>>,
    notes_refs: Vec<u32>, // SLWT 2
    master_offset: usize, // main master container, 0: none
    slide_offsets: Vec<usize>,
    notes_offsets: Vec<usize>,
    blip_offsets: Vec<usize>, // foDelay of each BStore entry
    pictures: Option<Vec<u8>>,
}

impl Ppt<'_> {
    fn font_name(&self, font: i32) -> Option<Vec<u8>> {
        usize::try_from(font).ok().and_then(|f| self.fonts.get(f)).map(|name| glib::until_nul(name).to_vec())
    }
}

fn read_scheme(d: &[u8], out: &mut [u32; 8]) {
    for (i, v) in out.iter_mut().enumerate() {
        if (i + 1) * 4 > d.len() {
            break;
        }
        *v = ((d[4 * i] as u32) << 16) | ((d[4 * i + 1] as u32) << 8) | d[4 * i + 2] as u32;
    }
}

impl Ppt<'_> {
    /// Environment: fonts and default text styles
    fn read_environment(&mut self, p: usize, end: usize) {
        let d = self.d;
        for r in records(d, p, end) {
            if r.ty == RT_FONT_COLLECTION {
                for f in records(d, r.body, r.body + r.len) {
                    if f.ty != RT_FONT_ENTITY || f.len < 64 {
                        continue;
                    }
                    let mut name = String::new();
                    for k in 0..32 {
                        let c = u16_at(d, f.body + 2 * k) as u32;
                        if c == 0 {
                            break;
                        }
                        if let Some(ch) = char::from_u32(c) {
                            name.push(ch);
                        }
                    }
                    self.fonts.push(name.into_bytes());
                }
            } else if r.ty == RT_TX_MASTER_STYLE {
                read_master_style(&mut self.styles, r.inst, &d[r.body..r.body + r.len]);
            }
        }
    }

    /// SlideListWithText: persist ids and text blocks of each slide (texts
    /// false: the notes list, ids only)
    fn read_slide_list(&mut self, p: usize, end: usize, notes: bool) {
        let d = self.d;
        let mut cur: Option<usize> = None; // index in slide_texts
        let mut pending = TT_OTHER;
        for r in records(d, p, end) {
            let body = &d[r.body..r.body + r.len];
            let refs_len = if notes { self.notes_refs.len() } else { self.slide_refs.len() };
            if r.ty == RT_SLIDE_PERSIST && r.len >= 4 && refs_len < MAX_SLIDES {
                let id = u32_at(body, 0);
                cur = None;
                if notes {
                    self.notes_refs.push(id);
                } else {
                    self.slide_refs.push(id);
                    self.slide_texts.push(Vec::new());
                    cur = Some(self.slide_texts.len() - 1);
                }
                pending = TT_OTHER;
            } else if r.ty == RT_TEXT_HEADER && r.len >= 4 {
                pending = u32_at(body, 0) as i32;
            } else if r.ty == RT_TEXT_CHARS || r.ty == RT_TEXT_BYTES {
                if let Some(c) = cur {
                    self.slide_texts[c].push(TextBlock { ty: pending, chars: atom_chars(r.ty, body), style: None });
                }
            } else if r.ty == RT_STYLE_TEXT_PROP {
                if let Some(b) = cur.and_then(|c| self.slide_texts[c].last_mut()) {
                    b.style = Some((r.body, r.len));
                }
            }
        }
    }

    fn read_document(&mut self, p: usize, end: usize) {
        let d = self.d;
        for r in records(d, p, end) {
            if r.ty == RT_DOCUMENT_ATOM && r.len >= 8 {
                let (w, h) = (u32_at(d, r.body) as i32, u32_at(d, r.body + 4) as i32);
                if w > 0 && h > 0 {
                    self.width = w as f64 / MASTER_PER_PT;
                    self.height = h as f64 / MASTER_PER_PT;
                }
            } else if r.ty == RT_ENVIRONMENT {
                self.read_environment(r.body, r.body + r.len);
            } else if r.ty == RT_SLIDE_LIST_WITH_TEXT && r.inst == 0 {
                self.read_slide_list(r.body, r.body + r.len, false);
            } else if r.ty == RT_SLIDE_LIST_WITH_TEXT && r.inst == 2 {
                self.read_slide_list(r.body, r.body + r.len, true);
            } else if r.ty == RT_DOCUMENT_ENCRYPTION {
                self.encrypted = true;
            } else if r.ty == RT_PPDRAWING_GROUP {
                // BStore: where each picture is in the Pictures stream
                for g in records(d, r.body, r.body + r.len).filter(|g| g.ty == ART_DGG) {
                    for b in records(d, g.body, g.body + g.len).filter(|b| b.ty == ART_BSTORE) {
                        for e in records(d, b.body, b.body + b.len) {
                            let off = if e.ty == ART_FBSE && e.len >= 36 { u32_at(d, e.body + 28) } else { u32::MAX };
                            self.blip_offsets.push(off as usize);
                        }
                    }
                }
            }
        }
    }

    /// Persist directory of the last edit (and older ones for missing ids)
    fn read_persist(&mut self, ole: &mut OleReader) {
        let Ok(c) = ole.read(b"Current User", 4096) else {
            return;
        };
        let mut edit = if c.len() >= 20 { u32_at(&c, 16) as usize } else { usize::MAX };
        let d = self.d;
        let len = d.len();
        for _ in 0..64 {
            if edit.wrapping_add(8 + 16) > len {
                break;
            }
            let Some(r) = rec_at(d, edit, len).filter(|r| r.ty == RT_USER_EDIT && r.len >= 16) else {
                break;
            };
            let last = u32_at(d, r.body + 8) as usize;
            let dir = u32_at(d, r.body + 12) as usize;
            if let Some(pd) = rec_at(d, dir, len).filter(|pd| pd.ty == RT_PERSIST_DIRECTORY) {
                let end = pd.body + pd.len;
                let mut i = pd.body;
                while i + 4 <= end {
                    let h = u32_at(d, i);
                    let (id, n) = (h & 0xFFFFF, h >> 20);
                    i += 4;
                    let mut k = 0;
                    while k < n && i + 4 <= end {
                        self.persist.entry(id.wrapping_add(k)).or_insert(u32_at(d, i) as usize);
                        k += 1;
                        i += 4;
                    }
                }
            }
            if last == 0 || last == edit {
                break;
            }
            edit = last;
        }
    }

    // ---- Pictures ----

    fn picture(&self, pib: u32) -> Option<::glib::Bytes> {
        let d = self.pictures.as_deref()?;
        if pib == 0 || pib as usize > self.blip_offsets.len() {
            return None;
        }
        let off = self.blip_offsets[pib as usize - 1];
        let r = rec_at(d, off, d.len()).filter(|_| off < d.len())?;
        let uid = if r.inst & 1 != 0 { 32 } else { 16 };
        if matches!(r.ty, 0xF01D | 0xF02A | 0xF01E | 0xF029) {
            if r.len < uid + 1 {
                return None;
            }
            return Some(::glib::Bytes::from(&d[r.body + uid + 1..r.body + r.len]));
        }
        if r.ty == 0xF01F && r.len > uid + 1 + 40 {
            // DIB: a bitmap file without its file header
            let dib = &d[r.body + uid + 1..r.body + r.len];
            let n = dib.len();
            let (header, bits, used) = (u32_at(dib, 0), u16_at(dib, 14) as u32, u32_at(dib, 32));
            let colors = if used != 0 {
                used
            } else if bits <= 8 {
                1u32 << bits
            } else {
                0
            };
            let total = (14 + n) as u32;
            let offset = 14u32.wrapping_add(header).wrapping_add(colors.wrapping_mul(4));
            let mut out = Vec::with_capacity(14 + n);
            out.extend_from_slice(b"BM");
            out.extend_from_slice(&total.to_le_bytes());
            out.extend_from_slice(&[0; 4]);
            out.extend_from_slice(&offset.to_le_bytes());
            out.extend_from_slice(dib);
            return Some(::glib::Bytes::from_owned(out));
        }
        None // metafiles: not drawn
    }
}

// ---- Drawings ----

#[derive(Clone, Copy)]
struct Xform {
    sx: f64,
    sy: f64,
    tx: f64,
    ty: f64, // points = t + raw * s
}

struct DrawCtx<'a, 'b> {
    ppt: &'a Ppt<'b>,
    scheme: [u32; 8],
    blocks: Option<&'a [TextBlock]>, // text of the slide in the slide list
    slide: Slide,
    background_found: bool,
    master_background: bool, // the slide follows the master's background
}

fn bgr(v: u32) -> u32 {
    ((v & 0xFF) << 16) | (v & 0xFF00) | (v >> 16) & 0xFF
}

impl DrawCtx<'_, '_> {
    fn art_color(&self, v: u32, def: u32) -> u32 {
        let flags = (v >> 24) as u8;
        if flags & 0x08 != 0 {
            return if (v & 0xFF) < 8 { self.scheme[(v & 0xFF) as usize] } else { def };
        }
        if flags & 0x10 != 0 {
            return def;
        }
        bgr(v)
    }

    fn text_color(&self, raw: u32) -> u32 {
        let idx = (raw >> 24) & 0x7F;
        if idx == 0x7E {
            return bgr(raw);
        }
        if idx < 8 {
            self.scheme[idx as usize]
        } else {
            self.scheme[1]
        }
    }
}

const PROPS: usize = 0x400;

/// Simple properties of an OPT record (complex data skipped)
fn read_opt(d: &[u8], count: u32, props: &mut [Option<u32>; PROPS]) {
    let mut i = 0usize;
    while i < count as usize && (i + 1) * 6 <= d.len() {
        let id = (u16_at(d, 6 * i) & 0x3FFF) as usize;
        if id < PROPS {
            props[id] = Some(u32_at(d, 6 * i + 2));
        }
        i += 1;
    }
}

fn art_geometry(ty: u32) -> Geom {
    match ty {
        2 => Geom::RoundRect,
        3 => Geom::Ellipse,
        4 => Geom::Diamond,
        5 => Geom::Triangle,
        6 => Geom::RightTriangle,
        7 => Geom::Parallelogram,
        9 => Geom::Hexagon,
        13 => Geom::RightArrow,
        15 => Geom::Pentagon,
        20 | 32 => Geom::Line,
        55 => Geom::Chevron,
        66 => Geom::LeftArrow,
        67 => Geom::DownArrow,
        68 => Geom::UpArrow,
        _ => Geom::Rect,
    }
}

impl DrawCtx<'_, '_> {
    /// Paragraphs of a text block with its style runs over the master styles
    fn build_text(&self, b: &TextBlock, out: &mut Vec<SlideParagraph>) {
        let ppt = self.ppt;
        let ty = style_type(b.ty);
        let n = b.chars.len();
        // Paragraph and character runs of the StyleTextPropAtom
        let mut pruns: Vec<PRun> = Vec::new();
        let mut cruns: Vec<CRun> = Vec::new();
        if let Some((at, len)) = b.style {
            let st = &ppt.d[at..at + len];
            let (mut i, mut covered) = (0usize, 0usize);
            while covered <= n && i + 6 <= st.len() {
                let mut r = PRun { count: u32_at(st, i), level: u16_at(st, i + 4) as u32, pf: Pf::default() };
                let k = parse_pf(&st[i + 6..], &mut r.pf);
                let Some(k) = k.filter(|_| r.count != 0) else { break };
                i += 6 + k;
                covered += r.count as usize;
                pruns.push(r);
            }
            covered = 0;
            while covered <= n && i + 4 <= st.len() {
                let mut r = CRun { count: u32_at(st, i), cf: Cf::default() };
                let k = parse_cf(&st[i + 4..], &mut r.cf);
                let Some(k) = k.filter(|_| r.count != 0) else { break };
                i += 4 + k;
                covered += r.count as usize;
                cruns.push(r);
            }
        }
        let mut start = 0usize;
        let (mut pi, mut ci) = (0usize, 0usize);
        let mut p_end = pruns.first().map_or(usize::MAX, |r| r.count as usize);
        let mut c_end = cruns.first().map_or(usize::MAX, |r| r.count as usize);
        while start <= n {
            let mut end = start;
            while end < n && b.chars[end] != 0x0D {
                end += 1;
            }
            while start >= p_end && pi + 1 < pruns.len() {
                pi += 1;
                p_end = p_end.wrapping_add(pruns[pi].count as usize);
            }
            let pr = pruns.get(pi);
            let level = pr.map_or(0, |r| (r.level as usize).min(LEVELS - 1));
            let mut look = ppt.styles[ty][level];
            if let Some(pr) = pr {
                look.apply_pf(&pr.pf);
            }
            let mut para = SlideParagraph::new();
            para.align = match look.align {
                1 => Align::Center,
                2 => Align::Right,
                3 => Align::Justify,
                _ => Align::Left,
            };
            para.left = look.left;
            para.indent = look.indent - look.left;
            para.size = look.size;
            let mut has_text = false;
            let mut k = start;
            while k < end {
                while k >= c_end && ci + 1 < cruns.len() {
                    ci += 1;
                    c_end = c_end.wrapping_add(cruns[ci].count as usize);
                }
                let mut seg_end = end.min(c_end);
                if seg_end <= k {
                    seg_end = end;
                }
                let mut rl = look;
                if let Some(cr) = cruns.get(ci) {
                    rl.apply_cf(&cr.cf);
                }
                let mut text = Vec::new();
                for &c in &b.chars[k..seg_end] {
                    if c == 0x0B {
                        text.push(b'\n');
                        continue;
                    }
                    if (c < 0x20 && c != '\t' as u32) || c == 0xFFFD {
                        continue;
                    }
                    unichar_utf8(c, &mut text);
                }
                if !text.is_empty() {
                    let color = self.text_color(rl.color);
                    let run = para.add_run(&text);
                    run.font = ppt.font_name(rl.font);
                    run.size = rl.size;
                    run.bold = rl.bold;
                    run.italic = rl.italic;
                    run.underline = rl.underline;
                    run.color = color;
                    has_text = true;
                }
                k = seg_end;
            }
            if look.bullet && has_text {
                let mut utf8 = Vec::new();
                unichar_utf8(if look.bullet_char != 0 { look.bullet_char } else { 0x2022 }, &mut utf8);
                para.bullet = Some(symbol_text(Some(&utf8), None));
                if look.bullet_color != 0 {
                    para.bullet_color = self.text_color(look.bullet_color | 0x8000_0000);
                }
                if para.indent >= 0.0 {
                    para.indent = -para.left.min(18.0);
                }
            }
            out.push(para);
            start = end + 1;
        }
        // A final empty paragraph (the closing CR) is not shown
        if out.len() > 1 && out.last().is_some_and(|last| last.runs.is_empty()) {
            out.pop();
        }
    }
}

/// What a group's first shape gives: its child space mapped onto its box
enum Shape {
    Done,
    Group(Xform),
}

impl DrawCtx<'_, '_> {
    /// The rotation, the fill, the outline, the picture and the insets of a
    /// shape of type ty from its properties
    fn apply_props(&self, s: &mut SlideShape, ty: u32, placeholder: bool, props: &[Option<u32>; PROPS]) {
        if let Some(v) = props[0x0004] {
            s.rotation = v as i32 as f64 / 65536.0;
        }
        let val = |id: usize| props[id].unwrap_or(0);
        // Fill and outline: explicit ones; autoshapes default to the spec's
        let autoshape = ty != 0 && ty != 75 && ty != 202 && !placeholder && s.geometry != Geom::Line;
        let (fb, lb) = (val(0x01BF), val(0x01FF));
        let mut filled = if props[0x01BF].is_some() && fb & 0x100000 != 0 {
            fb & 0x10 != 0
        } else {
            props[0x0181].is_some() || autoshape
        };
        let mut lined = if props[0x01FF].is_some() && lb & 0x80000 != 0 {
            lb & 0x08 != 0
        } else {
            props[0x01C0].is_some() || autoshape || s.geometry == Geom::Line
        };
        // LibreOffice writes its default drawing style on the text boxes it
        // exports and does not show it: not drawn either
        if ty == 202 && val(0x0181) == 0x00CF9F72 && val(0x01C0) == 0x00A46534 {
            filled = false;
            lined = false;
        }
        if filled {
            s.fill = self.art_color(props[0x0181].unwrap_or(0x00FF_FFFF), 0xFF_FFFF);
            let ft = val(0x0180);
            if (4..=7).contains(&ft) {
                s.fill_end = self.art_color(props[0x0183].unwrap_or(0x00FF_FFFF), 0xFF_FFFF);
                s.gradient_angle = 90.0;
            }
        }
        if lined {
            s.line = self.art_color(props[0x01C0].unwrap_or(0), 0);
            s.line_width = props[0x01CB].unwrap_or(9525) as f64 / EMU_PER_PT;
        }
        if let Some(v) = props[0x0104] {
            s.picture = self.ppt.picture(v);
        }
        s.inset_left = props[0x0081].unwrap_or(91440) as f64 / EMU_PER_PT;
        s.inset_top = props[0x0082].unwrap_or(45720) as f64 / EMU_PER_PT;
        s.inset_right = props[0x0083].unwrap_or(91440) as f64 / EMU_PER_PT;
        s.inset_bottom = props[0x0084].unwrap_or(45720) as f64 / EMU_PER_PT;
        s.anchor = match val(0x0087) {
            1 | 4 | 7 => Anchor::Middle,
            2 | 5 | 8 => Anchor::Bottom,
            _ => Anchor::Top,
        };
        s.no_wrap = props[0x0085] == Some(2);
    }

    /// One SpContainer: a shape on the slide (group: the first shape of a
    /// nested group, whose box maps the group's child space)
    fn read_shape(&mut self, mut p: usize, end: usize, xf: &Xform, group: bool) -> Shape {
        let ppt = self.ppt;
        let d = ppt.d;
        let mut ty = 0u32;
        let mut flags = 0u32;
        let mut props = [None; PROPS];
        let mut bx = [0f64; 4];
        let (mut anchored, mut placeholder) = (false, false);
        let mut grp = [0i32; 4];
        let mut has_grp = false;
        let mut own = TextBlock { ty: TT_OTHER, chars: Vec::new(), style: None };
        let mut own_chars = false;
        // The text: None, the shape's own (Err) or a block of the slide list
        let mut text: Option<Result<usize, ()>> = None;
        while let Some(r) = rec_at(d, p, end) {
            p = r.body + r.len;
            let body = &d[r.body..r.body + r.len];
            if r.ty == ART_FSP && r.len >= 8 {
                ty = r.inst;
                flags = u32_at(body, 4);
            } else if r.ty == ART_FSPGR && r.len >= 16 {
                for (i, g) in grp.iter_mut().enumerate() {
                    *g = u32_at(body, 4 * i) as i32;
                }
                has_grp = true;
            } else if r.ty == ART_OPT || r.ty == 0xF122 {
                read_opt(body, r.inst, &mut props);
            } else if r.ty == ART_CLIENT_ANCHOR && (r.len == 8 || r.len >= 16) {
                // top, left, right, bottom
                let v: [f64; 4] = std::array::from_fn(|i| {
                    if r.len == 8 {
                        u16_at(body, 2 * i) as i16 as f64
                    } else {
                        u32_at(body, 4 * i) as i32 as f64
                    }
                });
                bx = [v[1], v[0], v[2] - v[1], v[3] - v[0]];
                anchored = true;
            } else if r.ty == ART_CHILD_ANCHOR && r.len >= 16 {
                let v: [f64; 4] = std::array::from_fn(|i| u32_at(body, 4 * i) as i32 as f64);
                bx = [v[0], v[1], v[2] - v[0], v[3] - v[1]];
                anchored = true;
            } else if r.ty == ART_CLIENT_DATA {
                placeholder |= records(d, r.body, r.body + r.len).any(|k| k.ty == RT_PLACEHOLDER);
            } else if r.ty == ART_TEXTBOX {
                for k in records(d, r.body, r.body + r.len) {
                    let kd = &d[k.body..k.body + k.len];
                    if k.ty == RT_TEXT_HEADER && k.len >= 4 {
                        own.ty = u32_at(kd, 0) as i32;
                    } else if (k.ty == RT_TEXT_CHARS || k.ty == RT_TEXT_BYTES) && !own_chars {
                        own.chars = atom_chars(k.ty, kd);
                        own_chars = true;
                        text = Some(Err(()));
                    } else if k.ty == RT_STYLE_TEXT_PROP {
                        own.style = Some((k.body, k.len));
                    } else if k.ty == RT_OUTLINE_TEXT_REF
                        && k.len >= 4
                        && self.blocks.is_some_and(|b| (u32_at(kd, 0) as usize) < b.len())
                    {
                        text = Some(Ok(u32_at(kd, 0) as usize));
                    }
                }
            }
        }
        if (!anchored && flags & 0x400 == 0/* background */) || flags & 0x08 != 0
        /* deleted */
        {
            return Shape::Done;
        }
        let x = xf.tx + bx[0] * xf.sx;
        let y = xf.ty + bx[1] * xf.sy;
        let w = bx[2] * xf.sx;
        let h = bx[3] * xf.sy;
        if has_grp && group {
            // The first shape of a group: its child space mapped onto its box
            let gw = grp[2] as f64 - grp[0] as f64;
            let gh = grp[3] as f64 - grp[1] as f64;
            let rx = if gw > 0.0 { bx[2] / gw } else { 1.0 };
            let ry = if gh > 0.0 { bx[3] / gh } else { 1.0 };
            return Shape::Group(Xform {
                sx: xf.sx * rx,
                sy: xf.sy * ry,
                tx: x - grp[0] as f64 * xf.sx * rx,
                ty: y - grp[1] as f64 * xf.sy * ry,
            });
        }
        let mut s = SlideShape::new();
        s.x = x;
        s.y = y;
        s.w = w;
        s.h = h;
        s.geometry = art_geometry(ty);
        s.flip_h = flags & 0x40 != 0;
        s.flip_v = flags & 0x80 != 0;
        self.apply_props(&mut s, ty, placeholder, &props);
        let block = match text {
            Some(Err(())) => Some(&own),
            Some(Ok(i)) => self.blocks.map(|b| &b[i]),
            None => None,
        };
        if let Some(block) = block {
            self.build_text(block, &mut s.paragraphs);
            if self.slide.title.is_none() && (block.ty == TT_TITLE || block.ty == TT_CENTER_TITLE) {
                let t = s.text();
                if !t.is_empty() {
                    self.slide.title = Some(t);
                }
            }
        }
        if flags & 0x400 != 0 && self.master_background {
            // the master's background: this one is not drawn
        } else if flags & 0x400 != 0 {
            // The background shape
            if s.fill != SLIDE_NO_COLOR {
                self.slide.background = s.fill;
                self.slide.background_end = s.fill_end;
            }
            if s.picture.is_some() {
                self.slide.background_picture = s.picture;
            } else if let Some(v) = props[0x0186] {
                self.slide.background_picture = ppt.picture(v);
            }
            self.background_found = true;
        } else {
            self.slide.shapes.push(s);
        }
        Shape::Done
    }

    /// SpgrContainer: shapes and nested groups
    fn read_group(&mut self, p: usize, end: usize, xf: &Xform, depth: i32) {
        let d = self.ppt.d;
        let mut xf = *xf;
        let mut first = true;
        for r in records(d, p, end) {
            if r.ty == ART_SP {
                if let Shape::Group(inner) = self.read_shape(r.body, r.body + r.len, &xf, first && depth > 0) {
                    xf = inner;
                }
                first = false;
            } else if r.ty == ART_SPGR && depth < MAX_DEPTH {
                self.read_group(r.body, r.body + r.len, &xf, depth + 1);
                first = false;
            }
        }
    }

    /// Drawing of a slide, notes or master container
    fn read_drawing(&mut self, p: usize, end: usize) {
        let d = self.ppt.d;
        let root = Xform { sx: 1.0 / MASTER_PER_PT, sy: 1.0 / MASTER_PER_PT, tx: 0.0, ty: 0.0 };
        for r in records(d, p, end).filter(|r| r.ty == RT_PPDRAWING) {
            for g in records(d, r.body, r.body + r.len).filter(|g| g.ty == ART_DG) {
                for k in records(d, g.body, g.body + g.len) {
                    if k.ty == ART_SPGR {
                        self.read_group(k.body, k.body + k.len, &root, 0);
                    } else if k.ty == ART_SP {
                        self.read_shape(k.body, k.body + k.len, &root, false);
                    }
                }
            }
        }
    }

    /// Text boxes nobody positioned: the Office title and body boxes
    fn add_default_text(&mut self, blocks: &[TextBlock], w: f64, h: f64) {
        let y_body = 0.25;
        for b in blocks {
            let title = b.ty == TT_TITLE || b.ty == TT_CENTER_TITLE;
            let mut s = SlideShape::new();
            s.x = 0.05 * w;
            s.w = 0.9 * w;
            s.y = if title { 0.04 * h } else { y_body * h };
            s.h = if title { 0.17 * h } else { (0.95 - y_body) * h };
            s.anchor = if title { Anchor::Middle } else { Anchor::Top };
            self.build_text(b, &mut s.paragraphs);
            if title && self.slide.title.is_none() {
                // Set even when empty: no other text names the slide then
                self.slide.title = Some(s.text());
            }
            self.slide.shapes.push(s);
        }
    }
}

/// Container's own colour scheme and SlideAtom flags
fn read_slide_header(d: &[u8], p: usize, end: usize, scheme: &mut [u32; 8]) -> (u16, bool) {
    let mut flags = 0x07;
    let mut has_scheme = false;
    for r in records(d, p, end) {
        if r.ty == RT_SLIDE_ATOM && r.len >= 22 {
            flags = u16_at(d, r.body + 20);
        } else if r.ty == RT_COLOR_SCHEME && r.inst == 1 && r.len >= 32 && !has_scheme {
            read_scheme(&d[r.body..r.body + r.len], scheme);
            has_scheme = true;
        }
    }
    (flags, has_scheme)
}

impl Ppt<'_> {
    fn notes_text(&self, p: usize, end: usize, scheme: &[u32; 8]) -> Option<Vec<u8>> {
        let mut c = DrawCtx {
            ppt: self,
            scheme: *scheme,
            blocks: None,
            slide: Slide::new(),
            background_found: false,
            master_background: false,
        };
        c.read_drawing(p, end);
        let mut out: Vec<u8> = Vec::new();
        for s in &c.slide.shapes {
            let t = s.text();
            if !t.is_empty() && t != b"*" {
                if !out.is_empty() {
                    out.push(b'\n');
                }
                out.extend_from_slice(&t);
            }
        }
        (!out.is_empty()).then_some(out)
    }
}

fn container_end(d: &[u8], off: usize, ty: u32) -> usize {
    match rec_at(d, off, d.len()) {
        Some(r) if r.ty == ty => r.body + r.len,
        _ => 0,
    }
}

/// Why a presentation cannot be read
#[derive(Debug)]
pub struct PptReadError {
    pub error: ::glib::Error,
    pub encrypted: bool, // it needs its password
}

impl OleReader {
    /// The slides of the PowerPoint document of a compound file
    pub fn read_ppt(&mut self) -> Result<SlideDeck, PptReadError> {
        let failed = |error, encrypted| PptReadError { error, encrypted };
        let stream = self.read(b"PowerPoint Document", PPT_MAX_STREAM).map_err(|e| failed(e, false))?;
        let d = &stream[..];
        let mut ppt = Ppt {
            d,
            encrypted: false,
            width: 720.0,
            height: 540.0,
            fonts: Vec::new(),
            master_scheme: [0xFFFFFF, 0x000000, 0x808080, 0x000000, 0xBBE0E3, 0x333399, 0x009999, 0x99CC00],
            styles: default_styles(),
            persist: HashMap::new(),
            slide_refs: Vec::new(),
            slide_texts: Vec::new(),
            notes_refs: Vec::new(),
            master_offset: 0,
            slide_offsets: Vec::new(),
            notes_offsets: Vec::new(),
            blip_offsets: Vec::new(),
            pictures: None,
        };

        // Top-level containers in stream order
        let mut p = 0usize;
        let mut any = false;
        while let Some(r) = rec_at(d, p, d.len()) {
            any = true;
            if r.ty == RT_DOCUMENT {
                ppt.read_document(r.body, r.body + r.len);
            } else if r.ty == RT_MAIN_MASTER && ppt.master_offset == 0 {
                ppt.master_offset = p;
                for k in records(d, r.body, r.body + r.len) {
                    if k.ty == RT_TX_MASTER_STYLE {
                        read_master_style(&mut ppt.styles, k.inst, &d[k.body..k.body + k.len]);
                    }
                    if k.ty == RT_COLOR_SCHEME && k.inst == 1 && k.len >= 32 {
                        read_scheme(&d[k.body..k.body + k.len], &mut ppt.master_scheme);
                    }
                }
            } else if r.ty == RT_SLIDE {
                ppt.slide_offsets.push(p);
            } else if r.ty == RT_NOTES && !ppt.slide_offsets.is_empty() {
                ppt.notes_offsets.push(p);
            } else if r.ty == RT_DOCUMENT_ENCRYPTION {
                ppt.encrypted = true;
            }
            p = r.body + r.len;
        }
        ppt.read_persist(self);
        if self.has(b"Pictures") {
            ppt.pictures = self.read(b"Pictures", PICTURES_MAX_STREAM).ok();
        }

        if ppt.encrypted {
            let error =
                glib::io_error(::gio::IOErrorEnum::PermissionDenied, tr("the presentation is encrypted").as_bytes());
            return Err(failed(error, true));
        }
        if !any {
            return Err(failed(
                glib::io_error(::gio::IOErrorEnum::InvalidData, tr("no presentation records").as_bytes()),
                false,
            ));
        }
        Ok(ppt.read_slides())
    }
}

impl Ppt<'_> {
    /// The deck: slides through the persist directory, else in stream order
    fn read_slides(&self) -> SlideDeck {
        let d = self.d;
        let mut deck = SlideDeck::new(self.width, self.height);
        deck.font = self.fonts.first().map(|f| glib::until_nul(f).to_vec());
        let n = if !self.slide_refs.is_empty() { self.slide_refs.len() } else { self.slide_offsets.len() };
        for i in 0..n {
            let mut off = 0;
            if !self.slide_refs.is_empty() {
                off = self.persist.get(&self.slide_refs[i]).copied().unwrap_or(0);
            }
            let mut end = if off != 0 { container_end(d, off, RT_SLIDE) } else { 0 };
            if end == 0 && i < self.slide_offsets.len() {
                off = self.slide_offsets[i];
                end = container_end(d, off, RT_SLIDE);
            }
            let mut slide = Slide::new();
            let mut scheme = self.master_scheme;
            let (mut flags, mut own_scheme) = (0x07u16, false);
            if end != 0 {
                (flags, own_scheme) = read_slide_header(d, off + 8, end, &mut scheme);
            }
            if !own_scheme || flags & 0x02 != 0 {
                scheme = self.master_scheme;
            }
            slide.background = scheme[0];
            let blocks = self.slide_texts.get(i).map(|b| b.as_slice());
            // Master background and shapes under the slide's
            let mend = if self.master_offset != 0 { container_end(d, self.master_offset, RT_MAIN_MASTER) } else { 0 };
            if mend != 0 {
                let mut mc = DrawCtx {
                    ppt: self,
                    scheme,
                    blocks: None,
                    slide: Slide::new(),
                    background_found: false,
                    master_background: false,
                };
                mc.read_drawing(self.master_offset + 8, mend);
                let master = mc.slide;
                if mc.background_found {
                    slide.background = master.background;
                    slide.background_end = master.background_end;
                    if master.background_picture.is_some() {
                        slide.background_picture = master.background_picture;
                    }
                }
                if flags & 0x01 != 0 {
                    // Master objects: not the placeholder prompts (their text)
                    slide.shapes.extend(master.shapes.into_iter().filter(|s| s.paragraphs.is_empty()));
                }
            }
            let drawn = slide.shapes.len();
            let mut c = DrawCtx {
                ppt: self,
                scheme,
                blocks,
                slide,
                background_found: false,
                master_background: flags & 0x04 != 0,
            };
            if end != 0 {
                c.read_drawing(off + 8, end);
            }
            let has_text = c.slide.shapes[drawn..].iter().any(|s| !s.paragraphs.is_empty());
            if let Some(blocks) = blocks.filter(|_| !has_text) {
                c.add_default_text(blocks, deck.width, deck.height);
            }
            let mut slide = c.slide;
            // Notes, in order
            let (mut noff, mut nend) = (0, 0);
            if i < self.notes_refs.len() {
                noff = self.persist.get(&self.notes_refs[i]).copied().unwrap_or(0);
                nend = if noff != 0 { container_end(d, noff, RT_NOTES) } else { 0 };
            }
            if nend == 0 && i < self.notes_offsets.len() {
                noff = self.notes_offsets[i];
                nend = container_end(d, noff, RT_NOTES);
            }
            if nend != 0 {
                slide.notes = self.notes_text(noff + 8, nend, &scheme);
            }
            // No title placeholder: the first text names the slide
            for s in &slide.shapes[drawn..] {
                if slide.title.is_some() {
                    break;
                }
                let t = s.text();
                let line = t.split(|&b| b == b'\n').next().unwrap_or(&[]);
                if !line.is_empty() {
                    slide.title = Some(line.to_vec());
                }
            }
            deck.slides.push(slide);
        }
        deck
    }
}
