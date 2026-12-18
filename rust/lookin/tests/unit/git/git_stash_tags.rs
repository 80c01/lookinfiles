//! git_stash_tags. Each case works in a fresh temporary directory;
//! repositories, tags and stashes are made with libgit2 (no git program
//! needed).

use crate::support::{borrowed, cstr, tmp_dir, Suite};
use lookin::git::git_stash_tags::*;
use std::ffi::{c_char, c_int, c_uint, c_void, CString};
use std::path::PathBuf;
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "git_stash_tags",
    display: false,
    cases: &[("tags", tags), ("stashes", stashes), ("none", none), ("not_a_repo", not_a_repo)],
    ..Suite::BASE
};

// libgit2 (git2.h); a git_oid in a buffer large enough for any hash
type Oid = [u8; 64];
/// GIT_OBJECT_COMMIT (git2/types.h)
const GIT_OBJECT_COMMIT: c_int = 1;
/// GIT_STASH_DEFAULT, GIT_STASH_INCLUDE_UNTRACKED (git2/stash.h)
const GIT_STASH_DEFAULT: c_uint = 0;
const GIT_STASH_INCLUDE_UNTRACKED: c_uint = 1 << 1;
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
    fn git_revparse_single(out: *mut *mut c_void, repo: *mut c_void, spec: *const c_char) -> c_int;
    fn git_object_lookup(out: *mut *mut c_void, repo: *mut c_void, id: *const Oid, kind: c_int) -> c_int;
    fn git_object_free(obj: *mut c_void);
    fn git_tag_create_lightweight(out: *mut Oid, repo: *mut c_void, name: *const c_char, target: *const c_void, force: c_int) -> c_int;
    fn git_tag_create(
        out: *mut Oid,
        repo: *mut c_void,
        name: *const c_char,
        target: *const c_void,
        tagger: *const c_void,
        message: *const c_char,
        force: c_int,
    ) -> c_int;
    fn git_oid_tostr_s(id: *const Oid) -> *mut c_char;
    fn git_stash_save(out: *mut Oid, repo: *mut c_void, stasher: *const c_void, message: *const c_char, flags: c_uint) -> c_int;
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
    fn root(&self) -> &[u8] {
        self.dir.to_str().unwrap().as_bytes()
    }
}

fn put(fx: &Fixture, rel: &str, text: &str) {
    std::fs::write(fx.dir.join(rel), text).unwrap();
}

fn stage(fx: &Fixture, rel: &str) {
    let r = cstr(rel);
    // SAFETY: the fixture's repository; the index freed here
    unsafe {
        let mut index = null_mut();
        assert_eq!(git_repository_index(&mut index, fx.repo), 0);
        assert_eq!(git_index_add_bypath(index, r.as_ptr()), 0);
        assert_eq!(git_index_write(index), 0);
        git_index_free(index);
    }
}

/// Commit the index on HEAD at time, with message; its id in *id
fn commit(fx: &Fixture, time: i64, message: &str, id: &mut Oid) {
    let m = cstr(message);
    // SAFETY: the fixture's repository; the objects made are freed here
    unsafe {
        let (mut index, mut tree, mut sig, mut parent) = (null_mut(), null_mut(), null_mut(), null_mut());
        let mut tree_id: Oid = [0; 64];
        assert_eq!(git_repository_index(&mut index, fx.repo), 0);
        assert_eq!(git_index_write_tree(&mut tree_id, index), 0);
        assert_eq!(git_tree_lookup(&mut tree, fx.repo, &tree_id), 0);
        assert_eq!(git_signature_new(&mut sig, c"Test".as_ptr(), c"test@example.com".as_ptr(), time, 0), 0);
        let n = if git_revparse_single(&mut parent, fx.repo, c"HEAD".as_ptr()) == 0 { 1 } else { 0 };
        let parents = [parent as *const c_void];
        assert_eq!(git_commit_create(id, fx.repo, c"HEAD".as_ptr(), sig, sig, null(), m.as_ptr(), tree, n, parents.as_ptr()), 0);
        git_object_free(parent);
        git_signature_free(sig);
        git_tree_free(tree);
        git_index_free(index);
    }
}

