//! git_stash_tags. Each case works in a fresh temporary directory;
//! repositories, tags and stashes are made with libgit2 (no git program
//! needed).

use crate::support::{borrowed, cstr, owned, tmp_dir, Suite};
use glib::ffi::g_ptr_array_unref;
use lookin::git::git_stash_tags::*;
use lookin::glib::GPtrArray;
use std::ffi::{c_char, c_int, c_uint, c_void};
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
    fn root(&self) -> std::ffi::CString {
        cstr(self.dir.to_str().unwrap())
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

fn text(p: *const c_char) -> Option<&'static str> {
    // SAFETY: NULL or a string of a live item
    unsafe { borrowed(p) }
}

fn item<T>(a: *mut GPtrArray, i: usize) -> &'static T {
    // SAFETY: a live array of T; the case stops using the item before the
    // array is freed
    unsafe {
        assert!(i < (*a).len as usize);
        &*(*(*a).pdata.add(i) as *const T)
    }
}

fn len(a: *mut GPtrArray) -> u32 {
    // SAFETY: a live array
    unsafe { (*a).len }
}

fn unref(a: *mut GPtrArray) {
    // SAFETY: a live array, not used after
    unsafe { g_ptr_array_unref(a.cast()) };
}

fn read_tags(root: *const c_char) -> *mut GPtrArray {
    // SAFETY: NULL or a C string
    unsafe { git_read_tags(root) }.cast()
}

fn read_stashes(root: *const c_char) -> *mut GPtrArray {
    // SAFETY: NULL or a C string
    unsafe { git_read_stashes(root) }.cast()
}

fn show_tag(root: *const c_char, name: &str) -> Option<String> {
    let n = cstr(name);
    // SAFETY: C strings; the text handed over
    unsafe { owned(git_show_tag(root, n.as_ptr())) }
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
    let tags = read_tags(root.as_ptr());
    assert!(!tags.is_null());
    assert_eq!(len(tags), 2);
    let newest: &GitTagInfo = item(tags, 0);
    assert_eq!(text(newest.name), Some("v1.0"));
    assert!(newest.annotated != 0);
    assert_eq!(text(newest.hash), Some(oid_str(&second).as_str()));
    assert!(!newest.short_hash.is_null());
    assert_eq!(text(newest.subject), Some("Release 1.0"));
    assert_eq!(text(newest.message), Some("Release 1.0\n\nNotes"));
    assert_eq!(newest.time, 1700002000);
    let light: &GitTagInfo = item(tags, 1);
    assert_eq!(text(light.name), Some("v0.1"));
    assert!(light.annotated == 0);
    assert_eq!(text(light.hash), Some(oid_str(&first).as_str()));
    assert_eq!(text(light.subject), Some("First commit")); // the commit's
    assert_eq!(light.time, 1700000000);
    unref(tags);

    let shown = show_tag(root.as_ptr(), "v1.0");
    assert!(shown.is_some());
    let shown = shown.unwrap();
    assert!(shown.starts_with("tag v1.0\nTagger: Tagger <tagger@example.com>\nDate:   "));
    assert!(shown.contains("    Release 1.0\n    \n    Notes\n"));
    assert!(shown.contains("commit "));
    assert!(shown.contains("-one\n+two\n"));
    let shown = show_tag(root.as_ptr(), "v0.1");
    assert!(shown.is_some());
    assert!(shown.unwrap().starts_with("commit ")); // no tag header
    assert!(show_tag(root.as_ptr(), "missing").is_none());
    fixture_teardown(fx);
}

fn show_stash(root: *const c_char, s: &GitStashInfo) -> Option<String> {
    // SAFETY: C strings (the untracked one NULL or a C string); the text
    // handed over
    unsafe { owned(git_show_stash(root, s.hash, s.untracked_hash)) }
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
    let stashes = read_stashes(root.as_ptr());
    assert!(!stashes.is_null());
    assert_eq!(len(stashes), 2);
    let newest: &GitStashInfo = item(stashes, 0);
    assert_eq!(newest.index, 0);
    assert_eq!(text(newest.name), Some("stash@{0}"));
    assert!(text(newest.message).unwrap().contains("second try"));
    assert_eq!(text(newest.hash), Some(oid_str(&id).as_str()));
    assert!(!newest.untracked_hash.is_null());
    let older: &GitStashInfo = item(stashes, 1);
    assert_eq!(text(older.name), Some("stash@{1}"));
    assert!(text(older.message).unwrap().contains("first try"));
    assert!(older.untracked_hash.is_null());

    let shown = show_stash(root.as_ptr(), older);
    assert!(shown.is_some());
    assert!(shown.unwrap().contains("-one\n+changed\n"));
    let shown = show_stash(root.as_ptr(), newest);
    assert!(shown.is_some());
    let shown = shown.unwrap();
    assert!(shown.contains("-one\n+again\n"));
    assert!(shown.contains("+brand new\n")); // the untracked file
    unref(stashes);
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
    let stashes = read_stashes(root.as_ptr());
    let tags = read_tags(root.as_ptr());
    assert!(!stashes.is_null());
    assert!(!tags.is_null());
    assert_eq!(len(stashes), 0);
    assert_eq!(len(tags), 0);
    unref(stashes);
    unref(tags);
    fixture_teardown(fx);
}

fn not_a_repo() {
    let tmp = tmp_dir("git_stash_tags_none_XXXXXX");
    let t = cstr(tmp.to_str().unwrap());
    assert!(read_stashes(t.as_ptr()).is_null());
    assert!(read_tags(t.as_ptr()).is_null());
    assert!(show_tag(t.as_ptr(), "v1").is_none());
    assert!(read_stashes(null()).is_null());
    let _ = std::fs::remove_dir_all(&tmp);
}
