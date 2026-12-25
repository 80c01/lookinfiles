//! Vim engine: undo grouping, marks, jumps, registers, and the recording
//! of what the text view types in Insert mode (vim_engine.c)

#![forbid(unsafe_code)]

use super::vim_engine::*;
use super::vim_engine_visual::update_visual;
use super::vim_keys::{KEY_BS, KEY_DEL};
use super::vim_motion::clamp_normal;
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
use std::ffi::c_int;

// ---------------------------------------------------------------------------
// Undo grouping, marks, jumps
// ---------------------------------------------------------------------------

/// Close the step being recorded: it becomes the newest undo step
pub fn undo_close_step(e: &VimEngine) {
    let Some(st) = e.undo_cur.borrow_mut().take() else { return };
    if st.ops.is_empty() {
        return;
    }
    if e.undo_pos.get() < e.undo_steps.borrow().len() as c_int {
        e.undo_steps.borrow_mut().truncate(e.undo_pos.get() as usize); // drops the redo steps
        if e.saved_pos.get() > e.undo_pos.get() {
            e.saved_pos.set(-1);
        }
    }
    if let Some(op) = st.ops.last() {
        note_changed_place(e, op.offset);
    }
    e.undo_steps.borrow_mut().push(st);
    if e.undo_steps.borrow().len() > 1000 {
        e.undo_steps.borrow_mut().remove(0);
        if e.saved_pos.get() >= 0 {
            e.saved_pos.set(e.saved_pos.get() - 1);
        }
    }
    e.undo_pos.set(e.undo_steps.borrow().len() as c_int);
}

/// The places changed, for g; and g,: the last one of each line
fn note_changed_place(e: &VimEngine, offset: c_int) {
    let it = iter_at(e, offset);
    let last = e.changes.borrow().last().cloned();
    match last {
        Some(m) if mark_iter(e, &m).line() == it.line() => move_mark(e, &m, &it),
        _ => {
            let m = create_mark(e, &it);
            e.changes.borrow_mut().push(m);
            if e.changes.borrow().len() > 100 {
                let m = e.changes.borrow_mut().remove(0);
                delete_mark(e, &m);
            }
        }
    }
    e.change_pos.set(e.changes.borrow().len() as c_int);
}

pub fn undo_record(e: &VimEngine, insert: bool, offset: c_int, text: &[u8], chars: c_int) {
    if e.undoing.get() || chars <= 0 {
        return;
    }
    let op = UndoOp { insert, offset, chars, text: until_nul(text).to_vec() };
    if e.undo_cur.borrow().is_none() {
        let cur = cursor(e);
        *e.undo_cur.borrow_mut() = Some(UndoStep { ops: Vec::new(), cursor: (cur.line(), cur.line_off()) });
    }
    if let Some(step) = e.undo_cur.borrow_mut().as_mut() {
        step.ops.push(op);
    }
    // A change made outside a Vim command and outside a user action is its own step
    if !e.change_open.get() && !e.ext_action.get() {
        undo_close_step(e);
    }
}

pub fn begin_change(e: &VimEngine) {
    if e.change_open.get() {
        return;
    }
    e.change_open.set(true);
    begin_user_action(e);
}

/// Someone else's user action (an Org command, a mouse paste): one undo step
pub fn on_begin_user_action(e: &VimEngine) {
    if !e.change_open.get() && !e.undoing.get() {
        e.ext_action.set(true);
    }
}

pub fn on_end_user_action(e: &VimEngine) {
    if !e.ext_action.get() {
        return;
    }
    e.ext_action.set(false);
    if !e.change_open.get() {
        undo_close_step(e);
    }
}

