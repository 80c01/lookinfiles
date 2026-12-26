//! Canvas notes (canvas/canvas_doc.rs): a page of text boxes, pictures,
//! shapes and tables placed freely, read from and written to page.xml, with
//! its media files and its Markdown export.

#![forbid(unsafe_code)]

use crate::glib::{self, MarkupFlow, MarkupHandler};
use gtk4::glib::{Error, FileError, MarkupError};
use std::path::Path;

pub const CANVAS_PAGE_FILE: &str = "page.xml";
pub const CANVAS_MEDIA_DIR: &str = "media";
pub const CANVAS_EXT: &str = ".canvas";

/// What a block of a Canvas page holds
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum BlockKind {
    #[default]
    Text,
    Image,
    Shape,
    Table,
}

bitflags::bitflags! {
    /// Styles of a run of text
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct CanvasStyles: u32 {
        const BOLD = 1 << 0;
        const ITALIC = 1 << 1;
        const UNDERLINE = 1 << 2;
        const STRIKE = 1 << 3;
        const CODE = 1 << 4;
        const HEADING = 1 << 5;
        const SUBHEADING = 1 << 6;
        const HIGHLIGHT = 1 << 7;
        const SERIF = 1 << 8;
        const MONO = 1 << 9;
        const SMALL = 1 << 10;
        const LARGE = 1 << 11;
        const MUTED = 1 << 12;
        const ACCENT = 1 << 13;
        const DANGER = 1 << 14;
        const SUCCESS = 1 << 15;
        const WARNING = 1 << 16;
    }
}

/// The form of a drawn shape
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ShapeKind {
    #[default]
    Rect,
    RoundRect,
    Ellipse,
    Diamond,
    Line,
    Arrow,
    Freehand,
}

/// How a shape is filled
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ShapeFill {
    #[default]
    None,
    Solid,
    Sketch,
}

#[path = "canvas_doc_export.rs"]
mod export;

const DEFAULT_TEXT_WIDTH: i32 = 300;
const STARTER_X: i32 = 40;
const STARTER_Y: i32 = 32;
const STARTER_WIDTH: i32 = 480;
/// Width of a new table column
const COL_WIDTH: i32 = 120;

/// Style names of the "s" attribute of <span>, in CanvasStyle bit order
const STYLE_NAMES: [&str; 17] = [
    "b",
    "i",
    "u",
    "s",
    "code",
    "h",
    "h2",
    "mark",
    "serif",
    "mono",
    "sm",
    "lg",
    "c-muted",
    "c-accent",
    "c-danger",
    "c-success",
    "c-warning",
];
impl ShapeKind {
    const ALL: [ShapeKind; 7] = [
        ShapeKind::Rect,
        ShapeKind::RoundRect,
        ShapeKind::Ellipse,
        ShapeKind::Diamond,
        ShapeKind::Line,
        ShapeKind::Arrow,
        ShapeKind::Freehand,
    ];

    /// Its name in page.xml
    fn name(self) -> &'static str {
        match self {
            ShapeKind::Rect => "rect",
            ShapeKind::RoundRect => "round_rect",
            ShapeKind::Ellipse => "ellipse",
            ShapeKind::Diamond => "diamond",
            ShapeKind::Line => "line",
            ShapeKind::Arrow => "arrow",
            ShapeKind::Freehand => "freehand",
        }
    }

    fn from_name(name: &[u8]) -> Option<ShapeKind> {
        ShapeKind::ALL.into_iter().find(|k| k.name().as_bytes() == name)
    }
}

impl ShapeFill {
    /// Its name in page.xml
    fn name(self) -> &'static str {
        match self {
            ShapeFill::None => "none",
            ShapeFill::Solid => "solid",
            ShapeFill::Sketch => "sketch",
        }
    }

    fn from_name(name: &[u8]) -> Option<ShapeFill> {
        [ShapeFill::None, ShapeFill::Solid, ShapeFill::Sketch].into_iter().find(|f| f.name().as_bytes() == name)
    }
}

/// CanvasPoint (canvas_doc.rs)
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CanvasPoint {
    pub x: f64,
    pub y: f64,
}

/// The points as x0, y0, x1, y1...
pub fn canvas_points_xy(pts: &[CanvasPoint]) -> Vec<f64> {
    pts.iter().flat_map(|p| [p.x, p.y]).collect()
}

