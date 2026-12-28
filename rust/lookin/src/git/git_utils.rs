//! Git repository helpers: root and dir discovery, branch, work tree
//! status, history, file lists (see git/git_utils.rs). Everything but the
//! root and branch lookups goes through libgit2 (the git2 crate, no git
//! program); each call opens its own repository, so worker threads may
//! call them.

#![forbid(unsafe_code)]

use crate::core::untrusted_names::names_server;
use crate::gettext::{ntr, tr};
use crate::glib;
use crate::theme::palette::palette_color;
use git2::{BranchType, ObjectType, Repository, Status, StatusOptions, StatusShow};
use std::collections::{HashMap, HashSet};

#[path = "git_utils_show.rs"]
mod show;
use crate::git::git_lib::git_lib_repo;
pub use show::git_show_commit;

/// Changes of the work tree, as `git status -uall` lists them
const WT_CHANGES: Status = Status::WT_MODIFIED
    .union(Status::WT_DELETED)
    .union(Status::WT_TYPECHANGE)
    .union(Status::WT_RENAMED)
    .union(Status::WT_UNREADABLE);
const INDEX_CHANGES: Status = Status::INDEX_NEW
    .union(Status::INDEX_MODIFIED)
    .union(Status::INDEX_DELETED)
    .union(Status::INDEX_RENAMED)
    .union(Status::INDEX_TYPECHANGE);

// PaletteRole
const PAL_GIT_MODIFIED: i32 = 40;
const PAL_GIT_ADDED: i32 = 41;
const PAL_GIT_DELETED: i32 = 42;
const PAL_GIT_CONFLICT: i32 = 43;
const PAL_GIT_RENAMED: i32 = 44;

// GitFileKind
/// Whether Git follows a file
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FileTracking {
    Tracked,
    Untracked,
    Ignored,
}

#[cfg(not(windows))]
fn is_sep(c: u8) -> bool {
    c == b'/'
}

#[cfg(windows)]
fn is_sep(c: u8) -> bool {
    c == b'/' || c == b'\\'
}

/// G_DIR_SEPARATOR
const SEP: u8 = if cfg!(windows) { b'\\' } else { b'/' };

/// g_file_test(G_FILE_TEST_EXISTS)
fn exists(path: &[u8]) -> bool {
    glib::path_from_bytes(path).exists()
}

/// g_file_test(G_FILE_TEST_IS_DIR)
fn is_dir(path: &[u8]) -> bool {
    glib::path_from_bytes(path).is_dir()
}

/// g_canonicalize_filename() of path (relative to the current directory)
pub(crate) fn canonical(path: &[u8]) -> Vec<u8> {
    glib::canonicalize_filename(path, None)
}

fn dirname(path: &[u8]) -> Vec<u8> {
    glib::dirname(path)
}

fn build(a: &[u8], b: &[u8]) -> Vec<u8> {
    glib::build_filename(a, b)
}

/// full relative to root with '/' separators, None when it is not below
/// root. '\\' separates components on Windows only: elsewhere it is a file
/// name character and stays as it is.
fn path_below(root: &[u8], full: &[u8]) -> Option<Vec<u8>> {
    let mut n = root.len();
    while n > 0 && is_sep(root[n - 1]) {
        n -= 1;
    }
    if !full.starts_with(&root[..n]) || !full.get(n).is_some_and(|&c| is_sep(c)) || full.len() == n + 1 {
        return None;
    }
    Some(full[n + 1..].iter().map(|&c| if c == SEP { b'/' } else { c }).collect())
}

/// One component of path is exactly ".git"
fn has_dot_git_component(path: &[u8]) -> bool {
    path.split(|&c| is_sep(c)).any(|part| part == b".git")
}

/// The top of the work tree start_dir is in (the first folder upwards
/// holding a ".git"), None outside one or inside a ".git"
pub fn find_git_root(start_dir: &[u8]) -> Option<Vec<u8>> {
    let start_dir = glib::until_nul(start_dir);
    if start_dir.is_empty() || has_dot_git_component(start_dir) {
        return None;
    }
    let mut curr = canonical(start_dir);
    while !curr.is_empty() {
        if exists(&build(&curr, b".git")) {
            return Some(curr); // found git root
        }
        let parent = dirname(&curr);
        if curr == parent || parent == b"." {
            break;
        }
        curr = parent;
    }
    None
}

