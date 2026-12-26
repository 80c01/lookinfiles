//! Word 97-2003 documents (.doc) shown like Word (office/doc_reader.rs):
//! the piece table, the FKPs of direct formatting, the style sheet and the
//! font table written with doc_writer; header and footer stories; the page
//! of the first section; the single 8-bit piece of Word 6 / 95 files.

#![forbid(unsafe_code)]

use crate::gettext::tr;
use crate::glib;
use crate::office::doc_pages::doc_pages_or_text;
use crate::office::doc_writer::{DocBuilder, DocModel, DocPageSetup, DocPara, DocRun};
use crate::office::ole_reader::OleReader;
use crate::preview::preview_doc::Align;
use crate::preview::preview_doc::OwnedDoc;

const WORD_MAX_STREAM: usize = 64 * 1024 * 1024;
const TABLE_MAX_STREAM: usize = 32 * 1024 * 1024;
const FKP_SIZE: usize = 512;
const MAX_STYLE_CHAIN: usize = 16;
const MAX_HEADER_CHARS: usize = 4096;
const UNSET: i32 = i32::MIN;
const NO_STYLE: u16 = 0x0FFF;
const LINE_BREAK: u32 = 0x2028;
const TWIPS_PER_PT: f64 = 20.0;
const COLOR_NONE: u32 = 0xFFFF_FFFF;
// PreviewAlign

fn u16_at(b: &[u8], i: usize) -> u16 {
    u16::from_le_bytes([b[i], b[i + 1]])
}

fn u32_at(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]])
}

/// Windows-1252 bytes 0x80-0x9F (the others are Latin-1)
const CP1252: [u32; 32] = [
    0x20AC, 0xFFFD, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0160, 0x2039, 0x0152, 0xFFFD,
    0x017D, 0xFFFD, 0xFFFD, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014, 0x02DC, 0x2122, 0x0161, 0x203A,
    0x0153, 0xFFFD, 0x017E, 0x0178,
];

fn from_cp1252(b: u8) -> u32 {
    if (0x80..0xA0).contains(&b) {
        CP1252[(b - 0x80) as usize]
    } else {
        b as u32
    }
}

/// Colours of the ico index (sprmCIco, sprmCHighlight); 0 is automatic
const ICO: [u32; 17] = [
    COLOR_NONE, 0x000000, 0x0000FF, 0x00FFFF, 0x00FF00, 0xFF00FF, 0xFF0000, 0xFFFF00, 0xFFFFFF, 0x000080, 0x008080,
    0x008000, 0x800080, 0x800000, 0x808000, 0x808080, 0xC0C0C0,
];

#[derive(Clone, Copy)]
struct DocChar {
    c: u32,
    /// position of the character in the WordDocument stream
    fc: u32,
}

/// Character properties; flags keep Word's values (0, 1, 0x80 as the
/// style, 0x81 the opposite of the style)
#[derive(Clone, Copy, PartialEq)]
struct CharProps {
    bold: i32,
    italic: i32,
    underline: i32,
    strike: i32,
    caps: i32,
    hidden: i32,
    /// 0 baseline, 1 superscript, 2 subscript
    vert: i32,
    /// half-points
    size: i32,
    /// index in the font table
    font: i32,
    /// 0xRRGGBB or COLOR_NONE; -1 unset
    color: i64,
    highlight: i64,
    /// character style
    istd: i32,
}

impl CharProps {
    fn unset() -> CharProps {
        CharProps {
            bold: UNSET,
            italic: UNSET,
            underline: UNSET,
            strike: UNSET,
            caps: UNSET,
            hidden: UNSET,
            vert: UNSET,
            size: UNSET,
            font: UNSET,
            color: -1,
            highlight: -1,
            istd: UNSET,
        }
    }

    /// Everything but the style
    fn same(&self, b: &CharProps) -> bool {
        CharProps { istd: 0, ..*self } == CharProps { istd: 0, ..*b }
    }
}

#[derive(Clone, Copy)]
struct ParaProps {
    in_table: bool,
    ttp: bool,
    ilfo: i32,
    ilvl: i32,
    /// sprmPOutLvl: 0-8 heading level - 1, 9 body text; UNSET
    outline: i32,
    /// level of a built-in Heading 1-9 style (sti), 0 (resolved paragraphs)
    heading: i32,
    // twips; UNSET
    jc: i32,
    left: i32,
    right: i32,
    first: i32,
    before: i32,
    after: i32,
    page_break: i32,
}

impl ParaProps {
    fn unset() -> ParaProps {
        ParaProps {
            in_table: false,
            ttp: false,
            ilfo: 0,
            ilvl: 0,
            outline: UNSET,
            heading: 0,
            jc: UNSET,
            left: UNSET,
            right: UNSET,
            first: UNSET,
            before: UNSET,
            after: UNSET,
            page_break: UNSET,
        }
    }
}

struct ParaRun {
    fc_start: u32,
    fc_end: u32,
    istd: u16,
    p: ParaProps,
}

struct CharRun {
    fc_start: u32,
    fc_end: u32,
    p: CharProps,
}

#[derive(Clone, Copy)]
struct Style {
    /// built-in style id
    sti: u16,
    /// istd of the base style, NO_STYLE: none
    base: u16,
    pp: ParaProps,
    cp: CharProps,
}

