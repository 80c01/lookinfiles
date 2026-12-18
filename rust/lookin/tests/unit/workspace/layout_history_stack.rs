//! layout_history_stack: the back / forward stack of layouts, and when two
//! layouts count as the same panels.

use crate::support::saved_layout::{fields, set_str};
use crate::support::{borrowed, Suite};
use glib::ffi::{g_free, g_strdup};
use lookin::workspace::layout_history_stack::*;
use lookin::workspace::layout_store::{layout_store_builtin_default, saved_layout_copy, saved_layout_free};
use std::ffi::{c_char, c_void, CStr};
use std::ptr::null_mut;

pub const SUITE: Suite = Suite {
    name: "layout_history_stack",
    display: false,
    cases: &[
        ("empty_and_single", empty_and_single),
        ("back_forward_and_branch", back_forward_and_branch),
        ("limit_and_clear", limit_and_clear),
        ("same_panels", same_panels),
    ],
    ..Suite::BASE
};

unsafe extern "C" fn free_entry(p: *mut c_void) {
    // SAFETY: an entry of push(), g_malloc'd
    unsafe { g_free(p) };
}

fn new(limit: u32) -> *mut LayoutHistoryStack {
    layout_history_stack_new(limit, Some(free_entry))
}

fn push(s: *mut LayoutHistoryStack, text: &CStr) {
    // SAFETY: a stack; the copy is handed over
    unsafe { layout_history_stack_push(s, g_strdup(text.as_ptr()).cast()) };
}

fn text(p: *mut c_void) -> Option<&'static str> {
    // SAFETY: NULL or an entry living in its stack while the case checks it
    unsafe { borrowed(p as *const c_char) }
}

fn current(s: *mut LayoutHistoryStack) -> Option<&'static str> {
    // SAFETY: a stack
    text(unsafe { layout_history_stack_current(s) })
}

fn back(s: *mut LayoutHistoryStack) -> Option<&'static str> {
    // SAFETY: a stack
    text(unsafe { layout_history_stack_back(s) })
}

fn forward(s: *mut LayoutHistoryStack) -> Option<&'static str> {
    // SAFETY: a stack
    text(unsafe { layout_history_stack_forward(s) })
}

fn can_back(s: *mut LayoutHistoryStack) -> bool {
    // SAFETY: a stack
    unsafe { layout_history_stack_can_back(s) != 0 }
}

fn can_forward(s: *mut LayoutHistoryStack) -> bool {
    // SAFETY: a stack
    unsafe { layout_history_stack_can_forward(s) != 0 }
}

fn length(s: *mut LayoutHistoryStack) -> u32 {
    // SAFETY: a stack
    unsafe { layout_history_stack_length(s) }
}

fn free(s: *mut LayoutHistoryStack) {
    // SAFETY: a stack of new(), or NULL
    unsafe { layout_history_stack_free(s) };
}

fn empty_and_single() {
    let s = new(10);
    assert!(!can_back(s));
    assert!(!can_forward(s));
    assert_eq!(current(s), None);
    assert_eq!(back(s), None);
    assert_eq!(forward(s), None);
    assert_eq!(length(s), 0);
    push(s, c"a");
    assert!(!can_back(s));
    assert!(!can_forward(s));
    assert_eq!(current(s), Some("a"));
    assert_eq!(length(s), 1);
    // SAFETY: a stack
    assert_eq!(unsafe { layout_history_stack_position(s) }, 0);
    free(s);
}

fn back_forward_and_branch() {
    let s = new(10);
    push(s, c"a");
    push(s, c"b");
    push(s, c"c");
    assert!(can_back(s));
    assert!(!can_forward(s));
    assert_eq!(current(s), Some("c"));
    assert_eq!(back(s), Some("b"));
    assert!(can_back(s));
    assert!(can_forward(s));
    assert_eq!(back(s), Some("a"));
    assert!(!can_back(s));
    assert!(can_forward(s));
    assert_eq!(back(s), None);
    assert_eq!(forward(s), Some("b"));
    // New change after stepping back drops the forward branch ("c")
    push(s, c"d");
    assert!(!can_forward(s));
    assert_eq!(length(s), 3);
    assert_eq!(current(s), Some("d"));
    assert_eq!(back(s), Some("b"));
    assert_eq!(back(s), Some("a"));
    assert_eq!(forward(s), Some("b"));
    assert_eq!(forward(s), Some("d"));
    assert_eq!(forward(s), None);
    free(s);
}