/// CanvasRun (canvas_doc.rs): [start, end) in characters
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CanvasRun {
    pub start: i32,
    pub end: i32,
    pub styles: CanvasStyles,
}

/// CanvasBlock (canvas_doc.rs): a block of the page; the fields of the
/// other kinds stay empty
#[derive(Clone, Debug, Default)]
pub struct CanvasBlock {
    pub kind: BlockKind,
    pub id: i32,
    pub locked: bool,
    pub group: i32,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub angle: f64,
    /// The text of a text box, the label of a shape ("" when none)
    pub text: String,
    pub runs: Vec<CanvasRun>,
    pub centered: bool,
    pub src: String,
    pub crop_x: f64,
    pub crop_y: f64,
    pub crop_w: f64,
    pub crop_h: f64,
    pub shape_type: ShapeKind,
    pub stroke_color: String,
    pub fill_style: ShapeFill,
    pub stroke_width: i32,
    pub rough: bool,
    pub points: Vec<CanvasPoint>,
    pub start_id: i32,
    pub end_id: i32,
    pub table_rows: i32,
    pub table_cols: i32,
    /// table_rows * table_cols cells, row by row
    pub cells: Vec<String>,
    pub col_widths: Vec<i32>,
}

/// CanvasDoc (canvas_doc.rs): the blocks in drawing order
#[derive(Clone, Debug, Default)]
pub struct CanvasDoc {
    pub blocks: Vec<CanvasBlock>,
}

/// v between lo and hi, even when they cross (where i32::clamp panics)
fn clamp(x: i32, low: i32, high: i32) -> i32 {
    if x > high {
        high
    } else if x < low {
        low
    } else {
        x
    }
}

/// Length of s in characters
fn char_len(s: &str) -> i32 {
    s.chars().count() as i32
}

/// Byte index of character n of s (its length past the end)
fn at_char(s: &str, n: i32) -> usize {
    s.char_indices().nth(n.max(0) as usize).map_or(s.len(), |(i, _)| i)
}

fn escape(s: &str) -> String {
    gtk4::glib::markup_escape_text(s).to_string()
}

// ---- Blocks ----

impl CanvasBlock {
    /// A block of a kind, with that kind's defaults
    pub fn new(kind: BlockKind, x: i32, y: i32, w: i32, h: i32) -> CanvasBlock {
        let mut b = CanvasBlock { kind, x, y, w, h, ..CanvasBlock::default() };
        match kind {
            BlockKind::Image => {
                b.crop_w = 1.0;
                b.crop_h = 1.0;
            }
            BlockKind::Shape => {
                b.stroke_color = "fg".to_string();
                b.stroke_width = 2;
                b.rough = true;
            }
            _ => {}
        }
        b
    }

    /// Index of a cell in cells, None when outside the table
    fn cell_index(&self, row: i32, col: i32) -> Option<usize> {
        if self.kind != BlockKind::Table || row < 0 || row >= self.table_rows || col < 0 || col >= self.table_cols {
            return None;
        }
        let idx = row.wrapping_mul(self.table_cols).wrapping_add(col) as usize;
        (idx < self.cells.len()).then_some(idx)
    }

    /// The text of a cell ("" outside the table)
    pub fn cell(&self, row: i32, col: i32) -> &str {
        self.cell_index(row, col).map_or("", |i| self.cells[i].as_str())
    }

    pub fn set_cell(&mut self, row: i32, col: i32, text: &str) {
        if let Some(i) = self.cell_index(row, col) {
            self.cells[i] = text.to_string();
        }
    }

    /// Width of a column (120 outside the table)
    pub fn col_width(&self, col: i32) -> i32 {
        match usize::try_from(col).ok().and_then(|c| self.col_widths.get(c)) {
            Some(&w) if self.kind == BlockKind::Table => w,
            _ => COL_WIDTH,
        }
    }

    /// Sets a column's width (40 at least); the table's width follows
    pub fn set_col_width(&mut self, col: i32, width: i32) {
        if self.kind != BlockKind::Table || col < 0 || col as usize >= self.col_widths.len() {
            return;
        }
        self.col_widths[col as usize] = width.max(40);
        self.w = self.col_widths.iter().fold(0i32, |t, &x| t.wrapping_add(x));
    }

