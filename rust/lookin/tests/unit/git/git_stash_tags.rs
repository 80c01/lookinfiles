//! git_stash_tags. Each case works in a fresh temporary directory;
//! repositories, tags and stashes are made with libgit2 (no git program
//! needed).

use crate::support::{tmp_dir, Suite};
use lookin::git::git_stash_tags::*;
use std::ffi::CString;
use std::path::{Path, PathBuf};

pub const SUITE: Suite = Suite {
    name: "git_stash_tags",
    display: false,
    cases: &[("tags", tags), ("stashes", stashes), ("none", none), ("not_a_repo", not_a_repo)],
    ..Suite::BASE
};

type Oid = git2::Oid;

struct Fixture {
    /// the work tree
    dir: PathBuf,
    repo: git2::Repository,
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
    let mut index = fx.repo.index().unwrap();
    index.add_path(Path::new(rel)).unwrap();
    index.write().unwrap();
}

fn sig(name: &str, email: &str, time: i64, offset: i32) -> git2::Signature<'static> {
    git2::Signature::new(name, email, &git2::Time::new(time, offset)).unwrap()
}

/// Commit the index on HEAD at time, with message; its id in *id
fn commit(fx: &Fixture, time: i64, message: &str, id: &mut Oid) {
    let repo = &fx.repo;
    let tree = repo.find_tree(repo.index().unwrap().write_tree().unwrap()).unwrap();
    let sig = sig("Test", "test@example.com", time, 0);
    let parent = repo.revparse_single("HEAD").ok().map(|p| p.peel_to_commit().unwrap());
    let parents: Vec<&git2::Commit> = parent.iter().collect();
    *id = repo.commit(Some("HEAD"), &sig, &sig, message, &tree, &parents).unwrap();
}

fn fixture_setup() -> Fixture {
    let tmp = tmp_dir("git_stash_tags_test_XXXXXX");
    let dir = std::fs::canonicalize(&tmp).unwrap();
    let repo = git2::Repository::init(&dir).unwrap();
    Fixture { dir, repo }
}

fn fixture_teardown(fx: Fixture) {
    let Fixture { dir, repo } = fx;
    drop(repo);
    let _ = std::fs::remove_dir_all(&dir);
}

fn oid_str(id: &Oid) -> String {
    id.to_string()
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
    let (mut first, mut second) = (Oid::zero(), Oid::zero());
    put(&fx, "a.txt", "one\n");
    stage(&fx, "a.txt");
    commit(&fx, 1700000000, "First commit\n\nWith a body\n", &mut first);
    put(&fx, "a.txt", "two\n");
    stage(&fx, "a.txt");
    commit(&fx, 1700001000, "Second commit\n", &mut second);

    {
        let obj = fx.repo.find_object(first, Some(git2::ObjectType::Commit)).unwrap();
        fx.repo.tag_lightweight("v0.1", &obj, false).unwrap();
        let tagger = sig("Tagger", "tagger@example.com", 1700002000, 60);
        let obj = fx.repo.find_object(second, Some(git2::ObjectType::Commit)).unwrap();
        fx.repo.tag("v1.0", &obj, &tagger, "Release 1.0\n\nNotes\n", false).unwrap();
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
    let mut fx = fixture_setup();
    let mut id = Oid::zero();
    put(&fx, "a.txt", "one\n");
    stage(&fx, "a.txt");
    commit(&fx, 1700000000, "Base\n", &mut id);

    let stasher = sig("Test", "test@example.com", 1700003000, 0);
    put(&fx, "a.txt", "changed\n");
    fx.repo.stash_save(&stasher, "first try", Some(git2::StashFlags::DEFAULT)).unwrap();
    put(&fx, "a.txt", "again\n");
    put(&fx, "new.txt", "brand new\n");
    id = fx.repo.stash_save(&stasher, "second try", Some(git2::StashFlags::INCLUDE_UNTRACKED)).unwrap();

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
    let mut id = Oid::zero();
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
