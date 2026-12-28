//! git_remote: the state read from `git status` run elsewhere.

use crate::support::Suite;
use lookin::git::git_remote::*;
use lookin::git::git_state::GitState;
use lookin::git::git_utils::FileTracking;

pub const SUITE: Suite = Suite {
    name: "git_remote",
    display: false,
    cases: &[
        ("parse", parse),
        ("branches", branches),
        ("checkout", checkout),
        ("children", children),
        ("files", files),
    ],
    ..Suite::BASE
};

// GitFileKind (git/git_utils.rs)

fn parse_of(dir: &str, out: &[u8]) -> Option<GitState> {
    git_remote_parse(dir.as_bytes(), out)
}

fn parse() {
    // Run in /m/proj/src: the prefix "src/", so the root is /m/proj
    let out = b"src/\n\0## main...origin/main [ahead 2, behind 1]\0 M src/a.c\0?? notes/\0R  src/new.c\0src/old.c\0A  b.c\0UU c.c\0";
    let s = parse_of("/m/proj/src", out).expect("a state");
    assert_eq!(s.root(), Some(&b"/m/proj"[..]));
    assert_eq!(s.branch(), Some(&b"main"[..]));
    assert!(s.has_upstream());
    assert_eq!((s.ahead(), s.behind()), (2, 1));
    assert!(s.has_changes());
    let has =
        |path: &str, mark: &str| s.badge(path.as_bytes()).is_some_and(|b| String::from_utf8_lossy(b).contains(mark));
    assert!(has("/m/proj/src/a.c", ">M<"));
    assert!(has("/m/proj/src", ">M<")); // rolled up
    assert!(has("/m/proj/notes", ">U<"));
    assert!(has("/m/proj/src/new.c", ">R<"));
    assert_eq!(s.badge(b"/m/proj/src/old.c"), None);
    assert!(has("/m/proj/b.c", ">A<"));
    assert!(has("/m/proj/c.c", ">!<"));
    // At the root, clean, no upstream
    let s = parse_of("/m/proj", b"\n\0## No commits yet on dev\0").expect("a state");
    assert_eq!(s.root(), Some(&b"/m/proj"[..]));
    assert_eq!(s.branch(), Some(&b"dev"[..]));
    assert!(!s.has_upstream());
    assert!(!s.has_changes());
    let s = parse_of("/m/proj", b"\n\0## HEAD (no branch)\0").expect("a state");
    assert_eq!(s.branch(), Some(&b"HEAD"[..]));
    // Not an output of the command
    assert!(parse_of("/m/proj", b"fatal").is_none());
    assert!(parse_of("/m", b"a/b/c/\n\0").is_none()); // deeper than the path
}

fn branches() {
    let out = b"*\trefs/heads/main\n \trefs/remotes/origin/HEAD\n \trefs/remotes/origin/main\n \trefs/heads/dev\n \trefs/tags/v1\n";
    let b = git_remote_parse_branches(out);
    assert_eq!(b.len(), 3);
    let i = &b[0];
    assert_eq!(i.name, "dev");
    assert!(!i.is_head);
    let i = &b[1];
    assert_eq!(i.name, "main");
    assert!(i.is_head);
    assert!(!i.is_remote);
    let i = &b[2];
    assert_eq!(i.name, "origin/main");
    assert!(i.is_remote);
}

fn checkout() {
    let command = |b: &str| git_remote_checkout_command(b.as_bytes()).map(|c| String::from_utf8(c).unwrap());
    assert_eq!(command("dev").as_deref(), Some("git checkout 'dev' 2>&1"));
    assert_eq!(
        command("origin/dev").as_deref(),
        Some("git checkout 'dev' 2>&1 || git checkout --track 'origin/dev' 2>&1")
    );
    // Never an option
    assert_eq!(command("-f"), None);
    assert_eq!(command("origin/-f"), None);
    assert_eq!(command("-x/dev"), None);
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

fn collect(got: &mut String, rel: &[u8], kind: FileTracking) -> bool {
    let rel = std::str::from_utf8(rel).unwrap();
    got.push_str(&format!("{}:{rel};", if kind == FileTracking::Tracked { 'T' } else { 'U' }));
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
