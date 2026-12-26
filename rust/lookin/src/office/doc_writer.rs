//! Word processing documents written as preview documents
//! (office/doc_writer.rs). The readers fill a DocModel through a
//! DocBuilder; doc_pages lays the model out in pages, DocModel::preview()
//! writes it as a text view.

#![forbid(unsafe_code)]

use crate::glib;
use crate::preview::preview_doc::PreviewStyle;
use crate::preview::preview_doc::{Align, DocWriter, OwnedDoc, PreviewParagraph};

const PX_PER_PT: f64 = 4.0 / 3.0; // 96 dpi
const MAX_INDENT_PX: i32 = 400;
const MAX_SPACE_PX: i32 = 48;
const MAX_IMAGE_PX: f64 = 1600.0;
const MAX_CELL_WIDTH: i32 = 40; // characters of a column before its text wraps
const MAX_TABLE_WIDTH: i32 = 110; // characters of a whole table line
const MIN_SHRUNK_WIDTH: i32 = 8;
const MAX_COLUMNS: u32 = 32;
const MAX_TABLE_ROWS: u32 = 500;
const LABEL_GAP: &[u8] = "\u{2002}".as_bytes(); // en space after a list label
const COLOR_NONE: u32 = 0xFFFF_FFFF;

// PreviewStyle

// DocBlockKind

/// The character format of a run of text
#[derive(Clone, Debug, PartialEq)]
pub struct DocRun {
    pub font: Option<Vec<u8>>, // None: the default font
    pub size: f64,             // points, 0: the default size
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub caps: bool,
    pub link: bool,
    pub vert: i32, // > 0 superscript, < 0 subscript
    pub color: u32,
    pub highlight: u32,
}

impl DocRun {
    /// No format: default font and size, no colour
    pub fn plain() -> DocRun {
        DocRun {
            font: None,
            size: 0.0,
            bold: false,
            italic: false,
            underline: false,
            strike: false,
            caps: false,
            link: false,
            vert: 0,
            color: COLOR_NONE,
            highlight: COLOR_NONE,
        }
    }
}

impl Default for DocRun {
    fn default() -> Self {
        DocRun::plain()
    }
}

/// The layout of a paragraph, in points
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DocPara {
    pub align: Align,
    pub left: f64,
    pub right: f64,
    pub first: f64,
    pub before: f64,
    pub after: f64,
    pub outline: i32,
}

impl DocPara {
    /// Left aligned, no indent, no space
    pub fn plain() -> DocPara {
        DocPara { align: Align::Left, left: 0.0, right: 0.0, first: 0.0, before: 0.0, after: 0.0, outline: 0 }
    }
}

impl Default for DocPara {
    fn default() -> Self {
        DocPara::plain()
    }
}

/// DocSeg: text (None for a picture) in a run
pub struct DocSeg {
    pub text: Option<Vec<u8>>,
    pub run: DocRun,
    pub image: Option<::glib::Bytes>,
    pub image_width: f64,
    pub image_name: Vec<u8>,
}

/// DocParagraph
pub struct DocParagraph {
    pub segs: Vec<DocSeg>,
    pub layout: DocPara,
}

/// DocCell
pub struct DocCell {
    pub paras: Vec<DocParagraph>,
    pub span: u32,
}

/// DocRow
pub struct DocRow {
    pub cells: Vec<DocCell>,
    pub header: bool,
}

/// DocTable
#[derive(Default)]
pub struct DocTable {
    pub rows: Vec<DocRow>,
}

/// DocBlock
pub enum DocBlock {
    Paragraph(DocParagraph),
    Table(DocTable),
    PageBreak,
}

/// DocModel
pub struct DocModel {
    pub blocks: Vec<DocBlock>,
    pub default_font: Option<Vec<u8>>,
    pub default_size: f64,
}

/// DocPageSetup, in points
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DocPageSetup {
    pub width: f64,
    pub height: f64,
    pub top: f64,
    pub bottom: f64,
    pub left: f64,
    pub right: f64,
    pub header: f64,
    pub footer: f64,
}

impl Default for DocPageSetup {
    /// A4 with 2.5 cm margins
    fn default() -> Self {
        DocPageSetup {
            width: 595.3,
            height: 841.9,
            top: 70.9,
            bottom: 70.9,
            left: 70.9,
            right: 70.9,
            header: 35.4,
            footer: 35.4,
        }
    }
}

// ---- Model ----

