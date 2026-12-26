//! Vim engine: Visual mode selection and its commands (vim_engine_visual.c)

#![forbid(unsafe_code)]

use super::vim_engine::*;
use super::vim_keys::{ctrl, KEY_ESC};
use super::vim_motion_textobj::{paragraph_lines, textobj};
use super::vim_parse::VimCmd;
use super::vim_text::{at_mark, end_of, push_char, It};
use crate::vim::vim_engine::RegType;
use crate::vim::vim_engine::ScrollCursor;
use crate::vim::vim_engine::VimMode;
use crate::vim::vim_parse::CmdKind;
use gtk4::prelude::*;

// ---------------------------------------------------------------------------
// Visual mode
// ---------------------------------------------------------------------------

impl VimEngine {
    /// The anchor of the Visual selection
    fn visual_anchor(&self) -> It {
        self.field_mark_iter(&self.vis_anchor)
    }

    /// Block columns of the selection, inclusive: (l1, l2, c1, c2)
    fn block_cols(&self) -> (i32, i32, i32, i32) {
        let a = self.visual_anchor();
        let c = self.cursor();
        let ts = self.opt.get().tabstop;
        let (la, lc) = (a.line(), c.line());
        let (va, vc) = (a.vcol(ts), c.vcol(ts));
        let (ea, ec) = (a.vcol_end(ts) - 1, c.vcol_end(ts) - 1);
        let c2 = if self.vis_eol.get() { VIM_MAXCOL } else { ea.max(ec) };
        (la.min(lc), la.max(lc), va.min(vc), c2)
    }

    /// Characters of line covered by block columns [c1, c2]
    pub fn block_line_span(&self, line: i32, c1: i32, c2: i32) -> Option<(It, It)> {
        let ts = self.opt.get().tabstop;
        let mut s = self.iter_line(line);
        s.set_vcol(c1, ts);
        if s.vcol(ts) < c1 && s.ends_line() {
            return None; // line shorter than the block
        }
        let mut t = s;
        if c2 == VIM_MAXCOL {
            t.line_end();
        } else {
            while !t.ends_line() && t.vcol(ts) <= c2 {
                t.fwd();
            }
        }
        Some((s, t))
    }

    pub fn visual_bounds(&self) -> (It, It) {
        let a = self.visual_anchor();
        let c = self.cursor();
        let (mut start, mut end) = if a <= c { (a, c) } else { (c, a) };
        if self.mode.get() == VimMode::VisualLine || self.mode.get() == VimMode::VisualBlock {
            start.set_line_off(0);
            if !end.fwd_line() {
                end = end_of(&self.buf);
            }
        } else if !end.is_end() {
            let on_char = !end.ends_line();
            end.fwd();
            // v$ takes the line break too, and v with j to a shorter line
            let past = self.want_eol.get() || self.curswant.get() >= end.vcol(self.opt.get().tabstop);
            if on_char && end.ends_line() && past && c >= a {
                end.fwd();
            }
        }
        (start, end)
    }

    pub fn update_visual(&self) {
        if self.updating_visual.get() {
            return;
        }
        self.updating_visual.set(true);
        self.remove_tag_everywhere(&self.tag_visual);
        if self.mode.get().is_visual() && self.vis_anchor.borrow().is_some() {
            // Our highlight replaces GTK's selection
            let cur = self.cursor();
            let bound = at_mark(&self.buf, &self.buf.selection_bound());
            if !cur.same(&bound) {
                self.place_cursor(&cur);
            }
            if self.mode.get() == VimMode::VisualBlock {
                let (l1, l2, c1, c2) = self.block_cols();
                for l in l1..=l2 {
                    if let Some((a, b)) = self.block_line_span(l, c1, c2) {
                        self.buf.apply_tag(&self.tag_visual, &a.0, &b.0);
                    }
                }
            } else {
                let (s, t) = self.visual_bounds();
                self.buf.apply_tag(&self.tag_visual, &s.0, &t.0);
            }
        }
        self.updating_visual.set(false);
    }

