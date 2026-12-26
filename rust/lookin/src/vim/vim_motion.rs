//! Vim motions and text objects on GtkTextIter (vim/vim_motion.rs)

#![forbid(unsafe_code)]

use super::vim_text::{at_line, It};
use crate::glib::{unichar_isalnum, unichar_ispunct, unichar_isspace, unichar_iswide};
use gtk4::prelude::*;

/// Character class for word motions: 0 blank, 1 punctuation, 2 keyword
pub fn char_class(c: u32, big: bool) -> i32 {
    if c == b' ' as u32 || c == b'\t' as u32 || c == 0 || c == b'\n' as u32 || c == b'\r' as u32 || c == 0xA0 {
        return 0;
    }
    if big {
        return 2;
    }
    if c == b'_' as u32 || unichar_isalnum(c) || (c >= 0x100 && !unichar_ispunct(c) && !unichar_isspace(c)) {
        return 2;
    }
    1
}

pub(super) fn is_blank(c: u32) -> bool {
    c == b' ' as u32 || c == b'\t' as u32 || c == 0xA0
}

/// On a newline character (not the buffer end)
pub(super) fn on_newline(it: &It) -> bool {
    it.ends_line() && !it.is_end()
}

impl It {
    fn on_empty_line(&self) -> bool {
        self.starts_line() && self.ends_line()
    }
}

/// Two columns wide (CJK...)
pub fn char_is_wide(c: u32) -> bool {
    unichar_iswide(c)
}

fn char_width(c: u32, vcol: i32, tabstop: i32) -> i32 {
    if c == b'\t' as u32 {
        return tabstop - (vcol % tabstop);
    }
    if char_is_wide(c) {
        2
    } else {
        1
    }
}

impl It {
    /// Virtual (screen) column of iter, tabs expanded with tabstop
    pub fn vcol(&self, mut tabstop: i32) -> i32 {
        if tabstop <= 0 {
            tabstop = 8;
        }
        let mut p = *self;
        p.set_line_off(0);
        let mut v = 0;
        while p < *self {
            v += char_width(p.ch(), v, tabstop);
            p.fwd();
        }
        v
    }

    /// Virtual column just after the character at iter
    pub fn vcol_end(&self, mut tabstop: i32) -> i32 {
        if tabstop <= 0 {
            tabstop = 8;
        }
        let v = self.vcol(tabstop);
        if self.ends_line() {
            return v + 1;
        }
        v + char_width(self.ch(), v, tabstop)
    }

    /// Move iter on its line to the character covering vcol (or the line end)
    pub fn set_vcol(&mut self, vc: i32, mut tabstop: i32) {
        if tabstop <= 0 {
            tabstop = 8;
        }
        self.set_line_off(0);
        let mut v = 0;
        while !self.ends_line() {
            let w = char_width(self.ch(), v, tabstop);
            if v + w > vc {
                break;
            }
            v += w;
            self.fwd();
        }
    }

    /// To the newline of the line (buffer end on the last line)
    pub fn line_end(&mut self) {
        if !self.ends_line() {
            self.fwd_to_line_end();
        }
    }

    /// To the first non-blank character of the line (its end when blank)
    pub fn first_nonblank(&mut self) {
        self.set_line_off(0);
        while !self.ends_line() && is_blank(self.ch()) {
            self.fwd();
        }
    }

    /// Normal-mode position: back from the line end onto the last character
    pub fn clamp_normal(&mut self) {
        if self.ends_line() && !self.starts_line() {
            self.back();
        }
    }
}

pub fn line_is_empty(buf: &gtk4::TextBuffer, line: i32) -> bool {
    at_line(buf, line).ends_line()
}

/// Only spaces / tabs
pub fn line_is_blank(buf: &gtk4::TextBuffer, line: i32) -> bool {
    let mut it = at_line(buf, line);
    it.first_nonblank();
    it.ends_line()
}

/// Width of the leading whitespace of a line, in columns
pub fn line_indent(buf: &gtk4::TextBuffer, line: i32, tabstop: i32) -> i32 {
    let mut it = at_line(buf, line);
    it.first_nonblank();
    it.vcol(tabstop)
}

// ---------------------------------------------------------------------------
// Words
// ---------------------------------------------------------------------------

pub(super) fn cls_at(it: &It, big: bool) -> i32 {
    if it.ends_line() {
        return 0;
    }
    char_class(it.ch(), big)
}