    pub fn insert_row(&mut self, at_row: i32) {
        if self.kind != BlockKind::Table {
            return;
        }
        let at = ((clamp(at_row, 0, self.table_rows) * self.table_cols) as usize).min(self.cells.len());
        self.cells.splice(at..at, (0..self.table_cols).map(|_| String::new()));
        self.table_rows += 1;
        self.h = self.table_rows * 32;
    }

    pub fn insert_col(&mut self, at_col: i32) {
        if self.kind != BlockKind::Table {
            return;
        }
        let at_col = clamp(at_col, 0, self.table_cols);
        for r in (0..self.table_rows).rev() {
            let at = ((r * self.table_cols + at_col) as usize).min(self.cells.len());
            self.cells.insert(at, String::new());
        }
        self.table_cols += 1;
        let at = (at_col as usize).min(self.col_widths.len());
        self.col_widths.insert(at, COL_WIDTH);
        self.w = self.w.wrapping_add(COL_WIDTH);
    }

    pub fn delete_row(&mut self, row: i32) {
        if self.kind != BlockKind::Table || self.table_rows <= 1 || row < 0 || row >= self.table_rows {
            return;
        }
        let end = ((row + 1) * self.table_cols) as usize;
        let end = end.min(self.cells.len());
        let start = ((row * self.table_cols) as usize).min(end);
        self.cells.drain(start..end);
        self.table_rows -= 1;
        self.h = self.table_rows * 32;
    }

    pub fn delete_col(&mut self, col: i32) {
        if self.kind != BlockKind::Table || self.table_cols <= 1 || col < 0 || col >= self.table_cols {
            return;
        }
        for r in (0..self.table_rows).rev() {
            let i = (r * self.table_cols + col) as usize;
            if i < self.cells.len() {
                self.cells.remove(i);
            }
        }
        let w = if (col as usize) < self.col_widths.len() { self.col_widths.remove(col as usize) } else { 0 };
        self.table_cols -= 1;
        self.w = self.w.wrapping_sub(w).max(40);
    }

    /// Adds styles to the characters [start, end) of a text box, its runs
    /// merged again
    pub fn add_run(&mut self, start: i32, end: i32, styles: CanvasStyles) {
        if self.kind != BlockKind::Text {
            return;
        }
        let len = char_len(&self.text);
        let start = clamp(start, 0, len);
        let end = clamp(end, 0, len);
        if start >= end || styles.is_empty() {
            return;
        }
        // Styles of each character, then runs of equal styles again
        let mut flags = vec![CanvasStyles::empty(); len as usize];
        for r in &self.runs {
            for c in r.start.max(0)..r.end.min(len) {
                flags[c as usize] |= r.styles;
            }
        }
        for f in &mut flags[start as usize..end as usize] {
            *f |= styles;
        }
        let mut out = Vec::new();
        let mut c = 0;
        while c < flags.len() {
            let s = c;
            while c < flags.len() && flags[c] == flags[s] {
                c += 1;
            }
            if !flags[s].is_empty() {
                out.push(CanvasRun { start: s as i32, end: c as i32, styles: flags[s] });
            }
        }
        self.runs = out;
    }
}

impl CanvasDoc {
    pub fn new() -> CanvasDoc {
        CanvasDoc::default()
    }

    /// The id after the highest one in the document
    fn next_id(&self) -> i32 {
        self.blocks.iter().fold(0, |id, b| id.max(b.id)).wrapping_add(1)
    }

    /// Adds a block with a new id; the block back
    pub fn push(&mut self, mut b: CanvasBlock) -> &mut CanvasBlock {
        b.id = self.next_id();
        self.blocks.push(b);
        self.blocks.last_mut().expect("a block was just added")
    }

    pub fn add_text(&mut self, x: i32, y: i32, w: i32, text: &str) -> &mut CanvasBlock {
        let mut b = CanvasBlock::new(BlockKind::Text, x, y, if w > 0 { w } else { DEFAULT_TEXT_WIDTH }, 0);
        b.text = text.to_string();
        self.push(b)
    }

    pub fn add_image(&mut self, x: i32, y: i32, w: i32, h: i32, src: &str) -> &mut CanvasBlock {
        let mut b = CanvasBlock::new(BlockKind::Image, x, y, w, h);
        b.src = src.to_string();
        self.push(b)
    }