/// Operand size of a sprm at p (after its 2-byte code); None when unknown
fn sprm_operand(sprm: u16, p: &[u8]) -> Option<usize> {
    match sprm >> 13 {
        0 | 1 => return Some(1),
        2 | 4 | 5 => return Some(2),
        3 => return Some(4),
        7 => return Some(3),
        _ => {}
    }
    let first = *p.first()?;
    if sprm == 0xD608 || sprm == 0xD606 {
        // sprmTDefTable: 2-byte size, counted from after it, plus one
        if p.len() < 2 {
            return None;
        }
        let n = 2 + u16_at(p, 0) as i32 - 1;
        return usize::try_from(n).ok();
    }
    if sprm == 0xC615 && first == 255 {
        return None; // sprmPChgTabs, complex form: stop
    }
    Some(1 + first as usize)
}

/// Each sprm of a grpprl, with its operand
fn each_sprm(grpprl: &[u8], mut func: impl FnMut(u16, &[u8])) {
    let mut i = 0;
    while i + 2 <= grpprl.len() {
        let sprm = u16_at(grpprl, i);
        i += 2;
        let Some(size) = sprm_operand(sprm, &grpprl[i..]) else { return };
        if i + size > grpprl.len() {
            return;
        }
        func(sprm, &grpprl[i..i + size]);
        i += size;
    }
}

impl ParaProps {
    fn apply_sprm(&mut self, sprm: u16, op: &[u8]) {
        let size = op.len();
        let v = if size >= 2 { u16_at(op, 0) as i16 as i32 } else { 0 };
        match sprm {
            0x2416 => self.in_table = op[0] != 0,
            0x2417 => self.ttp = op[0] != 0,
            0x460B if size >= 2 => self.ilfo = v,
            0x260A => self.ilvl = op[0] as i32,
            0x2640 => self.outline = op[0] as i32,
            0x6649 if size >= 4 && u32_at(op, 0) > 0 => self.in_table = true,
            0x2461 | 0x2403 => self.jc = op[0] as i32,
            0x845E | 0x840F if size >= 2 => self.left = v,
            0x845D | 0x840E if size >= 2 => self.right = v,
            0x8460 | 0x8411 if size >= 2 => self.first = v,
            0xA413 if size >= 2 => self.before = u16_at(op, 0) as i32,
            0xA414 if size >= 2 => self.after = u16_at(op, 0) as i32,
            0x2407 => self.page_break = (op[0] != 0) as i32,
            _ => {}
        }
    }
}

impl CharProps {
    fn apply_sprm(&mut self, sprm: u16, op: &[u8]) {
        let size = op.len();
        let ico = |i: u8| if i < 17 { ICO[i as usize] } else { COLOR_NONE } as i64;
        match sprm {
            0x0835 => self.bold = op[0] as i32,
            0x0836 => self.italic = op[0] as i32,
            0x0837 | 0x2A53 => self.strike = op[0] as i32,
            0x083A | 0x083B => self.caps = op[0] as i32,
            0x083C => self.hidden = op[0] as i32,
            0x2A3E => self.underline = (op[0] != 0) as i32,
            0x2A48 => self.vert = op[0] as i32,
            0x4A43 if size >= 2 => self.size = u16_at(op, 0) as i32,
            0x4A4F if size >= 2 => self.font = u16_at(op, 0) as i32,
            0x4A30 if size >= 2 => self.istd = u16_at(op, 0) as i32,
            0x2A42 => self.color = ico(op[0]),
            0x2A0C => self.highlight = ico(op[0]),
            0x6870 if size >= 4 => {
                self.color = if op[3] == 0xFF {
                    COLOR_NONE as i64
                } else {
                    ((op[0] as i64) << 16) | ((op[1] as i64) << 8) | op[2] as i64
                };
            }
            _ => {}
        }
    }
}

/// Runs of the FKPs of a bin table (PlcBtePapx / PlcBteChpx)
fn read_fkps(word: &[u8], plc: &[u8], paras: Option<&mut Vec<ParaRun>>, mut runs: Option<&mut Vec<CharRun>>) {
    let lcb = plc.len();
    if lcb < 4 || (lcb - 4) % 8 != 0 {
        return;
    }
    let papx = paras.is_some();
    let mut paras = paras;
    let n = (lcb - 4) / 8;
    let step = if papx { 13 } else { 1 };
    for i in 0..n {
        let pn = u32_at(plc, 4 * (n + 1) + 4 * i) & 0x3F_FFFF;
        let off = pn as usize * FKP_SIZE;
        if off + FKP_SIZE > word.len() {
            continue;
        }
        let page = &word[off..off + FKP_SIZE];
        let crun = page[FKP_SIZE - 1] as usize;
        let rgb = 4 * (crun + 1);
        if rgb + crun * step > FKP_SIZE - 1 {
            continue;
        }
        for k in 0..crun {
            let (fcs, fce) = (u32_at(page, 4 * k), u32_at(page, 4 * (k + 1)));
            let b = page[rgb + k * step] as usize;
            if let Some(paras) = paras.as_deref_mut() {
                let mut r = ParaRun { fc_start: fcs, fc_end: fce, istd: 0, p: ParaProps::unset() };
                if b != 0 && b * 2 + 2 < FKP_SIZE {
                    let px = b * 2;
                    let (len, d) = if page[px] != 0 {
                        (2 * page[px] as usize - 1, px + 1)
                    } else {
                        (2 * page[px + 1] as usize, px + 2)
                    };
                    if len >= 2 && d + len <= FKP_SIZE {
                        r.istd = u16_at(page, d);
                        each_sprm(&page[d + 2..d + len], |s, op| r.p.apply_sprm(s, op));
                    }
                }
                paras.push(r);
            } else if let Some(runs) = runs.as_deref_mut() {
                let mut r = CharRun { fc_start: fcs, fc_end: fce, p: CharProps::unset() };
                if b != 0 && b * 2 + 1 < FKP_SIZE {
                    let cx = b * 2;
                    let len = page[cx] as usize;
                    if cx + 1 + len <= FKP_SIZE {
                        each_sprm(&page[cx + 1..cx + 1 + len], |s, op| r.p.apply_sprm(s, op));
                    }
                }
                runs.push(r);
            }
        }
    }
}

