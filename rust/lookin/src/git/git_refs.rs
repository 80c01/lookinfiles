//! Branch and tag decorations of a git repository through libgit2
//! (src/git/git_refs.h)

use crate::glib::{self, cstr, strdup, GHashTable, GPtrArray, Gboolean};
use std::ffi::{c_char, c_int, c_uint, c_void};

/// GitRefKind
pub const GIT_REF_HEAD: c_int = 0;
pub const GIT_REF_BRANCH: c_int = 1;
pub const GIT_REF_TAG: c_int = 2;
pub const GIT_REF_REMOTE: c_int = 3;

const REF_HEAD: c_int = 0;
const REF_BRANCH: c_int = 1;
const REF_TAG: c_int = 2;
const REF_REMOTE: c_int = 3;

/// GitRefInfo: allocated with g_malloc0, freed by git_ref_info_free()
#[repr(C)]
pub struct GitRefInfo {
    pub name: *mut c_char,
    pub kind: c_int,
    pub detached: Gboolean,
}

// libgit2 (git2.h)
type Repo = c_void;
type Reference = c_void;
type Object = c_void;
type RefIter = c_void;
const REPOSITORY_OPEN_NO_SEARCH: c_uint = 1;
const OBJECT_COMMIT: c_int = 1;
const REFERENCE_SYMBOLIC: c_int = 2;

extern "C" {
    fn git_libgit2_init() -> c_int;
    fn git_repository_open_ext(out: *mut *mut Repo, path: *const c_char, flags: c_uint, ceiling_dirs: *const c_char) -> c_int;
    fn git_repository_is_bare(repo: *const Repo) -> c_int;
    fn git_repository_free(repo: *mut Repo);
    fn git_repository_head(out: *mut *mut Reference, repo: *mut Repo) -> c_int;
    fn git_repository_head_detached(repo: *mut Repo) -> c_int;
    fn git_reference_peel(out: *mut *mut Object, r: *const Reference, kind: c_int) -> c_int;
    fn git_reference_is_branch(r: *const Reference) -> c_int;
    fn git_reference_name(r: *const Reference) -> *const c_char;
    fn git_reference_type(r: *const Reference) -> c_int;
    fn git_reference_free(r: *mut Reference);
    fn git_reference_iterator_new(out: *mut *mut RefIter, repo: *mut Repo) -> c_int;
    fn git_reference_next(out: *mut *mut Reference, iter: *mut RefIter) -> c_int;
    fn git_reference_iterator_free(iter: *mut RefIter);
    fn git_object_id(obj: *const Object) -> *const c_void;
    fn git_object_free(obj: *mut Object);
    fn git_oid_tostr_s(oid: *const c_void) -> *mut c_char;
}

/// # Safety
/// `info` is NULL or a GitRefInfo of git_read_refs().
pub unsafe extern "C" fn git_ref_info_free(info: *mut c_void) {
    let r = info as *mut GitRefInfo;
    if r.is_null() {
        return;
    }
    glib::g_free((*r).name.cast());
    glib::g_free(r.cast());
}

/// The badge label of a ref
pub fn display_name(name: &[u8], kind: c_int, detached: bool) -> Vec<u8> {
    match kind {
        REF_HEAD if detached => b"HEAD".to_vec(),
        REF_HEAD => [b"HEAD \xe2\x86\x92 ", name].concat(),
        REF_TAG => [b"tag: ", name].concat(),
        _ => name.to_vec(),
    }
}

/// # Safety
/// `r` is NULL or a GitRefInfo.
pub unsafe extern "C" fn git_ref_display_name(r: *const GitRefInfo) -> *mut c_char {
    match r.as_ref().and_then(|r| cstr(r.name).map(|n| (n, r))) {
        Some((name, r)) => strdup(&display_name(name, r.kind, r.detached != 0)),
        None => strdup(b""),
    }
}

/// A ref found: the commit it points to, its name, kind and HEAD state
struct Found {
    sha: Vec<u8>,
    name: Vec<u8>,
    kind: c_int,
    detached: bool,
}

/// The SHA of the commit a reference points to
unsafe fn peeled_sha(r: *const Reference) -> Option<Vec<u8>> {
    let mut obj: *mut Object = std::ptr::null_mut();
    if git_reference_peel(&mut obj, r, OBJECT_COMMIT) != 0 {
        return None;
    }
    let sha = cstr(git_oid_tostr_s(git_object_id(obj))).unwrap_or_default().to_vec();
    git_object_free(obj);
    Some(sha)
}