/// The path of path in the work tree of top, '/'-separated and ending in
/// '/' ("src/ui/"), "" for top itself or a path outside it
pub fn path_prefix(top: &[u8], path: &[u8]) -> Vec<u8> {
    if path == top || !path.starts_with(top) {
        return Vec::new();
    }
    let mut rel = &path[top.len()..];
    while let [c, rest @ ..] = rel {
        if !is_sep(*c) {
            break;
        }
        rel = rest;
    }
    if rel.is_empty() {
        return Vec::new();
    }
    let mut prefix: Vec<u8> = rel.iter().map(|&c| if is_sep(c) { b'/' } else { c }).collect();
    prefix.push(b'/');
    prefix
}

/// The path of an absolute path in its work tree, '/'-separated ("." for
/// the top itself; a file not saved yet: its folder decides); None for a
/// relative path or one in no work tree
pub fn git_relative_path(path: &[u8]) -> Option<Vec<u8>> {
    let path = glib::until_nul(path);
    if !glib::path_is_absolute(path) {
        return None;
    }
    let full = canonical(path);
    let start = if is_dir(&full) { full.clone() } else { dirname(&full) };
    find_git_root(&start).and_then(|root| if full == root { Some(b".".to_vec()) } else { path_below(&root, &full) })
}

/// Explorer badge: the status letter in bold, in the role's colour
fn badge_markup(role: i32, letter: &[u8]) -> Vec<u8> {
    let colour = palette_color(role);
    [b"<span foreground=\"", colour.as_bytes(), b"\" weight=\"bold\">", letter, b"</span>"].concat()
}

/// Full path -> badge markup
type Statuses = HashMap<Vec<u8>, Vec<u8>>;

/// Record the badge of git_root/rel and roll it up to its parent folders
fn add_status(
    statuses: &mut Statuses,
    git_root: &[u8],
    rel: &[u8],
    role: i32,
    letter: &[u8],
    is_modified: bool,
    is_untracked: bool,
) {
    let root_len = git_root.len();
    let full_path = canonical(&build(git_root, rel));
    // Store file's status
    statuses.insert(full_path.clone(), badge_markup(role, letter));
    // Rollup to parent directories up to git_root
    let mut parent = dirname(&full_path);
    loop {
        let under_root = parent == git_root
            || (parent.len() > root_len
                && parent.starts_with(git_root)
                && (parent[root_len] == b'/' || parent[root_len] == b'\\'));
        if !under_root {
            break;
        }
        let existing = statuses.get(&parent);
        if is_modified {
            // Modification takes precedence over untracked
            if existing.is_none_or(|e| !e.windows(3).any(|w| w == b">M<")) {
                statuses.insert(parent.clone(), badge_markup(PAL_GIT_MODIFIED, b"M"));
            }
        } else if is_untracked && existing.is_none() {
            statuses.insert(parent.clone(), badge_markup(PAL_GIT_ADDED, b"U"));
        }
        if parent == git_root {
            break;
        }
        let next = dirname(&parent);
        if next == parent || next == b"." {
            break;
        }
        parent = next;
    }
}