fn fixture_setup() -> Fixture {
    // SAFETY: libgit2 initialized for the case
    unsafe { git_libgit2_init() };
    let tmp = tmp_dir("git_stash_tags_test_XXXXXX");
    let dir = std::fs::canonicalize(&tmp).unwrap();
    let d = cstr(dir.to_str().unwrap());
    let mut repo = null_mut();
    // SAFETY: a location, a C string
    assert_eq!(unsafe { git_repository_init(&mut repo, d.as_ptr(), 0) }, 0);
    Fixture { dir, repo }
}

fn fixture_teardown(fx: Fixture) {
    // SAFETY: the fixture's repository, not used after
    unsafe { git_repository_free(fx.repo) };
    let _ = std::fs::remove_dir_all(&fx.dir);
    // SAFETY: the init of fixture_setup()
    unsafe { git_libgit2_shutdown() };
}

fn oid_str(id: &Oid) -> String {
    // SAFETY: an id; the string is libgit2's thread buffer, copied at once
    unsafe { borrowed(git_oid_tostr_s(id)) }.unwrap().to_string()
}

fn text(p: Option<&CString>) -> Option<&str> {
    p.map(|p| p.to_str().unwrap())
}

fn read_tags(root: &[u8]) -> Option<Vec<GitTagInfo>> {
    git_read_tags(root)
}

fn read_stashes(root: &[u8]) -> Option<Vec<GitStashInfo>> {
    git_read_stashes(root)
}

fn show_tag(root: &[u8], name: &str) -> Option<String> {
    git_show_tag(root, name.as_bytes()).map(|t| String::from_utf8(t).unwrap())
}

/// Two commits: the first tagged lightly, the second with an annotated tag
fn tags() {
    let fx = fixture_setup();
    let (mut first, mut second, mut tag_id): (Oid, Oid, Oid) = ([0; 64], [0; 64], [0; 64]);
    put(&fx, "a.txt", "one\n");
    stage(&fx, "a.txt");
    commit(&fx, 1700000000, "First commit\n\nWith a body\n", &mut first);
    put(&fx, "a.txt", "two\n");
    stage(&fx, "a.txt");
    commit(&fx, 1700001000, "Second commit\n", &mut second);

    // SAFETY: the fixture's repository; the objects made are freed here
    unsafe {
        let mut obj = null_mut();
        assert_eq!(git_object_lookup(&mut obj, fx.repo, &first, GIT_OBJECT_COMMIT), 0);
        assert_eq!(git_tag_create_lightweight(&mut tag_id, fx.repo, c"v0.1".as_ptr(), obj, 0), 0);
        git_object_free(obj);
        let mut sig = null_mut();
        assert_eq!(git_signature_new(&mut sig, c"Tagger".as_ptr(), c"tagger@example.com".as_ptr(), 1700002000, 60), 0);
        assert_eq!(git_object_lookup(&mut obj, fx.repo, &second, GIT_OBJECT_COMMIT), 0);
        assert_eq!(git_tag_create(&mut tag_id, fx.repo, c"v1.0".as_ptr(), obj, sig, c"Release 1.0\n\nNotes\n".as_ptr(), 0), 0);
        git_object_free(obj);
        git_signature_free(sig);
    }

    let root = fx.root();
    let tags = read_tags(root);
    assert!(tags.is_some());
    let tags = tags.unwrap();
    assert_eq!(tags.len(), 2);
    let newest: &GitTagInfo = &tags[0];
    assert_eq!(text(Some(&newest.name)), Some("v1.0"));
    assert!(newest.annotated);
    assert_eq!(text(newest.hash.as_ref()), Some(oid_str(&second).as_str()));
    assert!(newest.short_hash.is_some());
    assert_eq!(text(Some(&newest.subject)), Some("Release 1.0"));
    assert_eq!(text(Some(&newest.message)), Some("Release 1.0\n\nNotes"));
    assert_eq!(newest.time, 1700002000);
    let light: &GitTagInfo = &tags[1];
    assert_eq!(text(Some(&light.name)), Some("v0.1"));
    assert!(!light.annotated);
    assert_eq!(text(light.hash.as_ref()), Some(oid_str(&first).as_str()));
    assert_eq!(text(Some(&light.subject)), Some("First commit")); // the commit's
    assert_eq!(light.time, 1700000000);

    let shown = show_tag(root, "v1.0");
    assert!(shown.is_some());
    let shown = shown.unwrap();
    assert!(shown.starts_with("tag v1.0\nTagger: Tagger <tagger@example.com>\nDate:   "));
    assert!(shown.contains("    Release 1.0\n    \n    Notes\n"));
    assert!(shown.contains("commit "));
    assert!(shown.contains("-one\n+two\n"));
    let shown = show_tag(root, "v0.1");
    assert!(shown.is_some());
    assert!(shown.unwrap().starts_with("commit ")); // no tag header
    assert!(show_tag(root, "missing").is_none());
    fixture_teardown(fx);
}

