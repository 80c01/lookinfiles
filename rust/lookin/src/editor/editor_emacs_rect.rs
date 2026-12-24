//! Rectangles and registers of the Emacs mode (the C-x r keys): the columns
//! between the mark and point on each line; texts, rectangles and places
//! kept under a letter, for all the tabs.
#![forbid(unsafe_code)]

use crate::code::code_nav::code_nav_jump;
use crate::core::app_types::{EditorTab, Tab};
use crate::editor::editor_defs::{tab_buffer, tab_path};
use crate::editor::editor_emacs_base::*;
use crate::editor::editor_emacs_edit::writable;
use crate::editor::editor_emacs_kill::{kill_text, last_kill, region};
use gtk4::prelude::*;
use gtk4::{TextBuffer, TextIter, TextMark};
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_int;
use std::rc::{Rc, Weak};

enum Register {
    Text(String),
    Rectangle(Vec<String>),
    Place { tab: Weak<EditorTab>, mark: TextMark, path: Option<Vec<u8>>, line: c_int },
}

thread_local! {
    static KILLED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static REGISTERS: RefCell<HashMap<char, Rc<Register>>> = RefCell::default();
}

/// What to do with the columns
#[derive(Clone, Copy, PartialEq)]
pub enum Cut {
    Copy,
    Delete,
    Kill,
    Clear, // blanks instead
    Open,  // blanks before
}

/// Lines first..=last, columns from..to
struct Area {
    first: c_int,
    last: c_int,
    from: c_int,
    to: c_int,
}

