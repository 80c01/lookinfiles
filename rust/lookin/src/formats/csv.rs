//! CSV / TSV parsing (formats/csv.rs)

#![forbid(unsafe_code)]

use crate::preview::preview_doc::cell_is_number;
use crate::gettext::nc;
use crate::glib;
use std::ffi::CStr;

const CANDIDATES: [u8; 4] = [b',', b';', b'\t', b'|'];
const LINES: usize = 20;

/// The separator of a CSV text: by the extension of its name, else the one
/// that splits the first lines evenly
pub fn csv_sniff_separator(text: &[u8], name: Option<&[u8]>) -> u8 {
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

/// The kept rows (cells as bytes, each up to a NUL), the rows counted and
/// the most cells
#[derive(Debug)]
pub struct CsvData {
    pub rows: Vec<Vec<Vec<u8>>>,
    pub n_rows: u32,
    pub n_cols: u32,
}

/// The rows of a CSV text, the first max_rows kept
pub fn csv_parse(text: &[u8], separator: u8, max_rows: u32) -> CsvData {
    let mut out = csv_parse_cells(text, separator, max_rows);
    // The C strings ended at a NUL
    for row in &mut out.rows {
        for cell in row.iter_mut() {
            let n = glib::until_nul(cell).len();
            cell.truncate(n);
        }
    }
    out
}

fn csv_parse_cells(text: &[u8], separator: u8, max_rows: u32) -> CsvData {
    let mut out = CsvData { rows: Vec::new(), n_rows: 0, n_cols: 0 };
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

fn is_blank(s: &[u8]) -> bool {
    s.iter().all(|&c| c == b' ' || c == b'\t')
}

/// Whether the first row names the columns
pub fn csv_has_header(data: &CsvData) -> bool {
    let rows = &data.rows;
    if rows.len() < 2 {
        return false;
    }
    let number = |c: &[u8]| cell_is_number(c);
    let first = &rows[0];
    if first.is_empty() || first.iter().any(|c| is_blank(c) || number(c)) {
        return false;
    }
    if rows[1..].iter().any(|r| r.iter().any(|c| number(c))) {
        return true;
    }
    // Text only: a header when its names are all different
    first.iter().enumerate().all(|(a, x)| first[a + 1..].iter().all(|y| x != y))
}

/// The name of a separator (translated with the context "csv separator")
pub fn csv_separator_name(separator: u8) -> &'static CStr {
    match separator {
        b'\t' => nc("csv separator", c"tab"),
        b';' => nc("csv separator", c"semicolon"),
        b'|' => nc("csv separator", c"pipe"),
        _ => nc("csv separator", c"comma"),
    }
}
