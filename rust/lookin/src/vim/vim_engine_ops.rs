//! Vim engine: line operations shared with Ex commands, and the operators
//! (d c y > < = gq g~ ...) over a motion or a Visual range (vim_engine_ops.c)

#![forbid(unsafe_code)]

use super::vim_engine::*;
use super::vim_engine_goto::match_range;
use super::vim_engine_insert::start_insert;
use super::vim_engine_motions::{do_motion, Motion};
use super::vim_engine_visual::{block_line_span, open_filter};
use super::vim_keys::ctrl;
use super::vim_motion::{
    char_class, clamp_normal, first_nonblank, line_end, line_indent, line_is_blank, line_is_empty, set_vcol, vcol,
    word_end,
};
use super::vim_motion_textobj::{paragraph_lines, textobj};
use super::vim_parse::VimCmd;
use super::vim_text::{buf_slice, end_of, push_char, strlen, It};
use crate::glib::{unichar_islower, unichar_isupper, unichar_tolower, unichar_toupper};
use crate::vim::vim_engine::RegOp;
use crate::vim::vim_engine::RegType;
use crate::vim::vim_engine::VimMode;
use crate::vim::vim_parse::CmdKind;
use crate::vim::vim_text::push_n;
use crate::vim_cat;
use std::ffi::c_int;

// ---------------------------------------------------------------------------
// Line operations shared with Ex commands
// ---------------------------------------------------------------------------

/// Text of lines l1..l2 with a final newline (register format)
///
fn lines_text(e: &VimEngine, l1: c_int, l2: c_int) -> Vec<u8> {
    let s = iter_line(e, l1);
    let mut t = iter_line(e, l2);
    line_end(&mut t);
    vim_cat!(buf_slice(&e.buf, &s, &t), b"\n")
}

pub fn delete_lines(e: &VimEngine, l1: c_int, mut l2: c_int, reg: u32, to_register: bool) {
    let last = last_line(e);
    if l2 > last {
        l2 = last;
    }
    if l1 > l2 {
        return;
    }
    if to_register {
        let text = lines_text(e, l1, l2);
        reg_set(e, reg, &text, RegType::Line, RegOp::Delete);
    }
    let mut s = iter_line(e, l1);
    let mut t;
    if l2 < last {
        t = iter_line(e, l2 + 1);
    } else {
        t = end_of(&e.buf);
        if l1 > 0 {
            // Deleting the last lines: the newline before them goes too
            s = iter_line(e, l1 - 1);
            line_end(&mut s);
        }
    }
    delete(e, &mut s, &mut t);
    set_mark(e, b'[' as u32, &s);
    set_mark(e, b']' as u32, &s);
    set_mark(e, b'.' as u32, &s);
    set_cursor_line(e, l1.min(last_line(e)), true);
}

pub fn put_lines(e: &VimEngine, after_line: c_int, text: &[u8]) {
    let last = last_line(e);
    if after_line >= last {
        let mut it = end_of(&e.buf);
        let body = text.strip_suffix(b"\n").unwrap_or(text);
        insert_text(e, &mut it, &vim_cat!(b"\n", body));
    } else {
        let mut it = iter_line(e, after_line + 1);
        insert_text(e, &mut it, text);
    }
}

pub fn shift_lines(e: &VimEngine, l1: c_int, l2: c_int, amount: c_int) {
    let sw = if e.opt.get().shiftwidth > 0 { e.opt.get().shiftwidth } else { e.opt.get().tabstop };
    let mut l = l1;
    while l <= l2 && l <= last_line(e) {
        if !line_is_empty(&e.buf, l) {
            let ind = line_indent(&e.buf, l, e.opt.get().tabstop);
            let mut w = ind + amount * sw;
            if amount < 0 && w < 0 {
                w = 0;
            }
            set_line_indent(e, l, w);
        }
        l += 1;
    }
}

