//! Git on a remote machine, through commands run there
//! (git/git_remote.rs)

#![forbid(unsafe_code)]

use crate::core::ssh_session::ssh_session_quote;
use crate::core::vfs::{vfs_exec_output, vfs_is_remote};
use crate::git::git_state::{git_state_make, GitState};
use crate::git::git_utils::{canonical, git_parse_porcelain, GitBranchInfo};
use crate::git::git_utils::{CheckoutError, FileTracking};
use crate::glib::{self};
use gtk4::gio;
use gtk4::glib as glib_rs;
use gtk4::prelude::*;
use std::collections::{HashMap, HashSet};

// GitFileKind
/// Repositories directly below a folder in none, scanned at most (as
/// scan_git_statuses() looks at them)
const CHILD_REPOS_MAX: u32 = 50;

/// What comes before the commands that run by themselves, in repositories
/// nobody vouched for: git "$@" then starts none of the programs that their
/// files name. Its hooks, its file monitor, the transport of a missing object
/// and the filters of its own configuration (those of the user are kept)
const GUARD: &str = r#"export GIT_OPTIONAL_LOCKS=0 GIT_NO_LAZY_FETCH=1 GIT_ALLOW_PROTOCOL=none
set -- -c core.hooksPath=/dev/null -c core.fsmonitor=false
names=$({ git config --local --includes --name-only --get-regexp "^filter[.]"
git config --worktree --includes --name-only --get-regexp "^filter[.]"; } 2>/dev/null)
case $names in *=*) exit 3;; esac
set -f; IFS="
"
for name in $names; do case $name in
*.required) set -- "$@" -c "$name=false";;
*) set -- "$@" -c "$name=";;
esac; done
set +f; unset IFS
"#;

/// The command that runs a script of sh where git "$@" starts no program of
/// the repository; submodules, which have their own configuration, are not
/// looked into (--ignore-submodules=dirty)
pub fn git_remote_guarded(script: &str) -> Vec<u8> {
    [b"sh -c ", &quote([GUARD, script].concat().as_bytes())[..]].concat()
}

pub const STATUS_SCRIPT: &str = r#"git rev-parse --show-prefix 2>/dev/null || exit 3; printf '\0'; git "$@" status --porcelain=v1 -z --branch --untracked-files=all --ignore-submodules=dirty 2>/dev/null; exit 0"#;
const CHILDREN_COMMAND: &[u8] = b"for d in */.git; do [ -e \"$d\" ] && printf '%s\\0' \"${d%/.git}\"; done; exit 0";
const BRANCHES_COMMAND: &[u8] = b"git for-each-ref --format='%(HEAD)%09%(refname)' refs/heads refs/remotes 2>/dev/null";
pub const FILES_SCRIPT: &str = r#"git "$@" ls-files -z -c 2>/dev/null && printf '\001\0' && git "$@" ls-files -z -o --exclude-standard 2>/dev/null"#;

/// The output of command run in dir and its exit
/// status; the error when it could not run
fn exec(
    dir: &[u8],
    command: &[u8],
    cancel: Option<&gio::Cancellable>,
) -> Result<(glib_rs::Bytes, i32), glib_rs::Error> {
    vfs_exec_output(dir, command, cancel)
}

/// exec() without the error
fn run(dir: &[u8], command: &[u8], cancel: Option<&gio::Cancellable>) -> Option<(glib_rs::Bytes, i32)> {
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
    // The machine says how many: never up to a folder of this computer
    (vfs_is_remote(&root) || !vfs_is_remote(dir)).then_some(root)
}

/// The state of the repository dir is in, from the output of
/// STATUS_SCRIPT run in dir; None when that output is not one
pub fn git_remote_parse(dir: &[u8], data: &[u8]) -> Option<GitState> {
    let nl = data.iter().position(|&c| c == b'\n')?;
    if nl + 1 >= data.len() || data[nl + 1] != 0 {
        return None;
    }
    let root = strip_prefix(dir, &data[..nl])?;
    let p = git_parse_porcelain(&root, &data[nl + 2..]);
    Some(git_state_make(p.statuses, Some(&root), p.has_upstream, p.ahead, p.behind, p.branch.as_deref()))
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
        out.push(GitBranchInfo {
            name: crate::glib::lossy(name),
            is_head: line.first() == Some(&b'*'),
            is_remote: remote,
        });
    }
    // Local ones first, then by name (stable, as g_ptr_array_sort())
    out.sort_by(|x, y| x.is_remote.cmp(&y.is_remote).then_with(|| x.name.cmp(&y.name)));
    out
}

/// The branches of the repository dir is in on a remote machine; None when
/// they cannot be listed
pub fn git_remote_list_branches(dir: &[u8], cancel: Option<&gio::Cancellable>) -> Option<Vec<GitBranchInfo>> {
    let (out, status) = run(dir, BRANCHES_COMMAND, cancel)?;
    (status == 0).then(|| git_remote_parse_branches(&out))
}

