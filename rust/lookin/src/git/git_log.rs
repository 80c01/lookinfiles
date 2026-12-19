//! The history of a repository through libgit2, filtered by words and by a
//! path (git/git_log.rs). Worker threads only.

#![forbid(unsafe_code)]

use super::git_lib::{git_lib_object_short_id, git_lib_repo};
use super::git_utils::{git_relative_date, GitCommitInfo};
use crate::glib;
use gtk4::gio;
use gtk4::prelude::CancellableExt;
use std::ffi::c_uint;
use std::path::Path;

/// Commits looked at between two checks of the cancellable
const LOG_CANCEL_STEP: u32 = 256;

/// The words of a history filter, casefolded; None when there are none
pub fn git_log_words(text: &[u8]) -> Option<Vec<Vec<u8>>> {
    let folded = glib::casefold(glib::until_nul(text));
    let words: Vec<Vec<u8>> =
        folded.split(|&b| b == b' ' || b == b'\t').filter(|w| !w.is_empty()).map(<[u8]>::to_vec).collect();
    (!words.is_empty()).then_some(words)
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    needle.is_empty() || hay.windows(needle.len()).any(|w| w == needle)
}

/// Every word is in the message, the author's name or email, or the hash
fn commit_matches(c: &git2::Commit, hash: &[u8], words: Option<&[Vec<u8>]>) -> bool {
    let Some(words) = words else { return true };
    let author = c.author();
    // The message is read up to its NUL, as printf's %s does
    let mut text = c.message_bytes().to_vec();
    text.push(b'\n');
    text.extend_from_slice(author.name_bytes());
    text.extend_from_slice(b" <");
    text.extend_from_slice(author.email_bytes());
    text.extend_from_slice(b">\n");
    text.extend_from_slice(hash);
    let folded = glib::casefold(&glib::make_valid(&text));
    words.iter().all(|w| contains(&folded, glib::until_nul(w)))
}

/// The object at path (a file or a folder) in the tree of c
fn path_oid(c: &git2::Commit, path: &Path) -> Option<git2::Oid> {
    let tree = c.tree().ok()?;
    let entry = tree.get_path(path).ok()?;
    Some(entry.id())
}

/// c changed path, as `git log -- path` shows it: path differs from every
/// parent; a root commit when it has path
fn commit_touches(c: &git2::Commit, path: &Path) -> bool {
    let mine = path_oid(c, path);
    let n = c.parent_count();
    if n == 0 {
        return mine.is_some();
    }
    for i in 0..n {
        let Ok(parent) = c.parent(i) else { continue };
        if path_oid(&parent, path) == mine {
            return false; // same as this parent
        }
    }
    true
}

fn commit_info(c: &git2::Commit, hash: &[u8], now: i64) -> GitCommitInfo {
    let author = c.author();
    let mut message = glib::make_valid(c.message_bytes());
    while message.last().is_some_and(|b| b.is_ascii_whitespace()) {
        message.pop();
    }
    let time = c.time().seconds();
    let parents: Vec<Vec<u8>> = c.parent_ids().map(|id| id.to_string().into_bytes()).collect();
    GitCommitInfo {
        hash: glib::cstring(hash),
        short_hash: glib::cstring(&git_lib_object_short_id(c.as_object())),
        subject: glib::cstring(&glib::make_valid(c.summary_bytes().unwrap_or_default())),
        message: glib::cstring(&message),
        author: glib::cstring(&glib::make_valid(author.name_bytes())),
        date: git_relative_date(now - time),
        time,
        parents,
    }
}

/// The commits of the work tree at root, newest first (children before
/// their parents): the first max of those that hold every word and changed
/// path, after skip of them, and whether there are more; None if root is no
/// work tree or when cancelled
pub fn git_read_log(root: &[u8], skip: c_uint, max: c_uint, words: Option<&[Vec<u8>]>, path: Option<&[u8]>,
                    all_branches: bool, cancellable: Option<&gio::Cancellable>)
                    -> Option<(Vec<GitCommitInfo>, bool)> {
    let repo = git_lib_repo(root)?;
    let path = path.map(|p| glib::path_from_bytes(glib::until_nul(p)));
    read_log(&repo, skip, max, words, path.as_deref(), all_branches, cancellable)
}

fn read_log(repo: &git2::Repository, mut skip: c_uint, max: c_uint, words: Option<&[Vec<u8>]>, path: Option<&Path>,
            all_branches: bool, cancellable: Option<&gio::Cancellable>)
            -> Option<(Vec<GitCommitInfo>, bool)> {
    let mut commits = Vec::new();
    let mut more = false;
    let Ok(mut walk) = repo.revwalk() else { return Some((commits, more)) };
    // Children before their parents (the graph needs it), newest first
    let _ = walk.set_sorting(git2::Sort::TOPOLOGICAL | git2::Sort::TIME);
    let now = gtk4::glib::real_time() / 1_000_000;
    let mut seen = 0u32;
    if all_branches {
        // refs that are not commits are left out
        let _ = walk.push_glob("heads");
        let _ = walk.push_glob("remotes");
        let _ = walk.push_glob("tags");
    }
    if walk.push_head().is_err() {
        // fails without commits
        return Some((commits, more));
    }
    while let Some(Ok(oid)) = walk.next() {
        seen = seen.wrapping_add(1);
        if seen % LOG_CANCEL_STEP == 0 && cancellable.is_some_and(|c| c.is_cancelled()) {
            return None;
        }
        let Ok(c) = repo.find_commit(oid) else { continue };
        let hash = oid.to_string().into_bytes();
        if !commit_matches(&c, &hash, words) || path.is_some_and(|p| !commit_touches(&c, p)) {
            continue;
        }
        if skip > 0 {
            // on an earlier page
            skip -= 1;
            continue;
        }
        if commits.len() == max as usize {
            // one more is kept: there are more
            more = true;
            break;
        }
        commits.push(commit_info(&c, &hash, now));
    }
    Some((commits, more))
}
