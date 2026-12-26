//! Vim engine: undo grouping, marks, jumps, registers, and the recording
//! of what the text view types in Insert mode (vim_engine.c)

#![forbid(unsafe_code)]

use super::vim_engine::*;
use super::vim_keys::{KEY_BS, KEY_DEL};
use super::vim_parse::VimCmd;
use super::vim_shared::{file_mark_slot, FileMark, Reg};
use super::vim_text::{push_char, strlen, It};
use crate::glib::unichar_tolower;
use crate::glib::until_nul;
use crate::vim::vim_engine::RegOp;
use crate::vim::vim_engine::RegType;
use crate::vim::vim_parse::CmdKind;
use crate::vim_cat;
use gtk4::prelude::*;

// ---------------------------------------------------------------------------
// Undo grouping, marks, jumps
// ---------------------------------------------------------------------------

impl VimEngine {
    /// Close the step being recorded: it becomes the newest undo step
    pub fn undo_close_step(&self) {
        let Some(st) = self.undo_cur.borrow_mut().take() else { return };
        if st.ops.is_empty() {
            return;
        }
        if self.undo_pos.get() < self.undo_steps.borrow().len() as i32 {
            self.undo_steps.borrow_mut().truncate(self.undo_pos.get() as usize); // drops the redo steps
            if self.saved_pos.get() > self.undo_pos.get() {
                self.saved_pos.set(-1);
            }
        }
        if let Some(op) = st.ops.last() {
            self.note_changed_place(op.offset);
        }
        self.undo_steps.borrow_mut().push(st);
        if self.undo_steps.borrow().len() > 1000 {
            self.undo_steps.borrow_mut().remove(0);
            if self.saved_pos.get() >= 0 {
                self.saved_pos.set(self.saved_pos.get() - 1);
            }
        }
        self.undo_pos.set(self.undo_steps.borrow().len() as i32);
    }

    /// The places changed, for g; and g,: the last one of each line
    fn note_changed_place(&self, offset: i32) {
        let it = self.iter_at(offset);
        let last = self.changes.borrow().last().cloned();
        match last {
            Some(m) if self.mark_iter(&m).line() == it.line() => self.move_mark(&m, &it),
            _ => {
                let m = self.create_mark(&it);
                self.changes.borrow_mut().push(m);
                if self.changes.borrow().len() > 100 {
                    let m = self.changes.borrow_mut().remove(0);
                    self.delete_mark(&m);
                }
            }
        }
        self.change_pos.set(self.changes.borrow().len() as i32);
    }

    pub fn undo_record(&self, insert: bool, offset: i32, text: &[u8], chars: i32) {
        if self.undoing.get() || chars <= 0 {
            return;
        }
        let op = UndoOp { insert, offset, chars, text: until_nul(text).to_vec() };
        if self.undo_cur.borrow().is_none() {
            let cur = self.cursor();
            *self.undo_cur.borrow_mut() = Some(UndoStep { ops: Vec::new(), cursor: (cur.line(), cur.line_off()) });
        }
        if let Some(step) = self.undo_cur.borrow_mut().as_mut() {
            step.ops.push(op);
        }
        // A change made outside a Vim command and outside a user action is its own step
        if !self.change_open.get() && !self.ext_action.get() {
            self.undo_close_step();
        }
    }

    pub fn begin_change(&self) {
        if self.change_open.get() {
            return;
        }
        self.change_open.set(true);
        self.begin_user_action();
    }

    /// Someone else's user action (an Org command, a mouse paste): one undo step
    pub fn on_begin_user_action(&self) {
        if !self.change_open.get() && !self.undoing.get() {
            self.ext_action.set(true);
        }
    }

    pub fn on_end_user_action(&self) {
        if !self.ext_action.get() {
            return;
        }
        self.ext_action.set(false);
        if !self.change_open.get() {
            self.undo_close_step();
        }
    }

    pub fn end_change(&self) {
        if !self.change_open.get() {
            return;
        }
        self.change_open.set(false);
        self.undo_close_step();
        self.end_user_action();
    }
}

pub fn mark_slot(name: u32) -> u32 {
    if name >= b'A' as u32 && name <= b'Z' as u32 {
        return name; // file marks: here when set in this file
    }
    if name == b'`' as u32 {
        return b'\'' as u32;
    }
    name
}

