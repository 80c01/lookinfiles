//! git_utils. Each case works in a fresh temporary directory; repositories
//! are made with libgit2 (no git program needed).

use crate::support::{borrowed, cstr, owned, tmp_dir, Suite};
use glib::ffi as gffi;
use lookin::git::git_log::{git_log_words, git_read_log};
use lookin::git::git_utils::*;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "git_utils",
    display: false,
    cases: &[
        ("root_outside_repo", || with_fixture(root_outside_repo)),
        ("root_from_subdir", || with_fixture(root_from_subdir)),
        ("relative_path", || with_fixture(relative_path)),
        ("resolve_dir", || with_fixture(resolve_dir)),
        ("read_branch", || with_fixture(read_branch)),
        ("read_ahead_behind", || with_fixture(read_ahead_behind)),
        ("scan_statuses", || with_fixture(scan_statuses)),
        ("read_head_blob", || with_fixture(read_head_blob)),
        ("read_log", || with_fixture(read_log)),
        ("log_words", log_words),
        ("read_log_filtered", || with_fixture(read_log_filtered)),
        ("read_log_path", || with_fixture(read_log_path)),
        ("show_commit", || with_fixture(show_commit)),
        ("list_files", || with_fixture(list_files)),
        ("relative_date", relative_date),
        ("list_branches", || with_fixture(list_branches)),
        ("checkout_branch", || with_fixture(checkout_branch)),
    ],
    init: Some(init),
    ..Suite::BASE
};

// libgit2 (git2.h); a git_oid in a buffer large enough for any hash
type Oid = [u8; 64];

extern "C" {
    fn git_libgit2_init() -> c_int;
    fn git_repository_init(out: *mut *mut c_void, path: *const c_char, is_bare: c_uint) -> c_int;
    fn git_repository_free(repo: *mut c_void);
    fn git_repository_index(out: *mut *mut c_void, repo: *mut c_void) -> c_int;
    fn git_repository_head(out: *mut *mut c_void, repo: *mut c_void) -> c_int;
    fn git_repository_set_head(repo: *mut c_void, refname: *const c_char) -> c_int;
    fn git_index_add_bypath(index: *mut c_void, path: *const c_char) -> c_int;
    fn git_index_write(index: *mut c_void) -> c_int;
    fn git_index_write_tree(out: *mut Oid, index: *mut c_void) -> c_int;
    fn git_index_free(index: *mut c_void);
    fn git_tree_lookup(out: *mut *mut c_void, repo: *mut c_void, id: *const Oid) -> c_int;
    fn git_tree_free(tree: *mut c_void);
    fn git_signature_new(out: *mut *mut c_void, name: *const c_char, email: *const c_char, time: i64, offset: c_int) -> c_int;
    fn git_signature_free(sig: *mut c_void);
    fn git_reference_name_to_id(out: *mut Oid, repo: *mut c_void, name: *const c_char) -> c_int;
    fn git_reference_target(r: *const c_void) -> *const Oid;
    fn git_reference_name(r: *const c_void) -> *const c_char;
    fn git_reference_create(out: *mut *mut c_void, repo: *mut c_void, name: *const c_char, id: *const Oid, force: c_int, log_message: *const c_char) -> c_int;
    fn git_reference_free(r: *mut c_void);
    fn git_commit_lookup(out: *mut *mut c_void, repo: *mut c_void, id: *const Oid) -> c_int;
    fn git_commit_create(
        id: *mut Oid,
        repo: *mut c_void,
        update_ref: *const c_char,
        author: *const c_void,
        committer: *const c_void,
        message_encoding: *const c_char,
        message: *const c_char,
        tree: *const c_void,
        parent_count: usize,
        parents: *const *const c_void,
    ) -> c_int;
    fn git_commit_free(commit: *mut c_void);
    fn git_remote_create(out: *mut *mut c_void, repo: *mut c_void, name: *const c_char, url: *const c_char) -> c_int;
    fn git_remote_free(remote: *mut c_void);
    fn git_branch_set_upstream(branch: *mut c_void, upstream_name: *const c_char) -> c_int;
    fn git_branch_create(out: *mut *mut c_void, repo: *mut c_void, name: *const c_char, target: *const c_void, force: c_int) -> c_int;
}

fn init() {
    // SAFETY: plain libgit2 call (main() of the C test)
    unsafe { git_libgit2_init() };
}

struct Fixture {
    /// canonical temporary directory
    dir: String,
}

fn canonicalize(rel: &str, base: Option<&str>) -> String {
    let (r, b) = (cstr(rel), base.map(cstr));
    // SAFETY: C strings; the path owned
    unsafe { owned(gffi::g_canonicalize_filename(r.as_ptr(), b.as_ref().map_or(null(), |b| b.as_ptr()))) }.unwrap()
}