impl DocParagraph {
    fn new() -> DocParagraph {
        DocParagraph { segs: Vec::new(), layout: DocPara::plain() }
    }

    fn add_text(&mut self, text: &[u8], run: &DocRun) {
        if let Some(last) = self.segs.last_mut() {
            if last.run == *run {
                if let Some(t) = &mut last.text {
                    t.extend_from_slice(text);
                    return;
                }
            }
        }
        self.segs.push(seg_new(text, run));
    }

    fn has_content(&self) -> bool {
        self.segs.iter().any(|s| match &s.text {
            None => true,
            Some(t) => t.iter().any(|&c| !glib::is_space(c)),
        })
    }
}

/// A segment of text in run
fn seg_new(text: &[u8], run: &DocRun) -> DocSeg {
    DocSeg { text: Some(text.to_vec()), run: run.clone(), image: None, image_width: 0.0, image_name: Vec::new() }
}

impl DocTable {
    fn has_content(&self) -> bool {
        self.rows.iter().any(|row| row.cells.iter().any(|cell| cell.paras.iter().any(|p| p.has_content())))
    }
}

impl DocModel {
    /// Whether it has text, a picture or a table with text
    pub fn has_content(&self) -> bool {
        self.blocks.iter().any(|b| match b {
            DocBlock::Paragraph(p) => p.has_content(),
            DocBlock::Table(t) => t.has_content(),
            DocBlock::PageBreak => false,
        })
    }
}

/// MIN() of two doubles (b when they do not compare)
fn min(a: f64, b: f64) -> f64 {
    if a < b {
        a
    } else {
        b
    }
}

impl DocPageSetup {
    /// A sane page setup: A4 for an unlikely size, default margins for
    /// unlikely ones, margins that leave room for the text
    pub fn fix(&mut self) {
        if !(self.width >= 72.0 && self.width <= 4000.0) || !(self.height >= 72.0 && self.height <= 4000.0) {
            self.width = 595.3;
            self.height = 841.9;
        }
        for (i, m) in
            [&mut self.top, &mut self.bottom, &mut self.left, &mut self.right, &mut self.header, &mut self.footer]
                .into_iter()
                .enumerate()
        {
            if !(*m >= 0.0 && *m <= 1000.0) {
                *m = if i < 4 { 72.0 } else { 36.0 };
            }
        }
        if self.left + self.right > self.width - 72.0 {
            let m = min(72.0, self.width / 8.0);
            self.left = m;
            self.right = m;
        }
        if self.top + self.bottom > self.height - 72.0 {
            let m = min(72.0, self.height / 8.0);
            self.top = m;
            self.bottom = m;
        }
        self.header = min(self.header, self.top);
        self.footer = min(self.footer, self.bottom);
    }
}

// ---- Builder ----

/// What a reader writes a document with
pub struct DocBuilder {
    model: DocModel,
    cur: DocParagraph, // paragraph being written
    length: usize,     // characters written
    table_depth: i32,
    table: Option<DocTable>, // outermost table
    row: Option<DocRow>,
    cell: Option<DocCell>,
}

impl DocBuilder {
    /// A builder for a document in default_font (None: the view's) at
    /// default_size points (11 when not positive)
    pub fn new(default_font: Option<&[u8]>, default_size: f64) -> DocBuilder {
        let model = DocModel {
            blocks: Vec::new(),
            default_font: default_font.map(|f| glib::until_nul(f).to_vec()),
            default_size: if default_size > 0.0 { default_size } else { 11.0 },
        };
        DocBuilder { model, cur: DocParagraph::new(), length: 0, table_depth: 0, table: None, row: None, cell: None }
    }

    /// The characters written so far
    pub fn length(&self) -> usize {
        self.length
    }

    /// Text in a run: made valid UTF-8, control characters but tabs dropped
    pub fn text(&mut self, text: &[u8], run: &DocRun) {
        let valid = glib::make_valid(text);
        let valid = String::from_utf8_lossy(&valid);
        let mut clean: String = valid.chars().filter(|&c| c == '\t' || c as u32 >= 0x20).collect();
        if clean.is_empty() {
            return;
        }
        if run.caps {
            clean = String::from_utf8_lossy(&glib::utf8_strup(clean.as_bytes())).into_owned();
        }
        self.cur.add_text(clean.as_bytes(), run);
        self.length += clean.chars().count();
    }

