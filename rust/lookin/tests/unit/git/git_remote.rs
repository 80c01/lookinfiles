//! git_remote: the state read from `git status` run elsewhere.

use crate::support::{borrowed, cstr, Suite};
use lookin::git::git_remote::*;
use lookin::git::git_state::*;
use std::ffi::{c_char, c_int};

pub const SUITE: Suite = Suite {
    name: "git_remote",
    display: false,
    cases: &[("parse", parse), ("branches", branches), ("children", children), ("files", files)],
    ..Suite::BASE
};

// GitFileKind (git/git_utils.rs)
const GIT_FILE_TRACKED: c_int = 0;

/// The state parsed, NULL if none (freed with git_state_free())
fn parse_of(dir: &str, out: &[u8]) -> *mut GitState {
    git_remote_parse(dir.as_bytes(), out).map_or(std::ptr::null_mut(), Box::into_raw)
}

fn badge(s: *const GitState, path: &str) -> Option<&'static str> {
    let p = cstr(path);
    // SAFETY: a live state
    unsafe { borrowed(git_state_badge(s, p.as_ptr())) }
}

fn text(p: *const c_char) -> Option<&'static str> {
    // SAFETY: a string living while the case checks it
    unsafe { borrowed(p) }
}

fn parse() {
    // Run in /m/proj/src: the prefix "src/", so the root is /m/proj
    let out = b"src/\n\0## main...origin/main [ahead 2, behind 1]\0 M src/a.c\0?? notes/\0R  src/new.c\0src/old.c\0A  b.c\0UU c.c\0";
    let s = parse_of("/m/proj/src", out);
    assert!(!s.is_null());
    // SAFETY: a live state, freed at the end
    unsafe {
        assert_eq!(text(git_state_root(s)), Some("/m/proj"));
        assert_eq!(text(git_state_branch(s)), Some("main"));
        assert!(git_state_has_upstream(s) != 0);
        assert_eq!(git_state_ahead(s), 2);
        assert_eq!(git_state_behind(s), 1);
        assert!(git_state_has_changes(s) != 0);
    }
    assert!(badge(s, "/m/proj/src/a.c").unwrap().contains(">M<"));
    assert!(badge(s, "/m/proj/src").unwrap().contains(">M<")); // rolled up
    assert!(badge(s, "/m/proj/notes").unwrap().contains(">U<"));
    assert!(badge(s, "/m/proj/src/new.c").unwrap().contains(">R<"));
    assert_eq!(badge(s, "/m/proj/src/old.c"), None);
    assert!(badge(s, "/m/proj/b.c").unwrap().contains(">A<"));
    assert!(badge(s, "/m/proj/c.c").unwrap().contains(">!<"));
    // SAFETY: the state parsed
    unsafe { git_state_free(s) };
    // At the root, clean, no upstream
    let s = parse_of("/m/proj", b"\n\0## No commits yet on dev\0");
    // SAFETY: a live state, freed at the end
    unsafe {
        assert_eq!(text(git_state_root(s)), Some("/m/proj"));
        assert_eq!(text(git_state_branch(s)), Some("dev"));
        assert!(git_state_has_upstream(s) == 0);
        assert!(git_state_has_changes(s) == 0);
        git_state_free(s);
    }
    let s = parse_of("/m/proj", b"\n\0## HEAD (no branch)\0");
    // SAFETY: a live state, freed at the end
    unsafe {
        assert_eq!(text(git_state_branch(s)), Some("HEAD"));
        git_state_free(s);
    }
    // Not an output of the command
    assert!(parse_of("/m/proj", b"fatal").is_null());
    assert!(parse_of("/m", b"a/b/c/\n\0").is_null()); // deeper than the path
}

fn branches() {
    let out = b"*\trefs/heads/main\n \trefs/remotes/origin/HEAD\n \trefs/remotes/origin/main\n \trefs/heads/dev\n \trefs/tags/v1\n";
    let b = git_remote_parse_branches(out);
    assert_eq!(b.len(), 3);
    let i = &b[0];
    assert_eq!(i.name.to_str(), Ok("dev"));
    assert!(!i.is_head);
    let i = &b[1];
    assert_eq!(i.name.to_str(), Ok("main"));
    assert!(i.is_head);
    assert!(!i.is_remote);
    let i = &b[2];
    assert_eq!(i.name.to_str(), Ok("origin/main"));
    assert!(i.is_remote);
}

fn children() {
    let out = b"proj\0other repo\0bad/name\0cut";
    let c = git_remote_parse_children(b"/m/home", out, 10);
    assert_eq!(c.len(), 2);
    assert_eq!(c[0], b"/m/home/proj");
    assert_eq!(c[1], b"/m/home/other repo");
    let c = git_remote_parse_children(b"/m/home", out, 1);
    assert_eq!(c.len(), 1);
}

fn collect(got: &mut String, rel: &[u8], kind: c_int) -> bool {
    let rel = std::str::from_utf8(rel).unwrap();
    got.push_str(&format!("{}:{rel};", if kind == GIT_FILE_TRACKED { 'T' } else { 'U' }));
    true
}

fn files() {
    let out = b"a.c\0src/b.h\0a.c\0\x01\0new.txt\0nested/\0";
    let mut got = String::new();
    assert!(git_remote_parse_files(out, &mut |rel, kind| collect(&mut got, rel, kind)));
    assert_eq!(got, "T:a.c;T:src/b.h;U:new.txt;U:nested/;"); // a conflict's sides once
    let mut got = String::new();
    // no split: git did not answer
    assert!(!git_remote_parse_files(b"a.c\0", &mut |rel, kind| collect(&mut got, rel, kind)));
}