fn with_fixture(f: fn(&Fixture)) {
    let tmp = tmp_dir("git_utils_test_XXXXXX");
    let fx = Fixture { dir: canonicalize(tmp.to_str().unwrap(), None) };
    f(&fx);
    remove_tree(Path::new(&fx.dir));
}

fn remove_tree(path: &Path) -> bool {
    let meta = std::fs::symlink_metadata(path);
    if meta.as_ref().is_ok_and(|m| m.is_dir()) {
        if let Ok(rd) = std::fs::read_dir(path) {
            for e in rd.flatten() {
                remove_tree(&e.path());
            }
        }
        return std::fs::remove_dir(path).is_ok();
    }
    std::fs::remove_file(path).is_ok()
}

/// Create dir/<rel> (and parents) with the given contents; None contents =
/// directory. Returns the canonical path (native separators, as the code
/// under test builds them).
fn make_path(fx: &Fixture, rel: &str, contents: Option<&str>) -> String {
    let path = canonicalize(rel, Some(&fx.dir));
    match contents {
        None => assert!(std::fs::create_dir_all(&path).is_ok()),
        Some(c) => {
            assert!(std::fs::create_dir_all(Path::new(&path).parent().unwrap()).is_ok());
            assert!(std::fs::write(&path, c).is_ok());
        }
    }
    path
}

fn build(parts: &[&str]) -> String {
    let mut p = PathBuf::new();
    for x in parts {
        p.push(x);
    }
    p.to_str().unwrap().to_owned()
}

fn call(f: unsafe extern "C" fn(*const c_char) -> *mut c_char, arg: Option<&str>) -> Option<String> {
    let c = arg.map(cstr);
    // SAFETY: NULL or a C string; the result owned
    unsafe { owned(f(c.as_ref().map_or(null(), |c| c.as_ptr()))) }
}

fn root_outside_repo(fx: &Fixture) {
    let sub = make_path(fx, "plain/sub", None);
    // The temporary directory itself may live inside a repository on some
    // machines: only check that no root is found below fx->dir.
    let root = call(find_git_root, Some(&sub));
    assert!(root.as_ref().is_none_or(|r| !r.starts_with(&fx.dir)));
    assert!(call(find_git_root, None).is_none());
    assert!(call(find_git_root, Some("")).is_none());
}

fn root_from_subdir(fx: &Fixture) {
    make_path(fx, "repo/.git", None);
    let sub = make_path(fx, "repo/src/deep", None);
    let expected = build(&[&fx.dir, "repo"]);
    assert_eq!(call(find_git_root, Some(&sub)), Some(expected.clone()));

    // Paths inside .git itself are not treated as part of the working tree
    let inside = build(&[&expected, ".git", "objects"]);
    assert!(call(find_git_root, Some(&inside)).is_none());
}

fn relative_path(fx: &Fixture) {
    make_path(fx, "repo/.git", None);
    let file = make_path(fx, "repo/src/main.c", Some("int main;\n"));
    assert_eq!(call(git_relative_path, Some(&file)).as_deref(), Some("src/main.c"));

    let dir = build(&[&fx.dir, "repo", "src"]);
    assert_eq!(call(git_relative_path, Some(&dir)).as_deref(), Some("src"));

    let root = build(&[&fx.dir, "repo"]);
    assert_eq!(call(git_relative_path, Some(&root)).as_deref(), Some("."));

    // A file not saved yet: its folder decides
    let unsaved = build(&[&fx.dir, "repo", "src", "new.c"]);
    assert_eq!(call(git_relative_path, Some(&unsaved)).as_deref(), Some("src/new.c"));

    #[cfg(unix)]
    {
        // '\\' is a file name character there, not a separator
        let odd = make_path(fx, "repo/src/a\\b.c", Some("x\n"));
        assert_eq!(call(git_relative_path, Some(&odd)).as_deref(), Some("src/a\\b.c"));
    }

    let outside = make_path(fx, "plain/notes.txt", Some("x\n"));
    let rel = call(git_relative_path, Some(&outside));
    assert!(rel.as_ref().is_none_or(|r| !r.starts_with("plain")));

    assert!(call(git_relative_path, None).is_none());
    assert!(call(git_relative_path, Some("relative/path.c")).is_none());
}

fn resolve_dir(fx: &Fixture) {
    let repo = make_path(fx, "repo", None);
    make_path(fx, "repo/.git", None);
    assert_eq!(call(git_resolve_dir, Some(&repo)), Some(build(&[&repo, ".git"])));

    // Worktree / submodule: ".git" file pointing elsewhere (relative path)
    let wt = make_path(fx, "wt", None);
    make_path(fx, "wt/.git", Some("gitdir: ../repo/.git/worktrees/wt\n"));
    assert_eq!(call(git_resolve_dir, Some(&wt)), Some(build(&[&wt, "../repo/.git/worktrees/wt"])));

    assert!(call(git_resolve_dir, None).is_none());
}