impl VimEngine {
    pub fn set_mark(&self, name: u32, it: &It) {
        let name = mark_slot(name);
        if name >= 128 {
            return;
        }
        if let Some(i) = file_mark_slot(name) {
            let Some(path) = self.host_file_name() else { return };
            self.shared.file_marks.borrow_mut()[i] =
                Some(FileMark { path, line: it.line(), index: it.0.line_index(), owner: self.id });
        }
        let slot = name as usize;
        let old = self.marks.borrow()[slot].clone();
        match old {
            None => {
                let m = self.create_mark(it);
                self.marks.borrow_mut()[slot] = Some(m);
            }
            Some(m) => self.move_mark(&m, it),
        }
    }

    pub fn get_mark(&self, name: u32) -> Option<It> {
        let name = mark_slot(name);
        if name >= 128 {
            return None;
        }
        if let Some(i) = file_mark_slot(name) {
            let shared = self.shared.file_marks.borrow()[i].clone()?;
            if shared.owner != self.id {
                // Set in this file before it was closed and opened again
                let own = shared.owner == 0 && self.host_file_name().as_ref() == Some(&shared.path);
                return own.then(|| {
                    let mut it = self.iter_line(shared.line.min(self.last_line()));
                    let len = it.0.bytes_in_line();
                    it.0.set_line_index(shared.index.min((len - 1).max(0)));
                    self.set_mark(name, &it);
                    it
                });
            }
        }
        let m = self.marks.borrow()[name as usize].clone();
        if m.is_none() && name == b'\'' as u32 {
            return Some(self.iter_line(0)); // no jump yet: '' goes to the start
        }
        m.map(|m| self.mark_iter(&m))
    }

    /// The engine closes: its file marks keep their last place
    pub fn close_file_marks(&self) {
        for (i, m) in self.shared.file_marks.borrow_mut().iter_mut().enumerate() {
            let Some(m) = m.as_mut().filter(|m| m.owner == self.id) else { continue };
            if let Some(mark) = self.marks.borrow()[i + b'A' as usize].as_ref() {
                let it = self.mark_iter(mark);
                (m.line, m.index) = (it.line(), it.0.line_index());
            }
            m.owner = 0;
        }
    }

    pub fn push_jump(&self) {
        let it = self.cursor();
        self.set_mark(b'\'' as u32, &it);
        // Drop the jumps after the current position, and an equal last entry
        while self.jumps.borrow().len() as i32 > self.jump_pos.get() {
            let m = self.jumps.borrow_mut().pop();
            if let Some(m) = m {
                self.delete_mark(&m);
            }
        }
        let mut i = 0;
        while i < self.jumps.borrow().len() {
            let m = self.jumps.borrow()[i].clone();
            let j = self.mark_iter(&m);
            if j.line() == it.line() {
                let m = self.jumps.borrow_mut().remove(i);
                self.delete_mark(&m);
                break;
            }
            i += 1;
        }
        if self.jumps.borrow().len() >= 100 {
            let m = self.jumps.borrow_mut().remove(0);
            self.delete_mark(&m);
        }
        let m = self.create_mark(&it);
        self.jumps.borrow_mut().push(m);
        self.jump_pos.set(self.jumps.borrow().len() as i32);
    }

    pub fn jump_older(&self, count: i32, older: bool) {
        if older && self.jump_pos.get() == self.jumps.borrow().len() as i32 {
            // Remember where we are so Tab can come back
            self.push_jump();
            self.jump_pos.set(self.jumps.borrow().len() as i32 - 1);
        }
        let target = self.jump_pos.get() + if older { -count } else { count };
        if target < 0 || target >= self.jumps.borrow().len() as i32 {
            // Past the ends: the host's history across files
            let moved = self.host().jump_history(older);
            if !moved {
                self.beep();
            }
            return;
        }
        self.jump_pos.set(target);
        let m = self.jumps.borrow()[target as usize].clone();
        let mut it = self.mark_iter(&m);
        it.clamp_normal();
        self.set_cursor(&it);
        self.remember_column();
    }
}

// ---------------------------------------------------------------------------
// Registers
// ---------------------------------------------------------------------------

impl VimEngine {
    pub fn reg_store(&self, name: u32, text: Option<&[u8]>, ty: RegType) {
        if name >= 128 {
            return;
        }
        self.shared.regs.borrow_mut()[name as usize] = Reg { text: text.map(Z::new), ty };
    }

    /// Shift "1.."8 to "2.."9 ("9 dropped, "1 emptied)
    pub fn shift_numbered(&self) {
        for r in (b'2'..=b'9').rev() {
            let mut regs = self.shared.regs.borrow_mut();
            let prev = std::mem::take(&mut regs[r as usize - 1]);
            regs[r as usize] = Reg { text: prev.text, ty: prev.ty };
            regs[r as usize - 1].ty = prev.ty;
        }
    }