    pub fn add_shape(&mut self, x: i32, y: i32, w: i32, h: i32, shape_type: ShapeKind) -> &mut CanvasBlock {
        let mut b = CanvasBlock::new(BlockKind::Shape, x, y, w.max(16), h.max(16));
        b.shape_type = shape_type;
        self.push(b)
    }

    /// A table of empty cells (1 to 50 rows, 1 to 20 columns)
    pub fn add_table(&mut self, x: i32, y: i32, rows: i32, cols: i32) -> &mut CanvasBlock {
        let rows = clamp(rows, 1, 50);
        let cols = clamp(cols, 1, 20);
        let mut b = CanvasBlock::new(BlockKind::Table, x, y, cols * COL_WIDTH, rows * 32);
        b.table_rows = rows;
        b.table_cols = cols;
        b.cells = vec![String::new(); (rows * cols) as usize];
        b.col_widths = vec![COL_WIDTH; cols as usize];
        self.push(b)
    }

    /// Removes block i; false when there is none
    pub fn remove(&mut self, i: usize) -> bool {
        if i < self.blocks.len() {
            self.blocks.remove(i);
            true
        } else {
            false
        }
    }

    /// Moves block i on top of the others
    pub fn raise(&mut self, i: usize) {
        if i < self.blocks.len() {
            let b = self.blocks.remove(i);
            self.blocks.push(b);
        }
    }
}

pub fn canvas_doc_angle(a: f64) -> f64 {
    if !a.is_finite() {
        return 0.0;
    }
    let mut a = a % 360.0;
    if a < 0.0 {
        a += 360.0;
    }
    // Almost straight (or 360 after rounding): straight
    if !(0.05..=359.95).contains(&a) {
        0.0
    } else {
        a
    }
}

// ---- page.xml ----

#[derive(Default)]
struct ParseState {
    doc: CanvasDoc,
    in_canvas: bool,
    not_canvas: bool,
    text_block: Option<usize>,  // <text> being read
    table_block: Option<usize>, // <table> being read
    cell_row: i32,
    cell_col: i32,
    text: String,
    n_chars: i32,
    spans: Vec<CanvasRun>, // open <span>s, end unused
}

type Attrs<'a, 'b> = &'a [(&'b [u8], &'b [u8])];

fn attr<'a>(attrs: Attrs<'_, 'a>, name: &str) -> Option<&'a [u8]> {
    attrs.iter().find(|(n, _)| *n == name.as_bytes()).map(|&(_, v)| v)
}

fn attr_int(attrs: Attrs, name: &str) -> i32 {
    attr(attrs, name).map_or(0, |v| glib::ascii_strtoll(v).0 as i32)
}

fn attr_str(attrs: Attrs, name: &str) -> Option<String> {
    attr(attrs, name).map(|v| String::from_utf8_lossy(v).into_owned())
}

/// g_strsplit(s, sep, -1): no piece for ""
fn split(s: &[u8], sep: u8) -> Vec<&[u8]> {
    if s.is_empty() {
        Vec::new()
    } else {
        s.split(|&c| c == sep).collect()
    }
}

fn strtod(s: &[u8]) -> f64 {
    glib::ascii_strtod(s).0
}

/// count numbers separated by ',' into out; also reads the notes saved with
/// a ',' decimal point (French locale), where "16,3,17,0" is 16.3 and 17.0.
/// false when s holds neither form.
fn parse_numbers(s: &[u8], out: &mut [f64]) -> bool {
    let count = out.len();
    let parts = split(s, b',');
    let n = parts.len();
    if n != count && n != 2 * count {
        return false;
    }
    for (k, o) in out.iter_mut().enumerate() {
        *o = if n == count { strtod(parts[k]) } else { strtod(&[parts[2 * k], b".", parts[2 * k + 1]].concat()) };
    }
    true
}

fn parse_styles(s: Option<&[u8]>) -> CanvasStyles {
    let Some(s) = s.filter(|s| !s.is_empty()) else {
        return CanvasStyles::empty();
    };
    let mut styles = CanvasStyles::empty();
    for word in s.split(|&c| c == b' ' || c == b',') {
        for (style, name) in CanvasStyles::all().iter().zip(STYLE_NAMES) {
            styles.set(style, styles.contains(style) || word == name.as_bytes());
        }
    }
    styles
}

