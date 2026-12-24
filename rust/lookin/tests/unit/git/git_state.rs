//! git_state: badges and upstream counts of a git scan.

use crate::support::Suite;
use lookin::core::app_slots::Ext;
use lookin::git::git_state::*;
use std::collections::HashMap;
use std::rc::Rc;

pub const SUITE: Suite = Suite {
    name: "git_state",
    display: false,
    cases: &[("none", none), ("values", values), ("compare", compare), ("covers", covers), ("kept", kept)],
    ..Suite::BASE
};

fn badges(list: &[(&str, &str)]) -> HashMap<Vec<u8>, Vec<u8>> {
    list.iter().map(|(p, b)| (p.as_bytes().to_vec(), b.as_bytes().to_vec())).collect()
}

fn new(list: &[(&str, &str)], root: &str, upstream: bool, ahead: u32, behind: u32) -> GitState {
    git_state_make(badges(list), Some(root.as_bytes()), upstream, ahead, behind, None)
}

fn none() {
    assert!(git_state_same_badges(None, None));
    assert!(git_state_same_counts(None, None));
    let s = git_state_make(HashMap::new(), None, false, 0, 0, None);
    assert_eq!(s.root(), None);
    assert_eq!(s.branch(), None);
    assert!(!s.covers(b"/m/proj"));
    assert!(!s.covers(b""));
}

fn values() {
    let s = git_state_make(badges(&[("/r/a.c", "M")]), Some(b"/r"), true, 2, 1, Some(b"main"));
    assert_eq!(s.badge(b"/r/a.c"), Some(&b"M"[..]));
    assert_eq!(s.badge(b"/r/b.c"), None);
    assert_eq!(s.root(), Some(&b"/r"[..]));
    assert_eq!(s.branch(), Some(&b"main"[..]));
    assert!(s.has_changes());
    assert!(s.has_upstream());
    assert_eq!((s.ahead(), s.behind()), (2, 1));
    assert_eq!(s.statuses(), &badges(&[("/r/a.c", "M")]));
    assert_eq!(s.into_statuses(), badges(&[("/r/a.c", "M")]));

    // No upstream: no counts; an empty map: no changes
    let s = new(&[], "/r", false, 3, 4);
    assert!(!s.has_changes());
    assert!(!s.has_upstream());
    assert_eq!((s.ahead(), s.behind()), (0, 0));
}

fn compare() {
    let a = new(&[("/r/a.c", "M")], "/r", true, 1, 0);
    let b = new(&[("/r/a.c", "M")], "/other", true, 1, 0);
    let c = new(&[("/r/a.c", "A")], "/r", true, 0, 0);
    let empty = new(&[], "/r", false, 0, 0);
    assert!(git_state_same_badges(Some(&a), Some(&b)));
    assert!(git_state_same_counts(Some(&a), Some(&b)));
    assert!(!git_state_same_badges(Some(&a), Some(&c)));
    assert!(!git_state_same_counts(Some(&a), Some(&c)));
    assert!(!git_state_same_badges(Some(&a), None));
    assert!(!git_state_same_badges(None, Some(&a)));
    assert!(git_state_same_badges(Some(&empty), None));
    assert!(git_state_same_counts(Some(&empty), None));
    // Another branch changes the status bar
    let dev = git_state_make(HashMap::new(), Some(b"/r"), false, 0, 0, Some(b"dev"));
    assert!(git_state_same_badges(Some(&empty), Some(&dev)));
    assert!(!git_state_same_counts(Some(&empty), Some(&dev)));
}

fn covers() {
    let s = new(&[], "/m/proj", false, 0, 0);
    assert!(s.covers(b"/m/proj"));
    assert!(s.covers(b"/m/proj/src/a.c"));
    assert!(!s.covers(b"/m/project"));
    assert!(!s.covers(b"/m"));
}

/// A state kept in an Ext: put, read, replaced, taken
fn kept() {
    let ext = Ext::default();
    assert!(git_state_in(&ext).is_none());
    assert!(git_state_take(&ext).is_none());
    git_state_put(&ext, Some(Rc::new(new(&[], "/w/a", false, 0, 0))));
    let a = git_state_in(&ext).expect("the state kept");
    assert_eq!(a.root(), Some(&b"/w/a"[..]));
    let b = Rc::new(new(&[], "/w/b", true, 2, 1));
    git_state_put(&ext, Some(b.clone()));
    assert_eq!(Rc::strong_count(&a), 1); // the one replaced is let go
    assert!(git_state_in(&ext).is_some_and(|s| Rc::ptr_eq(&s, &b)));
    let taken = git_state_take(&ext).expect("the state kept");
    assert!(Rc::ptr_eq(&taken, &b));
    assert!(git_state_in(&ext).is_none());
    // Moved to another Ext (a workspace) and back
    let other = Ext::default();
    git_state_put(&other, Some(taken));
    assert!(git_state_in(&other).is_some_and(|s| Rc::ptr_eq(&s, &b)));
    git_state_put(&ext, git_state_take(&other));
    assert!(git_state_in(&other).is_none());
    assert!(git_state_in(&ext).is_some_and(|s| Rc::ptr_eq(&s, &b)));
    git_state_put(&ext, None);
    assert!(git_state_in(&ext).is_none());
    assert_eq!(Rc::strong_count(&b), 1);
}
