//! Undo / redo history of a Canvas note (src/canvas/canvas_history.h)

use crate::glib::{cstr, strdup, Gboolean};
use std::collections::VecDeque;
use std::ffi::c_char;

pub struct CanvasHistory {
    undo: VecDeque<Vec<u8>>, // the most recent first
    redo: VecDeque<Vec<u8>>,
    limit: usize,
}

impl CanvasHistory {
    fn push_limited(limit: usize, q: &mut VecDeque<Vec<u8>>, state: Vec<u8>) {
        q.push_front(state);
        q.truncate(limit);
    }

    pub fn push(&mut self, state: &[u8]) {
        self.redo.clear();
        if self.undo.front().map(Vec::as_slice) == Some(state) {
            return;
        }
        Self::push_limited(self.limit, &mut self.undo, state.to_vec());
    }

    /// The state to restore, current becoming a step of the other side
    pub fn step(&mut self, undo: bool, current: &[u8]) -> Option<Vec<u8>> {
        let limit = self.limit;
        let (from, to) = if undo { (&mut self.undo, &mut self.redo) } else { (&mut self.redo, &mut self.undo) };
        if from.is_empty() {
            return None;
        }
        Self::push_limited(limit, to, current.to_vec());
        from.pop_front()
    }
}

#[no_mangle]
pub extern "C" fn canvas_history_new(limit: u32) -> *mut CanvasHistory {
    Box::into_raw(Box::new(CanvasHistory { undo: VecDeque::new(), redo: VecDeque::new(), limit: limit.max(1) as usize }))
}

/// # Safety
/// `h` is NULL or from canvas_history_new().
#[no_mangle]
pub unsafe extern "C" fn canvas_history_free(h: *mut CanvasHistory) {
    if !h.is_null() {
        drop(Box::from_raw(h));
    }
}

/// # Safety
/// `h` is from canvas_history_new().
#[no_mangle]
pub unsafe extern "C" fn canvas_history_clear(h: *mut CanvasHistory) {
    (*h).undo.clear();
    (*h).redo.clear();
}

/// # Safety
/// `h` is from canvas_history_new().
#[no_mangle]
pub unsafe extern "C" fn canvas_history_clear_redo(h: *mut CanvasHistory) {
    (*h).redo.clear();
}

/// # Safety
/// `h` is from canvas_history_new(); `state` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn canvas_history_push(h: *mut CanvasHistory, state: *const c_char) {
    if let Some(state) = cstr(state) {
        (*h).push(state);
    }
}

/// # Safety
/// `h` is from canvas_history_new().
#[no_mangle]
pub unsafe extern "C" fn canvas_history_can_undo(h: *const CanvasHistory) -> Gboolean {
    !(*h).undo.is_empty() as Gboolean
}

/// # Safety
/// `h` is from canvas_history_new().
#[no_mangle]
pub unsafe extern "C" fn canvas_history_can_redo(h: *const CanvasHistory) -> Gboolean {
    !(*h).redo.is_empty() as Gboolean
}

unsafe fn step(h: *mut CanvasHistory, undo: bool, current: *const c_char) -> *mut c_char {
    match cstr(current).and_then(|c| (*h).step(undo, c)) {
        Some(s) => strdup(&s),
        None => std::ptr::null_mut(),
    }
}

/// # Safety
/// `h` is from canvas_history_new(); `current` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn canvas_history_undo(h: *mut CanvasHistory, current: *const c_char) -> *mut c_char {
    step(h, true, current)
}

/// # Safety
/// As canvas_history_undo().
#[no_mangle]
pub unsafe extern "C" fn canvas_history_redo(h: *mut CanvasHistory, current: *const c_char) -> *mut c_char {
    step(h, false, current)
}
