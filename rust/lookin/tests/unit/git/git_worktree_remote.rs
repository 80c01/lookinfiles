//! git_worktree_remote: the changes read from git's output.

use crate::support::{borrowed, cstr, owned, Suite};
use glib::ffi::{g_ptr_array_unref, GPtrArray};
use lookin::git::git_worktree::GitChange;
use lookin::git::git_worktree_remote::{git_remote_parse_changes, git_remote_patch_of};
use std::ffi::c_int;

pub const SUITE: Suite = Suite {
    name: "git_worktree_remote",
    display: false,
    cases: &[("parse", parse), ("patch_of", patch_of)],
    ..Suite::BASE
};

// GitChangeGroup (src/git/git_worktree.h)
const GIT_CHANGE_STAGED: c_int = 0;
const GIT_CHANGE_UNSTAGED: c_int = 1;
const GIT_CHANGE_UNTRACKED: c_int = 2;

fn len(a: *mut GPtrArray) -> u32 {
    // SAFETY: a live array
    unsafe { (*a).len }
}

fn item(a: *mut GPtrArray, i: usize) -> &'static GitChange {
    // SAFETY: i < len; the change lives until the array is freed (the case
    // stops using it before)
    unsafe { &*(*(*a).pdata.add(i) as *const GitChange) }
}

fn text(p: *const std::ffi::c_char) -> Option<&'static str> {
    // SAFETY: a string of a live change
    unsafe { borrowed(p) }
}

fn parse() {
    static OUT: &[u8] = b"MM src/a.c\0R  new.c\0old.c\0?? notes.txt\0UU c.c\0 D gone.c\0!! build/x\0\
\x01\0\
3\t1\tsrc/a.c\x000\t0\t\0old.c\0new.c\0\
\x01\0\
2\t2\tsrc/a.c\0-\t-\tc.c\x000\t5\tgone.c\0\
\x01\0\
notes.txt\x0012\n";
    let mut more = 1;
    // SAFETY: OUT and its length
    let c = unsafe { git_remote_parse_changes(OUT.as_ptr().cast(), OUT.len(), 0, &mut more) }.cast::<GPtrArray>();
    assert_eq!(more, 0);
    assert_eq!(len(c), 6);
    let x = item(c, 0);
    assert_eq!(x.group, GIT_CHANGE_STAGED);
    assert_eq!(text(x.path), Some("new.c"));
    assert_eq!(text(x.old_path), Some("old.c"));
    assert_eq!(x.status as u8, b'R');
    let x = item(c, 1);
    assert_eq!(text(x.path), Some("src/a.c"));
    assert_eq!(x.group, GIT_CHANGE_STAGED);
    assert_eq!(x.added, 3);
    assert_eq!(x.removed, 1);
    let x = item(c, 2);
    assert_eq!(text(x.path), Some("c.c"));
    assert_eq!(x.status as u8, b'!');
    assert_eq!(x.added, -1); // binary
    let x = item(c, 3);
    assert_eq!(text(x.path), Some("gone.c"));
    assert_eq!(x.status as u8, b'D');
    assert_eq!(x.removed, 5);
    let x = item(c, 4);
    assert_eq!(text(x.path), Some("src/a.c"));
    assert_eq!(x.group, GIT_CHANGE_UNSTAGED);
    assert_eq!(x.added, 2);
    let x = item(c, 5);
    assert_eq!(x.group, GIT_CHANGE_UNTRACKED);
    assert_eq!(text(x.path), Some("notes.txt"));
    assert_eq!(x.added, 12);
    // SAFETY: the array returned
    unsafe { g_ptr_array_unref(c) };

    // SAFETY: as above
    let c = unsafe { git_remote_parse_changes(OUT.as_ptr().cast(), OUT.len(), 2, &mut more) }.cast::<GPtrArray>();
    assert_eq!(len(c), 2);
    assert!(more != 0);
    // SAFETY: the array returned
    unsafe { g_ptr_array_unref(c) };
}

fn patch(diff: &str, path: &str) -> String {
    let (d, p) = (cstr(diff), cstr(path));
    // SAFETY: C strings; the result is handed over
    unsafe { owned(git_remote_patch_of(d.as_ptr(), p.as_ptr())) }.unwrap()
}

fn patch_of() {
    let diff = "diff --git a/x.c b/x.c\n@@ -1 +1 @@\n-a\n+b\ndiff --git a/old.c b/new.c\nsimilarity index 90%\n";
    assert_eq!(patch(diff, "x.c"), "diff --git a/x.c b/x.c\n@@ -1 +1 @@\n-a\n+b\n");
    assert!(patch(diff, "new.c").starts_with("diff --git a/old.c b/new.c\n"));
    assert_eq!(patch(diff, "none.c"), "");
}
