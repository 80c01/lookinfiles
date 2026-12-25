//! Vim engine: Insert and Replace modes (typed keys, completion, soft tabs,
//! block insert) (vim_engine_insert.c)

#![forbid(unsafe_code)]

use super::vim_engine::*;
use super::vim_engine_ex::cmdline_open;
use super::vim_engine_ops::{line_lead, shift_lines, wrap_line};
use super::vim_keys::{
    ctrl, is_ctrl, is_special, KEY_BS, KEY_CR, KEY_DEL, KEY_DOWN, KEY_END, KEY_ESC, KEY_HOME, KEY_INSERT,
};
use super::vim_keys::{KEY_LEFT, KEY_NL, KEY_PAGEDOWN, KEY_PAGEUP, KEY_RIGHT, KEY_TAB, KEY_UP};
use super::vim_motion::{char_class, first_nonblank, line_end, set_vcol, vcol};
use super::vim_text::{find_prev_char, get_char, offset_to_index, strlen, It};
use crate::vim::vim_engine::RegType;
use crate::vim::vim_engine::VimMode;
use crate::vim_cat;
use std::collections::HashSet;
use std::ffi::c_int;

pub fn start_insert(e: &VimEngine, kind: u32, count: c_int, mode: VimMode) {
    let it = cursor(e);
    set_field_mark(e, &e.ins_start, &it);
    e.ins_keys.borrow_mut().clear();
    e.replace_stack.borrow_mut().clear();
    e.ins_kind.set(kind);
    e.ins_count.set(if count > 0 { count } else { 1 });
    begin_change(e);
    set_mode(e, mode);
}

pub fn open_line(e: &VimEngine, below: bool) {
    let mut it = cursor(e);
    let line = it.line();
    let ind = if e.opt.get().autoindent { line_indent_text(e, line) } else { Vec::new() };
    e.ins_indented.set(!ind.is_empty());
    if below {
        line_end(&mut it);
        insert_text(e, &mut it, &vim_cat!(b"\n", ind));
    } else {
        it.set_line_off(0);
        let start = it.off();
        insert_text(e, &mut it, &vim_cat!(ind, b"\n"));
        it = iter_at(e, start + strlen(&ind) as c_int);
    }
    place_cursor(e, &it);
}

fn compl_end(e: &VimEngine) {
    *e.compl_words.borrow_mut() = None;
    *e.compl_prefix.borrow_mut() = None;
}

