//! Vim engine: line operations shared with Ex commands, and the operators
//! (d c y > < = gq g~ ...) over a motion or a Visual range (vim_engine_ops.c)

#![forbid(unsafe_code)]

use super::vim_engine::*;
use super::vim_engine_motions::Motion;
use super::vim_keys::ctrl;
use super::vim_motion::{char_class, line_indent, line_is_blank, line_is_empty};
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

// ---------------------------------------------------------------------------
// Line operations shared with Ex commands
// ---------------------------------------------------------------------------

impl VimEngine {
    /// Text of lines l1..l2 with a final newline (register format)
    ///
    fn lines_text(&self, l1: i32, l2: i32) -> Vec<u8> {
        let s = self.iter_line(l1);
        let mut t = self.iter_line(l2);
        t.line_end();
        vim_cat!(buf_slice(&self.buf, &s, &t), b"\n")
    }

    pub fn delete_lines(&self, l1: i32, mut l2: i32, reg: u32, to_register: bool) {
        let last = self.last_line();
        if l2 > last {
            l2 = last;
        }
        if l1 > l2 {
            return;
        }
        if to_register {
            let text = self.lines_text(l1, l2);
            self.reg_set(reg, &text, RegType::Line, RegOp::Delete);
        }
        let mut s = self.iter_line(l1);
        let mut t;
        if l2 < last {
            t = self.iter_line(l2 + 1);
        } else {
            t = end_of(&self.buf);
            if l1 > 0 {
                // Deleting the last lines: the newline before them goes too
                s = self.iter_line(l1 - 1);
                s.line_end();
            }
        }
        self.delete(&mut s, &mut t);
        self.set_mark(b'[' as u32, &s);
        self.set_mark(b']' as u32, &s);
        self.set_mark(b'.' as u32, &s);
        self.set_cursor_line(l1.min(self.last_line()), true);
    }

    pub fn put_lines(&self, after_line: i32, text: &[u8]) {
        let last = self.last_line();
        if after_line >= last {
            let mut it = end_of(&self.buf);
            let body = text.strip_suffix(b"\n").unwrap_or(text);
            self.insert_text(&mut it, &vim_cat!(b"\n", body));
        } else {
            let mut it = self.iter_line(after_line + 1);
            self.insert_text(&mut it, text);
        }
    }

    pub fn shift_lines(&self, l1: i32, l2: i32, amount: i32) {
        let sw = if self.opt.get().shiftwidth > 0 { self.opt.get().shiftwidth } else { self.opt.get().tabstop };
        let mut l = l1;
        while l <= l2 && l <= self.last_line() {
            if !line_is_empty(&self.buf, l) {
                let ind = line_indent(&self.buf, l, self.opt.get().tabstop);
                let mut w = ind + amount * sw;
                if amount < 0 && w < 0 {
                    w = 0;
                }
                self.set_line_indent(l, w);
            }
            l += 1;
        }
    }

    pub fn join_lines(&self, l1: i32, mut l2: i32, spaces: bool) {
        let last = self.last_line();
        if l2 > last {
            l2 = last;
        }
        let mut moved: Option<It> = None;
        for _ in l1..l2 {
            let mut end = self.iter_line(l1);
            end.line_end();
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
            self.delete(&mut end, &mut next);
            // One space between the lines, none after white space, before ')'
            // or when either side is empty; the cursor goes to the join
            let add_space = spaces && !ends_space && !next_empty && nc != b')' as u32 && !end.starts_line();
            if add_space {
                self.insert_text(&mut end, b" ");
            }
            let mut cursor_it = self.iter_at(pos);
            if !add_space && cursor_it.ends_line() && !cursor_it.starts_line() {
                cursor_it.back();
            }
            moved = Some(cursor_it);
        }
        if let Some(mut cursor_it) = moved {
            cursor_it.clamp_normal();
            self.set_cursor(&cursor_it);
            self.remember_column();
        }
    }