    pub fn enter_visual(&self, mode: VimMode) {
        let it = self.cursor();
        if !self.mode.get().is_visual() {
            self.set_field_mark(&self.vis_anchor, &it);
            self.vis_eol.set(false);
        }
        self.set_mode(mode);
        self.update_visual();
    }

    /// Leave Visual mode, remembering the selection for gv and '< '>
    pub fn exit_visual(&self) {
        if !self.mode.get().is_visual() {
            return;
        }
        let a = self.visual_anchor();
        let c = self.cursor();
        let (s, mut t) = self.visual_bounds();
        if self.mode.get() == VimMode::Visual {
            if t > s {
                t.back();
            }
            self.set_mark(b'<' as u32, &s);
            self.set_mark(b'>' as u32, &t);
        } else {
            let (mut first, mut last) = if a <= c { (a, c) } else { (c, a) };
            if self.mode.get() == VimMode::VisualLine {
                first.set_line_off(0);
                last.line_end();
                last.clamp_normal();
            }
            self.set_mark(b'<' as u32, &first);
            self.set_mark(b'>' as u32, &last);
        }
        self.last_vis_mode.set(self.mode.get());
        self.last_vis_eol.set(self.vis_eol.get());
        self.last_vis_anchor_off.set(a.off());
        self.last_vis_cursor_off.set(c.off());
        self.set_mode(VimMode::Normal);
        self.update_visual();
    }

    pub fn reselect_visual(&self) {
        if self.last_vis_mode.get() == VimMode::Normal {
            self.beep();
            return;
        }
        let m = self.last_vis_mode.get();
        let (a, c) = (self.last_vis_anchor_off.get(), self.last_vis_cursor_off.get());
        let eol = self.last_vis_eol.get();
        if self.mode.get().is_visual() {
            let ca = self.visual_anchor();
            let cc = self.cursor();
            self.last_vis_mode.set(self.mode.get());
            self.last_vis_anchor_off.set(ca.off());
            self.last_vis_cursor_off.set(cc.off());
            self.last_vis_eol.set(self.vis_eol.get());
        }
        let it = self.iter_at(a);
        self.set_field_mark(&self.vis_anchor, &it);
        let it = self.iter_at(c);
        self.place_cursor(&it);
        self.vis_eol.set(eol);
        self.set_mode(m);
        self.update_visual();
    }

    /// The selection as an operator range
    pub fn visual_range(&self) -> VimRange {
        let mut r = VimRange::default();
        if self.mode.get() == VimMode::VisualBlock {
            (r.line1, r.line2, r.vcol1, r.vcol2) = self.block_cols();
            r.ty = RegType::Block;
            let s = self.iter_line(r.line1);
            let mut t = self.iter_line(r.line2);
            t.line_end();
            r.start = s.off();
            r.end = t.off();
        } else {
            let (s, t) = self.visual_bounds();
            r.start = s.off();
            r.end = t.off();
            r.cursor = r.start;
            r.ty = if self.mode.get() == VimMode::VisualLine { RegType::Line } else { RegType::Char };
            r.line1 = s.line();
            let mut last = t;
            if last > s {
                last.back();
            }
            r.line2 = last.line();
            if r.ty == RegType::Line {
                r.line2 = self.visual_anchor().line().max(self.cursor_line());
            }
        }
        r
    }
}

// ---------------------------------------------------------------------------
// Visual mode commands
// ---------------------------------------------------------------------------

