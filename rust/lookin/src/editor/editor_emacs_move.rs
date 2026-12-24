//! The moves of the Emacs mode: characters, words, lines, sentences,
//! paragraphs, expressions between brackets, pages.
#![forbid(unsafe_code)]

use crate::core::app_types::Tab;
use crate::editor::editor_defs::{tab_buffer, tab_view};
use crate::editor::editor_emacs_base::*;
use crate::glib::FALSE;
use gtk4::prelude::*;
use gtk4::{MovementStep, TextIter};
use std::ffi::c_int;

/// C-n / C-p, C-v / M-v (step: lines or pages, by: how many, negative: up):
/// as the arrows and the page keys go, on the column the first of the moves
/// in a row started from (GtkTextView keeps it), the region extended while
/// the mark is active
pub fn move_step(tab: &Tab, step: MovementStep, by: c_int) {
    let (Some(b), Some(view)) = (tab_buffer(tab), tab_view(tab)) else { return };
    let mark = get(tab, |s| s.emacs_mark.clone().filter(|_| s.emacs_mark_active != FALSE));
    if let Some(mark) = &mark {
        // Only the other end of the selection: moving point would lose the column
        let at = b.iter_at_mark(mark);
        if b.iter_at_mark(&b.selection_bound()) != at {
            b.move_mark(&b.selection_bound(), &at);
        }
    }
    let place = || {
        let p = b.iter_at_mark(&b.get_insert());
        (p.line(), p.offset())
    };
    let was = place();
    view.emit_move_cursor(step, by, mark.is_some());
    // On the last line, GTK goes to its end
    let edge = if by > 0 { b.line_count() - 1 } else { 0 };
    if place() == was || (was.0 == edge && place().0 == edge && view.wrap_mode() == gtk4::WrapMode::None) {
        fail(tab);
    }
}

/// A long move leaves the mark where it started, unless a region is active
pub fn leave_mark(tab: &Tab, from: &TextIter) {
    if get(tab, |s| s.emacs_mark_active == FALSE) {
        set_mark(tab, from);
        emacs_echo(tab, "Mark set");
    }
}

/// Go n times forward, or back when n is negative; how far that is
pub fn moved(it: &TextIter, n: c_int, forward: fn(&mut TextIter), backward: fn(&mut TextIter)) -> TextIter {
    let mut it = *it;
    for _ in 0..n.unsigned_abs() {
        let before = it;
        if n > 0 { forward(&mut it) } else { backward(&mut it) }
        if it == before {
            break; // the end of the text
        }
    }
    it
}

/// Move point in its line (already there is no failure)
pub fn go_in_line(tab: &Tab, to: fn(&mut TextIter)) {
    let Some(b) = tab_buffer(tab) else { return };
    let mut it = b.iter_at_mark(&b.get_insert());
    to(&mut it);
    move_point(tab, &it);
}

/// Move point so
pub fn go(tab: &Tab, n: c_int, forward: fn(&mut TextIter), backward: fn(&mut TextIter)) {
    let Some(b) = tab_buffer(tab) else { return };
    let p = b.iter_at_mark(&b.get_insert());
    let to = moved(&p, n, forward, backward);
    if to == p && n != 0 {
        fail(tab);
    }
    move_point(tab, &to);
}

pub fn char_right(it: &mut TextIter) {
    it.forward_cursor_position();
}

pub fn char_left(it: &mut TextIter) {
    it.backward_cursor_position();
}

pub fn word_right(it: &mut TextIter) {
    it.forward_word_end();
}

pub fn word_left(it: &mut TextIter) {
    it.backward_word_start();
}

pub fn sentence_right(it: &mut TextIter) {
    if !it.forward_sentence_end() {
        it.forward_to_end();
    }
}

pub fn sentence_left(it: &mut TextIter) {
    it.backward_sentence_start();
}

pub fn to_line_end(it: &mut TextIter) {
    if !it.ends_line() {
        it.forward_to_line_end();
    }
}

/// The line of it has only blanks
pub fn line_blank(it: &TextIter) -> bool {
    let mut it = *it;
    it.set_line_offset(0);
    while !it.ends_line() {
        if !it.char().is_whitespace() {
            return false;
        }
        it.forward_char();
    }
    true
}

/// M-}: the empty line after the paragraph, else the end
pub fn paragraph_right(it: &mut TextIter) {
    let mut inside = false;
    loop {
        if line_blank(it) {
            if inside {
                it.set_line_offset(0);
                return;
            }
        } else {
            inside = true;
        }
        if !it.forward_line() {
            it.forward_to_end();
            return;
        }
    }
}

