//! The editing commands of the Emacs mode: transposing, joining and opening
//! lines, blanks, filling, case and indentation of the region, what M-x
//! does to lines.
#![forbid(unsafe_code)]

use crate::core::app_types::Tab;
use crate::core::vfs::vfs_file_contents;
use crate::editor::editor_defs::{tab_buffer, tab_view};
use crate::editor::editor_emacs_area::rectangle_rows;
use crate::editor::editor_emacs_base::*;
use crate::editor::editor_emacs_kill::{kill, region};
use crate::editor::editor_emacs_move::{
    before, char_left, char_right, is_close, is_open, line_blank, moved, to_line_end, word_left, word_right,
};
use crate::editor::editor_lines::editor_lines_toggle_comment;
use crate::editor::editor_modes::{CASE_CAPITALIZE, CASE_UPPER};
use crate::editor::editor_save::editor_named_path;
use crate::editor::text_fill::{fill, follow, is_break, is_item};
use crate::glib::FALSE;
use gtk4::prelude::*;
use gtk4::{TextBuffer, TextIter};
use std::cell::Cell;
use std::ffi::c_int;

/// C-x i reads no larger file
const INSERT_MAX: u64 = 64 << 20;

/// The column M-q fills to (C-x f)
struct FillColumn(Cell<c_int>);

impl Default for FillColumn {
    fn default() -> Self {
        Self(Cell::new(72))
    }
}

fn point(b: &TextBuffer) -> TextIter {
    b.iter_at_mark(&b.get_insert())
}

/// The buffer of tab when it can be changed (else said)
pub fn writable(tab: &Tab) -> Option<TextBuffer> {
    if tab_view(tab).is_some_and(|v| v.is_editable()) {
        return tab_buffer(tab);
    }
    emacs_echo(tab, "Text is read-only");
    None
}

/// Put text in place of start..end as one undo step; the end of it
fn replace(b: &TextBuffer, start: &TextIter, end: &TextIter, text: &str) -> TextIter {
    let (mut s, mut e) = (*start, *end);
    b.begin_user_action();
    b.delete(&mut s, &mut e);
    b.insert(&mut s, text);
    b.end_user_action();
    s
}

fn scroll(tab: &Tab, b: &TextBuffer) {
    if let Some(v) = tab_view(tab) {
        v.scroll_mark_onscreen(&b.get_insert());
    }
}

/// Change the text with f as one undo step, point staying where it was: before
/// what is inserted there
pub fn keep_point(b: &TextBuffer, f: impl FnOnce()) {
    let at = b.create_mark(None, &point(b), true);
    b.begin_user_action();
    f();
    if b.iter_at_mark(&at) != point(b) {
        b.place_cursor(&b.iter_at_mark(&at));
    }
    b.end_user_action();
    b.delete_mark(&at);
}

fn no_region(tab: &Tab) {
    emacs_echo(tab, "The mark is not set now, so there is no region");
}

/// C-d: n characters (DEL: negative, before point); a numeric argument kills
/// them
pub fn delete_chars(tab: &Tab, n: c_int, kills: bool) {
    let Some(b) = writable(tab) else { return };
    let p = point(&b);
    let mut to = p;
    for _ in 0..n.unsigned_abs() {
        let from = to;
        if n > 0 {
            char_right(&mut to)
        } else {
            char_left(&mut to)
        }
        if to == from {
            fail(tab);
            return emacs_echo(tab, if n > 0 { "End of buffer" } else { "Beginning of buffer" });
        }
    }
    if kills {
        return kill(tab, &p, &to);
    }
    b.begin_user_action();
    b.delete(&mut p.min(to), &mut p.max(to));
    b.end_user_action();
}

/// A character typed n times (C-u 20 -)
pub fn insert_repeated(tab: &Tab, c: char, n: c_int) {
    let Some(b) = writable(tab) else { return };
    let text = c.to_string().repeat(n.clamp(0, 100_000) as usize);
    b.begin_user_action();
    b.insert(&mut point(&b), &text);
    b.end_user_action();
    scroll(tab, &b);
}