impl VimEngine {
    fn record_visual_dot(&self, cmd: &VimCmd, r: &VimRange, mode: VimMode) {
        let mut s = Vec::new();
        for k in [cmd.key[0], cmd.key[1], cmd.arg] {
            if k != 0 {
                push_char(&mut s, k);
            }
        }
        self.shared.dot_vis_mode.set(mode);
        self.shared.dot_vis_lines.set(r.line2 - r.line1);
        self.shared.dot_vis_cols.set(if mode == VimMode::VisualBlock {
            if r.vcol2 == VIM_MAXCOL {
                1
            } else {
                r.vcol2 - r.vcol1 + 1
            }
        } else if mode == VimMode::Visual && r.line1 == r.line2 {
            r.end - r.start
        } else {
            self.iter_at(r.end).line_off()
        });
        self.shared.dot_count.set(0);
        self.shared.dot_reg.set(cmd.reg);
        if self.mode.get().is_insert() {
            *self.dot_pending.borrow_mut() = Some(s);
            self.dot_pending_visual.set(true);
        } else {
            *self.shared.dot.borrow_mut() = s;
            self.shared.dot_visual.set(true);
        }
    }

    /// The Visual selection [start, end) (None: not in Visual mode)
    pub fn selection(&self) -> Option<(It, It)> {
        if !self.mode.get().is_visual() || self.vis_anchor.borrow().is_none() {
            return None;
        }
        Some(self.visual_bounds())
    }

    /// Select [start, end) in Visual mode
    pub fn select(&self, start: &It, end: &It) {
        if start >= end {
            return;
        }
        let s = *start;
        let mut t = *end;
        t.back(); // Visual mode includes the cursor
        if !self.mode.get().is_visual() {
            self.enter_visual(VimMode::Visual);
        } else if self.mode.get() != VimMode::Visual {
            self.set_mode(VimMode::Visual);
        }
        self.set_field_mark(&self.vis_anchor, &s);
        self.place_cursor(&t);
        self.update_visual();
        self.remember_column();
    }

    /// gn / gN: select the match, or extend the selection to it
    pub fn select_match(&self, forward: bool) {
        let visual = self.mode.get().is_visual();
        let Some((s, mut t)) = self.match_near(forward, visual) else { return self.beep() };
        if t > s {
            t.back();
        }
        let (from, to) = if forward { (s, t) } else { (t, s) };
        if !visual {
            self.place_cursor(&from);
            self.enter_visual(VimMode::Visual);
        }
        self.place_cursor(&to);
        self.update_visual();
        self.remember_column();
    }

    fn visual_text_object(&self, cmd: &VimCmd) {
        if cmd.key[1] == b'n' as u32 {
            // an / in: the syntax node around the selection, or back (host)
            let done = self.host().select_node(cmd.key[0] == b'a' as u32, cmd.count1());
            if !done {
                self.beep();
            }
            return;
        }
        let a = self.visual_anchor();
        let c = self.cursor();
        let (mut s, mut t) = if a.same(&c) { (c, c) } else { self.visual_bounds() };
        let mut lw = false;
        let last = paragraph_lines(cmd.key[0] == b'a' as u32, cmd.count1(), &s, &t).1;
        if !textobj(cmd.key[1], cmd.key[0] == b'a' as u32, cmd.count1(), &mut s, &mut t, &mut lw) || s > t {
            self.beep();
            return;
        }
        // ip takes lines, brackets and tags characters; a block of words stays one
        if cmd.key[1] == b'p' as u32 {
            self.set_mode(VimMode::VisualLine);
        } else if self.mode.get() != VimMode::VisualBlock || !b"wW\"'`".iter().any(|&c| cmd.key[1] == c as u32) {
            self.set_mode(VimMode::Visual);
        }
        self.set_field_mark(&self.vis_anchor, &s);
        if t > s && !(cmd.key[1] == b'p' as u32 && t.starts_line() && t.line() == last) {
            t.back();
            if cmd.key[1] == b's' as u32 {
                t.clamp_normal();
            }
        }
        self.place_cursor(&t);
        self.update_visual();
        self.remember_column();
    }

