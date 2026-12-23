//! Vim engine: put, and the Normal mode commands (vim_engine_normal.c)

#![forbid(unsafe_code)]

use super::vim_engine::*;
use super::vim_engine_goto::{goto_alternate, goto_change, goto_file};
use gtk4::prelude::*;
use super::vim_text::{unichar_isspace, unichar_tolower};
use super::vim_engine_ex::{cmdline_open, substitute_repeat, word_under_cursor};
use super::vim_engine_ex_cmds::ex_line;
use super::vim_engine_insert::{clamp_int, insert_newline, open_line, start_insert};
use super::vim_engine_map::{map_timeout, show_cmdline};
use super::vim_engine_ops::{delete_block, delete_lines, exec_operator, exec_operator_lines, join_lines, put_lines, range_iters, transform_span, yank_range};
use super::vim_engine_visual::{select_match, enter_visual, exit_visual, reselect_visual, update_visual, visual_range};
use super::vim_keys::{ctrl, KEY_CR, KEY_ESC, KEY_NL, KEY_TAB};
use super::vim_motion::{clamp_normal, first_nonblank, line_end, set_vcol, vcol, vcol_end};
use super::vim_parse::VimCmd;
use super::vim_text::{get_char, next, push_char, start_of, strlen, It};
use crate::glib::{ascii_strtoll, ascii_strtoull, until_nul};
use crate::vim_cat;
use std::ffi::c_int;

const fn k(c: u8) -> u32 {
    c as u32
}

// ---------------------------------------------------------------------------
// Put
// ---------------------------------------------------------------------------

fn put_register(e: &VimEngine, reg: u32, mut count: c_int, before: bool, gp: bool) {
    let Some((text, ty)) = reg_get(e, reg) else {
        let name: Vec<u8> = if reg == 0 { b"\"".to_vec() } else { crate::glib::until_nul(&[reg as u8]).to_vec() };
        message(e, true, &vim_cat!(b"E353: Nothing in register ", name));
        return;
    };
    if count < 1 {
        count = 1;
    }
    let cur = cursor(e);
    let ts = e.opt.get().tabstop;
    if ty == REG_LINE {
        let mut all = Vec::new();
        for _ in 0..count {
            all.extend_from_slice(&text);
        }
        if !all.ends_with(b"\n") {
            all.push(b'\n');
        }
        let line = cur.line();
        let first = if before { line } else { line + 1 };
        put_lines(e, if before { line - 1 } else { line }, &all);
        let nl = all.iter().filter(|&&c| c == b'\n').count() as c_int;
        let a = iter_line(e, first);
        set_mark(e, b'[' as u32, &a);
        let b = iter_line(e, first + nl - 1);
        set_mark(e, b']' as u32, &b);
        if gp {
            set_cursor_line(e, first + nl, false);
        } else {
            set_cursor_line(e, first, true);
        }
        if nl > 2 {
            message(e, false, &vim_cat!(nl.to_string(), b" more lines"));
        }
    } else if ty == REG_BLOCK {
        let rows: Vec<&[u8]> = text.split(|&c| c == b'\n').collect();
        let mut vc = vcol(&cur, ts);
        if !before && !cur.ends_line() {
            vc = vcol_end(&cur, ts);
        }
        let line = cur.line();
        let width = rows.iter().map(|r| strlen(r) as c_int).max().unwrap_or(0).max(0);
        for (i, row) in rows.iter().enumerate() {
            let l = line + i as c_int;
            if l > last_line(e) {
                let mut end = super::vim_text::end_of(&e.buf);
                insert_text(e, &mut end, b"\n");
            }
            let mut it = iter_line(e, l);
            set_vcol(&mut it, vc, ts);
            let v = vcol(&it, ts);
            let mut piece = Vec::new();
            for _ in v..vc {
                piece.push(b' ');
            }
            for c in 0..count {
                piece.extend_from_slice(row);
                if !it.ends_line() || c < count - 1 {
                    for _ in strlen(row) as c_int..width {
                        piece.push(b' ');
                    }
                }
            }
            if it.ends_line() {
                let mut end = piece.len();
                while end > 0 && crate::glib::is_space(piece[end - 1]) {
                    end -= 1;
                }
                piece.truncate(end);
            }
            insert_text(e, &mut it, &piece);
        }
        let mut it = iter_line(e, line);
        set_vcol(&mut it, vc, ts);
        clamp_normal(&mut it);
        set_cursor(e, &it);
    } else {
        let mut all = Vec::new();
        for _ in 0..count {
            all.extend_from_slice(&text);
        }
        let mut at = cur;
        if !before && !at.ends_line() {
            at.fwd();
        }
        if all.is_empty() {
            return;
        }
        let start = at.off();
        insert_text(e, &mut at, &all);
        let end = at.off();
        let a = iter_at(e, start);
        let b = iter_at(e, if end > start { end - 1 } else { end });
        set_mark(e, b'[' as u32, &a);
        set_mark(e, b']' as u32, &b);
        let mut c = if gp {
            iter_at(e, end)
        } else if all.contains(&b'\n') {
            a
        } else {
            b
        };
        if !gp {
            clamp_normal(&mut c);
        }
        set_cursor(e, &c);
        remember_column(e);
    }
}