fn read_branch(fx: &Fixture) {
    let head = make_path(fx, "repo/.git/HEAD", Some("ref: refs/heads/feature/x\n"));
    let repo = build(&[&fx.dir, "repo"]);
    assert_eq!(call(git_read_branch, Some(&repo)).as_deref(), Some("feature/x"));

    // Detached HEAD: short SHA
    assert!(std::fs::write(&head, "0123456789abcdef0123456789abcdef01234567\n").is_ok());
    assert_eq!(call(git_read_branch, Some(&repo)).as_deref(), Some("0123456"));
}

/// A new repository with a work tree at dir
fn repo_init(dir: &str) -> *mut c_void {
    let d = cstr(dir);
    let mut repo = null_mut();
    // SAFETY: libgit2 initialized, a C string
    assert_eq!(unsafe { git_repository_init(&mut repo, d.as_ptr(), 0) }, 0);
    repo
}

/// Stage rel (relative to the work tree)
fn repo_add(repo: *mut c_void, rel: &str) {
    let r = cstr(rel);
    // SAFETY: a repository; the index is freed
    unsafe {
        let mut index = null_mut();
        assert_eq!(git_repository_index(&mut index, repo), 0);
        assert_eq!(git_index_add_bypath(index, r.as_ptr()), 0);
        assert_eq!(git_index_write(index), 0);
        git_index_free(index);
    }
}

/// Commit the index on HEAD, made seconds_ago before now
fn repo_commit(repo: *mut c_void, message: &str, seconds_ago: i64) {
    let m = cstr(message);
    // SAFETY: a repository; the objects looked up are freed here
    unsafe {
        let mut index = null_mut();
        let mut tree_id = [0u8; 64];
        let mut commit_id = [0u8; 64];
        let mut parent_id = [0u8; 64];
        let mut tree = null_mut();
        let mut parent: *mut c_void = null_mut();
        let mut sig = null_mut();
        assert_eq!(git_repository_index(&mut index, repo), 0);
        assert_eq!(git_index_write_tree(&mut tree_id, index), 0);
        git_index_free(index);
        assert_eq!(git_tree_lookup(&mut tree, repo, &tree_id), 0);
        let when = gffi::g_get_real_time() / 1_000_000 - seconds_ago;
        assert_eq!(git_signature_new(&mut sig, c"Ada".as_ptr(), c"ada@example.org".as_ptr(), when, 60), 0);
        if git_reference_name_to_id(&mut parent_id, repo, c"HEAD".as_ptr()) == 0 {
            assert_eq!(git_commit_lookup(&mut parent, repo, &parent_id), 0);
        }
        let parents: [*const c_void; 1] = [parent];
        let n = if parent.is_null() { 0 } else { 1 };
        assert_eq!(
            git_commit_create(&mut commit_id, repo, c"HEAD".as_ptr(), sig, sig, null(), m.as_ptr(), tree, n, parents.as_ptr()),
            0
        );
        git_commit_free(parent);
        git_signature_free(sig);
        git_tree_free(tree);
    }
}

fn ahead_behind(dir: Option<&str>, ahead: &mut c_uint, behind: &mut c_uint) -> bool {
    let d = dir.map(cstr);
    // SAFETY: NULL or a C string, the counts written
    unsafe { git_read_ahead_behind(d.as_ref().map_or(null(), |d| d.as_ptr()), ahead, behind) != 0 }
}

fn read_ahead_behind(fx: &Fixture) {
    let (mut ahead, mut behind): (c_uint, c_uint) = (99, 99);

    // Outside repo or NULL
    assert!(!ahead_behind(None, &mut ahead, &mut behind));
    assert_eq!(ahead, 0);
    assert_eq!(behind, 0);

    let plain = make_path(fx, "plain", None);
    assert!(!ahead_behind(Some(&plain), &mut ahead, &mut behind));

    // Repo without upstream
    let repo_dir = make_path(fx, "repo", None);
    let repo = repo_init(&repo_dir);
    make_path(fx, "repo/file.txt", Some("initial\n"));
    repo_add(repo, "file.txt");
    repo_commit(repo, "commit 1", 100);

    assert!(!ahead_behind(Some(&repo_dir), &mut ahead, &mut behind));
    assert_eq!(ahead, 0);
    assert_eq!(behind, 0);

    // Set up an upstream tracking branch
    // SAFETY: the repository; the objects made are freed
    unsafe {
        let mut head_ref = null_mut();
        assert_eq!(git_repository_head(&mut head_ref, repo), 0);
        let head_oid = git_reference_target(head_ref);

        let mut remote = null_mut();
        assert_eq!(git_remote_create(&mut remote, repo, c"origin".as_ptr(), c"https://example.invalid/repo.git".as_ptr()), 0);
        git_remote_free(remote);

        let mut upstream_ref = null_mut();
        assert_eq!(
            git_reference_create(&mut upstream_ref, repo, c"refs/remotes/origin/main".as_ptr(), head_oid, 1, c"create remote ref".as_ptr()),
            0
        );
        git_reference_free(upstream_ref);

        assert_eq!(git_branch_set_upstream(head_ref, c"origin/main".as_ptr()), 0);
        git_reference_free(head_ref);
    }

    // Clean and in sync with upstream
    assert!(ahead_behind(Some(&repo_dir), &mut ahead, &mut behind));
    assert_eq!(ahead, 0);
    assert_eq!(behind, 0);

    // One commit ahead
    make_path(fx, "repo/file.txt", Some("second\n"));
    repo_add(repo, "file.txt");
    repo_commit(repo, "commit 2", 50);

    assert!(ahead_behind(Some(&repo_dir), &mut ahead, &mut behind));
    assert_eq!(ahead, 1);
    assert_eq!(behind, 0);

    // Also works when given a subdirectory of the repo
    let sub = make_path(fx, "repo/subdir", None);
    assert!(ahead_behind(Some(&sub), &mut ahead, &mut behind));
    assert_eq!(ahead, 1);
    assert_eq!(behind, 0);

    // SAFETY: the repository opened above
    unsafe { git_repository_free(repo) };
}