/// The run holding fc, by bisection as Word sorts them
fn run_at(n: usize, fc: u32, range: impl Fn(usize) -> (u32, u32)) -> Option<usize> {
    let (mut lo, mut hi) = (0, n);
    while lo < hi {
        let mid = (lo + hi) / 2;
        let (start, end) = range(mid);
        if fc < start {
            hi = mid;
        } else if fc >= end {
            lo = mid + 1;
        } else {
            return Some(mid);
        }
    }
    None
}

fn para_at(runs: &[ParaRun], fc: u32) -> Option<usize> {
    run_at(runs.len(), fc, |i| (runs[i].fc_start, runs[i].fc_end))
}

fn char_at(runs: &[CharRun], fc: u32) -> Option<usize> {
    run_at(runs.len(), fc, |i| (runs[i].fc_start, runs[i].fc_end))
}

// ---- Styles and fonts ----

struct Sheet {
    /// by istd
    styles: Vec<Style>,
    /// ftcAsci of the style sheet
    default_font: i32,
    /// names, by font index
    fonts: Vec<String>,
}

/// The slice [fc, fc + lcb) of the table stream, when it is inside
fn table_slice(table: &[u8], fc: u32, lcb: u32) -> Option<&[u8]> {
    if fc as u64 + lcb as u64 > table.len() as u64 {
        return None;
    }
    Some(&table[fc as usize..fc as usize + lcb as usize])
}

impl Sheet {
    /// Style sheet (STSH): each style's base and the formatting of its UPXs
    fn read_styles(&mut self, table: &[u8], fc: u32, lcb: u32) {
        if lcb < 4 {
            return;
        }
        let Some(stsh) = table_slice(table, fc, lcb) else { return };
        let lcb = lcb as usize;
        let cb_stshi = u16_at(stsh, 0) as usize;
        if cb_stshi + 2 > lcb || cb_stshi < 4 {
            return;
        }
        let (cstd, cb_base) = (u16_at(stsh, 2), u16_at(stsh, 4) as usize);
        if cb_stshi >= 14 {
            self.default_font = u16_at(stsh, 2 + 12) as i32;
        }
        let mut off = 2 + cb_stshi;
        let mut i = 0;
        while i < cstd && off + 2 <= lcb {
            let cb = u16_at(stsh, off) as usize;
            off += 2;
            let mut st = Style { sti: 0x0FFE, base: NO_STYLE, pp: ParaProps::unset(), cp: CharProps::unset() };
            if cb >= 10 && cb_base >= 10 && off + cb <= lcb {
                let std = &stsh[off..off + cb];
                st.sti = u16_at(std, 0) & 0x0FFF;
                let stk = u16_at(std, 2) & 0xF;
                st.base = u16_at(std, 2) >> 4;
                let cupx = u16_at(std, 4) & 0xF;
                // Name (Xstz: count, UTF-16, terminator), then the UPXs at even offsets
                let mut p = cb_base;
                if p + 2 <= cb {
                    p += 2 + 2 * u16_at(std, p) as usize + 2;
                }
                for k in 0..cupx {
                    if p % 2 != 0 {
                        p += 1;
                    }
                    if p + 2 > cb {
                        break;
                    }
                    let n = u16_at(std, p) as usize;
                    if p + 2 + n > cb {
                        break;
                    }
                    let upx = &std[p + 2..p + 2 + n];
                    if stk == 1 && k == 0 && n >= 2 {
                        each_sprm(&upx[2..], |s, op| st.pp.apply_sprm(s, op));
                    } else if (stk == 1 && k == 1) || (stk == 2 && k == 0) {
                        each_sprm(upx, |s, op| st.cp.apply_sprm(s, op));
                    }
                    p += 2 + n;
                }
            }
            self.styles.push(st);
            off += cb;
            i += 1;
        }
    }

    /// Font table (SttbfFfn): FFN records, the name after 40 bytes
    fn read_fonts(&mut self, table: &[u8], fc: u32, lcb: u32) {
        if lcb < 4 {
            return;
        }
        let Some(p) = table_slice(table, fc, lcb) else { return };
        let lcb = lcb as usize;
        let n = u16_at(p, 0);
        let mut off = 4;
        let mut i = 0;
        while i < n && off < lcb {
            let size = p[off] as usize + 1;
            if off + size > lcb {
                break;
            }
            let mut name = String::new();
            let mut k = off + 40;
            while k + 1 < off + size {
                let c = u16_at(p, k) as u32;
                if c == 0 {
                    break;
                }
                if let Some(ch) = char::from_u32(c) {
                    name.push(ch);
                }
                k += 2;
            }
            self.fonts.push(name);
            off += size;
            i += 1;
        }
    }