/// Ctrl-N / Ctrl-P: complete the word before the cursor from the buffer
fn complete_word(e: &VimEngine, next: bool) {
    let cur = cursor(e);
    if e.compl_words.borrow().is_none() {
        let mut ws = cur;
        while !ws.starts_line() {
            let mut prev = ws;
            prev.back();
            if char_class(prev.ch(), false) != 2 {
                break;
            }
            ws = prev;
        }
        let prefix = ws.slice(&cur);
        e.compl_start.set(ws.off());
        let mut words = vec![prefix.clone()];
        let mut seen: HashSet<Vec<u8>> = HashSet::new();
        seen.insert(prefix.clone());
        let (s, t) = bounds(e);
        let subject = super::vim_text::gstring(&super::vim_text::buf_slice(&e.buf, &s, &t));
        let text = subject.as_bytes();
        // Words after the cursor first, then from the start (like Vim)
        let mut before: Vec<Vec<u8>> = Vec::new();
        let mut after: Vec<Vec<u8>> = Vec::new();
        let cur_byte = offset_to_index(text, e.compl_start.get() as usize);
        let re = gtk4::glib::Regex::new(
            "[\\w]+",
            gtk4::glib::RegexCompileFlags::DEFAULT,
            gtk4::glib::RegexMatchFlags::DEFAULT,
        )
        .ok()
        .flatten();
        let mi = re.as_ref().and_then(|re| re.match_(subject.as_gstr(), gtk4::glib::RegexMatchFlags::DEFAULT).ok());
        while let Some(mi) = mi.as_ref().filter(|mi| mi.matches()) {
            let (bs, be) = mi.fetch_pos(0).unwrap_or((0, 0));
            let w = text[bs as usize..be as usize].to_vec();
            if bs as usize != cur_byte && w.starts_with(&prefix) && w.len() > prefix.len() && !seen.contains(&w) {
                seen.insert(w.clone());
                if bs as usize > cur_byte {
                    after.push(w);
                } else {
                    before.push(w);
                }
            }
            let _ = mi.next();
        }
        if next {
            words.extend(after);
            words.extend(before);
        } else {
            words.extend(before.into_iter().rev());
            words.extend(after.into_iter().rev());
        }
        *e.compl_prefix.borrow_mut() = Some(prefix);
        e.compl_index.set(0);
        let single = words.len() == 1;
        *e.compl_words.borrow_mut() = Some(words);
        if single {
            message(e, true, b"Pattern not found");
            compl_end(e);
            return;
        }
    }
    let n = e.compl_words.borrow().as_ref().map_or(0, Vec::len) as c_int;
    let mut dir = if next { 1 } else { -1 };
    if e.compl_index.get() == 0 {
        dir = 1;
    }
    let step = if next || e.compl_index.get() == 0 { dir } else { -1 };
    e.compl_index.set((e.compl_index.get() + step + n) % n);
    let word = e.compl_words.borrow().as_ref().map(|w| w[e.compl_index.get() as usize].clone()).unwrap_or_default();
    let mut s = iter_at(e, e.compl_start.get());
    let mut c = cur;
    delete(e, &mut s, &mut c);
    insert_text(e, &mut s, &word);
    place_cursor(e, &s);
    let shown = if e.compl_index.get() == 0 { n } else { e.compl_index.get() };
    message(e, false, &vim_cat!(b"match ", shown.to_string(), b" of ", (n - 1).to_string()));
}

/// Copy of the text inserted on the first line, for block insert
fn replicate_block_insert(e: &VimEngine) {
    e.blk_active.set(false);
    let s = field_mark_iter(e, &e.ins_start);
    let cur = cursor(e);
    if cur <= s || cur.line() != s.line() {
        return;
    }
    let text = s.slice(&cur);
    let ts = e.opt.get().tabstop;
    let mut l = e.blk_first.get() + 1;
    while l <= e.blk_last.get() && l <= last_line(e) {
        let mut it = iter_line(e, l);
        if e.blk_eol.get() {
            line_end(&mut it);
        } else {
            set_vcol(&mut it, e.blk_vcol.get(), ts);
            let v = vcol(&it, ts);
            if v < e.blk_vcol.get() && it.ends_line() {
                if !e.blk_append.get() {
                    l += 1;
                    continue;
                }
                let pad = vec![b' '; (e.blk_vcol.get() - v) as usize];
                insert_text(e, &mut it, &pad);
            }
        }
        insert_text(e, &mut it, &text);
        l += 1;
    }
    if e.blk_left.get() >= 0 {
        let mut first = iter_line(e, e.blk_first.get());
        set_vcol(&mut first, e.blk_left.get(), ts);
        first.fwd(); // leaving Insert mode goes back one
        place_cursor(e, &first);
    }
}

/// The repeat keys of the Insert session: the command, the keys, Esc
fn close_dot(e: &VimEngine) {
    let mut dot = e.dot_pending.borrow().clone().unwrap_or_default();
    dot.extend_from_slice(&e.ins_keys.borrow());
    super::vim_text::push_char(&mut dot, KEY_ESC);
    *e.shared.dot.borrow_mut() = dot;
}

