//! Vim text objects on GtkTextIter (vim_textobj() of src/vim/vim_motion.h)

use super::vim_motion::{cls_at, find_partner, is_blank, line_end, line_is_blank, on_newline, sentence, sentence_starts_at};
use super::vim_text::{at_line, at_offset, buf_slice, end_of, push_char, start_of, It};
use crate::glib::Gboolean;
use gtk4::ffi as gtk;
use gtk4::glib::ffi as glib;
use std::ffi::c_int;


fn has_selection(start: &It, end: &It) -> bool {
    start.cmp(end) < 0
}

/// Extend e over one run of characters of the same class on the line
fn skip_run(e: &mut It, big: bool) {
    if e.ends_line() {
        return;
    }
    let c = cls_at(e, big);
    while !e.ends_line() && cls_at(e, big) == c {
        e.fwd();
    }
}

fn skip_blanks(e: &mut It) {
    while !e.ends_line() && is_blank(e.ch()) {
        e.fwd();
    }
}

fn textobj_word(big: bool, around: bool, count: c_int, start: &mut It, end: &mut It) -> bool {
    let mut s;
    let mut e;
    let mut units = 0;
    if has_selection(start, end) {
        s = *start;
        e = *end;
    } else {
        s = *start;
        if s.ends_line() {
            if !s.starts_line() {
                return false;
            }
            *end = s; // empty line: nothing to select
            end.fwd();
            return !start.same(end);
        }
        let c0 = cls_at(&s, big);
        loop {
            let mut prev = s;
            if prev.starts_line() || !prev.back() {
                break;
            }
            if cls_at(&prev, big) != c0 {
                break;
            }
            s = prev;
        }
        e = s;
        skip_run(&mut e, big);
        units = 1;
        if around {
            if c0 != 0 {
                let mut t = e;
                skip_blanks(&mut t);
                if !t.same(&e) {
                    e = t;
                } else {
                    // No trailing white space: take the leading one
                    loop {
                        let mut prev = s;
                        if prev.starts_line() || !prev.back() {
                            break;
                        }
                        if !is_blank(prev.ch()) {
                            break;
                        }
                        s = prev;
                    }
                }
            } else {
                skip_run(&mut e, big);
            }
        }
    }
    while units < count {
        if e.ends_line() {
            break;
        }
        if around {
            skip_blanks(&mut e);
            skip_run(&mut e, big);
            skip_blanks(&mut e);
        } else {
            skip_run(&mut e, big);
        }
        units += 1;
    }
    *start = s;
    *end = e;
    true
}

fn textobj_quote(q: u32, around: bool, start: &mut It, end: &mut It) -> bool {
    let mut ls = *start;
    let mut le = *start;
    ls.set_line_off(0);
    line_end(&mut le);
    let col = start.line_off();
    let line = ls.slice(&le);
    let chars = ucs4(&line);
    let n = chars.len() as c_int;
    let mut pos: Vec<c_int> = Vec::new();
    let mut i = 0;
    while i < n {
        if chars[i as usize] == b'\\' as u32 && q != b'`' as u32 {
            i += 2;
            continue;
        }
        if chars[i as usize] == q {
            pos.push(i);
        }
        i += 1;
    }
    let (mut open, mut close) = (-1, -1);
    let np = pos.len();
    let mut k = 0;
    while k < np && pos[k] < col {
        k += 1;
    }
    if k < np && pos[k] == col {
        // On a quote: opening when an even number of quotes precede it
        if k % 2 == 0 && k + 1 < np {
            open = col;
            close = pos[k + 1];
        } else if k % 2 == 1 {
            open = pos[k - 1];
            close = col;
        }
    } else if k % 2 == 1 && k < np {
        open = pos[k - 1];
        close = pos[k];
    } else if k + 1 < np {
        open = pos[k];
        close = pos[k + 1];
    }
    if open < 0 || close < 0 {
        return false;
    }
    let (mut s, mut e) = (open + 1, close);
    if around {
        s = open;
        e = close + 1;
        let mut t = e;
        while t < n && is_blank(chars[t as usize]) {
            t += 1;
        }
        if t > e {
            e = t;
        } else {
            while s > 0 && is_blank(chars[s as usize - 1]) {
                s -= 1;
            }
        }
    }
    *start = ls;
    start.set_line_off(s);
    *end = ls;
    end.set_line_off(e);
    true
}

/// g_utf8_to_ucs4_fast() of a whole string
fn ucs4(s: &[u8]) -> Vec<u32> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < s.len() && s[i] != 0 {
        out.push(super::vim_text::get_char(s, i));
        i = super::vim_text::next(s, i);
    }
    out
}

