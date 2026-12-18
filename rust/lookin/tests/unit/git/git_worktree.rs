//! git_worktree: each case works in a fresh temporary directory;
//! repositories are made with libgit2 (no git program needed).

use crate::support::{cstr, owned, tmp_dir, Suite};
use glib::ffi as gffi;
use lookin::git::git_worktree::*;
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::path::PathBuf;
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "git_worktree",
    display: false,
    cases: &[
        ("groups", groups),
        ("rename", rename),
        ("patch", patch),
        ("unborn", unborn),
        ("max", max),
        ("binary", binary),
        ("cancelled", cancelled),
        ("not_a_repo", not_a_repo),
    ],
    ..Suite::BASE
};

// GitChangeGroup (git_worktree.rs)
use lookin::git::git_worktree::{GIT_CHANGE_STAGED, GIT_CHANGE_UNSTAGED, GIT_CHANGE_UNTRACKED};

// libgit2 (git2.h); a git_oid in a buffer large enough for any hash
type Oid = [u8; 64];
extern "C" {
    fn git_libgit2_init() -> c_int;
    fn git_libgit2_shutdown() -> c_int;
    fn git_repository_init(out: *mut *mut c_void, path: *const c_char, is_bare: c_uint) -> c_int;
    fn git_repository_free(repo: *mut c_void);
    fn git_repository_index(out: *mut *mut c_void, repo: *mut c_void) -> c_int;
    fn git_index_add_bypath(index: *mut c_void, path: *const c_char) -> c_int;
    fn git_index_remove_bypath(index: *mut c_void, path: *const c_char) -> c_int;
    fn git_index_write(index: *mut c_void) -> c_int;
    fn git_index_write_tree(out: *mut Oid, index: *mut c_void) -> c_int;
    fn git_index_free(index: *mut c_void);
    fn git_tree_lookup(out: *mut *mut c_void, repo: *mut c_void, id: *const Oid) -> c_int;
    fn git_tree_free(tree: *mut c_void);
    fn git_signature_new(out: *mut *mut c_void, name: *const c_char, email: *const c_char, time: i64, offset: c_int) -> c_int;
    fn git_signature_free(sig: *mut c_void);
    fn git_revparse_single(out: *mut *mut c_void, repo: *mut c_void, spec: *const c_char) -> c_int;
    fn git_object_free(object: *mut c_void);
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

struct Fixture {
    /// the work tree
    dir: PathBuf,
    repo: *mut c_void,
}

impl Fixture {
    fn put(&self, rel: &str, text: &str) {
        let full = self.dir.join(rel);
        assert!(std::fs::create_dir_all(full.parent().unwrap()).is_ok());
        assert!(std::fs::write(&full, text).is_ok());
    }

    fn drop_file(&self, rel: &str) {
        assert!(std::fs::remove_file(self.dir.join(rel)).is_ok());
    }

    fn stage(&self, rel: &str) {
        let r = cstr(rel);
        let mut index = null_mut();
        // SAFETY: the fixture's repository, a C string; the index freed here
        unsafe {
            assert_eq!(git_repository_index(&mut index, self.repo), 0);
            assert_eq!(git_index_add_bypath(index, r.as_ptr()), 0);
            assert_eq!(git_index_write(index), 0);
            git_index_free(index);
        }
    }

    fn stage_removal(&self, rel: &str) {
        let r = cstr(rel);
        let mut index = null_mut();
        // SAFETY: the fixture's repository, a C string; the index freed here
        unsafe {
            assert_eq!(git_repository_index(&mut index, self.repo), 0);
            assert_eq!(git_index_remove_bypath(index, r.as_ptr()), 0);
            assert_eq!(git_index_write(index), 0);
            git_index_free(index);
        }
    }

    /// Commit the index on HEAD
    fn commit(&self) {
        let (mut index, mut tree, mut sig, mut parent) = (null_mut(), null_mut(), null_mut(), null_mut());
        let (mut tree_id, mut commit_id): (Oid, Oid) = ([0; 64], [0; 64]);
        // SAFETY: the fixture's repository; the objects made freed here
        unsafe {
            assert_eq!(git_repository_index(&mut index, self.repo), 0);
            assert_eq!(git_index_write_tree(&mut tree_id, index), 0);
            assert_eq!(git_tree_lookup(&mut tree, self.repo, &tree_id), 0);
            assert_eq!(git_signature_new(&mut sig, c"Test".as_ptr(), c"test@example.com".as_ptr(), 1700000000, 0), 0);
            let n = if git_revparse_single(&mut parent, self.repo, c"HEAD".as_ptr()) == 0 { 1 } else { 0 };
            let parents = [parent as *const c_void];
            assert_eq!(
                git_commit_create(&mut commit_id, self.repo, c"HEAD".as_ptr(), sig, sig, null(), c"commit".as_ptr(), tree, n, parents.as_ptr()),
                0
            );
            git_object_free(parent);
            git_signature_free(sig);
            git_tree_free(tree);
            git_index_free(index);
        }
    }

    fn root(&self) -> std::ffi::CString {
        cstr(self.dir.to_str().unwrap())
    }
}

fn fixture_setup() -> Fixture {
    // SAFETY: no precondition
    unsafe { git_libgit2_init() };
    let tmp = tmp_dir("git_worktree_test_XXXXXX");
    let t = cstr(tmp.to_str().unwrap());
    // SAFETY: a C string; the path owned
    let dir = PathBuf::from(unsafe { owned(gffi::g_canonicalize_filename(t.as_ptr(), null())) }.unwrap());
    let d = cstr(dir.to_str().unwrap());
    let mut repo = null_mut();
    // SAFETY: libgit2 initialized, a C string
    assert_eq!(unsafe { git_repository_init(&mut repo, d.as_ptr(), 0) }, 0);
    Fixture { dir, repo }
}

fn fixture_teardown(fx: Fixture) {
    // SAFETY: the fixture's repository, not used after
    unsafe { git_repository_free(fx.repo) };
    let _ = std::fs::remove_dir_all(&fx.dir);
    // SAFETY: paired with the init of the setup
    unsafe { git_libgit2_shutdown() };
}

/// The changes read, None: the work tree could not be read
type Changes = Option<Vec<GitChange>>;

fn change(changes: &Changes, i: usize) -> &GitChange {
    &changes.as_ref().unwrap()[i]
}

fn len(changes: &Changes) -> usize {
    changes.as_ref().unwrap().len()
}

/// The change of path in group, None if there is none
fn find<'a>(changes: &'a Changes, path: &str, group: c_int) -> Option<&'a GitChange> {
    changes.as_ref().unwrap().iter().find(|c| c.group == group && c.path.to_str() == Ok(path))
}