/// C-o: line breaks after point
pub fn open_line(tab: &Tab, n: c_int) {
    let Some(b) = writable(tab) else { return };
    let at = point(&b).offset();
    insert_repeated(tab, '\n', n);
    b.place_cursor(&b.iter_at_offset(at));
}

/// The blanks before it on its line
fn blanks_before(it: &TextIter) -> TextIter {
    let mut s = *it;
    while matches!(before(&s), ' ' | '\t') && s.backward_char() {}
    s
}

/// C-j: n new lines indented as this one, no blanks left where it is cut
pub fn newline_indent(tab: &Tab, n: c_int) {
    let Some(b) = writable(tab) else { return };
    b.begin_user_action();
    for _ in 0..n.max(0) {
        let mut cut = blanks_before(&point(&b));
        b.delete(&mut cut, &mut point(&b));
        let mut start = cut;
        start.set_line_offset(0);
        let line = b.text(&start, &cut, true);
        let text = line.trim_start_matches([' ', '\t']);
        let indent = if text.is_empty() { "" } else { &line[..line.len() - text.len()] };
        b.insert(&mut cut, &format!("\n{indent}"));
        let (mut s, mut e) = (cut, cut);
        while matches!(e.char(), ' ' | '\t') && e.forward_char() {}
        b.delete(&mut s, &mut e);
    }
    b.end_user_action();
    scroll(tab, &b);
}

/// Exchange two texts, the first before the second; point goes after them
fn swap(b: &TextBuffer, first: (TextIter, TextIter), second: (TextIter, TextIter)) {
    let text = |a: &TextIter, z: &TextIter| b.text(a, z, true).to_string();
    let all = [text(&second.0, &second.1), text(&first.1, &second.0), text(&first.0, &first.1)].concat();
    let end = replace(b, &first.0, &second.1, &all);
    b.place_cursor(&end);
}

/// C-t: the characters around point (at the end of a line, the two before)
pub fn transpose_chars(tab: &Tab, n: c_int) {
    let Some(b) = writable(tab) else { return };
    for _ in 0..n.max(0) {
        let mut p = point(&b);
        if p.ends_line() {
            p.backward_char();
        }
        let (mut a, mut z) = (p, p);
        if !a.backward_char() || p.is_end() {
            b.place_cursor(&p);
            fail(tab);
            return emacs_echo(tab, "Beginning of buffer");
        }
        z.forward_char();
        swap(&b, (a, p), (p, z));
    }
}

/// M-t: the word around or before point and the next one
pub fn transpose_words(tab: &Tab, n: c_int) {
    let Some(b) = writable(tab) else { return };
    for _ in 0..n.max(0) {
        let mut s1 = point(&b);
        word_left(&mut s1);
        let mut e1 = s1;
        word_right(&mut e1);
        let mut e2 = e1;
        word_right(&mut e2);
        let mut s2 = e2;
        word_left(&mut s2);
        // No word after: the end of the last one is not the end of a word
        if s2 < e1 || s1 == e1 {
            b.place_cursor(&s2);
            fail(tab);
            return emacs_echo(tab, "Don't have two things to transpose");
        }
        swap(&b, (s1, e1), (s2, e2));
    }
}

/// C-x C-t: this line and the one above; point goes to the next line. A last
/// line gets its line break
pub fn transpose_lines(tab: &Tab, n: c_int) {
    let Some(b) = writable(tab) else { return };
    for _ in 0..n.max(0) {
        let line = point(&b).line().max(1);
        let Some(s) = b.iter_at_line(line - 1) else { return };
        let mut m = s;
        to_line_end(&mut m);
        let first = b.text(&s, &m, true);
        let mut e = m;
        e.forward_line();
        let second = e;
        to_line_end(&mut e);
        let text = format!("{}\n{first}\n", b.text(&second, &e, true));
        e.forward_char(); // its line break
        b.place_cursor(&replace(&b, &s, &e, &text));
    }
}