/// Bracket block around p: open / close positions of the count-th level
fn find_block(p: &It, open_c: u32, close_c: u32, count: c_int) -> Option<(It, It)> {
    let mut q = *p;
    let mut found = 0;
    if q.ch() == open_c {
        found = 1;
    }
    while found < count {
        let mut depth = 0;
        let mut hit = false;
        while q.back() {
            let ch = q.ch();
            if ch == close_c {
                depth += 1;
            } else if ch == open_c {
                if depth == 0 {
                    hit = true;
                    break;
                }
                depth -= 1;
            }
        }
        if !hit {
            return None;
        }
        found += 1;
    }
    let mut c = q;
    if !find_partner(&mut c, open_c, close_c, true) {
        return None;
    }
    Some((q, c))
}

fn line_blank_before(it: &It) -> bool {
    let mut p = *it;
    while !p.starts_line() {
        p.back();
        if !is_blank(p.ch()) {
            return false;
        }
    }
    true
}

fn textobj_block(open_c: u32, close_c: u32, around: bool, mut count: c_int, start: &mut It, end: &mut It, linewise: &mut bool) -> bool {
    let visual = has_selection(start, end);
    let cursor = *start;
    for _ in 0..50 {
        let Some((o, c)) = find_block(&cursor, open_c, close_c, count) else { return false };
        let (mut s, mut e) = (o, c);
        let mut lw = false;
        if around {
            e.fwd();
        } else {
            s.fwd();
            if on_newline(&s) {
                let mut after = s;
                after.fwd();
                if line_blank_before(&e) && after.cmp(&e) <= 0 {
                    let mut close_line = e;
                    close_line.set_line_off(0);
                    s = after;
                    e = close_line;
                    lw = s.cmp(&e) < 0;
                }
            }
        }
        if visual && s.cmp(start) >= 0 && e.cmp(end) <= 0 {
            count += 1; // already selected: take the enclosing block
            continue;
        }
        *start = s;
        *end = e;
        *linewise = lw;
        return true;
    }
    false
}

/// Open tag start / end, close tag start / end (char offsets)
#[derive(Clone, Copy)]
struct TagPair {
    os: c_int,
    oe: c_int,
    cs: c_int,
    ce: c_int,
}

unsafe fn textobj_tag(buf: *mut gtk::GtkTextBuffer, around: bool, count: c_int, start: &mut It, end: &mut It) -> bool {
    let (bs, be) = (start_of(buf), end_of(buf));
    let t = ucs4(&buf_slice(buf, &bs, &be));
    let n = t.len();
    let mut stack: Vec<usize> = Vec::new(); // index in names
    let mut names: Vec<Vec<u8>> = Vec::new();
    let mut starts: Vec<c_int> = Vec::new();
    let mut ends: Vec<c_int> = Vec::new();
    let mut pairs: Vec<TagPair> = Vec::new();
    let is = |c: u32, b: u8| c == b as u32;
    let mut i = 0;
    while i < n {
        if !is(t[i], b'<') {
            i += 1;
            continue;
        }
        if i + 3 < n && is(t[i + 1], b'!') && is(t[i + 2], b'-') && is(t[i + 3], b'-') {
            let mut j = i + 4;
            while j + 2 < n && !(is(t[j], b'-') && is(t[j + 1], b'-') && is(t[j + 2], b'>')) {
                j += 1;
            }
            i = j + 2 + 1;
            continue;
        }
        let closing = i + 1 < n && is(t[i + 1], b'/');
        let mut j = i + if closing { 2 } else { 1 };
        if j >= n || !(glib::g_unichar_isalpha(t[j]) != 0 || is(t[j], b'_')) {
            i += 1;
            continue;
        }
        let mut name = Vec::new();
        while j < n && (glib::g_unichar_isalnum(t[j]) != 0 || is(t[j], b'-') || is(t[j], b'_') || is(t[j], b':') || is(t[j], b'.')) {
            push_char(&mut name, t[j]);
            j += 1;
        }
        while j < n && !is(t[j], b'>') {
            j += 1;
        }
        if j >= n {
            break;
        }
        let self_closing = is(t[j - 1], b'/');
        let (ts, te) = (i as c_int, j as c_int + 1);
        if closing {
            for k in (0..stack.len()).rev() {
                let idx = stack[k];
                if names[idx] == name {
                    pairs.push(TagPair { os: starts[idx], oe: ends[idx], cs: ts, ce: te });
                    stack.truncate(k);
                    break;
                }
            }
        } else if !self_closing {
            names.push(name);
            starts.push(ts);
            ends.push(te);
            stack.push(names.len() - 1);
        }
        i = j + 1;
    }
    let cur = start.off();
    let (sel_s, sel_e) = (start.off(), end.off());
    let visual = sel_e > sel_s;
    // Pairs are recorded when they close: inner ones first
    let mut level = 0;
    for p in pairs.iter().filter(|p| p.os <= cur && cur < p.ce) {
        let (s, e) = if around { (p.os, p.ce) } else { (p.oe, p.cs) };
        if visual && s >= sel_s && e <= sel_e {
            continue;
        }
        level += 1;
        if level < count {
            continue;
        }
        *start = at_offset(buf, s);
        *end = at_offset(buf, e);
        return true;
    }
    false
}

