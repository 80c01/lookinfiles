//! Vim text objects on GtkTextIter (vim_textobj() of vim/vim_motion.rs)

#![forbid(unsafe_code)]

use crate::glib::{unichar_isalnum, unichar_isalpha};
use super::vim_motion::{cls_at, find_partner, first_nonblank, is_blank, line_end, on_newline, sentence, sentence_starts_at};
use super::vim_text::{push_char, It};
use gtk4::prelude::*;
use gtk4::TextBuffer;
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

/// Blanks, and the line breaks up to the next word (an empty line is one)
fn skip_blanks_and_lines(e: &mut It) -> bool {
    loop {
        skip_blanks(e);
        if !e.ends_line() {
            return true;
        }
        if !e.fwd() {
            return false;
        }
        if e.starts_line() && e.ends_line() {
            return true;
        }
    }
}

fn textobj_word(big: bool, around: bool, count: c_int, start: &mut It, end: &mut It) -> bool {
    let (mut s, mut e) = (*start, *end);
    let mut units = 0;
    let mut from_word = false;
    if !has_selection(start, end) {
        let c0 = cls_at(&s, big);
        while !s.starts_line() {
            let mut prev = s;
            prev.back();
            if cls_at(&prev, big) != c0 {
                break;
            }
            s = prev;
        }
        e = s;
        units = 1;
        if !around {
            skip_run(&mut e, big);
        } else if c0 == 0 {
            // White space and the word after it, on a next line if need be
            if !skip_blanks_and_lines(&mut e) {
                return false;
            }
            skip_run(&mut e, big);
        } else {
            skip_run(&mut e, big);
            skip_blanks(&mut e);
            from_word = true;
        }
    }
    while units < count {
        // The next one, past a line break
        if e.ends_line() && !e.fwd() {
            return false;
        }
        if around && cls_at(&e, big) == 0 {
            if !skip_blanks_and_lines(&mut e) {
                return false;
            }
            skip_run(&mut e, big);
        } else {
            skip_run(&mut e, big);
            if around {
                skip_blanks(&mut e);
            }
        }
        units += 1;
    }
    let mut last = e;
    last.back();
    if from_word && !is_blank(last.ch()) {
        // No trailing white space: take the leading one, but not an indent
        let mut t = s;
        while !t.starts_line() {
            let mut prev = t;
            prev.back();
            if !is_blank(prev.ch()) {
                s = t;
                break;
            }
            t = prev;
        }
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

/// Whether a bracket opened before p closes at p or after
fn inside(p: &It, open_c: u32, close_c: u32) -> bool {
    let mut q = *p;
    let mut depth = 0;
    while q.back() {
        let ch = q.ch();
        if ch == close_c {
            depth += 1;
        } else if ch == open_c {
            if depth == 0 {
                return true;
            }
            depth -= 1;
        }
    }
    false
}

/// Bracket block around p: open / close positions of the count-th level
fn find_block(p: &It, open_c: u32, close_c: u32, count: c_int) -> Option<(It, It)> {
    let mut q = *p;
    let mut found = 0;
    if q.ch() == open_c {
        found = 1;
    } else if !inside(p, open_c, close_c) {
        // Not in a block: the next one
        while q.ch() != open_c {
            if !q.fwd() || q.is_end() {
                return None;
            }
        }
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

fn textobj_tag(around: bool, count: c_int, start: &mut It, end: &mut It) -> bool {
    let buf = start.0.buffer();
    let (bs, be) = buf.bounds();
    let t = ucs4(buf.slice(&bs, &be, true).as_bytes());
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
        if j >= n || !(unichar_isalpha(t[j]) || is(t[j], b'_')) {
            i += 1;
            continue;
        }
        let mut name = Vec::new();
        while j < n && (unichar_isalnum(t[j]) || is(t[j], b'-') || is(t[j], b'_') || is(t[j], b':') || is(t[j], b'.')) {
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
        *start = It(buf.iter_at_offset(s));
        *end = It(buf.iter_at_offset(e));
        return true;
    }
    false
}

/// gtk_text_buffer_get_iter_at_line(): the end past the last line
fn at_line(buf: &TextBuffer, line: c_int) -> It {
    It(buf.iter_at_line(line).unwrap_or_else(|| buf.end_iter()))
}

/// Only spaces / tabs on the line
fn line_is_blank(buf: &TextBuffer, line: c_int) -> bool {
    let mut it = at_line(buf, line);
    first_nonblank(&mut it);
    it.ends_line()
}

fn textobj_paragraph(around: bool, count: c_int, start: &mut It, end: &mut It) -> bool {
    let (first, last) = paragraph_lines(around, count, start, end);
    let buf = &start.0.buffer();
    *start = at_line(buf, first);
    *end = if last >= buf.line_count() - 1 { It(buf.end_iter()) } else { at_line(buf, last + 1) };
    true
}

/// The first and last lines of ip / ap at start (of the selection start, end)
pub fn paragraph_lines(around: bool, count: c_int, start: &It, end: &It) -> (c_int, c_int) {
    let count = count.max(1);
    let buf = &start.0.buffer();
    let last = buf.line_count() - 1;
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
    (s, e)
}

/// The next character, not the end of a line that has some; false: none
fn incl(p: &mut It) -> bool {
    p.fwd() && !(p.ends_line() && !p.starts_line() && !p.fwd())
}

/// The previous character, not the end of a line that has some
fn decl(p: &mut It) -> bool {
    p.back() && !(p.ends_line() && !p.starts_line() && !p.back())
}

/// Back to the first of the blanks before p
fn first_blank(p: &mut It) {
    let mut q = *p;
    while decl(&mut q) {
        if !is_blank(q.ch()) {
            incl(&mut q);
            break;
        }
    }
    *p = q;
}

/// From cur on, count sentences and the blanks between them, in turn; to the
/// last character taken
fn sentences_forward(cur: &mut It, count: c_int, mut at_start: bool) {
    for left in (0..count).rev() {
        sentence(cur, 1, true);
        if at_start {
            first_blank(cur);
        }
        if left == 0 || at_start {
            decl(cur);
        }
        at_start = !at_start;
    }
}

fn textobj_sentence(around: bool, count: c_int, start: &mut It, end: &mut It) -> bool {
    let visual = has_selection(start, end);
    if visual {
        // The selection grows
        let mut cur = *end;
        cur.back();
        for _ in 0..count {
            let mut t = cur;
            incl(&mut t);
            let blank = is_blank(t.ch());
            sentences_forward(&mut cur, if around { 2 } else { 1 }, !blank);
        }
        cur.fwd();
        *end = cur;
        return true;
    }
    let mut first = *start;
    let mut cur = *start;
    let mut next = *start;
    sentence(&mut next, 1, true);
    let mut p = *start;
    while is_blank(p.ch()) && incl(&mut p) {}
    let on_blank = p.same(&next) && !p.same(start);
    if on_blank {
        first_blank(&mut first);
        cur = next;
    } else {
        if !sentence_starts_at(&cur) {
            sentence(&mut cur, 1, false);
        }
        first = cur;
    }
    let steps = if around { count * 2 } else { count - on_blank as c_int };
    if steps > 0 {
        sentences_forward(&mut cur, steps, true);
    } else {
        decl(&mut cur);
    }
    if around {
        if on_blank {
            first_blank(&mut cur);
            if is_blank(cur.ch()) {
                decl(&mut cur);
            }
        } else if !is_blank(cur.ch()) {
            first_blank(&mut first);
        }
    }
    // The line break after the sentence goes with it
    if !incl(&mut cur) {
        cur.fwd_to_end();
    }
    *start = first;
    *end = cur;
    first.cmp(&cur) < 0
}

/// Text objects (see the header)
pub fn textobj(obj: u32, around: bool, mut count: c_int, start: &mut It, end: &mut It, linewise: &mut bool) -> bool {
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
            textobj_paragraph(around, count, start, end)
        }
        '(' | ')' | 'b' => textobj_block('(' as u32, ')' as u32, around, count, start, end, linewise),
        '[' | ']' => textobj_block('[' as u32, ']' as u32, around, count, start, end, linewise),
        '{' | '}' | 'B' => textobj_block('{' as u32, '}' as u32, around, count, start, end, linewise),
        '<' | '>' => textobj_block('<' as u32, '>' as u32, around, count, start, end, linewise),
        '"' | '\'' | '`' => textobj_quote(obj, around, start, end),
        't' => textobj_tag(around, count, start, end),
        _ => false,
    }
}