/// The command checking out branch; None for a name git would read as an
/// option ("origin/-f" from a hostile remote: checkout -f drops the changes)
pub fn git_remote_checkout_command(branch: &[u8]) -> Option<Vec<u8>> {
    let b = glib::until_nul(branch);
    // "origin/x": the local x (git makes it track origin/x when it is new)
    let slash = b.iter().position(|&c| c == b'/');
    let local = match slash {
        Some(s) if s + 1 < b.len() => &b[s + 1..],
        _ => b,
    };
    if local.starts_with(b"-") || b.starts_with(b"-") {
        return None;
    }
    let q_local = quote(local);
    let q_branch = quote(b);
    Some(if slash.is_some() {
        [&b"git checkout "[..], &q_local, b" 2>&1 || git checkout --track ", &q_branch, b" 2>&1"].concat()
    } else {
        [&b"git checkout "[..], &q_local, b" 2>&1"].concat()
    })
}

/// Check out branch (a remote one, "origin/x": the local x, made to track
/// it when new) in the repository dir is in; the error message if it fails
pub fn git_remote_checkout(dir: &[u8], branch: &[u8]) -> Result<(), CheckoutError> {
    let Some(cmd) = git_remote_checkout_command(branch) else { return Err(CheckoutError::BranchNotFound) };
    match exec(dir, &cmd, None) {
        Err(e) => Err(CheckoutError::Git(e.message().to_owned())),
        Ok((_, 0)) => Ok(()),
        Ok((out, _)) => {
            let text = glib::make_valid(&out);
            let text = glib::strip(&text);
            // git's last word (error: ...)
            let last = text.iter().rposition(|&c| c == b'\n').map_or(text, |i| &text[i + 1..]);
            Err(CheckoutError::Git(glib::lossy(last)))
        }
    }
}

/// The state of the repository dir is in; outside: dir is in none
fn scan_one(dir: &[u8], cancel: Option<&gio::Cancellable>, outside: &mut bool) -> Option<GitState> {
    *outside = false;
    let (out, status) = run(dir, &git_remote_guarded(STATUS_SCRIPT), cancel)?;
    *outside = status == 3;
    if status != 0 {
        return None;
    }
    git_remote_parse(dir, &out)
}

/// The git state of dir on a remote machine: its repository's, or, in
/// none, the badges of the repositories just below it; None when it cannot
/// be read
pub fn git_remote_scan(dir: &[u8], cancel: Option<&gio::Cancellable>) -> Option<GitState> {
    let mut outside = false;
    let state = scan_one(dir, cancel, &mut outside);
    if state.is_some() || !outside {
        return state;
    }
    // In no repository: the badges of the repositories just below, as here
    let (out, _) = run(dir, CHILDREN_COMMAND, cancel)?;
    let children = git_remote_parse_children(dir, &out, CHILD_REPOS_MAX);
    // (g_hash_table_replace(): the last value of a path wins, in order)
    let mut all: HashMap<Vec<u8>, Vec<u8>> = HashMap::new();
    for child_dir in &children {
        if cancel.is_some_and(|c| c.is_cancelled()) {
            break;
        }
        let Some(child) = scan_one(child_dir, cancel, &mut outside) else { continue };
        all.extend(child.into_statuses());
    }
    // No repository of its own: no branch
    Some(git_state_make(all, None, false, 0, 0, None))
}

/// The paths of the repositories named in CHILDREN_COMMAND output (NUL
/// separated names below dir), max at most
pub fn git_remote_parse_children(dir: &[u8], data: &[u8], max: u32) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let mut p = 0;
    while p < data.len() && (out.len() as u32) < max {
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
    let (out, status) = run(dir, b"git rev-parse --show-prefix 2>/dev/null", cancel)?;
    if status != 0 {
        return None;
    }
    let d = out;
    let line = d.iter().position(|&c| c == b'\n').map_or(&d[..], |nl| &d[..nl]);
    strip_prefix(dir, line)
}

/// The files of FILES_SCRIPT output, each once, to func with its
/// GitFileKind until it returns false; true when all were seen
pub fn git_remote_parse_files(data: &[u8], func: &mut dyn FnMut(&[u8], FileTracking) -> bool) -> bool {
    let mut seen: HashSet<&[u8]> = HashSet::new();
    let mut kind = FileTracking::Tracked;
    let (mut go_on, mut split) = (true, false);
    let mut p = 0;
    while go_on && p < data.len() {
        let Some(nul) = data[p..].iter().position(|&c| c == 0).map(|i| p + i) else { break }; // cut short
        let rel = &data[p..nul];
        p = nul + 1;
        if rel == b"\x01" {
            kind = FileTracking::Untracked;
            split = true;
        } else if !rel.is_empty() && seen.insert(rel) {
            go_on = func(rel, kind);
        }
    }
    go_on && split
}

/// The files of the work tree at top on a remote machine, as
/// git_remote_parse_files() gives them; false when they cannot be listed
pub fn git_remote_list_files_by_kind(
    top: &[u8],
    func: &mut dyn FnMut(&[u8], FileTracking) -> bool,
    cancel: Option<&gio::Cancellable>,
) -> bool {
    let Some((out, status)) = run(top, &git_remote_guarded(FILES_SCRIPT), cancel) else { return false };
    status == 0 && git_remote_parse_files(&out, func)
}

/// The branch checked out where dir is on a remote machine, None if none
pub fn git_remote_branch(dir: &[u8], cancel: Option<&gio::Cancellable>) -> Option<Vec<u8>> {
    let (out, status) = run(dir, b"git rev-parse --abbrev-ref HEAD 2>/dev/null", cancel)?;
    if status != 0 {
        return None;
    }
    let d = out;
    let b = glib::strip(glib::until_nul(&d));
    (!b.is_empty()).then(|| b.to_vec())
}
