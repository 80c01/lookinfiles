//! Vim engine: put, and the Normal mode commands (vim_engine_normal.c)

#![forbid(unsafe_code)]

use super::vim_engine::*;
use super::vim_engine_insert::clamp_int;
use super::vim_keys::{ctrl, KEY_CR, KEY_ESC, KEY_NL, KEY_TAB};
use super::vim_parse::VimCmd;
use super::vim_text::{get_char, next, push_char, start_of, strlen, It};
use crate::glib::{ascii_strtoll, ascii_strtoull, until_nul};
use crate::glib::{unichar_isspace, unichar_tolower};
use crate::vim::vim_engine::RegOp;
use crate::vim::vim_engine::RegType;
use crate::vim::vim_engine::ScrollCursor;
use crate::vim::vim_engine::VimMode;
use crate::vim::vim_parse::CmdKind;
use crate::vim::vim_text::push_n;
use crate::vim_cat;
use gtk4::prelude::*;

const fn k(c: u8) -> u32 {
    c as u32
}

// ---------------------------------------------------------------------------
// Put
// ---------------------------------------------------------------------------

impl VimEngine {
    fn put_register(&self, reg: u32, mut count: i32, before: bool, gp: bool) {
        let Some((text, ty)) = self.reg_get(reg) else {
            let name: Vec<u8> = if reg == 0 { b"\"".to_vec() } else { crate::glib::until_nul(&[reg as u8]).to_vec() };
            self.message(true, &vim_cat!(b"E353: Nothing in register ", name));
            return;
        };
        if count < 1 {
            count = 1;
        }
        let cur = self.cursor();
        let ts = self.opt.get().tabstop;
        if ty == RegType::Line {
            let mut all = Vec::new();
            for _ in 0..count {
                all.extend_from_slice(&text);
            }
            if !all.ends_with(b"\n") {
                all.push(b'\n');
            }
            let line = cur.line();
            let first = if before { line } else { line + 1 };
            self.put_lines(if before { line - 1 } else { line }, &all);
            let nl = all.iter().filter(|&&c| c == b'\n').count() as i32;
            let a = self.iter_line(first);
            self.set_mark(b'[' as u32, &a);
            let b = self.iter_line(first + nl - 1);
            self.set_mark(b']' as u32, &b);
            if gp {
                self.set_cursor_line(first + nl, false);
            } else {
                self.set_cursor_line(first, true);
            }
            if nl > 2 {
                self.message(false, &vim_cat!(nl.to_string(), b" more lines"));
            }
        } else if ty == RegType::Block {
            let rows: Vec<&[u8]> = text.split(|&c| c == b'\n').collect();
            let mut vc = cur.vcol(ts);
            if !before && !cur.ends_line() {
                vc = cur.vcol_end(ts);
            }
            let line = cur.line();
            let width = rows.iter().map(|r| strlen(r) as i32).max().unwrap_or(0).max(0);
            for (i, row) in rows.iter().enumerate() {
                let l = line + i as i32;
                if l > self.last_line() {
                    let mut end = super::vim_text::end_of(&self.buf);
                    self.insert_text(&mut end, b"\n");
                }
                let mut it = self.iter_line(l);
                it.set_vcol(vc, ts);
                let v = it.vcol(ts);
                let mut piece = Vec::new();
                push_n(&mut piece, b' ', vc - v);
                for c in 0..count {
                    piece.extend_from_slice(row);
                    if !it.ends_line() || c < count - 1 {
                        push_n(&mut piece, b' ', width - (strlen(row) as i32));
                    }
                }
                if it.ends_line() {
                    let mut end = piece.len();
                    while end > 0 && crate::glib::is_space(piece[end - 1]) {
                        end -= 1;
                    }
                    piece.truncate(end);
                }
                self.insert_text(&mut it, &piece);
            }
            let mut it = self.iter_line(line);
            it.set_vcol(vc, ts);
            it.clamp_normal();
            self.set_cursor(&it);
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
            self.insert_text(&mut at, &all);
            let end = at.off();
            let a = self.iter_at(start);
            let b = self.iter_at(if end > start { end - 1 } else { end });
            self.set_mark(b'[' as u32, &a);
            self.set_mark(b']' as u32, &b);
            let mut c = if gp {
                self.iter_at(end)
            } else if all.contains(&b'\n') {
                a
            } else {
                b
            };
            if !gp {
                c.clamp_normal();
            }
            self.set_cursor(&c);
            self.remember_column();
        }
    }