pub fn join_lines(e: &VimEngine, l1: c_int, mut l2: c_int, spaces: bool) {
    let last = last_line(e);
    if l2 > last {
        l2 = last;
    }
    let mut moved: Option<It> = None;
    for _ in l1..l2 {
        let mut end = iter_line(e, l1);
        line_end(&mut end);
        let mut next = end;
        next.fwd();
        let mut ends_space = false;
        if !end.starts_line() {
            let mut prev = end;
            prev.back();
            ends_space = is_blank_char(prev.ch());
        }
        if spaces {
            while !next.ends_line() && is_blank_char(next.ch()) {
                next.fwd();
            }
        }
        let next_empty = next.ends_line();
        let nc = next.ch();
        let pos = end.off();
        delete(e, &mut end, &mut next);
        // One space between the lines, none after white space, before ')'
        // or when either side is empty; the cursor goes to the join
        let add_space = spaces && !ends_space && !next_empty && nc != b')' as u32 && !end.starts_line();
        if add_space {
            insert_text(e, &mut end, b" ");
        }
        let mut cursor_it = iter_at(e, pos);
        if !add_space && cursor_it.ends_line() && !cursor_it.starts_line() {
            cursor_it.back();
        }
        moved = Some(cursor_it);
    }
    if let Some(mut cursor_it) = moved {
        clamp_normal(&mut cursor_it);
        set_cursor(e, &cursor_it);
        remember_column(e);
    }
}

pub fn align_lines(e: &VimEngine, l1: c_int, l2: c_int, how: u8, width: c_int) {
    let mut l = l1;
    while l <= l2 && l <= last_line(e) {
        let text = line_text(e, l);
        let trimmed = crate::glib::strip(&text).to_vec();
        let len = strlen(&trimmed) as i64;
        let ind = match how {
            b'c' => ((width as i64 - len) / 2).max(0),
            b'r' => (width as i64 - len).max(0),
            _ => width as i64, // :left [indent]
        } as c_int;
        let mut s = iter_line(e, l);
        let mut t = s;
        line_end(&mut t);
        delete(e, &mut s, &mut t);
        if !trimmed.is_empty() {
            let mut line = Vec::new();
            push_n(&mut line, b' ', ind);
            line.extend_from_slice(&trimmed);
            insert_text(e, &mut s, &line);
        }
        l += 1;
    }
}

/// g_strchomp(): trailing white space (GLib's isspace: no \v) removed
fn chomp(s: &[u8]) -> &[u8] {
    let mut end = s.len();
    while end > 0 && crate::glib::is_space(s[end - 1]) {
        end -= 1;
    }
    &s[..end]
}

/// = : indent from the previous non-blank line and the brackets
fn reindent_lines(e: &VimEngine, l1: c_int, l2: c_int) {
    let sw = if e.opt.get().shiftwidth > 0 { e.opt.get().shiftwidth } else { e.opt.get().tabstop };
    let mut l = l1;
    while l <= l2 && l <= last_line(e) {
        if line_is_blank(&e.buf, l) {
            set_line_indent(e, l, 0);
            l += 1;
            continue;
        }
        let mut p = l - 1;
        while p >= 0 && line_is_blank(&e.buf, p) {
            p -= 1;
        }
        let mut ind = 0;
        if p >= 0 {
            ind = line_indent(&e.buf, p, e.opt.get().tabstop);
            let prev_text = line_text(e, p);
            let prev = chomp(&prev_text);
            if let Some(&c) = prev.last() {
                if b"{([".contains(&c) {
                    ind += sw;
                }
            }
        }
        let cur = line_text(e, l);
        let c = cur.iter().copied().find(|&c| c != b' ' && c != b'\t').unwrap_or(0);
        if c == b'}' || c == b')' || c == b']' {
            ind -= sw;
        }
        set_line_indent(e, l, ind.max(0));
        l += 1;
    }
}

/// What a line starts with: its indent, and in code the mark of a comment
/// of its own line with the blanks after it
pub struct Lead {
    pub indent: Vec<u8>,
    pub mark: Vec<u8>,
    pub code: bool,
}

impl Lead {
    /// What the next line of the text starts with
    pub fn next(&self, autoindent: bool) -> Vec<u8> {
        if self.mark.is_empty() && !autoindent {
            return Vec::new();
        }
        vim_cat!(self.indent, self.mark)
    }
}

pub fn line_lead(e: &VimEngine, line: &[u8]) -> Lead {
    let blank = |c: &u8| *c == b' ' || *c == b'\t';
    let n = line.iter().take_while(|c| blank(c)).count();
    let mark = host(e).comment_mark();
    let mut lead = Lead { indent: line[..n].to_vec(), mark: Vec::new(), code: mark.is_some() };
    if let Some(open) = mark {
        if !open.is_empty() && line[n..].starts_with(&open) {
            let after = n + open.len();
            let blanks = line[after..].iter().take_while(|c| blank(c)).count();
            lead.mark = line[n..after + blanks].to_vec();
        }
    }
    lead
}

