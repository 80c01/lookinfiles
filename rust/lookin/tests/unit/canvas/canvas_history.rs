//! canvas_history: undo / redo of page states (no duplicate, the limit,
//! a push clearing the redo states).

use crate::support::Suite;
use lookin::canvas::canvas_history::CanvasHistory;
use std::cell::RefCell;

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

/// A history of the case
struct H(RefCell<CanvasHistory>);

impl H {
    fn new(limit: u32) -> H {
        H(RefCell::new(CanvasHistory::new(limit)))
    }
    fn push(&self, s: &str) {
        self.0.borrow_mut().push(s.as_bytes());
    }
    fn undo(&self, current: &str) -> Option<String> {
        self.0.borrow_mut().undo(current.as_bytes()).map(|s| String::from_utf8(s).unwrap())
    }
    fn redo(&self, current: &str) -> Option<String> {
        self.0.borrow_mut().redo(current.as_bytes()).map(|s| String::from_utf8(s).unwrap())
    }
    fn can_undo(&self) -> bool {
        self.0.borrow().can_undo()
    }
    fn can_redo(&self) -> bool {
        self.0.borrow().can_redo()
    }
    fn clear(&self) {
        self.0.borrow_mut().clear();
    }
    fn clear_redo(&self) {
        self.0.borrow_mut().clear_redo();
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