    pub fn reg_set(&self, mut name: u32, text: &[u8], mut ty: RegType, kind: RegOp) {
        if name == b'_' as u32 {
            return;
        }
        let mut text: Vec<u8> = until_nul(text).to_vec();
        let explicit_reg = name != 0 && name != b'"' as u32;
        if name >= b'A' as u32 && name <= b'Z' as u32 {
            let lower = name - b'A' as u32 + b'a' as u32; // ASCII: name is A..Z
            let r = self.shared.regs.borrow()[lower as usize].clone();
            if let Some(rt) = &r.text {
                let joined;
                if ty == RegType::Line && r.ty != RegType::Line {
                    joined = vim_cat!(rt.b(), b"\n", text);
                } else if r.ty == RegType::Line && ty != RegType::Line {
                    joined = vim_cat!(rt.b(), text, b"\n");
                    ty = RegType::Line;
                } else {
                    joined = vim_cat!(rt.b(), text);
                }
                if r.ty == RegType::Line {
                    ty = RegType::Line;
                }
                self.reg_store(lower, Some(&joined), ty);
            } else {
                self.reg_store(lower, Some(&text), ty);
            }
            name = lower;
            text = self.shared.regs.borrow()[lower as usize].text.as_ref().map(|z| z.b().to_vec()).unwrap_or_default();
        } else if explicit_reg {
            self.reg_store(name, Some(&text), ty);
        }
        if explicit_reg && name < 128 && self.shared.regs.borrow()[name as usize].text.is_some() {
            ty = self.shared.regs.borrow()[name as usize].ty;
        }
        self.reg_store(b'"' as u32, Some(&text), ty);
        let text = self.shared.regs.borrow()[b'"' as usize].text.as_ref().map(|z| z.b().to_vec()).unwrap_or_default();
        if !explicit_reg {
            if kind == RegOp::Yank {
                self.reg_store(b'0' as u32, Some(&text), ty);
            } else if ty == RegType::Line || text.contains(&b'\n') {
                self.shift_numbered();
                self.reg_store(b'1' as u32, Some(&text), ty);
            } else {
                self.reg_store(b'-' as u32, Some(&text), ty);
            }
        }
        if name == b'+' as u32 || name == b'*' as u32 || (!explicit_reg && self.opt.get().unnamedplus) {
            self.reg_store(b'+' as u32, Some(&text), ty);
            self.reg_store(b'*' as u32, Some(&text), ty);
            *self.shared.clip_own.borrow_mut() = Some(text.clone());
            self.host().clipboard_set(until_nul(&text));
        }
    }

    /// The text and type of a register (None: empty or unknown)
    pub fn reg_get(&self, mut name: u32) -> Option<(Vec<u8>, RegType)> {
        if name == 0 {
            name = b'"' as u32;
        }
        if name >= b'A' as u32 && name <= b'Z' as u32 {
            name = unichar_tolower(name);
        }
        if name == b'%' as u32 {
            return self.host_file_name().map(|f| (f, RegType::Char));
        }
        if name == b'#' as u32 {
            return self.shared.alternate(self.host_file_name().as_deref()).map(|f| (f, RegType::Char));
        }
        if name == b'/' as u32 {
            return self.shared.last_pat.borrow().as_ref().map(|z| (z.b().to_vec(), RegType::Char));
        }
        if name == b':' as u32 {
            return self.shared.last_ex.borrow().as_ref().map(|z| (z.b().to_vec(), RegType::Char));
        }
        if name >= 128 {
            return None;
        }
        let r = &self.shared.regs.borrow()[name as usize];
        r.text.as_ref().map(|z| (z.b().to_vec(), r.ty))
    }

    /// A register's text and whether it is linewise (None: empty or unknown)
    pub fn register(&self, name: u32) -> Option<(Vec<u8>, bool)> {
        self.reg_get(name).map(|(t, ty)| (t, ty == RegType::Line))
    }

    /// The system clipboard now holds text ("+ and "* follow it)
    pub fn clipboard_changed(&self, text: &[u8]) {
        let text = until_nul(text);
        if self.shared.clip_own.borrow().as_deref() == Some(text) {
            return;
        }
        let ty = if text.ends_with(b"\n") { RegType::Line } else { RegType::Char };
        self.reg_store(b'+' as u32, Some(text), ty);
        self.reg_store(b'*' as u32, Some(text), ty);
        if self.opt.get().unnamedplus {
            self.reg_store(b'"' as u32, Some(text), ty);
        }
        *self.shared.clip_own.borrow_mut() = Some(text.to_vec());
    }
}

// ---------------------------------------------------------------------------
// Recording what the text view types in Insert mode
// ---------------------------------------------------------------------------

