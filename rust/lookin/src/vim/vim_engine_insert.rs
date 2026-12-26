//! Vim engine: Insert and Replace modes (typed keys, completion, soft tabs,
//! block insert) (vim_engine_insert.c)

#![forbid(unsafe_code)]

use super::vim_engine::*;
use super::vim_engine_ops::wrap_line;
use super::vim_keys::{
    ctrl, is_ctrl, is_special, KEY_BS, KEY_CR, KEY_DEL, KEY_DOWN, KEY_END, KEY_ESC, KEY_HOME, KEY_INSERT,
};
use super::vim_keys::{KEY_LEFT, KEY_NL, KEY_PAGEDOWN, KEY_PAGEUP, KEY_RIGHT, KEY_TAB, KEY_UP};
use super::vim_motion::char_class;
use super::vim_text::{find_prev_char, get_char, offset_to_index, strlen, It};
use crate::vim::vim_engine::RegType;
use crate::vim::vim_engine::VimMode;
use crate::vim_cat;
use std::collections::HashSet;

impl VimEngine {
    pub fn start_insert(&self, kind: u32, count: i32, mode: VimMode) {
        let it = self.cursor();
        self.set_field_mark(&self.ins_start, &it);
        self.ins_keys.borrow_mut().clear();
        self.replace_stack.borrow_mut().clear();
        self.ins_kind.set(kind);
        self.ins_count.set(if count > 0 { count } else { 1 });
        self.begin_change();
        self.set_mode(mode);
    }

    pub fn open_line(&self, below: bool) {
        let mut it = self.cursor();
        let line = it.line();
        let ind = if self.opt.get().autoindent { self.line_indent_text(line) } else { Vec::new() };
        self.ins_indented.set(!ind.is_empty());
        if below {
            it.line_end();
            self.insert_text(&mut it, &vim_cat!(b"\n", ind));
        } else {
            it.set_line_off(0);
            let start = it.off();
            self.insert_text(&mut it, &vim_cat!(ind, b"\n"));
            it = self.iter_at(start + strlen(&ind) as i32);
        }
        self.place_cursor(&it);
    }

    fn compl_end(&self) {
        *self.compl_words.borrow_mut() = None;
        *self.compl_prefix.borrow_mut() = None;
    }

    /// Ctrl-N / Ctrl-P: complete the word before the cursor from the buffer
    fn complete_word(&self, next: bool) {
        let cur = self.cursor();
        if self.compl_words.borrow().is_none() {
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
            self.compl_start.set(ws.off());
            let mut words = vec![prefix.clone()];
            let mut seen: HashSet<Vec<u8>> = HashSet::new();
            seen.insert(prefix.clone());
            let (s, t) = self.bounds();
            let subject = super::vim_text::gstring(&super::vim_text::buf_slice(&self.buf, &s, &t));
            let text = subject.as_bytes();
            // Words after the cursor first, then from the start (like Vim)
            let mut before: Vec<Vec<u8>> = Vec::new();
            let mut after: Vec<Vec<u8>> = Vec::new();
            let cur_byte = offset_to_index(text, self.compl_start.get() as usize);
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
            *self.compl_prefix.borrow_mut() = Some(prefix);
            self.compl_index.set(0);
            let single = words.len() == 1;
            *self.compl_words.borrow_mut() = Some(words);
            if single {
                self.message(true, b"Pattern not found");
                self.compl_end();
                return;
            }
        }
        let n = self.compl_words.borrow().as_ref().map_or(0, Vec::len) as i32;
        let mut dir = if next { 1 } else { -1 };
        if self.compl_index.get() == 0 {
            dir = 1;
        }
        let step = if next || self.compl_index.get() == 0 { dir } else { -1 };
        self.compl_index.set((self.compl_index.get() + step + n) % n);
        let word =
            self.compl_words.borrow().as_ref().map(|w| w[self.compl_index.get() as usize].clone()).unwrap_or_default();
        let mut s = self.iter_at(self.compl_start.get());
        let mut c = cur;
        self.delete(&mut s, &mut c);
        self.insert_text(&mut s, &word);
        self.place_cursor(&s);
        let shown = if self.compl_index.get() == 0 { n } else { self.compl_index.get() };
        self.message(false, &vim_cat!(b"match ", shown.to_string(), b" of ", (n - 1).to_string()));
    }

