//! git_code_stats: the languages, the counting of lines, then the reading
//! of a repository made with libgit2 (no git program needed).

use crate::support::{borrowed, cstr, tmp_dir, Suite};
use glib::ffi::g_hash_table_lookup;
use gtk4::gio::ffi as gio;
use lookin::git::git_code_stats::*;
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::path::Path;
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "git_code_stats",
    display: false,
    cases: &[("language", language), ("generated", generated), ("lines", lines), ("add", add), ("read", read)],
    ..Suite::BASE
};

// libgit2 (git2.h); a git_oid in a buffer large enough for any hash
type Oid = [u8; 64];
extern "C" {
    fn git_libgit2_init() -> c_int;
    fn git_libgit2_shutdown() -> c_int;
    fn git_repository_init(out: *mut *mut c_void, path: *const c_char, is_bare: c_uint) -> c_int;
    fn git_repository_free(repo: *mut c_void);
    fn git_repository_index(out: *mut *mut c_void, repo: *mut c_void) -> c_int;
    fn git_index_add_bypath(index: *mut c_void, path: *const c_char) -> c_int;
    fn git_index_write(index: *mut c_void) -> c_int;
    fn git_index_write_tree(out: *mut Oid, index: *mut c_void) -> c_int;
    fn git_index_free(index: *mut c_void);
    fn git_tree_lookup(out: *mut *mut c_void, repo: *mut c_void, id: *const Oid) -> c_int;
    fn git_tree_free(tree: *mut c_void);
    fn git_signature_new(out: *mut *mut c_void, name: *const c_char, email: *const c_char, time: i64, offset: c_int) -> c_int;
    fn git_signature_free(sig: *mut c_void);
    #[allow(clippy::too_many_arguments)]
    fn git_commit_create(
        id: *mut Oid,
        repo: *mut c_void,
        update_ref: *const c_char,
        author: *const c_void,
        committer: *const c_void,
        encoding: *const c_char,
        message: *const c_char,
        tree: *const c_void,
        parent_count: usize,
        parents: *const *const c_void,
    ) -> c_int;
}

fn lang(path: &str, head: Option<&str>) -> Option<&'static str> {
    let p = cstr(path);
    let (h, len) = match head {
        Some(h) => (h.as_ptr() as *const c_char, h.len()),
        None => (null(), 0),
    };
    // SAFETY: a C string, NULL or len bytes; the name is static
    unsafe { borrowed(git_code_language(p.as_ptr(), h, len)) }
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
    let p = cstr(path);
    // SAFETY: a C string
    unsafe { git_code_path_generated(p.as_ptr()) != 0 }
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
    let (mut lines, mut nonblank) = (0u64, 0u64);
    // SAFETY: data and its length, two out locations
    unsafe { git_code_count_lines(data.as_ptr().cast(), data.len(), &mut lines, &mut nonblank) };
    (lines, nonblank)
}

fn binary(data: &[u8]) -> bool {
    // SAFETY: data and its length
    unsafe { git_code_is_binary(data.as_ptr().cast(), data.len()) != 0 }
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

fn add_file(s: *mut GitCodeStats, path: &str, data: &[u8]) {
    let p = cstr(path);
    // SAFETY: live statistics, a C string, data and its length
    unsafe { git_code_stats_add(s, p.as_ptr(), data.as_ptr().cast(), data.len()) };
}

fn lang_at(s: *mut GitCodeStats, i: usize) -> &'static GitLangStats {
    // SAFETY: an index below the length of the languages of live statistics
    unsafe { &*(*(*(*s).languages).pdata.add(i) as *const GitLangStats) }
}

fn name(p: *const c_char) -> Option<&'static str> {
    // SAFETY: NULL or a C string of live statistics
    unsafe { borrowed(p) }
}

