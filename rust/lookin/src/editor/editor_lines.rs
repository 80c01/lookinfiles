//! Whole-line edits of an editor tab, as VS Code does them (Notepad mode;
//! editor/editor_lines.rs): the lines of the selection (its last line
//! left out when the selection ends at its start), else the cursor's line.
//! Each is one undo step; the cursor and the selection follow the lines.

#![forbid(unsafe_code)]

use crate::core::app_types::EditorTab;
use crate::core::app_types::Tab;
use crate::editor::line_comment::{syntax as comment_syntax, toggle_text};
use gtk4::prelude::*;
use gtk4::{TextBuffer, TextIter};
use std::rc::Rc;

/// Where the cursor and the other end of the selection are (line, char
/// offset), to put them back after an edit
struct Marks {
    ins_line: i32,
    ins_off: i32,
    sel_line: i32,
    sel_off: i32,
}

fn marks_save(b: &TextBuffer) -> Marks {
    let ins = b.iter_at_mark(&b.get_insert());
    let sel = b.iter_at_mark(&b.selection_bound());
    Marks { ins_line: ins.line(), ins_off: ins.line_offset(), sel_line: sel.line(), sel_off: sel.line_offset() }
}

/// CLAMP() as C: high wins
fn clamp(v: i32, lo: i32, hi: i32) -> i32 {
    if v > hi {
        hi
    } else if v < lo {
        lo
    } else {
        v
    }
}

/// The start of line (gtk_text_buffer_get_iter_at_line(): the end of the
/// buffer past its last line)
fn line_start(b: &TextBuffer, line: i32) -> TextIter {
    b.iter_at_line(line).unwrap_or_else(|| b.end_iter())
}

/// The iter at line and char offset, both clamped
fn iter_at(b: &TextBuffer, line: i32, off: i32) -> TextIter {
    let mut it = line_start(b, clamp(line, 0, b.line_count() - 1));
    let mut eol = it;
    if !eol.ends_line() {
        eol.forward_to_line_end();
    }
    it.set_line_offset(clamp(off, 0, eol.line_offset()));
    it
}

/// The marks back, dl lines down, columns moved by dcol on the lines whose
/// length changed (dcol_ins, dcol_sel: the change of their own line)
fn marks_restore(b: &TextBuffer, m: &Marks, dl: i32, dcol_ins: i32, dcol_sel: i32) {
    let ins = iter_at(b, m.ins_line + dl, (m.ins_off + dcol_ins).max(0));
    let sel = iter_at(b, m.sel_line + dl, (m.sel_off + dcol_sel).max(0));
    b.select_range(&ins, &sel);
}

/// The lines the edit takes: first and last (0-based)
fn line_span(b: &TextBuffer) -> (i32, i32) {
    let (s, e, sel) = match b.selection_bounds() {
        Some((s, e)) => (s, e, true),
        None => {
            let s = b.iter_at_mark(&b.get_insert());
            (s, s, false)
        }
    };
    let first = s.line();
    let mut last = e.line();
    if sel && last > first && e.starts_line() {
        last -= 1;
    }
    (first, last)
}

/// The iters at the start of line first and the end of line last (before
/// its newline)
fn span_iters(b: &TextBuffer, first: i32, last: i32) -> (TextIter, TextIter) {
    let s = line_start(b, first);
    let mut e = line_start(b, last);
    if !e.ends_line() {
        e.forward_to_line_end();
    }
    (s, e)
}

fn line_chars(b: &TextBuffer, line: i32) -> i32 {
    span_iters(b, line, line).1.line_offset()
}

fn scroll_to_cursor(tab: &Tab, b: &TextBuffer) {
    if let Some(view) = tab.view() {
        view.scroll_mark_onscreen(&b.get_insert());
    }
}