/// The blanks around point
fn blanks(b: &TextBuffer) -> (TextIter, TextIter) {
    let mut e = point(b);
    while matches!(e.char(), ' ' | '\t') && e.forward_char() {}
    (blanks_before(&point(b)), e)
}

/// M-\
pub fn delete_blanks(tab: &Tab, _n: c_int) {
    let Some(b) = writable(tab) else { return };
    let (s, e) = blanks(&b);
    replace(&b, &s, &e, "");
}

/// M-SPC: n blanks there
pub fn one_space(tab: &Tab, n: c_int) {
    let Some(b) = writable(tab) else { return };
    let (s, e) = blanks(&b);
    let end = replace(&b, &s, &e, &" ".repeat(n.clamp(0, 1000) as usize));
    b.place_cursor(&end);
}

/// M-^: join this line to the one above, with one blank between them (with an
/// argument the next one to it); all the lines of the region
pub fn join_line(tab: &Tab, arg: Option<c_int>) {
    let Some(b) = writable(tab) else { return };
    let mut p = point(&b);
    let mut joins = 1;
    let active = get(tab, |s| s.emacs_mark_active != crate::glib::FALSE);
    if arg.is_some() {
        if !p.forward_line() {
            return;
        }
    } else if let Some((s, e)) = region(tab).filter(|(s, e)| active && s != e) {
        joins = e.line() - s.line();
        p = e;
    }
    emacs_deactivate_mark(tab);
    b.begin_user_action();
    b.place_cursor(&p);
    for _ in 0..joins {
        let mut start = point(&b);
        start.set_line_offset(0);
        let mut above = start;
        if !above.backward_char() {
            b.place_cursor(&start);
            break;
        }
        b.delete(&mut above, &mut start);
        b.place_cursor(&above);
        let (s, e) = blanks(&b);
        let tight = s.starts_line() || e.ends_line() || is_close(e.char()) || is_open(before(&s));
        let at = s.offset();
        replace(&b, &s, &e, if tight { "" } else { " " });
        b.place_cursor(&b.iter_at_offset(at)); // before the blank
    }
    b.end_user_action();
}

/// C-x C-o: of several empty lines around point keep one; of one, none; on
/// a line of text, remove those after it
pub fn delete_blank_lines(tab: &Tab, _n: c_int) {
    let Some(b) = writable(tab) else { return };
    let last = b.line_count() - 1;
    let blank = |l: c_int| b.iter_at_line(l).is_some_and(|it| line_blank(&it));
    let line = point(&b).line();
    let start_of = |l: c_int| if l > last { b.end_iter() } else { b.iter_at_line(l).unwrap_or_else(|| b.end_iter()) };
    let here = blank(line);
    let (mut first, mut end) = (line, line + 1); // the empty lines around, end not one
    while here && first > 0 && blank(first - 1) {
        first -= 1;
    }
    while end <= last && blank(end) {
        end += 1;
    }
    let alone = here && end - first == 1;
    if here {
        b.place_cursor(&start_of(line));
    }
    // This one stays, unless it is alone
    let after = (!alone && end > line + 1).then(|| (start_of(line + 1), start_of(end)));
    let before = here.then(|| (start_of(first), start_of(if alone { line + 1 } else { line })));
    let parts = [after, before].map(|p| p.map(|(s, e)| (s.offset(), e.offset())));
    keep_point(&b, || {
        for (s, e) in parts.into_iter().flatten() {
            b.delete(&mut b.iter_at_offset(s), &mut b.iter_at_offset(e));
        }
        // Nor does an empty line end the text
        let mut p = point(&b);
        let mut rest = p;
        rest.forward_line();
        if p.starts_line() && line_blank(&p) && rest.is_end() && rest.starts_line() {
            b.delete(&mut p, &mut rest);
        }
    });
}

/// M-;: comment or uncomment the lines of the region, else this one
pub fn comment_lines(tab: &Tab, _n: c_int) {
    if writable(tab).is_some() && editor_lines_toggle_comment(tab) == FALSE {
        emacs_echo(tab, "No comment syntax is known for this file");
    }
}

