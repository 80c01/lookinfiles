//! folder_complete: folder field completion.

use crate::support::{cstr, owned, Suite};
use lookin::core::folder_complete::{
    folder_complete_is_python, folder_complete_join, folder_complete_name_score, folder_complete_split, folder_complete_tilde,
};
use std::ffi::c_char;

pub const SUITE: Suite = Suite {
    name: "folder_complete",
    display: false,
    cases: &[("split", split), ("join", join), ("name_score", name_score), ("tilde", tilde), ("is_python", is_python)],
    ..Suite::BASE
};

/// folder_complete_split() with home /home/me: Some((dir, prefix)) when TRUE;
/// the outputs it left are checked NULL when FALSE
fn split_of(text: &str) -> Option<(String, String)> {
    let t = cstr(text);
    let (mut d, mut p): (*mut c_char, *mut c_char) = (std::ptr::null_mut(), std::ptr::null_mut());
    // SAFETY: C strings, two pointers to fill; what they get is handed over
    unsafe {
        let ok = folder_complete_split(t.as_ptr(), c"/home/me".as_ptr(), &mut d, &mut p) != 0;
        let (d, p) = (owned(d), owned(p));
        if ok {
            Some((d.expect("a folder"), p.expect("a prefix")))
        } else {
            assert!(d.is_none());
            assert!(p.is_none());
            None
        }
    }
}

fn check_split(text: &str, dir: &str, prefix: &str) {
    assert_eq!(split_of(text), Some((dir.to_string(), prefix.to_string())));
}

fn split() {
    check_split("/usr/lo", "/usr", "lo");
    check_split("/usr/", "/usr", "");
    check_split("/us", "/", "us");
    check_split("/", "/", "");
    check_split("~", "/home/me", "");
    check_split("~/", "/home/me", "");
    check_split("~/pro", "/home/me", "pro");
    check_split("~/src/lo", "/home/me/src", "lo");
    assert!(split_of("src").is_none());
    assert!(split_of("~me/x").is_none());
    assert!(split_of("").is_none());
}

fn check_join(text: &str, name: &str, want: &str) {
    let (t, n) = (cstr(text), cstr(name));
    // SAFETY: C strings; the result handed over
    assert_eq!(unsafe { owned(folder_complete_join(t.as_ptr(), n.as_ptr())) }.as_deref(), Some(want));
}

fn join() {
    check_join("~/pro", "projects", "~/projects");
    check_join("~", "projects", "~/projects");
    check_join("~/", "projects", "~/projects");
    check_join("/us", "usr", "/usr");
    check_join("/usr/", "local", "/usr/local");
}

fn score(name: &str, prefix: &str) -> i32 {
    let (n, p) = (cstr(name), cstr(prefix));
    // SAFETY: C strings
    unsafe { folder_complete_name_score(n.as_ptr(), p.as_ptr()) }
}

fn name_score() {
    assert_eq!(score("Projects", "Pro"), 2);
    assert_eq!(score("Projects", "pro"), 1);
    assert_eq!(score("old_projects", "pro"), 0);
    assert_eq!(score("music", "pro"), -1);
    assert_eq!(score("anything", ""), 2);
    assert_eq!(score(".git", ""), -1);
    assert_eq!(score(".git", "g"), -1);
    assert_eq!(score(".git", ".g"), 2);
    assert_eq!(score("Été", "été"), 1);
}

fn tilde_of(path: &str, home: &str) -> Option<String> {
    let (p, h) = (cstr(path), cstr(home));
    // SAFETY: C strings; the result handed over
    unsafe { owned(folder_complete_tilde(p.as_ptr(), h.as_ptr())) }
}

fn tilde() {
    assert_eq!(tilde_of("/home/me/src", "/home/me").as_deref(), Some("~/src"));
    assert_eq!(tilde_of("/home/me", "/home/me").as_deref(), Some("~"));
    assert_eq!(tilde_of("/home/meow", "/home/me").as_deref(), Some("/home/meow"));
    assert_eq!(tilde_of("/usr", "/").as_deref(), Some("/usr"));
}

fn py(name: &str) -> bool {
    let n = cstr(name);
    // SAFETY: a C string
    unsafe { folder_complete_is_python(n.as_ptr()) != 0 }
}

fn is_python() {
    assert!(py("python"));
    assert!(py("python3"));
    assert!(py("python3.12"));
    assert!(py("pypy3"));
    assert!(py("python.exe"));
    assert!(py("python3.12.exe"));
    assert!(!py("python3-config"));
    assert!(!py("pythonw"));
    assert!(!py("ipython"));
    assert!(!py("pip3"));
}