/// M-{: the empty line before the paragraph, else the start
pub fn paragraph_left(it: &mut TextIter) {
    // At the start of a line: from the line before
    let mut inside = !it.starts_line() && !line_blank(it);
    while it.backward_line() || !it.starts_line() {
        if line_blank(it) {
            if inside {
                return;
            }
        } else {
            inside = true;
        }
    }
    it.set_line_offset(0);
}

/// M-m: the first character of the line that is not blank
pub fn to_indentation(it: &mut TextIter) {
    it.set_line_offset(0);
    while !it.ends_line() && it.char().is_whitespace() {
        it.forward_char();
    }
}

fn is_open(c: char) -> bool {
    matches!(c, '(' | '[' | '{')
}

fn is_close(c: char) -> bool {
    matches!(c, ')' | ']' | '}')
}

fn is_symbol(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn before(it: &TextIter) -> char {
    let mut it = *it;
    if it.backward_char() { it.char() } else { '\0' }
}

/// To the quote that ends the string it is in, one step after it (back:
/// before it); false: none on the way
fn skip_string(it: &mut TextIter, forward: bool) -> bool {
    loop {
        let c = if forward { it.char() } else { before(it) };
        if !(if forward { it.forward_char() } else { it.backward_char() }) && c != '"' {
            return false;
        }
        if forward && c == '\\' {
            it.forward_char();
        } else if c == '"' && (forward || before(it) != '\\') {
            return true;
        }
    }
}

/// The end of the brackets around it (back: their start), step out of depth
/// of them. None: they never end
fn skip_brackets(it: &TextIter, forward: bool, mut depth: c_int) -> Option<TextIter> {
    let mut it = *it;
    loop {
        let c = if forward { it.char() } else { before(&it) };
        let moved = if forward { it.forward_char() } else { it.backward_char() };
        if !moved && !(forward && (is_close(c) || c == '"')) {
            return None;
        }
        if c == '"' {
            skip_string(&mut it, forward);
        } else if is_open(c) || is_close(c) {
            depth += if is_open(c) == forward { 1 } else { -1 };
            if depth == 0 {
                return Some(it);
            }
        }
    }
}

/// C-M-f: over the next word, string or brackets; stops before a bracket
/// that closes the ones around
pub fn sexp_right(it: &mut TextIter) {
    let mut to = *it;
    while !to.is_end() && !is_symbol(to.char()) && !is_open(to.char()) && !is_close(to.char()) && to.char() != '"' {
        to.forward_char();
    }
    let c = to.char();
    if is_open(c) {
        let Some(end) = skip_brackets(&to, true, 0) else { return };
        to = end;
    } else if c == '"' {
        to.forward_char();
        if !skip_string(&mut to, true) {
            return;
        }
    } else if is_symbol(c) {
        while is_symbol(to.char()) && to.forward_char() {}
    } else {
        return;
    }
    *it = to;
}

/// C-M-b
pub fn sexp_left(it: &mut TextIter) {
    let mut to = *it;
    let stops = |c: char| c == '\0' || is_symbol(c) || is_open(c) || is_close(c) || c == '"';
    while !stops(before(&to)) {
        to.backward_char();
    }
    let c = before(&to);
    if is_close(c) {
        let Some(start) = skip_brackets(&to, false, 0) else { return };
        to = start;
    } else if c == '"' {
        to.backward_char();
        if !skip_string(&mut to, false) {
            return;
        }
    } else if is_symbol(c) {
        while is_symbol(before(&to)) {
            to.backward_char();
        }
    } else {
        return;
    }
    *it = to;
}

/// C-M-u: the bracket that opens the ones around
pub fn list_up(it: &mut TextIter) {
    if let Some(start) = skip_brackets(it, false, 1) {
        *it = start;
    }
}

/// C-M-d: into the next brackets
pub fn list_down(it: &mut TextIter) {
    let mut to = *it;
    while !to.is_end() {
        let c = to.char();
        to.forward_char();
        if is_open(c) {
            *it = to;
            return;
        }
        if is_close(c) {
            return;
        }
        if c == '"' {
            skip_string(&mut to, true);
        }
    }
}

/// The blanks the line of point starts with, up to point
pub fn line_indent(tab: &Tab) -> String {
    let Some(b) = tab_buffer(tab) else { return String::new() };
    let p = b.iter_at_mark(&b.get_insert());
    let mut start = p;
    start.set_line_offset(0);
    b.text(&start, &p, true).chars().take_while(|c| c.is_whitespace()).collect()
}