impl ParseState {
    /// The id and the bound ends of the block just read; a missing or
    /// repeated id keeps the new one it was given
    fn read_ids(&mut self, attrs: Attrs) {
        let last = self.doc.blocks.len() - 1;
        let id = attr_int(attrs, "id");
        if id > 0 && !self.doc.blocks.iter().enumerate().any(|(i, o)| i != last && o.id == id) {
            self.doc.blocks[last].id = id;
        }
        let b = &mut self.doc.blocks[last];
        b.locked = attr_int(attrs, "locked") != 0;
        b.group = attr_int(attrs, "group").max(0);
        if b.kind == BlockKind::Shape {
            b.start_id = attr_int(attrs, "start").max(0);
            b.end_id = attr_int(attrs, "end").max(0);
            if let Some(angle) = attr(attrs, "angle") {
                b.angle = canvas_doc_angle(strtod(angle));
            }
        }
    }

    /// The text read so far as the text of block i
    fn set_block_text(&mut self, i: usize) {
        self.doc.blocks[i].text = self.text.clone();
    }

    /// A block element at the top of the page
    fn start_block(&mut self, element: &[u8], attrs: Attrs) {
        let x = attr_int(attrs, "x");
        let y = attr_int(attrs, "y");
        let w = attr_int(attrs, "w");
        let h = attr_int(attrs, "h");
        let before = self.doc.blocks.len();
        let doc = &mut self.doc;
        match element {
            b"text" => {
                let b = doc.add_text(x, y, w, "");
                b.h = h.max(0);
                b.centered = attr(attrs, "align") == Some(b"center");
                self.text_block = Some(before);
                self.text.clear();
                self.n_chars = 0;
            }
            b"image" => {
                if let Some(src) = attr_str(attrs, "src").filter(|s| !s.is_empty()) {
                    let b = doc.add_image(x, y, w, h, &src);
                    if let Some(crop) = attr(attrs, "crop") {
                        let mut v = [0.0; 4];
                        if parse_numbers(crop, &mut v) {
                            [b.crop_x, b.crop_y, b.crop_w, b.crop_h] = v;
                        }
                    }
                }
            }
            b"shape" => {
                let stype = attr(attrs, "type").and_then(ShapeKind::from_name).unwrap_or_default();
                let b = doc.add_shape(x, y, w, h, stype);
                if let Some(stroke) = attr_str(attrs, "stroke") {
                    b.stroke_color = stroke;
                }
                if let Some(fill) = attr(attrs, "fill") {
                    if let Some(fill) = ShapeFill::from_name(fill) {
                        b.fill_style = fill;
                    }
                }
                if let Some(label) = attr_str(attrs, "label").filter(|l| !l.is_empty()) {
                    b.text = label;
                }
                b.stroke_width = attr_int(attrs, "stroke_width").max(1);
                b.rough = attr_int(attrs, "rough") != 0;
                if let Some(pts) = attr(attrs, "points").filter(|p| !p.is_empty()) {
                    for pair in split(pts, b' ') {
                        let mut v = [0.0; 2];
                        if parse_numbers(pair, &mut v) {
                            b.points.push(CanvasPoint { x: v[0], y: v[1] });
                        }
                    }
                }
            }
            b"table" => {
                let rows = attr_int(attrs, "rows").max(1);
                let cols = attr_int(attrs, "cols").max(1);
                let b = doc.add_table(x, y, rows, cols);
                if w > 0 {
                    b.w = w;
                }
                if h > 0 {
                    b.h = h;
                }
                if let Some(cw) = attr(attrs, "col_widths") {
                    for (i, part) in split(cw, b',').into_iter().enumerate().take(cols.max(0) as usize) {
                        let colw = glib::ascii_strtoll(part).0 as i32;
                        if colw > 0 {
                            b.set_col_width(i as i32, colw);
                        }
                    }
                }
                self.table_block = Some(before);
            }
            _ => {}
        }
        if self.doc.blocks.len() > before {
            self.read_ids(attrs);
        }
    }
}