/// Scan a single git repository root and record full_path -> badge markup in statuses
fn scan_git_repo_into(statuses: &mut Statuses, raw_root: &[u8]) {
    let git_root = canonical(raw_root);
    let Some(repo) = git_lib_repo(&git_root) else { return };
    let mut opts = StatusOptions::new();
    opts.show(StatusShow::IndexAndWorkdir)
        .include_untracked(true)
        .recurse_untracked_dirs(true)
        .renames_head_to_index(true);
    let Ok(list) = repo.statuses(Some(&mut opts)) else { return };
    for e in list.iter() {
        let st = e.status();
        if st.is_empty() || st.contains(Status::IGNORED) {
            continue;
        }
        // The new name of a renamed file
        let delta = e.index_to_workdir().or_else(|| e.head_to_index());
        let Some(rel) = delta.as_ref().and_then(|d| d.new_file().path_bytes()).filter(|r| !r.is_empty()) else {
            continue;
        };
        let (mut role, mut letter, mut is_untracked) = (PAL_GIT_MODIFIED, &b"M"[..], false);
        if st.contains(Status::CONFLICTED) {
            (role, letter) = (PAL_GIT_CONFLICT, b"!");
        } else if st.contains(Status::WT_NEW) && !st.intersects(INDEX_CHANGES) {
            (role, letter, is_untracked) = (PAL_GIT_ADDED, b"U", true);
        } else if st.contains(Status::INDEX_NEW) && !st.intersects(WT_CHANGES) {
            (role, letter) = (PAL_GIT_ADDED, b"A"); // added to the index, unchanged since
        } else if st.intersects(Status::INDEX_DELETED | Status::WT_DELETED) {
            (role, letter) = (PAL_GIT_DELETED, b"D");
        } else if st.intersects(Status::INDEX_RENAMED | Status::WT_RENAMED) {
            (role, letter) = (PAL_GIT_RENAMED, b"R");
        }
        add_status(statuses, &git_root, rel, role, letter, !is_untracked, is_untracked);
    }
}

/// The branch line of `git status --branch`: "## main...origin/main [ahead 1,
/// behind 2]", "## No commits yet on main", "## HEAD (no branch)"
fn parse_branch_line(line: &[u8]) -> (Vec<u8>, bool, u32, u32) {
    let mut b = &line[3..];
    for prefix in [&b"No commits yet on "[..], b"Initial commit on "] {
        if let Some(rest) = b.strip_prefix(prefix) {
            b = rest;
        }
    }
    let find = |hay: &[u8], needle: &[u8]| hay.windows(needle.len()).position(|w| w == needle);
    let dots = find(b, b"...");
    let space = b.iter().position(|&c| c == b' ');
    let end = dots.or(space).unwrap_or(b.len());
    let branch = if b.starts_with(b"HEAD (no branch)") { b"HEAD".to_vec() } else { b[..end].to_vec() };
    let counts = b[end..].iter().position(|&c| c == b'[').map(|i| &b[end + i..]);
    let number = |word: &[u8]| -> u32 {
        counts.and_then(|c| find(c, word).map(|i| glib::ascii_strtoull(&c[i + word.len()..], 10).0 as u32)).unwrap_or(0)
    };
    (branch, dots.is_some(), number(b"ahead "), number(b"behind "))
}

/// What `git status --porcelain=v1 -z --branch` says
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GitPorcelain {
    /// Full path -> badge markup, rolled up to the folders
    pub statuses: HashMap<Vec<u8>, Vec<u8>>,
    /// The branch line's branch ("HEAD" when detached), None without one
    pub branch: Option<Vec<u8>>,
    pub has_upstream: bool,
    pub ahead: u32,
    pub behind: u32,
}

/// The statuses of `git status --porcelain=v1 -z --branch` output (data)
/// for the work tree at git_root, with the branch, the upstream and the
/// counts
pub fn git_parse_porcelain(git_root: &[u8], data: &[u8]) -> GitPorcelain {
    let mut out = GitPorcelain::default();
    let root = canonical(git_root);
    let mut p = 0;
    while p < data.len() {
        let Some(nul) = data[p..].iter().position(|&c| c == 0).map(|i| p + i) else { break }; // cut short
        let entry = &data[p..nul];
        p = nul + 1;
        if entry.starts_with(b"## ") {
            let (name, upstream, a, b) = parse_branch_line(entry);
            out.branch = Some(name);
            out.has_upstream = upstream;
            out.ahead = a;
            out.behind = b;
            continue;
        }
        if entry.len() < 4 || entry[2] != b' ' {
            continue;
        }
        let (x, y) = (entry[0], entry[1]);
        let rel = &entry[3..];
        if x == b'R' || x == b'C' {
            // "R  new\0old": the old name follows
            if let Some(old) = data[p..].iter().position(|&c| c == 0) {
                p += old + 1;
            }
        }
        if x == b'!' && y == b'!' {
            continue; // ignored
        }
        let (mut role, mut letter, mut untracked) = (PAL_GIT_MODIFIED, &b"M"[..], false);
        if x == b'U' || y == b'U' || (x == b'A' && y == b'A') || (x == b'D' && y == b'D') {
            (role, letter) = (PAL_GIT_CONFLICT, b"!");
        } else if x == b'?' && y == b'?' {
            (role, letter, untracked) = (PAL_GIT_ADDED, b"U", true);
        } else if x == b'A' && y == b' ' {
            (role, letter) = (PAL_GIT_ADDED, b"A");
        } else if x == b'D' || y == b'D' {
            (role, letter) = (PAL_GIT_DELETED, b"D");
        } else if x == b'R' || y == b'R' {
            (role, letter) = (PAL_GIT_RENAMED, b"R");
        }
        let plain = rel.strip_suffix(b"/").unwrap_or(rel); // an untracked folder
        if !plain.is_empty() {
            add_status(&mut out.statuses, &root, plain, role, letter, !untracked, untracked);
        }
    }
    out
}