impl It {
    /// w W (for_operator: dw / cw stop at the end of the line)
    pub fn word_forward(&mut self, mut count: i32, big: bool, for_operator: bool) -> bool {
        let mut moved = false;
        if count < 1 {
            count = 1;
        }
        for i in 0..count {
            let before = *self;
            if self.is_end() {
                break;
            }
            let start_line = self.line();
            let sc = cls_at(self, big);
            if sc != 0 {
                while !self.ends_line() && cls_at(self, big) == sc {
                    self.fwd();
                }
            }
            let last = i == count - 1;
            while !self.is_end() {
                if self.ends_line() {
                    if for_operator && last && self.line() == start_line && !self.same(&before) {
                        break; // dw on the last word of a line keeps the newline
                    }
                    self.fwd();
                    if self.on_empty_line() {
                        break;
                    }
                    continue;
                }
                if is_blank(self.ch()) {
                    self.fwd();
                    continue;
                }
                break;
            }
            if self.same(&before) {
                break;
            }
            moved = true;
        }
        moved
    }

    /// e E
    pub fn word_end(&mut self, mut count: i32, big: bool) -> bool {
        let mut moved = false;
        if count < 1 {
            count = 1;
        }
        for _ in 0..count {
            let mut p = *self;
            p.fwd();
            while !p.is_end() && (p.ends_line() || is_blank(p.ch())) {
                p.fwd();
            }
            if p.is_end() {
                break;
            }
            let sc = cls_at(&p, big);
            loop {
                let mut next = p;
                next.fwd();
                if next.ends_line() || cls_at(&next, big) != sc {
                    break;
                }
                p = next;
            }
            *self = p;
            moved = true;
        }
        moved
    }

    /// b B
    pub fn word_backward(&mut self, mut count: i32, big: bool) -> bool {
        let mut moved = false;
        if count < 1 {
            count = 1;
        }
        for _ in 0..count {
            let mut p = *self;
            if !p.back() {
                break;
            }
            let mut stop_empty = false;
            loop {
                if on_newline(&p) {
                    if p.starts_line() {
                        stop_empty = true;
                        break;
                    }
                    if !p.back() {
                        break;
                    }
                    continue;
                }
                if is_blank(p.ch()) {
                    if !p.back() {
                        break;
                    }
                    continue;
                }
                break;
            }
            if !stop_empty {
                let sc = cls_at(&p, big);
                loop {
                    let mut prev = p;
                    if !prev.back() {
                        break;
                    }
                    if prev.ends_line() || cls_at(&prev, big) != sc {
                        break;
                    }
                    p = prev;
                }
            }
            *self = p;
            moved = true;
        }
        moved
    }

    /// ge gE
    pub fn word_end_backward(&mut self, mut count: i32, big: bool) -> bool {
        let mut moved = false;
        if count < 1 {
            count = 1;
        }
        for _ in 0..count {
            let mut p = *self;
            let sc = cls_at(&p, big);
            let mut ok = true;
            if sc != 0 {
                loop {
                    if !p.back() {
                        ok = false;
                        break;
                    }
                    if p.ends_line() || cls_at(&p, big) != sc {
                        break;
                    }
                }
            } else if !p.back() {
                ok = false;
            }
            if !ok {
                *self = p; // the start of the text
                break;
            }
            loop {
                if on_newline(&p) {
                    if p.starts_line() {
                        break;
                    }
                    if !p.back() {
                        break;
                    }
                    continue;
                }
                if is_blank(p.ch()) {
                    if !p.back() {
                        break;
                    }
                    continue;
                }
                break;
            }
            *self = p;
            moved = true;
        }
        moved
    }
}

// ---------------------------------------------------------------------------
// Characters, brackets, paragraphs, sentences
// ---------------------------------------------------------------------------

impl It {
    /// f F t T on the current line
    pub fn find_char(&mut self, c: u32, mut count: i32, forward: bool, till: bool, skip_adjacent: bool) -> bool {
        if count < 1 {
            count = 1;
        }
        let mut p = *self;
        if till && skip_adjacent {
            let mut q = p;
            let ok = if forward {
                q.fwd();
                !q.ends_line()
            } else {
                !q.starts_line() && q.back()
            };
            if ok && q.ch() == c {
                p = q;
            }
        }
        for _ in 0..count {
            loop {
                if forward {
                    if p.ends_line() {
                        return false;
                    }
                    p.fwd();
                    if p.ends_line() {
                        return false;
                    }
                } else {
                    if p.starts_line() {
                        return false;
                    }
                    p.back();
                }
                if p.ch() == c {
                    break;
                }
            }
        }
        if till {
            if forward {
                p.back();
            } else {
                p.fwd();
            }
        }
        *self = p;
        true
    }
}

/// The partner of a bracket and whether it opens
fn bracket_partner(c: u32) -> Option<(u32, bool)> {
    Some(match char::from_u32(c)? {
        '(' => (')' as u32, true),
        '[' => (']' as u32, true),
        '{' => ('}' as u32, true),
        ')' => ('(' as u32, false),
        ']' => ('[' as u32, false),
        '}' => ('{' as u32, false),
        _ => return None,
    })
}