unsafe fn textobj_paragraph(buf: *mut gtk::GtkTextBuffer, around: bool, count: c_int, start: &mut It, end: &mut It) -> bool {
    let last = gtk::gtk_text_buffer_get_line_count(buf) - 1;
    let (mut s, mut e);
    let mut units = 0;
    if has_selection(start, end) {
        s = start.line();
        let mut last_sel = *end;
        last_sel.back();
        e = last_sel.line();
    } else {
        let line = start.line();
        let ty = line_is_blank(buf, line);
        s = line;
        while s > 0 && line_is_blank(buf, s - 1) == ty {
            s -= 1;
        }
        e = line;
        while e < last && line_is_blank(buf, e + 1) == ty {
            e += 1;
        }
        units = 1;
        if around {
            if !ty {
                if e < last && line_is_blank(buf, e + 1) {
                    while e < last && line_is_blank(buf, e + 1) {
                        e += 1;
                    }
                } else {
                    while s > 0 && line_is_blank(buf, s - 1) {
                        s -= 1;
                    }
                }
            } else {
                while e < last && !line_is_blank(buf, e + 1) {
                    e += 1;
                }
            }
        }
    }
    while units < count && e < last {
        let ty = line_is_blank(buf, e + 1);
        e += 1;
        while e < last && line_is_blank(buf, e + 1) == ty {
            e += 1;
        }
        if around && !ty {
            while e < last && line_is_blank(buf, e + 1) {
                e += 1;
            }
        }
        units += 1;
    }
    *start = at_line(buf, s);
    *end = if e >= last { end_of(buf) } else { at_line(buf, e + 1) };
    true
}

fn textobj_sentence(around: bool, count: c_int, start: &mut It, end: &mut It) -> bool {
    let mut s = *start;
    if !sentence_starts_at(&s) {
        sentence(&mut s, 1, false);
    }
    let mut e = s;
    sentence(&mut e, count, true);
    if !around {
        // Drop the white space before the next sentence
        let mut t = e;
        while t.cmp(&s) > 0 {
            let mut prev = t;
            prev.back();
            let c = prev.ch();
            if !is_blank(c) && c != b'\n' as u32 {
                break;
            }
            t = prev;
        }
        e = t;
    }
    if s.cmp(&e) >= 0 {
        return false;
    }
    *start = s;
    *end = e;
    true
}

/// Text objects (see the header)
///
/// # Safety
/// `buf` is the buffer of start and end.
pub unsafe fn textobj(buf: *mut gtk::GtkTextBuffer, obj: u32, around: bool, mut count: c_int, start: &mut It, end: &mut It, linewise: &mut bool) -> bool {
    *linewise = false;
    if count < 1 {
        count = 1;
    }
    let Some(o) = char::from_u32(obj) else { return false };
    match o {
        'w' => textobj_word(false, around, count, start, end),
        'W' => textobj_word(true, around, count, start, end),
        's' => textobj_sentence(around, count, start, end),
        'p' => {
            *linewise = true;
            textobj_paragraph(buf, around, count, start, end)
        }
        '(' | ')' | 'b' => textobj_block('(' as u32, ')' as u32, around, count, start, end, linewise),
        '[' | ']' => textobj_block('[' as u32, ']' as u32, around, count, start, end, linewise),
        '{' | '}' | 'B' => textobj_block('{' as u32, '}' as u32, around, count, start, end, linewise),
        '<' | '>' => textobj_block('<' as u32, '>' as u32, around, count, start, end, linewise),
        '"' | '\'' | '`' => textobj_quote(obj, around, start, end),
        't' => textobj_tag(buf, around, count, start, end),
        _ => false,
    }
}

/// # Safety
/// `buf` is the buffer of start and end; `linewise` NULL or valid.
#[no_mangle]
pub unsafe extern "C" fn vim_textobj(
    buf: *mut gtk::GtkTextBuffer,
    obj: u32,
    around: Gboolean,
    count: c_int,
    start: *mut gtk::GtkTextIter,
    end: *mut gtk::GtkTextIter,
    linewise: *mut Gboolean,
) -> Gboolean {
    let (mut s, mut e) = (It::of(start), It::of(end));
    let mut lw = false;
    let ok = textobj(buf, obj, around != 0, count, &mut s, &mut e, &mut lw);
    *start = s.0;
    *end = e.0;
    if !linewise.is_null() {
        *linewise = lw as Gboolean;
    }
    ok as Gboolean
}
