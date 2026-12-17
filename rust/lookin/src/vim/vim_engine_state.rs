//! Vim engine: undo grouping, marks, jumps, registers, and the recording
//! of what the text view types in Insert mode (vim_engine.c)

use super::vim_engine::*;
use super::vim_engine_visual::update_visual;
use super::vim_motion::clamp_normal;
use super::vim_keys::{KEY_BS, KEY_DEL};
use super::vim_text::{at_mark, strlen, It};
use crate::glib::{cstr, cstring, until_nul, Gboolean};
use crate::vim_cat;
use gtk4::ffi as gtk;
use gtk4::glib::ffi as glib;
use std::ffi::{c_char, c_int};
use std::ptr::{null, null_mut};

// ---------------------------------------------------------------------------
// Undo grouping, marks, jumps
// ---------------------------------------------------------------------------

/// Close the step being recorded: it becomes the newest undo step
pub unsafe fn undo_close_step(e: E) {
    let Some(st) = (*e).undo_cur.take() else { return };
    if st.ops.is_empty() {
        return;
    }
    if (*e).undo_pos < (*e).undo_steps.len() as c_int {
        (*e).undo_steps.truncate((*e).undo_pos as usize); // drops the redo steps
        if (*e).saved_pos > (*e).undo_pos {
            (*e).saved_pos = -1;
        }
    }
    (*e).undo_steps.push(st);
    if (*e).undo_steps.len() > 1000 {
        (*e).undo_steps.remove(0);
        if (*e).saved_pos >= 0 {
            (*e).saved_pos -= 1;
        }
    }
    (*e).undo_pos = (*e).undo_steps.len() as c_int;
}

pub unsafe fn undo_record(e: E, insert: bool, offset: c_int, text: &[u8], chars: c_int) {
    if (*e).undoing || chars <= 0 {
        return;
    }
    let op = UndoOp { insert, offset, chars, text: until_nul(text).to_vec() };
    (*e).undo_cur.get_or_insert_with(UndoStep::default).ops.push(op);
    // A change made outside a Vim command and outside a user action is its own step
    if !(*e).change_open && !(*e).ext_action {
        undo_close_step(e);
    }
}

pub unsafe fn begin_change(e: E) {
    if (*e).change_open {
        return;
    }
    (*e).change_open = true;
    begin_user_action(e);
}

/// Someone else's user action (an Org command, a mouse paste): one undo step
pub unsafe extern "C" fn on_begin_user_action(_buf: *mut gtk::GtkTextBuffer, data: Gpointer) {
    let e = data as E;
    if !(*e).change_open && !(*e).undoing {
        (*e).ext_action = true;
    }
}

pub unsafe extern "C" fn on_end_user_action(_buf: *mut gtk::GtkTextBuffer, data: Gpointer) {
    let e = data as E;
    if !(*e).ext_action {
        return;
    }
    (*e).ext_action = false;
    if !(*e).change_open {
        undo_close_step(e);
    }
}