/// The badges of the work tree dir is in (full path -> badge markup,
/// rolled up to the folders), or, in none, of the repositories just below
/// dir; empty when none
pub fn scan_git_statuses(dir: &[u8]) -> HashMap<Vec<u8>, Vec<u8>> {
    let mut statuses = Statuses::new();
    let d = glib::until_nul(dir);
    if d.is_empty() {
        return statuses;
    }
    if let Some(root) = find_git_root(d) {
        scan_git_repo_into(&mut statuses, &root);
    } else if is_dir(d) {
        // dir is in no repository: the repositories just below it
        if let Ok(entries) = std::fs::read_dir(glib::path_from_bytes(d)) {
            for entry in entries.map_while(Result::ok) {
                let sub = build(d, &glib::path_bytes(std::path::Path::new(&entry.file_name())));
                if exists(&build(&sub, b".git")) {
                    scan_git_repo_into(&mut statuses, &sub);
                }
            }
        }
    }
    statuses
}

/// The contents of a file, up to its first NUL (as C reads them)
fn contents(path: &[u8]) -> Option<Vec<u8>> {
    let text = gtk4::glib::file_get_contents(glib::path_from_bytes(path)).ok()?;
    Some(glib::until_nul(&text).to_vec())
}

/// g_strstrip()
fn strip(s: &[u8]) -> &[u8] {
    glib::strip(s)
}

/// The git folder of the work tree at git_root: its ".git" folder, or the
/// one its ".git" file names ("gitdir: ..."); None if none (or no root
/// given: empty)
pub fn git_resolve_dir(git_root: &[u8]) -> Option<Vec<u8>> {
    let git_root = Some(glib::until_nul(git_root)).filter(|r| !r.is_empty())?;
    let dot_git = build(git_root, b".git");
    if is_dir(&dot_git) {
        return Some(dot_git);
    }
    let text = contents(&dot_git)?;
    let p = strip(text.strip_prefix(b"gitdir:")?);
    if names_server(p) && !names_server(git_root) {
        return None;
    }
    if glib::path_is_absolute(p) {
        Some(p.to_vec())
    } else {
        Some(build(git_root, p))
    }
}

/// The branch checked out in the repository dir is in (from .git/HEAD,
/// no subprocess), the short hash of a detached HEAD; None outside one
pub fn git_read_branch(dir: &[u8]) -> Option<Vec<u8>> {
    let git_dir = find_git_root(dir).and_then(|root| git_resolve_dir(&root))?;
    let head = contents(&build(&git_dir, b"HEAD"))?;
    let head = strip(&head);
    let branch = if let Some(b) = head.strip_prefix(b"ref: refs/heads/") {
        Some(b)
    } else if let Some(b) = head.strip_prefix(b"ref: ") {
        Some(b)
    } else if !head.is_empty() {
        Some(&head[..head.len().min(7)])
    } else {
        None
    };
    branch.map(<[u8]>::to_vec)
}

/// A branch of a repository
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GitBranchInfo {
    pub name: String,
    /// Checked out
    pub is_head: bool,
    /// A remote-tracking branch (origin/main)
    pub is_remote: bool,
}

impl GitBranchInfo {
    /// The current branch first, then the local ones, then by name (any case)
    fn compare(&self, bb: &GitBranchInfo) -> std::cmp::Ordering {
        use std::cmp::Ordering::*;
        if self.is_head != bb.is_head {
            return if self.is_head { Less } else { Greater };
        }
        if self.is_remote != bb.is_remote {
            return if self.is_remote { Greater } else { Less };
        }
        glib::ascii_casecmp(self.name.as_bytes(), bb.name.as_bytes())
    }
}

