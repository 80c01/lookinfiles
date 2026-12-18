//! tab_tree: the editor tabs of a workspace as text.

use crate::support::{cstr, owned, Suite};
use lookin::workspace::tab_tree::*;
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "tab_tree",
    display: false,
    cases: &[("round_trip", round_trip), ("fields", fields), ("build", build), ("invalid", invalid), ("counts", counts)],
    ..Suite::BASE
};

// src/workspace/tab_tree.h
const TAB_TREE_TERMINAL: u32 = u32::MAX;

fn parse(text: &str) -> *mut TabTreeNode {
    let t = cstr(text);
    // SAFETY: a C string
    unsafe { tab_tree_parse(t.as_ptr()) }
}

fn to_string(n: *const TabTreeNode) -> String {
    // SAFETY: NULL or a tree; the text is handed over
    unsafe { owned(tab_tree_to_string(n)) }.unwrap()
}

fn free(n: *mut TabTreeNode) {
    // SAFETY: a tree of the case
    unsafe { tab_tree_free(n) };
}

/// Tab i of a notebook (g_array_index(tabs, guint, i))
fn tab(n: *const TabTreeNode, i: usize) -> u32 {
    // SAFETY: a notebook with more than i tabs
    unsafe { *((*(*n).tabs).data as *const u32).add(i) }
}

fn round_trip() {
    let texts = [
        "[0]",
        "[0*,2,5!]",
        "H:0.500([0*,2],V:0.400([1!],[0]))",
        "H:0.500([0,t*],[t])",
        "V:0.700([0],[o,o*,t])",
        "V:0.300(H:0.700([3],[4*!]),[1])",
    ];
    for text in texts {
        let n = parse(text);
        assert!(!n.is_null());
        assert_eq!(to_string(n), text);
        free(n);
    }
}

fn fields() {
    let n = parse("H:0.250([0*,2],[1!])");
    assert!(!n.is_null());
    // SAFETY: a live tree
    unsafe {
        assert!((*n).is_notebook == 0);
        assert!((*n).vertical == 0);
        assert!(((*n).frac - 0.25).abs() <= 1e-9);
        assert!((*(*n).first).is_notebook != 0);
        assert_eq!((*(*(*n).first).tabs).len, 2);
        assert_eq!(tab((*n).first, 1), 2);
        assert_eq!((*(*n).first).current, 0);
        assert_eq!((*(*n).first).focused, -1);
        assert_eq!((*(*n).second).current, -1);
        assert_eq!((*(*n).second).focused, 0);
    }
    free(n);
    // A terminal tab
    let n = parse("[0,t*]");
    assert_eq!(tab(n, 1), TAB_TREE_TERMINAL);
    // SAFETY: a live tree
    assert_eq!(unsafe { (*n).current }, 1);
    free(n);
    // The fraction is clamped
    let n = parse("V:1.5([0],[1])");
    // SAFETY: a live tree
    assert!((unsafe { (*n).frac } - 0.95).abs() <= 1e-9);
    free(n);
}

fn build() {
    // SAFETY: trees built and freed by the case
    unsafe {
        let a = tab_tree_notebook_new();
        tab_tree_notebook_add(a, 3);
        (*a).current = tab_tree_notebook_add(a, 1) as i32;
        let b = tab_tree_notebook_new();
        (*b).focused = tab_tree_notebook_add(b, 0) as i32;
        let n = tab_tree_split_new(1, 0.6, a, b);
        assert_eq!(to_string(n), "V:0.600([3,1*],[0!])");
        free(n);
        // A split with one side missing is that side
        let a = tab_tree_notebook_new();
        tab_tree_notebook_add(a, 0);
        let n = tab_tree_split_new(0, 0.5, null_mut(), a);
        assert!(n == a);
        free(n);
        assert!(tab_tree_split_new(0, 0.5, null_mut(), null_mut()).is_null());
    }
    assert_eq!(to_string(null()), "");
}

fn invalid() {
    let bad = [
        "", "[]", "[", "[0,]", "[,0]", "[a]", "[0]x", "H:0.5([0])", "H:([0],[1])", "X:0.5([0],[1])", "H:0.5([0],[1]",
        "[99999999999]", "T", "[tt]", "[t1]",
    ];
    for text in bad {
        assert!(parse(text).is_null(), "{text}");
    }
    // SAFETY: NULL is allowed
    assert!(unsafe { tab_tree_parse(null()) }.is_null());
}

fn counts() {
    // SAFETY: NULL, then a live tree
    unsafe {
        assert_eq!(tab_tree_notebook_count(null()), 0);
        assert_eq!(tab_tree_terminal_count(null()), 0);
        let n = parse("H:0.500([0,t],V:0.400([t,t*],[1]))");
        assert!(!n.is_null());
        assert_eq!(tab_tree_notebook_count(n), 3);
        assert_eq!(tab_tree_terminal_count(n), 3);
        free(n);
    }
}
