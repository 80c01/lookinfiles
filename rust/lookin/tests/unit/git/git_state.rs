//! git_state: badges and upstream counts of a git scan.

use crate::support::{borrowed, cstr, Suite};
use glib::ffi::{g_free, g_hash_table_insert, g_hash_table_new_full, g_str_equal, g_str_hash, g_strdup, GHashTable};
use lookin::core::app_slots::Ext;
use lookin::git::git_state::*;
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "git_state",
    display: false,
    cases: &[("null", null_case), ("values", values), ("compare", compare), ("covers", covers), ("kept", kept)],
    ..Suite::BASE
};

fn badges(path: Option<&str>, badge: &str) -> *mut GHashTable {
    // SAFETY: a new table of strings it owns
    unsafe {
        let map = g_hash_table_new_full(Some(g_str_hash), Some(g_str_equal), Some(g_free), Some(g_free));
        if let Some(path) = path {
            let (p, b) = (cstr(path), cstr(badge));
            g_hash_table_insert(map, g_strdup(p.as_ptr()).cast(), g_strdup(b.as_ptr()).cast());
        }
        map
    }
}

fn new(map: *mut GHashTable, root: &str, upstream: bool, ahead: u32, behind: u32) -> *mut GitState {
    let r = cstr(root);
    // SAFETY: the map is handed over; root is copied
    unsafe { git_state_new(map.cast(), r.as_ptr(), upstream.into(), ahead, behind) }
}

fn badge(s: *const GitState, path: &str) -> Option<&'static str> {
    let p = cstr(path);
    // SAFETY: s is NULL or a state living while the case checks it
    unsafe { borrowed(git_state_badge(s, p.as_ptr())) }
}

fn covers_path(s: *const GitState, path: &str) -> bool {
    let p = cstr(path);
    // SAFETY: s is NULL or a state
    unsafe { git_state_covers(s, p.as_ptr()) != 0 }
}

fn null_case() {
    // SAFETY: NULL is allowed everywhere
    unsafe {
        assert!(git_state_badges(null()).is_null());
        assert_eq!(badge(null(), "/a"), None);
        assert!(git_state_root(null()).is_null());
        assert!(git_state_has_changes(null()) == 0);
        assert!(git_state_has_upstream(null()) == 0);
        assert_eq!(git_state_ahead(null()), 0);
        assert!(git_state_same_badges(null(), null()) != 0);
        assert!(git_state_same_counts(null(), null()) != 0);
        git_state_free(null_mut());
    }
}

fn values() {
    // SAFETY: states from new(), freed once
    unsafe {
        let s = new(badges(Some("/r/a.c"), "M"), "/r", true, 2, 1);
        assert_eq!(badge(s, "/r/a.c"), Some("M"));
        assert_eq!(badge(s, "/r/b.c"), None);
        assert_eq!(borrowed(git_state_root(s)), Some("/r"));
        assert!(git_state_has_changes(s) != 0);
        assert!(git_state_has_upstream(s) != 0);
        assert_eq!(git_state_ahead(s), 2);
        assert_eq!(git_state_behind(s), 1);
        git_state_free(s);

        // No upstream: no counts; an empty map: no changes
        let s = new(badges(None, ""), "/r", false, 3, 4);
        assert!(git_state_has_changes(s) == 0);
        assert_eq!(git_state_ahead(s), 0);
        assert_eq!(git_state_behind(s), 0);
        git_state_free(s);
    }
}

fn compare() {
    // SAFETY: states from new(), freed once
    unsafe {
        let a = new(badges(Some("/r/a.c"), "M"), "/r", true, 1, 0);
        let b = new(badges(Some("/r/a.c"), "M"), "/other", true, 1, 0);
        let c = new(badges(Some("/r/a.c"), "A"), "/r", true, 0, 0);
        let empty = new(null_mut(), "/r", false, 0, 0);
        assert!(git_state_same_badges(a, b) != 0);
        assert!(git_state_same_counts(a, b) != 0);
        assert!(git_state_same_badges(a, c) == 0);
        assert!(git_state_same_counts(a, c) == 0);
        assert!(git_state_same_badges(a, null()) == 0);
        assert!(git_state_same_badges(empty, null()) != 0);
        assert!(git_state_same_counts(empty, null()) != 0);
        git_state_free(a);
        git_state_free(b);
        git_state_free(c);
        git_state_free(empty);
    }
}

fn covers() {
    let s = new(null_mut(), "/m/proj", false, 0, 0);
    assert!(covers_path(s, "/m/proj"));
    assert!(covers_path(s, "/m/proj/src/a.c"));
    assert!(!covers_path(s, "/m/project"));
    assert!(!covers_path(s, "/m"));
    assert!(!covers_path(null(), "/m/proj"));
    // SAFETY: the state from new()
    unsafe { git_state_free(s) };
}


/// A state kept in an Ext: put, read, replaced (the old one freed), taken
fn kept() {
    let ext = Ext::default();
    assert!(git_state_in(&ext).is_null());
    assert!(git_state_take(&ext).is_none());
    git_state_put(&ext, Some(git_state_make(Default::default(), Some(b"/w/a"), false, 0, 0, None)));
    let a = git_state_in(&ext);
    assert!(!a.is_null());
    // SAFETY: the state kept, alive until the next put or take
    assert_eq!(unsafe { borrowed(git_state_root(a)) }, Some("/w/a"));
    git_state_put(&ext, Some(git_state_make(Default::default(), Some(b"/w/b"), true, 2, 1, None)));
    let b = git_state_in(&ext);
    // SAFETY: as above
    unsafe {
        assert_eq!(borrowed(git_state_root(b)), Some("/w/b"));
        assert_eq!(git_state_ahead(b), 2);
    }
    let taken = git_state_take(&ext).expect("the state kept");
    assert!(std::ptr::eq(&*taken, b));
    assert!(git_state_in(&ext).is_null());
    // Moved to another Ext (a workspace) and back
    let other = Ext::default();
    git_state_put(&other, Some(taken));
    assert!(std::ptr::eq(git_state_in(&other), b));
    git_state_put(&ext, git_state_take(&other));
    assert!(git_state_in(&other).is_null());
    assert!(std::ptr::eq(git_state_in(&ext), b));
    git_state_put(&ext, None);
    assert!(git_state_in(&ext).is_null());
}