/// Visual p / P: replace the selection with a register
pub fn put_over_selection(e: &VimEngine, reg: u32, count: c_int, keep_register: bool) {
    let Some((text, ty)) = reg_get(e, reg) else {
        exit_visual(e);
        message(e, true, b"E353: Nothing in register");
        return;
    };
    let vr = visual_range(e);
    exit_visual(e);
    let (mut s, mut t) = range_iters(e, &vr);
    // The replaced text goes to the unnamed register (not with P)
    if vr.ty == REG_LINE {
        if !keep_register {
            yank_range(e, &vr, 0, REG_DELETE);
        }
        let line = vr.line1;
        let at_end = vr.line2 >= last_line(e);
        delete_lines(e, vr.line1, vr.line2, b'_' as u32, false);
        let lines = if ty == REG_LINE { text.clone() } else { vim_cat!(text, b"\n") };
        let mut all = Vec::new();
        for _ in 0..count.max(1) {
            all.extend_from_slice(&lines);
        }
        if char_count(e) == 0 {
            let mut it = start_of(&e.buf);
            all.pop();
            insert_text(e, &mut it, &all);
        } else {
            put_lines(e, if at_end && line > last_line(e) { last_line(e) } else { line - 1 }, &all);
        }
        set_cursor_line(e, line, true);
    } else if vr.ty == REG_BLOCK {
        if !keep_register {
            yank_range(e, &vr, 0, REG_DELETE);
        }
        delete_block(e, &vr);
        if ty == REG_LINE {
            // Lines go below the block
            let it = iter_line(e, vr.line2);
            place_cursor(e, &it);
            reg_store(e, 1, Some(&text), ty);
            put_register(e, 1, count, false, false);
            reg_store(e, 1, None, REG_CHAR);
            return;
        }
        let mut it = iter_line(e, vr.line1);
        set_vcol(&mut it, vr.vcol1, e.opt.get().tabstop);
        place_cursor(e, &it);
        // Put through a scratch slot so the unnamed register keeps the deleted block
        reg_store(e, 1, Some(&text), ty);
        put_register(e, 1, count, true, false);
        reg_store(e, 1, None, REG_CHAR);
    } else {
        if !keep_register {
            yank_range(e, &vr, 0, REG_DELETE);
        }
        delete(e, &mut s, &mut t);
        place_cursor(e, &s);
        if ty == REG_LINE {
            insert_text(e, &mut s, &vim_cat!(b"\n", text));
            set_cursor_line(e, vr.line1 + 1, true);
        } else {
            let mut all = Vec::new();
            for _ in 0..count.max(1) {
                all.extend_from_slice(&text);
            }
            let start = s.off();
            insert_text(e, &mut s, &all);
            let mut c = iter_at(e, if s.off() > start { s.off() - 1 } else { start });
            clamp_normal(&mut c);
            set_cursor(e, &c);
        }
    }
}

// ---------------------------------------------------------------------------
// Normal mode commands
// ---------------------------------------------------------------------------

fn replace_chars(e: &VimEngine, count: c_int, c: u32) -> bool {
    let mut s = cursor(e);
    let mut t = s;
    for _ in 0..count {
        if t.ends_line() {
            return false;
        }
        t.fwd();
    }
    if c == KEY_CR || c == KEY_NL {
        delete(e, &mut s, &mut t);
        place_cursor(e, &s);
        insert_newline(e, true);
        return true;
    }
    let ch = utf8(c);
    let mut rep = Vec::new();
    for _ in 0..count {
        rep.extend_from_slice(crate::glib::until_nul(&ch));
    }
    let start = s.off();
    delete(e, &mut s, &mut t);
    insert_text(e, &mut s, &rep);
    let c2 = iter_at(e, start + count - 1);
    set_cursor(e, &c2);
    true
}