/// A line cut at the blanks before column width; the lines after the first
/// start with lead
pub fn wrap_line(text: &[u8], lead: &[u8], width: c_int, tabstop: c_int) -> Vec<Vec<u8>> {
    let mut lines = Vec::new();
    let mut rest = text.to_vec();
    let mut skip = 0; // the lead put before the rest is not a place to cut
    loop {
        // The last run of blanks whose text before fits, else the first one
        let (mut col, mut cut, mut run) = (0, None, None);
        let mut seen = false; // a character that is not blank
        for (i, c) in String::from_utf8_lossy(&rest).char_indices() {
            if c == ' ' || c == '\t' {
                if seen && i >= skip && run.is_none() {
                    run = Some((i, col));
                }
                col += if c == '\t' { tabstop.max(1) - col % tabstop.max(1) } else { 1 };
                continue;
            }
            seen = true;
            if let Some((start, end_col)) = run.take() {
                if cut.is_none() || end_col <= width {
                    cut = Some((start, i));
                }
            }
            col += if super::vim_motion::char_is_wide(c as u32) { 2 } else { 1 };
        }
        let Some((start, next)) = cut.filter(|_| col > width) else { break };
        let tail = rest.split_off(next);
        rest.truncate(start);
        lines.push(std::mem::replace(&mut rest, vim_cat!(lead, tail)));
        skip = lead.len();
    }
    lines.push(rest);
    lines
}

/// gq : wrap the paragraphs of lines l1..l2 at textwidth; returns the last line
fn format_lines(e: &VimEngine, l1: c_int, mut l2: c_int) -> c_int {
    let o = e.opt.get();
    let width = if o.textwidth > 0 { o.textwidth } else { 79 };
    let mut l = l1;
    while l <= l2 && l <= last_line(e) {
        let first = line_text(e, l);
        let lead = line_lead(e, &first);
        let body = |line: &[u8], lead: &Lead| line[lead.indent.len() + lead.mark.len()..].to_vec();
        if body(&first, &lead).is_empty() {
            l += 1;
            continue;
        }
        let mut joined = first;
        let mut pe = l;
        while pe < l2 {
            let line = line_text(e, pe + 1);
            let next = line_lead(e, &line);
            let text = body(&line, &next);
            if text.is_empty() || next.mark.is_empty() != lead.mark.is_empty() {
                break;
            }
            if !joined.ends_with(b" ") && !joined.ends_with(b"\t") {
                joined.push(b' ');
            }
            joined.extend_from_slice(&text);
            pe += 1;
        }
        let lines = wrap_line(&joined, &lead.next(o.autoindent), width, o.tabstop);
        let out = lines.join(&b"\n"[..]);
        let mut s = iter_line(e, l);
        let mut t = iter_line(e, pe);
        line_end(&mut t);
        if s.slice(&t) != out {
            delete(e, &mut s, &mut t);
            insert_text(e, &mut s, &out);
        }
        let delta = lines.len() as c_int - (pe - l + 1);
        l2 += delta;
        l = pe + delta + 1;
    }
    l2.min(last_line(e))
}

fn rot13(c: u32) -> u32 {
    if c >= b'a' as u32 && c <= b'z' as u32 {
        return b'a' as u32 + (c - b'a' as u32 + 13) % 26;
    }
    if c >= b'A' as u32 && c <= b'Z' as u32 {
        return b'A' as u32 + (c - b'A' as u32 + 13) % 26;
    }
    c
}

pub fn transform_span(e: &VimEngine, a: c_int, b: c_int, how: u32) {
    if b <= a {
        return;
    }
    let text = slice(e, a, b);
    let mut out = Vec::new();
    for mut c in chars(&text) {
        c = match how {
            0x75 => unichar_tolower(c), // u
            0x55 => unichar_toupper(c), // U
            0x3f => rot13(c),           // ?
            _ => {
                if unichar_isupper(c) {
                    unichar_tolower(c)
                } else if unichar_islower(c) {
                    unichar_toupper(c)
                } else {
                    c
                }
            }
        };
        push_char(&mut out, c);
    }
    if out != crate::glib::until_nul(&text) {
        let mut s = iter_at(e, a);
        let mut t = iter_at(e, b);
        delete(e, &mut s, &mut t);
        insert_text(e, &mut s, &out);
    }
}