/// The lines the region covers (not the one it only touches at its end),
/// else the line of point: from the start of the first to the end of the
/// last
fn region_lines(tab: &Tab, b: &TextBuffer) -> (TextIter, TextIter) {
    let (mut s, mut e) = b.selection_bounds().or_else(|| region(tab)).unwrap_or((point(b), point(b)));
    s.set_line_offset(0);
    if e.starts_line() && e > s {
        e.backward_char();
    }
    to_line_end(&mut e);
    (s, e)
}

/// M-q
pub fn fill_paragraph(tab: &Tab, _n: c_int) {
    let Some(b) = writable(tab) else { return };
    let line_of = |l: c_int| {
        let s = b.iter_at_line(l).unwrap_or_else(|| b.end_iter());
        let mut e = s;
        to_line_end(&mut e);
        b.text(&s, &e, true).to_string()
    };
    let (s, e) = if b.has_selection() {
        region_lines(tab, &b)
    } else {
        // The paragraph point is in, else the next one
        let last = b.line_count() - 1;
        let mut first = point(&b).line();
        while first < last && is_break(&line_of(first)) {
            first += 1;
        }
        let mut end = first;
        while first > 0 && !is_item(&line_of(first)) && !is_break(&line_of(first - 1)) {
            first -= 1;
        }
        while end < last && !is_break(&line_of(end + 1)) && !is_item(&line_of(end + 1)) {
            end += 1;
        }
        let (Some(s), Some(mut e)) = (b.iter_at_line(first), b.iter_at_line(end)) else { return };
        to_line_end(&mut e);
        (s, e)
    };
    let width = tab.ext.get_or_init::<FillColumn>().0.get();
    let old = b.text(&s, &e, true).to_string();
    let new = fill(&old, width as usize);
    if new == old {
        return;
    }
    // Point stays by the same character
    let (start, p) = (s.offset(), point(&b));
    if p < s {
        return keep_point(&b, || {
            replace(&b, &s, &e, &new);
        });
    }
    let at = follow(&old, (p.min(e).offset() - start).max(0) as usize, &new);
    replace(&b, &s, &e, &new);
    b.place_cursor(&b.iter_at_offset(start + at as c_int));
}

/// C-x f: the column M-q fills to: the argument, else that of point
pub fn set_fill_column(tab: &Tab, arg: Option<c_int>) {
    let Some(b) = tab_buffer(tab) else { return };
    let n = arg.unwrap_or_else(|| point(&b).line_offset());
    if n < 10 {
        return emacs_echo(tab, "The fill column is 10 at least (C-u 80 C-x f)");
    }
    tab.ext.get_or_init::<FillColumn>().0.set(n);
    emacs_echo(tab, &format!("Fill column set to {n}"));
}

/// A text in another case
fn cased(text: &str, case: c_int) -> String {
    let mut inside = false;
    text.chars()
        .map(|c| {
            let upper = case == CASE_UPPER || case == CASE_CAPITALIZE && !inside;
            inside = c.is_alphanumeric() || c == '\'' && in_prose();
            if upper {
                c.to_uppercase().to_string()
            } else {
                c.to_lowercase().to_string()
            }
        })
        .collect()
}

/// M-u M-l M-c: the next n words, or those before; point goes after the next
/// ones
pub fn change_case(tab: &Tab, case: c_int, n: c_int) {
    let Some(b) = writable(tab) else { return };
    let p = point(&b);
    let to = moved(&p, n, word_right, word_left);
    let (s, e) = (p.min(to), p.max(to));
    let old = b.text(&s, &e, true);
    let new = cased(&old, case);
    let end = if new == *old { e } else { replace(&b, &s, &e, &new) };
    if s != e {
        emacs_deactivate_mark(tab);
    }
    move_point(tab, &end);
}