// g_ascii_is*() take a gchar: a code point is cut to its low byte
fn is_xdigit(c: u32) -> bool {
    (c as u8).is_ascii_hexdigit()
}

fn is_digit(c: u32) -> bool {
    (c as u8).is_ascii_digit()
}

/// Ctrl-A / Ctrl-X on the number at or after the cursor, in [from, limit)
pub fn increment_at(e: &VimEngine, from: &mut It, limit_off: c_int, delta: i64) -> bool {
    let mut p = *from;
    // Back to the start of a number the cursor is in
    while !p.starts_line() {
        let mut prev = p;
        prev.back();
        let c = prev.ch();
        if !is_xdigit(c) && c != k(b'x') && c != k(b'X') {
            break;
        }
        if !is_digit(p.ch()) && !is_xdigit(p.ch()) {
            break;
        }
        p = prev;
    }
    while !p.ends_line() && p.off() < limit_off && !is_digit(p.ch()) {
        p.fwd();
    }
    if p.ends_line() || p.off() >= limit_off {
        return false;
    }
    let mut s = p;
    let mut t = p;
    let mut hex = false;
    if p.ch() == k(b'0') {
        let mut x = p;
        x.fwd();
        let xc = x.ch();
        let mut d = x;
        d.fwd();
        if (xc == k(b'x') || xc == k(b'X')) && is_xdigit(d.ch()) {
            hex = true;
            t = d;
        }
    }
    if hex {
        while !t.ends_line() && is_xdigit(t.ch()) {
            t.fwd();
        }
    } else {
        while !t.ends_line() && is_digit(t.ch()) {
            t.fwd();
        }
        let mut minus = s;
        if !minus.starts_line() && minus.back() && minus.ch() == k(b'-') {
            s = minus;
        }
    }
    let text = s.slice(&t);
    let out: Vec<u8> = if hex {
        let digits = &text[2..];
        let (v, _) = ascii_strtoull(digits, 16);
        let v = v.wrapping_add(delta as u64);
        let upper = digits.iter().any(|&q| (b'A'..=b'F').contains(&q));
        let w = digits.len();
        let num = if upper { format!("{v:0w$X}") } else { format!("{v:0w$x}") };
        vim_cat!(&text[..2], num)
    } else {
        let (v, _) = ascii_strtoll(&text);
        let neg = text[0] == b'-';
        let digits = if neg { &text[1..] } else { &text[..] };
        let width = if digits[0] == b'0' && digits.len() > 1 { digits.len() } else { 0 };
        let v = v.wrapping_add(delta);
        if width > 0 {
            let abs = if v < 0 { v.wrapping_neg() } else { v };
            vim_cat!(if v < 0 { b"-".as_slice() } else { b"" }, format!("{abs:0width$}"))
        } else {
            v.to_string().into_bytes()
        }
    };
    let start = s.off();
    delete(e, &mut s, &mut t);
    insert_text(e, &mut s, &out);
    *from = iter_at(e, start + strlen(&out) as c_int - 1);
    true
}

pub fn scroll_page(e: &VimEngine, kk: u32, count: c_int) {
    let (known, first, last) = host_visible_lines(e, 0, last_line(e));
    let page = (last - first + 1).max(1);
    let line = cursor_line(e);
    let mut target = line;
    let mut scroll = 0;
    if kk == ctrl(b'd') {
        scroll = if count > 0 { count } else { page / 2 };
        target = line + scroll;
    } else if kk == ctrl(b'u') {
        scroll = -(if count > 0 { count } else { page / 2 });
        target = line + scroll;
    } else if kk == ctrl(b'f') {
        scroll = (page - 2).max(1) * count.max(1);
        target = first + scroll;
    } else if kk == ctrl(b'b') {
        scroll = -(page - 2).max(1) * count.max(1);
        target = last + scroll;
    } else if kk == ctrl(b'e') {
        scroll = count.max(1);
        target = line.max(first + scroll);
    } else if kk == ctrl(b'y') {
        scroll = -count.max(1);
        target = line.min(last + scroll);
    }
    host(e).scroll(SCROLL_LINES, scroll);
    if !known && (kk == ctrl(b'e') || kk == ctrl(b'y')) {
        return;
    }
    target = clamp_int(target, 0, last_line(e));
    if target != line {
        let mut it = iter_line(e, target);
        if kk == ctrl(b'e') || kk == ctrl(b'y') {
            set_vcol(&mut it, e.curswant.get(), e.opt.get().tabstop);
        } else {
            first_nonblank(&mut it);
        }
        clamp_normal(&mut it);
        place_cursor(e, &it);
        if is_visual(e.mode.get()) {
            update_visual(e);
        }
    }
}

