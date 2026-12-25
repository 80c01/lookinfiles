//! Vim engine: motions (h j k l, words, f / t, %, marks, searches...) for the
//! cursor, Visual mode and operators (vim_engine_motions.c)

#![forbid(unsafe_code)]

use super::vim_engine::*;
use super::vim_engine_ex::{highlight_search, history_add, search, search_offset, word_under_cursor};
use super::vim_engine_visual::update_visual;
use super::vim_motion::{
    char_class, clamp_normal, find_char, first_nonblank, line_end, match_pair, paragraph, sentence, set_vcol,
    unmatched, vcol, word_backward, word_end, word_end_backward, word_forward,
};
use super::vim_parse::VimCmd;
use super::vim_regex::{compile, search_at};
use super::vim_text::{end_of, get_char, start_of, It};
use crate::vim::vim_engine::VimMode;
use std::ffi::c_int;

/// Motion of a command: where it goes and how operators take it
#[derive(Clone, Copy)]
pub struct Motion {
    pub pos: It,
    pub linewise: bool,
    pub inclusive: bool,
    pub jump: bool,
    pub keep_want: bool, // j / k: keep the remembered column
    pub want_eol: bool,  // $
    pub numbered: bool,  // deletes go to "1 even within a line (%, n, `...)
}

impl Motion {
    pub fn new(from: &It) -> Motion {
        Motion {
            pos: *from,
            linewise: false,
            inclusive: false,
            jump: false,
            keep_want: false,
            want_eol: false,
            numbered: false,
        }
    }
}

const fn k(c: u8) -> u32 {
    c as u32
}

fn motion_lines(e: &VimEngine, from: &It, delta: c_int, m: &mut Motion) -> bool {
    let mut line = from.line() + delta;
    let last = last_line(e);
    if line < 0 {
        line = 0;
    }
    if line > last {
        line = last;
    }
    if line == from.line() {
        return false;
    }
    m.pos = iter_line(e, line);
    if e.want_eol.get() {
        line_end(&mut m.pos);
    } else {
        set_vcol(&mut m.pos, e.curswant.get(), e.opt.get().tabstop);
    }
    m.linewise = true;
    m.keep_want = true;
    true
}

fn motion_line_nonblank(e: &VimEngine, line: c_int, m: &mut Motion) -> bool {
    if line < 0 || line > last_line(e) {
        return false;
    }
    m.pos = iter_line(e, line);
    first_nonblank(&mut m.pos);
    m.linewise = true;
    true
}

/// \<word\> pattern for * and #
fn word_pattern(word: &[u8], whole: bool) -> Vec<u8> {
    let mut s = Vec::new();
    let kw = char_class(get_char(word, 0), false) == 2;
    if whole && kw {
        s.extend_from_slice(b"\\<");
    }
    for &c in word {
        if b"\\/.*$^~[]".contains(&c) {
            s.push(b'\\');
        }
        s.push(c);
    }
    if whole && kw {
        s.extend_from_slice(b"\\>");
    }
    s
}

fn motion_section(e: &VimEngine, from: &It, count: c_int, forward: bool, brace: u32, m: &mut Motion) -> bool {
    let mut line = from.line();
    let last = last_line(e);
    for _ in 0..count {
        loop {
            line += if forward { 1 } else { -1 };
            if line <= 0 || line >= last {
                line = if line > last {
                    last
                } else if line < 0 {
                    0
                } else {
                    line
                };
                break;
            }
            let it = iter_line(e, line);
            if it.ch() == brace {
                break;
            }
        }
    }
    m.pos = iter_line(e, line);
    if forward && line == last && brace == k(b'{') {
        line_end(&mut m.pos);
    }
    !m.pos.same(from)
}

