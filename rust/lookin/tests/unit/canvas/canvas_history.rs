//! canvas_history: undo / redo of page states (no duplicate, the limit,
//! a push clearing the redo states).

use crate::support::{cstr, owned, Suite};
use lookin::canvas::canvas_history::*;

pub const SUITE: Suite = Suite {
    name: "canvas_history",
    display: false,
    cases: &[
        ("undo_redo", undo_redo),
        ("push_clears_redo", push_clears_redo),
        ("no_duplicate", no_duplicate),
        ("limit_and_clear", limit_and_clear),
    ],
    ..Suite::BASE
};

/// A history of the case, freed when dropped
struct H(*mut CanvasHistory);

impl H {
    fn new(limit: u32) -> H {
        H(canvas_history_new(limit))
    }
    fn push(&self, s: &str) {
        let s = cstr(s);
        // SAFETY: a live history, a C string
        unsafe { canvas_history_push(self.0, s.as_ptr()) };
    }
    fn undo(&self, current: &str) -> Option<String> {
        let c = cstr(current);
        // SAFETY: a live history, a C string; the state handed over
        unsafe { owned(canvas_history_undo(self.0, c.as_ptr())) }
    }
    fn redo(&self, current: &str) -> Option<String> {
        let c = cstr(current);
        // SAFETY: as undo()
        unsafe { owned(canvas_history_redo(self.0, c.as_ptr())) }
    }
    fn can_undo(&self) -> bool {
        // SAFETY: a live history
        unsafe { canvas_history_can_undo(self.0) != 0 }
    }
    fn can_redo(&self) -> bool {
        // SAFETY: a live history
        unsafe { canvas_history_can_redo(self.0) != 0 }
    }
    fn clear(&self) {
        // SAFETY: a live history
        unsafe { canvas_history_clear(self.0) };
    }
    fn clear_redo(&self) {
        // SAFETY: a live history
        unsafe { canvas_history_clear_redo(self.0) };
    }
}

impl Drop for H {
    fn drop(&mut self) {
        // SAFETY: the history of new(), freed once
        unsafe { canvas_history_free(self.0) };
    }
}

fn undo_redo() {
    let h = H::new(10);
    assert!(!h.can_undo());
    assert_eq!(h.undo("a"), None);

    h.push("a"); // a -> b
    h.push("b"); // b -> c
    assert_eq!(h.undo("c").as_deref(), Some("b"));
    assert_eq!(h.undo("b").as_deref(), Some("a"));
    assert!(!h.can_undo());
    assert!(h.can_redo());

    assert_eq!(h.redo("a").as_deref(), Some("b"));
    assert_eq!(h.redo("b").as_deref(), Some("c"));
    assert!(!h.can_redo());
    assert_eq!(h.redo("c"), None);
}

fn push_clears_redo() {
    let h = H::new(10);
    h.push("a");
    h.undo("b");
    assert!(h.can_redo());
    h.push("a");
    assert!(!h.can_redo());

    h.undo("c");
    h.clear_redo();
    assert!(!h.can_redo());
}

fn no_duplicate() {
    let h = H::new(10);
    h.push("a");
    h.push("a");
    h.undo("b");
    assert!(!h.can_undo());
}

fn limit_and_clear() {
    let h = H::new(2);
    h.push("a");
    h.push("b");
    h.push("c");
    assert_eq!(h.undo("d").as_deref(), Some("c"));
    assert_eq!(h.undo("c").as_deref(), Some("b"));
    assert!(!h.can_undo()); // "a" was dropped

    h.clear();
    assert!(!h.can_undo());
    assert!(!h.can_redo());
}