    /// Styles from the base of the chain to istd
    fn style_chain(&self, istd: u32) -> Vec<&Style> {
        let mut chain = Vec::new();
        let mut st = self.styles.get(istd as usize);
        while let (Some(s), true) = (st, chain.len() < MAX_STYLE_CHAIN) {
            chain.insert(0, s);
            st = if s.base != NO_STYLE { self.styles.get(s.base as usize) } else { None };
        }
        chain
    }
}

fn merge_flag(base: i32, v: i32) -> i32 {
    if v == UNSET || v == 0x80 {
        base
    } else if v == 0x81 {
        (base == 0) as i32
    } else {
        (v != 0) as i32
    }
}

impl CharProps {
    fn merge(&mut self, src: &CharProps) {
        self.bold = merge_flag(self.bold, src.bold);
        self.italic = merge_flag(self.italic, src.italic);
        self.underline = merge_flag(self.underline, src.underline);
        self.strike = merge_flag(self.strike, src.strike);
        self.caps = merge_flag(self.caps, src.caps);
        self.hidden = merge_flag(self.hidden, src.hidden);
        for (d, s) in [(&mut self.vert, src.vert), (&mut self.size, src.size), (&mut self.font, src.font)] {
            if s != UNSET {
                *d = s;
            }
        }
        if src.color >= 0 {
            self.color = src.color;
        }
        if src.highlight >= 0 {
            self.highlight = src.highlight;
        }
    }
}

impl ParaProps {
    fn merge(&mut self, src: &ParaProps) {
        for (d, s) in [
            (&mut self.jc, src.jc),
            (&mut self.left, src.left),
            (&mut self.right, src.right),
            (&mut self.first, src.first),
            (&mut self.before, src.before),
            (&mut self.after, src.after),
            (&mut self.page_break, src.page_break),
            (&mut self.outline, src.outline),
        ] {
            if s != UNSET {
                *d = s;
            }
        }
    }
}

impl Sheet {
    /// Character properties of a run in a paragraph of style istd
    fn resolve_char(&self, istd: u32, direct: Option<&CharProps>) -> CharProps {
        let mut out = CharProps {
            bold: 0,
            italic: 0,
            underline: 0,
            strike: 0,
            caps: 0,
            hidden: 0,
            vert: 0,
            size: 20,
            font: self.default_font,
            color: COLOR_NONE as i64,
            highlight: COLOR_NONE as i64,
            istd: UNSET,
        };
        let mut styled = false;
        let mut sti = 0x0FFE;
        for st in self.style_chain(istd) {
            out.merge(&st.cp);
            styled |= st.cp.size != UNSET || st.cp.bold != UNSET;
            sti = st.sti;
        }
        // A heading style without formatting of its own: Word's default look
        if !styled && (1..=3).contains(&sti) {
            const SIZES: [i32; 4] = [0, 32, 26, 24];
            out.size = out.size.max(SIZES[sti as usize]);
            out.bold = 1;
        }
        if let Some(d) = direct {
            if d.istd != UNSET {
                for st in self.style_chain(d.istd as u32) {
                    out.merge(&st.cp);
                }
            }
            out.merge(d);
        }
        out
    }

    fn resolve_para(&self, run: Option<&ParaRun>) -> ParaProps {
        let mut out = ParaProps::unset();
        let Some(run) = run else { return out };
        for st in self.style_chain(run.istd as u32) {
            out.merge(&st.pp);
            out.heading = if (1..=9).contains(&st.sti) { st.sti as i32 } else { 0 };
        }
        out.merge(&run.p);
        out.in_table = run.p.in_table;
        out.ttp = run.p.ttp;
        out.ilfo = run.p.ilfo;
        out.ilvl = run.p.ilvl;
        out
    }
}

fn twips(v: i32) -> f64 {
    if v == UNSET {
        0.0
    } else {
        v as f64 / TWIPS_PER_PT
    }
}

// ---- Output ----

struct Field {
    in_code: bool,
    code: Vec<u8>,
    link: bool,
}

struct Out<'a> {
    w: DocBuilder,
    sheet: &'a Sheet,
    paras: &'a [ParaRun],
    runs: &'a [CharRun],
    max_chars: usize,
    truncated: bool,
    table_open: bool,
    row_open: bool,
    cell_open: bool,
    link: bool,
    /// text of the current run
    pending: Vec<u8>,
    pending_props: CharProps,
    has_pending: bool,
    /// cache of the last resolved properties
    last: Option<(Option<usize>, Option<usize>, CharProps)>,
}

