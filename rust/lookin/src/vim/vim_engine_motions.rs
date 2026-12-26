//! Vim engine: motions (h j k l, words, f / t, %, marks, searches...) for the
//! cursor, Visual mode and operators (vim_engine_motions.c)

#![forbid(unsafe_code)]

use super::vim_engine::*;
use super::vim_motion::char_class;
use super::vim_parse::VimCmd;
use super::vim_regex::{compile, search_at};
use super::vim_text::{end_of, get_char, start_of, It};
use crate::vim::vim_engine::VimMode;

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

impl VimEngine {
    fn motion_lines(&self, from: &It, delta: i32, m: &mut Motion) -> bool {
        let mut line = from.line() + delta;
        let last = self.last_line();
        if line < 0 {
            line = 0;
        }
        if line > last {
            line = last;
        }
        if line == from.line() {
            return false;
        }
        m.pos = self.iter_line(line);
        if self.want_eol.get() {
            m.pos.line_end();
        } else {
            m.pos.set_vcol(self.curswant.get(), self.opt.get().tabstop);
        }
        m.linewise = true;
        m.keep_want = true;
        true
    }

    fn motion_line_nonblank(&self, line: i32, m: &mut Motion) -> bool {
        if line < 0 || line > self.last_line() {
            return false;
        }
        m.pos = self.iter_line(line);
        m.pos.first_nonblank();
        m.linewise = true;
        true
    }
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

impl VimEngine {
    fn motion_section(&self, from: &It, count: i32, forward: bool, brace: u32, m: &mut Motion) -> bool {
        let mut line = from.line();
        let last = self.last_line();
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
                let it = self.iter_line(line);
                if it.ch() == brace {
                    break;
                }
            }
        }
        m.pos = self.iter_line(line);
        if forward && line == last && brace == k(b'{') {
            m.pos.line_end();
        }
        !m.pos.same(from)
    }

    /// The pattern of the word under the cursor made the last search pattern
    fn set_word_pattern(&self, ws: &It, we: &It, whole: bool, forward: bool) -> Vec<u8> {
        let word = ws.slice(we);
        let pat = word_pattern(&word, whole);
        *self.shared.last_pat.borrow_mut() = Some(Z::new(&pat));
        self.shared.last_star.set(true);
        self.shared.last_offset.set(Default::default());
        self.shared.last_fwd.set(forward);
        self.hl_active.set(true);
        pat
    }

    /// Where a motion goes (None: it cannot move)
    ///
    pub fn do_motion(&self, cmd: &VimCmd, for_op: bool, from: &It) -> Option<Motion> {
        let mut m = Motion::new(from);
        let ok = self.motion(cmd, for_op, from, &mut m);
        ok.then_some(m)
    }

    /// The motions which jump: %, paragraphs, sentences, the screen, searches, marks
    fn motion_jump(&self, cmd: &VimCmd, c: char, from: &It, m: &mut Motion) -> bool {
        let n = cmd.count1();
        let mut p = *from;
        match c {
            '%' => {
                m.jump = true;
                if cmd.count > 0 {
                    if cmd.count > 100 {
                        return false;
                    }
                    let lines = self.last_line() + 1;
                    return self.motion_line_nonblank((cmd.count * lines + 99) / 100 - 1, m);
                }
                let host = self.host().match_pair(&mut p.0);
                if !host && !p.match_pair() {
                    return false;
                }
                m.pos = p;
                m.inclusive = true;
                m.numbered = true;
                true
            }
            '{' | '}' => {
                m.jump = true;
                m.numbered = true;
                if !p.paragraph(n, c == '}') {
                    return false;
                }
                m.pos = p;
                true
            }
            '(' | ')' => {
                m.jump = true;
                m.numbered = true;
                if !p.sentence(n, c == ')') && c == ')' {
                    return false;
                }
                m.pos = p;
                true
            }
            'H' | 'M' | 'L' => {
                let (_, first, last) = self.host_visible_lines(0, self.last_line());
                let last = last.min(self.last_line());
                let first = first.min(last);
                // The margins of 'scrolloff', except at the ends of the text
                let so = self.scroll_margin(first, last);
                let (top, bottom) =
                    (first + if first > 0 { so } else { 0 }, last - if last < self.last_line() { so } else { 0 });
                let line = if c == 'H' {
                    (first + n - 1).max(top).min(bottom)
                } else if c == 'L' {
                    (last - n + 1).min(bottom).max(top)
                } else {
                    (first + last) / 2
                };
                m.jump = true;
                self.motion_line_nonblank(line, m)
            }
            'n' | 'N' => {
                let Some(pat) = self.shared.last_pat.borrow().as_ref().map(|z| z.b().to_vec()) else {
                    self.message(true, b"E35: No previous regular expression");
                    return false;
                };
                let fwd = if c == 'n' { self.shared.last_fwd.get() } else { !self.shared.last_fwd.get() };
                let Some(found) = self.search_offset(&pat, fwd, n, from, true) else { return false };
                m.pos = found;
                m.jump = true;
                m.numbered = true;
                (m.linewise, m.inclusive) = (self.shared.last_offset.get().line, self.shared.last_offset.get().end);
                true
            }
            '*' | '#' => {
                let Some((ws, we)) = self.word_under_cursor() else {
                    self.message(true, b"E348: No string under cursor");
                    return false;
                };
                let pat = self.set_word_pattern(&ws, &we, true, c == '*');
                self.history_add(k(b'/'), &pat);
                let start = ws;
                let Some(found) = self.search(&pat, c == '*', n, &start, false) else { return false };
                m.pos = found;
                m.jump = true;
                true
            }
            '`' | '\'' => {
                let Some(mk) = self.get_mark(cmd.arg) else {
                    self.message(true, b"E20: Mark not set");
                    return false;
                };
                m.jump = true;
                m.numbered = true;
                if c == '\'' {
                    return self.motion_line_nonblank(mk.line(), m);
                }
                m.pos = mk;
                true
            }
            _ => false,
        }
    }

    /// The motions of one key
    fn motion_plain(&self, cmd: &VimCmd, for_op: bool, from: &It, m: &mut Motion) -> bool {
        let n = cmd.count1();
        let mut p = *from;
        let k0 = cmd.key[0];
        let ts = self.opt.get().tabstop;
        let Some(c) = char::from_u32(k0) else { return false };
        match c {
            'h' => {
                let mut i = 0;
                while i < n && !p.starts_line() {
                    p.back();
                    i += 1;
                }
                m.pos = p;
                for_op || !p.same(from)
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
                for_op || !p.same(from)
            }
            'j' => self.motion_lines(from, n, m),
            'k' => self.motion_lines(from, -n, m),
            'w' | 'W' => {
                if !p.word_forward(n, c == 'W', for_op) && !for_op {
                    return false;
                }
                m.pos = p;
                true
            }
            'b' | 'B' => {
                if !p.word_backward(n, c == 'B') {
                    return false;
                }
                m.pos = p;
                true
            }
            'e' | 'E' => {
                if !p.word_end(n, c == 'E') {
                    if !for_op {
                        return false;
                    }
                    p = end_of(&self.buf); // de on the last word: the rest
                }
                m.pos = p;
                m.inclusive = true;
                true
            }
            '0' => {
                p.set_line_off(0);
                m.pos = p;
                true
            }
            '^' => {
                p.first_nonblank();
                m.pos = p;
                true
            }
            '$' => {
                let line = p.line() + n - 1;
                if line > self.last_line() {
                    return false;
                }
                p = self.iter_line(line);
                p.line_end();
                m.want_eol = true;
                if !p.starts_line() {
                    p.back();
                    m.inclusive = true;
                }
                m.pos = p;
                true
            }
            '|' => {
                p.set_vcol(n - 1, ts);
                p.clamp_normal();
                m.pos = p;
                true
            }
            'G' => {
                m.jump = true;
                let line = if cmd.count > 0 { (cmd.count - 1).min(self.last_line()) } else { self.last_line() };
                self.motion_line_nonblank(line, m)
            }
            '+' => self.motion_line_nonblank(p.line() + n, m),
            '-' => self.motion_line_nonblank(p.line() - n, m),
            '_' => self.motion_line_nonblank(p.line() + n - 1, m),
            'f' | 'F' | 't' | 'T' => {
                let fwd = c == 'f' || c == 't';
                let till = c == 't' || c == 'T';
                self.shared.find_char.set(cmd.arg);
                self.shared.find_kind.set(k0);
                if !p.find_char(cmd.arg, n, fwd, till, false) {
                    return false;
                }
                m.pos = p;
                m.inclusive = fwd;
                true
            }
            ';' | ',' => {
                if self.shared.find_kind.get() == 0 {
                    return false;
                }
                let mut kind = self.shared.find_kind.get();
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
                if !p.find_char(self.shared.find_char.get(), n, fwd, till, true) {
                    return false;
                }
                m.pos = p;
                m.inclusive = fwd;
                true
            }
            _ => self.motion_jump(cmd, c, from, m),
        }
    }

    /// The motions after g
    fn motion_g(&self, cmd: &VimCmd, for_op: bool, from: &It, m: &mut Motion) -> bool {
        let n = cmd.count1();
        let mut p = *from;
        let k1 = cmd.key[1];
        let Some(c) = char::from_u32(k1) else { return false };
        match c {
            'g' => {
                m.jump = true;
                let line = if cmd.count > 0 { (cmd.count - 1).min(self.last_line()) } else { 0 };
                self.motion_line_nonblank(line, m)
            }
            'e' | 'E' => {
                if !p.word_end_backward(n, c == 'E') && (for_op || p.same(from)) {
                    return false;
                }
                m.pos = p;
                m.inclusive = true;
                true
            }
            '_' => {
                let line = p.line() + n - 1;
                if line > self.last_line() {
                    return false;
                }
                p = self.iter_line(line);
                p.line_end();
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
                true
            }
            'j' => self.motion_lines(from, n, m),
            'k' => self.motion_lines(from, -n, m),
            '0' => {
                p.set_line_off(0);
                m.pos = p;
                true
            }
            '^' => {
                p.first_nonblank();
                m.pos = p;
                true
            }
            '$' => {
                let mut c2 = *cmd;
                c2.key[0] = k(b'$');
                c2.key[1] = 0;
                let mut mm = Motion::new(from);
                let ok = self.motion(&c2, for_op, from, &mut mm);
                *m = mm;
                ok
            }
            'm' | 'M' => {
                let mut end = p;
                end.line_end();
                let len = end.line_off();
                p.set_line_off(len / 2);
                m.pos = p;
                true
            }
            'o' => {
                let target = (n - 1).max(0);
                p = self.iter_at(target);
                m.pos = p;
                m.jump = true;
                true
            }
            '*' | '#' => {
                let Some((ws, we)) = self.word_under_cursor() else { return false };
                let pat = self.set_word_pattern(&ws, &we, false, c == '*');
                self.history_add(k(b'/'), &pat);
                let start = ws;
                let Some(found) = self.search(&pat, c == '*', n, &start, false) else { return false };
                m.pos = found;
                m.jump = true;
                true
            }
            'd' | 'D' => {
                let Some((ws, we)) = self.word_under_cursor() else { return false };
                let pat = self.set_word_pattern(&ws, &we, true, true);
                let start = start_of(&self.buf);
                let found = compile(&pat, false, false).and_then(|re| search_at(self.gbuf(), &re, &start));
                self.highlight_search();
                let Some((ms, _)) = found else { return false };
                m.pos = ms;
                m.jump = true;
                true
            }
            _ => false,
        }
    }

    fn motion(&self, cmd: &VimCmd, for_op: bool, from: &It, m: &mut Motion) -> bool {
        let n = cmd.count1();
        let (k0, k1) = (cmd.key[0], cmd.key[1]);
        let mut p = *from;

        if k1 == 0 {
            return self.motion_plain(cmd, for_op, from, m);
        }
        if k0 == k(b'g') {
            return self.motion_g(cmd, for_op, from, m);
        }
        if k0 == k(b'[') || k0 == k(b']') {
            let fwd = k0 == k(b']');
            if k1 == k(b'(') || k1 == k(b'{') || k1 == k(b')') || k1 == k(b'}') {
                if !p.unmatched(k1, n) {
                    return false;
                }
                m.pos = p;
                m.jump = true;
                return true;
            }
            // [[ ]] : '{' in column 0; [] ][ : '}' in column 0
            let brace = if k1 == k0 { k(b'{') } else { k(b'}') };
            m.jump = true;
            return self.motion_section(from, n, fwd, brace, m);
        }
        false
    }

    /// Apply a motion as a cursor move (Normal and Visual modes)
    ///
    pub fn move_cursor(&self, m: &Motion) {
        if m.jump {
            self.push_jump();
        }
        let mut pos = m.pos;
        if self.mode.get() == VimMode::Normal || (self.mode.get().is_visual() && !m.want_eol) {
            pos.clamp_normal();
        }
        self.set_cursor(&pos);
        if !m.keep_want {
            self.curswant.set(pos.vcol(self.opt.get().tabstop));
            self.want_eol.set(m.want_eol);
        }
        if self.mode.get() == VimMode::VisualBlock {
            self.vis_eol.set(m.want_eol || (m.keep_want && self.want_eol.get()));
            self.update_visual();
        }
    }
}
