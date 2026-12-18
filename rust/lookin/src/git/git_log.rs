//! The history of a repository through libgit2, filtered by words and by a
//! path (git/git_log.rs). Worker threads only.

use super::git_lib::{git_lib_open, git_lib_short_id};
use super::git_utils::{git_relative_date, GitCommitInfo};
use crate::glib;
use gtk4::gio;
use gtk4::prelude::CancellableExt;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;

type Repo = c_void;
type Object = c_void;
type Revwalk = c_void;
type Tree = c_void;

#[repr(C)]
#[derive(Clone, Copy)]
struct Oid {
    id: [u8; 20],
}

#[repr(C)]
struct GitTime {
    time: i64,
    offset: c_int,
    sign: c_char,
}

#[repr(C)]
struct Signature {
    name: *mut c_char,
    email: *mut c_char,
    when: GitTime,
}

const SORT_TOPOLOGICAL: c_uint = 1;
const SORT_TIME: c_uint = 2;
/// Commits looked at between two checks of the cancellable
const LOG_CANCEL_STEP: u32 = 256;

extern "C" {
    fn git_commit_lookup(out: *mut *mut Object, repo: *mut Repo, id: *const Oid) -> c_int;
    fn git_commit_author(commit: *const Object) -> *const Signature;
    fn git_commit_message(commit: *const Object) -> *const c_char;
    fn git_commit_summary(commit: *mut Object) -> *const c_char;
    fn git_commit_tree(out: *mut *mut c_void, commit: *const Object) -> c_int;
    fn git_tree_entry_bypath(out: *mut *mut c_void, root: *const c_void, path: *const c_char) -> c_int;
    fn git_tree_entry_id(entry: *const c_void) -> *const c_void;
    fn git_tree_entry_free(entry: *mut c_void);
    fn git_tree_free(tree: *mut Tree);
    fn git_commit_parentcount(commit: *const Object) -> c_uint;
    fn git_commit_parent(out: *mut *mut Object, commit: *const Object, n: c_uint) -> c_int;
    fn git_commit_free(commit: *mut Object);
    fn git_oid_equal(a: *const Oid, b: *const Oid) -> c_int;
    fn git_revwalk_new(out: *mut *mut Revwalk, repo: *mut Repo) -> c_int;
    fn git_revwalk_sorting(walk: *mut Revwalk, mode: c_uint) -> c_int;
    fn git_revwalk_push_glob(walk: *mut Revwalk, glob: *const c_char) -> c_int;
    fn git_revwalk_push_head(walk: *mut Revwalk) -> c_int;
    fn git_revwalk_next(out: *mut Oid, walk: *mut Revwalk) -> c_int;
    fn git_revwalk_free(walk: *mut Revwalk);
    fn git_oid_tostr_s(oid: *const c_void) -> *mut c_char;
    fn git_oid_tostr(out: *mut c_char, n: usize, id: *const Oid) -> *mut c_char;
    fn git_commit_time(commit: *const Object) -> i64;
    fn git_commit_parent_id(commit: *const Object, n: c_uint) -> *const Oid;
}

unsafe fn bytes<'a>(p: *const c_char) -> &'a [u8] {
    if p.is_null() {
        b""
    } else {
        CStr::from_ptr(p).to_bytes()
    }
}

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
unsafe fn commit_matches(c: *mut Object, hash: &[u8], words: Option<&[Vec<u8>]>) -> bool {
    let Some(words) = words else { return true };
    let author = git_commit_author(c);
    let (name, email) = match author.as_ref() {
        Some(a) => (bytes(a.name), bytes(a.email)),
        None => (&b""[..], &b""[..]),
    };
    // The message is read up to its NUL, as printf's %s does
    let mut text = bytes(git_commit_message(c)).to_vec();
    text.push(b'\n');
    text.extend_from_slice(name);
    text.extend_from_slice(b" <");
    text.extend_from_slice(email);
    text.extend_from_slice(b">\n");
    text.extend_from_slice(hash);
    let folded = glib::casefold(&glib::make_valid(&text));
    words.iter().all(|w| contains(&folded, glib::until_nul(w)))
}

/// The object at path (a file or a folder) in the tree of c
unsafe fn path_oid(c: *mut Object, path: *const c_char) -> Option<Oid> {
    let mut tree = null_mut();
    if git_commit_tree(&mut tree, c) != 0 {
        return None;
    }
    let mut entry = null_mut();
    let found = git_tree_entry_bypath(&mut entry, tree, path) == 0;
    let oid = if found { Some(*git_tree_entry_id(entry).cast::<Oid>()) } else { None };
    git_tree_entry_free(entry);
    git_tree_free(tree);
    oid
}