impl MarkupHandler for ParseState {
    fn start(&mut self, element: &[u8], attrs: Attrs) -> MarkupFlow {
        if !self.in_canvas {
            if element != b"canvas" {
                self.not_canvas = true;
                return MarkupFlow::Stop;
            }
            self.in_canvas = true;
        } else if self.table_block.is_some() {
            if element == b"cell" {
                self.cell_row = attr_int(attrs, "row");
                self.cell_col = attr_int(attrs, "col");
                self.text.clear();
            }
        } else if self.text_block.is_some() {
            if element == b"span" {
                self.spans.push(CanvasRun { start: self.n_chars, end: 0, styles: parse_styles(attr(attrs, "s")) });
            }
        } else {
            self.start_block(element, attrs);
        }
        MarkupFlow::Go
    }

    fn end(&mut self, element: &[u8]) -> MarkupFlow {
        if let Some(t) = self.table_block {
            if element == b"cell" {
                let (r, c) = (self.cell_row, self.cell_col);
                self.doc.blocks[t].set_cell(r, c, &self.text);
            } else if element == b"table" {
                self.table_block = None;
            }
            return MarkupFlow::Go;
        }
        let Some(t) = self.text_block else {
            return MarkupFlow::Go;
        };
        if element == b"span" && !self.spans.is_empty() {
            let r = self.spans.pop().expect("an open span");
            // The runs refer to the text read so far
            self.set_block_text(t);
            let n = self.n_chars;
            self.doc.blocks[t].add_run(r.start, n, r.styles);
        } else if element == b"text" {
            self.set_block_text(t);
            self.text_block = None;
            self.spans.clear();
        }
        MarkupFlow::Go
    }

    fn text(&mut self, text: &[u8], _element: &[u8]) -> MarkupFlow {
        if self.text_block.is_none() && self.table_block.is_none() {
            return MarkupFlow::Go;
        }
        let valid = String::from_utf8_lossy(text);
        self.n_chars = self.n_chars.wrapping_add(char_len(&valid));
        self.text.push_str(&valid);
        MarkupFlow::Go
    }
}

impl CanvasDoc {
    /// Reads a page.xml
    pub fn parse(xml: &[u8]) -> Result<CanvasDoc, Error> {
        let mut st = ParseState::default();
        glib::markup_parse(xml, 0, &mut st)?;
        if st.not_canvas {
            return Err(Error::new(MarkupError::InvalidContent, "not a canvas page"));
        }
        if !st.in_canvas {
            return Err(Error::new(MarkupError::Empty, "empty canvas page"));
        }
        Ok(st.doc)
    }

    /// The page.xml of the document
    pub fn to_xml(&self) -> String {
        let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<canvas version=\"1\">\n");
        for b in &self.blocks {
            append_block(&mut out, b);
        }
        out.push_str("</canvas>\n");
        out
    }
}

fn append_styles(out: &mut String, styles: CanvasStyles) {
    let names = CanvasStyles::all().iter().zip(STYLE_NAMES);
    let names: Vec<&str> = names.filter(|(style, _)| styles.contains(*style)).map(|(_, name)| name).collect();
    out.push_str(&names.join(" "));
}

fn append_text_body(out: &mut String, b: &CanvasBlock) {
    let text = b.text.as_str();
    let len = char_len(text);
    let mut pos = 0;
    for r in &b.runs {
        let start = clamp(r.start, pos, len);
        let end = clamp(r.end, start, len);
        if start == end {
            continue;
        }
        out.push_str(&escape(&text[at_char(text, pos)..at_char(text, start)]));
        out.push_str("<span s=\"");
        append_styles(out, r.styles);
        out.push_str("\">");
        out.push_str(&escape(&text[at_char(text, start)..at_char(text, end)]));
        out.push_str("</span>");
        pos = end;
    }
    out.push_str(&escape(&text[at_char(text, pos)..]));
}

/// The id (the bound ends, the lock, the group) of b, written after the tag
/// name of its element
fn ids(b: &CanvasBlock) -> String {
    let mut s = format!(" id=\"{}\"", b.id);
    if b.start_id > 0 {
        s += &format!(" start=\"{}\"", b.start_id);
    }
    if b.end_id > 0 {
        s += &format!(" end=\"{}\"", b.end_id);
    }
    if b.locked {
        s += " locked=\"1\"";
    }
    if b.group > 0 {
        s += &format!(" group=\"{}\"", b.group);
    }
    if b.kind == BlockKind::Shape && canvas_doc_angle(b.angle) != 0.0 {
        s += &format!(" angle=\"{}\"", glib::ascii_formatd("%.1f", canvas_doc_angle(b.angle)));
    }
    s
}