    /// Visual p / P: replace the selection with a register
    pub fn put_over_selection(&self, reg: u32, count: i32, keep_register: bool) {
        let Some((text, ty)) = self.reg_get(reg) else {
            self.exit_visual();
            self.message(true, b"E353: Nothing in register");
            return;
        };
        let vr = self.visual_range();
        self.exit_visual();
        let (mut s, mut t) = self.range_iters(&vr);
        // The replaced text goes to the unnamed register (not with P)
        if vr.ty == RegType::Line {
            if !keep_register {
                self.yank_range(&vr, 0, RegOp::Delete);
            }
            let line = vr.line1;
            let at_end = vr.line2 >= self.last_line();
            self.delete_lines(vr.line1, vr.line2, b'_' as u32, false);
            let lines = if ty == RegType::Line { text.clone() } else { vim_cat!(text, b"\n") };
            let mut all = Vec::new();
            for _ in 0..count.max(1) {
                all.extend_from_slice(&lines);
            }
            if self.char_count() == 0 {
                let mut it = start_of(&self.buf);
                all.pop();
                self.insert_text(&mut it, &all);
            } else {
                self.put_lines(if at_end && line > self.last_line() { self.last_line() } else { line - 1 }, &all);
            }
            self.set_cursor_line(line, true);
        } else if vr.ty == RegType::Block {
            if !keep_register {
                self.yank_range(&vr, 0, RegOp::Delete);
            }
            self.delete_block(&vr);
            if ty == RegType::Line {
                // Lines go below the block
                let it = self.iter_line(vr.line2);
                self.place_cursor(&it);
                self.reg_store(1, Some(&text), ty);
                self.put_register(1, count, false, false);
                self.reg_store(1, None, RegType::Char);
                return;
            }
            let mut it = self.iter_line(vr.line1);
            it.set_vcol(vr.vcol1, self.opt.get().tabstop);
            self.place_cursor(&it);
            // Put through a scratch slot so the unnamed register keeps the deleted block
            self.reg_store(1, Some(&text), ty);
            self.put_register(1, count, true, false);
            self.reg_store(1, None, RegType::Char);
        } else {
            if !keep_register {
                self.yank_range(&vr, 0, RegOp::Delete);
            }
            self.delete(&mut s, &mut t);
            self.place_cursor(&s);
            if ty == RegType::Line {
                self.insert_text(&mut s, &vim_cat!(b"\n", text));
                self.set_cursor_line(vr.line1 + 1, true);
            } else {
                let mut all = Vec::new();
                for _ in 0..count.max(1) {
                    all.extend_from_slice(&text);
                }
                let start = s.off();
                self.insert_text(&mut s, &all);
                let mut c = self.iter_at(if s.off() > start { s.off() - 1 } else { start });
                c.clamp_normal();
                self.set_cursor(&c);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Normal mode commands
// ---------------------------------------------------------------------------

impl VimEngine {
    fn replace_chars(&self, count: i32, c: u32) -> bool {
        let mut s = self.cursor();
        let mut t = s;
        for _ in 0..count {
            if t.ends_line() {
                return false;
            }
            t.fwd();
        }
        if c == KEY_CR || c == KEY_NL {
            self.delete(&mut s, &mut t);
            self.place_cursor(&s);
            self.insert_newline(true);
            return true;
        }
        let ch = utf8(c);
        let mut rep = Vec::new();
        for _ in 0..count {
            rep.extend_from_slice(crate::glib::until_nul(&ch));
        }
        let start = s.off();
        self.delete(&mut s, &mut t);
        self.insert_text(&mut s, &rep);
        let c2 = self.iter_at(start + count - 1);
        self.set_cursor(&c2);
        true
    }
}

// g_ascii_is*() take a gchar: a code point is cut to its low byte
fn is_xdigit(c: u32) -> bool {
    (c as u8).is_ascii_hexdigit()
}

fn is_digit(c: u32) -> bool {
    (c as u8).is_ascii_digit()
}

impl VimEngine {
    /// Ctrl-A / Ctrl-X on the number at or after the cursor, in [from, limit)
    pub fn increment_at(&self, from: &mut It, limit_off: i32, delta: i64) -> bool {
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
        self.delete(&mut s, &mut t);
        self.insert_text(&mut s, &out);
        *from = self.iter_at(start + strlen(&out) as i32 - 1);
        true
    }

    pub fn scroll_page(&self, kk: u32, count: i32) {
        let (known, first, last) = self.host_visible_lines(0, self.last_line());
        let page = (last - first + 1).max(1);
        let line = self.cursor_line();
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
            target = line.max(first + scroll + self.scroll_margin(first, last));
        } else if kk == ctrl(b'y') {
            scroll = -count.max(1).min(first); // not past the first line
            target =
                line.min(last + scroll - if last < self.last_line() { self.scroll_margin(first, last) } else { 0 });
        }
        self.host().scroll(ScrollCursor::Lines, scroll);
        if !known && (kk == ctrl(b'e') || kk == ctrl(b'y')) {
            return;
        }
        target = clamp_int(target, 0, self.last_line());
        if target != line {
            let mut it = self.iter_line(target);
            if kk == ctrl(b'e') || kk == ctrl(b'y') {
                it.set_vcol(self.curswant.get(), self.opt.get().tabstop);
            } else {
                it.first_nonblank();
            }
            it.clamp_normal();
            self.place_cursor(&it);
            if self.mode.get().is_visual() {
                self.update_visual();
            }
        }
    }

    /// Apply one undo step backward (undo) or forward (redo); returns where the
    /// cursor goes: where it was before the change if that is near the text
    /// changed, else the first line changed
    fn apply_undo_step(&self, idx: usize, redo: bool) -> It {
        let mut first = i32::MAX;
        let mut lines = 0;
        self.undoing.set(true);
        self.self_edit.set(self.self_edit.get() + 1);
        let n = self.undo_steps.borrow()[idx].ops.len();
        for kk in 0..n {
            // Copied out: the buffer's handlers run while the step is applied
            let (op_insert, offset, chars, text) = {
                let steps = self.undo_steps.borrow();
                let op = &steps[idx].ops[if redo { kk } else { n - 1 - kk }];
                (op.insert, op.offset, op.chars, String::from_utf8_lossy(until_nul(&op.text)).into_owned())
            };
            let insert = if redo { op_insert } else { !op_insert };
            let mut a = self.iter_at(offset);
            if insert {
                lines += text.matches('\n').count() as i32;
                self.buf.insert(&mut a.0, &text);
            } else {
                let mut b = self.iter_at(offset + chars);
                self.buf.delete(&mut a.0, &mut b.0);
            }
            first = first.min(offset);
        }
        self.self_edit.set(self.self_edit.get() - 1);
        self.undoing.set(false);
        let top = self.iter_at(first).line();
        let (line, col) = self.undo_steps.borrow()[idx].cursor;
        if line >= top - 1 && line <= top + lines + 1 && line <= self.last_line() {
            let mut it = self.iter_line(line);
            let mut end = it;
            end.line_end();
            it.set_line_off(col.min(end.line_off()));
            return it;
        }
        let mut it = self.iter_line(top);
        it.first_nonblank();
        it
    }

    fn undo_redo(&self, count: i32, redo: bool) {
        self.end_change();
        self.undo_close_step();
        let mut done = 0;
        let mut cur = self.cursor();
        self.begin_user_action();
        for _ in 0..count {
            if if redo {
                self.undo_pos.get() >= self.undo_steps.borrow().len() as i32
            } else {
                self.undo_pos.get() <= 0
            } {
                break;
            }
            let idx = if redo { self.undo_pos.get() } else { self.undo_pos.get() - 1 } as usize;
            cur = self.apply_undo_step(idx, redo);
            self.undo_pos.set(self.undo_pos.get() + if redo { 1 } else { -1 });
            done += 1;
        }
        self.end_user_action();
        if done > 0 {
            self.undoing.set(true);
            self.buf.set_modified(self.undo_pos.get() != self.saved_pos.get());
            self.undoing.set(false);
            let mut it = cur;
            it.clamp_normal();
            self.place_cursor(&it);
            self.remember_column();
            self.set_mark(b'.' as u32, &it);
            let msg = vim_cat!(
                done.to_string(),
                b" change",
                if done > 1 { b"s".as_slice() } else { b"" },
                b"; ",
                if redo { b"after".as_slice() } else { b"before" },
                b" #",
                self.undo_pos.get().to_string()
            );
            self.message(false, &msg);
        } else {
            self.message(true, if redo { b"Already at newest change" } else { b"Already at oldest change" });
        }
    }

    fn file_info(&self) {
        let name = self.host_file_name();
        let lines = self.last_line() + 1;
        let line = self.cursor_line() + 1;
        let msg = vim_cat!(
            b"\"",
            name.as_deref().unwrap_or(b"[No Name]"),
            b"\"",
            if self.modified() { b" [Modified]".as_slice() } else { b"" },
            b" ",
            lines.to_string(),
            b" line",
            if lines == 1 { b"".as_slice() } else { b"s" },
            b" --",
            (line * 100 / lines.max(1)).to_string(),
            b"%--"
        );
        self.message(false, &msg);
    }

    fn word_count(&self) {
        let (s, t) = self.bounds();
        let cur = self.cursor();
        let mut text = s.slice(&t);
        // gtk_text_buffer_get_slice(..., TRUE): the same as the iterators' slice
        text.push(0);
        let (mut words, mut word_at) = (0, 0);
        let mut inw = false;
        let mut idx: i32 = 0;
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
        le.line_end();
        let msg = vim_cat!(
            b"Col ",
            (cur.line_off() + 1).to_string(),
            b" of ",
            le.line_off().to_string(),
            b"; Line ",
            (cur.line() + 1).to_string(),
            b" of ",
            (self.last_line() + 1).to_string(),
            b"; Word ",
            word_at.to_string(),
            b" of ",
            words.to_string(),
            b"; Char ",
            (cur_off + 1).to_string(),
            b" of ",
            idx.to_string()
        );
        self.message(false, &msg);
    }

    fn show_char_info(&self, as_utf8: bool) {
        let cur = self.cursor();
        if cur.ends_line() {
            self.message(false, b"NUL");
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
            self.message(false, &s);
        } else {
            let msg =
                vim_cat!(b"<", crate::glib::until_nul(&buf), b"> ", c.to_string(), format!(", Hex {c:04x}, Oct {c:o}"));
            self.message(false, &msg);
        }
    }

    fn exec_dot(&self, count: i32) {
        if self.shared.dot.borrow().is_empty() {
            self.beep();
            return;
        }
        let keys = self.shared.dot.borrow().clone();
        if self.shared.dot_visual.get() {
            // Same size of selection, from the cursor
            let cur = self.cursor();
            let m = self.shared.dot_vis_mode.get();
            self.enter_visual(m);
            let mut end = cur;
            if m == VimMode::Visual && self.shared.dot_vis_lines.get() == 0 {
                let mut i = 1;
                while i < self.shared.dot_vis_cols.get() && !end.ends_line() {
                    end.fwd();
                    i += 1;
                }
            } else {
                let line = (cur.line() + self.shared.dot_vis_lines.get()).min(self.last_line());
                end = self.iter_line(line);
                if m == VimMode::Visual {
                    let mut le = end;
                    le.line_end();
                    end.set_line_off(self.shared.dot_vis_cols.get().min(le.line_off()));
                } else if m == VimMode::VisualBlock {
                    end.set_vcol(
                        cur.vcol(self.opt.get().tabstop) + self.shared.dot_vis_cols.get() - 1,
                        self.opt.get().tabstop,
                    );
                }
            }
            self.place_cursor(&end);
            self.update_visual();
            let (dv, dm, dl, dc) = (
                self.shared.dot_visual.get(),
                self.shared.dot_vis_mode.get(),
                self.shared.dot_vis_lines.get(),
                self.shared.dot_vis_cols.get(),
            );
            self.feed_internal(&keys);
            *self.shared.dot.borrow_mut() = keys;
            self.shared.dot_visual.set(dv);
            self.shared.dot_vis_mode.set(dm);
            self.shared.dot_vis_lines.set(dl);
            self.shared.dot_vis_cols.set(dc);
        } else {
            let mut s = Vec::new();
            if self.shared.dot_reg.get() != 0 {
                s.push(b'"');
                push_char(&mut s, self.shared.dot_reg.get());
            }
            let c = if count > 0 { count } else { self.shared.dot_count.get() };
            if c > 0 {
                s.extend_from_slice(c.to_string().as_bytes());
            }
            s.extend_from_slice(&keys);
            self.feed_internal(&s);
        }
    }

    fn exec_macro(&self, mut reg: u32, count: i32) {
        if reg == k(b'@') {
            reg = self.shared.last_macro.get();
        }
        if reg == 0 {
            self.message(true, b"E748: No previously used register");
            return;
        }
        if reg == k(b':') {
            let Some(last) = self.shared.last_ex.borrow().clone() else {
                self.message(true, b"E30: No previous command line");
                return;
            };
            self.shared.last_macro.set(k(b':'));
            for _ in 0..count.max(1) {
                self.ex_line(last.b());
            }
            return;
        }
        let Some((keys, _)) = self.reg_get(reg) else {
            self.beep();
            return;
        };
        if self.macro_depth.get() > 50 {
            self.message(true, b"E169: Command too recursive");
            return;
        }
        self.shared.last_macro.set(reg);
        self.macro_depth.set(self.macro_depth.get() + 1);
        self.beeped.set(false);
        let mut i = 0;
        while i < count.max(1) && !self.beeped.get() {
            let mut p = 0;
            self.replaying.set(self.replaying.get() + 1);
            while p < keys.len() && keys[p] != 0 && !self.beeped.get() {
                self.feed(get_char(&keys, p));
                p = next(&keys, p);
            }
            self.map_timeout();
            self.replaying.set(self.replaying.get() - 1);
            i += 1;
        }
        self.macro_depth.set(self.macro_depth.get() - 1);
        self.show_cmdline();
    }

    pub fn open_cmdline_for(&self, prompt: u32, count: i32, op: Option<&VimCmd>) {
        self.cl_has_op.set(op.is_some());
        if let Some(op) = op {
            self.cl_op.set(*op);
        }
        self.cmdline_open(prompt, Some(b""));
        self.cl_count.set(count);
    }

    /// The commands after g
    fn exec_g(&self, cmd: &VimCmd) {
        let k1 = cmd.key[1];
        let count = cmd.count;
        let n = cmd.count1();
        let mut cur = self.cursor();
        match char::from_u32(k1).unwrap_or('\0') {
            'r' => {
                // gr: references of the word under the cursor (host)
                if !self.host().references() {
                    self.beep();
                }
            }
            'J' => {
                let line = cur.line();
                self.join_lines(line, line + n.max(2) - 1, false);
                self.start_recording_dot(cmd, None);
            }
            'p' | 'P' => {
                self.put_register(cmd.reg, n, k1 == k(b'P'), true);
                self.start_recording_dot(cmd, None);
            }
            'v' => self.reselect_visual(),
            'n' | 'N' => self.select_match(k1 == k(b'n')),
            ';' | ',' => self.goto_change(n, k1 == k(b';')),
            'f' | 'F' => self.goto_file(k1 == k(b'F')),
            'y' => {
                // gy: the type definition (host)
                if !self.host().goto_implementation(true) {
                    self.beep();
                }
            }
            'i' => {
                // gi: the implementations in a code file (host), else insert where it stopped
                if self.host().goto_implementation(false) {
                    return;
                }
                if let Some(m) = self.get_mark(b'^' as u32) {
                    self.place_cursor(&m);
                }
                self.start_insert(k(b'i'), count, VimMode::Insert);
                self.start_recording_dot(cmd, None);
            }
            'I' => {
                cur.set_line_off(0);
                self.place_cursor(&cur);
                self.start_insert(k(b'I'), count, VimMode::Insert);
                self.start_recording_dot(cmd, None);
            }
            '&' => self.substitute_repeat(0, self.last_line(), true, true),
            't' | 'T' => {
                host_ex(self, if k1 == k(b't') { b"tabnext" } else { b"tabprevious" }, false, b"", false);
            }
            'a' => self.show_char_info(false),
            '8' => self.show_char_info(true),
            _ => {
                if k1 == ctrl(b'g') {
                    self.word_count();
                }
            }
        }
    }

    /// zz, zt, zb...: the cursor line put in the middle, at the top or the bottom
    fn exec_z(&self, k1: u32, count: i32) {
        let how = if k1 == k(b'z') || k1 == k(b'.') {
            ScrollCursor::CursorCenter
        } else if k1 == k(b't') || k1 == KEY_CR {
            ScrollCursor::CursorTop
        } else {
            ScrollCursor::CursorBottom
        };
        if count > 0 {
            self.set_cursor_line(count - 1, false);
        }
        if k1 == k(b'.') || k1 == KEY_CR || k1 == k(b'-') {
            self.set_cursor_line(self.cursor_line(), true);
        }
        self.host().scroll(how, 0);
    }

    /// x, X, s, S, C, D and Y: an operator with its motion
    fn exec_shortcut(&self, cmd: &VimCmd) {
        let kk = cmd.key[0];
        // Shortcuts: x = dl, X = dh, s = cl, S = cc, C = c$, D = d$, Y = yy
        let mut c = *cmd;
        c.kind = CmdKind::Operator;
        c.key[1] = 0;
        c.arg = 0;
        match kk as u8 {
            b'x' => (c.op[0], c.key[0]) = (k(b'd'), k(b'l')),
            b'X' => (c.op[0], c.key[0]) = (k(b'd'), k(b'h')),
            b's' => (c.op[0], c.key[0]) = (k(b'c'), k(b'l')),
            b'C' => (c.op[0], c.key[0]) = (k(b'c'), k(b'$')),
            b'D' => (c.op[0], c.key[0]) = (k(b'd'), k(b'$')),
            b'S' => (c.op[0], c.kind) = (k(b'c'), CmdKind::OperatorLines),
            _ => (c.op[0], c.kind) = (k(b'y'), CmdKind::OperatorLines),
        }
        c.op[1] = 0;
        if (kk == k(b'x') || kk == k(b's')) && self.cursor().ends_line() {
            // Empty line: x has nothing to delete, s just inserts
            if kk == k(b's') {
                self.start_insert(k(b's'), 1, VimMode::Insert);
                self.start_recording_dot(cmd, None);
            } else {
                self.beep();
            }
            return;
        }
        if c.kind == CmdKind::OperatorLines {
            if !self.exec_operator_lines(&c) {
                return;
            }
        } else {
            self.exec_operator(&c);
        }
        if kk != k(b'Y') {
            self.start_recording_dot(cmd, None);
        }
    }

    /// ~: the case of n characters changed
    fn toggle_case(&self, cmd: &VimCmd) {
        let cur = self.cursor();
        let mut t = cur;
        let mut i = 0;
        while i < cmd.count1() && !t.ends_line() {
            t.fwd();
            i += 1;
        }
        let end = t.off();
        self.transform_span(cur.off(), end, k(b'~'));
        let mut c = self.iter_at(end);
        c.clamp_normal();
        self.set_cursor(&c);
        self.remember_column();
        self.start_recording_dot(cmd, None);
    }

    /// q: starts or stops recording a macro
    fn toggle_recording(&self, a: u32) {
        if self.shared.rec_reg.get() != 0 {
            let r = self.shared.rec_reg.get();
            self.shared.rec_reg.set(0);
            let mut keys = self.shared.rec.borrow().clone();
            if self.replaying.get() > 0 && keys.ends_with(b"q") {
                keys.pop(); // recorded before it was known not to start a mapping
            }
            if r >= k(b'A') && r <= k(b'Z') {
                self.reg_set(r, &keys, RegType::Char, RegOp::Yank);
            } else {
                self.reg_store(r, Some(&keys), RegType::Char);
            }
            self.state_changed();
            return;
        }
        if !((a as u8).is_ascii_alphanumeric() || a == k(b'"')) {
            self.beep();
            return;
        }
        self.shared.rec_reg.set(a);
        self.shared.rec_started.set(true);
        self.shared.rec.borrow_mut().clear();
        if a >= k(b'A') && a <= k(b'Z') {
            if let Some((t, _)) = self.reg_get(a) {
                self.shared.rec.borrow_mut().extend_from_slice(&t);
            }
            self.shared.rec_reg.set(unichar_tolower(a));
        }
        self.state_changed();
    }

    pub fn exec_simple(&self, cmd: &VimCmd) {
        let (kk, k1) = (cmd.key[0], cmd.key[1]);
        let count = cmd.count;
        let n = cmd.count1();
        let cur = self.cursor();

        if (kk == k(b']') || kk == k(b'[')) && k1 == k(b'd') {
            if !self.host().diagnostic_step(kk == k(b']')) {
                self.beep();
            }
            return;
        }

        if kk == k(b'g') {
            self.exec_g(cmd);
            return;
        }
        // strchr() cuts k1 to a char (0 finds the terminator)
        if kk == k(b'z') && k1 != 0 && (k1 as u8 == 0 || b"acoACOMRjk".contains(&(k1 as u8))) {
            let folded = self.host().fold(k1);
            if !folded {
                self.message(true, b"E490: No fold found");
            }
            return;
        }
        if kk == k(b'z') {
            self.exec_z(k1, count);
            return;
        }
        if kk == k(b'Z') {
            let r = if k1 == k(b'Z') {
                host_ex(self, b"xit", false, b"", true)
            } else {
                host_ex(self, b"quit", true, b"", true)
            };
            if let Some((_, Some(err))) = r {
                self.host_error(err.message().as_bytes());
            }
            return;
        }

        match kk {
            _ if kk == ctrl(b'^') => self.goto_alternate(),
            _ if kk == k(b'K') => {
                let mut shown = false;
                if let Some((ws, we)) = self.word_under_cursor() {
                    shown = self.host().keyword_help(until_nul(&ws.slice(&we)));
                }
                if !shown {
                    self.beep();
                }
            }
            _ if kk == KEY_ESC || kk == ctrl(b'c') || kk == ctrl(b'l') => {}
            _ if b"xXsSCDY".iter().any(|&c| kk == k(c)) => {
                self.exec_shortcut(cmd);
            }
            _ if kk == k(b'p') || kk == k(b'P') => {
                self.put_register(cmd.reg, n, kk == k(b'P'), false);
                self.start_recording_dot(cmd, None);
            }
            _ if kk == k(b'J') => {
                let line = cur.line();
                if line >= self.last_line() {
                    self.beep();
                    return;
                }
                self.join_lines(line, line + n.max(2) - 1, true);
                self.start_recording_dot(cmd, None);
            }
            _ if kk == k(b'r') => {
                if !self.replace_chars(n, cmd.arg) {
                    self.beep();
                } else {
                    self.start_recording_dot(cmd, None);
                }
            }
            _ if kk == k(b'R') => {
                self.start_insert(k(b'R'), count, VimMode::Replace);
                self.start_recording_dot(cmd, None);
            }
            _ if kk == k(b'~') => {
                self.toggle_case(cmd);
            }
            _ if kk == k(b'u') || kk == k(b'U') => self.undo_redo(n, false),
            _ if kk == ctrl(b'r') => self.undo_redo(n, true),
            _ if kk == k(b'.') => self.exec_dot(count),
            _ if b"iaIA".iter().any(|&c| kk == k(c)) => {
                let mut p = cur;
                if kk == k(b'a') && !p.ends_line() {
                    p.fwd();
                }
                if kk == k(b'A') {
                    p.line_end();
                }
                if kk == k(b'I') {
                    p.first_nonblank();
                }
                self.place_cursor(&p);
                self.start_insert(kk, count, VimMode::Insert);
                self.start_recording_dot(cmd, None);
            }
            _ if kk == k(b'o') || kk == k(b'O') => {
                self.begin_change();
                self.open_line(kk == k(b'o'));
                self.start_insert(kk, count, VimMode::Insert);
                self.start_recording_dot(cmd, None);
            }
            _ if kk == k(b'v') => self.enter_visual(VimMode::Visual),
            _ if kk == k(b'V') => self.enter_visual(VimMode::VisualLine),
            _ if kk == ctrl(b'v') => self.enter_visual(VimMode::VisualBlock),
            _ if kk == k(b':') => {
                if count > 0 {
                    let range = if count == 1 { b".".to_vec() } else { vim_cat!(b".,.+", (count - 1).to_string()) };
                    self.cmdline_open(k(b':'), Some(&range));
                } else {
                    self.cmdline_open(k(b':'), Some(b""));
                }
            }
            _ if kk == k(b'&') => self.substitute_repeat(cur.line(), cur.line(), false, false),
            _ if kk == k(b'q') => {
                self.toggle_recording(cmd.arg);
            }
            _ if kk == k(b'@') => self.exec_macro(cmd.arg, n),
            _ if kk == k(b'm') => {
                let a = cmd.arg;
                if (a as u8).is_ascii_alphabetic() || b"'`<>[]".iter().any(|&c| a == k(c)) {
                    self.set_mark(a, &cur);
                } else {
                    self.beep();
                }
            }
            _ if kk == ctrl(b'a') || kk == ctrl(b'x') => {
                let mut le = cur;
                le.line_end();
                let mut p = cur;
                if self.increment_at(&mut p, le.off(), if kk == ctrl(b'a') { 1 } else { -1 } * n as i64) {
                    self.set_cursor(&p);
                    self.remember_column();
                    self.start_recording_dot(cmd, None);
                } else {
                    self.beep();
                }
            }
            _ if b"eydufb".iter().any(|&c| kk == ctrl(c)) => self.scroll_page(kk, count),
            _ if kk == ctrl(b'o') => self.jump_older(n, true),
            _ if kk == ctrl(b']') => {
                if !self.host_goto_definition(false) {
                    self.beep();
                }
            }
            KEY_TAB => self.jump_older(n, false),
            _ if kk == ctrl(b'g') => self.file_info(),
            _ => self.beep(),
        }
    }
}