/// Apply one undo step backward (undo) or forward (redo); returns where the
/// cursor goes: where it was before the change if that is near the text
/// changed, else the first line changed
fn apply_undo_step(e: &VimEngine, idx: usize, redo: bool) -> It {
    let mut first = c_int::MAX;
    let mut lines = 0;
    e.undoing.set(true);
    e.self_edit.set(e.self_edit.get() + 1);
    let n = e.undo_steps.borrow()[idx].ops.len();
    for kk in 0..n {
        // Copied out: the buffer's handlers run while the step is applied
        let (op_insert, offset, chars, text) = {
            let steps = e.undo_steps.borrow();
            let op = &steps[idx].ops[if redo { kk } else { n - 1 - kk }];
            (op.insert, op.offset, op.chars, String::from_utf8_lossy(until_nul(&op.text)).into_owned())
        };
        let insert = if redo { op_insert } else { !op_insert };
        let mut a = iter_at(e, offset);
        if insert {
            lines += text.matches('\n').count() as c_int;
            e.buf.insert(&mut a.0, &text);
        } else {
            let mut b = iter_at(e, offset + chars);
            e.buf.delete(&mut a.0, &mut b.0);
        }
        first = first.min(offset);
    }
    e.self_edit.set(e.self_edit.get() - 1);
    e.undoing.set(false);
    let top = iter_at(e, first).line();
    let (line, col) = e.undo_steps.borrow()[idx].cursor;
    if line >= top - 1 && line <= top + lines + 1 && line <= last_line(e) {
        let mut it = iter_line(e, line);
        let mut end = it;
        line_end(&mut end);
        it.set_line_off(col.min(end.line_off()));
        return it;
    }
    let mut it = iter_line(e, top);
    first_nonblank(&mut it);
    it
}

fn undo_redo(e: &VimEngine, count: c_int, redo: bool) {
    end_change(e);
    undo_close_step(e);
    let mut done = 0;
    let mut cur = cursor(e);
    begin_user_action(e);
    for _ in 0..count {
        if if redo { e.undo_pos.get() >= e.undo_steps.borrow().len() as c_int } else { e.undo_pos.get() <= 0 } {
            break;
        }
        let idx = if redo { e.undo_pos.get() } else { e.undo_pos.get() - 1 } as usize;
        cur = apply_undo_step(e, idx, redo);
        e.undo_pos.set(e.undo_pos.get() + if redo { 1 } else { -1 });
        done += 1;
    }
    end_user_action(e);
    if done > 0 {
        e.undoing.set(true);
        e.buf.set_modified(e.undo_pos.get() != e.saved_pos.get());
        e.undoing.set(false);
        let mut it = cur;
        clamp_normal(&mut it);
        place_cursor(e, &it);
        remember_column(e);
        set_mark(e, b'.' as u32, &it);
        let msg = vim_cat!(
            done.to_string(),
            b" change",
            if done > 1 { b"s".as_slice() } else { b"" },
            b"; ",
            if redo { b"after".as_slice() } else { b"before" },
            b" #",
            e.undo_pos.get().to_string()
        );
        message(e, false, &msg);
    } else {
        message(e, true, if redo { b"Already at newest change" } else { b"Already at oldest change" });
    }
}

fn file_info(e: &VimEngine) {
    let name = host_file_name(e);
    let lines = last_line(e) + 1;
    let line = cursor_line(e) + 1;
    let msg = vim_cat!(
        b"\"",
        name.as_deref().unwrap_or(b"[No Name]"),
        b"\"",
        if modified(e) { b" [Modified]".as_slice() } else { b"" },
        b" ",
        lines.to_string(),
        b" line",
        if lines == 1 { b"".as_slice() } else { b"s" },
        b" --",
        (line * 100 / lines.max(1)).to_string(),
        b"%--"
    );
    message(e, false, &msg);
}