fn branch_info(name: &[u8], is_head: bool, is_remote: bool) -> GitBranchInfo {
    GitBranchInfo { name: glib::lossy(name), is_head, is_remote }
}

/// The repository of the work tree dir is in
fn open_repo_of(dir: &[u8]) -> Option<Repository> {
    find_git_root(dir).and_then(|root| git_lib_repo(&root))
}

/// The branches of the repository dir is in, the current one first; None
/// outside a repository
pub fn git_list_branches(dir: &[u8]) -> Option<Vec<GitBranchInfo>> {
    let d = Some(glib::until_nul(dir)).filter(|d| !d.is_empty())?;
    let repo = open_repo_of(d)?;
    let mut branches = list_branches(&repo);
    branches.sort_by(GitBranchInfo::compare);
    Some(branches)
}

/// The branches of repo, and HEAD when detached
fn list_branches(repo: &Repository) -> Vec<GitBranchInfo> {
    let mut branches = Vec::new();
    if let Ok(iter) = repo.branches(None) {
        // (git_branch_next() until its first error)
        for (branch, kind) in iter.map_while(Result::ok) {
            if let Ok(n) = branch.name_bytes() {
                let remote = kind == BranchType::Remote;
                if !remote || !n.ends_with(b"/HEAD") {
                    branches.push(branch_info(n, branch.is_head(), remote));
                }
            }
        }
    }
    if repo.head_detached().unwrap_or(false) {
        if let Ok(head) = repo.head() {
            let full = head.target().map(|oid| oid.to_string()).unwrap_or_default();
            let sha = &full.as_bytes()[..full.len().min(7)];
            branches.push(branch_info(&[b"(HEAD detached at ", sha, b")"].concat(), true, false));
        }
    }
    branches
}

/// Why a branch could not be checked out
#[derive(Debug)]
pub enum CheckoutError {
    /// No branch name was given
    NoName,
    NotInRepository,
    /// libgit2 cannot open the repository
    CannotOpen,
    BranchNotFound,
    /// What git says
    Git(String),
    /// The work was given up
    Unknown,
}

impl std::fmt::Display for CheckoutError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(match self {
            Self::NoName => "Invalid argument",
            Self::NotInRepository => "Not in a Git repository",
            Self::CannotOpen => "Failed to open repository",
            Self::BranchNotFound => "Branch not found",
            Self::Git(message) => message,
            Self::Unknown => "unknown error",
        })
    }
}

impl std::error::Error for CheckoutError {}

/// The error of libgit2, or fallback when it has no message
fn git_error(e: &git2::Error, fallback: &str) -> CheckoutError {
    CheckoutError::Git(if e.message().is_empty() { fallback } else { e.message() }.to_owned())
}

/// Check out branch_name (a remote-tracking one: a local branch made on it)
/// in the repository dir is in; Err: why not
pub fn git_checkout_branch(dir: &[u8], branch_name: &[u8]) -> Result<(), CheckoutError> {
    let name = glib::until_nul(branch_name);
    if name.is_empty() {
        return Err(CheckoutError::NoName);
    }
    let Some(root) = find_git_root(dir) else { return Err(CheckoutError::NotInRepository) };
    let Some(repo) = git_lib_repo(&root) else { return Err(CheckoutError::CannotOpen) };
    checkout(&repo, name)
}

/// The branch of a lookup, None after recording its error in last
fn keep<'r>(r: Result<git2::Branch<'r>, git2::Error>, last: &mut Option<git2::Error>) -> Option<git2::Branch<'r>> {
    r.map_err(|e| *last = Some(e)).ok()
}

