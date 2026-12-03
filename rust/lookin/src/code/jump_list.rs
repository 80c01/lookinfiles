//! Back / forward history of code navigation jumps (src/code/jump_list.h)

use crate::glib::{cstr, g_free, strdup};
use std::ffi::{c_char, c_int};

/// JumpLocation: its path is a GLib string, freed with the location
#[repr(C)]
pub struct JumpLocation {
    pub path: *mut c_char,
    pub line: c_int,
    pub column: c_int,
}

impl JumpLocation {
    fn path(&self) -> &[u8] {
        // SAFETY: path is a C string made by strdup()
        unsafe { cstr(self.path).unwrap_or_default() }
    }
}

impl Drop for JumpLocation {
    fn drop(&mut self) {
        // SAFETY: path was allocated by g_malloc
        unsafe { g_free(self.path.cast()) }
    }
}

pub struct JumpList {
    items: Vec<JumpLocation>,
    pos: usize, // index of the location shown, items.len() when not walking
    max: usize,
}

impl JumpList {
    fn same_place(loc: &JumpLocation, path: &[u8], line: c_int) -> bool {
        loc.line == line && loc.path() == path
    }

    fn append(&mut self, path: &[u8], line: c_int, column: c_int) {
        if self.items.last().is_some_and(|l| Self::same_place(l, path, line)) {
            self.items.pop();
        }
        self.items.push(JumpLocation { path: strdup(path), line, column });
        while self.items.len() > self.max {
            self.items.remove(0);
            self.pos = self.pos.saturating_sub(1);
        }
    }

    fn push(&mut self, path: &[u8], line: c_int, column: c_int) {
        self.items.truncate(self.pos);
        self.append(path, line, column);
        self.pos = self.items.len();
    }

    /// Leaving the live position: remember it for forward. Returns how many
    /// of the oldest locations were dropped to make room.
    fn leave_live(&mut self, path: Option<&[u8]>, line: c_int, column: c_int) -> usize {
        let mut dropped = 0;
        if self.pos >= self.items.len() {
            if let Some(path) = path {
                if !Self::same_place(&self.items[self.items.len() - 1], path, line) {
                    let before = self.items.len();
                    self.append(path, line, column);
                    dropped = before + 1 - self.items.len();
                }
            }
            self.pos = self.items.len() - 1;
        }
        dropped
    }
}

#[no_mangle]
pub extern "C" fn jump_list_new(max: u32) -> *mut JumpList {
    let max = if max > 1 { max as usize } else { 2 };
    Box::into_raw(Box::new(JumpList { items: Vec::new(), pos: 0, max }))
}

/// # Safety
/// `list` is NULL or from jump_list_new().
#[no_mangle]
pub unsafe extern "C" fn jump_list_free(list: *mut JumpList) {
    if !list.is_null() {
        drop(Box::from_raw(list));
    }
}

/// # Safety
/// `list` is NULL or from jump_list_new(); `path` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn jump_list_push(list: *mut JumpList, path: *const c_char, line: c_int, column: c_int) {
    if let (Some(list), Some(path)) = (list.as_mut(), cstr(path)) {
        list.push(path, line, column);
    }
}

/// # Safety
/// As jump_list_push().
#[no_mangle]
pub unsafe extern "C" fn jump_list_back(list: *mut JumpList, path: *const c_char, line: c_int, column: c_int) -> *const JumpLocation {
    let Some(list) = list.as_mut() else { return std::ptr::null() };
    if list.items.is_empty() {
        return std::ptr::null();
    }
    list.leave_live(cstr(path), line, column);
    if list.pos == 0 {
        return std::ptr::null();
    }
    list.pos -= 1;
    &list.items[list.pos]
}

/// # Safety
/// `list` is NULL or from jump_list_new().
#[no_mangle]
pub unsafe extern "C" fn jump_list_forward(list: *mut JumpList) -> *const JumpLocation {
    let Some(list) = list.as_mut() else { return std::ptr::null() };
    if list.pos + 1 >= list.items.len() {
        return std::ptr::null();
    }
    list.pos += 1;
    &list.items[list.pos]
}

/// # Safety
/// As jump_list_push().
#[no_mangle]
pub unsafe extern "C" fn jump_list_go_to(list: *mut JumpList, index: u32, path: *const c_char, line: c_int, column: c_int) -> *const JumpLocation {
    let Some(list) = list.as_mut() else { return std::ptr::null() };
    let index = index as usize;
    if index >= list.items.len() {
        return std::ptr::null();
    }
    let dropped = list.leave_live(cstr(path), line, column);
    if index < dropped || index - dropped == list.pos {
        return std::ptr::null();
    }
    list.pos = index - dropped;
    &list.items[list.pos]
}

/// # Safety
/// `list` is NULL or from jump_list_new().
#[no_mangle]
pub unsafe extern "C" fn jump_list_nth(list: *mut JumpList, index: u32) -> *const JumpLocation {
    match list.as_ref().and_then(|l| l.items.get(index as usize)) {
        Some(loc) => loc,
        None => std::ptr::null(),
    }
}

/// # Safety
/// `list` is NULL or from jump_list_new().
#[no_mangle]
pub unsafe extern "C" fn jump_list_length(list: *mut JumpList) -> u32 {
    list.as_ref().map_or(0, |l| l.items.len() as u32)
}

/// # Safety
/// `list` is NULL or from jump_list_new().
#[no_mangle]
pub unsafe extern "C" fn jump_list_position(list: *mut JumpList) -> u32 {
    list.as_ref().map_or(0, |l| l.pos as u32)
}

/// # Safety
/// As jump_list_push().
#[no_mangle]
pub unsafe extern "C" fn jump_list_forget_file(list: *mut JumpList, path: *const c_char) {
    let (Some(list), Some(path)) = (list.as_mut(), cstr(path)) else { return };
    for i in (0..list.items.len()).rev() {
        if list.items[i].path() == path {
            list.items.remove(i);
            if list.pos > i {
                list.pos -= 1;
            }
        }
    }
    list.pos = list.pos.min(list.items.len());
}