pub fn end_change(e: &VimEngine) {
    if !e.change_open.get() {
        return;
    }
    e.change_open.set(false);
    undo_close_step(e);
    end_user_action(e);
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

pub fn set_mark(e: &VimEngine, name: u32, it: &It) {
    let name = mark_slot(name);
    if name >= 128 {
        return;
    }
    if let Some(i) = file_mark_slot(name) {
        let Some(path) = host_file_name(e) else { return };
        e.shared.file_marks.borrow_mut()[i] =
            Some(FileMark { path, line: it.line(), index: it.0.line_index(), owner: e.id });
    }
    let slot = name as usize;
    let old = e.marks.borrow()[slot].clone();
    match old {
        None => {
            let m = create_mark(e, it);
            e.marks.borrow_mut()[slot] = Some(m);
        }
        Some(m) => move_mark(e, &m, it),
    }
}

pub fn get_mark(e: &VimEngine, name: u32) -> Option<It> {
    let name = mark_slot(name);
    if name >= 128 {
        return None;
    }
    if let Some(i) = file_mark_slot(name) {
        let shared = e.shared.file_marks.borrow()[i].clone()?;
        if shared.owner != e.id {
            // Set in this file before it was closed and opened again
            let own = shared.owner == 0 && host_file_name(e).as_ref() == Some(&shared.path);
            return own.then(|| {
                let mut it = iter_line(e, shared.line.min(last_line(e)));
                let len = it.0.bytes_in_line();
                it.0.set_line_index(shared.index.min((len - 1).max(0)));
                set_mark(e, name, &it);
                it
            });
        }
    }
    let m = e.marks.borrow()[name as usize].clone();
    if m.is_none() && name == b'\'' as u32 {
        return Some(iter_line(e, 0)); // no jump yet: '' goes to the start
    }
    m.map(|m| mark_iter(e, &m))
}

/// The engine closes: its file marks keep their last place
pub fn close_file_marks(e: &VimEngine) {
    for (i, m) in e.shared.file_marks.borrow_mut().iter_mut().enumerate() {
        let Some(m) = m.as_mut().filter(|m| m.owner == e.id) else { continue };
        if let Some(mark) = e.marks.borrow()[i + b'A' as usize].as_ref() {
            let it = mark_iter(e, mark);
            (m.line, m.index) = (it.line(), it.0.line_index());
        }
        m.owner = 0;
    }
}

pub fn push_jump(e: &VimEngine) {
    let it = cursor(e);
    set_mark(e, b'\'' as u32, &it);
    // Drop the jumps after the current position, and an equal last entry
    while e.jumps.borrow().len() as c_int > e.jump_pos.get() {
        let m = e.jumps.borrow_mut().pop();
        if let Some(m) = m {
            delete_mark(e, &m);
        }
    }
    let mut i = 0;
    while i < e.jumps.borrow().len() {
        let m = e.jumps.borrow()[i].clone();
        let j = mark_iter(e, &m);
        if j.line() == it.line() {
            let m = e.jumps.borrow_mut().remove(i);
            delete_mark(e, &m);
            break;
        }
        i += 1;
    }
    if e.jumps.borrow().len() >= 100 {
        let m = e.jumps.borrow_mut().remove(0);
        delete_mark(e, &m);
    }
    let m = create_mark(e, &it);
    e.jumps.borrow_mut().push(m);
    e.jump_pos.set(e.jumps.borrow().len() as c_int);
}

pub fn jump_older(e: &VimEngine, count: c_int, older: bool) {
    if older && e.jump_pos.get() == e.jumps.borrow().len() as c_int {
        // Remember where we are so Tab can come back
        push_jump(e);
        e.jump_pos.set(e.jumps.borrow().len() as c_int - 1);
    }
    let target = e.jump_pos.get() + if older { -count } else { count };
    if target < 0 || target >= e.jumps.borrow().len() as c_int {
        // Past the ends: the host's history across files
        let moved = host(e).jump_history(older);
        if !moved {
            beep(e);
        }
        return;
    }
    e.jump_pos.set(target);
    let m = e.jumps.borrow()[target as usize].clone();
    let mut it = mark_iter(e, &m);
    clamp_normal(&mut it);
    set_cursor(e, &it);
    remember_column(e);
}

// ---------------------------------------------------------------------------
// Registers
// ---------------------------------------------------------------------------

pub fn reg_store(e: &VimEngine, name: u32, text: Option<&[u8]>, ty: RegType) {
    if name >= 128 {
        return;
    }
    e.shared.regs.borrow_mut()[name as usize] = Reg { text: text.map(Z::new), ty };
}

/// Shift "1.."8 to "2.."9 ("9 dropped, "1 emptied)
pub fn shift_numbered(e: &VimEngine) {
    for r in (b'2'..=b'9').rev() {
        let mut regs = e.shared.regs.borrow_mut();
        let prev = std::mem::take(&mut regs[r as usize - 1]);
        regs[r as usize] = Reg { text: prev.text, ty: prev.ty };
        regs[r as usize - 1].ty = prev.ty;
    }
}

pub fn reg_set(e: &VimEngine, mut name: u32, text: &[u8], mut ty: RegType, kind: RegOp) {
    if name == b'_' as u32 {
        return;
    }
    let mut text: Vec<u8> = until_nul(text).to_vec();
    let explicit_reg = name != 0 && name != b'"' as u32;
    if name >= b'A' as u32 && name <= b'Z' as u32 {
        let lower = name - b'A' as u32 + b'a' as u32; // ASCII: name is A..Z
        let r = e.shared.regs.borrow()[lower as usize].clone();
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
            reg_store(e, lower, Some(&joined), ty);
        } else {
            reg_store(e, lower, Some(&text), ty);
        }
        name = lower;
        text = e.shared.regs.borrow()[lower as usize].text.as_ref().map(|z| z.b().to_vec()).unwrap_or_default();
    } else if explicit_reg {
        reg_store(e, name, Some(&text), ty);
    }
    if explicit_reg && name < 128 && e.shared.regs.borrow()[name as usize].text.is_some() {
        ty = e.shared.regs.borrow()[name as usize].ty;
    }
    reg_store(e, b'"' as u32, Some(&text), ty);
    let text = e.shared.regs.borrow()[b'"' as usize].text.as_ref().map(|z| z.b().to_vec()).unwrap_or_default();
    if !explicit_reg {
        if kind == RegOp::Yank {
            reg_store(e, b'0' as u32, Some(&text), ty);
        } else if ty == RegType::Line || text.contains(&b'\n') {
            shift_numbered(e);
            reg_store(e, b'1' as u32, Some(&text), ty);
        } else {
            reg_store(e, b'-' as u32, Some(&text), ty);
        }
    }
    if name == b'+' as u32 || name == b'*' as u32 || (!explicit_reg && e.opt.get().unnamedplus) {
        reg_store(e, b'+' as u32, Some(&text), ty);
        reg_store(e, b'*' as u32, Some(&text), ty);
        *e.shared.clip_own.borrow_mut() = Some(text.clone());
        host(e).clipboard_set(until_nul(&text));
    }
}