fn word_count(e: &VimEngine) {
    let (s, t) = bounds(e);
    let cur = cursor(e);
    let mut text = s.slice(&t);
    // gtk_text_buffer_get_slice(..., TRUE): the same as the iterators' slice
    text.push(0);
    let (mut words, mut word_at) = (0, 0);
    let mut inw = false;
    let mut idx: c_int = 0;
    let cur_off = cur.off();
    let mut i = 0;
    while text[i] != 0 {
        let space = unichar_isspace(get_char(&text, i));
        if !space && !inw {
            words += 1;
            if idx <= cur_off {
                word_at = words;
            }
        }
        inw = !space;
        i = next(&text, i);
        idx += 1;
    }
    let mut le = cur;
    line_end(&mut le);
    let msg = vim_cat!(
        b"Col ",
        (cur.line_off() + 1).to_string(),
        b" of ",
        le.line_off().to_string(),
        b"; Line ",
        (cur.line() + 1).to_string(),
        b" of ",
        (last_line(e) + 1).to_string(),
        b"; Word ",
        word_at.to_string(),
        b" of ",
        words.to_string(),
        b"; Char ",
        (cur_off + 1).to_string(),
        b" of ",
        idx.to_string()
    );
    message(e, false, &msg);
}

fn show_char_info(e: &VimEngine, as_utf8: bool) {
    let cur = cursor(e);
    if cur.ends_line() {
        message(e, false, b"NUL");
        return;
    }
    let c = cur.ch();
    let buf = utf8(c);
    if as_utf8 {
        let mut s = Vec::new();
        for (i, b) in buf.iter().enumerate() {
            if i > 0 {
                s.push(b' ');
            }
            s.extend_from_slice(format!("{b:02x}").as_bytes());
        }
        message(e, false, &s);
    } else {
        let msg = vim_cat!(b"<", crate::glib::until_nul(&buf), b"> ", c.to_string(), format!(", Hex {c:04x}, Oct {c:o}"));
        message(e, false, &msg);
    }
}

pub fn start_recording_dot(e: &VimEngine, cmd: &VimCmd, extra: Option<&[u8]>) {
    let mut s = Vec::new();
    let add = |s: &mut Vec<u8>, c: u32| {
        if c != 0 {
            push_char(s, c);
        }
    };
    if cmd.kind == CMD_OPERATOR || cmd.kind == CMD_OPERATOR_LINES {
        add(&mut s, cmd.op[0]);
        add(&mut s, cmd.op[1]);
        add(&mut s, cmd.force);
        if cmd.kind == CMD_OPERATOR_LINES {
            push_char(&mut s, if cmd.op[1] != 0 { cmd.op[1] } else { cmd.op[0] });
        }
    }
    if cmd.kind != CMD_OPERATOR_LINES {
        add(&mut s, cmd.key[0]);
        add(&mut s, cmd.key[1]);
        add(&mut s, cmd.arg);
    }
    if let Some(x) = extra {
        s.extend_from_slice(crate::glib::until_nul(x));
    }
    if is_insert(e.mode.get()) {
        *e.dot_pending.borrow_mut() = Some(s);
        e.dot_pending_visual.set(false);
    } else {
        *e.shared.dot.borrow_mut() = crate::glib::until_nul(&s).to_vec();
        e.shared.dot_visual.set(false);
    }
    e.shared.dot_count.set(cmd.count);
    e.shared.dot_reg.set(cmd.reg);
}

fn exec_dot(e: &VimEngine, count: c_int) {
    if e.shared.dot.borrow().is_empty() {
        beep(e);
        return;
    }
    let keys = e.shared.dot.borrow().clone();
    if e.shared.dot_visual.get() {
        // Same size of selection, from the cursor
        let cur = cursor(e);
        let m = e.shared.dot_vis_mode.get();
        enter_visual(e, m);
        let mut end = cur;
        if m == MODE_VISUAL && e.shared.dot_vis_lines.get() == 0 {
            let mut i = 1;
            while i < e.shared.dot_vis_cols.get() && !end.ends_line() {
                end.fwd();
                i += 1;
            }
        } else {
            let line = (cur.line() + e.shared.dot_vis_lines.get()).min(last_line(e));
            end = iter_line(e, line);
            if m == MODE_VISUAL {
                let mut le = end;
                line_end(&mut le);
                end.set_line_off(e.shared.dot_vis_cols.get().min(le.line_off()));
            } else if m == MODE_VISUAL_BLOCK {
                set_vcol(&mut end, vcol(&cur, e.opt.get().tabstop) + e.shared.dot_vis_cols.get() - 1, e.opt.get().tabstop);
            }
        }
        place_cursor(e, &end);
        update_visual(e);
        let (dv, dm, dl, dc) = (e.shared.dot_visual.get(), e.shared.dot_vis_mode.get(), e.shared.dot_vis_lines.get(), e.shared.dot_vis_cols.get());
        feed_internal(e, &keys);
        *e.shared.dot.borrow_mut() = keys;
        e.shared.dot_visual.set(dv);
        e.shared.dot_vis_mode.set(dm);
        e.shared.dot_vis_lines.set(dl);
        e.shared.dot_vis_cols.set(dc);
    } else {
        let mut s = Vec::new();
        if e.shared.dot_reg.get() != 0 {
            s.push(b'"');
            push_char(&mut s, e.shared.dot_reg.get());
        }
        let c = if count > 0 { count } else { e.shared.dot_count.get() };
        if c > 0 {
            s.extend_from_slice(c.to_string().as_bytes());
        }
        s.extend_from_slice(&keys);
        feed_internal(e, &s);
    }
}