impl VimEngine {
    pub fn record_insert_keys(&self, keys: &[u8]) {
        if !self.ins_repeating.get() {
            self.ins_keys.borrow_mut().extend_from_slice(until_nul(keys));
        }
    }

    /// Keys the text view handled: for the macro too (feed() records the others)
    fn record_view_keys(&self, keys: &[u8]) {
        self.record_insert_keys(keys);
        if self.shared.rec_reg.get() != 0 && self.replaying.get() == 0 {
            self.shared.rec.borrow_mut().extend_from_slice(until_nul(keys));
        }
    }

    pub fn record_insert_key(&self, k: u32) {
        self.record_insert_keys(&utf8(k));
    }

    /// The text changed at offset, where removed characters gave way to added
    /// ones: the range to highlight again grows
    fn note_change(&self, at: i32, added: i32, removed: i32) {
        let was_dirty = self.buffer_dirty.replace(true);
        let (from, to) = match self.changed.get() {
            Some((from, to)) => (from.min(at), if to > at { (to - removed).max(at) + added } else { at + added }),
            None if was_dirty => return, // changes not followed
            None => (at, at + added),
        };
        self.changed.set(Some((from, to)));
    }

    pub fn on_insert_text(&self, loc: &It, text: &[u8]) {
        self.note_change(loc.off(), strlen(text) as i32, 0);
        let t = until_nul(text).to_vec();
        let loc = *loc;
        self.undo_record(true, loc.off(), &t, strlen(&t) as i32);
        let cur = self.cursor();
        if self.self_edit.get() == 0 {
            self.confirm_stale.set(true);
        }
        if self.self_edit.get() > 0 || self.replaying.get() > 0 || !self.mode.get().is_insert() || !cur.same(&loc) {
            return;
        }
        self.record_view_keys(&t);
    }

    pub fn on_delete_range(&self, s: &It, t: &It) {
        self.note_change(s.off(), 0, t.off() - s.off());
        let (s, t) = (*s, *t);
        if !self.undoing.get() {
            let text = s.slice(&t);
            self.undo_record(false, s.off(), &text, t.off() - s.off());
        }
        if self.self_edit.get() == 0 {
            self.confirm_stale.set(true);
        }
        if self.self_edit.get() > 0 || self.replaying.get() > 0 || !self.mode.get().is_insert() {
            return;
        }
        let cur = self.cursor();
        let n = t.off() - s.off();
        let k = if cur.same(&t) {
            KEY_BS
        } else if cur.same(&s) {
            KEY_DEL
        } else {
            return;
        };
        for _ in 0..n {
            self.record_view_keys(&utf8(k));
        }
    }

    pub fn on_modified_changed(&self, buf: &gtk4::TextBuffer) {
        if !buf.is_modified() && !self.undoing.get() {
            self.undo_close_step();
            self.saved_pos.set(self.undo_pos.get());
        }
    }

    pub fn on_mark_set(&self, buf: &gtk4::TextBuffer, mark: &gtk4::TextMark) {
        if *mark != buf.get_insert() || self.updating_visual.get() {
            return;
        }
        if self.mode.get().is_visual() {
            self.update_visual();
        }
    }

    pub fn start_recording_dot(&self, cmd: &VimCmd, extra: Option<&[u8]>) {
        let mut s = Vec::new();
        let add = |s: &mut Vec<u8>, c: u32| {
            if c != 0 {
                push_char(s, c);
            }
        };
        if cmd.kind == CmdKind::Operator || cmd.kind == CmdKind::OperatorLines {
            add(&mut s, cmd.op[0]);
            add(&mut s, cmd.op[1]);
            add(&mut s, cmd.force);
            if cmd.kind == CmdKind::OperatorLines {
                push_char(&mut s, if cmd.op[1] != 0 { cmd.op[1] } else { cmd.op[0] });
            }
        }
        if cmd.kind != CmdKind::OperatorLines {
            add(&mut s, cmd.key[0]);
            add(&mut s, cmd.key[1]);
            add(&mut s, cmd.arg);
        }
        if let Some(x) = extra {
            s.extend_from_slice(crate::glib::until_nul(x));
        }
        if self.mode.get().is_insert() {
            *self.dot_pending.borrow_mut() = Some(s);
            self.dot_pending_visual.set(false);
        } else {
            *self.shared.dot.borrow_mut() = crate::glib::until_nul(&s).to_vec();
            self.shared.dot_visual.set(false);
        }
        self.shared.dot_count.set(cmd.count);
        self.shared.dot_reg.set(cmd.reg);
    }
}
