//! The text tables of preview_doc (part of preview/preview_doc.rs)

#![forbid(unsafe_code)]

use super::{PreviewColumn, PreviewDoc, TableSort};
use crate::glib;
use std::ffi::{c_int, c_uint};

const STYLE_PLAIN: c_int = 0;
const STYLE_DIM: c_int = 2;
const STYLE_HEADER: c_int = 8;
const STYLE_ROW_ALT: c_int = 9;
const STYLE_GRID: c_int = 10;
const STYLE_NUMBER: c_int = 13;

/// A text table: its cells on one line each, valid UTF-8
#[derive(Clone, Debug)]
pub struct PreviewTable {
    n_cols: c_uint,
    header: Option<Vec<Vec<u8>>>, // n_cols cells
    rows: Vec<Vec<Vec<u8>>>,      // n_cols cells each
    row_numbers: bool,
    numbers: Vec<c_uint>, // the number of each row (empty: 1, 2...)
    sortable: bool,       // its columns go in PreviewDoc.columns
    sheet: u32,           // its index in the file
    sort: Option<TableSort>,
    names_row: Option<usize>, // the row that names the columns
    max_cell: c_uint,
    right: Vec<bool>, // n_cols: right-aligned columns
}

/// Copy of a cell on one line: newlines and tabs become spaces, valid
/// UTF-8 (up to a NUL byte)
fn clean_cell(cell: &[u8]) -> Vec<u8> {
    let mut valid = glib::make_valid(glib::until_nul(cell));
    for c in valid.iter_mut() {
        if matches!(*c, b'\n' | b'\r' | b'\t') {
            *c = b' ';
        }
    }
    valid
}

impl PreviewTable {
    pub fn new(n_cols: c_uint) -> Self {
        let n_cols = n_cols.max(1);
        PreviewTable {
            n_cols,
            header: None,
            rows: Vec::new(),
            row_numbers: false,
            numbers: Vec::new(),
            sortable: false,
            sheet: 0,
            sort: None,
            names_row: None,
            max_cell: 40,
            right: vec![false; n_cols as usize],
        }
    }

    pub fn n_cols(&self) -> c_uint {
        self.n_cols
    }

    pub fn n_rows(&self) -> c_uint {
        self.rows.len() as c_uint
    }

    fn copy_cells<S: AsRef<[u8]>>(&self, cells: &[S]) -> Vec<Vec<u8>> {
        (0..self.n_cols as usize).map(|c| cells.get(c).map_or_else(Vec::new, |s| clean_cell(s.as_ref()))).collect()
    }

    /// The header cells (missing ones empty)
    pub fn set_header<S: AsRef<[u8]>>(&mut self, cells: &[S]) {
        self.header = Some(self.copy_cells(cells));
    }

    /// A row (missing cells empty)
    pub fn add_row<S: AsRef<[u8]>>(&mut self, cells: &[S]) {
        let row = self.copy_cells(cells);
        self.rows.push(row);
    }

    /// A row and the number shown before it (every row of the table has one)
    pub fn add_numbered_row<S: AsRef<[u8]>>(&mut self, number: c_uint, cells: &[S]) {
        self.add_row(cells);
        self.numbers.push(number);
    }

    /// Its columns sort (a click on their header), sorted by sort now;
    /// sheet: its index among the tables of the file
    pub fn set_sortable(&mut self, sheet: u32, sort: Option<TableSort>) {
        self.sheet = sheet;
        self.sortable = true;
        self.sort = sort;
    }

    /// Row r (among those added) names the columns: they sort from it too
    pub fn set_names_row(&mut self, r: Option<usize>) {
        self.names_row = r;
    }

    /// The number of row r
    fn number(&self, r: usize) -> c_uint {
        self.numbers.get(r).copied().unwrap_or((r as c_uint).wrapping_add(1))
    }

