//! git_worktree_remote: the changes read from git's output.

use crate::support::Suite;
use lookin::git::git_worktree::GitChange;
use lookin::git::git_worktree_remote::{git_remote_parse_changes, git_remote_patch_of};

pub const SUITE: Suite = Suite {
    name: "git_worktree_remote",
    display: false,
    cases: &[("parse", parse), ("patch_of", patch_of)],
    ..Suite::BASE
};

// GitChangeGroup (git/git_worktree.rs)
use lookin::git::git_worktree::{GIT_CHANGE_STAGED, GIT_CHANGE_UNSTAGED, GIT_CHANGE_UNTRACKED};

fn len(a: &[GitChange]) -> u32 {
    a.len() as u32
}

fn item(a: &[GitChange], i: usize) -> &GitChange {
    &a[i]
}

fn text(p: &std::ffi::CStr) -> Option<&str> {
    p.to_str().ok()
}

fn old(c: &GitChange) -> Option<&str> {
    c.old_path.as_deref().and_then(|p| p.to_str().ok())
}

fn parse() {
    static OUT: &[u8] = b"MM src/a.c\0R  new.c\0old.c\0?? notes.txt\0UU c.c\0 D gone.c\0!! build/x\0\
\x01\0\
3\t1\tsrc/a.c\x000\t0\t\0old.c\0new.c\0\
\x01\0\
2\t2\tsrc/a.c\0-\t-\tc.c\x000\t5\tgone.c\0\
\x01\0\
notes.txt\x0012\n";
    let (c, more) = git_remote_parse_changes(OUT, 0);
    let c = &c[..];
    assert!(!more);
    assert_eq!(len(c), 6);
    let x = item(c, 0);
    assert_eq!(x.group, GIT_CHANGE_STAGED);
    assert_eq!(text(&x.path), Some("new.c"));
    assert_eq!(old(x), Some("old.c"));
    assert_eq!(x.status as u8, b'R');
    let x = item(c, 1);
    assert_eq!(text(&x.path), Some("src/a.c"));
    assert_eq!(x.group, GIT_CHANGE_STAGED);
    assert_eq!(x.added, 3);
    assert_eq!(x.removed, 1);
    let x = item(c, 2);
    assert_eq!(text(&x.path), Some("c.c"));
    assert_eq!(x.status as u8, b'!');
    assert_eq!(x.added, -1); // binary
    let x = item(c, 3);
    assert_eq!(text(&x.path), Some("gone.c"));
    assert_eq!(x.status as u8, b'D');
    assert_eq!(x.removed, 5);
    let x = item(c, 4);
    assert_eq!(text(&x.path), Some("src/a.c"));
    assert_eq!(x.group, GIT_CHANGE_UNSTAGED);
    assert_eq!(x.added, 2);
    let x = item(c, 5);
    assert_eq!(x.group, GIT_CHANGE_UNTRACKED);
    assert_eq!(text(&x.path), Some("notes.txt"));
    assert_eq!(x.added, 12);

    let (c, more) = git_remote_parse_changes(OUT, 2);
    assert_eq!(len(&c), 2);
    assert!(more);
}

fn patch(diff: &str, path: &str) -> String {
    String::from_utf8(git_remote_patch_of(diff.as_bytes(), path.as_bytes())).unwrap()
}

fn patch_of() {
    let diff = "diff --git a/x.c b/x.c\n@@ -1 +1 @@\n-a\n+b\ndiff --git a/old.c b/new.c\nsimilarity index 90%\n";
    assert_eq!(patch(diff, "x.c"), "diff --git a/x.c b/x.c\n@@ -1 +1 @@\n-a\n+b\n");
    assert!(patch(diff, "new.c").starts_with("diff --git a/old.c b/new.c\n"));
    assert_eq!(patch(diff, "none.c"), "");
}
