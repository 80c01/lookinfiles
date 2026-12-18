//! Git on a remote machine, through commands run there
//! (git/git_remote.rs)

use crate::core::ssh_session::ssh_session_quote;
use crate::core::vfs::vfs_exec;
use crate::git::git_state::{git_state_badges, git_state_new, git_state_set_branch, GitState};
use crate::git::git_utils::{canonical, git_parse_porcelain, GitBranchInfo};
use crate::glib::{self, cstring, Gboolean, GHashTable};
use gtk4::gio;
use gtk4::glib as glib_rs;
use gtk4::glib::translate::from_glib_full;
use gtk4::prelude::*;
use std::collections::HashSet;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;

// GitFileKind
const FILE_TRACKED: c_int = 0;
const FILE_UNTRACKED: c_int = 1;
/// Repositories directly below a folder in none, scanned at most (as
/// scan_git_statuses() looks at them)
const CHILD_REPOS_MAX: c_uint = 50;

const STATUS_COMMAND: &CStr = c"git rev-parse --show-prefix 2>/dev/null || exit 3; printf '\\0'; git status --porcelain=v1 -z --branch --untracked-files=all 2>/dev/null; exit 0";
const CHILDREN_COMMAND: &CStr = c"for d in */.git; do [ -e \"$d\" ] && printf '%s\\0' \"${d%/.git}\"; done; exit 0";
const BRANCHES_COMMAND: &CStr = c"git for-each-ref --format='%(HEAD)%09%(refname)' refs/heads refs/remotes 2>/dev/null";
const FILES_COMMAND: &CStr = c"git ls-files -z -c 2>/dev/null && printf '\\001\\0' && git ls-files -z -o --exclude-standard 2>/dev/null";

/// The output of command run in dir (None for no output) and its exit
/// status; the error when it could not run
fn exec(dir: &[u8], command: &CStr, cancel: Option<&gio::Cancellable>)
        -> Result<(Option<glib_rs::Bytes>, c_int), glib_rs::Error> {
    let dir = cstring(dir);
    let mut status = 0;
    let mut out: *mut c_void = null_mut();
    let mut error: *mut c_void = null_mut();
    // SAFETY: C strings, a GCancellable or NULL, locations; the output is a
    // new GBytes or NULL, the error a new GError or NULL
    unsafe {
        let ran = vfs_exec(dir.as_ptr(), command.as_ptr(), null_mut(), cancel.map_or(null_mut(), |c| c.as_ptr().cast()),
                           &mut status, &mut out, &mut error) != 0;
        let out: Option<glib_rs::Bytes> = from_glib_full(out as *mut glib_rs::ffi::GBytes);
        let error: Option<glib_rs::Error> = from_glib_full(error as *mut glib_rs::ffi::GError);
        match (ran, error) {
            (true, _) => Ok((out, status)),
            (false, Some(e)) => Err(e),
            (false, None) => Err(glib_rs::Error::new(gio::IOErrorEnum::Failed, "")),
        }
    }
}

/// exec() without the error
fn run(dir: &[u8], command: &CStr, cancel: Option<&gio::Cancellable>) -> Option<(Option<glib_rs::Bytes>, c_int)> {
    exec(dir, command, cancel).ok()
}

/// ssh_session_quote() of arg
fn quote(arg: &[u8]) -> Vec<u8> {
    ssh_session_quote(arg)
}

/// dir less the folders of prefix ("a/b/": two), or None when it has fewer
fn strip_prefix(dir: &[u8], prefix: &[u8]) -> Option<Vec<u8>> {
    let mut root = canonical(dir);
    for _ in prefix.iter().filter(|&&c| c == b'/') {
        let up = glib::dirname(&root);
        if up == root {
            return None;
        }
        root = up;
    }
    Some(root)
}

/// The statuses of `git status --porcelain=v1 -z --branch` output for the
/// work tree at root, with the branch, the upstream and the counts
fn parse_porcelain(root: &[u8], data: &[u8]) -> (*mut GHashTable, Option<Vec<u8>>, Gboolean, c_uint, c_uint) {
    let root = cstring(root);
    let mut branch: *mut c_char = null_mut();
    let mut upstream: Gboolean = 0;
    let (mut ahead, mut behind) = (0, 0);
    // SAFETY: a C string, the pointer and length of data, out locations;
    // the table and the branch are new
    unsafe {
        let badges = git_parse_porcelain(root.as_ptr(), data.as_ptr().cast(), data.len(), &mut branch, &mut upstream,
                                         &mut ahead, &mut behind);
        (badges, glib::take(branch), upstream, ahead, behind)
    }
}

/// A new state of statuses (taken; NULL: none) for the work tree at root
fn state_new(statuses: *mut GHashTable, root: Option<&[u8]>, upstream: Gboolean, ahead: c_uint, behind: c_uint,
             branch: Option<&[u8]>)
             -> Box<GitState> {
    let root = root.map(cstring);
    let branch = branch.map(cstring);
    // SAFETY: a table of strings or NULL, handed over; C strings or NULL;
    // the state made is owned by the box
    unsafe {
        let state = git_state_new(statuses, root.as_ref().map_or(std::ptr::null(), |r| r.as_ptr()), upstream, ahead,
                                  behind);
        git_state_set_branch(state, branch.as_ref().map_or(std::ptr::null(), |b| b.as_ptr()));
        Box::from_raw(state)
    }
}