fn checkout(repo: &Repository, name: &[u8]) -> Result<(), CheckoutError> {
    // git2 takes branch names as &str: a name that is not UTF-8 is found nowhere
    let utf8 = std::str::from_utf8(name).map_err(|_| CheckoutError::BranchNotFound)?;
    // The last libgit2 error, as git_error_last() would give it
    let mut last: Option<git2::Error> = None;

    let mut branch_ref = keep(repo.find_branch(utf8, BranchType::Local), &mut last);
    if branch_ref.is_none() {
        if let Some(remote_ref) = keep(repo.find_branch(utf8, BranchType::Remote), &mut last) {
            let local = match utf8.find('/') {
                Some(i) => &utf8[i + 1..],
                None => utf8,
            };
            branch_ref = keep(repo.find_branch(local, BranchType::Local), &mut last);
            if branch_ref.is_none() {
                match remote_ref.get().peel(ObjectType::Commit).and_then(|o| o.peel_to_commit()) {
                    Ok(commit) => {
                        branch_ref = keep(repo.branch(local, &commit, false), &mut last);
                        if let Some(b) = branch_ref.as_mut() {
                            let _ = b.set_upstream(Some(utf8)); // a failure changes nothing
                        }
                    }
                    Err(e) => last = Some(e),
                }
            }
        }
    }
    let Some(branch_ref) = branch_ref else {
        return Err(last.map_or(CheckoutError::BranchNotFound, |e| git_error(&e, "Branch not found")));
    };

    let treeish = branch_ref.get().peel(ObjectType::Commit).map_err(|e| git_error(&e, "Failed to resolve commit"))?;
    let mut opts = git2::build::CheckoutBuilder::new();
    opts.safe();
    repo.checkout_tree(&treeish, Some(&mut opts)).map_err(|e| git_error(&e, "Conflict prevents checkout"))?;
    let refname = branch_ref.get().name_bytes();
    repo.set_head_bytes(refname).map_err(|e| git_error(&e, "Failed to set HEAD"))
}

/// How far HEAD is ahead of and behind its upstream in the repository dir
/// is in; None outside one, on no branch or with no upstream
pub fn git_read_ahead_behind(dir: &[u8]) -> Option<(u32, u32)> {
    let d = Some(glib::until_nul(dir)).filter(|d| !d.is_empty())?;
    let repo = open_repo_of(d)?;
    let head = repo.head().ok()?;
    if !head.is_branch() {
        return None;
    }
    let head = git2::Branch::wrap(head);
    let upstream = head.upstream().ok()?;
    let target = |r: &git2::Reference| r.target().or_else(|| r.resolve().ok().and_then(|r| r.target()));
    let local = target(head.get())?;
    let up = target(upstream.get())?;
    let (a, b) = repo.graph_ahead_behind(local, up).ok()?;
    Some((a as u32, b as u32))
}

/// The content of path at HEAD (up to its first NUL), None if it is not
/// in HEAD of a repository
pub fn git_read_head_blob(path: &[u8]) -> Option<Vec<u8>> {
    let path = Some(glib::until_nul(path)).filter(|p| !p.is_empty())?;
    let full = canonical(path);
    let root = find_git_root(&dirname(&full))?;
    let rel = path_below(&root, &full)?;
    let repo = git_lib_repo(&root)?;
    let tree = repo.revparse_single("HEAD^{tree}").ok()?;
    let entry = tree.as_tree()?.get_path(&glib::path_from_bytes(&rel)).ok()?;
    if entry.kind() != Some(ObjectType::Blob) {
        return None;
    }
    let blob = repo.find_blob(entry.id()).ok()?;
    Some(glib::until_nul(blob.content()).to_vec())
}

/// A commit of the history (git_log.rs), its text valid UTF-8
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GitCommitInfo {
    /// Full SHA in hex
    pub hash: String,
    pub short_hash: String,
    /// First paragraph, on one line
    pub subject: String,
    /// Whole message, no trailing white space
    pub message: String,
    pub author: String,
    /// Relative date ("2 days ago")
    pub date: String,
    /// Unix time of the commit
    pub time: i64,
    /// Full SHAs of the parents
    pub parents: Vec<Vec<u8>>,
}

/// printf of a translated "%d ..." format
fn printf_d(format: &str, v: i32) -> String {
    glib::lossy(&glib::printf(format, &[glib::Arg::D(v)]))
}

/// The unit an age is told in
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum AgeUnit {
    Second,
    Minute,
    Hour,
    Day,
    Week,
    Month,
    Year,
}