pub unsafe fn end_change(e: E) {
    if !(*e).change_open {
        return;
    }
    (*e).change_open = false;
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

pub unsafe fn set_mark(e: E, name: u32, it: &It) {
    let name = mark_slot(name);
    if name >= 128 {
        return;
    }
    let slot = name as usize;
    if (*e).marks[slot].is_null() {
        (*e).marks[slot] = create_mark(e, it);
    } else {
        move_mark(e, (*e).marks[slot], it);
    }
}

pub unsafe fn get_mark(e: E, name: u32) -> Option<It> {
    let name = mark_slot(name);
    if name >= 128 || (*e).marks[name as usize].is_null() {
        return None;
    }
    Some(at_mark((*e).buf, (*e).marks[name as usize]))
}

pub unsafe fn push_jump(e: E) {
    let it = cursor(e);
    set_mark(e, b'\'' as u32, &it);
    // Drop the jumps after the current position, and an equal last entry
    while (*e).jumps.len() as c_int > (*e).jump_pos {
        let m = (*e).jumps.pop().unwrap_or(null_mut());
        delete_mark(e, m);
    }
    let mut i = 0;
    while i < (*e).jumps.len() {
        let j = at_mark((*e).buf, (&(*e).jumps)[i]);
        if j.line() == it.line() {
            let m = (*e).jumps.remove(i);
            delete_mark(e, m);
            break;
        }
        i += 1;
    }
    if (*e).jumps.len() >= 100 {
        let m = (*e).jumps.remove(0);
        delete_mark(e, m);
    }
    let m = create_mark(e, &it);
    (*e).jumps.push(m);
    (*e).jump_pos = (*e).jumps.len() as c_int;
}

pub unsafe fn jump_older(e: E, count: c_int, older: bool) {
    if older && (*e).jump_pos == (*e).jumps.len() as c_int {
        // Remember where we are so Tab can come back
        push_jump(e);
        (*e).jump_pos = (*e).jumps.len() as c_int - 1;
    }
    let target = (*e).jump_pos + if older { -count } else { count };
    if target < 0 || target >= (*e).jumps.len() as c_int {
        // Past the ends: the host's history across files
        let moved = match (*e).host.jump_history {
            Some(f) => f((*e).hd, older as Gboolean) != 0,
            None => false,
        };
        if !moved {
            beep(e);
        }
        return;
    }
    (*e).jump_pos = target;
    let mut it = at_mark((*e).buf, (&(*e).jumps)[target as usize]);
    clamp_normal(&mut it);
    set_cursor(e, &it);
    remember_column(e);
}

// ---------------------------------------------------------------------------
// Registers
// ---------------------------------------------------------------------------

pub unsafe fn reg_store(e: E, name: u32, text: Option<&[u8]>, ty: c_int) {
    if name >= 128 {
        return;
    }
    let r = &mut (&mut (*e).regs)[name as usize];
    r.text = text.map(Z::new);
    r.ty = ty;
}

/// Shift "1.."8 to "2.."9 ("9 dropped, "1 emptied)
pub unsafe fn shift_numbered(e: E) {
    for r in (b'2'..=b'9').rev() {
        let prev = std::mem::take(&mut (&mut (*e).regs)[r as usize - 1]);
        (&mut (*e).regs)[r as usize] = Reg { text: prev.text, ty: prev.ty };
        (&mut (*e).regs)[r as usize - 1].ty = prev.ty;
    }
}

pub unsafe fn reg_set(e: E, mut name: u32, text: &[u8], mut ty: c_int, kind: c_int) {
    if name == b'_' as u32 {
        return;
    }
    let mut text: Vec<u8> = until_nul(text).to_vec();
    let explicit_reg = name != 0 && name != b'"' as u32;
    if name >= b'A' as u32 && name <= b'Z' as u32 {
        let lower = name - b'A' as u32 + b'a' as u32; // ASCII: name is A..Z
        let r = (&(*e).regs)[lower as usize].clone();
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
        text = (&(*e).regs)[lower as usize].text.as_ref().map(|z| z.b().to_vec()).unwrap_or_default();
    } else if explicit_reg {
        reg_store(e, name, Some(&text), ty);
    }
    if explicit_reg && name < 128 && (&(*e).regs)[name as usize].text.is_some() {
        ty = (&(*e).regs)[name as usize].ty;
    }
    reg_store(e, b'"' as u32, Some(&text), ty);
    let text = (&(*e).regs)[b'"' as usize].text.as_ref().map(|z| z.b().to_vec()).unwrap_or_default();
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
    if name == b'+' as u32 || name == b'*' as u32 || (!explicit_reg && (*e).opt.unnamedplus != 0) {
        reg_store(e, b'+' as u32, Some(&text), ty);
        reg_store(e, b'*' as u32, Some(&text), ty);
        (*e).clip_own = Some(text.clone());
        if let Some(f) = (*e).host.clipboard_set {
            let t = cstring(&text);
            f((*e).hd, t.as_ptr());
        }
    }
}

/// The text and type of a register (None: empty or unknown)
pub unsafe fn reg_get(e: E, mut name: u32) -> Option<(Vec<u8>, c_int)> {
    if name == 0 {
        name = b'"' as u32;
    }
    if name >= b'A' as u32 && name <= b'Z' as u32 {
        name = glib::g_unichar_tolower(name);
    }
    if name == b'%' as u32 {
        return host_file_name(e).map(|f| (f, REG_CHAR));
    }
    if name == b'/' as u32 {
        return (*e).last_pat.as_ref().map(|z| (z.b().to_vec(), REG_CHAR));
    }
    if name == b':' as u32 {
        return (*e).last_ex.as_ref().map(|z| (z.b().to_vec(), REG_CHAR));
    }
    if name >= 128 {
        return None;
    }
    let r = &(&(*e).regs)[name as usize];
    r.text.as_ref().map(|z| (z.b().to_vec(), r.ty))
}

/// The register as C sees it (vim_engine_register()): text pointer and type
pub unsafe fn reg_ptr(e: E, mut name: u32) -> (*const c_char, c_int) {
    if name == 0 {
        name = b'"' as u32;
    }
    if name >= b'A' as u32 && name <= b'Z' as u32 {
        name = glib::g_unichar_tolower(name);
    }
    let z = |z: &Option<Z>| z.as_ref().map_or(null(), Z::ptr);
    if name == b'%' as u32 {
        return ((*e).host.file_name.map_or(null(), |f| f((*e).hd)), REG_CHAR);
    }
    if name == b'/' as u32 {
        return (z(&(*e).last_pat), REG_CHAR);
    }
    if name == b':' as u32 {
        return (z(&(*e).last_ex), REG_CHAR);
    }
    if name >= 128 {
        return (null(), REG_CHAR);
    }
    let r = &(&(*e).regs)[name as usize];
    (z(&r.text), r.ty)
}

/// # Safety
/// `e` is an engine; `text` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn vim_engine_clipboard_changed(e: E, text: *const c_char) {
    let Some(text) = cstr(text) else { return };
    if (*e).clip_own.as_deref() == Some(text) {
        return;
    }
    let ty = if text.ends_with(b"\n") { REG_LINE } else { REG_CHAR };
    reg_store(e, b'+' as u32, Some(text), ty);
    reg_store(e, b'*' as u32, Some(text), ty);
    if (*e).opt.unnamedplus != 0 {
        reg_store(e, b'"' as u32, Some(text), ty);
    }
    (*e).clip_own = Some(text.to_vec());
}