impl<'a> Out<'a> {
    fn new(doc: &'a Doc, font: Option<&[u8]>, size: f64, max_chars: usize) -> Out<'a> {
        let w = DocBuilder::new(font, size);
        Out {
            w,
            sheet: &doc.sheet,
            paras: &doc.paras,
            runs: &doc.runs,
            max_chars,
            truncated: false,
            table_open: false,
            row_open: false,
            cell_open: false,
            link: false,
            pending: Vec::new(),
            pending_props: CharProps::unset(),
            has_pending: false,
            last: None,
        }
    }

    fn run_from_props(&self, p: &CharProps) -> DocRun {
        let mut run = DocRun::plain();
        run.bold = p.bold == 1;
        run.italic = p.italic == 1;
        run.underline = p.underline == 1;
        run.strike = p.strike == 1;
        run.caps = p.caps == 1;
        run.vert = match p.vert {
            1 => 1,
            2 => -1,
            _ => 0,
        };
        run.size = if p.size > 0 { p.size as f64 / 2.0 } else { 0.0 };
        run.font = self.sheet.font_name(p.font).map(<[u8]>::to_vec);
        run.color = if p.color >= 0 { p.color as u32 } else { COLOR_NONE };
        run.highlight = if p.highlight >= 0 { p.highlight as u32 } else { COLOR_NONE };
        run
    }

    fn flush(&mut self) {
        if !self.has_pending {
            return;
        }
        if !self.pending.is_empty() {
            let mut run = self.run_from_props(&self.pending_props);
            run.link = self.link;
            self.w.text(&self.pending, &run);
        }
        self.pending.clear();
        self.has_pending = false;
    }

    /// Table structure for a paragraph in or out of a table
    fn ensure_structure(&mut self, in_table: bool) {
        if !in_table {
            if self.table_open {
                self.w.table_end();
                self.table_open = false;
                self.row_open = false;
                self.cell_open = false;
            }
            return;
        }
        if !self.table_open {
            self.w.table_start();
            self.table_open = true;
        }
        if !self.row_open {
            self.w.row_start(false);
            self.row_open = true;
        }
        if !self.cell_open {
            self.w.cell_start(1);
            self.cell_open = true;
        }
    }

    fn append_char(&mut self, dc: &DocChar, c: u32, para: &ParaProps) {
        self.ensure_structure(para.in_table);
        let run = char_at(self.runs, dc.fc);
        let pr = para_at(self.paras, dc.fc);
        let props = match self.last {
            Some((p, r, props)) if p == pr && r == run => props,
            _ => {
                let istd = pr.map_or(0, |i| self.paras[i].istd as u32);
                let props = self.sheet.resolve_char(istd, run.map(|i| &self.runs[i].p));
                self.last = Some((pr, run, props));
                props
            }
        };
        if props.hidden == 1 {
            return;
        }
        if self.has_pending && !props.same(&self.pending_props) {
            self.flush();
        }
        self.pending_props = props;
        self.has_pending = true;
        push_char(&mut self.pending, c);
    }

    fn end_paragraph(&mut self, p: &ParaProps) {
        self.flush();
        self.ensure_structure(p.in_table);
        let mut para = DocPara::plain();
        para.align = match p.jc {
            1 => Align::Center,
            2 => Align::Right,
            3 | 4 => Align::Justify,
            _ => Align::Left,
        };
        para.left = twips(p.left);
        para.right = twips(p.right);
        para.first = twips(p.first);
        para.before = twips(p.before);
        para.after = twips(p.after);
        // Outline level for the tagbar: the paragraph's or its styles', else a Heading N style
        para.outline = if p.outline != UNSET {
            if (0..9).contains(&p.outline) {
                p.outline + 1
            } else {
                0
            }
        } else {
            p.heading
        };
        let mut label = None;
        if p.ilfo > 0 {
            label = Some("•".as_bytes());
            if p.left == UNSET {
                para.left = 18.0 * (p.ilvl.min(8) + 1) as f64;
                para.first = -18.0;
            }
        }
        self.w.end_paragraph(Some(&para), label, None);
    }

    fn render(&mut self, chars: &[DocChar]) {
        let mut fields: Vec<Field> = Vec::new();
        let mut para = ParaProps::unset();
        let mut cur: Option<Option<usize>> = None;
        for dc in chars {
            let mut c = dc.c;
            let pr = para_at(self.paras, dc.fc);
            if cur != Some(pr) {
                cur = Some(pr);
                para = self.sheet.resolve_para(pr.map(|i| &self.paras[i]));
            }
            if c == 0x13 {
                fields.push(Field { in_code: true, code: Vec::new(), link: false });
                continue;
            }
            if let Some(top) = fields.last_mut() {
                if c == 0x14 {
                    top.in_code = false;
                    if is_hyperlink(glib::until_nul(&top.code)) {
                        top.link = true;
                        self.flush();
                        self.link = true;
                    }
                    continue;
                }
                if c == 0x15 {
                    if top.link {
                        self.flush();
                        self.link = false;
                    }
                    fields.pop();
                    continue;
                }
                if top.in_code {
                    push_char(&mut top.code, c);
                    continue;
                }
            }
            if c == 0x07 && para.ttp {
                // End of a row
                self.flush();
                if self.row_open {
                    self.w.row_end();
                }
                self.row_open = false;
                self.cell_open = false;
                continue;
            }
            if c == 0x0D || c == 0x07 {
                self.end_paragraph(&para);
                if c == 0x07 && self.cell_open {
                    self.w.cell_end();
                    self.cell_open = false;
                }
                if self.w.length() >= self.max_chars {
                    self.truncated = true;
                    break;
                }
                continue;
            }
            if c == 0x0C {
                self.end_paragraph(&para);
                if !para.in_table {
                    self.w.page_break();
                }
                continue;
            }
            if c == 0x0B {
                c = LINE_BREAK;
            }
            if c == 0x1E {
                c = '-' as u32;
            }
            if (c < 0x20 && c != 0x09) || c == 0xFFFD {
                continue; // pictures, footnote marks, optional hyphens
            }
            if para.page_break == 1 && !self.has_pending && !para.in_table {
                self.w.page_break();
                para.page_break = 0;
            }
            self.append_char(dc, c, &para);
        }
        self.flush();
        self.ensure_structure(false);
    }
}

impl Sheet {
    fn font_name(&self, font: i32) -> Option<&[u8]> {
        usize::try_from(font).ok().and_then(|i| self.fonts.get(i)).map(|f| f.as_bytes())
    }
}

/// g_string_append_unichar()
fn push_char(out: &mut Vec<u8>, c: u32) {
    let mut buf = [0u8; 4];
    if let Some(ch) = char::from_u32(c) {
        out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
    }
}

/// A HYPERLINK field code with a quoted target
fn is_hyperlink(code: &[u8]) -> bool {
    let start = code.iter().position(|&c| c != b' ').unwrap_or(code.len());
    let p = &code[start..];
    if p.len() < 9 || !p[..9].eq_ignore_ascii_case(b"HYPERLINK") {
        return false;
    }
    match p.iter().position(|&c| c == b'"') {
        Some(q) => p[q + 1..].contains(&b'"'),
        None => false,
    }
}

// ---- Text ----

/// Characters of the CP range [cp_from, cp_to) from the piece table (Clx)
fn read_pieces(word: &[u8], clx: &[u8], cp_from: u32, cp_to: u32, limit: usize, out: &mut Vec<DocChar>) -> bool {
    let lcb = clx.len();
    let mut i = 0;
    while i < lcb && clx[i] == 0x01 {
        if i + 3 > lcb {
            return false;
        }
        i += 3 + u16_at(clx, i + 1) as usize; // Prc: property modifiers, skipped
    }
    if i + 5 > lcb || clx[i] != 0x02 {
        return false;
    }
    let plc_len = u32_at(clx, i + 1) as usize;
    if plc_len < 4 || plc_len > lcb - i - 5 || (plc_len - 4) % 12 != 0 {
        return false;
    }
    let plc = &clx[i + 5..i + 5 + plc_len];
    let n = (plc_len - 4) / 12;
    let mut k = 0;
    while k < n && out.len() < limit {
        let cp_start = u32_at(plc, 4 * k);
        let mut cp_end = u32_at(plc, 4 * (k + 1));
        if cp_start >= cp_to {
            break;
        }
        cp_end = cp_end.min(cp_to);
        let skip = cp_from.saturating_sub(cp_start);
        if cp_end <= cp_start.wrapping_add(skip) {
            k += 1;
            continue;
        }
        let pcd = 4 * (n + 1) + 8 * k;
        let mut fc = u32_at(plc, pcd + 2);
        let compressed = fc & 0x4000_0000 != 0;
        let count = cp_end - cp_start;
        if compressed {
            fc = (fc & !0x4000_0000) / 2;
            if fc as u64 + count as u64 > word.len() as u64 {
                return false;
            }
            let mut j = skip;
            while j < count && out.len() < limit {
                let at = fc + j;
                out.push(DocChar { c: from_cp1252(word[at as usize]), fc: at });
                j += 1;
            }
        } else {
            if fc as u64 + 2 * count as u64 > word.len() as u64 {
                return false;
            }
            let at = |j: u32| u16_at(word, (fc + 2 * j) as usize) as u32;
            let mut j = skip;
            while j < count && out.len() < limit {
                let c = at(j);
                // Surrogate pairs
                if (0xD800..0xDC00).contains(&c) && j + 1 < count {
                    let lo = at(j + 1);
                    if (0xDC00..0xE000).contains(&lo) {
                        out.push(DocChar { c: 0x10000 + ((c - 0xD800) << 10) + (lo - 0xDC00), fc: fc + 2 * j });
                        j += 2;
                        continue;
                    }
                }
                out.push(DocChar { c: if (0xD800..0xE000).contains(&c) { 0xFFFD } else { c }, fc: fc + 2 * j });
                j += 1;
            }
        }
        k += 1;
    }
    true
}

struct Doc<'a> {
    word: &'a [u8],
    table: &'a [u8],
    /// the piece table, empty when there is none
    clx: &'a [u8],
    sheet: Sheet,
    paras: Vec<ParaRun>,
    runs: Vec<CharRun>,
}