    /// The arrow before the name of the column sorted by
    fn arrow(&self, c: usize) -> &'static str {
        match self.sort {
            Some(s) if s.column as usize == c => {
                if s.descending {
                    "▼ "
                } else {
                    "▲ "
                }
            }
            _ => "",
        }
    }

    pub fn set_row_numbers(&mut self, row_numbers: bool) {
        self.row_numbers = row_numbers;
    }

    pub fn set_right_aligned(&mut self, col: c_uint) {
        if col < self.n_cols {
            self.right[col as usize] = true;
        }
    }

    pub fn set_max_cell_width(&mut self, width: c_uint) {
        self.max_cell = width.max(3);
    }
}

/// Columns of a character: wide 2, zero-width 0, else 1
fn char_width(c: u32) -> c_uint {
    if glib::unichar_iszerowidth(c) {
        0
    } else if glib::unichar_iswide(c) {
        2
    } else {
        1
    }
}

/// Display columns of text (up to a NUL byte): wide characters 2,
/// zero-width ones 0, each invalid byte 1 (shown as U+FFFD)
pub fn text_width(text: &[u8]) -> c_uint {
    let mut width: c_uint = 0;
    for chunk in glib::until_nul(text).utf8_chunks() {
        for c in chunk.valid().chars() {
            width = width.wrapping_add(char_width(c as u32));
        }
        width = width.wrapping_add(chunk.invalid().len() as c_uint);
    }
    width
}

/// Whether a cell reads as a number ("-1,234.5", "$12", "3e8", "45 %")
pub fn cell_is_number(cell: &[u8]) -> bool {
    let at = |i: usize| cell.get(i).copied().unwrap_or(0);
    let mut p = 0;
    while at(p) == b' ' {
        p += 1;
    }
    if at(p) == b'-' || at(p) == b'+' {
        p += 1;
    }
    // Currency prefix
    let rest = cell.get(p..).unwrap_or_default();
    if let Some(sign) = ["$", "€", "£"].iter().find(|s| rest.starts_with(s.as_bytes())) {
        p += sign.len();
    }
    let mut digits = false;
    while at(p).is_ascii_digit() || matches!(at(p), b',' | b'_' | b' ') {
        digits |= at(p).is_ascii_digit();
        p += 1;
    }
    if at(p) == b'.' {
        p += 1;
        while at(p).is_ascii_digit() {
            digits = true;
            p += 1;
        }
    }
    if !digits {
        return false;
    }
    if at(p) == b'e' || at(p) == b'E' {
        p += 1;
        if at(p) == b'-' || at(p) == b'+' {
            p += 1;
        }
        if !at(p).is_ascii_digit() {
            return false;
        }
        while at(p).is_ascii_digit() {
            p += 1;
        }
    }
    if at(p) == b'%' {
        p += 1;
    }
    while at(p) == b' ' {
        p += 1;
    }
    at(p) == 0
}

/// Cell cut to max display columns, with "…" when cut (the cell is valid UTF-8)
fn fit_cell(cell: &[u8], max: c_uint) -> Vec<u8> {
    if text_width(cell) <= max {
        return cell.to_vec();
    }
    let mut out = Vec::new();
    let mut width: c_uint = 0;
    for ch in String::from_utf8_lossy(cell).chars() {
        let w = char_width(ch as u32);
        if width + w > max.wrapping_sub(1) {
            break;
        }
        let mut buf = [0u8; 4];
        out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
        width += w;
    }
    out.extend_from_slice("…".as_bytes());
    out
}

fn append_spaces(doc: &mut PreviewDoc, mut n: c_uint) {
    const SPACES: &[u8] = b"                                ";
    while n > 0 {
        let k = n.min(SPACES.len() as c_uint);
        doc.append(&SPACES[..k as usize]);
        n -= k;
    }
}

/// What a line of a table is
#[derive(Clone, Copy, PartialEq)]
enum Line {
    Header,
    /// The row that names the columns
    Names,
    Row,
}

