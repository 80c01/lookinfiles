//! Vim engine: line operations shared with Ex commands, and the operators
//! (d c y > < = gq g~ ...) over a motion or a Visual range (vim_engine_ops.c)

#![forbid(unsafe_code)]

use super::vim_engine::*;
use super::vim_text::{unichar_islower, unichar_isupper, unichar_tolower, unichar_toupper};
use super::vim_engine_insert::start_insert;
use super::vim_engine_motions::{do_motion, Motion};
use super::vim_engine_visual::block_line_span;
use super::vim_keys::ctrl;
use super::vim_motion::{char_class, clamp_normal, first_nonblank, line_end, line_indent, line_is_blank, line_is_empty, set_vcol, vcol, word_end};
use super::vim_motion_textobj::textobj;
use super::vim_parse::VimCmd;
use super::vim_text::{buf_slice, end_of, push_char, strlen, It};
use crate::vim_cat;
use std::ffi::c_int;

// ---------------------------------------------------------------------------
// Line operations shared with Ex commands
// ---------------------------------------------------------------------------

/// Text of lines l1..l2 with a final newline (register format)
///
/// # Safety (every function)
/// `e` is a live engine.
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
        reg_set(e, reg, &text, REG_LINE, REG_DELETE);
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
    let mut cursor_it = It::zero();
    let mut moved = false;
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
        cursor_it = iter_at(e, pos);
        if !add_space && cursor_it.ends_line() && !cursor_it.starts_line() {
            cursor_it.back();
        }
        moved = true;
    }
    if moved {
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
            for _ in 0..ind {
                line.push(b' ');
            }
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

/// gq : wrap the paragraphs of lines l1..l2 at textwidth; returns the last line
fn format_lines(e: &VimEngine, l1: c_int, mut l2: c_int) -> c_int {
    let width = if e.opt.get().textwidth > 0 { e.opt.get().textwidth } else { 79 };
    let mut l = l1;
    while l <= l2 && l <= last_line(e) {
        if line_is_blank(&e.buf, l) {
            l += 1;
            continue;
        }
        let mut pe = l;
        while pe < l2 && !line_is_blank(&e.buf, pe + 1) {
            pe += 1;
        }
        let indent = line_indent_text(e, l);
        let ind_w = line_indent(&e.buf, l, e.opt.get().tabstop);
        let mut words = Vec::new();
        for i in l..=pe {
            let t = line_text(e, i);
            if !words.is_empty() {
                words.push(b' ');
            }
            words.extend_from_slice(&t);
        }
        let stripped = super::vim_text::gstring(crate::glib::strip(&words));
        let parts = gtk4::glib::Regex::split_simple("[ \\t]+", stripped, gtk4::glib::RegexCompileFlags::DEFAULT, gtk4::glib::RegexMatchFlags::DEFAULT);
        let parts_v: Vec<&[u8]> = parts.iter().map(|p| p.as_str().as_bytes()).collect();
        let mut out = Vec::new();
        let mut col = 0;
        let mut nlines = 1;
        for part in &parts_v {
            if part.is_empty() {
                continue;
            }
            let wl = strlen(part) as c_int;
            if col == 0 {
                out.extend_from_slice(&indent);
                out.extend_from_slice(part);
                col = ind_w + wl;
            } else if col + 1 + wl > width {
                out.push(b'\n');
                out.extend_from_slice(&indent);
                out.extend_from_slice(part);
                col = ind_w + wl;
                nlines += 1;
            } else {
                out.push(b' ');
                out.extend_from_slice(part);
                col += 1 + wl;
            }
        }
        let mut s = iter_line(e, l);
        let mut t = iter_line(e, pe);
        line_end(&mut t);
        delete(e, &mut s, &mut t);
        insert_text(e, &mut s, &out);
        let delta = nlines - (pe - l + 1);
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
            0x3f => rot13(c),                   // ?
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
    if r.ty == REG_LINE {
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

pub fn yank_range(e: &VimEngine, r: &VimRange, reg: u32, kind: c_int) {
    let text = if r.ty == REG_BLOCK {
        block_text(e, r)
    } else if r.ty == REG_LINE {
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
    let (o0, o1) = (cmd.op[0], cmd.op[1]);
    let reg = cmd.reg;
    let (mut s, mut t) = range_iters(e, r);
    set_mark(e, b'[' as u32, &s);
    set_mark(e, b']' as u32, &t);
    let nlines = r.line2 - r.line1 + 1;

    if o0 == b'y' as u32 {
        yank_range(e, r, reg, REG_YANK);
        if r.ty == REG_BLOCK {
            cursor_to_block(e, r);
        } else if r.ty == REG_LINE {
            if cursor_line(e) > r.line1 {
                let mut it = iter_line(e, r.line1);
                set_vcol(&mut it, e.curswant.get(), e.opt.get().tabstop);
                set_cursor(e, &it);
            }
        } else {
            set_cursor(e, &s);
        }
        if r.ty == REG_BLOCK {
            message(e, false, &vim_cat!(b"block of ", nlines.to_string(), b" lines yanked"));
        } else if r.ty == REG_LINE {
            report_lines(e, nlines, b"yanked");
        }
        return;
    }
    if o0 == b'd' as u32 || o0 == b'c' as u32 {
        let change = o0 == b'c' as u32;
        if r.ty == REG_BLOCK {
            yank_range(e, r, reg, REG_DELETE);
            delete_block(e, r);
            cursor_to_block(e, r);
            if change {
                e.blk_active.set(true);
                e.blk_first.set(r.line1);
                e.blk_last.set(r.line2);
                e.blk_vcol.set(r.vcol1);
                e.blk_append.set(false);
                e.blk_eol.set(false);
                start_insert(e, b'c' as u32, 1, MODE_INSERT);
            }
            return;
        }
        if r.ty == REG_LINE {
            if change {
                yank_range(e, r, reg, REG_DELETE);
                let ind = if e.opt.get().autoindent != 0 { line_indent_text(e, r.line1) } else { Vec::new() };
                let mut a = iter_line(e, r.line1);
                let mut b = iter_line(e, r.line2.min(last_line(e)));
                line_end(&mut b);
                delete(e, &mut a, &mut b);
                insert_text(e, &mut a, &ind);
                place_cursor(e, &a);
                start_insert(e, b'c' as u32, 1, MODE_INSERT);
            } else {
                delete_lines(e, r.line1, r.line2, reg, true);
                report_lines(e, nlines, b"fewer");
            }
            return;
        }
        let text = slice(e, r.start, r.end);
        let multi = text.contains(&b'\n');
        if numbered && !multi && (reg == 0 || reg == b'"' as u32) {
            // %, n, `... deletes go to "1 even within a line
            reg_set(e, reg, &text, REG_CHAR, REG_DELETE);
            e.regs.borrow_mut()[b'-' as usize].text = None;
            shift_numbered(e);
            reg_store(e, b'1' as u32, Some(&text), REG_CHAR);
        } else {
            reg_set(e, reg, &text, REG_CHAR, REG_DELETE);
        }
        delete(e, &mut s, &mut t);
        set_mark(e, b'.' as u32, &s);
        place_cursor(e, &s);
        if change {
            start_insert(e, b'c' as u32, 1, MODE_INSERT);
        } else {
            clamp_cursor(e);
        }
        remember_column(e);
        return;
    }
    if o0 == b'<' as u32 || o0 == b'>' as u32 {
        let times = if cmd.kind == CMD_VISUAL_OP { count1(cmd) } else { 1 };
        shift_lines(e, r.line1, r.line2, if o0 == b'>' as u32 { times } else { -times });
        set_cursor_line(e, r.line1, true);
        if nlines > 2 {
            let what = vim_cat!(nlines.to_string(), b" lines ", [o0 as u8], b"ed ", times.to_string(), b" time", if times > 1 { b"s".as_slice() } else { b"" });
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
        if r.ty == REG_BLOCK {
            for l in r.line1..=r.line2 {
                if let Some((a, b)) = block_line_span(e, l, r.vcol1, r.vcol2) {
                    transform_span(e, a.off(), b.off(), o1);
                }
            }
            cursor_to_block(e, r);
        } else {
            let (a, b) = (s.off(), t.off());
            let keep_off = cursor(e).off();
            transform_span(e, a, b, o1);
            // g~~ keeps the cursor; g~motion goes to the start
            let mut it = iter_at(e, if cmd.kind == CMD_OPERATOR_LINES { keep_off } else { a });
            clamp_normal(&mut it);
            set_cursor(e, &it);
        }
        return;
    }
    if o0 == b'g' as u32 && (o1 == b'q' as u32 || o1 == b'w' as u32) {
        let keep_off = cursor(e).off();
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

/// Range of an operator from the cursor to a motion
pub fn motion_range(e: &VimEngine, cmd: &VimCmd, m: &Motion, cursor_it: &It) -> VimRange {
    let (mut a, mut b) = (*cursor_it, m.pos);
    if a.cmp(&b) > 0 {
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
    let mut r = VimRange::default();
    if cmd.force == ctrl(b'v') {
        let ts = e.opt.get().tabstop;
        r.ty = REG_BLOCK;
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
        if !inclusive && cmd.force == 0 && b.starts_line() && b.line() > a.line() && !b.is_end() {
            let mut nb = a;
            first_nonblank(&mut nb);
            b.back();
            if a.cmp(&nb) <= 0 && cmd.key[0] != b'w' as u32 && cmd.key[0] != b'W' as u32 {
                linewise = true;
            }
        }
    }
    if linewise {
        r.ty = REG_LINE;
        r.line1 = a.line();
        r.line2 = b.line();
        r.start = iter_line(e, r.line1).off();
        let (_, t) = range_iters(e, &r);
        r.end = t.off();
    } else {
        r.ty = REG_CHAR;
        r.start = a.off();
        r.end = b.off();
        r.line1 = a.line();
        r.line2 = b.line();
    }
    r
}

pub fn exec_operator(e: &VimEngine, cmd_in: &VimCmd) {
    let cmd = *cmd_in;
    let cur = cursor(e);
    let mut r = VimRange::default();
    let mut numbered = false;
    if cmd.key[0] == b'i' as u32 || cmd.key[0] == b'a' as u32 {
        let (mut s, mut t) = (cur, cur);
        let mut lw = false;
        if !textobj(cmd.key[1], cmd.key[0] == b'a' as u32, count1(&cmd), &mut s, &mut t, &mut lw) || s.cmp(&t) > 0 {
            beep(e);
            return;
        }
        r.start = s.off();
        r.end = t.off();
        r.line1 = s.line();
        let mut last = t;
        if t.cmp(&s) > 0 {
            last.back();
        }
        r.line2 = last.line();
        r.ty = if lw { REG_LINE } else { REG_CHAR };
        if lw && t.is_end() && !t.starts_line() {
            r.line2 = t.line();
        }
        if r.start == r.end && cmd.op[0] != b'c' as u32 {
            return;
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
            return;
        };
        if m.jump {
            push_jump(e);
        }
        numbered = m.numbered;
        r = motion_range(e, &cmd, &m, &cur);
        if !m.linewise && !m.inclusive && r.ty == REG_CHAR && r.start == r.end && cmd.op[0] != b'c' as u32 {
            return;
        }
    }
    apply_operator(e, &cmd, &mut r, numbered);
}

pub fn exec_operator_lines(e: &VimEngine, cmd: &VimCmd) {
    let line = cursor_line(e);
    let mut n = count1(cmd);
    let last = last_line(e);
    if line + n - 1 > last && cmd.op[0] != b'd' as u32 && cmd.op[0] != b'y' as u32 && cmd.op[0] != b'c' as u32 {
        n = last - line + 1;
    }
    let mut r = VimRange { ty: REG_LINE, line1: line, line2: (line + n - 1).min(last), ..VimRange::default() };
    let (s, t) = range_iters(e, &r);
    r.start = s.off();
    r.end = t.off();
    apply_operator(e, cmd, &mut r, false);
}
