//! Bounded back / forward history stack for workspace layouts, and the
//! layout comparison (workspace/layout_history_stack.rs)

use crate::glib::{cstr, Gboolean, GDestroyNotify};
use crate::workspace::layout_store::{term_layout_free, term_layout_parse, SavedLayout, TermLayoutNode};
use crate::workspace::tab_tree::{tab_tree_parse, TabTreeNode};
use std::ffi::{c_char, c_uint, c_void};
use std::ptr::null_mut;

const FRAC_EPS: f64 = 0.005;

/// LayoutHistoryStack (opaque to C)
pub struct LayoutHistoryStack {
    entries: Vec<*mut c_void>,
    free_fn: Option<GDestroyNotify>,
    limit: usize,
    /// Index of the current entry when there are entries
    pos: usize,
}

impl LayoutHistoryStack {
    fn drop_entry(&self, e: *mut c_void) {
        if let Some(f) = self.free_fn {
            // SAFETY: an entry the stack owns, freed by the caller's function
            unsafe { f(e) }
        }
    }

    fn truncate(&mut self, len: usize) {
        while self.entries.len() > len {
            let e = self.entries.remove(len);
            self.drop_entry(e);
        }
    }
}

impl Drop for LayoutHistoryStack {
    fn drop(&mut self) {
        self.truncate(0);
    }
}

pub extern "C" fn layout_history_stack_new(limit: c_uint, free_fn: Option<GDestroyNotify>) -> *mut LayoutHistoryStack {
    Box::into_raw(Box::new(LayoutHistoryStack { entries: Vec::new(), free_fn, limit: limit.max(2) as usize, pos: 0 }))
}

/// # Safety
/// `stack` is NULL or from layout_history_stack_new().
pub unsafe extern "C" fn layout_history_stack_free(stack: *mut LayoutHistoryStack) {
    if !stack.is_null() {
        drop(Box::from_raw(stack));
    }
}

/// # Safety
/// `stack` is NULL or a LayoutHistoryStack.
pub unsafe extern "C" fn layout_history_stack_clear(stack: *mut LayoutHistoryStack) {
    if let Some(s) = stack.as_mut() {
        s.truncate(0);
        s.pos = 0;
    }
}

/// # Safety
/// `stack` is NULL or a LayoutHistoryStack; it takes `entry`.
pub unsafe extern "C" fn layout_history_stack_push(stack: *mut LayoutHistoryStack, entry: *mut c_void) {
    let Some(s) = stack.as_mut() else { return };
    if entry.is_null() {
        return;
    }
    if !s.entries.is_empty() && s.pos + 1 < s.entries.len() {
        s.truncate(s.pos + 1);
    }
    s.entries.push(entry);
    if s.entries.len() > s.limit {
        let e = s.entries.remove(0);
        s.drop_entry(e);
    }
    s.pos = s.entries.len() - 1;
}

fn can_back(s: &LayoutHistoryStack) -> bool {
    !s.entries.is_empty() && s.pos > 0
}

fn can_forward(s: &LayoutHistoryStack) -> bool {
    !s.entries.is_empty() && s.pos + 1 < s.entries.len()
}

/// # Safety
/// `stack` is NULL or a LayoutHistoryStack.
pub unsafe extern "C" fn layout_history_stack_can_back(stack: *const LayoutHistoryStack) -> Gboolean {
    stack.as_ref().is_some_and(can_back) as Gboolean
}

/// # Safety
/// `stack` is NULL or a LayoutHistoryStack.
pub unsafe extern "C" fn layout_history_stack_can_forward(stack: *const LayoutHistoryStack) -> Gboolean {
    stack.as_ref().is_some_and(can_forward) as Gboolean
}

/// # Safety
/// `stack` is NULL or a LayoutHistoryStack.
pub unsafe extern "C" fn layout_history_stack_current(stack: *const LayoutHistoryStack) -> *mut c_void {
    match stack.as_ref() {
        Some(s) if !s.entries.is_empty() => s.entries[s.pos],
        _ => null_mut(),
    }
}

/// # Safety
/// `stack` is NULL or a LayoutHistoryStack.
pub unsafe extern "C" fn layout_history_stack_back(stack: *mut LayoutHistoryStack) -> *mut c_void {
    match stack.as_mut() {
        Some(s) if can_back(s) => {
            s.pos -= 1;
            s.entries[s.pos]
        }
        _ => null_mut(),
    }
}

/// # Safety
/// `stack` is NULL or a LayoutHistoryStack.
pub unsafe extern "C" fn layout_history_stack_forward(stack: *mut LayoutHistoryStack) -> *mut c_void {
    match stack.as_mut() {
        Some(s) if can_forward(s) => {
            s.pos += 1;
            s.entries[s.pos]
        }
        _ => null_mut(),
    }
}

/// # Safety
/// `stack` is NULL or a LayoutHistoryStack.
pub unsafe extern "C" fn layout_history_stack_length(stack: *const LayoutHistoryStack) -> c_uint {
    stack.as_ref().map_or(0, |s| s.entries.len() as c_uint)
}

