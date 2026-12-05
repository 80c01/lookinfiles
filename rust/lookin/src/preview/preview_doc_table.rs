//! The text tables of preview_doc (see src/preview/preview_doc.h)

use super::{append_bytes, append_styled, preview_doc_add_span, PreviewDoc};
use crate::glib::{self, cstr, Gboolean};
use std::ffi::{c_char, c_int, c_uint};

const STYLE_PLAIN: c_int = 0;
const STYLE_DIM: c_int = 2;
const STYLE_HEADER: c_int = 8;
const STYLE_ROW_ALT: c_int = 9;
const STYLE_GRID: c_int = 10;
const STYLE_NUMBER: c_int = 13;

extern "C" {
    fn g_unichar_iswide(c: u32) -> Gboolean;
    fn g_unichar_iszerowidth(c: u32) -> Gboolean;
    fn g_utf8_get_char_validated(p: *const c_char, max_len: isize) -> u32;
}

/// PreviewTable (opaque to C)
pub struct PreviewTable {
    n_cols: c_uint,
    header: Option<Vec<Vec<u8>>>, // n_cols cells
    rows: Vec<Vec<Vec<u8>>>,      // n_cols cells each
    row_numbers: bool,
    max_cell: c_uint,
    right: Vec<bool>, // n_cols: right-aligned columns
}

#[no_mangle]
pub extern "C" fn preview_table_new(n_cols: c_uint) -> *mut PreviewTable {
    let n_cols = n_cols.max(1);
    Box::into_raw(Box::new(PreviewTable { n_cols, header: None, rows: Vec::new(), row_numbers: false, max_cell: 40, right: vec![false; n_cols as usize] }))
}

/// # Safety
/// `table` is NULL or a table of preview_table_new()
#[no_mangle]
pub unsafe extern "C" fn preview_table_free(table: *mut PreviewTable) {
    if !table.is_null() {
        drop(Box::from_raw(table));
    }
}

/// # Safety
/// `table` is a table
#[no_mangle]
pub unsafe extern "C" fn preview_table_get_n_cols(table: *const PreviewTable) -> c_uint {
    (*table).n_cols
}

/// # Safety
/// `table` is a table
#[no_mangle]
pub unsafe extern "C" fn preview_table_get_n_rows(table: *const PreviewTable) -> c_uint {
    (*table).rows.len() as c_uint
}

/// Copy of a cell on one line: newlines and tabs become spaces, valid UTF-8
unsafe fn clean_cell(cell: *const c_char) -> Vec<u8> {
    if cell.is_null() {
        return Vec::new();
    }
    let mut valid = glib::take(glib::g_utf8_make_valid(cell, -1)).unwrap_or_default();
    for c in valid.iter_mut() {
        if matches!(*c, b'\n' | b'\r' | b'\t') {
            *c = b' ';
        }
    }
    valid
}

unsafe fn copy_cells(t: &PreviewTable, cells: *const *const c_char, n_cells: c_uint) -> Vec<Vec<u8>> {
    (0..t.n_cols).map(|c| clean_cell(if c < n_cells { *cells.add(c as usize) } else { std::ptr::null() })).collect()
}

/// # Safety
/// `table` is a table; `cells` n_cols cells (NULL ones are empty)
#[no_mangle]
pub unsafe extern "C" fn preview_table_set_header(table: *mut PreviewTable, cells: *const *const c_char) {
    let t = &mut *table;
    t.header = Some(copy_cells(t, cells, t.n_cols));
}

/// # Safety
/// `table` is a table; `cells` n_cells cells
#[no_mangle]
pub unsafe extern "C" fn preview_table_add_row(table: *mut PreviewTable, cells: *const *const c_char, n_cells: c_uint) {
    let t = &mut *table;
    let row = copy_cells(t, cells, n_cells);
    t.rows.push(row);
}

/// # Safety
/// `table` is a table
#[no_mangle]
pub unsafe extern "C" fn preview_table_set_row_numbers(table: *mut PreviewTable, row_numbers: Gboolean) {
    (*table).row_numbers = row_numbers != 0;
}

/// # Safety
/// `table` is a table
#[no_mangle]
pub unsafe extern "C" fn preview_table_set_right_aligned(table: *mut PreviewTable, col: c_uint) {
    let t = &mut *table;
    if col < t.n_cols {
        t.right[col as usize] = true;
    }
}

/// # Safety
/// `table` is a table
#[no_mangle]
pub unsafe extern "C" fn preview_table_set_max_cell_width(table: *mut PreviewTable, width: c_uint) {
    (*table).max_cell = width.max(3);
}

/// Columns of a character: wide 2, zero-width 0, else 1
fn char_width(c: u32) -> c_uint {
    // SAFETY: GLib's Unicode tables
    unsafe {
        if g_unichar_iszerowidth(c) != 0 {
            0
        } else if g_unichar_iswide(c) != 0 {
            2
        } else {
            1
        }
    }
}

/// preview_text_width() of bytes (a NUL ends them, as in C)
pub(crate) fn text_width(text: &[u8]) -> c_uint {
    let text = &text[..text.iter().position(|&c| c == 0).unwrap_or(text.len())];
    let c = glib::cstring(text);
    // SAFETY: a C string
    unsafe { preview_text_width(c.as_ptr()) }
}

