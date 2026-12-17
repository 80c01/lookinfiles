//! jump_list: back / forward history of code navigation jumps.

use crate::support::{borrowed, cstr, Suite};
use lookin::code::jump_list::*;

pub const SUITE: Suite = Suite {
    name: "jump_list",
    display: false,
    cases: &[
        ("back_forward", back_forward),
        ("push_truncates", push_truncates),
        ("same_line_replaced", same_line_replaced),
        ("max", max),
        ("forget_file", forget_file),
        ("go_to", go_to),
        ("go_to_full", go_to_full),
    ],
    ..Suite::BASE
};

/// A location returned, as (path, line)
type Loc = Option<(String, i32)>;

fn loc(l: *const JumpLocation) -> Loc {
    // SAFETY: NULL or a location of the list, read at once
    unsafe { l.as_ref().map(|l| (borrowed(l.path).unwrap().to_string(), l.line)) }
}

fn at(p: &str, l: i32) -> Loc {
    Some((p.to_string(), l))
}

/// A list of the case, freed when dropped
struct J(*mut JumpList);

impl J {
    fn new(max: u32) -> J {
        J(jump_list_new(max))
    }
    fn push(&self, p: &str, line: i32, col: i32) {
        let p = cstr(p);
        // SAFETY: a live list, a C string
        unsafe { jump_list_push(self.0, p.as_ptr(), line, col) };
    }
    fn back(&self, p: &str, line: i32, col: i32) -> Loc {
        let p = cstr(p);
        // SAFETY: as push()
        loc(unsafe { jump_list_back(self.0, p.as_ptr(), line, col) })
    }
    fn forward(&self) -> Loc {
        // SAFETY: a live list
        loc(unsafe { jump_list_forward(self.0) })
    }
    fn go_to(&self, i: u32, p: &str, line: i32, col: i32) -> Loc {
        let p = cstr(p);
        // SAFETY: as push()
        loc(unsafe { jump_list_go_to(self.0, i, p.as_ptr(), line, col) })
    }
    fn nth(&self, i: u32) -> Loc {
        // SAFETY: a live list
        loc(unsafe { jump_list_nth(self.0, i) })
    }
    fn len(&self) -> u32 {
        // SAFETY: a live list
        unsafe { jump_list_length(self.0) }
    }
    fn position(&self) -> u32 {
        // SAFETY: a live list
        unsafe { jump_list_position(self.0) }
    }
    fn forget(&self, p: &str) {
        let p = cstr(p);
        // SAFETY: as push()
        unsafe { jump_list_forget_file(self.0, p.as_ptr()) };
    }
}

impl Drop for J {
    fn drop(&mut self) {
        // SAFETY: the list of new(), freed once
        unsafe { jump_list_free(self.0) };
    }
}

fn back_forward() {
    let j = J::new(100);
    assert_eq!(j.back("a.c", 1, 0), None);
    // a.c:10 -> b.c:20 -> c.c:30 (current)
    j.push("a.c", 10, 4);
    j.push("b.c", 20, 0);
    assert_eq!(j.back("c.c", 30, 2), at("b.c", 20));
    assert_eq!(j.back("b.c", 20, 0), at("a.c", 10));
    assert_eq!(j.back("a.c", 10, 4), None);
    assert_eq!(j.forward(), at("b.c", 20));
    assert_eq!(j.forward(), at("c.c", 30));
    assert_eq!(j.forward(), None);
}

fn push_truncates() {
    let j = J::new(100);
    j.push("a.c", 1, 0);
    j.push("b.c", 2, 0);
    assert_eq!(j.back("c.c", 3, 0), at("b.c", 2));
    assert_eq!(j.back("b.c", 2, 0), at("a.c", 1));
    // A new jump from a.c drops b.c and c.c
    j.push("a.c", 1, 0);
    assert_eq!(j.len(), 1);
    assert_eq!(j.forward(), None);
    assert_eq!(j.back("d.c", 4, 0), at("a.c", 1));
}

fn same_line_replaced() {
    let j = J::new(100);
    j.push("a.c", 5, 0);
    j.push("a.c", 5, 9);
    assert_eq!(j.len(), 1);
    // Going back from where the last jump started: nothing new is added
    assert_eq!(j.back("a.c", 5, 9), None);
    assert_eq!(j.len(), 1);
}

fn max() {
    let j = J::new(3);
    for i in 0..5 {
        j.push("a.c", i, 0);
    }
    assert_eq!(j.len(), 3);
    assert_eq!(j.back("a.c", 9, 0), at("a.c", 4));
    assert_eq!(j.len(), 3);
    assert_eq!(j.back("a.c", 4, 0), at("a.c", 3));
    assert_eq!(j.back("a.c", 3, 0), None);
}

fn forget_file() {
    let j = J::new(100);
    j.push("a.c", 1, 0);
    j.push("gone.c", 2, 0);
    j.push("b.c", 3, 0);
    j.forget("gone.c");
    assert_eq!(j.len(), 2);
    assert_eq!(j.back("c.c", 4, 0), at("b.c", 3));
    assert_eq!(j.back("b.c", 3, 0), at("a.c", 1));
    j.forget("a.c");
    assert!(j.position() <= j.len());
}

fn go_to() {
    let j = J::new(100);
    // a -> b -> c -> d (current)
    j.push("a", 0, 0);
    j.push("b", 0, 0);
    j.push("c", 0, 0);
    assert_eq!(j.go_to(3, "d", 0, 0), None);
    assert_eq!(j.go_to(0, "d", 0, 0), at("a", 0));
    assert_eq!(j.len(), 4);
    assert_eq!(j.position(), 0);
    assert_eq!(j.nth(3), at("d", 0));
    // Already there
    assert_eq!(j.go_to(0, "a", 0, 0), None);
    assert_eq!(j.go_to(3, "a", 0, 0), at("d", 0));
    assert_eq!(j.forward(), None);
    assert_eq!(j.back("d", 0, 0), at("c", 0));
    assert_eq!(j.nth(4), None);
}

fn go_to_full() {
    // Remembering the current location drops the oldest one: indexes shift
    let j = J::new(3);
    j.push("a", 0, 0);
    j.push("b", 0, 0);
    j.push("c", 0, 0);
    assert_eq!(j.go_to(1, "d", 0, 0), at("b", 0));
    assert_eq!(j.nth(0), at("b", 0));
    assert_eq!(j.position(), 0);
    drop(j);
    // The oldest location itself was dropped
    let j = J::new(3);
    j.push("a", 0, 0);
    j.push("b", 0, 0);
    j.push("c", 0, 0);
    assert_eq!(j.go_to(0, "d", 0, 0), None);
}