    pub fn align_lines(&self, l1: i32, l2: i32, how: u8, width: i32) {
        let mut l = l1;
        while l <= l2 && l <= self.last_line() {
            let text = self.line_text(l);
            let trimmed = crate::glib::strip(&text).to_vec();
            let len = strlen(&trimmed) as i64;
            let ind = match how {
                b'c' => ((width as i64 - len) / 2).max(0),
                b'r' => (width as i64 - len).max(0),
                _ => width as i64, // :left [indent]
            } as i32;
            let mut s = self.iter_line(l);
            let mut t = s;
            t.line_end();
            self.delete(&mut s, &mut t);
            if !trimmed.is_empty() {
                let mut line = Vec::new();
                push_n(&mut line, b' ', ind);
                line.extend_from_slice(&trimmed);
                self.insert_text(&mut s, &line);
            }
            l += 1;
        }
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

impl VimEngine {
    /// = : indent from the previous non-blank line and the brackets
    fn reindent_lines(&self, l1: i32, l2: i32) {
        let sw = if self.opt.get().shiftwidth > 0 { self.opt.get().shiftwidth } else { self.opt.get().tabstop };
        let mut l = l1;
        while l <= l2 && l <= self.last_line() {
            if line_is_blank(&self.buf, l) {
                self.set_line_indent(l, 0);
                l += 1;
                continue;
            }
            let mut p = l - 1;
            while p >= 0 && line_is_blank(&self.buf, p) {
                p -= 1;
            }
            let mut ind = 0;
            if p >= 0 {
                ind = line_indent(&self.buf, p, self.opt.get().tabstop);
                let prev_text = self.line_text(p);
                let prev = chomp(&prev_text);
                if let Some(&c) = prev.last() {
                    if b"{([".contains(&c) {
                        ind += sw;
                    }
                }
            }
            let cur = self.line_text(l);
            let c = cur.iter().copied().find(|&c| c != b' ' && c != b'\t').unwrap_or(0);
            if c == b'}' || c == b')' || c == b']' {
                ind -= sw;
            }
            self.set_line_indent(l, ind.max(0));
            l += 1;
        }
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

impl VimEngine {
    pub fn line_lead(&self, line: &[u8]) -> Lead {
        let blank = |c: &u8| *c == b' ' || *c == b'\t';
        let n = line.iter().take_while(|c| blank(c)).count();
        let mark = self.host().comment_mark();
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
}

/// A line cut at the blanks before column width; the lines after the first
/// start with lead
pub fn wrap_line(text: &[u8], lead: &[u8], width: i32, tabstop: i32) -> Vec<Vec<u8>> {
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

impl VimEngine {
    /// gq : wrap the paragraphs of lines l1..l2 at textwidth; returns the last line
    fn format_lines(&self, l1: i32, mut l2: i32) -> i32 {
        let o = self.opt.get();
        let width = if o.textwidth > 0 { o.textwidth } else { 79 };
        let mut l = l1;
        while l <= l2 && l <= self.last_line() {
            let first = self.line_text(l);
            let lead = self.line_lead(&first);
            let body = |line: &[u8], lead: &Lead| line[lead.indent.len() + lead.mark.len()..].to_vec();
            if body(&first, &lead).is_empty() {
                l += 1;
                continue;
            }
            let mut joined = first;
            let mut pe = l;
            while pe < l2 {
                let line = self.line_text(pe + 1);
                let next = self.line_lead(&line);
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
            let mut s = self.iter_line(l);
            let mut t = self.iter_line(pe);
            t.line_end();
            if s.slice(&t) != out {
                self.delete(&mut s, &mut t);
                self.insert_text(&mut s, &out);
            }
            let delta = lines.len() as i32 - (pe - l + 1);
            l2 += delta;
            l = pe + delta + 1;
        }
        l2.min(self.last_line())
    }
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

impl VimEngine {
    pub fn transform_span(&self, a: i32, b: i32, how: u32) {
        if b <= a {
            return;
        }
        let text = self.slice(a, b);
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
            let mut s = self.iter_at(a);
            let mut t = self.iter_at(b);
            self.delete(&mut s, &mut t);
            self.insert_text(&mut s, &out);
        }
    }
}

// ---------------------------------------------------------------------------
// Operators
// ---------------------------------------------------------------------------

impl VimEngine {
    pub fn range_iters(&self, r: &VimRange) -> (It, It) {
        if r.ty == RegType::Line {
            let s = self.iter_line(r.line1);
            let t = if r.line2 >= self.last_line() { end_of(&self.buf) } else { self.iter_line(r.line2 + 1) };
            (s, t)
        } else {
            (self.iter_at(r.start), self.iter_at(r.end))
        }
    }

    fn block_text(&self, r: &VimRange) -> Vec<u8> {
        let mut out = Vec::new();
        for l in r.line1..=r.line2 {
            if let Some((a, b)) = self.block_line_span(l, r.vcol1, r.vcol2) {
                out.extend_from_slice(&a.slice(&b));
            }
            if l < r.line2 {
                out.push(b'\n');
            }
        }
        out
    }

    pub fn delete_block(&self, r: &VimRange) {
        let mut l = r.line2;
        while l >= r.line1 {
            if let Some((mut a, mut b)) = self.block_line_span(l, r.vcol1, r.vcol2) {
                self.delete(&mut a, &mut b);
            }
            l -= 1;
        }
    }

    pub fn yank_range(&self, r: &VimRange, reg: u32, kind: RegOp) {
        let text = if r.ty == RegType::Block {
            self.block_text(r)
        } else if r.ty == RegType::Line {
            self.lines_text(r.line1, r.line2.min(self.last_line()))
        } else {
            self.slice(r.start, r.end)
        };
        self.reg_set(reg, &text, r.ty, kind);
    }

    fn report_lines(&self, n: i32, what: &[u8]) {
        if n > 2 {
            self.message(false, &vim_cat!(n.to_string(), b" lines ", what));
        }
    }

    /// Cursor on line1 at the block's first column
    fn cursor_to_block(&self, r: &VimRange) {
        let mut it = self.iter_line(r.line1);
        it.set_vcol(r.vcol1, self.opt.get().tabstop);
        self.set_cursor(&it);
    }

    /// y
    fn yank_operator(&self, r: &VimRange, reg: u32) {
        let nlines = r.line2 - r.line1 + 1;
        let s = self.range_iters(r).0;
        self.yank_range(r, reg, RegOp::Yank);
        if r.ty == RegType::Block {
            self.cursor_to_block(r);
        } else if r.ty == RegType::Line {
            let it = self.iter_at(r.cursor);
            if !it.same(&self.cursor()) {
                self.set_cursor(&it);
                self.remember_column();
            }
        } else {
            self.set_cursor(&s);
            self.remember_column();
        }
        if r.ty == RegType::Block {
            self.message(false, &vim_cat!(b"block of ", nlines.to_string(), b" lines yanked"));
        } else if r.ty == RegType::Line {
            self.report_lines(nlines, b"yanked");
        }
    }

    /// d, and c which goes on typing
    fn delete_operator(&self, r: &VimRange, reg: u32, change: bool, numbered: bool) {
        let nlines = r.line2 - r.line1 + 1;
        let (mut s, mut t) = self.range_iters(r);
        if r.ty == RegType::Block {
            let some = |l| self.block_line_span(l, r.vcol1, r.vcol2).is_some_and(|(a, b)| !a.same(&b));
            if (r.line1..=r.line2).any(some) {
                self.yank_range(r, reg, RegOp::Delete);
            }
            self.delete_block(r);
            self.cursor_to_block(r);
            if change {
                self.blk_active.set(true);
                self.blk_first.set(r.line1);
                self.blk_last.set(r.line2);
                self.blk_vcol.set(r.vcol1);
                self.blk_append.set(false);
                self.blk_eol.set(false);
                self.blk_left.set(-1);
                self.start_insert(b'c' as u32, 1, VimMode::Insert);
            }
            return;
        }
        if r.ty == RegType::Line {
            if change {
                self.yank_range(r, reg, RegOp::Delete);
                let ind = if self.opt.get().autoindent { self.line_indent_text(r.line1) } else { Vec::new() };
                let mut a = self.iter_line(r.line1);
                let mut b = self.iter_line(r.line2.min(self.last_line()));
                b.line_end();
                self.delete(&mut a, &mut b);
                self.insert_text(&mut a, &ind);
                self.ins_indented.set(!ind.is_empty());
                self.place_cursor(&a);
                self.start_insert(b'c' as u32, 1, VimMode::Insert);
            } else {
                self.delete_lines(r.line1, r.line2, reg, true);
                self.report_lines(nlines, b"fewer");
            }
            return;
        }
        let text = self.slice(r.start, r.end);
        let multi = text.contains(&b'\n');
        if text.is_empty() {
            // The registers stay
        } else if numbered && !multi && (reg == 0 || reg == b'"' as u32) {
            // %, n, `... deletes go to "1 even within a line
            self.reg_set(reg, &text, RegType::Char, RegOp::Delete);
            self.shared.regs.borrow_mut()[b'-' as usize].text = None;
            self.shift_numbered();
            self.reg_store(b'1' as u32, Some(&text), RegType::Char);
        } else {
            self.reg_set(reg, &text, RegType::Char, RegOp::Delete);
        }
        self.delete(&mut s, &mut t);
        self.set_mark(b'.' as u32, &s);
        self.place_cursor(&s);
        if change {
            self.start_insert(b'c' as u32, 1, VimMode::Insert);
        } else {
            self.clamp_cursor();
        }
        self.remember_column();
    }

    /// < and >
    fn shift_operator(&self, cmd: &VimCmd, r: &VimRange) {
        let o0 = cmd.op[0];
        let nlines = r.line2 - r.line1 + 1;
        let times = if cmd.kind == CmdKind::VisualOp { cmd.count1() } else { 1 };
        if r.ty == RegType::Block {
            for l in r.line1..=r.line2 {
                self.shift_block_line(l, r.vcol1, if o0 == b'>' as u32 { times } else { -times });
            }
            self.cursor_to_block(r);
            self.remember_column();
            return;
        }
        self.shift_lines(r.line1, r.line2, if o0 == b'>' as u32 { times } else { -times });
        self.set_cursor_line(r.line1, true);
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
            self.message(false, &what);
        }
    }

    /// gc: the lines commented or uncommented
    fn comment_operator(&self, r: &VimRange) {
        let (mut a, mut b) = (self.iter_line(r.line1), self.iter_line(r.line2));
        b.line_end();
        let text = a.slice(&b);
        let Some(new) = self.host().toggle_comment(&text) else {
            return self.message(true, b"The comments of this file are not known");
        };
        if new != text {
            self.delete(&mut a, &mut b);
            self.insert_text(&mut a, &new);
        }
        self.set_cursor_line(r.line1, true);
    }

    /// Run operator op on range r
    pub fn apply_operator(&self, cmd: &VimCmd, r: &mut VimRange, numbered: bool) {
        if cmd.op[0] == b'!' as u32 {
            return self.open_filter(cmd, r.line1, r.line2);
        }
        let (o0, o1) = (cmd.op[0], cmd.op[1]);
        let reg = cmd.reg;
        let (s, t) = self.range_iters(r);
        self.set_mark(b'[' as u32, &s);
        self.set_mark(b']' as u32, &t);
        let nlines = r.line2 - r.line1 + 1;
        let keep_off = self.cursor().off(); // gw
        if o0 != b'y' as u32 {
            // Undo comes back to the start of the range
            if r.ty == RegType::Block {
                self.cursor_to_block(r);
            } else {
                let it = self.iter_at(r.cursor);
                self.place_cursor(&it);
            }
        }

        if o0 == b'y' as u32 {
            self.yank_operator(r, reg);
            return;
        }
        if o0 == b'd' as u32 || o0 == b'c' as u32 {
            self.delete_operator(r, reg, o0 == b'c' as u32, numbered);
            return;
        }
        if o0 == b'<' as u32 || o0 == b'>' as u32 {
            self.shift_operator(cmd, r);
            return;
        }
        if o0 == b'=' as u32 {
            self.reindent_lines(r.line1, r.line2);
            self.set_cursor_line(r.line1, true);
            if nlines > 2 {
                self.message(false, &vim_cat!(nlines.to_string(), b" lines indented"));
            }
            return;
        }
        if o0 == b'g' as u32 && (o1 == b'~' as u32 || o1 == b'u' as u32 || o1 == b'U' as u32 || o1 == b'?' as u32) {
            if r.ty == RegType::Block {
                for l in r.line1..=r.line2 {
                    if let Some((a, b)) = self.block_line_span(l, r.vcol1, r.vcol2) {
                        self.transform_span(a.off(), b.off(), o1);
                    }
                }
                self.cursor_to_block(r);
            } else {
                let (a, b) = (s.off(), t.off());
                self.transform_span(a, b, o1);
                let mut it = self.iter_at(r.cursor);
                it.clamp_normal();
                self.set_cursor(&it);
                self.remember_column();
            }
            return;
        }
        if o0 == b'g' as u32 && o1 == b'c' as u32 {
            self.comment_operator(r);
            return;
        }
        if o0 == b'g' as u32 && (o1 == b'q' as u32 || o1 == b'w' as u32) {
            let last = self.format_lines(r.line1, r.line2);
            if o1 == b'q' as u32 {
                self.set_cursor_line(last, true);
            } else {
                let mut it = self.iter_at(keep_off.min(self.char_count()));
                it.clamp_normal();
                self.set_cursor(&it);
            }
        }
    }

    /// > and < of a block: the blanks at its left edge grow or shrink
    fn shift_block_line(&self, line: i32, col: i32, amount: i32) {
        let o = self.opt.get();
        let sw = if o.shiftwidth > 0 { o.shiftwidth } else { o.tabstop };
        let Some((mut s, _)) = self.block_line_span(line, col, col) else { return };
        if s.ends_line() {
            return;
        }
        let mut t = s;
        while !t.ends_line() && is_blank_char(t.ch()) {
            t.fwd();
        }
        let (from, to) = (s.vcol(o.tabstop), t.vcol(o.tabstop));
        let blanks = self.blanks_between(from, (to + amount.saturating_mul(sw)).max(from));
        self.delete(&mut s, &mut t);
        self.insert_text(&mut s, &blanks);
    }

    /// Blanks from a column to another: tabs too with 'noexpandtab'
    fn blanks_between(&self, mut from: i32, to: i32) -> Vec<u8> {
        let (ts, et) = (self.opt.get().tabstop.max(1), self.opt.get().expandtab);
        let mut out = Vec::new();
        while !et && (from / ts + 1) * ts <= to {
            out.push(b'\t');
            from = (from / ts + 1) * ts;
        }
        out.resize(out.len() + (to - from).max(0) as usize, b' ');
        out
    }

    /// Range of an operator from the cursor to a motion
    pub fn motion_range(&self, cmd: &VimCmd, m: &Motion, cursor_it: &It) -> VimRange {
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
            let ts = self.opt.get().tabstop;
            r.ty = RegType::Block;
            r.line1 = a.line();
            r.line2 = b.line();
            let (va, vb) = (cursor_it.vcol(ts), m.pos.vcol(ts));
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
                nb.first_nonblank();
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
            r.start = self.iter_line(r.line1).off();
            let (_, t) = self.range_iters(&r);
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
}

impl VimCmd {
    /// Operators that do something with an empty range too: c, and > < = gq gw gc,
    /// which take whole lines
    fn acts_on_lines(&self) -> bool {
        let is = |c: u32, set: &[u8]| set.iter().any(|&x| c == x as u32);
        is(self.op[0], b"c<>=!") || (self.op[0] == b'g' as u32 && is(self.op[1], b"qwc"))
    }
}

impl VimEngine {
    pub fn exec_operator(&self, cmd: &VimCmd) {
        if let Some((mut r, numbered)) = self.operator_range(cmd) {
            self.apply_operator(cmd, &mut r, numbered);
        }
    }

    /// The text an operator takes, and whether its delete goes to "1 (None:
    /// nothing to do, or a beep)
    pub fn operator_range(&self, cmd_in: &VimCmd) -> Option<(VimRange, bool)> {
        let cmd = *cmd_in;
        let cur = self.cursor();
        let mut r = VimRange::default();
        let mut numbered = false;
        if cmd.key[0] == b'g' as u32 && (cmd.key[1] == b'n' as u32 || cmd.key[1] == b'N' as u32) {
            let Some(found) = self.match_range(cmd.key[1] == b'n' as u32) else {
                self.beep();
                return None;
            };
            r = found;
        } else if cmd.key[0] == b'i' as u32 || cmd.key[0] == b'a' as u32 {
            let (mut s, mut t) = (cur, cur);
            let mut lw = false;
            if !textobj(cmd.key[1], cmd.key[0] == b'a' as u32, cmd.count1(), &mut s, &mut t, &mut lw) || s > t {
                self.beep();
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
                nb.first_nonblank();
                if s <= nb {
                    r.ty = RegType::Line;
                } else {
                    t.back();
                    r.end = t.off();
                }
            }
            if cmd.key[1] == b'p' as u32 {
                // Lines, the empty last one too
                r.line2 = paragraph_lines(cmd.key[0] == b'a' as u32, cmd.count1(), &cur, &cur).1;
            } else if lw && t.is_end() && !t.starts_line() {
                r.line2 = t.line();
            }
            if r.start == r.end && !cmd.acts_on_lines() {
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
            let n = cmd.count1();
            let big = cmd.key[0] == b'W' as u32;
            // On the last character of a word, the first step stays there
            let mut next = p;
            next.fwd();
            let at_end = next.ends_line() || char_class(next.ch(), big) != char_class(p.ch(), big);
            if !at_end || n > 1 {
                p.word_end(if at_end { n - 1 } else { n }, big);
            }
            let m = Motion { pos: p, inclusive: true, ..Motion::new(&p) };
            r = self.motion_range(&cmd, &m, &cur);
        } else {
            let Some(m) = self.do_motion(&cmd, true, &cur) else {
                self.beep();
                return None;
            };
            if m.jump {
                self.push_jump();
            }
            numbered = m.numbered;
            r = self.motion_range(&cmd, &m, &cur);
            if !m.linewise && !m.inclusive && r.ty == RegType::Char && r.start == r.end && !cmd.acts_on_lines() {
                if cmd.op[0] == b'y' as u32 {
                    self.reg_set(cmd.reg, b"", RegType::Char, RegOp::Yank);
                }
                return None;
            }
        }
        Some((r, numbered))
    }

    /// dd, 3>>, gUU... false: 2dd on the last line does nothing
    pub fn exec_operator_lines(&self, cmd: &VimCmd) -> bool {
        let cur = self.cursor();
        let line = cur.line();
        let n = cmd.count1();
        let last = self.last_line();
        if n > 1 && line >= last {
            self.beep();
            return false;
        }
        let mut r = VimRange {
            ty: RegType::Line,
            line1: line,
            line2: line.saturating_add(n - 1).min(last),
            ..VimRange::default()
        };
        let mut nb = cur;
        nb.first_nonblank();
        r.cursor = if cmd.op[0] == b'y' as u32 { cur.off() } else { cur.off().min(nb.off()) };
        let (s, t) = self.range_iters(&r);
        r.start = s.off();
        r.end = t.off();
        self.apply_operator(cmd, &mut r, false);
        true
    }
}