fn exec_macro(e: &VimEngine, mut reg: u32, count: c_int) {
    if reg == k(b'@') {
        reg = e.shared.last_macro.get();
    }
    if reg == 0 {
        message(e, true, b"E748: No previously used register");
        return;
    }
    if reg == k(b':') {
        let Some(last) = e.shared.last_ex.borrow().clone() else {
            message(e, true, b"E30: No previous command line");
            return;
        };
        e.shared.last_macro.set(k(b':'));
        for _ in 0..count.max(1) {
            ex_line(e, last.b());
        }
        return;
    }
    let Some((keys, _)) = reg_get(e, reg) else {
        beep(e);
        return;
    };
    if e.macro_depth.get() > 50 {
        message(e, true, b"E169: Command too recursive");
        return;
    }
    e.shared.last_macro.set(reg);
    e.macro_depth.set(e.macro_depth.get() + 1);
    e.beeped.set(false);
    let mut i = 0;
    while i < count.max(1) && !e.beeped.get() {
        let mut p = 0;
        e.replaying.set(e.replaying.get() + 1);
        while p < keys.len() && keys[p] != 0 && !e.beeped.get() {
            feed(e, get_char(&keys, p));
            p = next(&keys, p);
        }
        map_timeout(e);
        e.replaying.set(e.replaying.get() - 1);
        i += 1;
    }
    e.macro_depth.set(e.macro_depth.get() - 1);
    show_cmdline(e);
}

pub fn open_cmdline_for(e: &VimEngine, prompt: u32, op: Option<&VimCmd>) {
    e.cl_has_op.set(op.is_some());
    if let Some(op) = op {
        e.cl_op.set(*op);
    }
    cmdline_open(e, prompt, Some(b""));
}