/// # Safety
/// `e` is an engine; `linewise` NULL or valid.
#[no_mangle]
pub unsafe extern "C" fn vim_engine_register(e: E, name: u32, linewise: *mut Gboolean) -> *const c_char {
    let (p, ty) = reg_ptr(e, name);
    if !linewise.is_null() {
        *linewise = (!p.is_null() && ty == REG_LINE) as Gboolean;
    }
    p
}

// ---------------------------------------------------------------------------
// Recording what the text view types in Insert mode
// ---------------------------------------------------------------------------

pub unsafe fn record_insert_keys(e: E, keys: &[u8]) {
    let keys = until_nul(keys);
    if !(*e).ins_repeating {
        (*e).ins_keys.extend_from_slice(keys);
    }
    if (*e).rec_reg != 0 && (*e).replaying == 0 {
        (*e).rec.extend_from_slice(keys);
    }
}

pub unsafe fn record_insert_key(e: E, k: u32) {
    record_insert_keys(e, &utf8(k));
}

pub unsafe extern "C" fn on_insert_text(
    _buf: *mut gtk::GtkTextBuffer,
    location: *mut gtk::GtkTextIter,
    text: *mut c_char,
    len: c_int,
    data: Gpointer,
) {
    let e = data as E;
    (*e).buffer_dirty = true;
    let raw = if text.is_null() || len <= 0 { &[][..] } else { std::slice::from_raw_parts(text as *const u8, len as usize) };
    let t = until_nul(raw).to_vec();
    let loc = It::of(location);
    undo_record(e, true, loc.off(), &t, strlen(&t) as c_int);
    let cur = cursor(e);
    if (*e).self_edit > 0 || (*e).replaying > 0 || !is_insert((*e).mode) || !cur.same(&loc) {
        return;
    }
    record_insert_keys(e, &t);
}

pub unsafe extern "C" fn on_delete_range(
    _buf: *mut gtk::GtkTextBuffer,
    start: *mut gtk::GtkTextIter,
    end: *mut gtk::GtkTextIter,
    data: Gpointer,
) {
    let e = data as E;
    (*e).buffer_dirty = true;
    let (s, t) = (It::of(start), It::of(end));
    if !(*e).undoing {
        let text = s.slice(&t);
        undo_record(e, false, s.off(), &text, t.off() - s.off());
    }
    if (*e).self_edit > 0 || (*e).replaying > 0 || !is_insert((*e).mode) {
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

pub unsafe extern "C" fn on_modified_changed(buf: *mut gtk::GtkTextBuffer, data: Gpointer) {
    let e = data as E;
    if gtk::gtk_text_buffer_get_modified(buf) == 0 && !(*e).undoing {
        undo_close_step(e);
        (*e).saved_pos = (*e).undo_pos;
    }
}

pub unsafe extern "C" fn on_mark_set(buf: *mut gtk::GtkTextBuffer, _location: *mut gtk::GtkTextIter, mark: *mut gtk::GtkTextMark, data: Gpointer) {
    let e = data as E;
    if mark != gtk::gtk_text_buffer_get_insert(buf) || (*e).updating_visual {
        return;
    }
    if is_visual((*e).mode) {
        update_visual(e);
    }
}

