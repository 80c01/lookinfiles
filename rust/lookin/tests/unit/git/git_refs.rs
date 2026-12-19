//! git_refs (libgit2 ref/tag decorations).

use crate::support::{tmp_dir, Suite};
use lookin::git::git_refs::*;
use std::collections::HashMap;
use std::ffi::{c_int, CStr};
use std::path::{Path, PathBuf};

pub const SUITE: Suite = Suite {
    name: "git_refs",
    display: false,
    cases: &[("display_names", display_names), ("branches_and_tags", branches_and_tags)],
    ..Suite::BASE
};

// GitRefKind (git_refs.rs)
use lookin::git::git_refs::{GIT_REF_BRANCH, GIT_REF_HEAD, GIT_REF_REMOTE, GIT_REF_TAG};

fn fixture_setup() -> PathBuf {
    let tmp = tmp_dir("git_refs_test_XXXXXX");
    std::fs::canonicalize(&tmp).unwrap()
}

fn fixture_teardown(dir: PathBuf) {
    let _ = std::fs::remove_dir_all(dir);
}

fn commit_file(repo: &git2::Repository, repo_dir: &Path, rel: &str, text: &str, msg: &str) -> git2::Oid {
    std::fs::write(repo_dir.join(rel), text).unwrap();
    let mut idx = repo.index().unwrap();
    idx.add_path(Path::new(rel)).unwrap();
    idx.write().unwrap();
    let tree_oid = idx.write_tree().unwrap();
    let tree = repo.find_tree(tree_oid).unwrap();
    let sig = git2::Signature::new("Ada", "ada@example.org", &git2::Time::new(1700000000, 0)).unwrap();
    let parent = repo.refname_to_id("HEAD").ok().map(|id| repo.find_commit(id).unwrap());
    let parents: Vec<&git2::Commit> = parent.iter().collect();
    repo.commit(Some("HEAD"), &sig, &sig, msg, &tree, &parents).unwrap()
}

fn display(name: &CStr, kind: c_int, detached: bool) -> String {
    let info = GitRefInfo { name: name.to_bytes().to_vec(), kind, detached };
    String::from_utf8(git_ref_display_name(&info)).unwrap()
}

fn display_names() {
    assert_eq!(display(c"main", GIT_REF_HEAD, false), "HEAD \u{2192} main");
    assert_eq!(display(c"HEAD", GIT_REF_HEAD, true), "HEAD");
    assert_eq!(display(c"feat/ui", GIT_REF_BRANCH, false), "feat/ui");
    assert_eq!(display(c"v0.20.0", GIT_REF_TAG, false), "tag: v0.20.0");
    assert_eq!(display(c"origin/main", GIT_REF_REMOTE, false), "origin/main");
}

type Refs = HashMap<Vec<u8>, Vec<GitRefInfo>>;

fn read_refs(root: Option<&Path>) -> Option<Refs> {
    git_read_refs(root?.to_str().unwrap().as_bytes())
}

/// The refs of a commit, None if none
fn lookup<'a>(refs: &'a Refs, sha: &str) -> Option<&'a Vec<GitRefInfo>> {
    refs.get(sha.as_bytes())
}

fn info(a: &[GitRefInfo], i: usize) -> &GitRefInfo {
    assert!(i < a.len());
    &a[i]
}

fn name(i: &GitRefInfo) -> Option<&str> {
    std::str::from_utf8(&i.name).ok()
}

fn branches_and_tags() {
    let dir = fixture_setup();
    assert!(read_refs(None).is_none());
    assert!(read_refs(Some(&dir)).is_none());

    let repo_dir = dir.join("repo");
    {
        let repo = git2::Repository::init(&repo_dir).unwrap();

        // Unborn repo: empty map
        let refs = read_refs(Some(&repo_dir));
        assert!(refs.is_some());
        assert_eq!(refs.unwrap().len(), 0);

        // Two commits on default branch (force "main")
        repo.set_head("refs/heads/main").unwrap();
        let c1 = commit_file(&repo, &repo_dir, "a.txt", "1\n", "First");
        let c2 = commit_file(&repo, &repo_dir, "a.txt", "2\n", "Second");

        let sha1 = c1.to_string();
        let sha2 = c2.to_string();

        let obj1 = repo.find_commit(c1).unwrap();
        let obj2 = repo.find_commit(c2).unwrap();

        // Local branches on c2 and c1
        repo.branch("beta", &obj2, false).unwrap();
        repo.branch("alpha", &obj2, false).unwrap();
        repo.branch("old", &obj1, false).unwrap();

        // Lightweight tag on c1, annotated tag on c2
        repo.tag_lightweight("v0.1.0", obj1.as_object(), false).unwrap();
        let sig = git2::Signature::new("Ada", "ada@example.org", &git2::Time::new(1700000100, 0)).unwrap();
        repo.tag("v0.2.0", obj2.as_object(), &sig, "Release 0.2", false).unwrap();

        // Remote branch and symbolic remote HEAD (should be skipped)
        repo.reference("refs/remotes/origin/main", c2, false, "").unwrap();
        repo.reference_symbolic("refs/remotes/origin/HEAD", "refs/remotes/origin/main", false, "").unwrap();

        let refs = read_refs(Some(&repo_dir));
        assert!(refs.is_some());
        let refs = refs.unwrap();
        assert_eq!(refs.len(), 2);

        // Check c2 ordering: HEAD (main), local branches (alpha, beta), tag (v0.2.0), remote (origin/main)
        let r2 = lookup(&refs, &sha2);
        assert!(r2.is_some());
        let r2 = r2.unwrap();
        assert_eq!(r2.len(), 5);

        let i0 = info(r2, 0);
        assert_eq!(i0.kind, GIT_REF_HEAD);
        assert!(!i0.detached);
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
        let r1 = lookup(&refs, &sha1);
        assert!(r1.is_some());
        let r1 = r1.unwrap();
        assert_eq!(r1.len(), 2);
        assert_eq!(info(r1, 0).kind, GIT_REF_BRANCH);
        assert_eq!(name(info(r1, 0)), Some("old"));
        assert_eq!(info(r1, 1).kind, GIT_REF_TAG);
        assert_eq!(name(info(r1, 1)), Some("v0.1.0"));
        drop(refs);

        // Detached HEAD on c1: HEAD detached on c1, main becomes regular local branch on c2
        repo.set_head_detached(c1).unwrap();
        let refs = read_refs(Some(&repo_dir)).unwrap();
        let r1 = lookup(&refs, &sha1);
        assert!(r1.is_some());
        let r1 = r1.unwrap();
        assert_eq!(r1.len(), 3);
        assert_eq!(info(r1, 0).kind, GIT_REF_HEAD);
        assert!(info(r1, 0).detached);
        assert_eq!(name(info(r1, 0)), Some("HEAD"));

        let r2 = lookup(&refs, &sha2);
        assert!(r2.is_some());
        let r2 = r2.unwrap();
        assert_eq!(info(r2, 0).kind, GIT_REF_BRANCH);
        assert_eq!(name(info(r2, 0)), Some("alpha"));
    }
    fixture_teardown(dir);
}
