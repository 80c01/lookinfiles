//! layout_history_stack: the back / forward stack of layouts, and when two
//! layouts count as the same panels.

#![forbid(unsafe_code)]

use crate::support::Suite;
use lookin::workspace::layout_history_stack::*;
use lookin::workspace::layout_store::{layout_store_builtin_default, SavedLayout};
use std::ffi::CString;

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

type Stack = LayoutHistoryStack<&'static str>;

fn empty_and_single() {
    let mut s = Stack::new(10);
    assert!(!s.can_back());
    assert!(!s.can_forward());
    assert_eq!(s.current(), None);
    assert_eq!(s.back(), None);
    assert_eq!(s.forward(), None);
    assert_eq!(s.len(), 0);
    s.push("a");
    assert!(!s.can_back());
    assert!(!s.can_forward());
    assert_eq!(s.current(), Some(&"a"));
    assert_eq!(s.len(), 1);
    assert_eq!(s.position(), 0);
}

fn back_forward_and_branch() {
    let mut s = Stack::new(10);
    s.push("a");
    s.push("b");
    s.push("c");
    assert!(s.can_back());
    assert!(!s.can_forward());
    assert_eq!(s.current(), Some(&"c"));
    assert_eq!(s.back(), Some(&"b"));
    assert!(s.can_back());
    assert!(s.can_forward());
    assert_eq!(s.back(), Some(&"a"));
    assert!(!s.can_back());
    assert!(s.can_forward());
    assert_eq!(s.back(), None);
    assert_eq!(s.forward(), Some(&"b"));
    // New change after stepping back drops the forward branch ("c")
    s.push("d");
    assert!(!s.can_forward());
    assert_eq!(s.len(), 3);
    assert_eq!(s.current(), Some(&"d"));
    assert_eq!(s.back(), Some(&"b"));
    assert_eq!(s.back(), Some(&"a"));
    assert_eq!(s.forward(), Some(&"b"));
    assert_eq!(s.forward(), Some(&"d"));
    assert_eq!(s.forward(), None);
}

fn limit_and_clear() {
    let mut s = Stack::new(3);
    s.push("1");
    s.push("2");
    s.push("3");
    s.push("4");
    assert_eq!(s.len(), 3);
    assert_eq!(s.current(), Some(&"4"));
    assert_eq!(s.back(), Some(&"3"));
    assert_eq!(s.back(), Some(&"2"));
    assert_eq!(s.back(), None);
    s.clear();
    assert_eq!(s.len(), 0);
    assert!(!s.can_back());
    assert!(!s.can_forward());
    // A limit under 2 is 2
    let mut s = Stack::new(0);
    s.push("1");
    s.push("2");
    s.push("3");
    assert_eq!(s.len(), 2);
}

fn c(s: &str) -> CString {
    CString::new(s).unwrap()
}

fn same(a: &SavedLayout, b: &SavedLayout) -> bool {
    layout_history_same_panels(Some(a), Some(b))
}

fn same_panels() {
    let mut a = layout_store_builtin_default();
    let mut b = a.clone();
    assert!(same(&a, &b));
    assert!(!layout_history_same_panels(Some(&a), None));
    assert!(layout_history_same_panels(None, None));
    // Tiny allocation jitter on a visible divider is ignored
    b.main_frac = a.main_frac + 0.002;
    assert!(same(&a, &b));
    // A real resize counts as a change
    b.main_frac = a.main_frac + 0.02;
    assert!(!same(&a, &b));
    b.main_frac = a.main_frac;
    // Hidden divider fractions are ignored
    b.right_frac = 0.30;
    b.editor_frac = 0.25;
    b.editor_left = true;
    assert!(same(&a, &b));
    // Showing the terminal counts
    b.term_vis = true;
    assert!(!same(&a, &b));
    a.term_vis = true;
    b.right_frac = a.right_frac;
    assert!(same(&a, &b));
    // Stacking the terminal counts
    b.stacked = true;
    assert!(!same(&a, &b));
    b.stacked = false;
    // Adding a terminal tab in the same pane is ignored, splitting counts
    a.terminals = c("T");
    b.terminals = c("T2");
    assert!(same(&a, &b));
    b.terminals = c("V:0.500(T,T)");
    assert!(!same(&a, &b));
    // Terminal split jitter vs real resize
    a.terminals = c("V:0.502(T,T)");
    assert!(same(&a, &b));
    a.terminals = c("V:0.650(T,T)");
    assert!(!same(&a, &b));
    // Editor dedicated panel, swap and splits
    a.terminals = c("V:0.500(T,T)");
    a.editor_dedicated = true;
    b.editor_dedicated = true;
    a.editor_left = false;
    b.editor_left = false;
    a.editor_frac = 0.50;
    b.editor_frac = 0.50;
    a.editor_splits = c("H:0.500([0],[0])");
    b.editor_splits = c("H:0.501([0],[0])");
    assert!(same(&a, &b));
    b.editor_left = true;
    assert!(!same(&a, &b));
    b.editor_left = false;
    b.editor_splits = c("V:0.500([0],[0])");
    assert!(!same(&a, &b));
    // Tagbars
    b.editor_splits = c("H:0.500([0],[0])");
    a.tagbars = true;
    b.tagbars = true;
    a.preview_tagbar = false;
    b.preview_tagbar = true;
    assert!(!same(&a, &b));
}