    /// A picture (data None: its name in brackets), width_pt wide (0: its
    /// own width)
    pub fn image(&mut self, data: Option<&::glib::Bytes>, width_pt: f64, name: Option<&[u8]>) {
        let name = name.map_or(&b"picture"[..], glib::until_nul);
        let seg = DocSeg {
            text: None,
            run: DocRun::plain(),
            image: data.cloned(),
            image_width: if width_pt > 0.0 { width_pt } else { 0.0 },
            image_name: name.to_vec(),
        };
        self.cur.segs.push(seg);
        self.length += 1;
    }

    fn add_block(&mut self, block: DocBlock) {
        self.model.blocks.push(block);
    }

    /// Ends the paragraph in a layout (None: plain), its label (a list
    /// number or bullet, None or empty: none) first in label_run
    pub fn end_paragraph(&mut self, para: Option<&DocPara>, label: Option<&[u8]>, label_run: Option<&DocRun>) {
        let mut p = std::mem::replace(&mut self.cur, DocParagraph::new());
        if let Some(label) = label.map(glib::until_nul).filter(|l| !l.is_empty()) {
            let plain = DocRun::plain();
            let mut s = seg_new(&[label, LABEL_GAP].concat(), label_run.unwrap_or(&plain));
            s.run.link = false;
            p.segs.insert(0, s);
        }
        if let Some(para) = para {
            p.layout = *para;
        }
        if self.table_depth > 0 {
            if let Some(cell) = self.cell.as_mut().filter(|_| !p.segs.is_empty()) {
                cell.paras.push(p);
            }
            return;
        }
        self.add_block(DocBlock::Paragraph(p));
    }

    fn end_plain_paragraph(&mut self) {
        if !self.cur.segs.is_empty() {
            self.end_paragraph(None, None, None);
        }
    }

    /// A page break (none inside a table)
    pub fn page_break(&mut self) {
        if self.table_depth > 0 {
            return;
        }
        self.end_plain_paragraph();
        self.add_block(DocBlock::PageBreak);
    }

    /// A table starts (the tables in it are flattened into its cells)
    pub fn table_start(&mut self) {
        self.table_depth += 1;
        if self.table_depth > 1 {
            return;
        }
        self.end_plain_paragraph();
        self.table = Some(DocTable::default());
    }

    /// A row starts (header: a heading row)
    pub fn row_start(&mut self, header: bool) {
        if self.table_depth != 1 {
            return;
        }
        self.row_end();
        self.row = Some(DocRow { cells: Vec::new(), header });
    }

    /// A cell starts, span columns wide
    pub fn cell_start(&mut self, span: u32) {
        if self.table_depth != 1 {
            return;
        }
        if self.row.is_none() {
            self.row_start(false);
        }
        self.cell_end();
        self.cell = Some(DocCell { paras: Vec::new(), span: span.clamp(1, MAX_COLUMNS) });
    }

    /// The cell ends
    pub fn cell_end(&mut self) {
        if self.table_depth != 1 || self.cell.is_none() {
            return;
        }
        self.end_plain_paragraph();
        let cell = self.cell.take();
        if let (Some(row), Some(cell)) = (self.row.as_mut(), cell) {
            row.cells.push(cell);
        }
    }

    /// The row ends (kept when it has cells, up to MAX_TABLE_ROWS rows)
    pub fn row_end(&mut self) {
        if self.table_depth != 1 || self.row.is_none() {
            return;
        }
        self.cell_end();
        let row = self.row.take();
        if let (Some(row), Some(table)) = (row, self.table.as_mut()) {
            if !row.cells.is_empty() && (table.rows.len() as u32) < MAX_TABLE_ROWS {
                table.rows.push(row);
            }
        }
    }

    /// The table ends
    pub fn table_end(&mut self) {
        if self.table_depth == 0 {
            return;
        }
        if self.table_depth > 1 {
            self.table_depth -= 1;
            return;
        }
        self.row_end();
        self.table_depth = 0;
        self.cur = DocParagraph::new();
        if let Some(t) = self.table.take() {
            self.add_block(DocBlock::Table(t));
        }
    }

    /// The model written, the tables left open ended (the builder starts
    /// over)
    pub fn finish_model(&mut self) -> DocModel {
        while self.table_depth > 0 {
            self.table_end();
        }
        self.end_plain_paragraph();
        let fresh = DocBuilder::new(self.model.default_font.as_deref(), self.model.default_size);
        std::mem::replace(self, fresh).model
    }

