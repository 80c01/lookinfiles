//! git_refs (libgit2 ref/tag decorations).

use crate::support::{borrowed, cstr, owned, tmp_dir, Suite};
use glib::ffi as gffi;
use lookin::git::git_refs::*;
use lookin::glib::GPtrArray;
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "git_refs",
    display: false,
    cases: &[("display_names", display_names), ("branches_and_tags", branches_and_tags)],
    ..Suite::BASE
};

// GitRefKind (git_refs.h)
const GIT_REF_HEAD: c_int = 0;
const GIT_REF_BRANCH: c_int = 1;
const GIT_REF_TAG: c_int = 2;
const GIT_REF_REMOTE: c_int = 3;

// libgit2 (git2.h); a git_oid in a buffer large enough for any hash
type Oid = [u8; 64];
/// GIT_OID_SHA1_HEXSIZE (git2/oid.h)
const GIT_OID_SHA1_HEXSIZE: usize = 40;
extern "C" {
    fn git_libgit2_init() -> c_int;
    fn git_libgit2_shutdown() -> c_int;
    fn git_repository_init(out: *mut *mut c_void, path: *const c_char, is_bare: c_uint) -> c_int;
    fn git_repository_free(repo: *mut c_void);
    fn git_repository_index(out: *mut *mut c_void, repo: *mut c_void) -> c_int;
    fn git_repository_set_head(repo: *mut c_void, refname: *const c_char) -> c_int;
    fn git_repository_set_head_detached(repo: *mut c_void, id: *const Oid) -> c_int;
    fn git_index_add_bypath(index: *mut c_void, path: *const c_char) -> c_int;
    fn git_index_write(index: *mut c_void) -> c_int;
    fn git_index_write_tree(out: *mut Oid, index: *mut c_void) -> c_int;
    fn git_index_free(index: *mut c_void);
    fn git_tree_lookup(out: *mut *mut c_void, repo: *mut c_void, id: *const Oid) -> c_int;
    fn git_tree_free(tree: *mut c_void);
    fn git_signature_new(out: *mut *mut c_void, name: *const c_char, email: *const c_char, time: i64, offset: c_int) -> c_int;
    fn git_signature_free(sig: *mut c_void);
    fn git_reference_name_to_id(out: *mut Oid, repo: *mut c_void, name: *const c_char) -> c_int;
    fn git_reference_create(out: *mut *mut c_void, repo: *mut c_void, name: *const c_char, id: *const Oid, force: c_int, log: *const c_char) -> c_int;
    fn git_reference_symbolic_create(
        out: *mut *mut c_void,
        repo: *mut c_void,
        name: *const c_char,
        target: *const c_char,
        force: c_int,
        log: *const c_char,
    ) -> c_int;
    fn git_reference_free(r: *mut c_void);
    fn git_commit_lookup(out: *mut *mut c_void, repo: *mut c_void, id: *const Oid) -> c_int;
    fn git_commit_free(c: *mut c_void);
    fn git_branch_create(out: *mut *mut c_void, repo: *mut c_void, name: *const c_char, target: *const c_void, force: c_int) -> c_int;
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
    fn git_oid_tostr(out: *mut c_char, n: usize, id: *const Oid) -> *mut c_char;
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

fn fixture_setup() -> PathBuf {
    let tmp = tmp_dir("git_refs_test_XXXXXX");
    let dir = std::fs::canonicalize(&tmp).unwrap();
    // SAFETY: no precondition
    unsafe { git_libgit2_init() };
    dir
}

fn fixture_teardown(dir: PathBuf) {
    let _ = std::fs::remove_dir_all(dir);
    // SAFETY: the init of fixture_setup()
    unsafe { git_libgit2_shutdown() };
}

fn commit_file(repo: *mut c_void, repo_dir: &Path, rel: &str, text: &str, msg: &str) -> Oid {
    std::fs::write(repo_dir.join(rel), text).unwrap();
    let (r, m) = (cstr(rel), cstr(msg));
    // SAFETY: a repository; the objects made are freed here
    unsafe {
        let mut idx = null_mut();
        assert_eq!(git_repository_index(&mut idx, repo), 0);
        assert_eq!(git_index_add_bypath(idx, r.as_ptr()), 0);
        assert_eq!(git_index_write(idx), 0);

        let mut tree_oid: Oid = [0; 64];
        assert_eq!(git_index_write_tree(&mut tree_oid, idx), 0);
        git_index_free(idx);

        let mut tree = null_mut();
        assert_eq!(git_tree_lookup(&mut tree, repo, &tree_oid), 0);

        let mut sig = null_mut();
        assert_eq!(git_signature_new(&mut sig, c"Ada".as_ptr(), c"ada@example.org".as_ptr(), 1700000000, 0), 0);

        let mut parent = null_mut();
        let mut head_oid: Oid = [0; 64];
        let mut n_parents = 0;
        if git_reference_name_to_id(&mut head_oid, repo, c"HEAD".as_ptr()) == 0 {
            assert_eq!(git_commit_lookup(&mut parent, repo, &head_oid), 0);
            n_parents = 1;
        }

        let mut commit_oid: Oid = [0; 64];
        let parents = [parent as *const c_void];
        assert_eq!(git_commit_create(&mut commit_oid, repo, c"HEAD".as_ptr(), sig, sig, null(), m.as_ptr(), tree, n_parents, parents.as_ptr()), 0);

        if !parent.is_null() {
            git_commit_free(parent);
        }
        git_signature_free(sig);
        git_tree_free(tree);
        commit_oid
    }
}

fn display(name: &std::ffi::CStr, kind: c_int, detached: bool) -> String {
    let info = GitRefInfo { name: name.as_ptr() as *mut c_char, kind, detached: detached as c_int };
    // SAFETY: a ref; the name handed over
    unsafe { owned(git_ref_display_name(&info)) }.unwrap()
}

fn display_names() {
    assert_eq!(display(c"main", GIT_REF_HEAD, false), "HEAD \u{2192} main");
    assert_eq!(display(c"HEAD", GIT_REF_HEAD, true), "HEAD");
    assert_eq!(display(c"feat/ui", GIT_REF_BRANCH, false), "feat/ui");
    assert_eq!(display(c"v0.20.0", GIT_REF_TAG, false), "tag: v0.20.0");
    assert_eq!(display(c"origin/main", GIT_REF_REMOTE, false), "origin/main");
}

fn read_refs(root: Option<&Path>) -> *mut gffi::GHashTable {
    let r = root.map(|r| cstr(r.to_str().unwrap()));
    // SAFETY: NULL or a C string
    unsafe { git_read_refs(r.as_ref().map_or(null(), |r| r.as_ptr())) }.cast()
}

/// The refs of a commit (g_hash_table_lookup), NULL if none
fn lookup(refs: *mut gffi::GHashTable, sha: &[c_char]) -> *mut GPtrArray {
    // SAFETY: a live table, a C string
    unsafe { gffi::g_hash_table_lookup(refs, sha.as_ptr().cast()) }.cast()
}

fn info(a: *mut GPtrArray, i: usize) -> &'static GitRefInfo {
    // SAFETY: a live array of refs; the case stops using it before the table
    // is freed
    unsafe {
        assert!(i < (*a).len as usize);
        &*(*(*a).pdata.add(i) as *const GitRefInfo)
    }
}