pub fn leave_insert(e: &VimEngine, move_left: bool) {
    compl_end(e);
    e.ins_ctrl_r.set(false);
    e.ins_ctrl_v.set(false);
    e.ins_ctrl_x.set(false);
    if move_left {
        drop_auto_indent(e);
    }
    if e.ins_count.get() > 1 && !e.ins_repeating.get() && !e.blk_active.get() {
        let keys = e.ins_keys.borrow().clone();
        e.ins_repeating.set(true);
        // The count is read again each time: keys that start a new session change it
        let mut i = 1;
        while i < e.ins_count.get() {
            if e.ins_kind.get() == b'o' as u32 {
                open_line(e, true);
            } else if e.ins_kind.get() == b'O' as u32 {
                open_line(e, false);
            }
            feed_internal(e, &keys);
            drop_auto_indent(e);
            i += 1;
        }
        e.ins_repeating.set(false);
    }
    let s = field_mark_iter(e, &e.ins_start);
    let mut cur = cursor(e);
    if cur > s {
        let text = s.slice(&cur);
        reg_store(e, b'.' as u32, Some(&text), RegType::Char);
        set_mark(e, b'[' as u32, &s);
        set_mark(e, b']' as u32, &cur);
    }
    if e.blk_active.get() {
        replicate_block_insert(e);
    }
    cur = cursor(e);
    set_mark(e, b'^' as u32, &cur);
    if e.buffer_dirty.get() {
        set_mark(e, b'.' as u32, &cur);
    }
    if e.dot_pending.borrow().is_some() {
        close_dot(e);
        e.shared.dot_visual.set(e.dot_pending_visual.get());
        *e.dot_pending.borrow_mut() = None;
    }
    if move_left && !cur.starts_line() {
        cur.back();
        place_cursor(e, &cur);
    }
    set_mode(e, VimMode::Normal);
    end_change(e);
    if !move_left {
        return;
    }
    clamp_cursor(e);
    remember_column(e);
}

fn delete_before_cursor(e: &VimEngine, chars: c_int) {
    let mut cur = cursor(e);
    let mut s = cur;
    for _ in 0..chars {
        s.back();
    }
    delete(e, &mut s, &mut cur);
}

/// Columns of a soft tab ('softtabstop', negative: 'shiftwidth'), 0 when off
fn soft_tab_width(e: &VimEngine) -> c_int {
    let mut sts = e.opt.get().softtabstop;
    if sts < 0 {
        sts = if e.opt.get().shiftwidth > 0 { e.opt.get().shiftwidth } else { e.opt.get().tabstop };
    }
    sts
}

/// Tab in Insert mode: blanks up to the next 'softtabstop' column (or
/// 'tabstop' when off); with 'noexpandtab' the blanks before the cursor are
/// rebuilt with as many tabs as possible
fn insert_soft_tab(e: &VimEngine) {
    let ts = if e.opt.get().tabstop > 0 { e.opt.get().tabstop } else { 8 };
    let mut width = soft_tab_width(e);
    if width <= 0 && !e.opt.get().expandtab {
        insert_at_cursor(e, b"\t");
        return;
    }
    if width <= 0 {
        width = ts;
    }
    let mut cur = cursor(e);
    let v = vcol(&cur, ts);
    let target = (v / width + 1) * width;
    if e.mode.get() == VimMode::Replace {
        // One character is replaced, whatever the width
        let mut t = cur;
        let orig = if t.ends_line() { 0x1 } else { t.ch() };
        if orig != 0x1 {
            t.fwd();
            delete(e, &mut cur, &mut t);
        }
        let text = if e.opt.get().expandtab { vec![b' '; (target - v).max(1) as usize] } else { b"\t".to_vec() };
        let mut stack = e.replace_stack.borrow_mut();
        stack.extend_from_slice(&utf8(orig));
        stack.extend(std::iter::repeat_n(0x1, text.len() - 1));
        drop(stack);
        insert_at_cursor(e, &text);
        return;
    }
    if e.opt.get().expandtab {
        insert_at_cursor(e, &vec![b' '; (target - v).max(0) as usize]);
        return;
    }
    let mut s = cur;
    while !s.starts_line() {
        let mut p = s;
        p.back();
        let c = p.ch();
        if c != b' ' as u32 && c != b'\t' as u32 {
            break;
        }
        s = p;
    }
    let mut col = vcol(&s, ts);
    let mut w = Vec::new();
    while (col / ts + 1) * ts <= target {
        w.push(b'\t');
        col = (col / ts + 1) * ts;
    }
    while col < target {
        w.push(b' ');
        col += 1;
    }
    delete(e, &mut s, &mut cur);
    insert_text(e, &mut s, &w);
    place_cursor(e, &s);
}