    /// The text view of the document written
    pub fn finish(&mut self) -> OwnedDoc {
        self.finish_model().preview()
    }
}

// ---- Text view ----

/// What the text view is written with
struct Emit<'a, 'd> {
    doc: &'a mut DocWriter<'d>,
    default_font: Option<&'a [u8]>,
    default_size: f64,
}

/// CLAMP() of a double (NaN stays NaN)
fn clamp(x: f64, lo: f64, hi: f64) -> f64 {
    if x > hi {
        hi
    } else if x < lo {
        lo
    } else {
        x
    }
}

/// (gint) of a double as x86 converts it (out of range and NaN: INT_MIN)
fn to_int(x: f64) -> i32 {
    if x.is_nan() || !(-2147483648.0..2147483648.0).contains(&x) {
        i32::MIN
    } else {
        x as i32
    }
}

impl Emit<'_, '_> {
    /// Spans of a run over [start, end); tables keep the grid font and size
    fn add_run_spans(&mut self, start: i32, end: i32, r: &DocRun, in_table: bool) {
        if end <= start {
            return;
        }
        let doc = &mut *self.doc;
        if r.bold {
            doc.add_span(start, end, PreviewStyle::Bold);
        }
        if r.italic {
            doc.add_span(start, end, PreviewStyle::Italic);
        }
        if r.underline || r.link {
            doc.add_span(start, end, PreviewStyle::Underline);
        }
        if r.strike {
            doc.add_span(start, end, PreviewStyle::Strike);
        }
        if r.highlight != COLOR_NONE {
            doc.add_color_span(start, end, PreviewStyle::Highlight, r.highlight);
        } else if r.link {
            doc.add_span(start, end, PreviewStyle::Link);
        } else if r.color != COLOR_NONE {
            doc.add_color_span(start, end, PreviewStyle::Color, r.color);
        }
        if in_table {
            return;
        }
        if r.vert > 0 {
            doc.add_span(start, end, PreviewStyle::Superscript);
        }
        if r.vert < 0 {
            doc.add_span(start, end, PreviewStyle::Subscript);
        }
        let font = r.font.as_deref().or(self.default_font);
        if let Some(font) = font.filter(|f| !f.is_empty()) {
            doc.add_arg_span(start, end, PreviewStyle::Family, font);
        }
        let size = if r.size > 0.0 { r.size } else { self.default_size };
        let scale = clamp(size / self.default_size, 0.5, 4.0);
        if r.vert == 0 && !(0.99..=1.01).contains(&scale) {
            doc.add_arg_span(start, end, PreviewStyle::Scale, glib::ascii_formatd("%.3f", scale).as_bytes());
        }
    }
}

fn px(pt: f64, lo: i32, hi: i32) -> i32 {
    to_int(clamp(pt * PX_PER_PT + if pt >= 0.0 { 0.5 } else { -0.5 }, lo as f64, hi as f64))
}

impl Emit<'_, '_> {
    /// Write the segments of a paragraph (outside tables)
    fn emit_segments(&mut self, p: &DocParagraph) {
        for s in &p.segs {
            let start = self.doc.offset();
            if let Some(text) = &s.text {
                self.doc.append(text);
                let end = self.doc.offset();
                self.add_run_spans(start, end, &s.run, false);
            } else if let Some(image) = &s.image {
                let w = s.image_width;
                self.doc.add_image(image, if w > 0.0 { to_int(min(w * PX_PER_PT, MAX_IMAGE_PX)) } else { 0 });
            } else {
                self.doc.append_styled(PreviewStyle::Dim, b"[");
                self.doc.append_styled(PreviewStyle::Dim, &s.image_name);
                self.doc.append_styled(PreviewStyle::Dim, b"]");
            }
        }
    }

    fn emit_paragraph(&mut self, p: &DocParagraph) {
        let pp = &p.layout;
        let start = self.doc.offset();
        self.emit_segments(p);
        self.doc.append(b"\n");
        let left = px(pp.left, 0, MAX_INDENT_PX);
        let layout = PreviewParagraph {
            align: pp.align,
            left,
            right: px(pp.right, 0, MAX_INDENT_PX),
            indent: px(pp.first, left.wrapping_neg(), MAX_INDENT_PX),
            above: px(pp.before, 0, MAX_SPACE_PX),
            below: px(pp.after, 0, MAX_SPACE_PX),
        };
        if layout.align != Align::Left
            || layout.left != 0
            || layout.right != 0
            || layout.indent != 0
            || layout.above != 0
            || layout.below != 0
        {
            let end = self.doc.offset();
            self.doc.add_paragraph_span(start, end, &layout);
        }
        if pp.outline > 0 {
            let end = self.doc.offset();
            self.doc.add_span(start, end, PreviewStyle::outline(pp.outline));
        }
    }
}