    fn visual_block_insert(&self, append: bool, to_eol: bool) {
        let r = self.visual_range();
        self.exit_visual();
        let ts = self.opt.get().tabstop;
        self.blk_active.set(true);
        self.blk_first.set(r.line1);
        self.blk_last.set(r.line2);
        self.blk_append.set(append);
        self.blk_left.set(r.vcol1);
        self.blk_eol.set(to_eol || (append && r.vcol2 == VIM_MAXCOL));
        let mut it = self.iter_line(r.line1);
        if self.blk_eol.get() {
            it.line_end();
            self.blk_vcol.set(it.vcol(ts));
        } else {
            self.blk_vcol.set(if append { r.vcol2 + 1 } else { r.vcol1 });
            it.set_vcol(self.blk_vcol.get(), ts);
            let v = it.vcol(ts);
            if append && v < self.blk_vcol.get() {
                let pad = vec![b' '; (self.blk_vcol.get() - v) as usize];
                self.insert_text(&mut it, &pad);
            }
        }
        self.place_cursor(&it);
        self.start_insert(if append { b'A' as u32 } else { b'I' as u32 }, 1, VimMode::Insert);
    }
}

const fn k(c: u8) -> u32 {
    c as u32
}

impl VimEngine {
    /// A motion moves the end of the selection
    fn visual_motion(&self, cmd: &VimCmd) {
        if cmd.key[0] == k(b'/') || cmd.key[0] == k(b'?') {
            self.open_cmdline_for(cmd.key[0], cmd.count, None);
            return;
        }
        let cur = self.cursor();
        let Some(m) = self.do_motion(cmd, false, &cur) else {
            self.beep();
            return;
        };
        if self.mode.get() == VimMode::VisualBlock && !m.want_eol && !m.keep_want {
            self.vis_eol.set(false);
        }
        self.move_cursor(&m);
    }

    /// o, O: the cursor goes to the other end of the selection (columns: the
    /// other corner of the line)
    fn swap_visual_ends(&self, columns: bool) {
        let a = self.visual_anchor();
        let c = self.cursor();
        if columns {
            let ts = self.opt.get().tabstop;
            let (va, vc) = (a.vcol(ts), c.vcol(ts));
            let (mut na, mut nc) = (a, c);
            na.set_vcol(vc, ts);
            nc.set_vcol(va, ts);
            self.set_field_mark(&self.vis_anchor, &na);
            self.place_cursor(&nc);
        } else {
            self.set_field_mark(&self.vis_anchor, &c);
            self.place_cursor(&a);
        }
        self.update_visual();
        self.remember_column();
    }

    /// Insert at the start (I) or append after the end (A) of the selection
    fn visual_insert(&self, kk: u32, mode: VimMode) {
        let (s, mut t) = self.visual_bounds();
        if mode == VimMode::VisualLine {
            t = self.iter_line(self.visual_range().line2);
            t.line_end();
        } else if t.starts_line() && t.line() > s.line() {
            t.back(); // v$A: before the line break
        }
        let at = if kk == k(b'I') { s.off() } else { t.off() };
        self.exit_visual();
        let it = self.iter_at(at);
        self.place_cursor(&it);
        self.start_insert(kk, 1, VimMode::Insert);
    }

    /// The operator a key applies to the selection (op[0] is 0: none), r set to
    /// what it takes, and whether it changes the text
    fn visual_operator(cmd: &VimCmd, mode: VimMode, r: &mut VimRange) -> (VimCmd, bool) {
        let (kk, k1) = (cmd.key[0], cmd.key[1]);
        let mut op = *cmd;
        op.kind = CmdKind::VisualOp;
        op.op = [0, 0];
        let mut change = true;
        match char::from_u32(kk).unwrap_or('\0') {
            'd' | 'x' => op.op[0] = k(b'd'),
            'X' | 'D' => {
                op.op[0] = k(b'd');
                if mode == VimMode::VisualBlock {
                    if kk == k(b'D') {
                        r.vcol2 = VIM_MAXCOL;
                    }
                } else {
                    r.ty = RegType::Line;
                }
            }
            'y' => {
                op.op[0] = k(b'y');
                change = false;
            }
            'Y' => {
                op.op[0] = k(b'y');
                change = false;
                if mode != VimMode::VisualBlock {
                    r.ty = RegType::Line;
                }
            }
            'c' | 's' => op.op[0] = k(b'c'),
            'C' | 'S' | 'R' => {
                op.op[0] = k(b'c');
                if mode == VimMode::VisualBlock && kk == k(b'C') {
                    r.vcol2 = VIM_MAXCOL;
                } else {
                    r.ty = RegType::Line;
                }
            }
            '<' | '>' | '=' => op.op[0] = kk,
            '!' => {
                op.op[0] = kk;
                change = false;
            }
            '~' => op.op = [k(b'g'), k(b'~')],
            'u' => op.op = [k(b'g'), k(b'u')],
            'U' => op.op = [k(b'g'), k(b'U')],
            'g' => {
                if b"~uU?qwc".iter().any(|&c| k1 == k(c)) {
                    op.op = [k(b'g'), k1];
                }
            }
            _ => {}
        }
        (op, change)
    }