// ---------------------------------------------------------------------------
// Operators
// ---------------------------------------------------------------------------

pub fn range_iters(e: &VimEngine, r: &VimRange) -> (It, It) {
    if r.ty == RegType::Line {
        let s = iter_line(e, r.line1);
        let t = if r.line2 >= last_line(e) { end_of(&e.buf) } else { iter_line(e, r.line2 + 1) };
        (s, t)
    } else {
        (iter_at(e, r.start), iter_at(e, r.end))
    }
}

fn block_text(e: &VimEngine, r: &VimRange) -> Vec<u8> {
    let mut out = Vec::new();
    for l in r.line1..=r.line2 {
        if let Some((a, b)) = block_line_span(e, l, r.vcol1, r.vcol2) {
            out.extend_from_slice(&a.slice(&b));
        }
        if l < r.line2 {
            out.push(b'\n');
        }
    }
    out
}

pub fn delete_block(e: &VimEngine, r: &VimRange) {
    let mut l = r.line2;
    while l >= r.line1 {
        if let Some((mut a, mut b)) = block_line_span(e, l, r.vcol1, r.vcol2) {
            delete(e, &mut a, &mut b);
        }
        l -= 1;
    }
}

pub fn yank_range(e: &VimEngine, r: &VimRange, reg: u32, kind: RegOp) {
    let text = if r.ty == RegType::Block {
        block_text(e, r)
    } else if r.ty == RegType::Line {
        lines_text(e, r.line1, r.line2.min(last_line(e)))
    } else {
        slice(e, r.start, r.end)
    };
    reg_set(e, reg, &text, r.ty, kind);
}

fn report_lines(e: &VimEngine, n: c_int, what: &[u8]) {
    if n > 2 {
        message(e, false, &vim_cat!(n.to_string(), b" lines ", what));
    }
}

/// Cursor on line1 at the block's first column
fn cursor_to_block(e: &VimEngine, r: &VimRange) {
    let mut it = iter_line(e, r.line1);
    set_vcol(&mut it, r.vcol1, e.opt.get().tabstop);
    set_cursor(e, &it);
}