/// c changed path, as `git log -- path` shows it: path differs from every
/// parent; a root commit when it has path
unsafe fn commit_touches(c: *mut Object, path: *const c_char) -> bool {
    let mine = path_oid(c, path);
    let n = git_commit_parentcount(c);
    if n == 0 {
        return mine.is_some();
    }
    for i in 0..n {
        let mut parent = null_mut();
        if git_commit_parent(&mut parent, c, i) != 0 {
            continue;
        }
        let theirs = path_oid(parent, path);
        git_commit_free(parent);
        let same = match (&mine, &theirs) {
            (None, None) => true,
            (Some(a), Some(b)) => git_oid_equal(a, b) != 0,
            _ => false,
        };
        if same {
            return false; // same as this parent
        }
    }
    true
}

unsafe fn commit_info(c: *mut Object, hash: &[u8], now: i64) -> GitCommitInfo {
    let author = git_commit_author(c);
    let name = author.as_ref().map_or(&b""[..], |a| bytes(a.name));
    let mut message = glib::make_valid(bytes(git_commit_message(c)));
    while message.last().is_some_and(|b| b.is_ascii_whitespace()) {
        message.pop();
    }
    let time = git_commit_time(c);
    let parents: Vec<Vec<u8>> = (0..git_commit_parentcount(c))
        .map(|p| {
            let mut sha = [0 as c_char; 65]; // not git_oid_tostr_s(): its buffer holds hash
            bytes(git_oid_tostr(sha.as_mut_ptr(), sha.len(), git_commit_parent_id(c, p))).to_vec()
        })
        .collect();
    GitCommitInfo {
        hash: glib::cstring(hash),
        short_hash: glib::cstring(&git_lib_short_id(c)),
        subject: glib::cstring(&glib::make_valid(bytes(git_commit_summary(c)))),
        message: glib::cstring(&message),
        author: glib::cstring(&glib::make_valid(name)),
        date: glib::cstring(&glib::take(git_relative_date(now - time)).unwrap_or_default()),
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
    let repo = git_lib_open(root)?;
    let path = path.map(glib::cstring);
    // SAFETY: the repository opened, kept until the end; a C string or None
    unsafe { read_log(repo.as_raw(), skip, max, words, path.as_deref(), all_branches, cancellable) }
}

unsafe fn read_log(repo: *mut Repo, mut skip: c_uint, max: c_uint, words: Option<&[Vec<u8>]>, path: Option<&CStr>,
                   all_branches: bool, cancellable: Option<&gio::Cancellable>)
                   -> Option<(Vec<GitCommitInfo>, bool)> {
    let mut commits = Vec::new();
    let mut more = false;
    let mut walk = null_mut();
    if git_revwalk_new(&mut walk, repo) == 0 {
        // Children before their parents (the graph needs it), newest first
        git_revwalk_sorting(walk, SORT_TOPOLOGICAL | SORT_TIME);
        let now = gtk4::glib::real_time() / 1_000_000;
        let mut oid = Oid { id: [0; 20] };
        let mut seen = 0u32;
        let mut cancelled = false;
        if all_branches {
            // refs that are not commits are left out
            git_revwalk_push_glob(walk, c"heads".as_ptr());
            git_revwalk_push_glob(walk, c"remotes".as_ptr());
            git_revwalk_push_glob(walk, c"tags".as_ptr());
        }
        if git_revwalk_push_head(walk) == 0 {
            // fails without commits
            while git_revwalk_next(&mut oid, walk) == 0 {
                seen = seen.wrapping_add(1);
                if seen % LOG_CANCEL_STEP == 0 && cancellable.is_some_and(|c| c.is_cancelled()) {
                    cancelled = true;
                    break;
                }
                let mut c = null_mut();
                if git_commit_lookup(&mut c, repo, &oid) != 0 {
                    continue;
                }
                let hash = bytes(git_oid_tostr_s((&oid as *const Oid).cast())).to_vec();
                if !commit_matches(c, &hash, words) || path.is_some_and(|p| !commit_touches(c, p.as_ptr())) {
                    git_commit_free(c);
                    continue;
                }
                if skip > 0 {
                    // on an earlier page
                    skip -= 1;
                    git_commit_free(c);
                    continue;
                }
                if commits.len() == max as usize {
                    // one more is kept: there are more
                    more = true;
                    git_commit_free(c);
                    break;
                }
                commits.push(commit_info(c, &hash, now));
                git_commit_free(c);
            }
        }
        git_revwalk_free(walk);
        if cancelled {
            return None;
        }
    }
    Some((commits, more))
}