    /// Copy of the text inserted on the first line, for block insert
    fn replicate_block_insert(&self) {
        self.blk_active.set(false);
        let s = self.field_mark_iter(&self.ins_start);
        let cur = self.cursor();
        if cur <= s || cur.line() != s.line() {
            return;
        }
        let text = s.slice(&cur);
        let ts = self.opt.get().tabstop;
        let mut l = self.blk_first.get() + 1;
        while l <= self.blk_last.get() && l <= self.last_line() {
            let mut it = self.iter_line(l);
            if self.blk_eol.get() {
                it.line_end();
            } else {
                it.set_vcol(self.blk_vcol.get(), ts);
                let v = it.vcol(ts);
                if v < self.blk_vcol.get() && it.ends_line() {
                    if !self.blk_append.get() {
                        l += 1;
                        continue;
                    }
                    let pad = vec![b' '; (self.blk_vcol.get() - v) as usize];
                    self.insert_text(&mut it, &pad);
                }
            }
            self.insert_text(&mut it, &text);
            l += 1;
        }
        if self.blk_left.get() >= 0 {
            let mut first = self.iter_line(self.blk_first.get());
            first.set_vcol(self.blk_left.get(), ts);
            first.fwd(); // leaving Insert mode goes back one
            self.place_cursor(&first);
        }
    }

    /// The repeat keys of the Insert session: the command, the keys, Esc
    fn close_dot(&self) {
        let mut dot = self.dot_pending.borrow().clone().unwrap_or_default();
        dot.extend_from_slice(&self.ins_keys.borrow());
        super::vim_text::push_char(&mut dot, KEY_ESC);
        *self.shared.dot.borrow_mut() = dot;
    }

    pub fn leave_insert(&self, move_left: bool) {
        self.compl_end();
        self.ins_ctrl_r.set(false);
        self.ins_ctrl_v.set(false);
        self.ins_ctrl_x.set(false);
        if move_left {
            self.drop_auto_indent();
        }
        if self.ins_count.get() > 1 && !self.ins_repeating.get() && !self.blk_active.get() {
            let keys = self.ins_keys.borrow().clone();
            self.ins_repeating.set(true);
            // The count is read again each time: keys that start a new session change it
            let mut i = 1;
            while i < self.ins_count.get() {
                if self.ins_kind.get() == b'o' as u32 {
                    self.open_line(true);
                } else if self.ins_kind.get() == b'O' as u32 {
                    self.open_line(false);
                }
                self.feed_internal(&keys);
                self.drop_auto_indent();
                i += 1;
            }
            self.ins_repeating.set(false);
        }
        let s = self.field_mark_iter(&self.ins_start);
        let mut cur = self.cursor();
        if cur > s {
            let text = s.slice(&cur);
            self.reg_store(b'.' as u32, Some(&text), RegType::Char);
            self.set_mark(b'[' as u32, &s);
            self.set_mark(b']' as u32, &cur);
        }
        if self.blk_active.get() {
            self.replicate_block_insert();
        }
        cur = self.cursor();
        self.set_mark(b'^' as u32, &cur);
        if self.buffer_dirty.get() {
            self.set_mark(b'.' as u32, &cur);
        }
        if self.dot_pending.borrow().is_some() {
            self.close_dot();
            self.shared.dot_visual.set(self.dot_pending_visual.get());
            *self.dot_pending.borrow_mut() = None;
        }
        if move_left && !cur.starts_line() {
            cur.back();
            self.place_cursor(&cur);
        }
        self.set_mode(VimMode::Normal);
        self.end_change();
        if !move_left {
            return;
        }
        self.clamp_cursor();
        self.remember_column();
    }

    fn delete_before_cursor(&self, chars: i32) {
        let mut cur = self.cursor();
        let mut s = cur;
        for _ in 0..chars {
            s.back();
        }
        self.delete(&mut s, &mut cur);
    }