/// Centred short rule
fn emit_rule(doc: &mut DocWriter) {
    let start = doc.offset();
    doc.append_styled(PreviewStyle::Grid, "────────────────────────".as_bytes());
    doc.append(b"\n");
    let layout = PreviewParagraph { align: Align::Center, left: 0, right: 0, indent: 0, above: 8, below: 8 };
    let end = doc.offset();
    doc.add_paragraph_span(start, end, &layout);
}

// ---- Table layout ----

fn char_width(c: u32) -> i32 {
    if glib::unichar_iszerowidth(c) {
        0
    } else if glib::unichar_iswide(c) {
        2
    } else {
        1
    }
}

/// g_utf8_get_char() at p (with g_utf8_next_char()'s step), inside s
fn utf8_char(s: &[u8], p: usize) -> (u32, usize) {
    let b = s[p];
    let (len, mask) = match b {
        0x00..=0x7F => (1, 0x7F),
        0xC0..=0xDF => (2, 0x1F),
        0xE0..=0xEF => (3, 0x0F),
        0xF0..=0xF7 => (4, 0x07),
        0xF8..=0xFB => (5, 0x03),
        0xFC..=0xFD => (6, 0x01),
        _ => return (u32::MAX, 1),
    };
    let mut c = (b & mask) as u32;
    for i in 1..len {
        match s.get(p + i) {
            Some(&n) if n & 0xC0 == 0x80 => c = (c << 6) | (n & 0x3F) as u32,
            _ => return (u32::MAX, len),
        }
    }
    (c, len)
}

/// A paragraph as characters, each with the index of its segment
struct Flat {
    chars: Vec<u32>,
    segs: Vec<usize>,
}

impl DocParagraph {
    fn flatten(&self) -> Flat {
        let mut f = Flat { chars: Vec::new(), segs: Vec::new() };
        for (i, s) in self.segs.iter().enumerate() {
            let image;
            let text = match &s.text {
                Some(t) => &t[..],
                None => {
                    image = [&b"["[..], &s.image_name, b"]"].concat();
                    &image[..]
                }
            };
            let mut c = 0;
            while c < text.len() {
                let (mut u, step) = utf8_char(text, c);
                if u == '\t' as u32 || u == 0x2002 {
                    u = ' ' as u32;
                }
                f.chars.push(u);
                f.segs.push(i);
                c += step;
            }
        }
        f
    }
}

impl Flat {
    fn width(&self, a: usize, b: usize) -> i32 {
        self.chars[a..b].iter().map(|&c| char_width(c)).sum()
    }

    /// Lines of at most width columns: [start, end) pairs, broken at spaces
    fn wrap(&self, width: i32) -> Vec<(usize, usize)> {
        let mut lines = Vec::new();
        let n = self.chars.len();
        let space = ' ' as u32;
        let mut start = 0;
        while start < n {
            while start < n && self.chars[start] == space {
                start += 1;
            }
            if start >= n {
                break;
            }
            let (mut i, mut last_space, mut used) = (start, 0, 0);
            while i < n {
                let c = self.chars[i];
                let cw = char_width(c);
                if used + cw > width && i > start {
                    break;
                }
                if c == space {
                    last_space = i;
                }
                used += cw;
                i += 1;
            }
            let end = if i < n && last_space > start { last_space } else { i };
            lines.push((start, end));
            start = end;
        }
        lines
    }
}

fn row_columns(r: &DocRow) -> u32 {
    r.cells.iter().fold(0, |n: u32, c| n.wrapping_add(c.span))
}

impl DocCell {
    fn natural_width(&self) -> i32 {
        self.paras.iter().fold(1, |w, p| {
            let f = p.flatten();
            w.max(f.width(0, f.chars.len()))
        })
    }
}