pub fn exec_simple(e: &VimEngine, cmd: &VimCmd) {
    let (kk, k1) = (cmd.key[0], cmd.key[1]);
    let count = cmd.count;
    let n = count1(cmd);
    let mut cur = cursor(e);

    if (kk == k(b']') || kk == k(b'[')) && k1 == k(b'd') {
        if !host(e).diagnostic_step(kk == k(b']')) {
            beep(e);
        }
        return;
    }

    if kk == k(b'g') {
        match char::from_u32(k1).unwrap_or('\0') {
            'r' => {
                // gr: references of the word under the cursor (host)
                if !host(e).references() {
                    beep(e);
                }
            }
            'J' => {
                let line = cur.line();
                join_lines(e, line, line + n.max(2) - 1, false);
                start_recording_dot(e, cmd, None);
            }
            'p' | 'P' => {
                put_register(e, cmd.reg, n, k1 == k(b'P'), true);
                start_recording_dot(e, cmd, None);
            }
            'v' => reselect_visual(e),
            'n' | 'N' => select_match(e, k1 == k(b'n')),
            ';' | ',' => goto_change(e, n, k1 == k(b';')),
            'f' | 'F' => goto_file(e, k1 == k(b'F')),
            'y' => {
                // gy: the type definition (host)
                if !host(e).goto_implementation(true) {
                    beep(e);
                }
            }
            'i' => {
                // gi: the implementations in a code file (host), else insert where it stopped
                if host(e).goto_implementation(false) {
                    return;
                }
                if let Some(m) = get_mark(e, b'^' as u32) {
                    place_cursor(e, &m);
                }
                start_insert(e, k(b'i'), count, MODE_INSERT);
                start_recording_dot(e, cmd, None);
            }
            'I' => {
                cur.set_line_off(0);
                place_cursor(e, &cur);
                start_insert(e, k(b'I'), count, MODE_INSERT);
                start_recording_dot(e, cmd, None);
            }
            '&' => substitute_repeat(e, 0, last_line(e), true, true),
            't' | 'T' => {
                host_ex(e, if k1 == k(b't') { b"tabnext" } else { b"tabprevious" }, false, b"", false);
            }
            'a' => show_char_info(e, false),
            '8' => show_char_info(e, true),
            _ => {
                if k1 == ctrl(b'g') {
                    word_count(e);
                }
            }
        }
        return;
    }
    // strchr() cuts k1 to a char (0 finds the terminator)
    if kk == k(b'z') && k1 != 0 && (k1 as u8 == 0 || b"acoACOMRjk".contains(&(k1 as u8))) {
        let folded = host(e).fold(k1);
        if !folded {
            message(e, true, b"E490: No fold found");
        }
        return;
    }
    if kk == k(b'z') {
        let how = if k1 == k(b'z') || k1 == k(b'.') {
            SCROLL_CURSOR_CENTER
        } else if k1 == k(b't') || k1 == KEY_CR {
            SCROLL_CURSOR_TOP
        } else {
            SCROLL_CURSOR_BOTTOM
        };
        if count > 0 {
            set_cursor_line(e, count - 1, false);
        }
        if k1 == k(b'.') || k1 == KEY_CR || k1 == k(b'-') {
            set_cursor_line(e, cursor_line(e), true);
        }
        host(e).scroll(how, 0);
        return;
    }
    if kk == k(b'Z') {
        let r = if k1 == k(b'Z') { host_ex(e, b"xit", false, b"", true) } else { host_ex(e, b"quit", true, b"", true) };
        if let Some((_, Some(err))) = r {
            host_error(e, &err);
        }
        return;
    }

    match kk {
        _ if kk == ctrl(b'^') => goto_alternate(e),
        _ if kk == k(b'K') => {
            let mut shown = false;
            if let Some((ws, we)) = word_under_cursor(e) {
                shown = host(e).keyword_help(until_nul(&ws.slice(&we)));
            }
            if !shown {
                beep(e);
            }
        }
        _ if kk == KEY_ESC || kk == ctrl(b'c') || kk == ctrl(b'l') => {}
        _ if b"xXsSCDY".iter().any(|&c| kk == k(c)) => {
            // Shortcuts: x = dl, X = dh, s = cl, S = cc, C = c$, D = d$, Y = yy
            let mut c = *cmd;
            c.kind = CMD_OPERATOR;
            c.key[1] = 0;
            c.arg = 0;
            match kk as u8 {
                b'x' => (c.op[0], c.key[0]) = (k(b'd'), k(b'l')),
                b'X' => (c.op[0], c.key[0]) = (k(b'd'), k(b'h')),
                b's' => (c.op[0], c.key[0]) = (k(b'c'), k(b'l')),
                b'C' => (c.op[0], c.key[0]) = (k(b'c'), k(b'$')),
                b'D' => (c.op[0], c.key[0]) = (k(b'd'), k(b'$')),
                b'S' => (c.op[0], c.kind) = (k(b'c'), CMD_OPERATOR_LINES),
                _ => (c.op[0], c.kind) = (k(b'y'), CMD_OPERATOR_LINES),
            }
            c.op[1] = 0;
            if (kk == k(b'x') || kk == k(b's')) && cur.ends_line() {
                // Empty line: x has nothing to delete, s just inserts
                if kk == k(b's') {
                    start_insert(e, k(b's'), 1, MODE_INSERT);
                    start_recording_dot(e, cmd, None);
                } else {
                    beep(e);
                }
                return;
            }
            if c.kind == CMD_OPERATOR_LINES {
                if !exec_operator_lines(e, &c) {
                    return;
                }
            } else {
                exec_operator(e, &c);
            }
            if kk != k(b'Y') {
                start_recording_dot(e, cmd, None);
            }
        }
        _ if kk == k(b'p') || kk == k(b'P') => {
            put_register(e, cmd.reg, n, kk == k(b'P'), false);
            start_recording_dot(e, cmd, None);
        }
        _ if kk == k(b'J') => {
            let line = cur.line();
            if line >= last_line(e) {
                beep(e);
                return;
            }
            join_lines(e, line, line + n.max(2) - 1, true);
            start_recording_dot(e, cmd, None);
        }
        _ if kk == k(b'r') => {
            if !replace_chars(e, n, cmd.arg) {
                beep(e);
            } else {
                start_recording_dot(e, cmd, None);
            }
        }
        _ if kk == k(b'R') => {
            start_insert(e, k(b'R'), count, MODE_REPLACE);
            start_recording_dot(e, cmd, None);
        }
        _ if kk == k(b'~') => {
            let mut t = cur;
            let mut i = 0;
            while i < n && !t.ends_line() {
                t.fwd();
                i += 1;
            }
            let end = t.off();
            transform_span(e, cur.off(), end, k(b'~'));
            let mut c = iter_at(e, end);
            clamp_normal(&mut c);
            set_cursor(e, &c);
            remember_column(e);
            start_recording_dot(e, cmd, None);
        }
        _ if kk == k(b'u') || kk == k(b'U') => undo_redo(e, n, false),
        _ if kk == ctrl(b'r') => undo_redo(e, n, true),
        _ if kk == k(b'.') => exec_dot(e, count),
        _ if b"iaIA".iter().any(|&c| kk == k(c)) => {
            let mut p = cur;
            if kk == k(b'a') && !p.ends_line() {
                p.fwd();
            }
            if kk == k(b'A') {
                line_end(&mut p);
            }
            if kk == k(b'I') {
                first_nonblank(&mut p);
            }
            place_cursor(e, &p);
            start_insert(e, kk, count, MODE_INSERT);
            start_recording_dot(e, cmd, None);
        }
        _ if kk == k(b'o') || kk == k(b'O') => {
            begin_change(e);
            open_line(e, kk == k(b'o'));
            start_insert(e, kk, count, MODE_INSERT);
            start_recording_dot(e, cmd, None);
        }
        _ if kk == k(b'v') => enter_visual(e, MODE_VISUAL),
        _ if kk == k(b'V') => enter_visual(e, MODE_VISUAL_LINE),
        _ if kk == ctrl(b'v') => enter_visual(e, MODE_VISUAL_BLOCK),
        _ if kk == k(b':') => {
            if count > 0 {
                let range = if count == 1 { b".".to_vec() } else { vim_cat!(b".,.+", (count - 1).to_string()) };
                cmdline_open(e, k(b':'), Some(&range));
            } else {
                cmdline_open(e, k(b':'), Some(b""));
            }
        }
        _ if kk == k(b'&') => substitute_repeat(e, cur.line(), cur.line(), false, false),
        _ if kk == k(b'q') => {
            if e.shared.rec_reg.get() != 0 {
                let r = e.shared.rec_reg.get();
                e.shared.rec_reg.set(0);
                let mut keys = e.shared.rec.borrow().clone();
                if e.replaying.get() > 0 && keys.ends_with(b"q") {
                    keys.pop(); // recorded before it was known not to start a mapping
                }
                if r >= k(b'A') && r <= k(b'Z') {
                    reg_set(e, r, &keys, REG_CHAR, REG_YANK);
                } else {
                    reg_store(e, r, Some(&keys), REG_CHAR);
                }
                state_changed(e);
                return;
            }
            let a = cmd.arg;
            if !((a as u8).is_ascii_alphanumeric() || a == k(b'"')) {
                beep(e);
                return;
            }
            e.shared.rec_reg.set(a);
            e.shared.rec_started.set(true);
            e.shared.rec.borrow_mut().clear();
            if a >= k(b'A') && a <= k(b'Z') {
                if let Some((t, _)) = reg_get(e, a) {
                    e.shared.rec.borrow_mut().extend_from_slice(&t);
                }
                e.shared.rec_reg.set(unichar_tolower(a));
            }
            state_changed(e);
        }
        _ if kk == k(b'@') => exec_macro(e, cmd.arg, n),
        _ if kk == k(b'm') => {
            let a = cmd.arg;
            if (a as u8).is_ascii_alphabetic() || b"'`<>[]".iter().any(|&c| a == k(c)) {
                set_mark(e, a, &cur);
            } else {
                beep(e);
            }
        }
        _ if kk == ctrl(b'a') || kk == ctrl(b'x') => {
            let mut le = cur;
            line_end(&mut le);
            let mut p = cur;
            if increment_at(e, &mut p, le.off(), if kk == ctrl(b'a') { 1 } else { -1 } * n as i64) {
                set_cursor(e, &p);
                remember_column(e);
                start_recording_dot(e, cmd, None);
            } else {
                beep(e);
            }
        }
        _ if [b'e', b'y', b'd', b'u', b'f', b'b'].iter().any(|&c| kk == ctrl(c)) => scroll_page(e, kk, count),
        _ if kk == ctrl(b'o') => jump_older(e, n, true),
        _ if kk == ctrl(b']') => {
            if !host_goto_definition(e, false) {
                beep(e);
            }
        }
        KEY_TAB => jump_older(e, n, false),
        _ if kk == ctrl(b'g') => file_info(e),
        _ => beep(e),
    }
}
