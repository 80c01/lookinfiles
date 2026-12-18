//! git_remote: the state read from `git status` run elsewhere.

use crate::support::{borrowed, cstr, Suite};
use glib::ffi::{g_ptr_array_unref, GPtrArray};
use lookin::git::git_remote::*;
use lookin::git::git_state::*;
use lookin::git::git_utils::GitBranchInfo;
use std::ffi::{c_char, c_int, c_void, CStr};

pub const SUITE: Suite = Suite {
    name: "git_remote",
    display: false,
    cases: &[("parse", parse), ("branches", branches), ("children", children), ("files", files)],
    ..Suite::BASE
};

// GitFileKind (src/git/git_utils.h)
const GIT_FILE_TRACKED: c_int = 0;

fn parse_of(dir: &str, out: &[u8]) -> *mut GitState {
    let d = cstr(dir);
    // SAFETY: a C string, out and its length
    unsafe { git_remote_parse(d.as_ptr(), out.as_ptr().cast(), out.len()) }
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

fn item<T>(a: *mut GPtrArray, i: usize) -> *mut T {
    // SAFETY: i < len of a live array
    unsafe { *(*a).pdata.add(i) as *mut T }
}

fn branches() {
    let out = b"*\trefs/heads/main\n \trefs/remotes/origin/HEAD\n \trefs/remotes/origin/main\n \trefs/heads/dev\n \trefs/tags/v1\n";
    // SAFETY: out and its length; the array is freed at the end
    unsafe {
        let b = git_remote_parse_branches(out.as_ptr().cast(), out.len()).cast::<GPtrArray>();
        assert_eq!((*b).len, 3);
        let i = &*item::<GitBranchInfo>(b, 0);
        assert_eq!(text(i.name), Some("dev"));
        assert!(i.is_head == 0);
        let i = &*item::<GitBranchInfo>(b, 1);
        assert_eq!(text(i.name), Some("main"));
        assert!(i.is_head != 0);
        assert!(i.is_remote == 0);
        let i = &*item::<GitBranchInfo>(b, 2);
        assert_eq!(text(i.name), Some("origin/main"));
        assert!(i.is_remote != 0);
        g_ptr_array_unref(b);
    }
}

fn children() {
    let out = b"proj\0other repo\0bad/name\0cut";
    // SAFETY: out and its length; the arrays are freed
    unsafe {
        let c = git_remote_parse_children(c"/m/home".as_ptr(), out.as_ptr().cast(), out.len(), 10).cast::<GPtrArray>();
        assert_eq!((*c).len, 2);
        assert_eq!(text(item::<c_char>(c, 0)), Some("/m/home/proj"));
        assert_eq!(text(item::<c_char>(c, 1)), Some("/m/home/other repo"));
        g_ptr_array_unref(c);
        let c = git_remote_parse_children(c"/m/home".as_ptr(), out.as_ptr().cast(), out.len(), 1).cast::<GPtrArray>();
        assert_eq!((*c).len, 1);
        g_ptr_array_unref(c);
    }
}

unsafe extern "C" fn collect(rel: *const c_char, kind: c_int, data: *mut c_void) -> c_int {
    // SAFETY: data is the case's String, rel a C string
    let got = unsafe { &mut *(data as *mut String) };
    let rel = unsafe { CStr::from_ptr(rel) }.to_str().unwrap();
    got.push_str(&format!("{}:{rel};", if kind == GIT_FILE_TRACKED { 'T' } else { 'U' }));
    1
}

fn files() {
    let out = b"a.c\0src/b.h\0a.c\0\x01\0new.txt\0nested/\0";
    let mut got = String::new();
    // SAFETY: out and its length; got outlives the call
    unsafe {
        assert!(git_remote_parse_files(out.as_ptr().cast(), out.len(), collect, (&mut got as *mut String).cast()) != 0);
    }
    assert_eq!(got, "T:a.c;T:src/b.h;U:new.txt;U:nested/;"); // a conflict's sides once
    let mut got = String::new();
    // SAFETY: as above
    unsafe {
        // no split: git did not answer
        assert!(git_remote_parse_files(c"a.c".as_ptr(), 4, collect, (&mut got as *mut String).cast()) == 0);
    }
}