impl DocTable {
    /// Column widths: the natural width of the cells, capped, then the widest
    /// columns shrunk until the table fits
    fn column_widths(&self, ncols: u32) -> Vec<i32> {
        let mut widths = vec![1; ncols as usize];
        for pass in 0..2 {
            for row in &self.rows {
                let mut col: u32 = 0;
                for cell in &row.cells {
                    if col >= ncols {
                        break;
                    }
                    let span = cell.span.min(ncols - col);
                    if (pass == 0) == (span == 1) {
                        let need = cell.natural_width().min(MAX_CELL_WIDTH * span as i32);
                        let have: i32 =
                            -3 + widths[col as usize..(col + span) as usize].iter().map(|w| w + 3).sum::<i32>();
                        if need > have {
                            widths[(col + span - 1) as usize] += need - have;
                        }
                    }
                    col += span;
                }
            }
        }
        let mut total: i32 = 1 + widths.iter().map(|w| w + 3).sum::<i32>();
        while total > MAX_TABLE_WIDTH {
            let mut widest = 0;
            for c in 1..widths.len() {
                if widths[c] > widths[widest] {
                    widest = c;
                }
            }
            if widths[widest] <= MIN_SHRUNK_WIDTH {
                break;
            }
            widths[widest] -= 1;
            total -= 1;
        }
        widths
    }
}

fn emit_border(doc: &mut DocWriter, widths: &[i32], left: &str, mid: &str, right: &str) {
    let mut line = String::from(left);
    for (c, &w) in widths.iter().enumerate() {
        line.push_str(&"─".repeat((w + 2).max(0) as usize));
        line.push_str(if c + 1 < widths.len() { mid } else { right });
    }
    line.push('\n');
    doc.append_styled(PreviewStyle::Grid, line.as_bytes());
}

/// One line of a cell: a range of a wrapped paragraph
struct CellLine<'a> {
    para: &'a DocParagraph,
    flat: &'a Flat,
    start: usize,
    end: usize,
}

impl Emit<'_, '_> {
    fn emit_cell_line(&mut self, cl: Option<&CellLine>, width: i32, header: bool) {
        let used = cl.map_or(0, |cl| cl.flat.width(cl.start, cl.end));
        let pad = (width - used).max(0);
        let align = cl.map(|cl| cl.para.layout.align);
        let before = match align {
            Some(Align::Center) => pad / 2,
            Some(Align::Right) => pad,
            _ => 0,
        };
        self.doc.append(" ".repeat((before + 1).max(0) as usize).as_bytes());
        if let Some(cl) = cl {
            let segs = &cl.para.segs;
            let mut i = cl.start;
            while i < cl.end {
                let seg = cl.flat.segs[i];
                let mut j = i;
                let mut text = String::new();
                while j < cl.end && cl.flat.segs[j] == seg {
                    text.push(char::from_u32(cl.flat.chars[j]).unwrap_or('\u{FFFD}'));
                    j += 1;
                }
                let start = self.doc.offset();
                self.doc.append(text.as_bytes());
                let s = &segs[seg];
                let end = self.doc.offset();
                self.add_run_spans(start, end, &s.run, true);
                if header && !s.run.bold {
                    self.doc.add_span(start, end, PreviewStyle::Bold);
                }
                i = j;
            }
        }
        self.doc.append(" ".repeat((pad - before + 1).max(0) as usize).as_bytes());
        self.doc.append_styled(PreviewStyle::Grid, "│".as_bytes());
    }