/// Run operator op on range r
pub fn apply_operator(e: &VimEngine, cmd: &VimCmd, r: &mut VimRange, numbered: bool) {
    if cmd.op[0] == b'!' as u32 {
        return open_filter(e, cmd, r.line1, r.line2);
    }
    let (o0, o1) = (cmd.op[0], cmd.op[1]);
    let reg = cmd.reg;
    let (mut s, mut t) = range_iters(e, r);
    set_mark(e, b'[' as u32, &s);
    set_mark(e, b']' as u32, &t);
    let nlines = r.line2 - r.line1 + 1;
    let keep_off = cursor(e).off(); // gw
    if o0 != b'y' as u32 {
        // Undo comes back to the start of the range
        if r.ty == RegType::Block {
            cursor_to_block(e, r);
        } else {
            let it = iter_at(e, r.cursor);
            place_cursor(e, &it);
        }
    }

    if o0 == b'y' as u32 {
        yank_range(e, r, reg, RegOp::Yank);
        if r.ty == RegType::Block {
            cursor_to_block(e, r);
        } else if r.ty == RegType::Line {
            let it = iter_at(e, r.cursor);
            if !it.same(&cursor(e)) {
                set_cursor(e, &it);
                remember_column(e);
            }
        } else {
            set_cursor(e, &s);
            remember_column(e);
        }
        if r.ty == RegType::Block {
            message(e, false, &vim_cat!(b"block of ", nlines.to_string(), b" lines yanked"));
        } else if r.ty == RegType::Line {
            report_lines(e, nlines, b"yanked");
        }
        return;
    }
    if o0 == b'd' as u32 || o0 == b'c' as u32 {
        let change = o0 == b'c' as u32;
        if r.ty == RegType::Block {
            let some = |l| block_line_span(e, l, r.vcol1, r.vcol2).is_some_and(|(a, b)| !a.same(&b));
            if (r.line1..=r.line2).any(some) {
                yank_range(e, r, reg, RegOp::Delete);
            }
            delete_block(e, r);
            cursor_to_block(e, r);
            if change {
                e.blk_active.set(true);
                e.blk_first.set(r.line1);
                e.blk_last.set(r.line2);
                e.blk_vcol.set(r.vcol1);
                e.blk_append.set(false);
                e.blk_eol.set(false);
                e.blk_left.set(-1);
                start_insert(e, b'c' as u32, 1, VimMode::Insert);
            }
            return;
        }
        if r.ty == RegType::Line {
            if change {
                yank_range(e, r, reg, RegOp::Delete);
                let ind = if e.opt.get().autoindent { line_indent_text(e, r.line1) } else { Vec::new() };
                let mut a = iter_line(e, r.line1);
                let mut b = iter_line(e, r.line2.min(last_line(e)));
                line_end(&mut b);
                delete(e, &mut a, &mut b);
                insert_text(e, &mut a, &ind);
                e.ins_indented.set(!ind.is_empty());
                place_cursor(e, &a);
                start_insert(e, b'c' as u32, 1, VimMode::Insert);
            } else {
                delete_lines(e, r.line1, r.line2, reg, true);
                report_lines(e, nlines, b"fewer");
            }
            return;
        }
        let text = slice(e, r.start, r.end);
        let multi = text.contains(&b'\n');
        if text.is_empty() {
            // The registers stay
        } else if numbered && !multi && (reg == 0 || reg == b'"' as u32) {
            // %, n, `... deletes go to "1 even within a line
            reg_set(e, reg, &text, RegType::Char, RegOp::Delete);
            e.shared.regs.borrow_mut()[b'-' as usize].text = None;
            shift_numbered(e);
            reg_store(e, b'1' as u32, Some(&text), RegType::Char);
        } else {
            reg_set(e, reg, &text, RegType::Char, RegOp::Delete);
        }
        delete(e, &mut s, &mut t);
        set_mark(e, b'.' as u32, &s);
        place_cursor(e, &s);
        if change {
            start_insert(e, b'c' as u32, 1, VimMode::Insert);
        } else {
            clamp_cursor(e);
        }
        remember_column(e);
        return;
    }
    if o0 == b'<' as u32 || o0 == b'>' as u32 {
        let times = if cmd.kind == CmdKind::VisualOp { count1(cmd) } else { 1 };
        if r.ty == RegType::Block {
            for l in r.line1..=r.line2 {
                shift_block_line(e, l, r.vcol1, if o0 == b'>' as u32 { times } else { -times });
            }
            cursor_to_block(e, r);
            remember_column(e);
            return;
        }
        shift_lines(e, r.line1, r.line2, if o0 == b'>' as u32 { times } else { -times });
        set_cursor_line(e, r.line1, true);
        if nlines > 2 {
            let what = vim_cat!(
                nlines.to_string(),
                b" lines ",
                [o0 as u8],
                b"ed ",
                times.to_string(),
                b" time",
                if times > 1 { b"s".as_slice() } else { b"" }
            );
            message(e, false, &what);
        }
        return;
    }
    if o0 == b'=' as u32 {
        reindent_lines(e, r.line1, r.line2);
        set_cursor_line(e, r.line1, true);
        if nlines > 2 {
            message(e, false, &vim_cat!(nlines.to_string(), b" lines indented"));
        }
        return;
    }
    if o0 == b'g' as u32 && (o1 == b'~' as u32 || o1 == b'u' as u32 || o1 == b'U' as u32 || o1 == b'?' as u32) {
        if r.ty == RegType::Block {
            for l in r.line1..=r.line2 {
                if let Some((a, b)) = block_line_span(e, l, r.vcol1, r.vcol2) {
                    transform_span(e, a.off(), b.off(), o1);
                }
            }
            cursor_to_block(e, r);
        } else {
            let (a, b) = (s.off(), t.off());
            transform_span(e, a, b, o1);
            let mut it = iter_at(e, r.cursor);
            clamp_normal(&mut it);
            set_cursor(e, &it);
            remember_column(e);
        }
        return;
    }
    if o0 == b'g' as u32 && o1 == b'c' as u32 {
        let (mut a, mut b) = (iter_line(e, r.line1), iter_line(e, r.line2));
        line_end(&mut b);
        let text = a.slice(&b);
        let Some(new) = host(e).toggle_comment(&text) else {
            return message(e, true, b"The comments of this file are not known");
        };
        if new != text {
            delete(e, &mut a, &mut b);
            insert_text(e, &mut a, &new);
        }
        set_cursor_line(e, r.line1, true);
        return;
    }
    if o0 == b'g' as u32 && (o1 == b'q' as u32 || o1 == b'w' as u32) {
        let last = format_lines(e, r.line1, r.line2);
        if o1 == b'q' as u32 {
            set_cursor_line(e, last, true);
        } else {
            let mut it = iter_at(e, keep_off.min(char_count(e)));
            clamp_normal(&mut it);
            set_cursor(e, &it);
        }
    }
}