/// The state of the repository dir is in, from the output of
/// STATUS_COMMAND run in dir; None when that output is not one
pub fn git_remote_parse(dir: &[u8], data: &[u8]) -> Option<Box<GitState>> {
    let nl = data.iter().position(|&c| c == b'\n')?;
    if nl + 1 >= data.len() || data[nl + 1] != 0 {
        return None;
    }
    let root = strip_prefix(dir, &data[..nl])?;
    let (badges, branch, upstream, ahead, behind) = parse_porcelain(&root, &data[nl + 2..]);
    Some(state_new(badges, Some(&root), upstream, ahead, behind, branch.as_deref()))
}

/// The branches of `git for-each-ref` output: local ones first, then by
/// name
pub fn git_remote_parse_branches(data: &[u8]) -> Vec<GitBranchInfo> {
    let mut out = Vec::new();
    // g_strndup(): up to a NUL
    let text = glib::until_nul(data);
    for line in text.split(|&c| c == b'\n') {
        let Some(tab) = line.iter().position(|&c| c == b'\t') else { continue };
        let r = &line[tab + 1..];
        let (remote, name) = match (r.strip_prefix(b"refs/remotes/"), r.strip_prefix(b"refs/heads/")) {
            (Some(n), _) => (true, n),
            (None, Some(n)) => (false, n),
            _ => continue,
        };
        if name.is_empty() || (remote && name.ends_with(b"/HEAD")) {
            continue;
        }
        out.push(GitBranchInfo { name: cstring(name), is_head: line.first() == Some(&b'*'), is_remote: remote });
    }
    // Local ones first, then by name (stable, as g_ptr_array_sort())
    out.sort_by(|x, y| x.is_remote.cmp(&y.is_remote).then_with(|| x.name.cmp(&y.name)));
    out
}

/// The branches of the repository dir is in on a remote machine; None when
/// they cannot be listed
pub fn git_remote_list_branches(dir: &[u8], cancel: Option<&gio::Cancellable>) -> Option<Vec<GitBranchInfo>> {
    let (out, status) = run(dir, BRANCHES_COMMAND, cancel)?;
    (status == 0).then(|| git_remote_parse_branches(out.as_deref().unwrap_or_default()))
}

/// Check out branch (a remote one, "origin/x": the local x, made to track
/// it when new) in the repository dir is in; the error message if it fails
pub fn git_remote_checkout(dir: &[u8], branch: &[u8]) -> Result<(), Vec<u8>> {
    let b = glib::until_nul(branch);
    // "origin/x": the local x (git makes it track origin/x when it is new)
    let slash = b.iter().position(|&c| c == b'/');
    let local = match slash {
        Some(s) if s + 1 < b.len() => &b[s + 1..],
        _ => b,
    };
    let q_local = quote(local);
    let q_branch = quote(b);
    let cmd = if slash.is_some() {
        [&b"git checkout "[..], &q_local, b" 2>&1 || git checkout --track ", &q_branch, b" 2>&1"].concat()
    } else {
        [&b"git checkout "[..], &q_local, b" 2>&1"].concat()
    };
    match exec(dir, &cstring(&cmd), None) {
        Err(e) => Err(e.message().as_bytes().to_vec()),
        Ok((_, 0)) => Ok(()),
        Ok((out, _)) => {
            let text = glib::make_valid(out.as_deref().unwrap_or_default());
            let text = glib::strip(&text);
            // git's last word (error: ...)
            let last = text.iter().rposition(|&c| c == b'\n').map_or(text, |i| &text[i + 1..]);
            Err(last.to_vec())
        }
    }
}

/// The state of the repository dir is in; outside: dir is in none
fn scan_one(dir: &[u8], cancel: Option<&gio::Cancellable>, outside: &mut bool) -> Option<Box<GitState>> {
    *outside = false;
    let (out, status) = run(dir, STATUS_COMMAND, cancel)?;
    *outside = status == 3;
    if status != 0 {
        return None;
    }
    git_remote_parse(dir, &out?)
}

/// The statuses of a state, copied
fn badges_of(state: &GitState) -> Vec<(Vec<u8>, Vec<u8>)> {
    // SAFETY: the table of a live state, of strings, or NULL
    unsafe {
        let table = git_state_badges(state);
        if table.is_null() {
            return Vec::new();
        }
        glib::hash_table_pairs(table)
            .into_iter()
            .map(|(k, v)| (glib::cstr(k.cast()).unwrap_or_default().to_vec(), glib::cstr(v.cast()).unwrap_or_default().to_vec()))
            .collect()
    }
}

