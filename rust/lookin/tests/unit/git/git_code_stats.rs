//! git_code_stats: the languages, the counting of lines, then the reading
//! of a repository made with libgit2 (no git program needed).

use crate::support::{tmp_dir, Suite};
use gtk4::prelude::*;
use lookin::git::git_code_stats::*;
use std::path::Path;

pub const SUITE: Suite = Suite {
    name: "git_code_stats",
    display: false,
    cases: &[("language", language), ("generated", generated), ("lines", lines), ("add", add), ("read", read)],
    ..Suite::BASE
};

fn lang(path: &str, head: Option<&str>) -> Option<&'static str> {
    git_code_language(path.as_bytes(), head.unwrap_or_default().as_bytes()).map(|n| n.to_str().unwrap())
}

fn language() {
    assert_eq!(lang("src/main.c", None), Some("C"));
    assert_eq!(lang("src/x.H", None), Some("C"));
    assert_eq!(lang("a/b/view.tsx", None), Some("TSX"));
    assert_eq!(lang("Makefile", None), Some("Makefile"));
    assert_eq!(lang("sub/CMakeLists.txt", None), Some("CMake"));
    assert_eq!(lang("notes.txt", None), Some("Text"));
    assert_eq!(lang(".bashrc", None), Some("Shell"));
    assert_eq!(lang("data.unknownext", None), None);
    assert_eq!(lang(".gitignore", None), None);

    // The #! line of a file without an extension
    let py = "#!/usr/bin/env python3\nprint(1)\n";
    assert_eq!(lang("tools/run", Some(py)), Some("Python"));
    let sh = "#!/bin/sh -e\necho\n";
    assert_eq!(lang("configure", Some(sh)), Some("Shell"));
    let env_s = "#!/usr/bin/env -S node --harmony\n";
    assert_eq!(lang("cli", Some(env_s)), Some("JavaScript"));
    let none = "#!/opt/unknown\n";
    assert_eq!(lang("cli", Some(none)), None);
    // An extension wins over the #! line
    assert_eq!(lang("x.rb", Some(py)), Some("Ruby"));
}

fn path_generated(path: &str) -> bool {
    git_code_path_generated(path.as_bytes())
}

fn generated() {
    assert!(path_generated("web/node_modules/a/index.js"));
    assert!(path_generated("vendor/lib.c"));
    assert!(path_generated("Cargo.lock"));
    assert!(path_generated("static/app.min.js"));
    assert!(!path_generated("src/vendor.c")); // a file, not the folder
    assert!(!path_generated("src/main.c"));
}

fn count(data: &[u8]) -> (u64, u64) {
    git_code_count_lines(data)
}

fn binary(data: &[u8]) -> bool {
    git_code_is_binary(data)
}

fn lines() {
    let (lines, nonblank) = count(b"");
    assert_eq!(lines, 0);
    assert_eq!(nonblank, 0);
    let (lines, nonblank) = count(b"a\n\n  \t\nb");
    assert_eq!(lines, 4);
    assert_eq!(nonblank, 2);
    let (lines, nonblank) = count(b"x\r\n\r\ny\r\n");
    assert_eq!(lines, 3);
    assert_eq!(nonblank, 2);

    assert!(!binary(b"abc"));
    assert!(binary(b"a\0c"));
}

fn add_file(s: &mut GitCodeStats, path: &str, data: &[u8]) {
    git_code_stats_add(s, path.as_bytes(), data);
}

fn lang_at(s: &GitCodeStats, i: usize) -> &GitLangStats {
    &s.languages[i]
}

fn name(p: Option<&std::ffi::CStr>) -> Option<&str> {
    p.map(|p| p.to_str().unwrap())
}