    /// r: every character of the selection replaced
    fn replace_selection(&self, r: &VimRange, with: u32) {
        let rch = utf8(with);
        if r.ty == RegType::Block {
            for l in r.line1..=r.line2 {
                let Some((mut a, mut b)) = self.block_line_span(l, r.vcol1, r.vcol2) else { continue };
                let na = b.off() - a.off();
                let mut rep = Vec::new();
                for _ in 0..na {
                    rep.extend_from_slice(crate::glib::until_nul(&rch));
                }
                self.delete(&mut a, &mut b);
                self.insert_text(&mut a, &rep);
            }
        } else {
            let (mut s, mut t) = self.range_iters(r);
            let text = s.slice(&t);
            let mut rep = Vec::new();
            let mut i = 0;
            while i < text.len() && text[i] != 0 {
                if text[i] == b'\n' {
                    rep.push(b'\n');
                } else {
                    rep.extend_from_slice(crate::glib::until_nul(&rch));
                }
                i = super::vim_text::next(&text, i);
            }
            self.delete(&mut s, &mut t);
            self.insert_text(&mut s, &rep);
        }
        let mut it = self.iter_at(r.start);
        if r.ty == RegType::Block {
            it = self.iter_line(r.line1);
            it.set_vcol(r.vcol1, self.opt.get().tabstop);
        }
        self.set_cursor(&it);
    }