fn scan_statuses(fx: &Fixture) {
    let repo_dir = make_path(fx, "repo", None);
    let repo = repo_init(&repo_dir);
    make_path(fx, "repo/kept.txt", Some("a\n"));
    make_path(fx, "repo/staged.txt", Some("b\n"));
    repo_add(repo, "kept.txt");
    repo_commit(repo, "first", 60);
    repo_add(repo, "staged.txt");
    let file = make_path(fx, "repo/dir/new.txt", Some("hello\n"));
    let kept = make_path(fx, "repo/kept.txt", Some("changed\n"));

    let d = cstr(&repo_dir);
    // SAFETY: a C string; the table destroyed here
    unsafe {
        let st: *mut gffi::GHashTable = scan_git_statuses(d.as_ptr()).cast();
        assert!(!st.is_null());
        let lookup = |k: &str| {
            let c = cstr(k);
            borrowed(gffi::g_hash_table_lookup(st, c.as_ptr().cast()) as *const c_char)
        };
        let badge = lookup(&file);
        assert!(badge.is_some());
        assert!(badge.unwrap().contains(">U<")); // untracked
        let dir = build(&[&repo_dir, "dir"]);
        assert!(lookup(&dir).unwrap().contains(">U<")); // rolled up
        assert!(lookup(&kept).unwrap().contains(">M<"));
        let staged = build(&[&repo_dir, "staged.txt"]);
        assert!(lookup(&staged).unwrap().contains(">A<"));
        gffi::g_hash_table_destroy(st);
        git_repository_free(repo);
    }
}

fn head_blob(path: &str, len: &mut usize) -> Option<Vec<u8>> {
    let p = cstr(path);
    // SAFETY: a C string, the length written; the blob of len bytes owned
    unsafe {
        let b = git_read_head_blob(p.as_ptr(), len);
        if b.is_null() {
            return None;
        }
        let v = CStr::from_ptr(b).to_bytes().to_vec();
        gffi::g_free(b.cast());
        Some(v)
    }
}

fn read_head_blob(fx: &Fixture) {
    let repo_dir = make_path(fx, "repo", None);
    let repo = repo_init(&repo_dir);
    let file = make_path(fx, "repo/dir/a.txt", Some("one\n"));
    let mut len: usize = 99;
    assert!(head_blob(&file, &mut len).is_none()); // no commit yet
    assert_eq!(len, 0);

    repo_add(repo, "dir/a.txt");
    repo_commit(repo, "c", 0);
    assert!(std::fs::write(&file, "two\n").is_ok());

    let blob = head_blob(&file, &mut len);
    assert_eq!(blob.as_deref(), Some(&b"one\n"[..])); // committed version, not the file on disk
    assert_eq!(len, 4);

    let untracked = make_path(fx, "repo/dir/b.txt", Some("x\n"));
    assert!(head_blob(&untracked, &mut len).is_none());

    let outside = make_path(fx, "c.txt", Some("x\n"));
    assert!(head_blob(&outside, &mut len).is_none());

    // SAFETY: the repository opened above
    unsafe { git_repository_free(repo) };
}

/// GitCommitInfo of a log
fn info<'a>(log: *mut gffi::GPtrArray, i: usize) -> &'a GitCommitInfo {
    // SAFETY: an index of a log of GitCommitInfo
    unsafe { &*(*(*log).pdata.add(i) as *const GitCommitInfo) }
}

fn text<'a>(p: *mut c_char) -> &'a str {
    // SAFETY: a string of a live GitCommitInfo
    unsafe { borrowed(p) }.unwrap()
}