/// # Safety
/// `stack` is NULL or a LayoutHistoryStack.
pub unsafe extern "C" fn layout_history_stack_position(stack: *const LayoutHistoryStack) -> c_uint {
    match stack.as_ref() {
        Some(s) if !s.entries.is_empty() => s.pos as c_uint,
        _ => 0,
    }
}

fn same_frac(a: f64, b: f64) -> bool {
    (a - b).abs() < FRAC_EPS
}

/// Same terminal pane splits and proportions (tab count inside a leaf ignored)
unsafe fn same_term_tree(a: *const TermLayoutNode, b: *const TermLayoutNode) -> bool {
    if a == b {
        return true;
    }
    let (Some(a), Some(b)) = (a.as_ref(), b.as_ref()) else { return false };
    if a.is_terminal != b.is_terminal {
        return false;
    }
    if a.is_terminal != 0 {
        return true;
    }
    a.vertical == b.vertical && same_frac(a.frac, b.frac) && same_term_tree(a.first, b.first) && same_term_tree(a.second, b.second)
}

/// Same editor pane splits and proportions (contents inside a leaf compared by snapshot)
fn same_tab_tree(a: Option<&TabTreeNode>, b: Option<&TabTreeNode>) -> bool {
    let (a, b) = match (a, b) {
        (None, None) => return true,
        (Some(a), Some(b)) => (a, b),
        _ => return false,
    };
    if a.is_notebook != b.is_notebook {
        return false;
    }
    if a.is_notebook {
        return true;
    }
    a.vertical == b.vertical
        && same_frac(a.frac, b.frac)
        && same_tab_tree(a.first.as_deref(), b.first.as_deref())
        && same_tab_tree(a.second.as_deref(), b.second.as_deref())
}

/// same_text() of editor splits
unsafe fn same_tab_text(a: *const c_char, b: *const c_char) -> bool {
    let (ca, cb) = (cstr(a).unwrap_or_default(), cstr(b).unwrap_or_default());
    if ca.is_empty() || cb.is_empty() {
        return ca.is_empty() == cb.is_empty();
    }
    match (tab_tree_parse(ca), tab_tree_parse(cb)) {
        (Some(ta), Some(tb)) => same_tab_tree(Some(&ta), Some(&tb)),
        _ => ca == cb,
    }
}

/// Both empty, or both parsed to the same tree (or equal when one does not
/// parse)
unsafe fn same_text<N>(a: *const c_char, b: *const c_char, parse: unsafe extern "C" fn(*const c_char) -> *mut N, free: unsafe extern "C" fn(*mut N), same: unsafe fn(*const N, *const N) -> bool) -> bool {
    let (ca, cb) = (cstr(a).unwrap_or_default(), cstr(b).unwrap_or_default());
    if ca.is_empty() || cb.is_empty() {
        return ca.is_empty() == cb.is_empty();
    }
    let (ta, tb) = (parse(a), parse(b));
    let result = if !ta.is_null() && !tb.is_null() { same(ta, tb) } else { ca == cb };
    free(ta);
    free(tb);
    result
}

/// # Safety
/// `a` and `b` are NULL or SavedLayouts.
pub unsafe extern "C" fn layout_history_same_panels(a: *const SavedLayout, b: *const SavedLayout) -> Gboolean {
    if a == b {
        return 1;
    }
    let (Some(a), Some(b)) = (a.as_ref(), b.as_ref()) else { return 0 };
    let same = || -> bool {
        if a.files_vis != b.files_vis || a.preview_vis != b.preview_vis || a.term_vis != b.term_vis || a.editor_dedicated != b.editor_dedicated || a.stacked != b.stacked {
            return false;
        }
        let center_vis = a.preview_vis != 0 || a.editor_dedicated != 0;
        if a.files_vis != 0 && (center_vis || a.term_vis != 0) && !same_frac(a.main_frac, b.main_frac) {
            return false;
        }
        if center_vis && a.term_vis != 0 && !same_frac(a.right_frac, b.right_frac) {
            return false;
        }
        if a.preview_vis != 0 && a.editor_dedicated != 0 && (a.editor_left != b.editor_left || !same_frac(a.editor_frac, b.editor_frac)) {
            return false;
        }
        if a.term_vis != 0 && !same_text(a.terminals, b.terminals, term_layout_parse, term_layout_free, same_term_tree) {
            return false;
        }
        if a.editor_dedicated != 0 && !same_tab_text(a.editor_splits, b.editor_splits) {
            return false;
        }
        if a.tagbars != b.tagbars {
            return false;
        }
        if a.tagbars != 0 {
            if a.preview_tagbar != b.preview_tagbar || a.tagbar_width != b.tagbar_width {
                return false;
            }
            if (a.editor_tagbar_as_is == 0 || b.editor_tagbar_as_is == 0) && a.editor_tagbar != b.editor_tagbar {
                return false;
            }
        }
        true
    };
    // SAFETY: the closure reads the layouts and parses their texts
    same() as Gboolean
}
