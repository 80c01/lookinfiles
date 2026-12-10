//! Whole-line edits of an editor tab, as VS Code does them (Notepad mode;
//! src/editor/editor_lines.h): the lines of the selection (its last line
//! left out when the selection ends at its start), else the cursor's line.
//! Each is one undo step; the cursor and the selection follow the lines.

use crate::core::app_types::EditorTab;
use crate::editor::line_comment::{line_comment_syntax, line_comment_toggle, LineCommentSyntax};
use crate::glib::{Gboolean, FALSE, TRUE};
use gtk4::ffi as gtk;
use gtk4::ffi::{GtkTextBuffer, GtkTextIter};
use gtk4::glib::ffi as glib;
use std::ffi::{c_char, c_int, CStr};

/// Where the cursor and the other end of the selection are (line, char
/// offset), to put them back after an edit
struct Marks {
    ins_line: c_int,
    ins_off: c_int,
    sel_line: c_int,
    sel_off: c_int,
}

unsafe fn iter() -> GtkTextIter {
    std::mem::zeroed()
}

unsafe fn marks_save(b: *mut GtkTextBuffer) -> Marks {
    let mut it = iter();
    gtk::gtk_text_buffer_get_iter_at_mark(b, &mut it, gtk::gtk_text_buffer_get_insert(b));
    let ins_line = gtk::gtk_text_iter_get_line(&it);
    let ins_off = gtk::gtk_text_iter_get_line_offset(&it);
    gtk::gtk_text_buffer_get_iter_at_mark(b, &mut it, gtk::gtk_text_buffer_get_selection_bound(b));
    Marks { ins_line, ins_off, sel_line: gtk::gtk_text_iter_get_line(&it), sel_off: gtk::gtk_text_iter_get_line_offset(&it) }
}

/// CLAMP() as C: high wins
fn clamp(v: c_int, lo: c_int, hi: c_int) -> c_int {
    if v > hi {
        hi
    } else if v < lo {
        lo
    } else {
        v
    }
}

/// The iter at line and char offset, both clamped
unsafe fn iter_at(b: *mut GtkTextBuffer, it: &mut GtkTextIter, line: c_int, off: c_int) {
    let lines = gtk::gtk_text_buffer_get_line_count(b);
    gtk::gtk_text_buffer_get_iter_at_line(b, it, clamp(line, 0, lines - 1));
    let mut eol = *it;
    if gtk::gtk_text_iter_ends_line(&eol) == 0 {
        gtk::gtk_text_iter_forward_to_line_end(&mut eol);
    }
    gtk::gtk_text_iter_set_line_offset(it, clamp(off, 0, gtk::gtk_text_iter_get_line_offset(&eol)));
}

/// The marks back, dl lines down, columns moved by dcol on the lines whose
/// length changed (dcol_ins, dcol_sel: the change of their own line)
unsafe fn marks_restore(b: *mut GtkTextBuffer, m: &Marks, dl: c_int, dcol_ins: c_int, dcol_sel: c_int) {
    let mut ins = iter();
    let mut sel = iter();
    iter_at(b, &mut ins, m.ins_line + dl, (m.ins_off + dcol_ins).max(0));
    iter_at(b, &mut sel, m.sel_line + dl, (m.sel_off + dcol_sel).max(0));
    gtk::gtk_text_buffer_select_range(b, &ins, &sel);
}

/// The lines the edit takes: first and last (0-based)
unsafe fn line_span(b: *mut GtkTextBuffer) -> (c_int, c_int) {
    let mut s = iter();
    let mut e = iter();
    let sel = gtk::gtk_text_buffer_get_selection_bounds(b, &mut s, &mut e) != 0;
    if !sel {
        gtk::gtk_text_buffer_get_iter_at_mark(b, &mut s, gtk::gtk_text_buffer_get_insert(b));
        e = s;
    }
    let first = gtk::gtk_text_iter_get_line(&s);
    let mut last = gtk::gtk_text_iter_get_line(&e);
    if sel && last > first && gtk::gtk_text_iter_starts_line(&e) != 0 {
        last -= 1;
    }
    (first, last)
}

