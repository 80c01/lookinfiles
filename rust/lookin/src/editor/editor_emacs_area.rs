//! The rectangle of the Emacs mode: the lines and columns between the mark
//! and point, for the commands that work on them.
#![forbid(unsafe_code)]

use crate::core::app_types::Tab;
use crate::editor::editor_defs::tab_buffer;
use crate::editor::editor_emacs_base::*;
use crate::editor::editor_emacs_kill::region;
use gtk4::prelude::*;
use gtk4::{TextBuffer, TextIter};
use std::ffi::c_int;

/// Lines first..=last, columns from..to
pub struct Area {
    pub first: c_int,
    pub last: c_int,
    pub from: c_int,
    pub to: c_int,
}

pub fn area(tab: &Tab) -> Option<Area> {
    let Some((s, e)) = region(tab) else {
        emacs_echo(tab, "The mark is not set now, so there is no region");
        return None;
    };
    let (a, b) = match rectangle(tab) {
        Some(r) => (r.column, r.mark_column), // C-x SPC
        None => (s.line_offset(), e.line_offset()),
    };
    Some(Area { first: s.line(), last: e.line(), from: a.min(b), to: a.max(b) })
}

/// The place at a column of a line, or its end when it is shorter
pub fn at(b: &TextBuffer, line: c_int, column: c_int) -> TextIter {
    let mut it = b.iter_at_line(line).unwrap_or_else(|| b.end_iter());
    while it.line_offset() < column && !it.ends_line() && it.forward_char() {}
    it
}

/// The parts of the lines the rectangle of C-x SPC covers (None: not in it)
pub fn rectangle_rows(tab: &Tab) -> Option<Vec<(TextIter, TextIter)>> {
    rectangle(tab)?;
    let (b, area) = (tab_buffer(tab)?, area(tab)?);
    Some((area.first..=area.last).map(|l| (at(&b, l, area.from), at(&b, l, area.to))).collect())
}

/// The columns of each line
pub fn rows(b: &TextBuffer, area: &Area) -> Vec<String> {
    let row = |line| b.text(&at(b, line, area.from), &at(b, line, area.to), true).to_string();
    let width = (area.to - area.from) as usize;
    (area.first..=area.last).map(|line| format!("{:<width$}", row(line))).collect()
}

pub fn width_of(b: &TextBuffer, line: c_int) -> c_int {
    at(b, line, COLUMN_MAX).line_offset()
}

/// Where point and the mark are
pub fn places(tab: &Tab) -> (c_int, c_int) {
    let Some(b) = tab_buffer(tab) else { return (0, 0) };
    let mark = get(tab, |s| s.emacs_mark.clone());
    (b.iter_at_mark(&b.get_insert()).offset(), mark.map_or(-1, |m| b.iter_at_mark(&m).offset()))
}

/// The area of the commands that go by where the corners are in the text: the
/// first line's left one, the last line's right one. Only point and the mark
/// may be past the end of their line
pub fn area_in_text(tab: &Tab, b: &TextBuffer) -> Option<Area> {
    let a = area(tab)?;
    let Some(r) = rectangle(tab) else { return Some(a) };
    let (point, mark) = places(tab);
    let (s, e) = (at(b, a.first, a.from), at(b, a.last, a.to));
    let from = match s.offset() {
        o if o == point => r.column,
        o if o == mark => r.mark_column,
        _ => s.line_offset(),
    };
    let to = match e.offset() {
        o if o == mark && (s.offset() == point || o != point) => r.mark_column,
        o if o == point && s.offset() != point => r.column,
        _ => e.line_offset(),
    };
    Some(Area { from: from.min(to), to: from.max(to), ..a })
}