    /// Columns of a soft tab ('softtabstop', negative: 'shiftwidth'), 0 when off
    fn soft_tab_width(&self) -> i32 {
        let mut sts = self.opt.get().softtabstop;
        if sts < 0 {
            sts = if self.opt.get().shiftwidth > 0 { self.opt.get().shiftwidth } else { self.opt.get().tabstop };
        }
        sts
    }

    /// Tab in Insert mode: blanks up to the next 'softtabstop' column (or
    /// 'tabstop' when off); with 'noexpandtab' the blanks before the cursor are
    /// rebuilt with as many tabs as possible
    fn insert_soft_tab(&self) {
        let ts = if self.opt.get().tabstop > 0 { self.opt.get().tabstop } else { 8 };
        let mut width = self.soft_tab_width();
        if width <= 0 && !self.opt.get().expandtab {
            self.insert_at_cursor(b"\t");
            return;
        }
        if width <= 0 {
            width = ts;
        }
        let mut cur = self.cursor();
        let v = cur.vcol(ts);
        let target = (v / width + 1) * width;
        if self.mode.get() == VimMode::Replace {
            // One character is replaced, whatever the width
            let mut t = cur;
            let orig = if t.ends_line() { 0x1 } else { t.ch() };
            if orig != 0x1 {
                t.fwd();
                self.delete(&mut cur, &mut t);
            }
            let text = if self.opt.get().expandtab { vec![b' '; (target - v).max(1) as usize] } else { b"\t".to_vec() };
            let mut stack = self.replace_stack.borrow_mut();
            stack.extend_from_slice(&utf8(orig));
            stack.extend(std::iter::repeat_n(0x1, text.len() - 1));
            drop(stack);
            self.insert_at_cursor(&text);
            return;
        }
        if self.opt.get().expandtab {
            self.insert_at_cursor(&vec![b' '; (target - v).max(0) as usize]);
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
        let mut col = s.vcol(ts);
        let mut w = Vec::new();
        while (col / ts + 1) * ts <= target {
            w.push(b'\t');
            col = (col / ts + 1) * ts;
        }
        while col < target {
            w.push(b' ');
            col += 1;
        }
        self.delete(&mut s, &mut cur);
        self.insert_text(&mut s, &w);
        self.place_cursor(&s);
    }

    /// Backspace over blanks with 'softtabstop': delete back to the previous
    /// soft tab column (stopping at text), padding with spaces when a tab went
    /// too far. false when it does not apply (plain backspace).
    fn delete_soft_tab(&self) -> bool {
        let width = self.soft_tab_width();
        let ts = if self.opt.get().tabstop > 0 { self.opt.get().tabstop } else { 8 };
        if width <= 0 {
            return false;
        }
        let mut cur = self.cursor();
        if cur.starts_line() {
            return false;
        }
        let mut prev = cur;
        prev.back();
        if !is_blank_char(prev.ch()) {
            return false;
        }
        let v = cur.vcol(ts);
        let target = (v - 1) / width * width;
        let mut s = cur;
        while !s.starts_line() && s.vcol(ts) > target {
            let mut p = s;
            p.back();
            if !is_blank_char(p.ch()) {
                break;
            }
            s = p;
        }
        let col = s.vcol(ts);
        if self.mode.get() == VimMode::Replace {
            for _ in s.off()..cur.off() {
                self.replace_backspace();
            }
            return true;
        }
        self.delete(&mut s, &mut cur);
        if col < target {
            self.insert_text(&mut s, &vec![b' '; (target - col) as usize]);
        }
        self.place_cursor(&s);
        true
    }

    /// The indent of autoindent does not stay on a line left empty
    fn drop_auto_indent(&self) {
        if !self.ins_indented.replace(false) {
            return;
        }
        let mut cur = self.cursor();
        let mut s = cur;
        s.set_line_off(0);
        if cur.ends_line() && s.slice(&cur).iter().all(|&c| c == b' ' || c == b'\t') {
            self.delete(&mut s, &mut cur);
        }
    }

    pub fn insert_newline(&self, indent: bool) {
        let auto = indent && self.opt.get().autoindent;
        let ind = if auto { self.line_indent_text(self.cursor_line()) } else { Vec::new() };
        self.drop_auto_indent();
        let mut cur = self.cursor();
        if auto {
            // The blanks after the cursor give way to the indent
            let mut t = cur;
            while !t.ends_line() && is_blank_char(t.ch()) {
                t.fwd();
            }
            self.delete(&mut cur, &mut t);
        }
        self.ins_indented.set(!ind.is_empty());
        self.insert_text(&mut cur, &vim_cat!(b"\n", ind));
        self.place_cursor(&cur);
    }

    /// 'textwidth': the line is broken at a blank before the character k goes
    /// past it; in code, only a comment
    fn wrap_typed(&self, k: u32) {
        let o = self.opt.get();
        let cur = self.cursor();
        if o.textwidth <= 0 || cur.vcol(o.tabstop) < o.textwidth {
            return;
        }
        let line = cur.line();
        let text = self.line_text(line);
        let lead = self.line_lead(&text);
        if lead.code && lead.mark.is_empty() {
            return;
        }
        let mut start = self.iter_line(line);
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
        let from = self.ins_start.borrow().clone().map(|m| self.mark_iter(&m).off());
        self.delete(&mut start, &mut end);
        self.insert_text(&mut start, &out);
        if let Some(from) = from {
            let it = self.iter_at(from);
            self.set_field_mark(&self.ins_start, &it);
        }
        self.place_cursor(&start);
    }

    /// Backspace in Replace mode: the character replaced comes back
    fn replace_backspace(&self) {
        let mut cur = self.cursor();
        if self.replace_stack.borrow().is_empty() {
            if cur.back() {
                self.place_cursor(&cur);
            }
            return;
        }
        let last = find_prev_char(&self.replace_stack.borrow(), self.replace_stack.borrow().len()).unwrap_or(0);
        let orig = get_char(&self.replace_stack.borrow(), last);
        self.replace_stack.borrow_mut().truncate(last);
        self.delete_before_cursor(1);
        if orig != 0x1 {
            cur = self.cursor();
            self.insert_text(&mut cur, &utf8(orig));
            cur.back();
            self.place_cursor(&cur);
        }
    }

    /// Ctrl-W and Ctrl-U: delete from s, first only what this Insert typed
    fn delete_typed(&self, mut s: It) {
        let mut cur = self.cursor();
        if let Some(start) = self.opt_mark_iter(&self.ins_start).filter(|i| *i < cur && *i > s) {
            s = start;
        }
        if self.mode.get() == VimMode::Replace {
            for _ in s.off()..cur.off() {
                self.replace_backspace();
            }
        } else {
            self.delete(&mut s, &mut cur);
        }
    }

    /// The key Ctrl+V, Ctrl+R or Ctrl+X waits for; None: none does, or not this one
    fn awaited_key(&self, k: u32) -> Option<bool> {
        if self.ins_ctrl_v.get() {
            self.ins_ctrl_v.set(false);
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
            self.insert_at_cursor(&utf8(lit));
            self.record_insert_key(ctrl(b'v'));
            self.record_insert_key(k);
            return Some(true);
        }
        if self.ins_ctrl_r.get() {
            self.ins_ctrl_r.set(false);
            if k == b'=' as u32 {
                self.cmdline_open(k, None); // insert_value() once it is typed
                return Some(true);
            }
            match self.reg_get(k) {
                Some((text, _)) => {
                    self.insert_at_cursor(&text);
                    self.record_insert_keys(&text);
                }
                None => self.beep(),
            }
            return Some(true);
        }
        if self.ins_ctrl_x.replace(false) {
            if k == ctrl(b'n') || k == ctrl(b'p') {
                self.complete_word(k == ctrl(b'n'));
                return Some(true);
            }
            if k == ctrl(b'o') {
                // The completion of the language server (host)
                self.compl_end();
                if !self.host().complete() {
                    self.beep();
                }
                return Some(true);
            }
            if is_ctrl(k) {
                self.beep();
                return Some(true);
            }
        }
        None
    }

    /// Ctrl+W: where the word before cur starts
    fn word_start_before(cur: It) -> It {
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

        s
    }

    /// Ctrl+T, Ctrl+D: the line indented more or less, the cursor kept in its text
    fn indent_typed_line(&self, cur: It, amount: i32) {
        let line = cur.line();
        let mut end = cur;
        end.line_end();
        let from_end = end.off() - cur.off();
        self.shift_lines(line, line, amount);
        end = self.iter_line(line);
        end.line_end();
        let mut nc = self.iter_at((end.off() - from_end).max(0));
        let mut nb = end;
        nb.first_nonblank();
        if (nc.line() != line || nc < nb) && (nc < nb || nc.line() != line) {
            nc = nb;
        }
        self.place_cursor(&nc);
    }

    /// Ctrl+E, Ctrl+Y: the character below or above the cursor is typed
    fn copy_from_line(&self, cur: It, step: i32) {
        let line = cur.line() + step;
        if line < 0 || line > self.last_line() {
            self.beep();
            return;
        }
        let mut src = self.iter_line(line);
        src.set_vcol(cur.vcol(self.opt.get().tabstop), self.opt.get().tabstop);
        if src.ends_line() {
            self.beep();
            return;
        }
        let buf = utf8(src.ch());
        self.insert_at_cursor(&buf);
        self.record_insert_keys(&buf);
    }

    /// An arrow, Home, End or a page key while typing
    fn move_typing(&self, cur: It, k: u32) {
        let mut p = cur;
        let ts = self.opt.get().tabstop;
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
            p.line_end();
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
                let (known, first, last) = self.host_visible_lines(0, 0);
                if known {
                    page = (last - first - 1).max(1);
                }
                delta = if k == KEY_PAGEUP { -page } else { page };
            }
            let line = clamp_int(p.line() + delta, 0, self.last_line());
            let v = p.vcol(ts);
            p = self.iter_line(line);
            p.set_vcol(v, ts);
        }
        self.place_cursor(&p);
        // Moving starts a new undo step and a new repeatable insert
        if self.dot_pending.borrow().is_some() {
            self.close_dot();
            *self.dot_pending.borrow_mut() = Some(b"i".to_vec());
            self.shared.dot_count.set(0);
            self.dot_pending_visual.set(false);
        }
        self.end_change();
        self.begin_change();
        self.ins_keys.borrow_mut().clear();
        self.ins_count.set(1);
        self.set_field_mark(&self.ins_start, &p);
    }

    /// A key typed in Insert or Replace mode; false: the text view handles it
    pub fn insert_key(&self, k: u32) -> bool {
        let replaying = self.replaying.get() > 0;
        if let Some(taken) = self.awaited_key(k) {
            return taken;
        }
        if k == ctrl(b'x') {
            self.ins_ctrl_x.set(true);
            return true;
        }
        if self.compl_words.borrow().is_some() && k != ctrl(b'n') && k != ctrl(b'p') {
            self.compl_end();
        }

        if ![KEY_ESC, ctrl(b'c'), KEY_CR, KEY_NL].contains(&k) {
            self.ins_indented.set(false);
        }
        if !is_special(k) && !is_blank_char(k) && self.mode.get() == VimMode::Insert {
            self.wrap_typed(k);
        }
        let mut cur = self.cursor();
        match k {
            KEY_ESC => {
                self.leave_insert(true);
                return true;
            }
            _ if k == ctrl(b'c') => {
                self.leave_insert(true);
                return true;
            }
            KEY_CR => {
                self.insert_newline(true);
                self.record_insert_key(k);
                return true;
            }
            KEY_NL => {
                self.insert_newline(!replaying);
                self.record_insert_key(if replaying { k } else { KEY_CR });
                return true;
            }
            KEY_TAB => {
                if self.opt.get().expandtab || self.soft_tab_width() > 0 || replaying {
                    self.insert_soft_tab();
                    self.record_insert_key(k);
                    return true;
                }
                return false;
            }
            KEY_BS => {
                if self.mode.get() == VimMode::Replace {
                    let typed = !self.replace_stack.borrow().is_empty();
                    if !typed || !self.delete_soft_tab() {
                        self.replace_backspace();
                    }
                    self.record_insert_key(k);
                    return true;
                }
                if self.delete_soft_tab() {
                    self.record_insert_key(k);
                    return true;
                }
                if replaying {
                    if !cur.is_start() {
                        self.delete_before_cursor(1);
                    }
                    self.record_insert_key(k);
                    return true;
                }
                return false;
            }
            KEY_DEL => {
                if replaying {
                    let mut t = cur;
                    t.fwd();
                    self.delete(&mut cur, &mut t);
                    self.record_insert_key(k);
                    return true;
                }
                return false;
            }
            _ if k == ctrl(b'w') => {
                let s = Self::word_start_before(cur);
                self.delete_typed(s);
                self.record_insert_key(k);
                return true;
            }
            _ if k == ctrl(b'u') => {
                let mut s = cur;
                let mut nb = cur;
                nb.first_nonblank();
                if cur.starts_line() {
                    s.back(); // joins the lines, like Backspace
                } else if cur > nb {
                    s = nb;
                } else {
                    s.set_line_off(0);
                }
                self.delete_typed(s);
                self.record_insert_key(k);
                return true;
            }
            _ if k == ctrl(b't') || k == ctrl(b'd') => {
                self.indent_typed_line(cur, if k == ctrl(b't') { 1 } else { -1 });
                self.record_insert_key(k);
                return true;
            }
            _ if k == ctrl(b'r') => {
                self.ins_ctrl_r.set(true);
                return true;
            }
            _ if k == ctrl(b'v') || k == ctrl(b'q') => {
                self.ins_ctrl_v.set(true);
                return true;
            }
            _ if k == ctrl(b'a') || k == ctrl(b'@') => {
                if let Some((text, _)) = self.reg_get(b'.' as u32) {
                    self.insert_at_cursor(&text);
                    self.record_insert_keys(&text);
                }
                if k == ctrl(b'@') {
                    self.leave_insert(true);
                }
                return true;
            }
            _ if k == ctrl(b'e') || k == ctrl(b'y') => {
                self.copy_from_line(cur, if k == ctrl(b'e') { 1 } else { -1 });
                return true;
            }
            _ if k == ctrl(b'o') => {
                self.ins_ctrl_o.set(true);
                self.leave_insert(false);
                self.state_changed();
                return true;
            }
            _ if k == ctrl(b'n') || k == ctrl(b'p') => {
                self.complete_word(k == ctrl(b'n'));
                return true;
            }
            KEY_INSERT => {
                self.set_mode(if self.mode.get() == VimMode::Insert { VimMode::Replace } else { VimMode::Insert });
                return true;
            }
            KEY_LEFT | KEY_RIGHT | KEY_UP | KEY_DOWN | KEY_HOME | KEY_END | KEY_PAGEUP | KEY_PAGEDOWN => {
                self.move_typing(cur, k);
                return true;
            }
            _ => {}
        }
        if is_special(k) {
            return false; // other Ctrl keys: the application's
        }
        if self.mode.get() == VimMode::Replace {
            let mut t = cur;
            let orig;
            if !t.ends_line() {
                orig = utf8(t.ch());
                t.fwd();
                self.delete(&mut cur, &mut t);
            } else {
                orig = vec![0x1]; // appended: BS removes it
            }
            self.replace_stack.borrow_mut().extend_from_slice(crate::glib::until_nul(&orig));
            self.insert_at_cursor(&utf8(k));
            self.record_insert_key(k);
            return true;
        }
        if replaying {
            self.insert_at_cursor(&utf8(k));
            self.record_insert_key(k);
            return true;
        }
        false // the text view inserts it; on_insert_text records it
    }
}

/// CLAMP(x, low, high)
pub fn clamp_int(x: i32, low: i32, high: i32) -> i32 {
    if x > high {
        high
    } else if x < low {
        low
    } else {
        x
    }
}