fn add() {
    let s = git_code_stats_new();
    add_file(s, "a.c", &b"int a;\n\nint b;\n"[..15]);
    add_file(s, "b.h", &b"int c;\n"[..7]);
    add_file(s, "x.py", &b"a\nb\nc\nd\ne\n"[..10]);
    add_file(s, "y.unknownext", &b"1\n2\n3\n4\n5\n6\n"[..12]);
    add_file(s, "logo.png", &b"\x89PNG\0\0"[..6]);
    add_file(s, "yarn.lock", &b"x\n"[..2]);
    // SAFETY (the reads of the case): the statistics of the case
    unsafe {
        git_code_stats_finish(s);

        let st = &*s;
        assert_eq!(st.files, 4);
        assert_eq!(st.lines, 15);
        assert_eq!(st.nonblank, 14);
        assert_eq!(st.bytes, 44);
        assert_eq!(st.binary, 1);
        assert_eq!(st.generated, 1);

        // Most lines first, the files of no known language last
        assert_eq!((*st.languages).len, 3);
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
    assert!(other.name.is_null());
    assert_eq!(other.lines, 6);
    // SAFETY: the statistics of the case
    unsafe { git_code_stats_free(s) };
}

fn put(top: &Path, rel: &str, data: &[u8]) {
    let full = top.join(rel);
    std::fs::create_dir_all(full.parent().unwrap()).unwrap();
    std::fs::write(full, data).unwrap();
}

/// Commit every path of the index (with paths added first)
fn commit_all(repo: *mut c_void, paths: &[&str]) {
    // SAFETY: a repository; the objects made are freed here
    unsafe {
        let mut index = null_mut();
        assert_eq!(git_repository_index(&mut index, repo), 0);
        for p in paths {
            let c = cstr(p);
            assert_eq!(git_index_add_bypath(index, c.as_ptr()), 0);
        }
        assert_eq!(git_index_write(index), 0);
        let (mut tree_id, mut commit_id): (Oid, Oid) = ([0; 64], [0; 64]);
        assert_eq!(git_index_write_tree(&mut tree_id, index), 0);
        let mut tree = null_mut();
        assert_eq!(git_tree_lookup(&mut tree, repo, &tree_id), 0);
        let mut sig = null_mut();
        assert_eq!(git_signature_new(&mut sig, c"Ada".as_ptr(), c"ada@example.org".as_ptr(), 1794787200, 0), 0);
        assert_eq!(git_commit_create(&mut commit_id, repo, c"HEAD".as_ptr(), sig, sig, null(), c"files".as_ptr(), tree, 0, null()), 0);
        git_signature_free(sig);
        git_tree_free(tree);
        git_index_free(index);
    }
}

fn stats_read(dir: &str, unless: *const c_char, unchanged: *mut glib::ffi::gboolean, cancel: *mut c_void) -> *mut GitCodeStats {
    let d = cstr(dir);
    // SAFETY: a C string, NULL or a tree id, NULL or a location, NULL or a
    // GCancellable
    unsafe { git_code_stats_read(d.as_ptr(), unless, unchanged, cancel) }
}

fn read() {
    // SAFETY (the calls of the case): libgit2 initialized for the case; the
    // repository and statistics of the case
    unsafe {
        git_libgit2_init();
        let dir = tmp_dir("git-code-stats-XXXXXX");
        let d = dir.to_str().unwrap();
        let mut repo = null_mut();
        let dc = cstr(d);
        assert_eq!(git_repository_init(&mut repo, dc.as_ptr(), 0), 0);

        // Without commits: empty
        let mut unchanged: glib::ffi::gboolean = 1;
        let empty = stats_read(d, null(), &mut unchanged, null_mut());
        assert!(!empty.is_null());
        assert!(unchanged == 0);
        assert_eq!((*empty).files, 0);
        assert!((*empty).tree.is_null());
        git_code_stats_free(empty);

        put(&dir, ".gitattributes", &b"gen/*.c linguist-generated\n"[..27]);
        put(&dir, "src/main.c", &b"int main(void) {\n\n    return 0;\n}\n"[..34]);
        put(&dir, "gen/table.c", &b"int t[] = {1};\n"[..15]);
        put(&dir, "img.bin", &b"a\0b"[..3]);
        put(&dir, "untracked.c", &b"int u;\n"[..7]);
        commit_all(repo, &[".gitattributes", "src/main.c", "gen/table.c", "img.bin"]);

        let s = stats_read(d, null(), &mut unchanged, null_mut());
        assert!(!s.is_null());
        assert!(unchanged == 0);
        assert!(!(*s).tree.is_null());
        // src/main.c and .gitattributes (no known language); not the untracked file
        assert_eq!((*s).files, 2);
        assert_eq!((*s).generated, 1);
        assert_eq!((*s).binary, 1);
        let c = g_hash_table_lookup((*s).by_name.cast(), c"C".as_ptr().cast()) as *const GitLangStats;
        assert!(!c.is_null());
        assert_eq!((*c).files, 1);
        assert_eq!((*c).lines, 4);
        assert_eq!((*c).nonblank, 3);

        // The same tree again: not read
        let again = stats_read(d, (*s).tree, &mut unchanged, null_mut());
        assert!(again.is_null());
        assert!(unchanged != 0);
        git_code_stats_free(s);

        // Cancelled: NULL
        let cancel = gio::g_cancellable_new();
        gio::g_cancellable_cancel(cancel);
        assert!(stats_read(d, null(), &mut unchanged, cancel.cast()).is_null());
        assert!(unchanged == 0);
        glib::gobject_ffi::g_object_unref(cancel.cast());

        assert!(stats_read("/nonexistent/repository", null(), null_mut(), null_mut()).is_null());

        git_repository_free(repo);
        std::fs::remove_dir_all(&dir).unwrap();
        git_libgit2_shutdown();
    }
}
