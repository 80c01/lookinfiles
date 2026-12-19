//! Vim engine: undo grouping, marks, jumps, registers, and the recording
//! of what the text view types in Insert mode (vim_engine.c)

use super::vim_engine::*;
use gtk4::prelude::*;
use super::vim_text::unichar_tolower;
use super::vim_engine_visual::update_visual;
use super::vim_motion::clamp_normal;
use super::vim_keys::{KEY_BS, KEY_DEL};
use super::vim_text::{strlen, It};
use crate::glib::{cstr, cstring, until_nul, Gboolean};
use crate::vim_cat;
use std::ffi::{c_char, c_int};
use std::ptr::null;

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
    e.undo_steps.borrow_mut().push(st);
    if e.undo_steps.borrow().len() > 1000 {
        e.undo_steps.borrow_mut().remove(0);
        if e.saved_pos.get() >= 0 {
            e.saved_pos.set(e.saved_pos.get() - 1);
        }
    }
    e.undo_pos.set(e.undo_steps.borrow().len() as c_int);
}

pub fn undo_record(e: &VimEngine, insert: bool, offset: c_int, text: &[u8], chars: c_int) {
    if e.undoing.get() || chars <= 0 {
        return;
    }
    let op = UndoOp { insert, offset, chars, text: until_nul(text).to_vec() };
    e.undo_cur.borrow_mut().get_or_insert_with(UndoStep::default).ops.push(op);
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
        return name; // file marks: kept per buffer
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
    let m = e.marks.borrow()[name as usize].clone();
    m.map(|m| mark_iter(e, &m))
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
        let moved = match e.host.get().jump_history {
            // SAFETY: the host's callback with its data
            Some(f) => (unsafe { f(e.hd.get(), older as Gboolean) }) != 0,
            None => false,
        };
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

pub fn reg_store(e: &VimEngine, name: u32, text: Option<&[u8]>, ty: c_int) {
    if name >= 128 {
        return;
    }
    e.regs.borrow_mut()[name as usize] = Reg { text: text.map(Z::new), ty };
}

/// Shift "1.."8 to "2.."9 ("9 dropped, "1 emptied)
pub fn shift_numbered(e: &VimEngine) {
    for r in (b'2'..=b'9').rev() {
        let mut regs = e.regs.borrow_mut();
        let prev = std::mem::take(&mut regs[r as usize - 1]);
        regs[r as usize] = Reg { text: prev.text, ty: prev.ty };
        regs[r as usize - 1].ty = prev.ty;
    }
}

pub fn reg_set(e: &VimEngine, mut name: u32, text: &[u8], mut ty: c_int, kind: c_int) {
    if name == b'_' as u32 {
        return;
    }
    let mut text: Vec<u8> = until_nul(text).to_vec();
    let explicit_reg = name != 0 && name != b'"' as u32;
    if name >= b'A' as u32 && name <= b'Z' as u32 {
        let lower = name - b'A' as u32 + b'a' as u32; // ASCII: name is A..Z
        let r = e.regs.borrow()[lower as usize].clone();
        if let Some(rt) = &r.text {
            let joined;
            if ty == REG_LINE && r.ty != REG_LINE {
                joined = vim_cat!(rt.b(), b"\n", text);
            } else if r.ty == REG_LINE && ty != REG_LINE {
                joined = vim_cat!(rt.b(), text, b"\n");
                ty = REG_LINE;
            } else {
                joined = vim_cat!(rt.b(), text);
            }
            if r.ty == REG_LINE {
                ty = REG_LINE;
            }
            reg_store(e, lower, Some(&joined), ty);
        } else {
            reg_store(e, lower, Some(&text), ty);
        }
        name = lower;
        text = e.regs.borrow()[lower as usize].text.as_ref().map(|z| z.b().to_vec()).unwrap_or_default();
    } else if explicit_reg {
        reg_store(e, name, Some(&text), ty);
    }
    if explicit_reg && name < 128 && e.regs.borrow()[name as usize].text.is_some() {
        ty = e.regs.borrow()[name as usize].ty;
    }
    reg_store(e, b'"' as u32, Some(&text), ty);
    let text = e.regs.borrow()[b'"' as usize].text.as_ref().map(|z| z.b().to_vec()).unwrap_or_default();
    if !explicit_reg {
        if kind == REG_YANK {
            reg_store(e, b'0' as u32, Some(&text), ty);
        } else if ty == REG_LINE || text.contains(&b'\n') {
            shift_numbered(e);
            reg_store(e, b'1' as u32, Some(&text), ty);
        } else {
            reg_store(e, b'-' as u32, Some(&text), ty);
        }
    }
    if name == b'+' as u32 || name == b'*' as u32 || (!explicit_reg && e.opt.get().unnamedplus != 0) {
        reg_store(e, b'+' as u32, Some(&text), ty);
        reg_store(e, b'*' as u32, Some(&text), ty);
        *e.clip_own.borrow_mut() = Some(text.clone());
        if let Some(f) = e.host.get().clipboard_set {
            let t = cstring(&text);
            // SAFETY: the host's callback with its data and a C string
            unsafe { f(e.hd.get(), t.as_ptr()) };
        }
    }
}

/// The text and type of a register (None: empty or unknown)
pub fn reg_get(e: &VimEngine, mut name: u32) -> Option<(Vec<u8>, c_int)> {
    if name == 0 {
        name = b'"' as u32;
    }
    if name >= b'A' as u32 && name <= b'Z' as u32 {
        name = unichar_tolower(name);
    }
    if name == b'%' as u32 {
        return host_file_name(e).map(|f| (f, REG_CHAR));
    }
    if name == b'/' as u32 {
        return e.last_pat.borrow().as_ref().map(|z| (z.b().to_vec(), REG_CHAR));
    }
    if name == b':' as u32 {
        return e.last_ex.borrow().as_ref().map(|z| (z.b().to_vec(), REG_CHAR));
    }
    if name >= 128 {
        return None;
    }
    let r = &e.regs.borrow()[name as usize];
    r.text.as_ref().map(|z| (z.b().to_vec(), r.ty))
}

/// The register as C sees it (vim_engine_register()): text pointer and type
pub fn reg_ptr(e: &VimEngine, mut name: u32) -> (*const c_char, c_int) {
    if name == 0 {
        name = b'"' as u32;
    }
    if name >= b'A' as u32 && name <= b'Z' as u32 {
        name = unichar_tolower(name);
    }
    let z = |z: &Option<Z>| z.as_ref().map_or(null(), Z::ptr);
    if name == b'%' as u32 {
        // SAFETY: the host's callback with its data
        return (e.host.get().file_name.map_or(null(), |f| unsafe { f(e.hd.get()) }), REG_CHAR);
    }
    if name == b'/' as u32 {
        return (z(&e.last_pat.borrow()), REG_CHAR);
    }
    if name == b':' as u32 {
        return (z(&e.last_ex.borrow()), REG_CHAR);
    }
    if name >= 128 {
        return (null(), REG_CHAR);
    }
    let r = &e.regs.borrow()[name as usize];
    (z(&r.text), r.ty)
}

/// # Safety
/// `e` is an engine; `text` NULL or a C string.
pub unsafe extern "C" fn vim_engine_clipboard_changed(e: E, text: *const c_char) {
    // SAFETY: e is a live engine; text NULL or a C string (caller's contract)
    if let Some(text) = unsafe { cstr(text) } {
        clipboard_changed(unsafe { &*e }, text);
    }
}

/// The system clipboard now holds text ("+ and "* follow it)
pub fn clipboard_changed(e: &VimEngine, text: &[u8]) {
    let text = until_nul(text);
    if e.clip_own.borrow().as_deref() == Some(text) {
        return;
    }
    let ty = if text.ends_with(b"\n") { REG_LINE } else { REG_CHAR };
    reg_store(e, b'+' as u32, Some(text), ty);
    reg_store(e, b'*' as u32, Some(text), ty);
    if e.opt.get().unnamedplus != 0 {
        reg_store(e, b'"' as u32, Some(text), ty);
    }
    *e.clip_own.borrow_mut() = Some(text.to_vec());
}

/// # Safety
/// `e` is an engine; `linewise` NULL or valid.
pub unsafe extern "C" fn vim_engine_register(e: E, name: u32, linewise: *mut Gboolean) -> *const c_char {
    // SAFETY: e is a live engine (caller's contract)
    let e = unsafe { &*e };
    let (p, ty) = reg_ptr(e, name);
    if !linewise.is_null() {
        *linewise = (!p.is_null() && ty == REG_LINE) as Gboolean;
    }
    p
}

// ---------------------------------------------------------------------------
// Recording what the text view types in Insert mode
// ---------------------------------------------------------------------------

pub fn record_insert_keys(e: &VimEngine, keys: &[u8]) {
    let keys = until_nul(keys);
    if !e.ins_repeating.get() {
        e.ins_keys.borrow_mut().extend_from_slice(keys);
    }
    if e.rec_reg.get() != 0 && e.replaying.get() == 0 {
        e.rec.borrow_mut().extend_from_slice(keys);
    }
}

pub fn record_insert_key(e: &VimEngine, k: u32) {
    record_insert_keys(e, &utf8(k));
}

pub fn on_insert_text(e: &VimEngine, loc: &It, text: &[u8]) {
    e.buffer_dirty.set(true);
    let t = until_nul(text).to_vec();
    let loc = *loc;
    undo_record(e, true, loc.off(), &t, strlen(&t) as c_int);
    let cur = cursor(e);
    if e.self_edit.get() > 0 || e.replaying.get() > 0 || !is_insert(e.mode.get()) || !cur.same(&loc) {
        return;
    }
    record_insert_keys(e, &t);
}

pub fn on_delete_range(e: &VimEngine, s: &It, t: &It) {
    e.buffer_dirty.set(true);
    let (s, t) = (*s, *t);
    if !e.undoing.get() {
        let text = s.slice(&t);
        undo_record(e, false, s.off(), &text, t.off() - s.off());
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
        record_insert_key(e, k);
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

