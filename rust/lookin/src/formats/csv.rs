//! CSV / TSV parsing (src/formats/csv.h)

use crate::preview::preview_doc::preview_cell_is_number;
use crate::gettext::nc;
use crate::glib::{self, cstr, GPtrArray, Gboolean};
use std::ffi::{c_char, c_uint};

const CANDIDATES: [u8; 4] = [b',', b';', b'\t', b'|'];
const LINES: usize = 20;

pub fn sniff_separator(text: &[u8], name: Option<&[u8]>) -> u8 {
    let dot = name.and_then(|n| n.iter().rposition(|&c| c == b'.').map(|d| &n[d..]));
    if let Some(ext) = dot {
        if ext.eq_ignore_ascii_case(b".tsv") || ext.eq_ignore_ascii_case(b".tab") {
            return b'\t';
        }
        if ext.eq_ignore_ascii_case(b".psv") {
            return b'|';
        }
    }
    // Separator counts per line outside quotes, for the first lines
    let mut counts = [[0u32; LINES]; CANDIDATES.len()];
    let mut n_lines = 0;
    let mut quoted = false;
    for &c in text {
        if n_lines >= LINES {
            break;
        }
        if c == b'"' {
            quoted = !quoted;
        } else if !quoted && c == b'\n' {
            n_lines += 1;
        } else if !quoted {
            if let Some(k) = CANDIDATES.iter().position(|&s| s == c) {
                counts[k][n_lines] += 1;
            }
        }
    }
    if n_lines < LINES && text.last().is_some_and(|&c| c != b'\n') {
        n_lines += 1; // last line without a line break
    }
    let (mut best, mut best_score) = (b',', 0);
    for (k, &cand) in CANDIDATES.iter().enumerate() {
        // Lines with the same non-zero count as the first line
        let first = counts[k][0];
        if first == 0 {
            continue;
        }
        let same = counts[k][..n_lines].iter().filter(|&&n| n == first).count() as u32;
        let score = same * 4 + first.min(3);
        if score > best_score {
            best_score = score;
            best = cand;
        }
    }
    best
}

/// The kept rows (cells as bytes), the rows counted and the most cells
pub struct Parsed {
    pub rows: Vec<Vec<Vec<u8>>>,
    pub n_rows: u32,
    pub n_cols: u32,
}

pub fn parse(text: &[u8], separator: u8, max_rows: u32) -> Parsed {
    let mut out = Parsed { rows: Vec::new(), n_rows: 0, n_cols: 0 };
    let mut cells: Vec<Vec<u8>> = Vec::new();
    let mut cell: Vec<u8> = Vec::new();
    let mut quoted = false;
    let mut keep = max_rows > 0;
    let mut row_has_content = false;
    let len = text.len();
    let mut i = if text.starts_with(b"\xEF\xBB\xBF") { 3 } else { 0 }; // byte order mark
    loop {
        let at_end = i >= len;
        let c = if at_end { b'\n' } else { text[i] };
        if quoted && !at_end {
            if c == b'"' {
                if text.get(i + 1) == Some(&b'"') {
                    if keep {
                        cell.push(b'"');
                    }
                    i += 1;
                } else {
                    quoted = false;
                }
            } else if keep {
                cell.push(c);
            }
            i += 1;
            continue;
        }
        if c == b'"' && !at_end {
            quoted = true;
            row_has_content = true;
        } else if c == separator && !at_end {
            row_has_content = true;
            if keep {
                cells.push(std::mem::take(&mut cell));
            }
            cell.clear();
        } else if c == b'\n' || c == b'\r' {
            if c == b'\r' && text.get(i + 1) == Some(&b'\n') {
                i += 1;
            }
            if row_has_content || !cell.is_empty() {
                if keep {
                    cells.push(std::mem::take(&mut cell));
                    out.n_cols = out.n_cols.max(cells.len() as u32);
                    out.rows.push(std::mem::take(&mut cells));
                    keep = (out.rows.len() as u32) < max_rows;
                }
                out.n_rows += 1;
            }
            cell.clear();
            row_has_content = false;
            if at_end {
                break;
            }
        } else {
            row_has_content = true;
            if keep {
                cell.push(c);
            }
        }
        i += 1;
    }
    out
}

