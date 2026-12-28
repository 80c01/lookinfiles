//! The uncommitted changes of a remote machine's work tree
//! (git/git_worktree_remote.rs)

#![forbid(unsafe_code)]

use crate::core::ssh_session::ssh_session_quote;
use crate::core::vfs::vfs_exec_output;
use crate::git::git_remote::git_remote_guarded;
use crate::git::git_worktree::ChangeGroup;
use crate::git::git_worktree::GitChange;
use crate::glib::{self};
use gtk4::gio;
use gtk4::glib as glib_rs;
use gtk4::prelude::*;
use std::collections::HashMap;

// GitChangeGroup
/// Patches longer than this are cut (as the view shows them)
const PATCH_MAX: usize = 8 * 1024 * 1024;

/// The changes, with the lines they add and remove (git_remote_guarded())
pub const SCRIPT: &str = r#"git "$@" status --porcelain=v1 -z --untracked-files=all --ignore-submodules=dirty 2>/dev/null || exit 3; printf '\001\0'; git "$@" diff --cached --ignore-submodules=dirty --no-ext-diff --no-textconv --numstat -z -M 2>/dev/null; printf '\001\0'; git "$@" diff --ignore-submodules=dirty --no-ext-diff --no-textconv --numstat -z 2>/dev/null; printf '\001\0'; git "$@" ls-files -z -o --exclude-standard 2>/dev/null | xargs -0 -r grep -IHcZ "" -- 2>/dev/null; exit 0"#;

fn find(d: &[u8], from: usize, to: usize, c: u8) -> Option<usize> {
    d[from..to].iter().position(|&x| x == c).map(|i| from + i)
}

/// g_ascii_strtoll(s, NULL, 10) as a gint, s read up to a NUL
fn number(s: &[u8]) -> i32 {
    glib::ascii_strtoll(glib::until_nul(s)).0 as i32
}

/// Line counts of a numstat part: path -> (added, removed; -1 binary)
fn parse_numstat(d: &[u8], mut p: usize, end: usize) -> HashMap<&[u8], (i32, i32)> {
    let mut out = HashMap::new();
    while p < end {
        let Some(nul) = find(d, p, end, 0) else { break };
        let rec = p;
        p = nul + 1;
        let Some(t1) = find(d, rec, nul, b'\t') else { continue };
        let Some(t2) = find(d, t1 + 1, nul, b'\t') else { continue };
        let n = (
            if d[rec] == b'-' { -1 } else { number(&d[rec..]) },
            if d[t1 + 1] == b'-' { -1 } else { number(&d[t1 + 1..]) },
        );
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

fn change_new(
    path: &[u8],
    old: Option<&[u8]>,
    group: ChangeGroup,
    status: u8,
    counts: &HashMap<&[u8], (i32, i32)>,
) -> GitChange {
    let (added, removed) = counts.get(path).copied().unwrap_or((0, 0));
    GitChange { path: path.to_vec(), old_path: old.map(<[u8]>::to_vec), group, status, added, removed }
}

/// The changes in the output of COMMAND, as git_read_changes() lists them
/// (at most max, 0: all; the second value true when some were left out)
pub fn git_remote_parse_changes(d: &[u8], max: u32) -> (Vec<GitChange>, bool) {
    let end = d.len();
    let (status_end, next) = part_end(d, 0, end);
    let (staged_end, unstaged_start) = part_end(d, next, end);
    let staged = parse_numstat(d, next, staged_end);
    let (unstaged_end, untracked_start) = part_end(d, unstaged_start, end);
    let unstaged = parse_numstat(d, unstaged_start, unstaged_end);
    // Untracked: "path\0count\n"
    let mut lines: HashMap<&[u8], (i32, i32)> = HashMap::new();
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
            add(change_new(path, None, ChangeGroup::Untracked, b'U', &lines));
            continue;
        }
        if x == b'U' || y == b'U' || (x == b'A' && y == b'A') || (x == b'D' && y == b'D') {
            add(change_new(path, None, ChangeGroup::Unstaged, b'!', &unstaged));
            continue;
        }
        if x != b' ' {
            let st = if x == b'C' { b'A' } else { x };
            add(change_new(path, if x == b'R' { old } else { None }, ChangeGroup::Staged, st, &staged));
        }
        if y != b' ' {
            add(change_new(path, None, ChangeGroup::Unstaged, y, &unstaged));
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
fn run(top: &[u8], command: &[u8], cancel: Option<&gio::Cancellable>) -> Option<glib_rs::Bytes> {
    match vfs_exec_output(top, command, cancel) {
        Ok((out, 0)) => Some(out),
        _ => None,
    }
}

/// The changes of the work tree at top on a remote machine, as
/// git_read_changes() reads them; None when they cannot be read or when
/// cancelled
pub fn git_remote_read_changes(
    top: &[u8],
    max: u32,
    cancel: Option<&gio::Cancellable>,
) -> Option<(Vec<GitChange>, bool)> {
    let out = run(top, &git_remote_guarded(SCRIPT), cancel)?;
    if cancel.is_some_and(|c| c.is_cancelled()) {
        return None;
    }
    Some(git_remote_parse_changes(&out, max))
}

/// How many changes the work tree at top on a remote machine has, as
/// git_count_changes() counts them; None when unknown
pub fn git_remote_count_changes(top: &[u8], cancel: Option<&gio::Cancellable>) -> Option<u32> {
    let out = run(
        top,
        &git_remote_guarded(
            r#"git "$@" status --porcelain=v1 -z --untracked-files=all --ignore-submodules=dirty 2>/dev/null || exit 3; printf '\001\0'"#,
        ),
        cancel,
    )?;
    Some(git_remote_parse_changes(&out, 0).0.len() as u32)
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

/// The command giving the patch of the change of path in group
pub fn git_remote_patch_command(path: &[u8], group: ChangeGroup) -> Vec<u8> {
    // Staged: the whole index, for the renames (as git_worktree.c);
    // untracked: the whole file ($path)
    let what = match group {
        ChangeGroup::Staged => "--cached -M",
        ChangeGroup::Unstaged => "-- \"$path\"",
        _ => "--no-index -- /dev/null \"$path\"",
    };
    let script = git_remote_guarded(&format!(
        "git \"$@\" -c core.quotepath=off diff --ignore-submodules=dirty --no-ext-diff --no-textconv {what} 2>/dev/null | head -c {PATCH_MAX}; exit 0"
    ));
    [b"env path=", &quote(path)[..], b" ", &script].concat()
}

/// The patch of the change of path in group on a remote machine (valid
/// UTF-8), as git_change_patch() gives it
pub fn git_remote_change_patch(top: &[u8], path: &[u8], group: ChangeGroup) -> Option<Vec<u8>> {
    if path.is_empty() {
        return None;
    }
    let out = run(top, &git_remote_patch_command(path, group), None)?;
    let text = glib::make_valid(&out);
    Some(patch_of(&text, path))
}