fn limit_and_clear() {
    let s = new(3);
    push(s, c"1");
    push(s, c"2");
    push(s, c"3");
    push(s, c"4");
    assert_eq!(length(s), 3);
    assert_eq!(current(s), Some("4"));
    assert_eq!(back(s), Some("3"));
    assert_eq!(back(s), Some("2"));
    assert_eq!(back(s), None);
    // SAFETY: a stack
    unsafe { layout_history_stack_clear(s) };
    assert_eq!(length(s), 0);
    assert!(!can_back(s));
    assert!(!can_forward(s));
    free(s);
    free(null_mut());
}

fn same_panels() {
    // SAFETY: two layouts of the case, freed at the end; their fields set
    // through the mirror of layout_store.rs
    unsafe {
        let a = layout_store_builtin_default();
        let b = saved_layout_copy(a);
        let same = |a, b| layout_history_same_panels(a, b) != 0;
        assert!(same(a, b));
        assert!(!same(a, std::ptr::null()));
        let (fa, fb) = (fields(a), fields(b));
        // Tiny allocation jitter on a visible divider is ignored
        fb.main_frac = fa.main_frac + 0.002;
        assert!(same(a, b));
        // A real resize counts as a change
        fb.main_frac = fa.main_frac + 0.02;
        assert!(!same(a, b));
        fb.main_frac = fa.main_frac;
        // Hidden divider fractions are ignored
        fb.right_frac = 0.30;
        fb.editor_frac = 0.25;
        fb.editor_left = 1;
        assert!(same(a, b));
        // Showing the terminal counts
        fb.term_vis = 1;
        assert!(!same(a, b));
        fa.term_vis = 1;
        fb.right_frac = fa.right_frac;
        assert!(same(a, b));
        // Stacking the terminal counts
        fb.stacked = 1;
        assert!(!same(a, b));
        fb.stacked = 0;
        // Adding a terminal tab in the same pane is ignored, splitting counts
        set_str(&mut fa.terminals, "T");
        set_str(&mut fb.terminals, "T2");
        assert!(same(a, b));
        set_str(&mut fb.terminals, "V:0.500(T,T)");
        assert!(!same(a, b));
        // Terminal split jitter vs real resize
        set_str(&mut fa.terminals, "V:0.502(T,T)");
        assert!(same(a, b));
        set_str(&mut fa.terminals, "V:0.650(T,T)");
        assert!(!same(a, b));
        // Editor dedicated panel, swap and splits
        set_str(&mut fa.terminals, "V:0.500(T,T)");
        fa.editor_dedicated = 1;
        fb.editor_dedicated = 1;
        fa.editor_left = 0;
        fb.editor_left = 0;
        fa.editor_frac = 0.50;
        fb.editor_frac = 0.50;
        set_str(&mut fa.editor_splits, "H:0.500([0],[0])");
        set_str(&mut fb.editor_splits, "H:0.501([0],[0])");
        assert!(same(a, b));
        fb.editor_left = 1;
        assert!(!same(a, b));
        fb.editor_left = 0;
        set_str(&mut fb.editor_splits, "V:0.500([0],[0])");
        assert!(!same(a, b));
        // Tagbars
        set_str(&mut fb.editor_splits, "H:0.500([0],[0])");
        fa.tagbars = 1;
        fb.tagbars = 1;
        fa.preview_tagbar = 0;
        fb.preview_tagbar = 1;
        assert!(!same(a, b));
        saved_layout_free(a.cast());
        saved_layout_free(b.cast());
    }
}