    pub fn exec_visual(&self, cmd: &VimCmd) {
        if cmd.kind == CmdKind::Motion {
            self.visual_motion(cmd);
            return;
        }
        if cmd.kind == CmdKind::Textobj {
            self.visual_text_object(cmd);
            return;
        }
        let (kk, k1) = (cmd.key[0], cmd.key[1]);
        let n = cmd.count1();
        let mode = self.mode.get();

        if kk == KEY_ESC || kk == ctrl(b'c') {
            self.exit_visual();
            return;
        }
        if kk == k(b'v') || kk == k(b'V') || kk == ctrl(b'v') {
            let want = if kk == k(b'v') {
                VimMode::Visual
            } else if kk == k(b'V') {
                VimMode::VisualLine
            } else {
                VimMode::VisualBlock
            };
            if want == mode {
                self.exit_visual();
            } else {
                self.enter_visual(want);
            }
            return;
        }
        if kk == k(b'o') || kk == k(b'O') {
            self.swap_visual_ends(kk == k(b'O') && mode == VimMode::VisualBlock);
            return;
        }
        if kk == k(b'g') && k1 == k(b'v') {
            self.reselect_visual();
            return;
        }
        if kk == k(b'g') && (k1 == k(b'n') || k1 == k(b'N')) {
            self.select_match(k1 == k(b'n'));
            return;
        }
        if kk == k(b':') {
            self.exit_visual();
            self.cmdline_open(k(b':'), Some(b"'<,'>"));
            return;
        }
        if kk == k(b'm') {
            let c = self.cursor();
            self.set_mark(cmd.arg, &c);
            return;
        }
        if kk == k(b'z') {
            let how = if k1 == k(b't') {
                ScrollCursor::CursorTop
            } else if k1 == k(b'b') {
                ScrollCursor::CursorBottom
            } else {
                ScrollCursor::CursorCenter
            };
            self.host().scroll(how, 0);
            return;
        }
        if b"eydufb".iter().any(|&c| kk == ctrl(c)) {
            self.scroll_page(kk, cmd.count);
            return;
        }
        if kk == k(b'I') || kk == k(b'A') {
            if mode != VimMode::VisualBlock {
                self.visual_insert(kk, mode);
                return;
            }
            let r = self.visual_range();
            self.visual_block_insert(kk == k(b'A'), false);
            self.record_visual_dot(cmd, &r, mode);
            return;
        }

        // Commands acting on the selection
        let mut r = self.visual_range();
        let (op, change) = Self::visual_operator(cmd, mode, &mut r);
        if r.ty == RegType::Line && mode != VimMode::VisualLine {
            let (s, t) = self.range_iters(&r);
            r.start = s.off();
            r.end = t.off();
            r.cursor = r.start;
        }
        if op.op[0] != 0 {
            self.exit_visual();
            self.apply_operator(&op, &mut r, false);
            if change {
                self.record_visual_dot(cmd, &r, mode);
            }
            return;
        }
        if kk == k(b'r') {
            self.exit_visual();
            self.replace_selection(&r, cmd.arg);
            self.record_visual_dot(cmd, &r, mode);
            return;
        }
        if kk == k(b'J') {
            self.exit_visual();
            self.join_lines(r.line1, r.line2.max(r.line1 + 1), true);
            self.record_visual_dot(cmd, &r, mode);
            return;
        }
        if kk == k(b'g') {
            if k1 == k(b'J') {
                self.exit_visual();
                self.join_lines(r.line1, r.line2.max(r.line1 + 1), false);
                self.record_visual_dot(cmd, &r, mode);
                return;
            }
            if k1 == ctrl(b'a') || k1 == ctrl(b'x') {
                self.exit_visual();
                let step = if k1 == ctrl(b'a') { 1 } else { -1 } * n as i64;
                let mut delta = step;
                for l in r.line1..=r.line2 {
                    let mut p = self.iter_line(l);
                    let mut le = p;
                    le.line_end();
                    if self.increment_at(&mut p, le.off(), delta) {
                        delta += step;
                    }
                }
                self.set_cursor_line(r.line1, false);
                return;
            }
            self.exit_visual();
            return;
        }
        if kk == k(b'p') || kk == k(b'P') {
            self.put_over_selection(cmd.reg, n, kk == k(b'P'));
            self.record_visual_dot(cmd, &r, mode);
            return;
        }
        if kk == ctrl(b'a') || kk == ctrl(b'x') {
            self.exit_visual();
            let delta = if kk == ctrl(b'a') { 1 } else { -1 } * n as i64;
            for l in r.line1..=r.line2 {
                let mut p = self.iter_line(l);
                if l == r.line1 && r.ty == RegType::Char {
                    p = self.iter_at(r.start);
                }
                let mut le = p;
                le.line_end();
                self.increment_at(&mut p, le.off(), delta);
            }
            self.set_cursor_line(r.line1, false);
            self.record_visual_dot(cmd, &r, mode);
            return;
        }
        self.beep();
    }

    /// The ! operator: the command line opens with the lines as a range
    pub fn open_filter(&self, cmd: &VimCmd, l1: i32, l2: i32) {
        if cmd.kind == CmdKind::VisualOp {
            self.cmdline_open(b':' as u32, Some(b"'<,'>!"));
            return;
        }
        let it = self.iter_line(l1);
        self.place_cursor(&it);
        let range = if l2 > l1 { format!(".,.+{}!", l2 - l1) } else { ".!".to_string() };
        self.cmdline_open(b':' as u32, Some(range.as_bytes()));
        self.cl_filter.set(Some(*cmd)); // for . once the command is typed
    }
}