fn add() {
    let mut s = git_code_stats_new();
    let s = &mut s;
    add_file(s, "a.c", &b"int a;\n\nint b;\n"[..15]);
    add_file(s, "b.h", &b"int c;\n"[..7]);
    add_file(s, "x.py", &b"a\nb\nc\nd\ne\n"[..10]);
    add_file(s, "y.unknownext", &b"1\n2\n3\n4\n5\n6\n"[..12]);
    add_file(s, "logo.png", &b"\x89PNG\0\0"[..6]);
    add_file(s, "yarn.lock", &b"x\n"[..2]);
    {
        git_code_stats_finish(s);

        let st = &*s;
        assert_eq!(st.files, 4);
        assert_eq!(st.lines, 15);
        assert_eq!(st.nonblank, 14);
        assert_eq!(st.bytes, 44);
        assert_eq!(st.binary, 1);
        assert_eq!(st.generated, 1);

        // Most lines first, the files of no known language last
        assert_eq!(st.languages.len(), 3);
    }
    let py = lang_at(s, 0);
    assert_eq!(name(py.name), Some("Python"));
    assert_eq!(py.lines, 5);
    let c = lang_at(s, 1);
    assert_eq!(name(c.name), Some("C"));
    assert_eq!(c.files, 2);
    assert_eq!(c.lines, 4);
    assert_eq!(c.nonblank, 3);
    assert_eq!(c.bytes, 22);
    let other = lang_at(s, 2);
    assert!(other.name.is_none());
    assert_eq!(other.lines, 6);
}

fn put(top: &Path, rel: &str, data: &[u8]) {
    let full = top.join(rel);
    std::fs::create_dir_all(full.parent().unwrap()).unwrap();
    std::fs::write(full, data).unwrap();
}

/// Commit every path of the index (with paths added first)
fn commit_all(repo: &git2::Repository, paths: &[&str]) {
    let mut index = repo.index().unwrap();
    for p in paths {
        index.add_path(Path::new(p)).unwrap();
    }
    index.write().unwrap();
    let tree = repo.find_tree(index.write_tree().unwrap()).unwrap();
    let sig = git2::Signature::new("Ada", "ada@example.org", &git2::Time::new(1794787200, 0)).unwrap();
    repo.commit(Some("HEAD"), &sig, &sig, "files", &tree, &[]).unwrap();
}

/// The statistics read, None if none (unchanged set when the tree is unless)
fn stats_read(
    dir: &str,
    unless: Option<&[u8]>,
    unchanged: &mut bool,
    cancel: Option<&gtk4::gio::Cancellable>,
) -> Option<GitCodeStats> {
    *unchanged = false;
    match git_code_stats_read(dir.as_bytes(), unless, cancel) {
        GitCodeRead::Counted(s) => Some(s),
        GitCodeRead::Unchanged => {
            *unchanged = true;
            None
        }
        GitCodeRead::Failed => None,
    }
}

fn read() {
    let dir = tmp_dir("git-code-stats-XXXXXX");
    let d = dir.to_str().unwrap();
    let repo = git2::Repository::init(&dir).unwrap();

    // Without commits: empty
    let mut unchanged = true;
    let empty = stats_read(d, None, &mut unchanged, None);
    assert!(empty.is_some());
    assert!(!unchanged);
    let empty = empty.unwrap();
    assert_eq!(empty.files, 0);
    assert!(empty.tree.is_none());

    put(&dir, ".gitattributes", &b"gen/*.c linguist-generated\n"[..27]);
    put(&dir, "src/main.c", &b"int main(void) {\n\n    return 0;\n}\n"[..34]);
    put(&dir, "gen/table.c", &b"int t[] = {1};\n"[..15]);
    put(&dir, "img.bin", &b"a\0b"[..3]);
    put(&dir, "untracked.c", &b"int u;\n"[..7]);
    commit_all(&repo, &[".gitattributes", "src/main.c", "gen/table.c", "img.bin"]);

    let s = stats_read(d, None, &mut unchanged, None);
    assert!(s.is_some());
    assert!(!unchanged);
    let s = s.unwrap();
    assert!(s.tree.is_some());
    // src/main.c and .gitattributes (no known language); not the untracked file
    assert_eq!(s.files, 2);
    assert_eq!(s.generated, 1);
    assert_eq!(s.binary, 1);
    let c = s.languages.iter().find(|l| l.name == Some(c"C"));
    assert!(c.is_some());
    let c = c.unwrap();
    assert_eq!(c.files, 1);
    assert_eq!(c.lines, 4);
    assert_eq!(c.nonblank, 3);

    // The same tree again: not read
    let again = stats_read(d, s.tree.as_ref().map(|t| t.to_bytes()), &mut unchanged, None);
    assert!(again.is_none());
    assert!(unchanged);

    // Cancelled: None
    let cancel = gtk4::gio::Cancellable::new();
    cancel.cancel();
    assert!(stats_read(d, None, &mut unchanged, Some(&cancel)).is_none());
    assert!(!unchanged);

    assert!(stats_read("/nonexistent/repository", None, &mut unchanged, None).is_none());

    drop(repo);
    std::fs::remove_dir_all(&dir).unwrap();
}