/// Backspace over blanks with 'softtabstop': delete back to the previous
/// soft tab column (stopping at text), padding with spaces when a tab went
/// too far. false when it does not apply (plain backspace).
fn delete_soft_tab(e: &VimEngine) -> bool {
    let width = soft_tab_width(e);
    let ts = if e.opt.get().tabstop > 0 { e.opt.get().tabstop } else { 8 };
    if width <= 0 {
        return false;
    }
    let mut cur = cursor(e);
    if cur.starts_line() {
        return false;
    }
    let mut prev = cur;
    prev.back();
    if !is_blank_char(prev.ch()) {
        return false;
    }
    let v = vcol(&cur, ts);
    let target = (v - 1) / width * width;
    let mut s = cur;
    while !s.starts_line() && vcol(&s, ts) > target {
        let mut p = s;
        p.back();
        if !is_blank_char(p.ch()) {
            break;
        }
        s = p;
    }
    let col = vcol(&s, ts);
    if e.mode.get() == VimMode::Replace {
        for _ in s.off()..cur.off() {
            replace_backspace(e);
        }
        return true;
    }
    delete(e, &mut s, &mut cur);
    if col < target {
        insert_text(e, &mut s, &vec![b' '; (target - col) as usize]);
    }
    place_cursor(e, &s);
    true
}

/// The indent of autoindent does not stay on a line left empty
fn drop_auto_indent(e: &VimEngine) {
    if !e.ins_indented.replace(false) {
        return;
    }
    let mut cur = cursor(e);
    let mut s = cur;
    s.set_line_off(0);
    if cur.ends_line() && s.slice(&cur).iter().all(|&c| c == b' ' || c == b'\t') {
        delete(e, &mut s, &mut cur);
    }
}

pub fn insert_newline(e: &VimEngine, indent: bool) {
    let auto = indent && e.opt.get().autoindent;
    let ind = if auto { line_indent_text(e, cursor_line(e)) } else { Vec::new() };
    drop_auto_indent(e);
    let mut cur = cursor(e);
    if auto {
        // The blanks after the cursor give way to the indent
        let mut t = cur;
        while !t.ends_line() && is_blank_char(t.ch()) {
            t.fwd();
        }
        delete(e, &mut cur, &mut t);
    }
    e.ins_indented.set(!ind.is_empty());
    insert_text(e, &mut cur, &vim_cat!(b"\n", ind));
    place_cursor(e, &cur);
}

/// 'textwidth': the line is broken at a blank before the character k goes
/// past it; in code, only a comment
fn wrap_typed(e: &VimEngine, k: u32) {
    let o = e.opt.get();
    let cur = cursor(e);
    if o.textwidth <= 0 || vcol(&cur, o.tabstop) < o.textwidth {
        return;
    }
    let line = cur.line();
    let text = line_text(e, line);
    let lead = line_lead(e, &text);
    if lead.code && lead.mark.is_empty() {
        return;
    }
    let mut start = iter_line(e, line);
    let before = start.slice(&cur);
    let mut typed = before.clone();
    typed.extend_from_slice(&utf8(k));
    let wrapped = wrap_line(&typed, &lead.next(o.autoindent), o.textwidth, o.tabstop);
    if wrapped.len() < 2 {
        return;
    }
    let mut out = wrapped.join(&b"\n"[..]);
    out.truncate(out.len() - utf8(k).len());
    let mut end = cur;
    let from = e.ins_start.borrow().clone().map(|m| mark_iter(e, &m).off());
    delete(e, &mut start, &mut end);
    insert_text(e, &mut start, &out);
    if let Some(from) = from {
        let it = iter_at(e, from);
        set_field_mark(e, &e.ins_start, &it);
    }
    place_cursor(e, &start);
}