fn show_stash(root: &[u8], s: &GitStashInfo) -> Option<String> {
    git_show_stash(root, s.hash.to_bytes(), s.untracked_hash.as_ref().map(|u| u.to_bytes()))
        .map(|t| String::from_utf8(t).unwrap())
}

/// Two stashes, the newest with untracked files
fn stashes() {
    let fx = fixture_setup();
    let mut id: Oid = [0; 64];
    put(&fx, "a.txt", "one\n");
    stage(&fx, "a.txt");
    commit(&fx, 1700000000, "Base\n", &mut id);

    // SAFETY: the fixture's repository; the signature freed here
    unsafe {
        let mut sig = null_mut();
        assert_eq!(git_signature_new(&mut sig, c"Test".as_ptr(), c"test@example.com".as_ptr(), 1700003000, 0), 0);
        put(&fx, "a.txt", "changed\n");
        assert_eq!(git_stash_save(&mut id, fx.repo, sig, c"first try".as_ptr(), GIT_STASH_DEFAULT), 0);
        put(&fx, "a.txt", "again\n");
        put(&fx, "new.txt", "brand new\n");
        assert_eq!(git_stash_save(&mut id, fx.repo, sig, c"second try".as_ptr(), GIT_STASH_INCLUDE_UNTRACKED), 0);
        git_signature_free(sig);
    }

    let root = fx.root();
    let stashes = read_stashes(root);
    assert!(stashes.is_some());
    let stashes = stashes.unwrap();
    assert_eq!(stashes.len(), 2);
    let newest: &GitStashInfo = &stashes[0];
    assert_eq!(newest.index, 0);
    assert_eq!(text(Some(&newest.name)), Some("stash@{0}"));
    assert!(text(Some(&newest.message)).unwrap().contains("second try"));
    assert_eq!(text(Some(&newest.hash)), Some(oid_str(&id).as_str()));
    assert!(newest.untracked_hash.is_some());
    let older: &GitStashInfo = &stashes[1];
    assert_eq!(text(Some(&older.name)), Some("stash@{1}"));
    assert!(text(Some(&older.message)).unwrap().contains("first try"));
    assert!(older.untracked_hash.is_none());

    let shown = show_stash(root, older);
    assert!(shown.is_some());
    assert!(shown.unwrap().contains("-one\n+changed\n"));
    let shown = show_stash(root, newest);
    assert!(shown.is_some());
    let shown = shown.unwrap();
    assert!(shown.contains("-one\n+again\n"));
    assert!(shown.contains("+brand new\n")); // the untracked file
    fixture_teardown(fx);
}

/// Nothing stashed or tagged: empty lists
fn none() {
    let fx = fixture_setup();
    let mut id: Oid = [0; 64];
    put(&fx, "a.txt", "one\n");
    stage(&fx, "a.txt");
    commit(&fx, 1700000000, "Base\n", &mut id);
    let root = fx.root();
    let stashes = read_stashes(root);
    let tags = read_tags(root);
    assert!(stashes.is_some());
    assert!(tags.is_some());
    assert_eq!(stashes.unwrap().len(), 0);
    assert_eq!(tags.unwrap().len(), 0);
    fixture_teardown(fx);
}

fn not_a_repo() {
    let tmp = tmp_dir("git_stash_tags_none_XXXXXX");
    let t = tmp.to_str().unwrap().as_bytes();
    assert!(read_stashes(t).is_none());
    assert!(read_tags(t).is_none());
    assert!(show_tag(t, "v1").is_none());
    assert!(read_stashes(b"").is_none());
    let _ = std::fs::remove_dir_all(&tmp);
}