impl DocPageSetup {
    /// Section properties (SEP) of the page
    fn apply_sprm(&mut self, sprm: u16, op: &[u8]) {
        if op.len() < 2 {
            return;
        }
        let u = (u16_at(op, 0) as f64 / 20.0).abs();
        let v = (u16_at(op, 0) as i16 as f64 / 20.0).abs(); // twips
        match sprm {
            0xB01F => self.width = u,  // sprmSXaPage
            0xB020 => self.height = u, // sprmSYaPage
            0xB021 => self.left = u,   // sprmSDxaLeft
            0xB022 => self.right = u,  // sprmSDxaRight
            0x9023 => self.top = v,    // sprmSDyaTop
            0x9024 => self.bottom = v, // sprmSDyaBottom
            0xB017 => self.header = u, // sprmSDyaHdrTop
            0xB018 => self.footer = u, // sprmSDyaHdrBottom
            _ => {}
        }
    }
}

/// The page of the first section (PlcfSed: its SED points to a SEPX in the
/// WordDocument stream); Word's defaults (Letter, 1 and 1.25 inch margins)
/// for what it does not set
fn read_page_setup(word: &[u8], table: &[u8], fc: u32, lcb: u32, page: &mut DocPageSetup) {
    page.width = 612.0;
    page.height = 792.0;
    page.top = 72.0;
    page.bottom = 72.0;
    page.left = 90.0;
    page.right = 90.0;
    page.header = 36.0;
    page.footer = 36.0;
    if lcb < 4 + 4 + 12 {
        return;
    }
    let Some(plc) = table_slice(table, fc, lcb) else { return };
    let n = (lcb as usize - 4) / 16;
    let fc_sepx = u32_at(plc, 4 * (n + 1) + 2);
    if fc_sepx == 0xFFFF_FFFF || fc_sepx as u64 + 2 > word.len() as u64 {
        return;
    }
    let at = fc_sepx as usize;
    let cb = u16_at(word, at) as usize;
    if at + 2 + cb > word.len() {
        return;
    }
    each_sprm(&word[at + 2..at + 2 + cb], |s, op| page.apply_sprm(s, op));
}