/// Backspace in Replace mode: the character replaced comes back
fn replace_backspace(e: &VimEngine) {
    let mut cur = cursor(e);
    if e.replace_stack.borrow().is_empty() {
        if cur.back() {
            place_cursor(e, &cur);
        }
        return;
    }
    let last = find_prev_char(&e.replace_stack.borrow(), e.replace_stack.borrow().len()).unwrap_or(0);
    let orig = get_char(&e.replace_stack.borrow(), last);
    e.replace_stack.borrow_mut().truncate(last);
    delete_before_cursor(e, 1);
    if orig != 0x1 {
        cur = cursor(e);
        insert_text(e, &mut cur, &utf8(orig));
        cur.back();
        place_cursor(e, &cur);
    }
}

/// Ctrl-W and Ctrl-U: delete from s, first only what this Insert typed
fn delete_typed(e: &VimEngine, mut s: It) {
    let mut cur = cursor(e);
    if let Some(start) = opt_mark_iter(e, &e.ins_start).filter(|i| *i < cur && *i > s) {
        s = start;
    }
    if e.mode.get() == VimMode::Replace {
        for _ in s.off()..cur.off() {
            replace_backspace(e);
        }
    } else {
        delete(e, &mut s, &mut cur);
    }
}

/// A key typed in Insert or Replace mode; false: the text view handles it
pub fn insert_key(e: &VimEngine, k: u32) -> bool {
    let replaying = e.replaying.get() > 0;
    if e.ins_ctrl_v.get() {
        e.ins_ctrl_v.set(false);
        let lit = if k == KEY_TAB {
            b'\t' as u32
        } else if k == KEY_CR {
            b'\r' as u32
        } else if k == KEY_ESC {
            0x1b
        } else if is_ctrl(k) {
            (k - 0xE100) & 0x1f
        } else {
            k
        };
        insert_at_cursor(e, &utf8(lit));
        record_insert_key(e, ctrl(b'v'));
        record_insert_key(e, k);
        return true;
    }
    if e.ins_ctrl_r.get() {
        e.ins_ctrl_r.set(false);
        if k == b'=' as u32 {
            cmdline_open(e, k, None); // insert_value() once it is typed
            return true;
        }
        match reg_get(e, k) {
            Some((text, _)) => {
                insert_at_cursor(e, &text);
                record_insert_keys(e, &text);
            }
            None => beep(e),
        }
        return true;
    }
    if e.ins_ctrl_x.replace(false) {
        if k == ctrl(b'n') || k == ctrl(b'p') {
            complete_word(e, k == ctrl(b'n'));
            return true;
        }
        if k == ctrl(b'o') {
            // The completion of the language server (host)
            compl_end(e);
            if !host(e).complete() {
                beep(e);
            }
            return true;
        }
        if is_ctrl(k) {
            beep(e);
            return true;
        }
    }
    if k == ctrl(b'x') {
        e.ins_ctrl_x.set(true);
        return true;
    }
    if e.compl_words.borrow().is_some() && k != ctrl(b'n') && k != ctrl(b'p') {
        compl_end(e);
    }

    if ![KEY_ESC, ctrl(b'c'), KEY_CR, KEY_NL].contains(&k) {
        e.ins_indented.set(false);
    }
    if !is_special(k) && !is_blank_char(k) && e.mode.get() == VimMode::Insert {
        wrap_typed(e, k);
    }
    let mut cur = cursor(e);
    match k {
        KEY_ESC => {
            leave_insert(e, true);
            return true;
        }
        _ if k == ctrl(b'c') => {
            leave_insert(e, true);
            return true;
        }
        KEY_CR => {
            insert_newline(e, true);
            record_insert_key(e, k);
            return true;
        }
        KEY_NL => {
            insert_newline(e, !replaying);
            record_insert_key(e, if replaying { k } else { KEY_CR });
            return true;
        }
        KEY_TAB => {
            if e.opt.get().expandtab || soft_tab_width(e) > 0 || replaying {
                insert_soft_tab(e);
                record_insert_key(e, k);
                return true;
            }
            return false;
        }
        KEY_BS => {
            if e.mode.get() == VimMode::Replace {
                let typed = !e.replace_stack.borrow().is_empty();
                if !typed || !delete_soft_tab(e) {
                    replace_backspace(e);
                }
                record_insert_key(e, k);
                return true;
            }
            if delete_soft_tab(e) {
                record_insert_key(e, k);
                return true;
            }
            if replaying {
                if !cur.is_start() {
                    delete_before_cursor(e, 1);
                }
                record_insert_key(e, k);
                return true;
            }
            return false;
        }
        KEY_DEL => {
            if replaying {
                let mut t = cur;
                t.fwd();
                delete(e, &mut cur, &mut t);
                record_insert_key(e, k);
                return true;
            }
            return false;
        }
        _ if k == ctrl(b'w') => {
            let mut s = cur;
            if s.starts_line() {
                if !s.is_start() {
                    s.back();
                }
            } else {
                while !s.starts_line() {
                    let mut prev = s;
                    prev.back();
                    if !is_blank_char(prev.ch()) {
                        break;
                    }
                    s = prev;
                }
                if !s.starts_line() {
                    let mut prev = s;
                    prev.back();
                    let c0 = char_class(prev.ch(), false);
                    while !s.starts_line() {
                        prev = s;
                        prev.back();
                        if char_class(prev.ch(), false) != c0 {
                            break;
                        }
                        s = prev;
                    }
                }
            }
            delete_typed(e, s);
            record_insert_key(e, k);
            return true;
        }
        _ if k == ctrl(b'u') => {
            let mut s = cur;
            let mut nb = cur;
            first_nonblank(&mut nb);
            if cur.starts_line() {
                s.back(); // joins the lines, like Backspace
            } else if cur > nb {
                s = nb;
            } else {
                s.set_line_off(0);
            }
            delete_typed(e, s);
            record_insert_key(e, k);
            return true;
        }
        _ if k == ctrl(b't') || k == ctrl(b'd') => {
            let line = cur.line();
            let mut end = cur;
            line_end(&mut end);
            let from_end = end.off() - cur.off();
            shift_lines(e, line, line, if k == ctrl(b't') { 1 } else { -1 });
            end = iter_line(e, line);
            line_end(&mut end);
            let mut nc = iter_at(e, (end.off() - from_end).max(0));
            let mut nb = end;
            first_nonblank(&mut nb);
            if (nc.line() != line || nc < nb) && (nc < nb || nc.line() != line) {
                nc = nb;
            }
            place_cursor(e, &nc);
            record_insert_key(e, k);
            return true;
        }
        _ if k == ctrl(b'r') => {
            e.ins_ctrl_r.set(true);
            return true;
        }
        _ if k == ctrl(b'v') || k == ctrl(b'q') => {
            e.ins_ctrl_v.set(true);
            return true;
        }
        _ if k == ctrl(b'a') || k == ctrl(b'@') => {
            if let Some((text, _)) = reg_get(e, b'.' as u32) {
                insert_at_cursor(e, &text);
                record_insert_keys(e, &text);
            }
            if k == ctrl(b'@') {
                leave_insert(e, true);
            }
            return true;
        }
        _ if k == ctrl(b'e') || k == ctrl(b'y') => {
            let line = cur.line() + if k == ctrl(b'e') { 1 } else { -1 };
            if line < 0 || line > last_line(e) {
                beep(e);
                return true;
            }
            let mut src = iter_line(e, line);
            set_vcol(&mut src, vcol(&cur, e.opt.get().tabstop), e.opt.get().tabstop);
            if src.ends_line() {
                beep(e);
                return true;
            }
            let buf = utf8(src.ch());
            insert_at_cursor(e, &buf);
            record_insert_keys(e, &buf);
            return true;
        }
        _ if k == ctrl(b'o') => {
            e.ins_ctrl_o.set(true);
            leave_insert(e, false);
            state_changed(e);
            return true;
        }
        _ if k == ctrl(b'n') || k == ctrl(b'p') => {
            complete_word(e, k == ctrl(b'n'));
            return true;
        }
        KEY_INSERT => {
            set_mode(e, if e.mode.get() == VimMode::Insert { VimMode::Replace } else { VimMode::Insert });
            return true;
        }
        KEY_LEFT | KEY_RIGHT | KEY_UP | KEY_DOWN | KEY_HOME | KEY_END | KEY_PAGEUP | KEY_PAGEDOWN => {
            let mut p = cur;
            let ts = e.opt.get().tabstop;
            if k == KEY_LEFT {
                if !p.starts_line() {
                    p.back();
                }
            } else if k == KEY_RIGHT {
                if !p.ends_line() {
                    p.fwd();
                }
            } else if k == KEY_HOME {
                p.set_line_off(0);
            } else if k == KEY_END {
                line_end(&mut p);
            } else {
                let mut delta = if k == KEY_UP {
                    -1
                } else if k == KEY_DOWN {
                    1
                } else {
                    0
                };
                if delta == 0 {
                    let mut page = 20;
                    let (known, first, last) = host_visible_lines(e, 0, 0);
                    if known {
                        page = (last - first - 1).max(1);
                    }
                    delta = if k == KEY_PAGEUP { -page } else { page };
                }
                let line = clamp_int(p.line() + delta, 0, last_line(e));
                let v = vcol(&p, ts);
                p = iter_line(e, line);
                set_vcol(&mut p, v, ts);
            }
            place_cursor(e, &p);
            // Moving starts a new undo step and a new repeatable insert
            if e.dot_pending.borrow().is_some() {
                close_dot(e);
                *e.dot_pending.borrow_mut() = Some(b"i".to_vec());
                e.shared.dot_count.set(0);
                e.dot_pending_visual.set(false);
            }
            end_change(e);
            begin_change(e);
            e.ins_keys.borrow_mut().clear();
            e.ins_count.set(1);
            set_field_mark(e, &e.ins_start, &p);
            return true;
        }
        _ => {}
    }
    if is_special(k) {
        return false; // other Ctrl keys: the application's
    }
    if e.mode.get() == VimMode::Replace {
        let mut t = cur;
        let orig;
        if !t.ends_line() {
            orig = utf8(t.ch());
            t.fwd();
            delete(e, &mut cur, &mut t);
        } else {
            orig = vec![0x1]; // appended: BS removes it
        }
        e.replace_stack.borrow_mut().extend_from_slice(crate::glib::until_nul(&orig));
        insert_at_cursor(e, &utf8(k));
        record_insert_key(e, k);
        return true;
    }
    if replaying {
        insert_at_cursor(e, &utf8(k));
        record_insert_key(e, k);
        return true;
    }
    false // the text view inserts it; on_insert_text records it
}

/// CLAMP(x, low, high)
pub fn clamp_int(x: c_int, low: c_int, high: c_int) -> c_int {
    if x > high {
        high
    } else if x < low {
        low
    } else {
        x
    }
}