/// > and < of a block: the blanks at its left edge grow or shrink
fn shift_block_line(e: &VimEngine, line: c_int, col: c_int, amount: c_int) {
    let o = e.opt.get();
    let sw = if o.shiftwidth > 0 { o.shiftwidth } else { o.tabstop };
    let Some((mut s, _)) = block_line_span(e, line, col, col) else { return };
    if s.ends_line() {
        return;
    }
    let mut t = s;
    while !t.ends_line() && is_blank_char(t.ch()) {
        t.fwd();
    }
    let (from, to) = (vcol(&s, o.tabstop), vcol(&t, o.tabstop));
    let blanks = blanks_between(e, from, (to + amount.saturating_mul(sw)).max(from));
    delete(e, &mut s, &mut t);
    insert_text(e, &mut s, &blanks);
}

/// Blanks from a column to another: tabs too with 'noexpandtab'
fn blanks_between(e: &VimEngine, mut from: c_int, to: c_int) -> Vec<u8> {
    let (ts, et) = (e.opt.get().tabstop.max(1), e.opt.get().expandtab);
    let mut out = Vec::new();
    while !et && (from / ts + 1) * ts <= to {
        out.push(b'\t');
        from = (from / ts + 1) * ts;
    }
    out.resize(out.len() + (to - from).max(0) as usize, b' ');
    out
}

/// Range of an operator from the cursor to a motion
pub fn motion_range(e: &VimEngine, cmd: &VimCmd, m: &Motion, cursor_it: &It) -> VimRange {
    let (mut a, mut b) = (*cursor_it, m.pos);
    if a > b {
        std::mem::swap(&mut a, &mut b);
    }
    let mut linewise = m.linewise;
    let mut inclusive = m.inclusive;
    if cmd.force == b'V' as u32 {
        linewise = true;
    } else if cmd.force == b'v' as u32 {
        if linewise {
            linewise = false;
            inclusive = false;
        } else {
            inclusive = !inclusive;
        }
    }
    let mut r = VimRange { cursor: a.off(), ..VimRange::default() };
    if cmd.force == ctrl(b'v') {
        let ts = e.opt.get().tabstop;
        r.ty = RegType::Block;
        r.line1 = a.line();
        r.line2 = b.line();
        let (va, vb) = (vcol(cursor_it, ts), vcol(&m.pos, ts));
        r.vcol1 = va.min(vb);
        r.vcol2 = va.max(vb);
        if !inclusive && r.vcol2 > r.vcol1 {
            r.vcol2 -= 1;
        }
        return r;
    }
    if !linewise {
        if inclusive && !b.is_end() && !b.ends_line() {
            b.fwd();
        } else if inclusive && b.ends_line() && !b.is_end() && cmd.force == b'v' as u32 {
            b.fwd();
        }
        // An exclusive motion ending in column 0 stops at the previous line
        // end, and becomes linewise when it started before the text
        if !inclusive && cmd.force == 0 && b.starts_line() && b.line() > a.line() {
            let mut nb = a;
            first_nonblank(&mut nb);
            b.back();
            if a <= nb && cmd.key[0] != b'w' as u32 && cmd.key[0] != b'W' as u32 {
                linewise = true;
            }
        }
    }
    if linewise {
        r.ty = RegType::Line;
        r.line1 = a.line();
        r.line2 = b.line();
        r.start = iter_line(e, r.line1).off();
        let (_, t) = range_iters(e, &r);
        r.end = t.off();
    } else {
        r.ty = RegType::Char;
        r.start = a.off();
        r.end = b.off();
        r.line1 = a.line();
        r.line2 = b.line();
    }
    r
}

/// Operators that do something with an empty range too: c, and > < = gq gw gc,
/// which take whole lines
fn acts_on_lines(cmd: &VimCmd) -> bool {
    let is = |c: u32, set: &[u8]| set.iter().any(|&x| c == x as u32);
    is(cmd.op[0], b"c<>=!") || (cmd.op[0] == b'g' as u32 && is(cmd.op[1], b"qwc"))
}

pub fn exec_operator(e: &VimEngine, cmd: &VimCmd) {
    if let Some((mut r, numbered)) = operator_range(e, cmd) {
        apply_operator(e, cmd, &mut r, numbered);
    }
}

