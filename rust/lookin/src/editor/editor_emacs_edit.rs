//! The editing commands of the Emacs mode: transposing, joining and opening
//! lines, blanks, filling, case and indentation of the region, what M-x
//! does to lines.
#![forbid(unsafe_code)]

use crate::core::app_types::Tab;
use crate::core::vfs::vfs_file_contents;
use crate::editor::editor_defs::{tab_buffer, tab_view};
use crate::editor::editor_emacs_base::*;
use crate::editor::editor_emacs_kill::region;
use crate::editor::editor_emacs_move::{line_blank, moved, to_line_end, word_left, word_right};
use crate::editor::editor_lines::editor_lines_toggle_comment;
use crate::editor::editor_modes::editor_mode_change_case;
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

/// C-d, DEL with an argument: n characters (negative: before point)
pub fn delete_chars(tab: &Tab, n: c_int) {
    let Some(b) = writable(tab) else { return };
    use crate::editor::editor_emacs_move::{char_left, char_right};
    let p = point(&b);
    let to = moved(&p, n, char_right, char_left);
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

/// C-j: a new line indented as this one
pub fn newline_indent(tab: &Tab, _n: c_int) {
    let Some(b) = writable(tab) else { return };
    let mut p = point(&b);
    let mut start = p;
    start.set_line_offset(0);
    let line = b.text(&start, &p, true);
    let indent: String = line.chars().take_while(|c| c.is_whitespace()).collect();
    // No blanks left at the end of the line cut
    let mut cut = p;
    while !cut.starts_line() {
        let mut before = cut;
        before.backward_char();
        if !matches!(before.char(), ' ' | '\t') {
            break;
        }
        cut = before;
    }
    b.begin_user_action();
    b.delete(&mut cut, &mut p);
    b.insert(&mut cut, &format!("\n{indent}"));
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
        if p.ends_line() && p.line_offset() > 1 {
            p.backward_char();
        }
        let (mut a, mut z) = (p, p);
        if p.starts_line() || p.ends_line() || !a.backward_char() {
            return emacs_echo(tab, "Don't have two things to transpose");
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
        if s2 < e1 || !e2.ends_word() || s1 == e1 {
            return emacs_echo(tab, "Don't have two things to transpose");
        }
        swap(&b, (s1, e1), (s2, e2));
    }
}

/// C-x C-t: this line and the one above; point goes to the next line
pub fn transpose_lines(tab: &Tab, n: c_int) {
    let Some(b) = writable(tab) else { return };
    for _ in 0..n.max(0) {
        let line = point(&b).line().max(1);
        let (Some(s1), Some(s2)) = (b.iter_at_line(line - 1), b.iter_at_line(line)) else { return };
        let (mut e1, mut e2) = (s1, s2);
        to_line_end(&mut e1);
        to_line_end(&mut e2);
        if line >= b.line_count() || s2 == s1 {
            return emacs_echo(tab, "Don't have two things to transpose");
        }
        swap(&b, (s1, e1), (s2, e2));
        let mut next = point(&b);
        if next.forward_char() || next.is_end() {
            b.place_cursor(&next);
        }
    }
}

/// The blanks around point
fn blanks(b: &TextBuffer) -> (TextIter, TextIter) {
    let (mut s, mut e) = (point(b), point(b));
    while matches!(e.char(), ' ' | '\t') && e.forward_char() {}
    while !s.starts_line() {
        let mut before = s;
        before.backward_char();
        if !matches!(before.char(), ' ' | '\t') {
            break;
        }
        s = before;
    }
    (s, e)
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

/// M-^: join this line to the one above, with one blank between them
pub fn join_line(tab: &Tab, _n: c_int) {
    let Some(b) = writable(tab) else { return };
    let mut start = point(&b);
    start.set_line_offset(0);
    if start.is_start() {
        return;
    }
    let mut above = start;
    above.backward_char();
    b.begin_user_action();
    b.delete(&mut above, &mut start);
    b.place_cursor(&above);
    let (s, e) = blanks(&b);
    let mut before = s;
    let tight = s.starts_line() || e.ends_line() || e.char() == ')' || (before.backward_char() && before.char() == '(');
    let at = s.offset();
    replace(&b, &s, &e, if tight { "" } else { " " });
    b.place_cursor(&b.iter_at_offset(at)); // before the blank
    b.end_user_action();
}

/// C-x C-o: of several empty lines around point keep one; of one, none; on
/// a line of text, remove those after it
pub fn delete_blank_lines(tab: &Tab, _n: c_int) {
    let Some(b) = writable(tab) else { return };
    let last = b.line_count() - 1;
    let blank = |l: c_int| b.iter_at_line(l).is_some_and(|it| line_blank(&it));
    let line = point(&b).line();
    let here = blank(line);
    let mut first = if here { line } else { line + 1 };
    let mut end = first; // the first line kept after them
    while here && first > 0 && blank(first - 1) {
        first -= 1;
    }
    while end <= last && blank(end) {
        end += 1;
    }
    if here && end - first > 1 {
        first += 1; // one stays
    }
    if end <= first {
        return;
    }
    let Some(s) = b.iter_at_line(first) else { return };
    let e = if end > last { b.end_iter() } else { b.iter_at_line(end).unwrap_or_else(|| b.end_iter()) };
    let at = replace(&b, &s, &e, "");
    if here {
        let mut at = at;
        if first > 0 && end - first >= 1 && line >= first && blank(first - 1) {
            at.backward_line();
        }
        b.place_cursor(&at);
    }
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

/// M-u M-l M-c: the region, else the next n words
pub fn change_case(tab: &Tab, case: c_int, n: c_int) {
    if writable(tab).is_none() {
        return;
    }
    let times = if tab_buffer(tab).is_some_and(|b| b.has_selection()) { 1 } else { n.max(0) };
    for _ in 0..times {
        editor_mode_change_case(tab, case);
    }
}

/// C-x C-u / C-x C-l: the case of the region
pub fn region_case(tab: &Tab, case: c_int) {
    let Some(b) = writable(tab) else { return };
    let Some((s, e)) = region(tab) else {
        return emacs_echo(tab, "The mark is not set now, so there is no region");
    };
    let at = point(&b).offset();
    b.select_range(&e, &s);
    editor_mode_change_case(tab, case);
    b.place_cursor(&b.iter_at_offset(at));
}

/// Change the lines of the region with f, as one undo step
fn map_lines(tab: &Tab, all: bool, f: impl FnOnce(Vec<&str>) -> Vec<String>) {
    let Some(b) = writable(tab) else { return };
    let (s, mut e) = if all && !b.has_selection() { b.bounds() } else { region_lines(tab, &b) };
    if all && !b.has_selection() && e.starts_line() && e > s {
        e.backward_char(); // the last line break ends a line
    }
    let old = b.text(&s, &e, true).to_string();
    let new = f(old.split('\n').collect()).join("\n");
    if new != old {
        let line = point(&b).line();
        let column = point(&b).line_offset();
        replace(&b, &s, &e, &new);
        let mut at = b.iter_at_line(line).unwrap_or_else(|| b.end_iter());
        for _ in 0..column {
            if at.ends_line() || !at.forward_char() {
                break;
            }
        }
        b.place_cursor(&at);
    }
}

/// C-x TAB: n columns to the right (negative: to the left; 4 without an
/// argument)
pub fn indent_rigidly(tab: &Tab, arg: Option<c_int>) {
    let n = arg.unwrap_or(4).clamp(-1000, 1000);
    map_lines(tab, false, |lines| {
        lines.into_iter().map(|l| {
            if l.trim().is_empty() {
                return l.to_string();
            }
            if n >= 0 {
                return " ".repeat(n as usize) + l;
            }
            let (mut cut, mut columns) = (0, 0);
            for c in l.chars().take_while(|c| matches!(c, ' ' | '\t')) {
                if columns >= -n {
                    break;
                }
                columns += if c == '\t' { 8 } else { 1 };
                cut += 1;
            }
            l[cut..].to_string()
        }).collect()
    });
}

/// M-x sort-lines, reverse-region, delete-duplicate-lines
pub fn sort_lines(tab: &Tab, _n: c_int) {
    map_lines(tab, false, |mut lines| {
        lines.sort();
        lines.into_iter().map(str::to_string).collect()
    });
}

pub fn reverse_lines(tab: &Tab, _n: c_int) {
    map_lines(tab, false, |lines| lines.into_iter().rev().map(str::to_string).collect());
}

pub fn delete_duplicates(tab: &Tab, _n: c_int) {
    map_lines(tab, false, |lines| {
        let mut seen = std::collections::HashSet::new();
        lines.into_iter().filter(|l| seen.insert(*l)).map(str::to_string).collect()
    });
}

/// M-x delete-trailing-whitespace: of the region, else of the text
pub fn delete_trailing(tab: &Tab, _n: c_int) {
    map_lines(tab, true, |lines| lines.into_iter().map(|l| l.trim_end().to_string()).collect());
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
    emacs_echo(tab, &format!("{what} has {}, {}, and {}", some(lines, "line"), some(words, "word"),
                             some(text.chars().count(), "character")));
}

/// C-x =: what is at point
pub fn describe_char(tab: &Tab, _n: c_int) {
    let Some(b) = tab_buffer(tab) else { return };
    let p = point(&b);
    let total = b.char_count();
    let place = format!("point={} of {} ({}%) column={}", p.offset() + 1, total,
                        i64::from(p.offset()) * 100 / i64::from(total.max(1)), p.line_offset());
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
        Err(e) => emacs_echo(tab, &e.map_or(format!("Cannot read {name}"), |e| e.message().to_string())),
    }
}