/// CsvData
#[repr(C)]
pub struct CsvData {
    pub rows: *mut GPtrArray, // GStrv per row
    pub n_rows: c_uint,
    pub n_cols: c_uint,
}

/// # Safety
/// `text` is NULL or a C string; `name` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn csv_sniff_separator(text: *const c_char, len: usize, name: *const c_char) -> c_char {
    let text: &[u8] = if text.is_null() || len == 0 { &[] } else { std::slice::from_raw_parts(text.cast(), len) };
    sniff_separator(text, cstr(name)) as c_char
}

/// # Safety
/// `text` holds len bytes.
#[no_mangle]
pub unsafe extern "C" fn csv_parse(text: *const c_char, len: usize, separator: c_char, max_rows: c_uint) -> *mut CsvData {
    let text: &[u8] = if text.is_null() || len == 0 { &[] } else { std::slice::from_raw_parts(text.cast(), len) };
    let p = parse(text, separator as u8, max_rows);
    let rows: Vec<*mut *mut c_char> = p.rows.iter().map(|r| glib::strv(&r.iter().map(Vec::as_slice).collect::<Vec<_>>())).collect();
    let data = glib::g_malloc0(std::mem::size_of::<CsvData>()) as *mut CsvData;
    *data = CsvData { rows: glib::ptr_array_from(&rows, glib::g_strfreev_notify), n_rows: p.n_rows, n_cols: p.n_cols };
    data
}

extern "C" {
    fn g_ptr_array_free(array: *mut GPtrArray, free_segment: Gboolean) -> *mut *mut std::ffi::c_void;
}

/// # Safety
/// `data` is NULL or from csv_parse().
#[no_mangle]
pub unsafe extern "C" fn csv_data_free(data: *mut CsvData) {
    if !data.is_null() {
        g_ptr_array_free((*data).rows, 1);
        glib::g_free(data.cast());
    }
}

fn is_blank(s: &[u8]) -> bool {
    s.iter().all(|&c| c == b' ' || c == b'\t')
}

/// The cells of a GStrv
unsafe fn cells<'a>(row: *mut c_char) -> Vec<&'a [u8]> {
    let row = row as *const *const c_char;
    let mut out = Vec::new();
    while let Some(c) = cstr(*row.add(out.len())) {
        out.push(c);
    }
    out
}

/// # Safety
/// `data` is from csv_parse().
#[no_mangle]
pub unsafe extern "C" fn csv_has_header(data: *const CsvData) -> Gboolean {
    let rows = glib::ptr_array_items::<c_char>((*data).rows);
    if rows.len() < 2 {
        return 0;
    }
    let number = |c: &[u8]| preview_cell_is_number(glib::cstring(c).as_ptr()) != 0;
    let first = cells(rows[0]);
    if first.is_empty() || first.iter().any(|c| is_blank(c) || number(c)) {
        return 0;
    }
    if rows[1..].iter().any(|&r| cells(r).iter().any(|c| number(c))) {
        return 1;
    }
    // Text only: a header when its names are all different
    let distinct = first.iter().enumerate().all(|(a, x)| first[a + 1..].iter().all(|y| x != y));
    distinct as Gboolean
}

#[no_mangle]
pub extern "C" fn csv_separator_name(separator: c_char) -> *const c_char {
    match separator as u8 {
        b'\t' => nc("csv separator", c"tab"),
        b';' => nc("csv separator", c"semicolon"),
        b'|' => nc("csv separator", c"pipe"),
        _ => nc("csv separator", c"comma"),
    }
    .as_ptr()
}