/// The iters at the start of line first and the end of line last (before
/// its newline)
unsafe fn span_iters(b: *mut GtkTextBuffer, first: c_int, last: c_int, s: &mut GtkTextIter, e: &mut GtkTextIter) {
    gtk::gtk_text_buffer_get_iter_at_line(b, s, first);
    gtk::gtk_text_buffer_get_iter_at_line(b, e, last);
    if gtk::gtk_text_iter_ends_line(e) == 0 {
        gtk::gtk_text_iter_forward_to_line_end(e);
    }
}

unsafe fn line_chars(b: *mut GtkTextBuffer, line: c_int) -> c_int {
    let mut s = iter();
    let mut e = iter();
    span_iters(b, line, line, &mut s, &mut e);
    gtk::gtk_text_iter_get_line_offset(&e)
}

unsafe fn scroll_to_cursor(tab: *mut EditorTab) {
    if !(*tab).view.is_null() {
        gtk::gtk_text_view_scroll_mark_onscreen((*tab).view.cast(), gtk::gtk_text_buffer_get_insert((*tab).buffer));
    }
}

/// Comment the lines, or uncomment them when all are commented
/// (line_comment); FALSE when the file's comments are not known
///
/// # Safety
/// `tab` is NULL or an editor tab.
#[no_mangle]
pub unsafe extern "C" fn editor_lines_toggle_comment(tab: *mut EditorTab) -> Gboolean {
    if tab.is_null() || (*tab).buffer.is_null() {
        return FALSE;
    }
    let mut syntax: LineCommentSyntax = std::mem::zeroed();
    if line_comment_syntax(if (*tab).path.is_null() { (*tab).name } else { (*tab).path }, &mut syntax) == 0 {
        return FALSE;
    }
    let b = (*tab).buffer;
    let (first, last) = line_span(b);
    let m = marks_save(b);
    let ins_before = line_chars(b, m.ins_line);
    let sel_before = line_chars(b, m.sel_line);
    let mut s = iter();
    let mut e = iter();
    span_iters(b, first, last, &mut s, &mut e);
    let text = gtk::gtk_text_buffer_get_text(b, &s, &e, FALSE);
    let out = line_comment_toggle(text, &syntax);
    if CStr::from_ptr(text) != CStr::from_ptr(out) {
        gtk::gtk_text_buffer_begin_user_action(b);
        gtk::gtk_text_buffer_delete(b, &mut s, &mut e);
        gtk::gtk_text_buffer_insert(b, &mut s, out, -1);
        gtk::gtk_text_buffer_end_user_action(b);
        // A cursor at the start of a line stays there; else it follows the text
        let dins = if m.ins_off == 0 { 0 } else { line_chars(b, m.ins_line) - ins_before };
        let dsel = if m.sel_off == 0 { 0 } else { line_chars(b, m.sel_line) - sel_before };
        marks_restore(b, &m, 0, dins, dsel);
    }
    glib::g_free(text.cast());
    glib::g_free(out.cast());
    TRUE
}

