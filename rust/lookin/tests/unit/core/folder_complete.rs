//! folder_complete: folder field completion.

use crate::support::Suite;
use lookin::core::folder_complete;

pub const SUITE: Suite = Suite {
    name: "folder_complete",
    display: false,
    cases: &[("split", split), ("join", join), ("name_score", name_score), ("tilde", tilde), ("is_python", is_python)],
    ..Suite::BASE
};

/// split() with home /home/me
fn split_of(text: &str) -> Option<(String, String)> {
    let (d, p) = folder_complete::split(text.as_bytes(), b"/home/me")?;
    Some((String::from_utf8(d).unwrap(), String::from_utf8(p).unwrap()))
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
    assert_eq!(folder_complete::join(Some(text.as_bytes()), name.as_bytes()), want.as_bytes());
}

fn join() {
    check_join("~/pro", "projects", "~/projects");
    check_join("~", "projects", "~/projects");
    check_join("~/", "projects", "~/projects");
    check_join("/us", "usr", "/usr");
    check_join("/usr/", "local", "/usr/local");
}

fn score(name: &str, prefix: &str) -> Option<i32> {
    folder_complete::name_score(name.as_bytes(), prefix.as_bytes())
}

fn name_score() {
    assert_eq!(score("Projects", "Pro"), Some(2));
    assert_eq!(score("Projects", "pro"), Some(1));
    assert_eq!(score("old_projects", "pro"), Some(0));
    assert_eq!(score("music", "pro"), None);
    assert_eq!(score("anything", ""), Some(2));
    assert_eq!(score(".git", ""), None);
    assert_eq!(score(".git", "g"), None);
    assert_eq!(score(".git", ".g"), Some(2));
    assert_eq!(score("Été", "été"), Some(1));
}

fn tilde_of(path: &str, home: &str) -> Option<String> {
    String::from_utf8(folder_complete::tilde(path.as_bytes(), Some(home.as_bytes()))).ok()
}

fn tilde() {
    assert_eq!(tilde_of("/home/me/src", "/home/me").as_deref(), Some("~/src"));
    assert_eq!(tilde_of("/home/me", "/home/me").as_deref(), Some("~"));
    assert_eq!(tilde_of("/home/meow", "/home/me").as_deref(), Some("/home/meow"));
    assert_eq!(tilde_of("/usr", "/").as_deref(), Some("/usr"));
}

fn py(name: &str) -> bool {
    folder_complete::is_python(name.as_bytes())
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