/// git_read_log() on dir: skip, max, words, path, all branches, more
fn read_log_of(dir: &str, skip: c_uint, max: c_uint, words: *mut *mut c_char, path: Option<&str>, all: bool, more: Option<&mut gffi::gboolean>) -> *mut gffi::GPtrArray {
    let d = cstr(dir);
    let p = path.map(cstr);
    // SAFETY: C strings or NULL, a vector or NULL, NULL or the flag written
    unsafe {
        git_read_log(
            d.as_ptr(),
            skip,
            max,
            words,
            p.as_ref().map_or(null(), |p| p.as_ptr()),
            all as c_int,
            null_mut(),
            more.map_or(null_mut(), |m| m as *mut gffi::gboolean),
        )
        .cast()
    }
}

fn len(log: *mut gffi::GPtrArray) -> c_uint {
    // SAFETY: a live array
    unsafe { (*log).len }
}

fn unref(log: *mut gffi::GPtrArray) {
    // SAFETY: an array owned by the case
    unsafe { gffi::g_ptr_array_unref(log) };
}

fn read_log(fx: &Fixture) {
    let repo_dir = make_path(fx, "repo", None);
    let repo = repo_init(&repo_dir);

    let log = read_log_of(&repo_dir, 0, 10, null_mut(), None, false, None);
    assert!(!log.is_null());
    assert_eq!(len(log), 0); // no commit yet
    unref(log);

    make_path(fx, "repo/a.txt", Some("1\n"));
    repo_add(repo, "a.txt");
    repo_commit(repo, "First commit\n\nBody", 3 * 86400);
    make_path(fx, "repo/a.txt", Some("2\n"));
    repo_add(repo, "a.txt");
    repo_commit(repo, "Second\ncommit", 120);

    let log = read_log_of(&repo_dir, 0, 10, null_mut(), None, false, None);
    assert_eq!(len(log), 2);
    let newest = info(log, 0);
    assert_eq!(text(newest.subject), "Second commit"); // first paragraph on one line
    assert_eq!(text(newest.author), "Ada");
    assert_eq!(text(newest.date), "2 minutes ago");
    // SAFETY: plain GLib call
    let now = unsafe { gffi::g_get_real_time() } / 1_000_000;
    assert!(newest.time >= now - 125); // committed 120 s ago
    assert!(newest.time <= now - 115);
    assert_eq!(text(newest.hash).len(), 40);
    assert!(text(newest.hash).starts_with(text(newest.short_hash)));
    let oldest = info(log, 1);
    assert_eq!(text(oldest.subject), "First commit");
    assert_eq!(text(oldest.message), "First commit\n\nBody"); // whole, no trailing line break
    assert_eq!(text(oldest.date), "3 days ago");
    // SAFETY: the vectors of live infos
    unsafe {
        assert_eq!(gffi::g_strv_length(newest.parents), 1); // its parent: the oldest
        assert_eq!(text(*newest.parents), text(oldest.hash));
        assert_eq!(gffi::g_strv_length(oldest.parents), 0); // a root
    }
    unref(log);

    let log = read_log_of(&repo_dir, 0, 1, null_mut(), None, false, None);
    assert_eq!(len(log), 1);
    unref(log);

    // A commit on another branch: only with all_branches, newest first
    // SAFETY: the repository; the references are freed
    unsafe {
        let mut head = null_mut();
        assert_eq!(git_repository_head(&mut head, repo), 0);
        let main_ref = std::ffi::CString::from(CStr::from_ptr(git_reference_name(head)));
        let mut side = null_mut();
        assert_eq!(git_reference_create(&mut side, repo, c"refs/heads/side".as_ptr(), git_reference_target(head), 0, null()), 0);
        git_reference_free(side);
        git_reference_free(head);
        assert_eq!(git_repository_set_head(repo, c"refs/heads/side".as_ptr()), 0);
        repo_commit(repo, "On the side", 60);
        assert_eq!(git_repository_set_head(repo, main_ref.as_ptr()), 0);
    }
    let log = read_log_of(&repo_dir, 0, 10, null_mut(), None, false, None);
    assert_eq!(len(log), 2);
    unref(log);
    let log = read_log_of(&repo_dir, 0, 10, null_mut(), None, true, None);
    assert_eq!(len(log), 3);
    assert_eq!(text(info(log, 0).subject), "On the side");
    unref(log);

    let plain = make_path(fx, "plain", None);
    assert!(read_log_of(&plain, 0, 10, null_mut(), None, false, None).is_null());
    // SAFETY: the repository opened above
    unsafe { git_repository_free(repo) };
}

fn words_of(t: Option<&str>) -> *mut *mut c_char {
    let c = t.map(cstr);
    // SAFETY: NULL or a C string; the vector the caller's
    unsafe { git_log_words(c.as_ref().map_or(null(), |c| c.as_ptr())) }
}