/// One table line: cells padded to their column width, joined by " │ "
#[allow(clippy::too_many_arguments)]
fn append_table_line(
    doc: &mut PreviewDoc,
    t: &PreviewTable,
    cells: &[Vec<u8>],
    number: &[u8],
    number_width: c_uint,
    widths: &[c_uint],
    numeric: &[bool],
    line: Line,
) {
    let header = line == Line::Header;
    if t.row_numbers {
        let w = text_width(number);
        append_spaces(doc, number_width.wrapping_sub(w));
        doc.append_styled(STYLE_DIM, number);
        doc.append_styled(STYLE_GRID, " │ ".as_bytes());
    }
    let n = t.n_cols as usize;
    for c in 0..n {
        let start = doc.n_chars;
        let mut text = fit_cell(&cells[c], t.max_cell);
        if header {
            text.splice(0..0, t.arrow(c).bytes());
        }
        let pad = widths[c].wrapping_sub(text_width(&text));
        let number = !header && numeric[c] && cell_is_number(&cells[c]);
        let right = (number || t.right[c]) && !header;
        if right {
            append_spaces(doc, pad);
        }
        let style = if line != Line::Row {
            STYLE_HEADER
        } else if number {
            STYLE_NUMBER
        } else {
            STYLE_PLAIN
        };
        doc.append_styled(style, &text);
        if !right && c + 1 < n {
            append_spaces(doc, pad);
        }
        if header && t.sortable {
            doc.columns.push(PreviewColumn {
                start,
                end: doc.n_chars,
                name: cells[c].clone(),
                label: None,
                sheet: t.sheet,
                column: c as u32,
            });
        }
        if line == Line::Names && t.sortable {
            if let Some(column) = doc.columns.iter_mut().find(|k| k.sheet == t.sheet && k.column == c as u32) {
                column.label = Some((start, doc.n_chars));
                column.name = cells[c].clone();
            }
        }
        if c + 1 < n {
            doc.append_styled(STYLE_GRID, " │ ".as_bytes());
        }
    }
    doc.append(b"\n");
}

impl PreviewDoc {
    /// Adds a table (monospace, not wrapped)
    pub fn add_table(&mut self, t: &PreviewTable) {
        add_table(self, t);
    }
}

fn add_table(doc: &mut PreviewDoc, t: &PreviewTable) {
    doc.monospace = true;
    doc.wrap = false;
    let n = t.n_cols as usize;
    let mut widths = vec![0 as c_uint; n];
    let mut numeric = vec![false; n];
    for c in 0..n {
        let (mut filled, mut numbers) = (0u32, 0u32);
        if let Some(h) = &t.header {
            widths[c] = text_width(&h[c]).min(t.max_cell) + text_width(t.arrow(c).as_bytes());
        }
        // Numeric column: every cell is a number, except maybe a title in
        // the first row (spreadsheets without a header row)
        for (r, row) in t.rows.iter().enumerate() {
            let cell = &row[c];
            widths[c] = widths[c].max(text_width(cell).min(t.max_cell));
            if t.names_row != Some(r) && !cell.is_empty() && cell[0] != 0 && (r > 0 || cell_is_number(cell)) {
                filled += 1;
                numbers += cell_is_number(cell) as u32;
            }
        }
        numeric[c] = filled > 0 && numbers == filled;
    }
    let number_width = (0..t.rows.len()).map(|r| t.number(r)).max().unwrap_or(0).to_string().len() as c_uint;

    if let Some(h) = &t.header {
        append_table_line(doc, t, h, b"", number_width, &widths, &numeric, Line::Header);
        let mut rule = String::new();
        if t.row_numbers {
            for _ in 0..number_width + 1 {
                rule.push('─');
            }
            rule.push_str("┼─");
        }
        for c in 0..n {
            for _ in 0..widths[c] {
                rule.push('─');
            }
            if c + 1 < n {
                rule.push_str("─┼─");
            }
        }
        rule.push('\n');
        doc.append_styled(STYLE_GRID, rule.as_bytes());
    }
    for (r, row) in t.rows.iter().enumerate() {
        let start = doc.n_chars;
        let number = t.number(r).to_string();
        let line = if t.names_row == Some(r) { Line::Names } else { Line::Row };
        append_table_line(doc, t, row, number.as_bytes(), number_width, &widths, &numeric, line);
        if r % 2 == 1 {
            doc.add_span(start, doc.n_chars, STYLE_ROW_ALT);
        }
    }
}