fn name(i: &GitRefInfo) -> Option<&'static str> {
    // SAFETY: the name of a live ref
    unsafe { borrowed(i.name) }
}

fn branches_and_tags() {
    let dir = fixture_setup();
    assert!(read_refs(None).is_null());
    assert!(read_refs(Some(&dir)).is_null());

    let repo_dir = dir.join("repo");
    let rd = cstr(repo_dir.to_str().unwrap());
    // SAFETY (the calls and reads of the case): libgit2 initialized; the
    // repository and objects of the case, freed here
    unsafe {
        let mut repo = null_mut();
        assert_eq!(git_repository_init(&mut repo, rd.as_ptr(), 0), 0);

        // Unborn repo: empty map
        let refs = read_refs(Some(&repo_dir));
        assert!(!refs.is_null());
        assert_eq!(gffi::g_hash_table_size(refs), 0);
        gffi::g_hash_table_unref(refs);

        // Two commits on default branch (force "main")
        assert_eq!(git_repository_set_head(repo, c"refs/heads/main".as_ptr()), 0);
        let c1 = commit_file(repo, &repo_dir, "a.txt", "1\n", "First");
        let c2 = commit_file(repo, &repo_dir, "a.txt", "2\n", "Second");

        let mut sha1 = [0 as c_char; GIT_OID_SHA1_HEXSIZE + 1];
        let mut sha2 = [0 as c_char; GIT_OID_SHA1_HEXSIZE + 1];
        git_oid_tostr(sha1.as_mut_ptr(), sha1.len(), &c1);
        git_oid_tostr(sha2.as_mut_ptr(), sha2.len(), &c2);

        let (mut obj1, mut obj2) = (null_mut(), null_mut());
        assert_eq!(git_commit_lookup(&mut obj1, repo, &c1), 0);
        assert_eq!(git_commit_lookup(&mut obj2, repo, &c2), 0);

        // Local branches on c2 and c1
        let mut out_ref = null_mut();
        assert_eq!(git_branch_create(&mut out_ref, repo, c"beta".as_ptr(), obj2, 0), 0);
        git_reference_free(out_ref);
        assert_eq!(git_branch_create(&mut out_ref, repo, c"alpha".as_ptr(), obj2, 0), 0);
        git_reference_free(out_ref);
        assert_eq!(git_branch_create(&mut out_ref, repo, c"old".as_ptr(), obj1, 0), 0);
        git_reference_free(out_ref);

        // Lightweight tag on c1, annotated tag on c2
        let mut tag_oid: Oid = [0; 64];
        assert_eq!(git_tag_create_lightweight(&mut tag_oid, repo, c"v0.1.0".as_ptr(), obj1, 0), 0);
        let mut sig = null_mut();
        assert_eq!(git_signature_new(&mut sig, c"Ada".as_ptr(), c"ada@example.org".as_ptr(), 1700000100, 0), 0);
        assert_eq!(git_tag_create(&mut tag_oid, repo, c"v0.2.0".as_ptr(), obj2, sig, c"Release 0.2".as_ptr(), 0), 0);
        git_signature_free(sig);

        // Remote branch and symbolic remote HEAD (should be skipped)
        assert_eq!(git_reference_create(&mut out_ref, repo, c"refs/remotes/origin/main".as_ptr(), &c2, 0, null()), 0);
        git_reference_free(out_ref);
        assert_eq!(
            git_reference_symbolic_create(&mut out_ref, repo, c"refs/remotes/origin/HEAD".as_ptr(), c"refs/remotes/origin/main".as_ptr(), 0, null()),
            0
        );
        git_reference_free(out_ref);

        let refs = read_refs(Some(&repo_dir));
        assert!(!refs.is_null());
        assert_eq!(gffi::g_hash_table_size(refs), 2);

        // Check c2 ordering: HEAD (main), local branches (alpha, beta), tag (v0.2.0), remote (origin/main)
        let r2 = lookup(refs, &sha2);
        assert!(!r2.is_null());
        assert_eq!((*r2).len, 5);

        let i0 = info(r2, 0);
        assert_eq!(i0.kind, GIT_REF_HEAD);
        assert!(i0.detached == 0);
        assert_eq!(name(i0), Some("main"));

        let i1 = info(r2, 1);
        assert_eq!(i1.kind, GIT_REF_BRANCH);
        assert_eq!(name(i1), Some("alpha"));

        let i2 = info(r2, 2);
        assert_eq!(i2.kind, GIT_REF_BRANCH);
        assert_eq!(name(i2), Some("beta"));

        let i3 = info(r2, 3);
        assert_eq!(i3.kind, GIT_REF_TAG);
        assert_eq!(name(i3), Some("v0.2.0"));

        let i4 = info(r2, 4);
        assert_eq!(i4.kind, GIT_REF_REMOTE);
        assert_eq!(name(i4), Some("origin/main"));

        // Check c1: local branch "old" + lightweight tag "v0.1.0"
        let r1 = lookup(refs, &sha1);
        assert!(!r1.is_null());
        assert_eq!((*r1).len, 2);
        assert_eq!(info(r1, 0).kind, GIT_REF_BRANCH);
        assert_eq!(name(info(r1, 0)), Some("old"));
        assert_eq!(info(r1, 1).kind, GIT_REF_TAG);
        assert_eq!(name(info(r1, 1)), Some("v0.1.0"));
        gffi::g_hash_table_unref(refs);

        // Detached HEAD on c1: HEAD detached on c1, main becomes regular local branch on c2
        assert_eq!(git_repository_set_head_detached(repo, &c1), 0);
        let refs = read_refs(Some(&repo_dir));
        let r1 = lookup(refs, &sha1);
        assert!(!r1.is_null());
        assert_eq!((*r1).len, 3);
        assert_eq!(info(r1, 0).kind, GIT_REF_HEAD);
        assert!(info(r1, 0).detached != 0);
        assert_eq!(name(info(r1, 0)), Some("HEAD"));

        let r2 = lookup(refs, &sha2);
        assert!(!r2.is_null());
        assert_eq!(info(r2, 0).kind, GIT_REF_BRANCH);
        assert_eq!(name(info(r2, 0)), Some("alpha"));
        gffi::g_hash_table_unref(refs);

        git_commit_free(obj1);
        git_commit_free(obj2);
        git_repository_free(repo);
    }
    fixture_teardown(dir);
}