fn strfreev(v: *mut *mut c_char) {
    // SAFETY: a vector owned by the case
    unsafe { gffi::g_strfreev(v) };
}

fn log_words() {
    assert!(words_of(None).is_null());
    assert!(words_of(Some("  \t ")).is_null());
    let w = words_of(Some("  Fix\tÉTÉ  bug "));
    // SAFETY: a vector of 3 strings
    unsafe {
        assert_eq!(gffi::g_strv_length(w), 3);
        assert_eq!(text(*w), "fix");
        assert_eq!(text(*w.add(1)), "été");
        assert_eq!(text(*w.add(2)), "bug");
    }
    strfreev(w);
}

/// Kept commits of log, newest first, as "subject|subject"
fn log_subjects(log: *mut gffi::GPtrArray) -> String {
    (0..len(log) as usize).map(|i| text(info(log, i).subject)).collect::<Vec<_>>().join("|")
}

fn read_log_filtered(fx: &Fixture) {
    let repo_dir = make_path(fx, "repo", None);
    let repo = repo_init(&repo_dir);
    let messages = ["Add the parser", "Fix a crash\n\nIn the Parser body", "Speed up the lexer", "Fix the lexer"];
    for (i, m) in messages.iter().enumerate() {
        make_path(fx, "repo/a.txt", Some(&format!("{i}\n")));
        repo_add(repo, "a.txt");
        repo_commit(repo, m, (10 - i as i64) * 60);
    }

    let mut more: gffi::gboolean = 1;
    let words = words_of(Some("PARSER"));
    let log = read_log_of(&repo_dir, 0, 10, words, None, false, Some(&mut more));
    assert_eq!(log_subjects(log), "Fix a crash|Add the parser"); // the body counts, any case
    assert_eq!(more, 0);
    unref(log);
    strfreev(words);

    let words = words_of(Some("fix lexer"));
    let log = read_log_of(&repo_dir, 0, 10, words, None, false, None);
    assert_eq!(log_subjects(log), "Fix the lexer"); // every word
    unref(log);
    strfreev(words);

    let words = words_of(Some("ada@example"));
    let log = read_log_of(&repo_dir, 0, 2, words, None, false, Some(&mut more));
    assert_eq!(len(log), 2); // the author's email, limited to max
    assert!(more != 0);
    let by_hash = words_of(Some(text(info(log, 1).short_hash)));
    unref(log);
    strfreev(words);
    let log = read_log_of(&repo_dir, 0, 10, by_hash, None, false, None);
    assert_eq!(log_subjects(log), "Speed up the lexer"); // the hash
    unref(log);
    strfreev(by_hash);

    // Page by page: skip counts the commits kept, not those walked
    let log = read_log_of(&repo_dir, 1, 2, null_mut(), None, false, Some(&mut more));
    assert_eq!(log_subjects(log), "Speed up the lexer|Fix a crash");
    assert!(more != 0);
    unref(log);
    let log = read_log_of(&repo_dir, 3, 2, null_mut(), None, false, Some(&mut more));
    assert_eq!(log_subjects(log), "Add the parser");
    assert_eq!(more, 0);
    unref(log);
    let words = words_of(Some("fix"));
    let log = read_log_of(&repo_dir, 1, 10, words, None, false, None);
    assert_eq!(log_subjects(log), "Fix a crash");
    unref(log);
    strfreev(words);

    let words = words_of(Some("nothing-like-this"));
    let log = read_log_of(&repo_dir, 0, 10, words, None, false, Some(&mut more));
    assert_eq!(len(log), 0);
    assert_eq!(more, 0);
    unref(log);
    strfreev(words);

    // SAFETY: the repository opened above
    unsafe { git_repository_free(repo) };
}

/// With a path, only the commits that changed it (a file or a folder)
fn read_log_path(fx: &Fixture) {
    let repo_dir = make_path(fx, "repo", None);
    let repo = repo_init(&repo_dir);
    make_path(fx, "repo/a.txt", Some("1\n"));
    make_path(fx, "repo/src/b.c", Some("1\n"));
    repo_add(repo, "a.txt");
    repo_add(repo, "src/b.c");
    repo_commit(repo, "both", 300);
    make_path(fx, "repo/a.txt", Some("2\n"));
    repo_add(repo, "a.txt");
    repo_commit(repo, "a only", 200);
    make_path(fx, "repo/src/b.c", Some("2\n"));
    repo_add(repo, "src/b.c");
    repo_commit(repo, "b only", 100);

    let log = read_log_of(&repo_dir, 0, 10, null_mut(), Some("a.txt"), false, None);
    assert_eq!(log_subjects(log), "a only|both");
    unref(log);

    let log = read_log_of(&repo_dir, 0, 10, null_mut(), Some("src"), false, None);
    assert_eq!(log_subjects(log), "b only|both");
    unref(log);

    let words = words_of(Some("only"));
    let mut more: gffi::gboolean = 1;
    let log = read_log_of(&repo_dir, 0, 10, words, Some("src/b.c"), false, Some(&mut more));
    assert_eq!(log_subjects(log), "b only");
    assert_eq!(more, 0);
    unref(log);
    strfreev(words);

    let log = read_log_of(&repo_dir, 0, 10, null_mut(), Some("missing.txt"), false, None);
    assert_eq!(len(log), 0);
    unref(log);

    // SAFETY: the repository opened above
    unsafe { git_repository_free(repo) };
}