/// C-x C-u / C-x C-l: the case of the region, or of its rectangle
pub fn region_case(tab: &Tab, case: c_int) {
    let Some(b) = writable(tab) else { return };
    let Some((s, e)) = region(tab) else { return no_region(tab) };
    let parts = rectangle_rows(tab).unwrap_or_else(|| vec![(s, e)]);
    let parts: Vec<_> = parts.iter().filter(|(s, e)| s != e).map(|(s, e)| (s.offset(), e.offset())).collect();
    let at = point(&b).offset();
    b.begin_user_action();
    for (s, e) in parts.iter().rev() {
        let (s, e) = (b.iter_at_offset(*s), b.iter_at_offset(*e));
        let old = b.text(&s, &e, true);
        let new = cased(&old, case);
        if new != *old {
            replace(&b, &s, &e, &new);
        }
    }
    b.end_user_action();
    if !parts.is_empty() {
        b.place_cursor(&b.iter_at_offset(at));
        emacs_deactivate_mark(tab);
    }
}

/// C-x TAB: the lines that start in the region n columns to the right
/// (negative: to the left; 4 without an argument)
pub fn indent_rigidly(tab: &Tab, arg: Option<c_int>) {
    let n = arg.unwrap_or(4).clamp(-1000, 1000);
    let Some(b) = writable(tab) else { return };
    let Some((s, e)) = region(tab) else { return no_region(tab) };
    let first = s.line() + !s.starts_line() as c_int;
    let last = e.line() - e.starts_line() as c_int;
    keep_point(&b, || {
        for line in first..=last {
            let Some(mut start) = b.iter_at_line(line) else { break };
            let (mut text, mut columns) = (start, 0);
            while matches!(text.char(), ' ' | '\t') {
                columns += if text.char() == '\t' { 8 - columns % 8 } else { 1 };
                text.forward_char();
            }
            // The new ones first: point stays before the text
            let blanks = text.line_offset();
            let new = if text.ends_line() { 0 } else { (columns + n).max(0) };
            b.insert(&mut start, &" ".repeat(new as usize));
            let mut end = start;
            end.forward_chars(blanks);
            b.delete(&mut start, &mut end);
        }
    });
}

/// M-x sort-lines: the lines of the region, the first and the last as far as
/// they are in it
pub fn sort_lines(tab: &Tab, _n: c_int) {
    let Some(b) = writable(tab) else { return };
    let Some((s, e)) = region(tab) else { return no_region(tab) };
    if s == e {
        return;
    }
    let old = b.text(&s, &e, true);
    let (text, end) = old.strip_suffix('\n').map_or((old.as_str(), ""), |t| (t, "\n"));
    let mut lines: Vec<&str> = text.split('\n').collect();
    lines.sort();
    let at = point(&b).offset();
    replace(&b, &s, &e, &(lines.join("\n") + end));
    b.place_cursor(&b.iter_at_offset(at));
    emacs_deactivate_mark(tab);
}

/// M-x reverse-region: the whole lines in the region
pub fn reverse_lines(tab: &Tab, _n: c_int) {
    let Some(b) = writable(tab) else { return };
    let Some((mut s, mut e)) = region(tab) else { return no_region(tab) };
    if !s.starts_line() {
        s.forward_line();
    }
    if !e.ends_line() || e.starts_line() {
        e.set_line_offset(0);
        e.backward_char();
    }
    if e <= s {
        fail(tab);
        return emacs_echo(tab, "There are no full lines in the region");
    }
    let old = b.text(&s, &e, true);
    let new = old.split('\n').rev().collect::<Vec<_>>().join("\n");
    keep_point(&b, || {
        replace(&b, &s, &e, &new);
    });
    emacs_deactivate_mark(tab);
}

/// M-x delete-duplicate-lines: of those the region touches, the first of
/// each stays
pub fn delete_duplicates(tab: &Tab, _n: c_int) {
    let Some(b) = writable(tab) else { return };
    let Some((mut s, e)) = region(tab) else { return no_region(tab) };
    if s == e {
        return;
    }
    s.set_line_offset(0);
    let mut last = e;
    if e.starts_line() {
        last.backward_char();
    }
    to_line_end(&mut last);
    let mut seen = std::collections::HashSet::new();
    let text = b.text(&s, &last, true);
    let twice: Vec<c_int> =
        (s.line()..).zip(text.split('\n')).filter(|(_, l)| !seen.insert(*l)).map(|(i, _)| i).collect();
    keep_point(&b, || {
        for &line in twice.iter().rev() {
            let Some(mut from) = b.iter_at_line(line) else { continue };
            let mut to = from;
            to.forward_line();
            b.delete(&mut from, &mut to);
        }
    });
}