impl EditorTab {
    /// Comment the lines, or uncomment them when all are commented
    /// (line_comment); false when the file's comments are not known
    pub fn lines_toggle_comment(self: &Rc<Self>) -> bool {
        let Some(b) = self.buffer() else { return false };
        let Some(syntax) = self.path_or_name().as_deref().and_then(comment_syntax) else { return false };
        let (first, last) = line_span(&b);
        let m = marks_save(&b);
        let ins_before = line_chars(&b, m.ins_line);
        let sel_before = line_chars(&b, m.sel_line);
        let (mut s, mut e) = span_iters(&b, first, last);
        let text = b.text(&s, &e, false);
        let out = toggle_text(text.as_bytes(), &syntax);
        if text.as_bytes() != out.as_slice() {
            b.begin_user_action();
            b.delete(&mut s, &mut e);
            b.insert(&mut s, &String::from_utf8_lossy(&out));
            b.end_user_action();
            // A cursor at the start of a line stays there; else it follows the text
            let dins = if m.ins_off == 0 { 0 } else { line_chars(&b, m.ins_line) - ins_before };
            let dsel = if m.sel_off == 0 { 0 } else { line_chars(&b, m.sel_line) - sel_before };
            marks_restore(&b, &m, 0, dins, dsel);
        }
        true
    }

    /// Move the lines one line up (dir < 0) or down; false at the top / bottom
    pub fn lines_move(self: &Rc<Self>, dir: i32) -> bool {
        if dir == 0 {
            return false;
        }
        let Some(b) = self.buffer() else { return false };
        let lines = b.line_count();
        let (first, last) = line_span(&b);
        if (dir < 0 && first == 0) || (dir > 0 && last >= lines - 1) {
            return false;
        }
        let m = marks_save(&b);
        // The lines and the one they pass, rotated by one
        let a = if dir < 0 { first - 1 } else { first };
        let z = if dir < 0 { last } else { last + 1 };
        let (mut s, mut e) = span_iters(&b, a, z);
        let text = b.text(&s, &e, false);
        let rows: Vec<&str> = text.split('\n').collect();
        let n = rows.len();
        let mut out = String::with_capacity(text.len() + 1);
        if dir < 0 {
            for row in &rows[1..] {
                out.push_str(row);
                out.push('\n');
            }
            out.push_str(rows[0]);
        } else {
            out.push_str(rows[n - 1]);
            for row in &rows[..n - 1] {
                out.push('\n');
                out.push_str(row);
            }
        }
        b.begin_user_action();
        b.delete(&mut s, &mut e);
        b.insert(&mut s, &out);
        b.end_user_action();
        marks_restore(&b, &m, if dir < 0 { -1 } else { 1 }, 0, 0);
        scroll_to_cursor(self, &b);
        true
    }

    /// Copy the lines above (dir < 0: the cursor stays on the upper copy) or
    /// below them (the cursor goes to the lower copy)
    pub fn lines_duplicate(self: &Rc<Self>, dir: i32) {
        let Some(b) = self.buffer() else { return };
        let (first, last) = line_span(&b);
        let m = marks_save(&b);
        let (s, mut e) = span_iters(&b, first, last);
        let copy = format!("\n{}", b.text(&s, &e, false));
        b.begin_user_action();
        b.insert(&mut e, &copy); // below the lines
        b.end_user_action();
        // Up: the cursor stays on the upper copy (the lines themselves)
        marks_restore(&b, &m, if dir < 0 { 0 } else { last - first + 1 }, 0, 0);
        scroll_to_cursor(self, &b);
    }

    /// Delete the lines; the cursor stays in its column on the next line
    pub fn lines_delete(self: &Rc<Self>) {
        let Some(b) = self.buffer() else { return };
        let lines = b.line_count();
        let (first, last) = line_span(&b);
        let m = marks_save(&b);
        let (mut s, mut e) = if last + 1 < lines {
            (line_start(&b, first), line_start(&b, last + 1))
        } else if first > 0 {
            // the last lines: the newline before them goes
            let (mut s, e) = span_iters(&b, first - 1, last);
            if !s.ends_line() {
                s.forward_to_line_end();
            }
            (s, e)
        } else {
            b.bounds()
        };
        b.begin_user_action();
        b.delete(&mut s, &mut e);
        b.end_user_action();
        let at = iter_at(&b, if last + 1 < lines { first } else { first - 1 }, m.ins_off);
        b.place_cursor(&at);
        scroll_to_cursor(self, &b);
    }
}