/// # Safety
/// `text` is NULL or a C string
#[no_mangle]
pub unsafe extern "C" fn preview_text_width(text: *const c_char) -> c_uint {
    let mut width: c_uint = 0;
    if text.is_null() {
        return 0;
    }
    let mut p = text;
    while *p != 0 {
        let c = g_utf8_get_char_validated(p, -1);
        if c == u32::MAX || c == u32::MAX - 1 {
            // An invalid byte is shown as one U+FFFD (g_utf8_make_valid());
            // the skip table would trust its length and could step past the NUL
            width = width.wrapping_add(1);
            p = p.add(1);
            continue;
        }
        p = p.add(utf8_len(*p as u8));
        if g_unichar_iszerowidth(c) != 0 {
            continue;
        }
        width = width.wrapping_add(if g_unichar_iswide(c) != 0 { 2 } else { 1 });
    }
    width
}

/// g_utf8_skip: the length of the sequence a lead byte starts
fn utf8_len(b: u8) -> usize {
    match b {
        0x00..=0xBF => 1,
        0xC0..=0xDF => 2,
        0xE0..=0xEF => 3,
        0xF0..=0xF7 => 4,
        0xF8..=0xFB => 5,
        0xFC..=0xFD => 6,
        _ => 1,
    }
}

/// preview_cell_is_number() of bytes
pub(crate) fn cell_is_number(cell: &[u8]) -> bool {
    let at = |i: usize| cell.get(i).copied().unwrap_or(0);
    let mut p = 0;
    while at(p) == b' ' {
        p += 1;
    }
    if at(p) == b'-' || at(p) == b'+' {
        p += 1;
    }
    // Currency prefix: the C steps strlen("€") = 3 bytes for "£" too
    let rest = cell.get(p..).unwrap_or_default();
    if rest.starts_with(b"$") || rest.starts_with("€".as_bytes()) || rest.starts_with("£".as_bytes()) {
        p += if at(p) == b'$' { 1 } else { 3 };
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

/// # Safety
/// `cell` is a C string
#[no_mangle]
pub unsafe extern "C" fn preview_cell_is_number(cell: *const c_char) -> Gboolean {
    cell_is_number(cstr(cell).unwrap_or_default()) as Gboolean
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

unsafe fn append_spaces(doc: *mut PreviewDoc, mut n: c_uint) {
    const SPACES: &[u8] = b"                                ";
    while n > 0 {
        let k = n.min(SPACES.len() as c_uint);
        append_bytes(doc, &SPACES[..k as usize]);
        n -= k;
    }
}

/// One table line: cells padded to their column width, joined by " │ "
#[allow(clippy::too_many_arguments)]
unsafe fn append_table_line(doc: *mut PreviewDoc, t: &PreviewTable, cells: &[Vec<u8>], number: &[u8], number_width: c_uint, widths: &[c_uint], numeric: &[bool], header: bool) {
    if t.row_numbers {
        let w = text_width(number);
        append_spaces(doc, number_width.wrapping_sub(w));
        append_styled(doc, STYLE_DIM, number);
        append_styled(doc, STYLE_GRID, " │ ".as_bytes());
    }
    let n = t.n_cols as usize;
    for c in 0..n {
        let text = fit_cell(&cells[c], t.max_cell);
        let pad = widths[c].wrapping_sub(text_width(&text));
        let number = !header && numeric[c] && cell_is_number(&cells[c]);
        let right = (number || t.right[c]) && !header;
        if right {
            append_spaces(doc, pad);
        }
        let style = if header {
            STYLE_HEADER
        } else if number {
            STYLE_NUMBER
        } else {
            STYLE_PLAIN
        };
        append_styled(doc, style, &text);
        if !right && c + 1 < n {
            append_spaces(doc, pad);
        }
        if c + 1 < n {
            append_styled(doc, STYLE_GRID, " │ ".as_bytes());
        }
    }
    append_bytes(doc, b"\n");
}

/// # Safety
/// `doc` is a document; `t` a table
#[no_mangle]
pub unsafe extern "C" fn preview_doc_add_table(doc: *mut PreviewDoc, t: *const PreviewTable) {
    let t = &*t;
    (*doc).monospace = 1;
    (*doc).wrap = 0;
    let n = t.n_cols as usize;
    let mut widths = vec![0 as c_uint; n];
    let mut numeric = vec![false; n];
    for c in 0..n {
        let (mut filled, mut numbers) = (0u32, 0u32);
        if let Some(h) = &t.header {
            widths[c] = text_width(&h[c]).min(t.max_cell);
        }
        // Numeric column: every cell is a number, except maybe a title in
        // the first row (spreadsheets without a header row)
        for (r, row) in t.rows.iter().enumerate() {
            let cell = &row[c];
            widths[c] = widths[c].max(text_width(cell).min(t.max_cell));
            if !cell.is_empty() && cell[0] != 0 && (r > 0 || cell_is_number(cell)) {
                filled += 1;
                numbers += cell_is_number(cell) as u32;
            }
        }
        numeric[c] = filled > 0 && numbers == filled;
    }
    let number_width = (t.rows.len() as c_uint).to_string().len() as c_uint;

    if let Some(h) = &t.header {
        append_table_line(doc, t, h, b"", number_width, &widths, &numeric, true);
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
        append_styled(doc, STYLE_GRID, rule.as_bytes());
    }
    for (r, row) in t.rows.iter().enumerate() {
        let start = (*doc).n_chars;
        let number = ((r as c_uint).wrapping_add(1)).to_string();
        append_table_line(doc, t, row, number.as_bytes(), number_width, &widths, &numeric, false);
        if r % 2 == 1 {
            preview_doc_add_span(doc, start, (*doc).n_chars, STYLE_ROW_ALT);
        }
    }
}