/// Move the lines one line up (dir < 0) or down; FALSE at the top / bottom
///
/// # Safety
/// `tab` is NULL or an editor tab.
#[no_mangle]
pub unsafe extern "C" fn editor_lines_move(tab: *mut EditorTab, dir: c_int) -> Gboolean {
    if tab.is_null() || (*tab).buffer.is_null() || dir == 0 {
        return FALSE;
    }
    let b = (*tab).buffer;
    let lines = gtk::gtk_text_buffer_get_line_count(b);
    let (first, last) = line_span(b);
    if (dir < 0 && first == 0) || (dir > 0 && last >= lines - 1) {
        return FALSE;
    }
    let m = marks_save(b);
    // The lines and the one they pass, rotated by one
    let a = if dir < 0 { first - 1 } else { first };
    let z = if dir < 0 { last } else { last + 1 };
    let mut s = iter();
    let mut e = iter();
    span_iters(b, a, z, &mut s, &mut e);
    let text = gtk::gtk_text_buffer_get_text(b, &s, &e, FALSE);
    let bytes = CStr::from_ptr(text).to_bytes();
    let rows: Vec<&[u8]> = bytes.split(|&c| c == b'\n').collect();
    let n = rows.len();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len() + 1);
    if dir < 0 {
        for row in &rows[1..] {
            out.extend_from_slice(row);
            out.push(b'\n');
        }
        out.extend_from_slice(rows[0]);
    } else {
        out.extend_from_slice(rows[n - 1]);
        for row in &rows[..n - 1] {
            out.push(b'\n');
            out.extend_from_slice(row);
        }
    }
    gtk::gtk_text_buffer_begin_user_action(b);
    gtk::gtk_text_buffer_delete(b, &mut s, &mut e);
    gtk::gtk_text_buffer_insert(b, &mut s, out.as_ptr() as *const c_char, out.len() as c_int);
    gtk::gtk_text_buffer_end_user_action(b);
    marks_restore(b, &m, if dir < 0 { -1 } else { 1 }, 0, 0);
    scroll_to_cursor(tab);
    glib::g_free(text.cast());
    TRUE
}

/// Copy the lines above (dir < 0: the cursor stays on the upper copy) or
/// below them (the cursor goes to the lower copy)
///
/// # Safety
/// `tab` is NULL or an editor tab.
#[no_mangle]
pub unsafe extern "C" fn editor_lines_duplicate(tab: *mut EditorTab, dir: c_int) {
    if tab.is_null() || (*tab).buffer.is_null() {
        return;
    }
    let b = (*tab).buffer;
    let (first, last) = line_span(b);
    let m = marks_save(b);
    let mut s = iter();
    let mut e = iter();
    span_iters(b, first, last, &mut s, &mut e);
    let text = gtk::gtk_text_buffer_get_text(b, &s, &e, FALSE);
    let copy = glib::g_strconcat(c"\n".as_ptr(), text, std::ptr::null::<c_char>());
    gtk::gtk_text_buffer_begin_user_action(b);
    gtk::gtk_text_buffer_insert(b, &mut e, copy, -1); // below the lines
    gtk::gtk_text_buffer_end_user_action(b);
    // Up: the cursor stays on the upper copy (the lines themselves)
    marks_restore(b, &m, if dir < 0 { 0 } else { last - first + 1 }, 0, 0);
    scroll_to_cursor(tab);
    glib::g_free(copy.cast());
    glib::g_free(text.cast());
}

/// Delete the lines; the cursor stays in its column on the next line
///
/// # Safety
/// `tab` is NULL or an editor tab.
#[no_mangle]
pub unsafe extern "C" fn editor_lines_delete(tab: *mut EditorTab) {
    if tab.is_null() || (*tab).buffer.is_null() {
        return;
    }
    let b = (*tab).buffer;
    let lines = gtk::gtk_text_buffer_get_line_count(b);
    let (first, last) = line_span(b);
    let m = marks_save(b);
    let mut s = iter();
    let mut e = iter();
    if last + 1 < lines {
        gtk::gtk_text_buffer_get_iter_at_line(b, &mut s, first);
        gtk::gtk_text_buffer_get_iter_at_line(b, &mut e, last + 1);
    } else if first > 0 {
        // the last lines: the newline before them goes
        span_iters(b, first - 1, last, &mut s, &mut e);
        if gtk::gtk_text_iter_ends_line(&s) == 0 {
            gtk::gtk_text_iter_forward_to_line_end(&mut s);
        }
    } else {
        gtk::gtk_text_buffer_get_bounds(b, &mut s, &mut e);
    }
    gtk::gtk_text_buffer_begin_user_action(b);
    gtk::gtk_text_buffer_delete(b, &mut s, &mut e);
    gtk::gtk_text_buffer_end_user_action(b);
    let mut at = iter();
    iter_at(b, &mut at, if last + 1 < lines { first } else { first - 1 }, m.ins_off);
    gtk::gtk_text_buffer_place_cursor(b, &at);
    scroll_to_cursor(tab);
}