/// The text an operator takes, and whether its delete goes to "1 (None:
/// nothing to do, or a beep)
pub fn operator_range(e: &VimEngine, cmd_in: &VimCmd) -> Option<(VimRange, bool)> {
    let cmd = *cmd_in;
    let cur = cursor(e);
    let mut r = VimRange::default();
    let mut numbered = false;
    if cmd.key[0] == b'g' as u32 && (cmd.key[1] == b'n' as u32 || cmd.key[1] == b'N' as u32) {
        let Some(found) = match_range(e, cmd.key[1] == b'n' as u32) else {
            beep(e);
            return None;
        };
        r = found;
    } else if cmd.key[0] == b'i' as u32 || cmd.key[0] == b'a' as u32 {
        let (mut s, mut t) = (cur, cur);
        let mut lw = false;
        if !textobj(cmd.key[1], cmd.key[0] == b'a' as u32, count1(&cmd), &mut s, &mut t, &mut lw) || s > t {
            beep(e);
            return None;
        }
        r.start = s.off();
        r.end = t.off();
        r.cursor = r.start;
        r.line1 = s.line();
        let mut last = t;
        if t > s {
            last.back();
        }
        r.line2 = last.line();
        r.ty = if lw { RegType::Line } else { RegType::Char };
        if cmd.key[1] == b's' as u32 && t.starts_line() && t.line() > s.line() {
            // As a motion that stops at the start of a line
            let mut nb = s;
            first_nonblank(&mut nb);
            if s <= nb {
                r.ty = RegType::Line;
            } else {
                t.back();
                r.end = t.off();
            }
        }
        if cmd.key[1] == b'p' as u32 {
            // Lines, the empty last one too
            r.line2 = paragraph_lines(cmd.key[0] == b'a' as u32, count1(&cmd), &cur, &cur).1;
        } else if lw && t.is_end() && !t.starts_line() {
            r.line2 = t.line();
        }
        if r.start == r.end && !acts_on_lines(&cmd) {
            return None;
        }
    } else if cmd.op[0] == b'c' as u32
        && (cmd.key[0] == b'w' as u32 || cmd.key[0] == b'W' as u32)
        && cmd.key[1] == 0
        && !cur.ends_line()
        && !is_blank_char(cur.ch())
    {
        // cw / cW on a word act like ce / cE
        let mut p = cur;
        let n = count1(&cmd);
        let big = cmd.key[0] == b'W' as u32;
        // On the last character of a word, the first step stays there
        let mut next = p;
        next.fwd();
        let at_end = next.ends_line() || char_class(next.ch(), big) != char_class(p.ch(), big);
        if !at_end || n > 1 {
            word_end(&mut p, if at_end { n - 1 } else { n }, big);
        }
        let m = Motion { pos: p, inclusive: true, ..Motion::new(&p) };
        r = motion_range(e, &cmd, &m, &cur);
    } else {
        let Some(m) = do_motion(e, &cmd, true, &cur) else {
            beep(e);
            return None;
        };
        if m.jump {
            push_jump(e);
        }
        numbered = m.numbered;
        r = motion_range(e, &cmd, &m, &cur);
        if !m.linewise && !m.inclusive && r.ty == RegType::Char && r.start == r.end && !acts_on_lines(&cmd) {
            if cmd.op[0] == b'y' as u32 {
                reg_set(e, cmd.reg, b"", RegType::Char, RegOp::Yank);
            }
            return None;
        }
    }
    Some((r, numbered))
}

/// dd, 3>>, gUU... false: 2dd on the last line does nothing
pub fn exec_operator_lines(e: &VimEngine, cmd: &VimCmd) -> bool {
    let cur = cursor(e);
    let line = cur.line();
    let n = count1(cmd);
    let last = last_line(e);
    if n > 1 && line >= last {
        beep(e);
        return false;
    }
    let mut r =
        VimRange { ty: RegType::Line, line1: line, line2: line.saturating_add(n - 1).min(last), ..VimRange::default() };
    let mut nb = cur;
    first_nonblank(&mut nb);
    r.cursor = if cmd.op[0] == b'y' as u32 { cur.off() } else { cur.off().min(nb.off()) };
    let (s, t) = range_iters(e, &r);
    r.start = s.off();
    r.end = t.off();
    apply_operator(e, cmd, &mut r, false);
    true
}