/// The refs of the repository opened
unsafe fn read_refs(repo: *mut Repo) -> Vec<Found> {
    let mut found = Vec::new();
    // Record checked-out branch name, or detached HEAD directly
    let mut head_ref_name: Option<Vec<u8>> = None;
    let mut head: *mut Reference = std::ptr::null_mut();
    if git_repository_head(&mut head, repo) == 0 {
        if git_repository_head_detached(repo) == 1 {
            if let Some(sha) = peeled_sha(head) {
                found.push(Found { sha, name: b"HEAD".to_vec(), kind: REF_HEAD, detached: true });
            }
        } else if git_reference_is_branch(head) != 0 {
            head_ref_name = cstr(git_reference_name(head)).map(<[u8]>::to_vec);
        }
        git_reference_free(head);
    }
    let mut iter: *mut RefIter = std::ptr::null_mut();
    if git_reference_iterator_new(&mut iter, repo) == 0 {
        let mut r: *mut Reference = std::ptr::null_mut();
        while git_reference_next(&mut r, iter) == 0 {
            if git_reference_type(r) != REFERENCE_SYMBOLIC {
                let full = cstr(git_reference_name(r)).unwrap_or_default();
                let named = if let Some(n) = full.strip_prefix(b"refs/heads/") {
                    Some((n, if head_ref_name.as_deref() == Some(full) { REF_HEAD } else { REF_BRANCH }))
                } else if let Some(n) = full.strip_prefix(b"refs/tags/") {
                    Some((n, REF_TAG))
                } else {
                    full.strip_prefix(b"refs/remotes/").map(|n| (n, REF_REMOTE))
                };
                if let Some((name, kind)) = named.filter(|(n, _)| !n.is_empty()) {
                    if let Some(sha) = peeled_sha(r) {
                        found.push(Found { sha, name: name.to_vec(), kind, detached: false });
                    }
                }
            }
            git_reference_free(r);
        }
        git_reference_iterator_free(iter);
    }
    found
}

/// # Safety
/// `root` is NULL or a C string.
pub unsafe extern "C" fn git_read_refs(root: *const c_char) -> *mut GHashTable {
    static INIT: std::sync::Once = std::sync::Once::new();
    if root.is_null() {
        return std::ptr::null_mut();
    }
    INIT.call_once(|| {
        git_libgit2_init();
    });
    let mut repo: *mut Repo = std::ptr::null_mut();
    if git_repository_open_ext(&mut repo, root, REPOSITORY_OPEN_NO_SEARCH, std::ptr::null()) != 0 {
        return std::ptr::null_mut();
    }
    if git_repository_is_bare(repo) != 0 {
        git_repository_free(repo);
        return std::ptr::null_mut();
    }
    let found = read_refs(repo);
    git_repository_free(repo);
    // The refs of each commit, in the order found, then sorted by kind and name
    let mut by_sha: Vec<(Vec<u8>, Vec<Found>)> = Vec::new();
    for f in found {
        match by_sha.iter_mut().find(|(sha, _)| *sha == f.sha) {
            Some((_, list)) => list.push(f),
            None => by_sha.push((f.sha.clone(), vec![f])),
        }
    }
    unsafe extern "C" fn unref(p: *mut c_void) {
        glib::g_ptr_array_unref(p.cast());
    }
    let map = glib::g_hash_table_new_full(glib::g_str_hash, glib::g_str_equal, Some(glib::g_free), Some(unref));
    for (sha, mut list) in by_sha {
        list.sort_by(|a, b| a.kind.cmp(&b.kind).then_with(|| a.name.cmp(&b.name)));
        let items: Vec<*mut GitRefInfo> = list
            .iter()
            .map(|f| {
                let p = glib::g_malloc0(std::mem::size_of::<GitRefInfo>()) as *mut GitRefInfo;
                *p = GitRefInfo { name: strdup(&glib::make_valid(&f.name)), kind: f.kind, detached: f.detached as Gboolean };
                p
            })
            .collect();
        let array: *mut GPtrArray = glib::ptr_array_from(&items, git_ref_info_free);
        glib::g_hash_table_insert(map, strdup(&sha).cast(), array.cast());
    }
    map
}
