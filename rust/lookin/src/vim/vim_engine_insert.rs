//! Vim engine: Insert and Replace modes (typed keys, completion, soft tabs,
//! block insert) (vim_engine_insert.c)

use super::vim_engine::*;
use super::vim_engine_ops::shift_lines;
use super::vim_keys::{ctrl, is_ctrl, is_special, KEY_BS, KEY_CR, KEY_DEL, KEY_DOWN, KEY_END, KEY_ESC, KEY_HOME, KEY_INSERT};
use super::vim_keys::{KEY_LEFT, KEY_NL, KEY_PAGEDOWN, KEY_PAGEUP, KEY_RIGHT, KEY_TAB, KEY_UP};
use super::vim_motion::{char_class, first_nonblank, line_end, set_vcol, vcol};
use super::vim_text::{at_mark, find_prev_char, get_char, offset_to_index, strlen};
use crate::vim_cat;
use gtk4::glib::ffi as glib;
use std::collections::HashSet;
use std::ffi::c_int;
use std::ptr::null_mut;

/// # Safety (every function)
/// `e` is a live engine.
pub unsafe fn start_insert(e: E, kind: u32, count: c_int, mode: c_int) {
    let it = cursor(e);
    if (*e).ins_start.is_null() {
        (*e).ins_start = create_mark(e, &it);
    } else {
        move_mark(e, (*e).ins_start, &it);
    }
    (*e).ins_keys.clear();
    (*e).replace_stack.clear();
    (*e).ins_kind = kind;
    (*e).ins_count = if count > 0 { count } else { 1 };
    begin_change(e);
    set_mode(e, mode);
}

