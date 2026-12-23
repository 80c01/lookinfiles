//! Order and filter of the rows of a table (formats/table_order.rs), as a
//! TableView asks: what a row is sorted by, whether it holds the text
//! filtered on, whether the first row names the columns. Used by the CSV
//! and spreadsheet previews.

#![forbid(unsafe_code)]

use crate::glib;
use crate::preview::preview_doc::{cell_is_number, TableSort, TableView};
use std::cmp::Ordering;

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
        if descending { order.reverse() } else { order }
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

    /// Put rows in order, equal ones as they came
    pub fn sort<T>(&self, rows: &mut [(SortKey, T)]) {
        if let Some(s) = self.sort {
            rows.sort_by(|a, b| a.0.compare(&b.0, s.descending));
        }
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