impl Doc<'_> {
    /// A story (header, footer) written alone; NULL when it is empty
    fn render_story(&self, cp_from: u32, cp_to: u32, font: Option<&[u8]>, size: f64) -> Option<DocModel> {
        if cp_to <= cp_from.wrapping_add(1) {
            return None;
        }
        let mut chars = Vec::new();
        read_pieces(self.word, self.clx, cp_from, cp_to, MAX_HEADER_CHARS, &mut chars);
        let mut o = Out::new(self, font, size, MAX_HEADER_CHARS);
        o.render(&chars);
        Some(o.w.finish_model())
    }
}

/// What the FIB of a Word 97+ file gives
struct Fib {
    ccp_text: u32,
    ccp_ftn: u32,
    ccp_hdd: u32,
    fc_hdd: u32,
    lcb_hdd: u32,
}

/// Why a document cannot be shown
#[derive(Debug)]
pub struct DocReadError {
    pub error: ::glib::Error,
    pub encrypted: bool, // the document needs its password
}

fn invalid(message: String) -> ::glib::Error {
    glib::io_error(::gio::IOErrorEnum::InvalidData, message.as_bytes())
}

impl OleReader {
    /// The preview of the Word document of a compound file: the text view or
    /// the pages (pages), title and subtitle on top, max_text characters at
    /// most
    pub fn preview_doc(
        &mut self,
        title: &[u8],
        subtitle: Option<&[u8]>,
        max_text: usize,
        pages: bool,
        zoom: f64,
    ) -> Result<OwnedDoc, DocReadError> {
        let failed = |error| DocReadError { error, encrypted: false };
        let word = self.read(b"WordDocument", WORD_MAX_STREAM).map_err(failed)?;
        self.preview_word(&word, title, subtitle, max_text, pages, zoom)
    }