/// From p on c, find its partner (nested pairs skipped)
pub(super) fn find_partner(p: &mut It, c: u32, partner: u32, forward: bool) -> bool {
    let mut depth = 0;
    let mut q = *p;
    loop {
        let ok = if forward { q.fwd() } else { q.back() };
        if !ok || q.is_end() {
            return false;
        }
        let ch = q.ch();
        if ch == c {
            depth += 1;
        } else if ch == partner {
            if depth == 0 {
                *p = q;
                return true;
            }
            depth -= 1;
        }
    }
}

impl It {
    /// % : jump to the matching bracket
    pub fn match_pair(&mut self) -> bool {
        let mut p = *self;
        let mut found = None;
        while !p.ends_line() {
            found = bracket_partner(p.ch());
            if found.is_some() {
                break;
            }
            p.fwd();
        }
        let Some((partner, is_open)) = found else { return false };
        let c = p.ch();
        if !find_partner(&mut p, c, partner, is_open) {
            return false;
        }
        *self = p;
        true
    }

    /// [( [{ ]) ]} : the count-th unmatched open / close bracket
    pub fn unmatched(&mut self, bracket: u32, mut count: i32) -> bool {
        let Some((partner, is_open)) = bracket_partner(bracket) else { return false };
        if count < 1 {
            count = 1;
        }
        let mut p = *self;
        for i in 0..count {
            // An open bracket is searched backward, a close one forward
            if !find_partner(&mut p, partner, bracket, !is_open) {
                if i > 0 {
                    *self = p;
                    return true;
                }
                return false;
            }
        }
        *self = p;
        true
    }

    /// { } : previous / next empty line, or the start / end of the text; false:
    /// fewer than count of them
    pub fn paragraph(&mut self, count: i32, forward: bool) -> bool {
        let buf = self.0.buffer();
        let empty = |line: i32| buf.iter_at_line(line).is_some_and(|it| it.ends_line());
        let last = buf.line_count() - 1;
        let edge = if forward { last } else { 0 };
        let step = if forward { 1 } else { -1 };
        let mut line = self.line();
        let count = count.max(1);
        for i in 0..count {
            while line != edge && empty(line) {
                line += step;
            }
            while line != edge && !empty(line) {
                line += step;
            }
            if line == edge && !empty(line) {
                if i < count - 1 {
                    return false;
                }
                *self = It(if forward { buf.end_iter() } else { buf.start_iter() });
                return true;
            }
        }
        *self = It(buf.iter_at_line(line).unwrap_or_else(|| buf.end_iter()));
        true
    }
}

fn is_sentence_end_char(c: u32) -> bool {
    c == b'.' as u32 || c == b'!' as u32 || c == b'?' as u32
}

fn is_closing_char(c: u32) -> bool {
    c == b')' as u32 || c == b']' as u32 || c == b'"' as u32 || c == b'\'' as u32
}

/// Does a sentence start at p?
pub(super) fn sentence_starts_at(p: &It) -> bool {
    if p.is_start() {
        return true;
    }
    if p.on_empty_line() {
        return true;
    }
    let c = p.ch();
    if p.is_end() || is_blank(c) || on_newline(p) {
        return false;
    }
    let mut q = *p;
    let mut saw_space = false;
    let mut saw_empty_line = false;
    while q.back() {
        if on_newline(&q) {
            saw_space = true;
            if q.starts_line() {
                saw_empty_line = true;
            }
            continue;
        }
        if is_blank(q.ch()) {
            saw_space = true;
            continue;
        }
        break;
    }
    if saw_empty_line {
        return true;
    }
    if !saw_space {
        return false;
    }
    if q.is_start() && is_blank(q.ch()) {
        return true;
    }
    while is_closing_char(q.ch()) {
        if !q.back() {
            return false;
        }
    }
    is_sentence_end_char(q.ch())
}

impl It {
    /// ( ) : previous / next sentence start
    pub fn sentence(&mut self, mut count: i32, forward: bool) -> bool {
        if count < 1 {
            count = 1;
        }
        let mut p = *self;
        let mut moved = false;
        for _ in 0..count {
            let mut q = p;
            let mut found = false;
            if forward {
                while q.fwd() {
                    if sentence_starts_at(&q) {
                        found = true;
                        break;
                    }
                }
                if !found {
                    q.fwd_to_end();
                    found = !q.same(&p);
                }
            } else {
                while q.back() {
                    if sentence_starts_at(&q) {
                        found = true;
                        break;
                    }
                }
                if !found && !q.same(&p) {
                    found = true;
                }
            }
            if !found {
                break;
            }
            p = q;
            moved = true;
        }
        if moved {
            *self = p;
        }
        moved
    }
}