/// A number with a '.' decimal point whatever the locale (printf would
/// write "16,3" in a French locale, read back as two numbers)
fn number(format: &str, v: f64) -> String {
    glib::ascii_formatd(format, v)
}

fn append_block(out: &mut String, b: &CanvasBlock) {
    match b.kind {
        BlockKind::Text => {
            out.push_str("  <text");
            out.push_str(&ids(b));
            out.push_str(&format!(" x=\"{}\" y=\"{}\" w=\"{}\"", b.x, b.y, b.w));
            if b.h > 0 {
                out.push_str(&format!(" h=\"{}\"", b.h));
            }
            if b.centered {
                out.push_str(" align=\"center\"");
            }
            out.push('>');
            append_text_body(out, b);
            out.push_str("</text>\n");
        }
        BlockKind::Image => {
            out.push_str("  <image");
            out.push_str(&ids(b));
            out.push_str(&format!(" x=\"{}\" y=\"{}\" w=\"{}\" h=\"{}\" src=\"", b.x, b.y, b.w, b.h));
            out.push_str(&escape(&b.src));
            out.push('"');
            if b.crop_w > 0.0
                && b.crop_h > 0.0
                && (b.crop_x > 0.001 || b.crop_y > 0.001 || b.crop_w < 0.999 || b.crop_h < 0.999)
            {
                let crop = [b.crop_x, b.crop_y, b.crop_w, b.crop_h].map(|v| number("%.4f", v)).join(",");
                out.push_str(" crop=\"");
                out.push_str(&escape(&crop));
                out.push('"');
            }
            out.push_str("/>\n");
        }
        BlockKind::Shape => {
            let points: Vec<String> =
                b.points.iter().map(|p| format!("{},{}", number("%.1f", p.x), number("%.1f", p.y))).collect();
            out.push_str("  <shape");
            out.push_str(&ids(b));
            out.push_str(" type=\"");
            out.push_str(&escape(b.shape_type.name()));
            out.push_str(&format!("\" x=\"{}\" y=\"{}\" w=\"{}\" h=\"{}\" stroke=\"", b.x, b.y, b.w, b.h));
            out.push_str(&escape(&b.stroke_color));
            out.push_str("\" fill=\"");
            out.push_str(&escape(b.fill_style.name()));
            out.push_str(&format!("\" stroke_width=\"{}\" rough=\"{}\" points=\"", b.stroke_width, b.rough as i32));
            out.push_str(&escape(&points.join(" ")));
            out.push('"');
            if !b.text.is_empty() {
                // The label, its line breaks kept as character references
                out.push_str(" label=\"");
                out.push_str(&escape(&b.text).replace('\n', "&#10;"));
                out.push('"');
            }
            out.push_str("/>\n");
        }
        BlockKind::Table => {
            let cw: Vec<String> = b.col_widths.iter().map(|w| w.to_string()).collect();
            out.push_str("  <table");
            out.push_str(&ids(b));
            out.push_str(&format!(
                " x=\"{}\" y=\"{}\" w=\"{}\" h=\"{}\" rows=\"{}\" cols=\"{}\" col_widths=\"{}\">\n",
                b.x,
                b.y,
                b.w,
                b.h,
                b.table_rows,
                b.table_cols,
                cw.join(",")
            ));
            for r in 0..b.table_rows {
                for c in 0..b.table_cols {
                    out.push_str(&format!("    <cell row=\"{r}\" col=\"{c}\">"));
                    out.push_str(&escape(b.cell(r, c)));
                    out.push_str("</cell>\n");
                }
            }
            out.push_str("  </table>\n");
        }
    }
}

impl CanvasDoc {
    /// The page of the note at dir (an empty page when it has no page.xml)
    pub fn load(dir: &Path) -> Result<CanvasDoc, Error> {
        if !dir.is_dir() {
            return Err(Error::new(FileError::Noent, &format!("no canvas note at {}", dir.display())));
        }
        let path = dir.join(CANVAS_PAGE_FILE);
        if !path.exists() {
            return Ok(CanvasDoc::new());
        }
        let xml = gtk4::glib::file_get_contents(&path)?;
        CanvasDoc::parse(&xml)
    }

