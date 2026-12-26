//! Order and filter of the rows of a table (formats/table_order.rs), as a
//! TableView asks: what a row is sorted by, whether it holds the text
//! filtered on, whether the first row names the columns, how many rows are
//! shown. Used by the CSV, spreadsheet and SQLite previews.

#![forbid(unsafe_code)]

use crate::gettext::ntr;
use crate::glib;
use crate::preview::preview_doc::{cell_is_number, count_text, TableSort, TableView};
use std::cmp::Ordering;

/// Rows shown of a table, fewer when many are on the page: PAGE_ROWS in all,
/// but no table under MIN_ROWS
pub const SHOWN_ROWS: usize = 1000;
const PAGE_ROWS: usize = 10_000;
const MIN_ROWS: usize = 50;

/// Rows shown of each of the tables on a page
pub fn shown_rows(tables: usize) -> usize {
    (PAGE_ROWS / tables.max(1)).clamp(MIN_ROWS, SHOWN_ROWS)
}

/// "12 rows match the filter."
pub fn matches_text(n: u64) -> Vec<u8> {
    glib::printf_s(&ntr("%s row matches the filter.", "%s rows match the filter.", n), &count_text(n))
}

/// What a row is sorted by: numbers first, then texts (in the order of the
/// language), empty cells last whatever the direction
#[derive(Debug)]
pub enum SortKey {
    Number(f64),
    Text(Vec<u8>),
    Empty,
}

impl SortKey {
    fn new(cell: &[u8], separator: u8) -> SortKey {
        if is_blank(cell) {
            return SortKey::Empty;
        }
        match cell_number(cell, separator) {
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
        if descending {
            order.reverse()
        } else {
            order
        }
    }
}

/// The value of a cell that reads as a number ("-1,234.5", "$12", "45 %").
/// A single comma is the decimal mark in a semicolon-separated file, and
/// elsewhere when no group of three digits follows it ("3,14").
pub fn cell_number(cell: &[u8], separator: u8) -> Option<f64> {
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

/// The order and filter of a TableView, ready for the rows of a table
pub struct RowOrder {
    needle: String,
    sort: Option<TableSort>,
    separator: u8,
}

impl RowOrder {
    /// sheet: the index of the table in its file; separator: the one of the
    /// file (cell_number())
    pub fn new(view: &TableView, sheet: u32, separator: u8) -> RowOrder {
        RowOrder { needle: view.filter.trim().to_lowercase(), sort: view.sort(sheet), separator }
    }

    /// What a row is sorted by (value: that of its cell in the column sorted
    /// by, when the file gives it), None when the filter leaves it out
    pub fn key(&self, cells: &[Vec<u8>], value: Option<f64>) -> Option<SortKey> {
        if !self.needle.is_empty() && !cells.iter().any(|c| holds(c, &self.needle)) {
            return None;
        }
        Some(match (self.sort, value) {
            (Some(_), Some(v)) => SortKey::Number(v),
            (Some(s), None) => cells.get(s.column as usize).map_or(SortKey::Empty, |c| SortKey::new(c, self.separator)),
            (None, _) => SortKey::Empty,
        })
    }

    /// Whether a row goes before another one that came first
    fn goes_before(&self, a: &SortKey, b: &SortKey) -> bool {
        self.sort.is_some_and(|s| a.compare(b, s.descending) == Ordering::Less)
    }

    /// Put rows in order, equal ones as they came
    pub fn sort<T>(&self, rows: &mut [(SortKey, T)]) {
        if let Some(s) = self.sort {
            rows.sort_by(|a, b| a.0.compare(&b.0, s.descending));
        }
    }
}

/// The first rows in an order, of any number of rows seen one by one: only
/// about twice as many as it returns are kept
pub struct FirstRows<'a, T> {
    order: &'a RowOrder,
    limit: usize,
    rows: Vec<(SortKey, T)>,
    /// rows has the first ones in order, up to limit
    full: bool,
    /// The rows seen
    pub seen: u64,
}

impl<'a, T> FirstRows<'a, T> {
    pub fn new(order: &'a RowOrder, limit: usize) -> Self {
        FirstRows { order, limit: limit.max(1), rows: Vec::new(), full: false, seen: 0 }
    }

    /// The next row; it is only made when it may be one of the first
    pub fn add(&mut self, key: SortKey, row: impl FnOnce() -> T) {
        self.seen += 1;
        if self.full && !self.order.goes_before(&key, &self.rows[self.limit - 1].0) {
            return;
        }
        self.rows.push((key, row()));
        if self.rows.len() >= 2 * self.limit {
            self.cut();
            self.full = true;
        }
    }

    fn cut(&mut self) {
        self.order.sort(&mut self.rows);
        self.rows.truncate(self.limit);
    }

    pub fn finish(mut self) -> Vec<T> {
        self.cut();
        self.rows.into_iter().map(|(_, row)| row).collect()
    }
}

/// Only spaces and tabs
pub fn is_blank(s: &[u8]) -> bool {
    s.iter().all(|&c| c == b' ' || c == b'\t')
}

/// Whether the first of rows names the columns
pub fn first_row_is_header(rows: &[Vec<Vec<u8>>]) -> bool {
    if rows.len() < 2 {
        return false;
    }
    let first = &rows[0];
    if first.is_empty() || first.iter().any(|c| is_blank(c) || cell_is_number(c)) {
        return false;
    }
    if rows[1..].iter().any(|r| r.iter().any(|c| cell_is_number(c))) {
        return true;
    }
    // Text only: a header when its names are all different
    first.iter().enumerate().all(|(a, x)| first[a + 1..].iter().all(|y| x != y))
}