fn show(dir: &str, rev: &str) -> Option<String> {
    let (d, r) = (cstr(dir), cstr(rev));
    // SAFETY: C strings; the text owned
    unsafe { owned(git_show_commit(d.as_ptr(), r.as_ptr())) }
}

fn show_commit(fx: &Fixture) {
    let repo_dir = make_path(fx, "repo", None);
    let repo = repo_init(&repo_dir);
    make_path(fx, "repo/a.txt", Some("one\ntwo\n"));
    repo_add(repo, "a.txt");
    repo_commit(repo, "Add a", 0);
    make_path(fx, "repo/a.txt", Some("one\nthree\n"));
    repo_add(repo, "a.txt");
    repo_commit(repo, "Change a\n\nWhy it changed.", 0);

    let log = read_log_of(&repo_dir, 0, 1, null_mut(), None, false, None);
    let hash = text(info(log, 0).hash).to_owned();
    let t = show(&repo_dir, &hash).unwrap();
    assert!(t.starts_with(&format!("commit {hash}\nAuthor: Ada <ada@example.org>\nDate:   ")));
    assert!(t.contains(" +0100\n\n    Change a\n    \n    Why it changed.\n---\n"));
    assert!(t.contains(" a.txt | 2 +-\n 1 file changed, 1 insertion(+), 1 deletion(-)\n\n"));
    assert!(t.contains("diff --git a/a.txt b/a.txt\n"));
    assert!(t.contains("\n-two\n+three\n"));

    // Root commit: everything added
    let t = show(&repo_dir, "HEAD~1").unwrap();
    assert!(t.contains(" 1 file changed, 2 insertions(+)\n"));

    assert!(show(&repo_dir, "0000000000000000000000000000000000000000").is_none());
    unref(log);
    // SAFETY: the repository opened above
    unsafe { git_repository_free(repo) };
}

unsafe extern "C" fn collect(rel: *const c_char, data: *mut c_void) -> gffi::gboolean {
    // SAFETY: the Vec given, alive during the call; a C string
    unsafe { (*(data as *mut Vec<String>)).push(borrowed(rel).unwrap().to_owned()) };
    gffi::GTRUE
}

unsafe extern "C" fn stop_at_first(_rel: *const c_char, data: *mut c_void) -> gffi::gboolean {
    // SAFETY: the counter given
    unsafe { *(data as *mut c_uint) += 1 };
    gffi::GFALSE
}

fn has(files: &[String], rel: &str) -> bool {
    files.iter().any(|f| f == rel)
}

fn list_files(fx: &Fixture) {
    let repo_dir = make_path(fx, "repo", None);
    let repo = repo_init(&repo_dir);
    make_path(fx, "repo/.gitignore", Some("*.o\n"));
    make_path(fx, "repo/src/main.c", Some("int main;\n"));
    repo_add(repo, ".gitignore");
    repo_add(repo, "src/main.c");
    repo_commit(repo, "c", 0);
    make_path(fx, "repo/src/util.c", Some("\n")); // untracked
    make_path(fx, "repo/src/main.o", Some("\n")); // ignored

    let d = cstr(&repo_dir);
    let mut files: Vec<String> = Vec::new();
    // SAFETY: a C string; the callbacks' data alive during the calls
    unsafe {
        assert!(git_list_files(d.as_ptr(), 0, collect, (&mut files as *mut Vec<String>).cast()) != 0);
        assert_eq!(files.len(), 3);
        assert!(has(&files, ".gitignore") && has(&files, "src/main.c") && has(&files, "src/util.c"));
        files.clear();

        assert!(git_list_files(d.as_ptr(), 1, collect, (&mut files as *mut Vec<String>).cast()) != 0);
        assert_eq!(files.len(), 4);
        assert!(has(&files, "src/main.o"));

        let mut calls: c_uint = 0;
        assert!(git_list_files(d.as_ptr(), 0, stop_at_first, (&mut calls as *mut c_uint).cast()) != 0);
        assert_eq!(calls, 1);

        let sub = cstr(&build(&[&repo_dir, "src"]));
        assert!(git_list_files(sub.as_ptr(), 0, collect, null_mut()) == 0); // not the top of the work tree
        git_repository_free(repo);
    }
}