    /// Writes page.xml into dir, made if missing
    pub fn save(&self, dir: &Path) -> Result<(), Error> {
        if gtk4::glib::mkdir_with_parents(dir, 0o755) != 0 {
            return Err(Error::new(FileError::Failed, &format!("cannot create {}", dir.display())));
        }
        gtk4::glib::file_set_contents(dir.join(CANVAS_PAGE_FILE), self.to_xml().as_bytes())
    }

    /// The media files of the note at dir no block shows, removed: how many
    pub fn prune_media(&self, dir: &Path) -> u32 {
        let media = dir.join(CANVAS_MEDIA_DIR);
        let mut removed = 0;
        let used: Vec<&str> =
            self.blocks.iter().filter(|b| b.kind == BlockKind::Image).map(|b| b.src.as_str()).collect();
        for name in dir_names(&media) {
            let rel = format!("{CANVAS_MEDIA_DIR}/{}", name.to_string_lossy());
            if !used.contains(&rel.as_str()) {
                let full = media.join(&name);
                if full.is_file() && std::fs::remove_file(&full).is_ok() {
                    removed += 1;
                }
            }
        }
        removed
    }

    /// Makes a note at dir, its title (if any) as a heading
    pub fn create(dir: &Path, title: Option<&str>) -> Result<(), Error> {
        let mut doc = CanvasDoc::new();
        if let Some(title) = title.filter(|t| !t.is_empty()) {
            let b = doc.add_text(STARTER_X, STARTER_Y, STARTER_WIDTH, title);
            let n = char_len(&b.text);
            b.add_run(0, n, CanvasStyles::HEADING);
        }
        doc.save(dir)
    }
}

/// Names in a directory (none if it does not open)
fn dir_names(dir: &Path) -> Vec<std::ffi::OsString> {
    std::fs::read_dir(dir).map(|rd| rd.filter_map(|e| e.ok()).map(|e| e.file_name()).collect()).unwrap_or_default()
}

impl CanvasDoc {
    /// Removes the note at dir: its media, its page, then the directory if
    /// empty; true when it is gone
    pub fn delete(dir: &Path) -> bool {
        let media = dir.join(CANVAS_MEDIA_DIR);
        for name in dir_names(&media) {
            let full = media.join(name);
            if full.is_file() {
                let _ = std::fs::remove_file(&full);
            }
        }
        let _ = std::fs::remove_dir(&media);
        let _ = std::fs::remove_file(dir.join(CANVAS_PAGE_FILE));
        let _ = std::fs::remove_dir(dir);
        !dir.exists()
    }
}

// ---- Media ----

impl CanvasDoc {
    /// A new media path relative to the note at dir ("media/0008.png"), after
    /// the highest number there; ext with or without its dot, "png" when empty
    pub fn new_media_path(dir: &Path, ext: &str) -> String {
        let mut max: u64 = 0;
        for name in dir_names(&dir.join(CANVAS_MEDIA_DIR)) {
            let (n, read) = glib::ascii_strtoull(name.to_string_lossy().as_bytes(), 10);
            if read != 0 && n > max {
                max = n;
            }
        }
        let e = if ext.is_empty() { "png" } else { ext };
        let e = e.strip_prefix('.').unwrap_or(e);
        format!("media/{:04}.{e}", max.wrapping_add(1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers() {
        let mut v = [0.0; 2];
        assert!(parse_numbers(b"16,3,17,0", &mut v));
        assert_eq!(v, [16.3, 17.0]);
        assert!(parse_numbers(b"1.5,2", &mut v));
        assert_eq!(v, [1.5, 2.0]);
        assert!(!parse_numbers(b"", &mut v));
        assert!(!parse_numbers(b"1,2,3", &mut v));
    }

    #[test]
    fn styles_and_angles() {
        assert_eq!(parse_styles(Some(b"b i,code  x")), CanvasStyles::BOLD | CanvasStyles::ITALIC | CanvasStyles::CODE);
        assert_eq!(canvas_doc_angle(-30.0), 330.0);
        assert_eq!(canvas_doc_angle(359.97), 0.0);
        assert_eq!(canvas_doc_angle(f64::NAN), 0.0);
    }
}