fn area(tab: &Tab) -> Option<Area> {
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

/// The columns of each line, and new text in their place when there is some
fn change(b: &TextBuffer, area: &Area, new: impl Fn(&str, c_int) -> Option<String>) -> Vec<String> {
    let mut rows = Vec::new();
    b.begin_user_action();
    for line in area.first..=area.last {
        let (mut s, mut e) = (at(b, line, area.from), at(b, line, area.to));
        let old = b.text(&s, &e, true).to_string();
        if let Some(new) = new(&old, area.from - s.line_offset()).filter(|n| *n != old) {
            b.delete(&mut s, &mut e);
            b.insert(&mut s, &new);
        }
        rows.push(old);
    }
    b.end_user_action();
    rows
}

/// C-x r k / d / c / o / M-w
pub fn cut(tab: &Tab, what: Cut) {
    let b = if what == Cut::Copy { tab_buffer(tab) } else { writable(tab) };
    let (Some(b), Some(area)) = (b, area(tab)) else { return };
    let width = (area.to - area.from) as usize;
    let rows = change(&b, &area, |old, _| match what {
        Cut::Copy => None,
        Cut::Delete | Cut::Kill => Some(String::new()),
        Cut::Clear => Some(" ".repeat(old.chars().count())),
        Cut::Open if old.is_empty() => None, // a line that ends before
        Cut::Open => Some(" ".repeat(width) + old),
    });
    let shown = rectangle(tab).is_some();
    emacs_deactivate_mark(tab);
    if matches!(what, Cut::Copy | Cut::Kill) {
        let rows = padded(rows, width);
        if shown {
            kill_text(tab, rows.join("\n")); // C-w, M-w: for C-y too
        }
        KILLED.with(|k| *k.borrow_mut() = rows);
    }
}

/// C-y when the last kill is a rectangle: it is put back as one; false: another
pub fn yank_killed(tab: &Tab) -> bool {
    let rows = KILLED.with(|k| k.borrow().clone());
    let last = !rows.is_empty() && last_kill(tab).is_some_and(|t| t == rows.join("\n"));
    if last {
        emacs_deactivate_mark(tab);
        insert_rows(tab, &rows);
    }
    last
}

/// C-x r t: ask what goes in place of the columns
pub fn ask_text(tab: &Tab) {
    emacs_prompt(tab, "String rectangle: ", "", Some(Rc::new(|t, text, _| replace_with(t, text.unwrap_or_default()))), None);
}

fn padded(rows: Vec<String>, width: usize) -> Vec<String> {
    rows.into_iter().map(|r| format!("{r:<width$}")).collect()
}

/// C-x r t: text in place of the columns, on every line
pub fn replace_with(tab: &Tab, text: &str) {
    let (Some(b), Some(area)) = (writable(tab), area(tab)) else { return };
    change(&b, &area, |_, missing| Some(" ".repeat(missing as usize) + text));
    emacs_deactivate_mark(tab);
}

/// C-x r N: the lines numbered from 1
pub fn number_lines(tab: &Tab) {
    let (Some(b), Some(area)) = (writable(tab), area(tab)) else { return };
    let width = (area.last - area.first + 1).to_string().len();
    let next = std::cell::Cell::new(1);
    let area = Area { to: area.from, ..area };
    change(&b, &area, |_, missing| Some(format!("{}{:>width$} ", " ".repeat(missing as usize), next.replace(next.get() + 1))));
    emacs_deactivate_mark(tab);
}

/// The rows at point, one on each line below; the mark before them, point
/// after
fn insert_rows(tab: &Tab, rows: &[String]) {
    let Some(b) = writable(tab) else { return };
    if rows.is_empty() {
        return emacs_echo(tab, "No rectangle was killed");
    }
    let p = b.iter_at_mark(&b.get_insert());
    set_mark(tab, &p);
    let (first, column) = (p.line(), p.line_offset());
    b.begin_user_action();
    let mut after = p;
    for (i, row) in rows.iter().enumerate() {
        let line = first + i as c_int;
        if line >= b.line_count() {
            b.insert(&mut b.end_iter(), "\n");
        }
        after = at(&b, line, column);
        let missing = " ".repeat((column - after.line_offset()) as usize);
        b.insert(&mut after, &(missing + row));
    }
    b.end_user_action();
    b.place_cursor(&after);
}

/// C-x r y
pub fn yank_rectangle(tab: &Tab) {
    insert_rows(tab, &KILLED.with(|k| k.borrow().clone()));
}

fn put(c: char, r: Register) {
    REGISTERS.with(|m| m.borrow_mut().insert(c, Rc::new(r)));
}

fn register(tab: &Tab, c: char) -> Option<Rc<Register>> {
    let found = REGISTERS.with(|m| m.borrow().get(&c).cloned());
    if found.is_none() {
        emacs_echo(tab, &format!("Register {c} is empty"));
    }
    found
}

/// C-x r s x: the region in register x; C-x r r x: its rectangle
pub fn copy_to_register(tab: &Tab, c: char, _n: c_int) {
    let (Some(b), Some((s, e))) = (tab_buffer(tab), region(tab)) else {
        return emacs_echo(tab, "The mark is not set now, so there is no region");
    };
    put(c, Register::Text(b.text(&s, &e, true).to_string()));
    emacs_deactivate_mark(tab);
}

pub fn rectangle_to_register(tab: &Tab, c: char, _n: c_int) {
    let (Some(b), Some(area)) = (tab_buffer(tab), area(tab)) else { return };
    let rows = change(&b, &area, |_, _| None);
    put(c, Register::Rectangle(padded(rows, (area.to - area.from) as usize)));
    emacs_deactivate_mark(tab);
}

/// C-x r i x
pub fn insert_register(tab: &Tab, c: char, _n: c_int) {
    match register(tab, c).as_deref() {
        Some(Register::Text(text)) => {
            let Some(b) = writable(tab) else { return };
            let mut p = b.iter_at_mark(&b.get_insert());
            set_mark(tab, &p);
            b.begin_user_action();
            b.insert(&mut p, text);
            b.end_user_action();
        }
        Some(Register::Rectangle(rows)) => insert_rows(tab, rows),
        Some(Register::Place { .. }) => emacs_echo(tab, &format!("Register {c} is a place: C-x r j {c} goes there")),
        None => {}
    }
}

/// C-x r SPC x: point in register x; C-x r j x goes back there
pub fn point_to_register(tab: &Tab, c: char, _n: c_int) {
    let Some(b) = tab_buffer(tab) else { return };
    let p = b.iter_at_mark(&b.get_insert());
    let mark = b.create_mark(None, &p, true);
    put(c, Register::Place { tab: Rc::downgrade(tab), mark, path: tab_path(tab), line: p.line() });
}

pub fn jump_to_register(tab: &Tab, c: char, _n: c_int) {
    let Some(register) = register(tab, c) else { return };
    let Register::Place { tab: of, mark, path, line } = &*register else {
        return emacs_echo(tab, &format!("Register {c} is a text: C-x r i {c} inserts it"));
    };
    if of.upgrade().is_some_and(|t| Rc::ptr_eq(&t, tab)) {
        if let Some(b) = tab_buffer(tab).filter(|b| mark.buffer().as_ref() == Some(b)) {
            set_mark(tab, &b.iter_at_mark(&b.get_insert()));
            return move_point(tab, &b.iter_at_mark(mark));
        }
    }
    let line = if mark.is_deleted() { *line } else { mark.buffer().map_or(*line, |b| b.iter_at_mark(mark).line()) };
    match (tab.app.get(), path) {
        (Some(app), Some(path)) => {
            code_nav_jump(app, Some(tab), path, line, 0);
        }
        _ => emacs_echo(tab, "Its buffer is closed"),
    }
}