pub unsafe fn open_line(e: E, below: bool) {
    let mut it = cursor(e);
    let line = it.line();
    let ind = if (*e).opt.autoindent != 0 { line_indent_text(e, line) } else { Vec::new() };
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

unsafe fn compl_end(e: E) {
    (*e).compl_words = None;
    (*e).compl_prefix = None;
}

/// Ctrl-N / Ctrl-P: complete the word before the cursor from the buffer
unsafe fn complete_word(e: E, next: bool) {
    let cur = cursor(e);
    if (*e).compl_words.is_none() {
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
        (*e).compl_start = ws.off();
        let mut words = vec![prefix.clone()];
        let mut seen: HashSet<Vec<u8>> = HashSet::new();
        seen.insert(prefix.clone());
        let (s, t) = bounds(e);
        let mut text = super::vim_text::buf_slice((*e).buf, &s, &t);
        text.push(0);
        let re = glib::g_regex_new(c"[\\w]+".as_ptr(), 0, 0, null_mut());
        let mut mi: *mut glib::GMatchInfo = null_mut();
        // Words after the cursor first, then from the start (like Vim)
        let mut before: Vec<Vec<u8>> = Vec::new();
        let mut after: Vec<Vec<u8>> = Vec::new();
        let cur_byte = offset_to_index(&text, (*e).compl_start as usize);
        glib::g_regex_match(re, text.as_ptr().cast(), 0, &mut mi);
        while glib::g_match_info_matches(mi) != 0 {
            let (mut bs, mut be) = (0, 0);
            glib::g_match_info_fetch_pos(mi, 0, &mut bs, &mut be);
            let w = text[bs as usize..be as usize].to_vec();
            if bs as usize != cur_byte && w.starts_with(&prefix) && w.len() > prefix.len() && !seen.contains(&w) {
                seen.insert(w.clone());
                if bs as usize > cur_byte {
                    after.push(w);
                } else {
                    before.push(w);
                }
            }
            glib::g_match_info_next(mi, null_mut());
        }
        glib::g_match_info_free(mi);
        glib::g_regex_unref(re);
        if next {
            words.extend(after);
            words.extend(before);
        } else {
            words.extend(before.into_iter().rev());
            words.extend(after.into_iter().rev());
        }
        (*e).compl_prefix = Some(prefix);
        (*e).compl_index = 0;
        let single = words.len() == 1;
        (*e).compl_words = Some(words);
        if single {
            message(e, true, b"Pattern not found");
            compl_end(e);
            return;
        }
    }
    let n = (*e).compl_words.as_ref().map_or(0, Vec::len) as c_int;
    let mut dir = if next { 1 } else { -1 };
    if (*e).compl_index == 0 {
        dir = 1;
    }
    let step = if next || (*e).compl_index == 0 { dir } else { -1 };
    (*e).compl_index = ((*e).compl_index + step + n) % n;
    let word = (*e).compl_words.as_ref().map(|w| w[(*e).compl_index as usize].clone()).unwrap_or_default();
    let mut s = iter_at(e, (*e).compl_start);
    let mut c = cur;
    delete(e, &mut s, &mut c);
    insert_text(e, &mut s, &word);
    place_cursor(e, &s);
    let shown = if (*e).compl_index == 0 { n } else { (*e).compl_index };
    message(e, false, &vim_cat!(b"match ", shown.to_string(), b" of ", (n - 1).to_string()));
}

/// Copy of the text inserted on the first line, for block insert
unsafe fn replicate_block_insert(e: E) {
    (*e).blk_active = false;
    let s = at_mark((*e).buf, (*e).ins_start);
    let cur = cursor(e);
    if cur.cmp(&s) <= 0 || cur.line() != s.line() {
        return;
    }
    let text = s.slice(&cur);
    let ts = (*e).opt.tabstop;
    let mut l = (*e).blk_first + 1;
    while l <= (*e).blk_last && l <= last_line(e) {
        let mut it = iter_line(e, l);
        if (*e).blk_eol {
            line_end(&mut it);
        } else {
            set_vcol(&mut it, (*e).blk_vcol, ts);
            let v = vcol(&it, ts);
            if v < (*e).blk_vcol && it.ends_line() {
                if !(*e).blk_append {
                    l += 1;
                    continue;
                }
                let pad = vec![b' '; ((*e).blk_vcol - v) as usize];
                insert_text(e, &mut it, &pad);
            }
        }
        insert_text(e, &mut it, &text);
        l += 1;
    }
    let mut first = iter_line(e, (*e).blk_first);
    set_vcol(&mut first, (*e).blk_vcol, ts);
    place_cursor(e, &first);
}

/// The repeat keys of the Insert session: the command, the keys, Esc
unsafe fn close_dot(e: E) {
    let mut dot = (*e).dot_pending.clone().unwrap_or_default();
    dot.extend_from_slice(&(*e).ins_keys);
    super::vim_text::push_char(&mut dot, KEY_ESC);
    (*e).dot = dot;
}

pub unsafe fn leave_insert(e: E, move_left: bool) {
    compl_end(e);
    (*e).ins_ctrl_r = false;
    (*e).ins_ctrl_v = false;
    if (*e).ins_count > 1 && !(*e).ins_repeating && !(*e).blk_active {
        let keys = (*e).ins_keys.clone();
        (*e).ins_repeating = true;
        // The count is read again each time: keys that start a new session change it
        let mut i = 1;
        while i < (*e).ins_count {
            if (*e).ins_kind == b'o' as u32 {
                open_line(e, true);
            } else if (*e).ins_kind == b'O' as u32 {
                open_line(e, false);
            }
            feed_internal(e, &keys);
            i += 1;
        }
        (*e).ins_repeating = false;
    }
    let s = at_mark((*e).buf, (*e).ins_start);
    let mut cur = cursor(e);
    if cur.cmp(&s) > 0 {
        let text = s.slice(&cur);
        reg_store(e, b'.' as u32, Some(&text), REG_CHAR);
        set_mark(e, b'[' as u32, &s);
        set_mark(e, b']' as u32, &cur);
    }
    if (*e).blk_active {
        replicate_block_insert(e);
    }
    cur = cursor(e);
    set_mark(e, b'^' as u32, &cur);
    if (*e).buffer_dirty {
        set_mark(e, b'.' as u32, &cur);
    }
    if (*e).dot_pending.is_some() {
        close_dot(e);
        (*e).dot_visual = (*e).dot_pending_visual;
        (*e).dot_pending = None;
    }
    if move_left && !cur.starts_line() {
        cur.back();
        place_cursor(e, &cur);
    }
    set_mode(e, MODE_NORMAL);
    end_change(e);
    if !move_left {
        return;
    }
    clamp_cursor(e);
    remember_column(e);
}

unsafe fn delete_before_cursor(e: E, chars: c_int) {
    let mut cur = cursor(e);
    let mut s = cur;
    for _ in 0..chars {
        s.back();
    }
    delete(e, &mut s, &mut cur);
}

/// Columns of a soft tab ('softtabstop', negative: 'shiftwidth'), 0 when off
unsafe fn soft_tab_width(e: E) -> c_int {
    let mut sts = (*e).opt.softtabstop;
    if sts < 0 {
        sts = if (*e).opt.shiftwidth > 0 { (*e).opt.shiftwidth } else { (*e).opt.tabstop };
    }
    sts
}

/// Tab in Insert mode: blanks up to the next 'softtabstop' column (or
/// 'tabstop' when off); with 'noexpandtab' the blanks before the cursor are
/// rebuilt with as many tabs as possible
unsafe fn insert_soft_tab(e: E) {
    let ts = if (*e).opt.tabstop > 0 { (*e).opt.tabstop } else { 8 };
    let mut width = soft_tab_width(e);
    if width <= 0 && (*e).opt.expandtab == 0 {
        insert_at_cursor(e, b"\t");
        return;
    }
    if width <= 0 {
        width = ts;
    }
    let mut cur = cursor(e);
    let v = vcol(&cur, ts);
    let target = (v / width + 1) * width;
    if (*e).opt.expandtab != 0 {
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
/// too far. FALSE when it does not apply (plain backspace).
unsafe fn delete_soft_tab(e: E) -> bool {
    let width = soft_tab_width(e);
    let ts = if (*e).opt.tabstop > 0 { (*e).opt.tabstop } else { 8 };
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
    delete(e, &mut s, &mut cur);
    if col < target {
        insert_text(e, &mut s, &vec![b' '; (target - col) as usize]);
    }
    place_cursor(e, &s);
    true
}

pub unsafe fn insert_newline(e: E, indent: bool) {
    let mut cur = cursor(e);
    let ind = if indent && (*e).opt.autoindent != 0 { line_indent_text(e, cur.line()) } else { Vec::new() };
    // Leading white space before the cursor does not stay on an emptied line
    insert_text(e, &mut cur, &vim_cat!(b"\n", ind));
    place_cursor(e, &cur);
}

/// A key typed in Insert or Replace mode; FALSE: the text view handles it
pub unsafe fn insert_key(e: E, k: u32) -> bool {
    let replaying = (*e).replaying > 0;
    if (*e).ins_ctrl_v {
        (*e).ins_ctrl_v = false;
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
    if (*e).ins_ctrl_r {
        (*e).ins_ctrl_r = false;
        match reg_get(e, k) {
            Some((text, _)) => {
                insert_at_cursor(e, &text);
                record_insert_keys(e, &text);
            }
            None => beep(e),
        }
        return true;
    }
    if (*e).compl_words.is_some() && k != ctrl(b'n') && k != ctrl(b'p') {
        compl_end(e);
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
            if (*e).opt.expandtab != 0 || soft_tab_width(e) > 0 || replaying {
                insert_soft_tab(e);
                record_insert_key(e, k);
                return true;
            }
            return false;
        }
        KEY_BS => {
            if (*e).mode == MODE_REPLACE {
                if (*e).replace_stack.is_empty() {
                    let mut prev = cur;
                    if prev.back() {
                        place_cursor(e, &prev);
                    }
                } else {
                    let last = find_prev_char(&(*e).replace_stack, (*e).replace_stack.len()).unwrap_or(0);
                    let orig = get_char(&(*e).replace_stack, last);
                    (*e).replace_stack.truncate(last);
                    delete_before_cursor(e, 1);
                    if orig != 0x1 {
                        cur = cursor(e);
                        insert_text(e, &mut cur, &utf8(orig));
                        cur.back();
                        place_cursor(e, &cur);
                    }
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
            delete(e, &mut s, &mut cur);
            record_insert_key(e, k);
            return true;
        }
        _ if k == ctrl(b'u') => {
            let mut s = cur;
            let mut nb = cur;
            first_nonblank(&mut nb);
            if cur.cmp(&nb) > 0 {
                s = nb;
            } else {
                s.set_line_off(0);
            }
            delete(e, &mut s, &mut cur);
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
            if (nc.line() != line || nc.cmp(&nb) < 0) && (nc.cmp(&nb) < 0 || nc.line() != line) {
                nc = nb;
            }
            place_cursor(e, &nc);
            record_insert_key(e, k);
            return true;
        }
        _ if k == ctrl(b'r') => {
            (*e).ins_ctrl_r = true;
            return true;
        }
        _ if k == ctrl(b'v') || k == ctrl(b'q') => {
            (*e).ins_ctrl_v = true;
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
            set_vcol(&mut src, vcol(&cur, (*e).opt.tabstop), (*e).opt.tabstop);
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
            (*e).ins_ctrl_o = true;
            leave_insert(e, false);
            state_changed(e);
            return true;
        }
        _ if k == ctrl(b'n') || k == ctrl(b'p') => {
            complete_word(e, k == ctrl(b'n'));
            return true;
        }
        KEY_INSERT => {
            set_mode(e, if (*e).mode == MODE_INSERT { MODE_REPLACE } else { MODE_INSERT });
            return true;
        }
        KEY_LEFT | KEY_RIGHT | KEY_UP | KEY_DOWN | KEY_HOME | KEY_END | KEY_PAGEUP | KEY_PAGEDOWN => {
            let mut p = cur;
            let ts = (*e).opt.tabstop;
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
            if (*e).dot_pending.is_some() {
                close_dot(e);
                (*e).dot_pending = Some(b"i".to_vec());
                (*e).dot_count = 0;
                (*e).dot_pending_visual = false;
            }
            end_change(e);
            begin_change(e);
            (*e).ins_keys.clear();
            (*e).ins_count = 1;
            move_mark(e, (*e).ins_start, &p);
            return true;
        }
        _ => {}
    }
    if is_special(k) {
        return false; // other Ctrl keys: the application's
    }
    if (*e).mode == MODE_REPLACE {
        let mut t = cur;
        let orig;
        if !t.ends_line() {
            orig = utf8(t.ch());
            t.fwd();
            delete(e, &mut cur, &mut t);
        } else {
            orig = vec![0x1]; // appended: BS removes it
        }
        (*e).replace_stack.extend_from_slice(crate::glib::until_nul(&orig));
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
