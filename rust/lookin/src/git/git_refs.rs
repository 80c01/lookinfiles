//! Branch and tag decorations of a git repository through libgit2
//! (git/git_refs.rs)

use crate::git::git_lib::git_lib_open;
use crate::glib::{self, cstr};
use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_void};

/// GitRefKind
pub const GIT_REF_HEAD: c_int = 0;
pub const GIT_REF_BRANCH: c_int = 1;
pub const GIT_REF_TAG: c_int = 2;
pub const GIT_REF_REMOTE: c_int = 3;

const REF_HEAD: c_int = 0;
const REF_BRANCH: c_int = 1;
const REF_TAG: c_int = 2;
const REF_REMOTE: c_int = 3;

/// A branch or a tag of a commit
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GitRefInfo {
    /// Without its refs/heads/... prefix, valid UTF-8
    pub name: Vec<u8>,
    /// GitRefKind
    pub kind: c_int,
    /// HEAD detached (kind GIT_REF_HEAD)
    pub detached: bool,
}

// libgit2 (git2.h)
type Repo = c_void;
type Reference = c_void;
type Object = c_void;
type RefIter = c_void;
const OBJECT_COMMIT: c_int = 1;
const REFERENCE_SYMBOLIC: c_int = 2;

extern "C" {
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

/// The badge label of a ref
pub fn display_name(name: &[u8], kind: c_int, detached: bool) -> Vec<u8> {
    match kind {
        REF_HEAD if detached => b"HEAD".to_vec(),
        REF_HEAD => [b"HEAD \xe2\x86\x92 ", name].concat(),
        REF_TAG => [b"tag: ", name].concat(),
        _ => name.to_vec(),
    }
}

/// The badge label of a ref: "HEAD → main", "tag: v1"...
pub fn git_ref_display_name(r: &GitRefInfo) -> Vec<u8> {
    display_name(&r.name, r.kind, r.detached)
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

/// The branches and tags of the work tree at root, by the SHA of their
/// commit, each list sorted by kind then name; None if root is not a
/// work tree
pub fn git_read_refs(root: &[u8]) -> Option<HashMap<Vec<u8>, Vec<GitRefInfo>>> {
    let repo = git_lib_open(root)?;
    // SAFETY: the repository opened (freed when dropped)
    let found = unsafe { read_refs(repo.as_raw()) };
    drop(repo);
    // The refs of each commit, in the order found, then sorted by kind and name
    let mut by_sha: HashMap<Vec<u8>, Vec<Found>> = HashMap::new();
    for f in found {
        by_sha.entry(f.sha.clone()).or_default().push(f);
    }
    let map = by_sha
        .into_iter()
        .map(|(sha, mut list)| {
            list.sort_by(|a, b| a.kind.cmp(&b.kind).then_with(|| a.name.cmp(&b.name)));
            let infos = list
                .iter()
                .map(|f| GitRefInfo { name: glib::make_valid(&f.name), kind: f.kind, detached: f.detached })
                .collect();
            (sha, infos)
        })
        .collect();
    Some(map)
}