/// The text and type of a register (None: empty or unknown)
pub fn reg_get(e: &VimEngine, mut name: u32) -> Option<(Vec<u8>, RegType)> {
    if name == 0 {
        name = b'"' as u32;
    }
    if name >= b'A' as u32 && name <= b'Z' as u32 {
        name = unichar_tolower(name);
    }
    if name == b'%' as u32 {
        return host_file_name(e).map(|f| (f, RegType::Char));
    }
    if name == b'#' as u32 {
        return e.shared.alternate(host_file_name(e).as_deref()).map(|f| (f, RegType::Char));
    }
    if name == b'/' as u32 {
        return e.shared.last_pat.borrow().as_ref().map(|z| (z.b().to_vec(), RegType::Char));
    }
    if name == b':' as u32 {
        return e.shared.last_ex.borrow().as_ref().map(|z| (z.b().to_vec(), RegType::Char));
    }
    if name >= 128 {
        return None;
    }
    let r = &e.shared.regs.borrow()[name as usize];
    r.text.as_ref().map(|z| (z.b().to_vec(), r.ty))
}

/// A register's text and whether it is linewise (None: empty or unknown)
pub fn register(e: &VimEngine, name: u32) -> Option<(Vec<u8>, bool)> {
    reg_get(e, name).map(|(t, ty)| (t, ty == RegType::Line))
}

/// The system clipboard now holds text ("+ and "* follow it)
pub fn clipboard_changed(e: &VimEngine, text: &[u8]) {
    let text = until_nul(text);
    if e.shared.clip_own.borrow().as_deref() == Some(text) {
        return;
    }
    let ty = if text.ends_with(b"\n") { RegType::Line } else { RegType::Char };
    reg_store(e, b'+' as u32, Some(text), ty);
    reg_store(e, b'*' as u32, Some(text), ty);
    if e.opt.get().unnamedplus {
        reg_store(e, b'"' as u32, Some(text), ty);
    }
    *e.shared.clip_own.borrow_mut() = Some(text.to_vec());
}