/// M-x delete-trailing-whitespace: of the region; else of the text, with the
/// empty lines at its end
pub fn delete_trailing(tab: &Tab, _n: c_int) {
    let Some(b) = writable(tab) else { return };
    let selected = b.selection_bounds();
    let (s, e) = selected.unwrap_or_else(|| b.bounds());
    let (start, last) = (s.offset(), e.line() - !e.ends_line() as c_int);
    let blank = |c: char| c.is_whitespace() && c != '\n' && c != '\x0c';
    keep_point(&b, || {
        for line in (s.line()..=last).rev() {
            let Some(mut end) = b.iter_at_line(line) else { continue };
            to_line_end(&mut end);
            let mut cut = end;
            while !cut.starts_line() && blank(before(&cut)) && cut.backward_char() {}
            if end.offset() > start {
                b.delete(&mut cut, &mut end);
            }
        }
        let mut cut = b.end_iter();
        while before(&cut) == '\n' && cut.backward_char() {}
        if selected.is_none() && b.char_count() - cut.offset() > 1 {
            cut.forward_char();
            b.delete(&mut cut, &mut b.end_iter());
        }
    });
}

/// M-x count-words: of the region, else of the text
pub fn count_words(tab: &Tab, _n: c_int) {
    let Some(b) = tab_buffer(tab) else { return };
    let selected = b.selection_bounds();
    let what = if selected.is_some() { "Region" } else { "Buffer" };
    let (s, e) = selected.unwrap_or_else(|| b.bounds());
    let text = b.text(&s, &e, true);
    let lines = text.lines().count();
    let words = text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).count();
    let some = |n: usize, one: &str| format!("{n} {one}{}", if n == 1 { "" } else { "s" });
    emacs_echo(
        tab,
        &format!(
            "{what} has {}, {}, and {}",
            some(lines, "line"),
            some(words, "word"),
            some(text.chars().count(), "character")
        ),
    );
}

/// C-x =: what is at point
pub fn describe_char(tab: &Tab, _n: c_int) {
    let Some(b) = tab_buffer(tab) else { return };
    let p = point(&b);
    let total = b.char_count();
    let place = format!(
        "point={} of {} ({}%) column={}",
        p.offset() + 1,
        total,
        i64::from(p.offset()) * 100 / i64::from(total.max(1)),
        p.line_offset()
    );
    if p.is_end() {
        return emacs_echo(tab, &format!("{place} (end of buffer)"));
    }
    let c = p.char();
    let shown = match c {
        '\n' => "C-j".to_string(),
        '\t' => "TAB".to_string(),
        ' ' => "SPC".to_string(),
        c => c.to_string(),
    };
    let code = c as u32;
    emacs_echo(tab, &format!("Char: {shown} ({code}, #o{code:o}, #x{code:x}) {place}"));
}

/// C-x i answered: the text of a file, at point
pub fn insert_file(tab: &Tab, name: &str) {
    let Some(b) = writable(tab).filter(|_| !name.is_empty()) else { return };
    let Some(path) = tab.app.get().and_then(|app| editor_named_path(app, tab, name.as_bytes())) else {
        return emacs_echo(tab, "Only the folder opened on the remote machine can be used");
    };
    match vfs_file_contents(&path, INSERT_MAX) {
        Ok(text) => match String::from_utf8(text) {
            Ok(text) if !text.contains('\0') => {
                let at = point(&b);
                let offset = at.offset();
                set_mark(tab, &replace(&b, &at, &at, &text));
                b.place_cursor(&b.iter_at_offset(offset));
            }
            _ => emacs_echo(tab, &format!("{name}: not a UTF-8 text")),
        },
        Err(e) => emacs_echo(tab, e.message()),
    }
}