fn relative_date() {
    const CASES: [(i64, &str); 13] = [
        (-5, "in the future"),
        (1, "1 second ago"),
        (89, "89 seconds ago"),
        (90, "2 minutes ago"),
        (3600, "60 minutes ago"),
        (5400, "2 hours ago"),
        (35 * 3600, "35 hours ago"),
        (2 * 86400, "2 days ago"),
        (20 * 86400, "3 weeks ago"),
        (100 * 86400, "3 months ago"),
        (365 * 86400, "1 year ago"),
        (430 * 86400, "1 year, 2 months ago"),
        (3000 * 86400, "8 years ago"),
    ];
    for (seconds, want) in CASES {
        // SAFETY: the text owned
        assert_eq!(unsafe { owned(git_relative_date(seconds)) }.as_deref(), Some(want));
    }
}

/// Branches feature-b, feature-a... made at HEAD
fn branches_at_head(repo: *mut c_void, names: &[&CStr]) {
    // SAFETY: the repository; the objects are freed
    unsafe {
        let mut head_ref = null_mut();
        assert_eq!(git_repository_head(&mut head_ref, repo), 0);
        let head_oid = git_reference_target(head_ref);
        let mut target_commit = null_mut();
        assert_eq!(git_commit_lookup(&mut target_commit, repo, head_oid), 0);
        for n in names {
            let mut b = null_mut();
            assert_eq!(git_branch_create(&mut b, repo, n.as_ptr(), target_commit, 0), 0);
            git_reference_free(b);
        }
        git_commit_free(target_commit);
        git_reference_free(head_ref);
    }
}

fn branch_info<'a>(a: *mut gffi::GPtrArray, i: usize) -> &'a GitBranchInfo {
    // SAFETY: an index of an array of GitBranchInfo
    unsafe { &*(*(*a).pdata.add(i) as *const GitBranchInfo) }
}

fn list_branches(fx: &Fixture) {
    let branches_of = |d: Option<&str>| -> *mut gffi::GPtrArray {
        let c = d.map(cstr);
        // SAFETY: NULL or a C string; the array the caller's
        unsafe { git_list_branches(c.as_ref().map_or(null(), |c| c.as_ptr())) }.cast()
    };
    assert!(branches_of(None).is_null());
    let plain = make_path(fx, "plain", None);
    assert!(branches_of(Some(&plain)).is_null());

    let repo_dir = make_path(fx, "repo", None);
    let repo = repo_init(&repo_dir);
    make_path(fx, "repo/f.txt", Some("content\n"));
    repo_add(repo, "f.txt");
    repo_commit(repo, "commit 1", 100);

    // Create branches: feature-b, feature-a
    branches_at_head(repo, &[c"feature-b", c"feature-a"]);

    let branches = branches_of(Some(&repo_dir));
    assert!(!branches.is_null());
    assert_eq!(len(branches), 3);

    // Current branch should be first with is_head == TRUE
    let b = branch_info(branches, 0);
    assert!(b.is_head != 0);
    assert!(b.is_remote == 0);

    // Next branches should be sorted alphabetically: feature-a, feature-b
    let b_next1 = branch_info(branches, 1);
    let b_next2 = branch_info(branches, 2);
    assert!(b_next1.is_head == 0);
    assert!(b_next2.is_head == 0);
    assert_eq!(text(b_next1.name), "feature-a");
    assert_eq!(text(b_next2.name), "feature-b");

    unref(branches);
    // SAFETY: the repository opened above
    unsafe { git_repository_free(repo) };
}

fn checkout(dir: Option<&str>, branch: &str, err: &mut Option<String>) -> bool {
    let d = dir.map(cstr);
    let b = cstr(branch);
    let mut e: *mut c_char = null_mut();
    // SAFETY: NULL or a C string, a C string, the message written
    let ok = unsafe { git_checkout_branch(d.as_ref().map_or(null(), |d| d.as_ptr()), b.as_ptr(), &mut e) } != 0;
    // SAFETY: NULL or a message owned
    *err = unsafe { owned(e) };
    ok
}

fn checkout_branch(fx: &Fixture) {
    let mut err: Option<String> = None;
    assert!(!checkout(None, "main", &mut err));
    assert!(err.is_some());

    let repo_dir = make_path(fx, "repo", None);
    let repo = repo_init(&repo_dir);
    make_path(fx, "repo/f.txt", Some("v1\n"));
    repo_add(repo, "f.txt");
    repo_commit(repo, "commit 1", 100);

    branches_at_head(repo, &[c"feature-x"]);

    // Checkout feature-x
    assert!(checkout(Some(&repo_dir), "feature-x", &mut err));
    assert!(err.is_none());

    assert_eq!(call(git_read_branch, Some(&repo_dir)).as_deref(), Some("feature-x"));

    // Checkout invalid branch fails
    assert!(!checkout(Some(&repo_dir), "nonexistent", &mut err));
    assert!(err.is_some());

    // SAFETY: the repository opened above
    unsafe { git_repository_free(repo) };
}
