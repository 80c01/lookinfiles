//! CSV / TSV parsing (formats/csv.rs)

#![forbid(unsafe_code)]

use crate::preview::preview_doc::{cell_is_number, TableView};
use crate::gettext::nc;
use crate::glib;
use std::cmp::Ordering;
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
    let first = if max_rows > 0 { Next::Read } else { Next::Count };
    out.n_rows = each_row(text, separator, first, |cells, _, _| {
        out.n_cols = out.n_cols.max(cells.len() as u32);
        out.rows.push(std::mem::take(cells));
        if (out.rows.len() as u32) < max_rows { Next::Read } else { Next::Count }
    });
    out
}

/// What each_row() does with the rows after this one
#[derive(Clone, Copy, PartialEq)]
enum Next {
    /// Read their cells
    Read,
    /// Only count them
    Count,
    Stop,
}

/// Calls row with the cells of each row read and its place in text
/// (start, end: its line break not included); the number of rows met.
/// Blank lines are no rows.
fn each_row(text: &[u8], separator: u8, first: Next, mut row: impl FnMut(&mut Vec<Vec<u8>>, usize, usize) -> Next) -> u32 {
    let mut n_rows = 0;
    let mut cells: Vec<Vec<u8>> = Vec::new();
    let mut cell: Vec<u8> = Vec::new();
    let mut quoted = false;
    let mut keep = first == Next::Read;
    let mut row_has_content = false;
    let len = text.len();
    let mut i = if text.starts_with(b"\xEF\xBB\xBF") { 3 } else { 0 }; // byte order mark
    let mut start = i;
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
            let end = i;
            if c == b'\r' && text.get(i + 1) == Some(&b'\n') {
                i += 1;
            }
            if row_has_content || !cell.is_empty() {
                n_rows += 1;
                if keep {
                    cells.push(std::mem::take(&mut cell));
                    let next = row(&mut cells, start, end);
                    cells.clear();
                    if next == Next::Stop {
                        break;
                    }
                    keep = next == Next::Read;
                }
            }
            start = i + 1;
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
    n_rows
}

/// The rows csv_select() keeps, and how many match the filter
#[derive(Debug)]
pub struct CsvSelection {
    /// Their number in the file (from 1, the header not counted), their cells
    pub rows: Vec<(u32, Vec<Vec<u8>>)>,
    pub matched: u32,
}

/// What a row is sorted by: numbers first, then texts (in the order of the
/// language), empty cells last whatever the direction
enum SortKey {
    Number(f64),
    Text(Vec<u8>),
    Empty,
}

impl SortKey {
    fn new(cell: &[u8], separator: u8) -> SortKey {
        if is_blank(cell) {
            return SortKey::Empty;
        }
        match csv_number(cell, separator) {
            Some(n) => SortKey::Number(n),
            None => SortKey::Text(glib::utf8_collate_key(String::from_utf8_lossy(cell).to_lowercase().as_bytes())),
        }
    }

    fn compare(&self, other: &SortKey, descending: bool) -> Ordering {
        let order = match (self, other) {
            (SortKey::Empty, SortKey::Empty) => return Ordering::Equal,
            (SortKey::Empty, _) => return Ordering::Greater,
            (_, SortKey::Empty) => return Ordering::Less,
            (SortKey::Number(a), SortKey::Number(b)) => a.total_cmp(b),
            (SortKey::Text(a), SortKey::Text(b)) => a.cmp(b),
            (SortKey::Number(_), SortKey::Text(_)) => Ordering::Less,
            (SortKey::Text(_), SortKey::Number(_)) => Ordering::Greater,
        };
        if descending { order.reverse() } else { order }
    }
}

/// The value of a cell that reads as a number ("-1,234.5", "$12", "45 %").
/// A single comma is the decimal mark in a semicolon-separated file, and
/// elsewhere when no group of three digits follows it ("3,14").
pub fn csv_number(cell: &[u8], separator: u8) -> Option<f64> {
    if !cell_is_number(cell) {
        return None;
    }
    let comma = cell.iter().position(|&c| c == b',');
    let decimal = comma.filter(|&i| {
        let after = cell[i + 1..].iter().take_while(|c| c.is_ascii_digit()).count();
        !cell.contains(&b'.') && !cell[i + 1..].contains(&b',') && (separator == b';' || after != 3)
    });
    let digits: String = cell
        .iter()
        .enumerate()
        .filter_map(|(i, &c)| match c {
            b',' if decimal == Some(i) => Some('.'),
            b'0'..=b'9' | b'.' | b'-' | b'+' | b'e' | b'E' => Some(c as char),
            _ => None, // currency, percent, digit groups
        })
        .collect();
    digits.parse().ok()
}

/// Whether text holds needle (lowercase), in any case
fn holds(text: &[u8], needle: &str) -> bool {
    if !text.is_ascii() {
        return String::from_utf8_lossy(text).to_lowercase().contains(needle);
    }
    let n = needle.as_bytes();
    n.is_empty() || (n.is_ascii() && text.windows(n.len()).any(|w| w.eq_ignore_ascii_case(n)))
}

/// The rows of a CSV text (after its header row) whose cells hold the
/// filter of view, in its order, the first max_rows; None when cancelled.
/// The whole text is read, only the sort keys are kept.
pub fn csv_select(text: &[u8], separator: u8, header: bool, view: &TableView, max_rows: u32,
                  cancelled: &dyn Fn() -> bool) -> Option<CsvSelection> {
    const CHECK_ROWS: u32 = 1024;
    let needle = view.filter.trim().to_lowercase();
    let mut found: Vec<(SortKey, u32, usize, usize)> = Vec::new();
    let mut seen = 0u32;
    let mut stopped = false;
    each_row(text, separator, Next::Read, |cells, start, end| {
        seen += 1;
        if seen % CHECK_ROWS == 0 && cancelled() {
            stopped = true;
            return Next::Stop;
        }
        let number = seen - header as u32;
        if number > 0 && (needle.is_empty() || cells.iter().any(|c| holds(c, &needle))) {
            let key = match view.sort {
                Some(s) => cells.get(s.column as usize).map_or(SortKey::Empty, |c| SortKey::new(c, separator)),
                None => SortKey::Empty,
            };
            found.push((key, number, start, end));
        }
        Next::Read
    });
    if stopped || cancelled() {
        return None;
    }
    if let Some(s) = view.sort {
        found.sort_by(|a, b| a.0.compare(&b.0, s.descending)); // stable: equal rows in file order
    }
    let matched = found.len() as u32;
    let rows = found
        .iter()
        .take(max_rows as usize)
        .map(|&(_, number, start, end)| (number, csv_parse(&text[start..end], separator, 1).rows.pop().unwrap_or_default()))
        .collect();
    Some(CsvSelection { rows, matched })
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