fn unref(changes: Changes) {
    drop(changes);
}

fn read_changes(fx: &Fixture, max: c_uint, cancel: Option<&gtk4::gio::Cancellable>, more: Option<&mut bool>) -> Changes {
    let r = fx.root();
    let read = git_read_changes(r.to_bytes(), max, cancel);
    if let Some(more) = more {
        *more = read.as_ref().is_some_and(|r| r.1);
    }
    read.map(|r| r.0)
}

fn count(fx: &Fixture, cancel: Option<&gtk4::gio::Cancellable>) -> c_int {
    git_count_changes(fx.root().to_bytes(), cancel)
}

fn patch_of(root: &std::ffi::CStr, path: &str, group: c_int) -> Option<String> {
    git_change_patch(root.to_bytes(), path.as_bytes(), group).map(|p| String::from_utf8(p).unwrap())
}

/// Staged, unstaged and untracked changes, in that order, with their counts
fn groups() {
    let fx = fixture_setup();
    fx.put("a.txt", "one\ntwo\nthree\n");
    fx.put("gone.txt", "bye\n");
    fx.put("both.txt", "1\n");
    fx.stage("a.txt");
    fx.stage("gone.txt");
    fx.stage("both.txt");
    fx.commit();

    fx.put("a.txt", "one\nTWO\nthree\nfour\n"); // unstaged: 2 added, 1 removed
    fx.put("new.c", "int x;\n"); // staged addition
    fx.stage("new.c");
    fx.drop_file("gone.txt"); // unstaged deletion
    fx.put("both.txt", "1\n2\n"); // staged, then changed again
    fx.stage("both.txt");
    fx.put("both.txt", "1\n2\n3\n");
    fx.put("dir/u.txt", "x\ny\n"); // untracked, in a new folder

    let mut more = true;
    let changes = read_changes(&fx, 0, None, Some(&mut more));
    assert!(changes.is_some());
    assert!(!more);
    assert_eq!(len(&changes), 6);

    let c = find(&changes, "new.c", GIT_CHANGE_STAGED);
    assert!(c.is_some());
    let c = c.unwrap();
    assert_eq!(c.status as u8, b'A');
    assert_eq!(c.added, 1);
    assert_eq!(c.removed, 0);
    let c = find(&changes, "both.txt", GIT_CHANGE_STAGED);
    assert!(c.is_some());
    assert_eq!(c.unwrap().added, 1);
    let c = find(&changes, "both.txt", GIT_CHANGE_UNSTAGED);
    assert!(c.is_some());
    let c = c.unwrap();
    assert_eq!(c.status as u8, b'M');
    assert_eq!(c.added, 1);
    let c = find(&changes, "a.txt", GIT_CHANGE_UNSTAGED);
    assert!(c.is_some());
    let c = c.unwrap();
    assert_eq!(c.added, 2);
    assert_eq!(c.removed, 1);
    let c = find(&changes, "gone.txt", GIT_CHANGE_UNSTAGED);
    assert!(c.is_some());
    let c = c.unwrap();
    assert_eq!(c.status as u8, b'D');
    assert_eq!(c.removed, 1);
    let c = find(&changes, "dir/u.txt", GIT_CHANGE_UNTRACKED);
    assert!(c.is_some());
    let c = c.unwrap();
    assert_eq!(c.status as u8, b'U');
    assert_eq!(c.added, 2);

    // Counted from the status alone: the same number
    assert_eq!(count(&fx, None), 6);

    // Groups in order
    for i in 1..len(&changes) {
        assert!(change(&changes, i - 1).group <= change(&changes, i).group);
    }
    unref(changes);
    fixture_teardown(fx);
}