/// "3 days ago"
fn units_ago(n: i64, unit: AgeUnit) -> String {
    let k = n as std::ffi::c_ulong as u64;
    let format = match unit {
        AgeUnit::Second => ntr("%d second ago", "%d seconds ago", k),
        AgeUnit::Minute => ntr("%d minute ago", "%d minutes ago", k),
        AgeUnit::Hour => ntr("%d hour ago", "%d hours ago", k),
        AgeUnit::Day => ntr("%d day ago", "%d days ago", k),
        AgeUnit::Week => ntr("%d week ago", "%d weeks ago", k),
        AgeUnit::Month => ntr("%d month ago", "%d months ago", k),
        _ => ntr("%d year ago", "%d years ago", k),
    };
    printf_d(&format, n as i32)
}

/// "2 days ago" for seconds ago, with the same steps and rounding as git
/// (show_date_relative() in date.c)
pub fn git_relative_date(seconds: i64) -> String {
    if seconds < 0 {
        return tr("in the future");
    }
    let mut diff = seconds;
    if diff < 90 {
        return units_ago(diff, AgeUnit::Second);
    }
    diff = (diff + 30) / 60; // minutes
    if diff < 90 {
        return units_ago(diff, AgeUnit::Minute);
    }
    diff = (diff + 30) / 60; // hours
    if diff < 36 {
        return units_ago(diff, AgeUnit::Hour);
    }
    diff = (diff + 12) / 24; // days
    if diff < 14 {
        return units_ago(diff, AgeUnit::Day);
    }
    if diff < 70 {
        return units_ago((diff + 3) / 7, AgeUnit::Week);
    }
    if diff < 365 {
        return units_ago((diff + 15) / 30, AgeUnit::Month);
    }
    if diff < 1825 {
        let total_months = (diff * 12 * 2 + 365) / (365 * 2);
        let (years, months) = (total_months / 12, total_months % 12);
        if months == 0 {
            return units_ago(years, AgeUnit::Year);
        }
        let y = printf_d(&ntr("%d year", "%d years", years as std::ffi::c_ulong as u64), years as i32);
        let m = printf_d(&ntr("%d month", "%d months", months as std::ffi::c_ulong as u64), months as i32);
        return glib::lossy(&glib::printf(
            // TRANSLATORS: "1 year, 2 months ago"
            &tr("%1$s, %2$s ago"),
            &[glib::Arg::S(y.as_bytes()), glib::Arg::S(m.as_bytes())],
        ));
    }
    units_ago((diff + 183) / 365, AgeUnit::Year)
}

/// Call func on each file of the work tree of root, '/'-separated relative
/// paths with their kind (FileTracking::Tracked, FileTracking::Untracked, FileTracking::Ignored with
/// with_ignored) until it returns false; false when root is no repository
pub fn list_files_by_kind(root: &[u8], with_ignored: bool, func: &mut dyn FnMut(&[u8], FileTracking) -> bool) -> bool {
    let Some(repo) = git_lib_repo(glib::until_nul(root)) else { return false };
    let Ok(index) = repo.index() else { return false };
    // A file in conflict has an index entry per side: listed once
    let mut seen: HashSet<Vec<u8>> = HashSet::new();
    let mut go_on = true;
    for e in index.iter() {
        if !go_on {
            break;
        }
        if seen.insert(e.path.clone()) {
            go_on = func(&e.path, FileTracking::Tracked);
        }
    }
    drop(index);

    let mut opts = StatusOptions::new();
    opts.show(StatusShow::Workdir).include_untracked(true).recurse_untracked_dirs(true).exclude_submodules(true);
    if with_ignored {
        opts.include_ignored(true).recurse_ignored_dirs(true);
    }
    if !go_on {
        return true;
    }
    if let Ok(list) = repo.statuses(Some(&mut opts)) {
        for e in list.iter() {
            if !go_on {
                break;
            }
            let st = e.status();
            if !st.intersects(Status::WT_NEW | Status::IGNORED) {
                continue;
            }
            let Some(delta) = e.index_to_workdir() else { continue };
            if let Some(r) = delta.new_file().path_bytes() {
                if seen.insert(r.to_vec()) {
                    go_on = func(
                        r,
                        if st.contains(Status::IGNORED) { FileTracking::Ignored } else { FileTracking::Untracked },
                    );
                }
            }
        }
    }
    true
}