/// A new table of strings holding pairs (NULL when empty)
fn table_of(pairs: Vec<(Vec<u8>, Vec<u8>)>) -> *mut GHashTable {
    if pairs.is_empty() {
        return null_mut();
    }
    // SAFETY: a new table of new strings, which it frees
    unsafe {
        let all = glib::g_hash_table_new_full(glib::g_str_hash, glib::g_str_equal, Some(glib::g_free), Some(glib::g_free));
        for (k, v) in pairs {
            glib::g_hash_table_replace(all, glib::strdup(&k).cast(), glib::strdup(&v).cast());
        }
        all
    }
}

/// The git state of dir on a remote machine: its repository's, or, in
/// none, the badges of the repositories just below it; None when it cannot
/// be read
pub fn git_remote_scan(dir: &[u8], cancel: Option<&gio::Cancellable>) -> Option<Box<GitState>> {
    let mut outside = false;
    let state = scan_one(dir, cancel, &mut outside);
    if state.is_some() || !outside {
        return state;
    }
    // In no repository: the badges of the repositories just below, as here
    let (out, _) = run(dir, CHILDREN_COMMAND, cancel)?;
    let children = git_remote_parse_children(dir, out.as_deref().unwrap_or_default(), CHILD_REPOS_MAX);
    // (g_hash_table_replace(): the last value of a path wins, in order)
    let mut all: Vec<(Vec<u8>, Vec<u8>)> = Vec::new();
    let mut at: std::collections::HashMap<Vec<u8>, usize> = std::collections::HashMap::new();
    for child_dir in &children {
        if cancel.is_some_and(|c| c.is_cancelled()) {
            break;
        }
        let Some(child) = scan_one(child_dir, cancel, &mut outside) else { continue };
        for (k, v) in badges_of(&child) {
            match at.get(&k) {
                Some(&i) => all[i].1 = v,
                None => {
                    at.insert(k.clone(), all.len());
                    all.push((k, v));
                }
            }
        }
    }
    // No repository of its own: no branch
    Some(state_new(table_of(all), None, 0, 0, 0, None))
}

/// The paths of the repositories named in CHILDREN_COMMAND output (NUL
/// separated names below dir), max at most
pub fn git_remote_parse_children(dir: &[u8], data: &[u8], max: c_uint) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let mut p = 0;
    while p < data.len() && (out.len() as c_uint) < max {
        let Some(nul) = data[p..].iter().position(|&c| c == 0).map(|i| p + i) else { break };
        let name = &data[p..nul];
        if !name.is_empty() && !name.contains(&b'/') {
            out.push(glib::build_filename(dir, name));
        }
        p = nul + 1;
    }
    out
}

/// The top of the work tree dir is in on a remote machine, None if none
pub fn git_remote_top(dir: &[u8], cancel: Option<&gio::Cancellable>) -> Option<Vec<u8>> {
    let (out, status) = run(dir, c"git rev-parse --show-prefix 2>/dev/null", cancel)?;
    if status != 0 {
        return None;
    }
    let d = out?;
    let line = d.iter().position(|&c| c == b'\n').map_or(&d[..], |nl| &d[..nl]);
    strip_prefix(dir, line)
}

/// The files of FILES_COMMAND output, each once, to func with its
/// GitFileKind until it returns false; true when all were seen
pub fn git_remote_parse_files(data: &[u8], func: &mut dyn FnMut(&[u8], c_int) -> bool) -> bool {
    let mut seen: HashSet<&[u8]> = HashSet::new();
    let mut kind = FILE_TRACKED;
    let (mut go_on, mut split) = (true, false);
    let mut p = 0;
    while go_on && p < data.len() {
        let Some(nul) = data[p..].iter().position(|&c| c == 0).map(|i| p + i) else { break }; // cut short
        let rel = &data[p..nul];
        p = nul + 1;
        if rel == b"\x01" {
            kind = FILE_UNTRACKED;
            split = true;
        } else if !rel.is_empty() && seen.insert(rel) {
            go_on = func(rel, kind);
        }
    }
    go_on && split
}

/// The files of the work tree at top on a remote machine, as
/// git_remote_parse_files() gives them; false when they cannot be listed
pub fn git_remote_list_files_by_kind(top: &[u8], func: &mut dyn FnMut(&[u8], c_int) -> bool,
                                     cancel: Option<&gio::Cancellable>)
                                     -> bool {
    let Some((out, status)) = run(top, FILES_COMMAND, cancel) else { return false };
    status == 0 && git_remote_parse_files(out.as_deref().unwrap_or_default(), func)
}

/// The branch checked out where dir is on a remote machine, None if none
pub fn git_remote_branch(dir: &[u8], cancel: Option<&gio::Cancellable>) -> Option<Vec<u8>> {
    let (out, status) = run(dir, c"git rev-parse --abbrev-ref HEAD 2>/dev/null", cancel)?;
    if status != 0 {
        return None;
    }
    let d = out?;
    let b = glib::strip(glib::until_nul(&d));
    (!b.is_empty()).then(|| b.to_vec())
}