    #[allow(clippy::too_many_arguments)]
    fn preview_word(
        &mut self,
        word: &[u8],
        title: &[u8],
        subtitle: Option<&[u8]>,
        max_text: usize,
        pages: bool,
        zoom: f64,
    ) -> Result<OwnedDoc, DocReadError> {
        let failed = |error| DocReadError { error, encrypted: false };
        if word.len() < 0x20 {
            return Err(failed(invalid(tr("the document header is truncated"))));
        }
        let (ident, nfib, flags) = (u16_at(word, 0), u16_at(word, 2), u16_at(word, 0x0A));
        if ident != 0xA5EC && ident != 0xA5DC {
            return Err(failed(invalid(tr("not a Word document"))));
        }
        if flags & 0x0100 != 0 {
            let error =
                glib::io_error(::gio::IOErrorEnum::PermissionDenied, tr("the document is encrypted").as_bytes());
            return Err(DocReadError { error, encrypted: true });
        }
        let limit = max_text.wrapping_mul(2).wrapping_add(1024); // characters read (field codes are skipped)
        let mut chars: Vec<DocChar> = Vec::new();
        let mut doc = Doc {
            word,
            table: &[],
            clx: &[],
            sheet: Sheet { styles: Vec::new(), default_font: UNSET, fonts: Vec::new() },
            paras: Vec::new(),
            runs: Vec::new(),
        };
        let mut error: Option<::glib::Error> = None;
        let mut tb: Option<Vec<u8>> = None;
        let mut ok = false;
        let mut fib = Fib { ccp_text: 0, ccp_ftn: 0, ccp_hdd: 0, fc_hdd: 0, lcb_hdd: 0 };
        let mut page = DocPageSetup::default();
        let mut table_fclcb = None;
        if nfib < 0xC0 {
            // Word 6 / 95: one 8-bit piece from fcMin to fcMac
            let (fc_min, fc_mac) = (u32_at(word, 0x18), u32_at(word, 0x1C));
            if fc_min < fc_mac && fc_mac as usize <= word.len() {
                let mut fc = fc_min;
                while fc < fc_mac && chars.len() < limit {
                    chars.push(DocChar { c: from_cp1252(word[fc as usize]), fc });
                    fc += 1;
                }
                ok = true;
            }
        } else if word.len() >= 64 {
            // Word 97+: FibBase, then the counted fibRgW, fibRgLw and fibRgFcLcb
            let csw = u16_at(word, 32) as usize;
            let lw = 32 + 2 + csw * 2;
            let cslw = if lw + 2 <= word.len() { u16_at(word, lw) as usize } else { 0 };
            let rg_lw = lw + 2;
            let fclcb = rg_lw + cslw * 4;
            let cb_fclcb = if fclcb + 2 <= word.len() { u16_at(word, fclcb) } else { 0 };
            let rg = fclcb + 2;
            if cslw >= 4 && cb_fclcb >= 68 && rg + 68 * 4 <= word.len() {
                fib.ccp_text = u32_at(word, rg_lw + 12);
                if cslw >= 6 {
                    fib.ccp_ftn = u32_at(word, rg_lw + 16);
                    fib.ccp_hdd = u32_at(word, rg_lw + 20);
                }
                let name: &[u8] = if flags & 0x0200 != 0 { b"1Table" } else { b"0Table" };
                match self.read(name, TABLE_MAX_STREAM) {
                    Ok(t) => {
                        tb = Some(t);
                        table_fclcb = Some(rg);
                    }
                    Err(e) => error = Some(e),
                }
            } else {
                error = Some(invalid(tr("the document header is damaged")));
            }
        }
        if let (Some(table), Some(rg)) = (tb.as_deref(), table_fclcb) {
            let fclcb = |i: usize| u32_at(word, rg + 4 * i);
            doc.table = table;
            let (fc_clx, lcb_clx) = (fclcb(66), fclcb(67));
            match table_slice(table, fc_clx, lcb_clx) {
                Some(clx) if lcb_clx > 0 => {
                    doc.clx = clx;
                    ok = read_pieces(word, clx, 0, fib.ccp_text, limit, &mut chars);
                }
                _ => {}
            }
            if !ok && error.is_none() {
                error = Some(invalid(tr("damaged piece table")));
            }
            if let Some(plc) = table_slice(table, fclcb(26), fclcb(27)) {
                read_fkps(word, plc, Some(&mut doc.paras), None);
            }
            if let Some(plc) = table_slice(table, fclcb(24), fclcb(25)) {
                read_fkps(word, plc, None, Some(&mut doc.runs));
            }
            doc.sheet.read_styles(table, fclcb(2), fclcb(3));
            doc.sheet.read_fonts(table, fclcb(30), fclcb(31));
            fib.fc_hdd = fclcb(22);
            fib.lcb_hdd = fclcb(23);
            read_page_setup(word, table, fclcb(12), fclcb(13), &mut page);
        }
        if ok {
            return Ok(doc.render_document(&chars, &fib, &page, title, subtitle, max_text, pages, zoom));
        }
        Err(failed(error.unwrap_or_else(|| invalid(tr("the text of the document cannot be found")))))
    }
}

impl Doc<'_> {
    #[allow(clippy::too_many_arguments)]
    fn render_document(
        &self,
        chars: &[DocChar],
        fib: &Fib,
        page: &DocPageSetup,
        title: &[u8],
        subtitle: Option<&[u8]>,
        max_text: usize,
        pages: bool,
        zoom: f64,
    ) -> OwnedDoc {
        // Normal text at the preview's size
        let normal = self.sheet.resolve_char(0, None);
        let size = if normal.size > 0 { normal.size as f64 / 2.0 } else { 10.0 };
        let font = self.sheet.font_name(normal.font);
        let mut o = Out::new(self, font, size, max_text.max(1));
        o.render(chars);
        let truncated = o.truncated;
        let body = o.w.finish_model();
        // Header and footer stories: 6 separators, then even / odd header,
        // even / odd footer, first header / footer of the first section
        let mut header = None;
        let mut footer = None;
        let n_hdd = if fib.lcb_hdd >= 4 { fib.lcb_hdd / 4 } else { 0 };
        if !self.clx.is_empty() && fib.ccp_hdd > 0 && n_hdd >= 11 {
            if let Some(plc) = table_slice(self.table, fib.fc_hdd, fib.lcb_hdd) {
                let base = fib.ccp_text.wrapping_add(fib.ccp_ftn);
                let story = |i: usize| {
                    (
                        base.wrapping_add(u32_at(plc, 4 * i).min(fib.ccp_hdd)),
                        base.wrapping_add(u32_at(plc, 4 * (i + 1)).min(fib.ccp_hdd)),
                    )
                };
                let (a, b) = story(7);
                header = self.render_story(a, b, font, size);
                if header.is_none() && n_hdd >= 12 {
                    let (a, b) = story(10);
                    header = self.render_story(a, b, font, size);
                }
                let (a, b) = story(9);
                footer = self.render_story(a, b, font, size);
            }
        }
        let note = truncated.then(|| tr("The document continues; the preview stops here."));
        doc_pages_or_text(
            pages,
            title,
            subtitle,
            page,
            header.as_ref(),
            &body,
            footer.as_ref(),
            note.as_ref().map(|n| n.as_bytes()),
            zoom,
        )
    }
}