/// A rename staged is one change, with its old name
fn rename() {
    let fx = fixture_setup();
    fx.put("old.txt", "a\nb\nc\nd\ne\nf\n");
    fx.stage("old.txt");
    fx.commit();
    fx.drop_file("old.txt");
    fx.put("renamed.txt", "a\nb\nc\nd\ne\nf\n");
    fx.stage_removal("old.txt");
    fx.stage("renamed.txt");

    let changes = read_changes(&fx, 0, None, None);
    assert!(changes.is_some());
    assert_eq!(len(&changes), 1);
    let c = change(&changes, 0);
    assert_eq!(c.status as u8, b'R');
    assert_eq!(c.path.to_str(), Ok("renamed.txt"));
    assert_eq!(c.old_path.as_deref().map(|p| p.to_str().unwrap()), Some("old.txt"));
    unref(changes);
    assert_eq!(count(&fx, None), 1); // a rename is one change

    let patch = patch_of(&fx.root(), "renamed.txt", GIT_CHANGE_STAGED);
    assert!(patch.is_some());
    assert!(patch.unwrap().contains("rename from old.txt"));
    fixture_teardown(fx);
}

/// The patch of each group
fn patch() {
    let fx = fixture_setup();
    fx.put("f.txt", "old\n");
    fx.stage("f.txt");
    fx.commit();
    fx.put("f.txt", "staged\n");
    fx.stage("f.txt");
    fx.put("f.txt", "work\n");
    fx.put("n.txt", "fresh\n");
    let root = fx.root();

    let staged = patch_of(&root, "f.txt", GIT_CHANGE_STAGED).unwrap();
    assert!(staged.contains("diff --git a/f.txt b/f.txt"));
    assert!(staged.contains("\n-old\n"));
    assert!(staged.contains("\n+staged\n"));

    let work = patch_of(&root, "f.txt", GIT_CHANGE_UNSTAGED).unwrap();
    assert!(work.contains("\n-staged\n"));
    assert!(work.contains("\n+work\n"));

    let fresh = patch_of(&root, "n.txt", GIT_CHANGE_UNTRACKED).unwrap();
    assert!(fresh.contains("\n+fresh\n"));

    let none = patch_of(&root, "missing.txt", GIT_CHANGE_UNSTAGED);
    assert_eq!(none.as_deref(), Some(""));
    fixture_teardown(fx);
}

/// Before the first commit, the files added are staged additions
fn unborn() {
    let fx = fixture_setup();
    fx.put("first.txt", "1\n2\n");
    fx.stage("first.txt");
    let changes = read_changes(&fx, 0, None, None);
    assert!(changes.is_some());
    assert_eq!(len(&changes), 1);
    let c = change(&changes, 0);
    assert_eq!(c.group, GIT_CHANGE_STAGED);
    assert_eq!(c.status as u8, b'A');
    assert_eq!(c.added, 2);
    unref(changes);
    fixture_teardown(fx);
}

/// At most max changes, the rest said to be left out
fn max() {
    let fx = fixture_setup();
    fx.put("a", "a\n");
    fx.put("b", "b\n");
    fx.put("c", "c\n");
    let mut more = false;
    let changes = read_changes(&fx, 2, None, Some(&mut more));
    assert!(changes.is_some());
    assert_eq!(len(&changes), 2);
    assert!(more);
    unref(changes);
    assert_eq!(count(&fx, None), 3); // no limit
    fixture_teardown(fx);
}

/// A binary file has no line counts
fn binary() {
    let fx = fixture_setup();
    assert!(std::fs::write(fx.dir.join("b.bin"), [b'a', 0, b'b', 0, b'c']).is_ok());
    let changes = read_changes(&fx, 0, None, None);
    assert!(changes.is_some());
    assert_eq!(len(&changes), 1);
    let c = change(&changes, 0);
    assert_eq!(c.added, -1);
    assert_eq!(c.removed, -1);
    unref(changes);
    fixture_teardown(fx);
}

fn not_a_repo() {
    let tmp = tmp_dir("git_worktree_none_XXXXXX");
    let t = cstr(tmp.to_str().unwrap());
    assert!(git_read_changes(t.to_bytes(), 0, None).is_none());
    assert!(git_change_patch(t.to_bytes(), b"x", GIT_CHANGE_UNSTAGED).is_none());
    assert!(git_read_changes(b"", 0, None).is_none());
    assert_eq!(git_count_changes(t.to_bytes(), None), -1);
    let _ = std::fs::remove_dir(&tmp);
}

fn cancelled() {
    let fx = fixture_setup();
    fx.put("a", "a\n");
    let cancel = gtk4::gio::Cancellable::new();
    gtk4::prelude::CancellableExt::cancel(&cancel);
    assert!(read_changes(&fx, 0, Some(&cancel), None).is_none());
    assert_eq!(count(&fx, Some(&cancel)), -1);
    fixture_teardown(fx);
}