/// The pattern of the word under the cursor made the last search pattern
fn set_word_pattern(e: &VimEngine, ws: &It, we: &It, whole: bool, forward: bool) -> Vec<u8> {
    let word = ws.slice(we);
    let pat = word_pattern(&word, whole);
    *e.shared.last_pat.borrow_mut() = Some(Z::new(&pat));
    e.shared.last_star.set(true);
    e.shared.last_offset.set(Default::default());
    e.shared.last_fwd.set(forward);
    e.hl_active.set(true);
    pat
}

/// Where a motion goes (None: it cannot move)
///
pub fn do_motion(e: &VimEngine, cmd: &VimCmd, for_op: bool, from: &It) -> Option<Motion> {
    let mut m = Motion::new(from);
    let ok = motion(e, cmd, for_op, from, &mut m);
    ok.then_some(m)
}

fn motion(e: &VimEngine, cmd: &VimCmd, for_op: bool, from: &It, m: &mut Motion) -> bool {
    let n = count1(cmd);
    let (k0, k1) = (cmd.key[0], cmd.key[1]);
    let mut p = *from;
    let ts = e.opt.get().tabstop;

    if k1 == 0 {
        let Some(c) = char::from_u32(k0) else { return false };
        match c {
            'h' => {
                let mut i = 0;
                while i < n && !p.starts_line() {
                    p.back();
                    i += 1;
                }
                m.pos = p;
                return for_op || !p.same(from);
            }
            'l' => {
                let mut i = 0;
                while i < n && !p.ends_line() {
                    if !for_op {
                        let mut nx = p;
                        nx.fwd();
                        if nx.ends_line() {
                            break;
                        }
                    }
                    p.fwd();
                    i += 1;
                }
                m.pos = p;
                return for_op || !p.same(from);
            }
            'j' => return motion_lines(e, from, n, m),
            'k' => return motion_lines(e, from, -n, m),
            'w' | 'W' => {
                if !word_forward(&mut p, n, c == 'W', for_op) && !for_op {
                    return false;
                }
                m.pos = p;
                return true;
            }
            'b' | 'B' => {
                if !word_backward(&mut p, n, c == 'B') {
                    return false;
                }
                m.pos = p;
                return true;
            }
            'e' | 'E' => {
                if !word_end(&mut p, n, c == 'E') {
                    if !for_op {
                        return false;
                    }
                    p = end_of(&e.buf); // de on the last word: the rest
                }
                m.pos = p;
                m.inclusive = true;
                return true;
            }
            '0' => {
                p.set_line_off(0);
                m.pos = p;
                return true;
            }
            '^' => {
                first_nonblank(&mut p);
                m.pos = p;
                return true;
            }
            '$' => {
                let line = p.line() + n - 1;
                if line > last_line(e) {
                    return false;
                }
                p = iter_line(e, line);
                line_end(&mut p);
                m.want_eol = true;
                if !p.starts_line() {
                    p.back();
                    m.inclusive = true;
                }
                m.pos = p;
                return true;
            }
            '|' => {
                set_vcol(&mut p, n - 1, ts);
                clamp_normal(&mut p);
                m.pos = p;
                return true;
            }
            'G' => {
                m.jump = true;
                let line = if cmd.count > 0 { (cmd.count - 1).min(last_line(e)) } else { last_line(e) };
                return motion_line_nonblank(e, line, m);
            }
            '+' => return motion_line_nonblank(e, p.line() + n, m),
            '-' => return motion_line_nonblank(e, p.line() - n, m),
            '_' => return motion_line_nonblank(e, p.line() + n - 1, m),
            'f' | 'F' | 't' | 'T' => {
                let fwd = c == 'f' || c == 't';
                let till = c == 't' || c == 'T';
                e.shared.find_char.set(cmd.arg);
                e.shared.find_kind.set(k0);
                if !find_char(&mut p, cmd.arg, n, fwd, till, false) {
                    return false;
                }
                m.pos = p;
                m.inclusive = fwd;
                return true;
            }
            ';' | ',' => {
                if e.shared.find_kind.get() == 0 {
                    return false;
                }
                let mut kind = e.shared.find_kind.get();
                if c == ',' {
                    kind = if kind == k(b'f') {
                        k(b'F')
                    } else if kind == k(b'F') {
                        k(b'f')
                    } else if kind == k(b't') {
                        k(b'T')
                    } else {
                        k(b't')
                    };
                }
                let fwd = kind == k(b'f') || kind == k(b't');
                let till = kind == k(b't') || kind == k(b'T');
                if !find_char(&mut p, e.shared.find_char.get(), n, fwd, till, true) {
                    return false;
                }
                m.pos = p;
                m.inclusive = fwd;
                return true;
            }
            '%' => {
                m.jump = true;
                if cmd.count > 0 {
                    if cmd.count > 100 {
                        return false;
                    }
                    let lines = last_line(e) + 1;
                    return motion_line_nonblank(e, (cmd.count * lines + 99) / 100 - 1, m);
                }
                let host = host(e).match_pair(&mut p.0);
                if !host && !match_pair(&mut p) {
                    return false;
                }
                m.pos = p;
                m.inclusive = true;
                m.numbered = true;
                return true;
            }
            '{' | '}' => {
                m.jump = true;
                m.numbered = true;
                if !paragraph(&mut p, n, c == '}') {
                    return false;
                }
                m.pos = p;
                return true;
            }
            '(' | ')' => {
                m.jump = true;
                m.numbered = true;
                if !sentence(&mut p, n, c == ')') && c == ')' {
                    return false;
                }
                m.pos = p;
                return true;
            }
            'H' | 'M' | 'L' => {
                let (_, first, last) = host_visible_lines(e, 0, last_line(e));
                let last = last.min(last_line(e));
                let first = first.min(last);
                // The margins of 'scrolloff', except at the ends of the text
                let so = scroll_margin(e, first, last);
                let (top, bottom) =
                    (first + if first > 0 { so } else { 0 }, last - if last < last_line(e) { so } else { 0 });
                let line = if c == 'H' {
                    (first + n - 1).max(top).min(bottom)
                } else if c == 'L' {
                    (last - n + 1).min(bottom).max(top)
                } else {
                    (first + last) / 2
                };
                m.jump = true;
                return motion_line_nonblank(e, line, m);
            }
            'n' | 'N' => {
                let Some(pat) = e.shared.last_pat.borrow().as_ref().map(|z| z.b().to_vec()) else {
                    message(e, true, b"E35: No previous regular expression");
                    return false;
                };
                let fwd = if c == 'n' { e.shared.last_fwd.get() } else { !e.shared.last_fwd.get() };
                let Some(found) = search_offset(e, &pat, fwd, n, from, true) else { return false };
                m.pos = found;
                m.jump = true;
                m.numbered = true;
                (m.linewise, m.inclusive) = (e.shared.last_offset.get().line, e.shared.last_offset.get().end);
                return true;
            }
            '*' | '#' => {
                let Some((ws, we)) = word_under_cursor(e) else {
                    message(e, true, b"E348: No string under cursor");
                    return false;
                };
                let pat = set_word_pattern(e, &ws, &we, true, c == '*');
                history_add(e, k(b'/'), &pat);
                let start = ws;
                let Some(found) = search(e, &pat, c == '*', n, &start, false) else { return false };
                m.pos = found;
                m.jump = true;
                return true;
            }
            '`' | '\'' => {
                let Some(mk) = get_mark(e, cmd.arg) else {
                    message(e, true, b"E20: Mark not set");
                    return false;
                };
                m.jump = true;
                m.numbered = true;
                if c == '\'' {
                    return motion_line_nonblank(e, mk.line(), m);
                }
                m.pos = mk;
                return true;
            }
            _ => return false,
        }
    }
    if k0 == k(b'g') {
        let Some(c) = char::from_u32(k1) else { return false };
        match c {
            'g' => {
                m.jump = true;
                let line = if cmd.count > 0 { (cmd.count - 1).min(last_line(e)) } else { 0 };
                return motion_line_nonblank(e, line, m);
            }
            'e' | 'E' => {
                if !word_end_backward(&mut p, n, c == 'E') && (for_op || p.same(from)) {
                    return false;
                }
                m.pos = p;
                m.inclusive = true;
                return true;
            }
            '_' => {
                let line = p.line() + n - 1;
                if line > last_line(e) {
                    return false;
                }
                p = iter_line(e, line);
                line_end(&mut p);
                while !p.starts_line() {
                    let mut prev = p;
                    prev.back();
                    if !is_blank_char(prev.ch()) {
                        break;
                    }
                    p = prev;
                }
                if !p.starts_line() {
                    p.back();
                }
                m.pos = p;
                m.inclusive = true;
                return true;
            }
            'j' => return motion_lines(e, from, n, m),
            'k' => return motion_lines(e, from, -n, m),
            '0' => {
                p.set_line_off(0);
                m.pos = p;
                return true;
            }
            '^' => {
                first_nonblank(&mut p);
                m.pos = p;
                return true;
            }
            '$' => {
                let mut c2 = *cmd;
                c2.key[0] = k(b'$');
                c2.key[1] = 0;
                let mut mm = Motion::new(from);
                let ok = motion(e, &c2, for_op, from, &mut mm);
                *m = mm;
                return ok;
            }
            'm' | 'M' => {
                let mut end = p;
                line_end(&mut end);
                let len = end.line_off();
                p.set_line_off(len / 2);
                m.pos = p;
                return true;
            }
            'o' => {
                let target = (n - 1).max(0);
                p = iter_at(e, target);
                m.pos = p;
                m.jump = true;
                return true;
            }
            '*' | '#' => {
                let Some((ws, we)) = word_under_cursor(e) else { return false };
                let pat = set_word_pattern(e, &ws, &we, false, c == '*');
                history_add(e, k(b'/'), &pat);
                let start = ws;
                let Some(found) = search(e, &pat, c == '*', n, &start, false) else { return false };
                m.pos = found;
                m.jump = true;
                return true;
            }
            'd' | 'D' => {
                let Some((ws, we)) = word_under_cursor(e) else { return false };
                let pat = set_word_pattern(e, &ws, &we, true, true);
                let start = start_of(&e.buf);
                let found = compile(&pat, false, false).and_then(|re| search_at(gbuf(e), &re, &start));
                highlight_search(e);
                let Some((ms, _)) = found else { return false };
                m.pos = ms;
                m.jump = true;
                return true;
            }
            _ => return false,
        }
    }
    if k0 == k(b'[') || k0 == k(b']') {
        let fwd = k0 == k(b']');
        if k1 == k(b'(') || k1 == k(b'{') || k1 == k(b')') || k1 == k(b'}') {
            if !unmatched(&mut p, k1, n) {
                return false;
            }
            m.pos = p;
            m.jump = true;
            return true;
        }
        // [[ ]] : '{' in column 0; [] ][ : '}' in column 0
        let brace = if k1 == k0 { k(b'{') } else { k(b'}') };
        m.jump = true;
        return motion_section(e, from, n, fwd, brace, m);
    }
    false
}

/// Apply a motion as a cursor move (Normal and Visual modes)
///
pub fn move_cursor(e: &VimEngine, m: &Motion) {
    if m.jump {
        push_jump(e);
    }
    let mut pos = m.pos;
    if e.mode.get() == VimMode::Normal || (is_visual(e.mode.get()) && !m.want_eol) {
        clamp_normal(&mut pos);
    }
    set_cursor(e, &pos);
    if !m.keep_want {
        e.curswant.set(vcol(&pos, e.opt.get().tabstop));
        e.want_eol.set(m.want_eol);
    }
    if e.mode.get() == VimMode::VisualBlock {
        e.vis_eol.set(m.want_eol || (m.keep_want && e.want_eol.get()));
        update_visual(e);
    }
}