// ---------------------------------------------------------------------------
// Recording what the text view types in Insert mode
// ---------------------------------------------------------------------------

pub fn record_insert_keys(e: &VimEngine, keys: &[u8]) {
    if !e.ins_repeating.get() {
        e.ins_keys.borrow_mut().extend_from_slice(until_nul(keys));
    }
}

/// Keys the text view handled: for the macro too (feed() records the others)
fn record_view_keys(e: &VimEngine, keys: &[u8]) {
    record_insert_keys(e, keys);
    if e.shared.rec_reg.get() != 0 && e.replaying.get() == 0 {
        e.shared.rec.borrow_mut().extend_from_slice(until_nul(keys));
    }
}

pub fn record_insert_key(e: &VimEngine, k: u32) {
    record_insert_keys(e, &utf8(k));
}

/// The text changed at offset, where removed characters gave way to added
/// ones: the range to highlight again grows
fn note_change(e: &VimEngine, at: c_int, added: c_int, removed: c_int) {
    let was_dirty = e.buffer_dirty.replace(true);
    let (from, to) = match e.changed.get() {
        Some((from, to)) => (from.min(at), if to > at { (to - removed).max(at) + added } else { at + added }),
        None if was_dirty => return, // changes not followed
        None => (at, at + added),
    };
    e.changed.set(Some((from, to)));
}

pub fn on_insert_text(e: &VimEngine, loc: &It, text: &[u8]) {
    note_change(e, loc.off(), strlen(text) as c_int, 0);
    let t = until_nul(text).to_vec();
    let loc = *loc;
    undo_record(e, true, loc.off(), &t, strlen(&t) as c_int);
    let cur = cursor(e);
    if e.self_edit.get() == 0 {
        e.confirm_stale.set(true);
    }
    if e.self_edit.get() > 0 || e.replaying.get() > 0 || !is_insert(e.mode.get()) || !cur.same(&loc) {
        return;
    }
    record_view_keys(e, &t);
}

pub fn on_delete_range(e: &VimEngine, s: &It, t: &It) {
    note_change(e, s.off(), 0, t.off() - s.off());
    let (s, t) = (*s, *t);
    if !e.undoing.get() {
        let text = s.slice(&t);
        undo_record(e, false, s.off(), &text, t.off() - s.off());
    }
    if e.self_edit.get() == 0 {
        e.confirm_stale.set(true);
    }
    if e.self_edit.get() > 0 || e.replaying.get() > 0 || !is_insert(e.mode.get()) {
        return;
    }
    let cur = cursor(e);
    let n = t.off() - s.off();
    let k = if cur.same(&t) {
        KEY_BS
    } else if cur.same(&s) {
        KEY_DEL
    } else {
        return;
    };
    for _ in 0..n {
        record_view_keys(e, &utf8(k));
    }
}

pub fn on_modified_changed(e: &VimEngine, buf: &gtk4::TextBuffer) {
    if !buf.is_modified() && !e.undoing.get() {
        undo_close_step(e);
        e.saved_pos.set(e.undo_pos.get());
    }
}

pub fn on_mark_set(e: &VimEngine, buf: &gtk4::TextBuffer, mark: &gtk4::TextMark) {
    if *mark != buf.get_insert() || e.updating_visual.get() {
        return;
    }
    if is_visual(e.mode.get()) {
        update_visual(e);
    }
}

pub fn start_recording_dot(e: &VimEngine, cmd: &VimCmd, extra: Option<&[u8]>) {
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
    if is_insert(e.mode.get()) {
        *e.dot_pending.borrow_mut() = Some(s);
        e.dot_pending_visual.set(false);
    } else {
        *e.shared.dot.borrow_mut() = crate::glib::until_nul(&s).to_vec();
        e.shared.dot_visual.set(false);
    }
    e.shared.dot_count.set(cmd.count);
    e.shared.dot_reg.set(cmd.reg);
}