    fn emit_table(&mut self, t: &DocTable) {
        let rows = &t.rows;
        let ncols = rows.iter().map(row_columns).max().unwrap_or(0).min(MAX_COLUMNS);
        if ncols == 0 {
            return;
        }
        let widths = t.column_widths(ncols);
        let table_start = self.doc.offset();
        emit_border(self.doc, &widths, "┌", "┬", "┐");
        for (r, row) in rows.iter().enumerate() {
            // Cells of the row with their width; missing cells are empty
            let mut cells: Vec<(Vec<(&DocParagraph, Flat, Vec<(usize, usize)>)>, i32)> = Vec::new();
            let mut col: u32 = 0;
            let mut height = 1;
            for cell in &row.cells {
                if col >= ncols {
                    break;
                }
                let span = cell.span.min(ncols - col);
                let width: i32 = -3 + widths[col as usize..(col + span) as usize].iter().map(|w| w + 3).sum::<i32>();
                let paras: Vec<_> = cell
                    .paras
                    .iter()
                    .map(|p| {
                        let f = p.flatten();
                        let lines = f.wrap(width);
                        (p, f, lines)
                    })
                    .collect();
                height = height.max(paras.iter().map(|p| p.2.len()).sum::<usize>());
                cells.push((paras, width));
                col += span;
            }
            while col < ncols {
                cells.push((Vec::new(), widths[col as usize]));
                col += 1;
            }
            let lines: Vec<(Vec<CellLine>, i32)> = cells
                .iter()
                .map(|(paras, width)| {
                    let ls = paras
                        .iter()
                        .flat_map(|(p, f, lines)| {
                            lines.iter().map(move |&(start, end)| CellLine { para: p, flat: f, start, end })
                        })
                        .collect();
                    (ls, *width)
                })
                .collect();
            for k in 0..height {
                self.doc.append_styled(PreviewStyle::Grid, "│".as_bytes());
                for (cl, width) in &lines {
                    self.emit_cell_line(cl.get(k), *width, row.header);
                }
                self.doc.append(b"\n");
            }
            if r + 1 < rows.len() {
                emit_border(self.doc, &widths, "├", "┼", "┤");
            }
        }
        emit_border(self.doc, &widths, "└", "┴", "┘");
        let end = self.doc.offset();
        self.doc.add_span(table_start, end, PreviewStyle::Table);
        let layout = PreviewParagraph { align: Align::Left, left: 0, right: 0, indent: 0, above: 0, below: 0 };
        self.doc.add_paragraph_span(table_start, end, &layout);
    }
}

impl DocModel {
    /// The text view of a model
    pub fn preview(&self) -> OwnedDoc {
        let mut out = OwnedDoc::new();
        let mut doc = out.writer();
        let mut e = Emit { doc: &mut doc, default_font: self.default_font.as_deref(), default_size: self.default_size };
        for b in &self.blocks {
            match b {
                DocBlock::Paragraph(p) => e.emit_paragraph(p),
                DocBlock::Table(t) => e.emit_table(t),
                DocBlock::PageBreak => {
                    if e.doc.offset() > 0 {
                        emit_rule(e.doc);
                    }
                }
            }
        }
        drop(doc);
        out
    }
}

/// Header or footer: dimmed
fn append_dimmed(doc: &mut DocWriter, part: &OwnedDoc) {
    let start = doc.offset();
    doc.append_doc(part);
    let end = doc.offset();
    doc.add_span(start, end, PreviewStyle::Dim);
}

fn has_text(doc: Option<&OwnedDoc>) -> bool {
    doc.is_some_and(|d| glib::until_nul(d.text()).iter().any(|&c| !glib::is_space(c)))
}

/// A document of title (and subtitle), header, body, footer and a note,
/// a rule between them
pub fn doc_writer_page(
    title: &[u8],
    subtitle: Option<&[u8]>,
    header: Option<&OwnedDoc>,
    body: Option<&OwnedDoc>,
    footer: Option<&OwnedDoc>,
    note: Option<&[u8]>,
) -> OwnedDoc {
    let mut out = OwnedDoc::new();
    let mut doc = out.writer();
    doc.title(title, subtitle);
    if let Some(h) = header.filter(|h| has_text(Some(h))) {
        append_dimmed(&mut doc, h);
        emit_rule(&mut doc);
    }
    if let Some(b) = body {
        doc.append_doc(b);
    }
    if let Some(f) = footer.filter(|f| has_text(Some(f))) {
        emit_rule(&mut doc);
        append_dimmed(&mut doc, f);
    }
    if let Some(note) = note {
        emit_rule(&mut doc);
        doc.note(note);
    }
    drop(doc);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(s: &str) -> Flat {
        Flat { chars: s.chars().map(|c| c as u32).collect(), segs: vec![0; s.chars().count()] }
    }

    #[test]
    fn wraps_at_spaces() {
        assert_eq!(flat("ab cd ef").wrap(5), vec![(0, 2), (3, 8)]);
        assert_eq!(flat("abcdefgh").wrap(3), vec![(0, 3), (3, 6), (6, 8)]);
        assert!(flat("   ").wrap(3).is_empty());
    }

    #[test]
    fn pixels() {
        assert_eq!(px(12.0, 0, 48), 16);
        assert_eq!(px(-3.0, -10, 48), -4);
        assert_eq!(px(f64::NAN, 0, 48), i32::MIN);
    }

    #[test]
    fn utf8_chars() {
        assert_eq!(utf8_char("é".as_bytes(), 0), (0xE9, 2));
        assert_eq!(utf8_char(b"\xC3", 0), (u32::MAX, 2));
    }
}
