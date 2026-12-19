//! Branch and tag decorations of a git repository through libgit2
//! (git/git_refs.rs)

#![forbid(unsafe_code)]

use crate::git::git_lib::git_lib_repo;
use crate::glib;
use std::collections::HashMap;
use std::ffi::c_int;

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
fn peeled_sha(r: &git2::Reference) -> Option<Vec<u8>> {
    let obj = r.peel(git2::ObjectType::Commit).ok()?;
    Some(obj.id().to_string().into_bytes())
}

/// The refs of the repository opened
fn read_refs(repo: &git2::Repository) -> Vec<Found> {
    let mut found = Vec::new();
    // Record checked-out branch name, or detached HEAD directly
    let mut head_ref_name: Option<Vec<u8>> = None;
    if let Ok(head) = repo.head() {
        if repo.head_detached().unwrap_or(false) {
            if let Some(sha) = peeled_sha(&head) {
                found.push(Found { sha, name: b"HEAD".to_vec(), kind: REF_HEAD, detached: true });
            }
        } else if head.is_branch() {
            head_ref_name = Some(head.name_bytes().to_vec());
        }
    }
    if let Ok(refs) = repo.references() {
        for r in refs {
            let Ok(r) = r else { break };
            if r.kind() == Some(git2::ReferenceType::Symbolic) {
                continue;
            }
            let full = r.name_bytes();
            let named = if let Some(n) = full.strip_prefix(b"refs/heads/") {
                Some((n, if head_ref_name.as_deref() == Some(full) { REF_HEAD } else { REF_BRANCH }))
            } else if let Some(n) = full.strip_prefix(b"refs/tags/") {
                Some((n, REF_TAG))
            } else {
                full.strip_prefix(b"refs/remotes/").map(|n| (n, REF_REMOTE))
            };
            if let Some((name, kind)) = named.filter(|(n, _)| !n.is_empty()) {
                if let Some(sha) = peeled_sha(&r) {
                    found.push(Found { sha, name: name.to_vec(), kind, detached: false });
                }
            }
        }
    }
    found
}

/// The branches and tags of the work tree at root, by the SHA of their
/// commit, each list sorted by kind then name; None if root is not a
/// work tree
pub fn git_read_refs(root: &[u8]) -> Option<HashMap<Vec<u8>, Vec<GitRefInfo>>> {
    let repo = git_lib_repo(root)?;
    let found = read_refs(&repo);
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
