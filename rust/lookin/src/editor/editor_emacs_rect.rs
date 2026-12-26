//! Rectangles and registers of the Emacs mode (the C-x r keys): the columns
//! between the mark and point on each line; texts, rectangles and places
//! kept under a letter, for all the tabs.
#![forbid(unsafe_code)]

use crate::code::code_nav::code_nav_jump;
use crate::core::app_types::{EditorTab, Tab};
use crate::editor::editor_defs::{tab_buffer, tab_path};
use crate::editor::editor_emacs_area::{area, area_in_text, at, rows, width_of};
use crate::editor::editor_emacs_base::*;
use crate::editor::editor_emacs_edit::{keep_point, writable};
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

/// Put text in place of the columns from..to of a line, blanks before it when
/// the line is shorter; the end of it
fn put_at(b: &TextBuffer, line: c_int, (from, to): (c_int, c_int), text: &str) -> TextIter {
    let (mut s, mut e) = (at(b, line, from), at(b, line, to));
    let missing = " ".repeat((from - s.line_offset()) as usize);
    b.delete(&mut s, &mut e);
    b.insert(&mut s, &(missing + text));
    s
}

/// C-x r k / d / c / o / M-w; whether the text changed, be it to the same
fn cut_columns(tab: &Tab, what: Cut) -> Option<bool> {
    let b = if what == Cut::Copy { tab_buffer(tab) } else { writable(tab) }?;
    let area = area(tab)?;
    if matches!(what, Cut::Copy | Cut::Kill) {
        KILLED.with(|k| *k.borrow_mut() = rows(&b, &area));
    }
    let (from, to) = (area.from, area.to);
    let blanks = " ".repeat((to - from) as usize);
    let start = region(tab)?.0.offset();
    let mut changed = false;
    keep_point(&b, || {
        for line in area.first..=area.last {
            let width = width_of(&b, line);
            let new = match what {
                Cut::Delete if width > from => Some((to, "")),
                Cut::Kill if width >= from => Some((to, "")),
                Cut::Clear if width > to => Some((to, blanks.as_str())),
                Cut::Clear if width > from => Some((to, "")), // no blanks at the end of a line
                Cut::Open if width > from => Some((from, blanks.as_str())),
                _ => None,
            };
            if let Some((to, text)) = new.filter(|_| area.to > from) {
                changed = true;
                put_at(&b, line, (from, to), text);
            }
        }
    });
    if what == Cut::Open {
        b.place_cursor(&b.iter_at_offset(start));
    }
    Some(changed)
}

/// The region stays when there was nothing to change
pub fn cut(tab: &Tab, what: Cut) {
    if cut_columns(tab, what).is_some_and(|changed| changed || what == Cut::Copy) {
        emacs_deactivate_mark(tab);
    }
}

/// C-w and M-w on the rectangle of C-x SPC: for C-y too
pub fn cut_shown(tab: &Tab, what: Cut) {
    if cut_columns(tab, what).is_some() {
        emacs_deactivate_mark(tab);
        kill_text(tab, KILLED.with(|k| k.borrow().join("\n")));
    }
}

/// C-y when the last kill is a rectangle: it is put back as one; false: another
pub fn yank_killed(tab: &Tab) -> bool {
    let rows = KILLED.with(|k| k.borrow().clone());
    let last = !rows.is_empty() && last_kill(tab).is_some_and(|t| !t.is_empty() && t == rows.join("\n"));
    if last {
        emacs_deactivate_mark(tab);
        insert_rows(tab, &rows);
    }
    last
}

/// C-x r t: ask what goes in place of the columns
pub fn ask_text(tab: &Tab) {
    emacs_prompt(
        tab,
        "String rectangle: ",
        "",
        Some(Rc::new(|t, text, _| replace_with(t, text.unwrap_or_default()))),
        None,
    );
}

/// C-x r t: text in place of the columns, on every line; point goes after the
/// last
pub fn replace_with(tab: &Tab, text: &str) {
    let Some(b) = writable(tab) else { return };
    let Some(area) = area_in_text(tab, &b) else { return };
    let mut end = None;
    let changed = changes_text(&b, || {
        b.begin_user_action();
        for line in area.first..=area.last {
            end = Some(put_at(&b, line, (area.from, area.to), text).offset());
        }
        b.end_user_action();
    });
    if let Some(end) = end {
        move_point(tab, &b.iter_at_offset(end));
    }
    if changed {
        emacs_deactivate_mark(tab);
    }
}

/// C-x r N: the lines numbered from 1
pub fn number_lines(tab: &Tab) {
    let Some(b) = writable(tab) else { return };
    let Some(area) = area_in_text(tab, &b) else { return };
    let width = (area.last - area.first + 1).to_string().len();
    keep_point(&b, || {
        for (i, line) in (area.first..=area.last).enumerate() {
            put_at(&b, line, (area.from, area.from), &format!("{:>width$} ", i + 1));
        }
    });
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
        // An empty last line takes the rows left
        let line = if line >= b.line_count() && !b.end_iter().starts_line() {
            b.insert(&mut b.end_iter(), "\n");
            line
        } else {
            line.min(b.line_count() - 1)
        };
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
    put(
        c,
        match area(tab).filter(|_| rectangle(tab).is_some()) {
            Some(area) => Register::Rectangle(rows(&b, &area)),
            None => Register::Text(b.text(&s, &e, true).to_string()),
        },
    );
    emacs_deactivate_mark(tab);
}

pub fn rectangle_to_register(tab: &Tab, c: char, _n: c_int) {
    let Some(b) = tab_buffer(tab) else { return };
    let Some(area) = area_in_text(tab, &b) else { return };
    put(c, Register::Rectangle(rows(&b, &area)));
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
