//! The uncommitted changes of a remote machine's work tree
//! (git/git_worktree_remote.rs)

use crate::core::ssh_session::ssh_session_quote;
use crate::core::vfs::vfs_exec;
use crate::git::git_worktree::GitChange;
use crate::glib::{self, cstring};
use gtk4::gio;
use gtk4::glib as glib_rs;
use gtk4::glib::translate::from_glib_full;
use gtk4::prelude::*;
use std::collections::HashMap;
use std::ffi::{c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;

// GitChangeGroup
const STAGED: c_int = 0;
const UNSTAGED: c_int = 1;
const UNTRACKED: c_int = 2;
/// Patches longer than this are cut (as the view shows them)
const PATCH_MAX: usize = 8 * 1024 * 1024;

/// GIT_WORKTREE_REMOTE_COMMAND
const COMMAND: &std::ffi::CStr = c"git status --porcelain=v1 -z --untracked-files=all 2>/dev/null || exit 3; printf '\\001\\0'; git diff --cached --numstat -z -M 2>/dev/null; printf '\\001\\0'; git diff --numstat -z 2>/dev/null; printf '\\001\\0'; git ls-files -z -o --exclude-standard 2>/dev/null | xargs -0 -r grep -IHcZ '' -- 2>/dev/null; exit 0";


fn find(d: &[u8], from: usize, to: usize, c: u8) -> Option<usize> {
    d[from..to].iter().position(|&x| x == c).map(|i| from + i)
}

/// g_ascii_strtoll(s, NULL, 10) as a gint, s read up to a NUL
fn number(s: &[u8]) -> c_int {
    glib::ascii_strtoll(glib::until_nul(s)).0 as c_int
}

/// Line counts of a numstat part: path -> (added, removed; -1 binary)
fn parse_numstat(d: &[u8], mut p: usize, end: usize) -> HashMap<&[u8], (c_int, c_int)> {
    let mut out = HashMap::new();
    while p < end {
        let Some(nul) = find(d, p, end, 0) else { break };
        let rec = p;
        p = nul + 1;
        let Some(t1) = find(d, rec, nul, b'\t') else { continue };
        let Some(t2) = find(d, t1 + 1, nul, b'\t') else { continue };
        let n = (if d[rec] == b'-' { -1 } else { number(&d[rec..]) }, if d[t1 + 1] == b'-' { -1 } else { number(&d[t1 + 1..]) });
        if t2 + 1 == nul {
            // A rename: "\0old\0new\0" follow
            let Some(old_end) = find(d, p, end, 0) else { break };
            let new_path = old_end + 1;
            let Some(new_end) = find(d, new_path, end, 0) else { break };
            out.insert(&d[new_path..new_end], n);
            p = new_end + 1;
        } else {
            out.insert(&d[t2 + 1..nul], n);
        }
    }
    out
}

/// The end of the part starting at p (its "\001" record, or end) and where
/// the next one starts
fn part_end(d: &[u8], p: usize, end: usize) -> (usize, usize) {
    let mut q = p;
    while q < end {
        let Some(nul) = find(d, q, end, 0) else { break };
        if nul - q == 1 && d[q] == 1 {
            return (q, nul + 1);
        }
        q = nul + 1;
    }
    (end, end)
}

fn change_new(path: &[u8], old: Option<&[u8]>, group: c_int, status: u8, counts: &HashMap<&[u8], (c_int, c_int)>) -> GitChange {
    let (added, removed) = counts.get(path).copied().unwrap_or((0, 0));
    GitChange { path: cstring(path), old_path: old.map(cstring), group, status, added, removed }
}

/// The changes in the output of COMMAND, as git_read_changes() lists them
/// (at most max, 0: all; the second value true when some were left out)
pub fn git_remote_parse_changes(d: &[u8], max: c_uint) -> (Vec<GitChange>, bool) {
    let end = d.len();
    let (status_end, next) = part_end(d, 0, end);
    let (staged_end, unstaged_start) = part_end(d, next, end);
    let staged = parse_numstat(d, next, staged_end);
    let (unstaged_end, untracked_start) = part_end(d, unstaged_start, end);
    let unstaged = parse_numstat(d, unstaged_start, unstaged_end);
    // Untracked: "path\0count\n"
    let mut lines: HashMap<&[u8], (c_int, c_int)> = HashMap::new();
    let mut p = untracked_start;
    while p < end {
        let Some(nl) = find(d, p, end, b'\n') else { break };
        if let Some(nul) = find(d, p, nl, 0) {
            lines.insert(&d[p..nul], (number(&d[nul + 1..]), 0));
        }
        p = nl + 1;
    }
    let mut out = Vec::new();
    let mut add = |c: GitChange| out.push(c);
    let mut p = 0;
    while p < status_end {
        let Some(nul) = find(d, p, status_end, 0) else { break };
        let rec = p;
        p = nul + 1;
        if nul - rec < 4 || d[rec + 2] != b' ' {
            continue;
        }
        let (x, y) = (d[rec], d[rec + 1]);
        let path = &d[rec + 3..nul];
        let mut old = None;
        if x == b'R' || x == b'C' {
            // "R  new\0old"
            let Some(old_end) = find(d, p, status_end, 0) else { break };
            old = Some(&d[p..old_end]);
            p = old_end + 1;
        }
        if x == b'!' && y == b'!' {
            continue;
        }
        if x == b'?' && y == b'?' {
            add(change_new(path, None, UNTRACKED, b'U', &lines));
            continue;
        }
        if x == b'U' || y == b'U' || (x == b'A' && y == b'A') || (x == b'D' && y == b'D') {
            add(change_new(path, None, UNSTAGED, b'!', &unstaged));
            continue;
        }
        if x != b' ' {
            let st = if x == b'C' { b'A' } else { x };
            add(change_new(path, if x == b'R' { old } else { None }, STAGED, st, &staged));
        }
        if y != b' ' {
            add(change_new(path, None, UNSTAGED, y, &unstaged));
        }
    }
    // Stable, as g_ptr_array_sort()
    out.sort_by(|x, y| x.group.cmp(&y.group).then_with(|| x.path.cmp(&y.path)));
    let more = max > 0 && out.len() > max as usize;
    if more {
        out.truncate(max as usize);
    }
    (out, more)
}

/// Run command at top: its output, None when it could not run or failed
fn run(top: &[u8], command: &CStr, cancel: Option<&gio::Cancellable>) -> Option<glib_rs::Bytes> {
    let top = cstring(top);
    let mut status = 0;
    let mut out: *mut c_void = null_mut();
    // SAFETY: C strings, a GCancellable or NULL, locations; the output is
    // a new GBytes or NULL
    unsafe {
        let ran = vfs_exec(top.as_ptr(), command.as_ptr(), null_mut(), cancel.map_or(null_mut(), |c| c.as_ptr().cast()),
                           &mut status, &mut out, null_mut()) != 0;
        let out: Option<glib_rs::Bytes> = from_glib_full(out as *mut gtk4::glib::ffi::GBytes);
        if !ran || status != 0 {
            return None;
        }
        out
    }
}

/// The changes of the work tree at top on a remote machine, as
/// git_read_changes() reads them; None when they cannot be read or when
/// cancelled
pub fn git_remote_read_changes(top: &[u8], max: c_uint, cancel: Option<&gio::Cancellable>)
                               -> Option<(Vec<GitChange>, bool)> {
    let out = run(top, COMMAND, cancel)?;
    if cancel.is_some_and(|c| c.is_cancelled()) {
        return None;
    }
    Some(git_remote_parse_changes(&out, max))
}

/// How many changes the work tree at top on a remote machine has, as
/// git_count_changes() counts them; -1 when unknown
pub fn git_remote_count_changes(top: &[u8], cancel: Option<&gio::Cancellable>) -> c_int {
    let Some(out) = run(top, c"git status --porcelain=v1 -z --untracked-files=all 2>/dev/null || exit 3; printf '\\001\\0'", cancel)
    else {
        return -1;
    };
    git_remote_parse_changes(&out, 0).0.len() as c_int
}

fn patch_of(diff: &[u8], path: &[u8]) -> Vec<u8> {
    let suffix = [&b" b/"[..], path].concat();
    let mut block = None;
    let mut p = 0;
    while p < diff.len() {
        let line_end = diff[p..].iter().position(|&c| c == b'\n').map(|i| p + i);
        let line = &diff[p..line_end.unwrap_or(diff.len())];
        if line.starts_with(b"diff --git ") {
            if let Some(b) = block {
                // Up to the next file
                return diff[b..p].to_vec();
            }
            if line.ends_with(&suffix) {
                block = Some(p);
            }
        }
        match line_end {
            Some(e) => p = e + 1,
            None => break,
        }
    }
    block.map_or(Vec::new(), |b| diff[b..].to_vec())
}

/// path quoted for the remote shell
fn quote(path: &[u8]) -> Vec<u8> {
    ssh_session_quote(path)
}

/// The block of a `git diff` output for path ("" if none)
pub fn git_remote_patch_of(diff: &[u8], path: &[u8]) -> Vec<u8> {
    patch_of(diff, path)
}

/// The patch of the change of path in group on a remote machine (valid
/// UTF-8), as git_change_patch() gives it
pub fn git_remote_change_patch(top: &[u8], path: &[u8], group: c_int) -> Option<Vec<u8>> {
    if path.is_empty() {
        return None;
    }
    let q = &quote(path)[..];
    let tail = format!(" 2>/dev/null | head -c {PATCH_MAX}; exit 0");
    // Staged: the whole index, for the renames (as git_worktree.c);
    // untracked: the whole file
    let cmd = match group {
        STAGED => [&b"git -c core.quotepath=off diff --cached -M"[..], tail.as_bytes()].concat(),
        UNSTAGED => [&b"git -c core.quotepath=off diff -- "[..], q, tail.as_bytes()].concat(),
        _ => [&b"git -c core.quotepath=off diff --no-index -- /dev/null "[..], q, tail.as_bytes()].concat(),
    };
    let out = run(top, &cstring(&cmd), None)?;
    let text = glib::make_valid(&out);
    Some(patch_of(&text, path))
}
