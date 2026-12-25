//! The uncommitted changes of a work tree, read through libgit2 (see
//! git/git_worktree.rs)

#![forbid(unsafe_code)]

use crate::gettext::tr_static_cstr;
use crate::git::git_lib::{git_lib_patch_text, git_lib_repo};
use crate::glib;
use git2::Delta;
use gtk4::gio;
use gtk4::prelude::*;
use std::ffi::{c_int, c_uint, CStr, CString};

pub const GIT_CHANGE_GROUPS: usize = 3;

/// The group of a changed file in the Git tab
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ChangeGroup {
    #[default]
    Staged,
    Unstaged,
    Untracked,
}

/// GIT_CHANGE_MAX_SIZE
const MAX_SIZE: i64 = 4 * 1024 * 1024;

/// A changed file of a work tree
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GitChange {
    /// From the work tree root, '/' separators
    pub path: CString,
    /// Renamed from
    pub old_path: Option<CString>,
    pub group: ChangeGroup,
    /// 'M', 'A', 'D', 'R', 'T', 'U', '!'
    pub status: u8,
    /// Lines added, -1 for a binary file
    pub added: c_int,
    /// Lines removed, -1 for a binary file
    pub removed: c_int,
}

/// Changes of the index against HEAD, and of the work tree against the
/// index (a conflict is one of them), as git_read_changes() groups them
/// (git_status_t bits)
const INDEX_FLAGS: u32 = 0x1 | 0x2 | 0x4 | 0x8 | 0x10;
const WORKDIR_FLAGS: u32 = 0x100 | 0x200 | 0x400 | 0x800 | 0x80 | 0x8000;
const STATUS_CONFLICTED: u32 = 0x8000;

/// The title of a group of changes, translated
pub fn git_change_group_title(group: ChangeGroup) -> &'static CStr {
    (match group {
        // TRANSLATORS: the groups of the Changes view of the Git tab
        ChangeGroup::Staged => tr_static_cstr("Staged"),
        ChangeGroup::Unstaged => tr_static_cstr("Changes"),
        ChangeGroup::Untracked => tr_static_cstr("Untracked"),
    }) as _
}

fn status_letter(status: Delta) -> u8 {
    match status {
        Delta::Added | Delta::Copied => b'A',
        Delta::Deleted => b'D',
        Delta::Renamed => b'R',
        Delta::Typechange => b'T',
        Delta::Untracked => b'U',
        Delta::Conflicted => b'!',
        _ => b'M',
    }
}

fn cancelled(cancellable: Option<&gio::Cancellable>) -> bool {
    cancellable.is_some_and(|c| c.is_cancelled())
}

/// The options of both diffs: type changes, git's indent heuristic, big
/// files as binary; with_untracked: the untracked files, one by one, with
/// their content (their lines count as added)
fn diff_options(with_untracked: bool) -> git2::DiffOptions {
    let mut opts = git2::DiffOptions::new();
    opts.include_typechange(true).indent_heuristic(true);
    if with_untracked {
        opts.include_untracked(true).recurse_untracked_dirs(true).show_untracked_content(true);
    }
    opts.max_size(MAX_SIZE);
    opts
}

/// The tree of HEAD, None on a branch without commits yet
fn head_tree(repo: &git2::Repository) -> Option<git2::Tree<'_>> {
    repo.revparse_single("HEAD^{tree}").ok()?.into_tree().ok()
}

/// Index against HEAD, renames found as `git status` finds them
fn staged_diff<'r>(repo: &'r git2::Repository, index: &git2::Index) -> Option<git2::Diff<'r>> {
    let mut opts = diff_options(false);
    let tree = head_tree(repo);
    let mut diff = repo.diff_tree_to_index(tree.as_ref(), Some(index), Some(&mut opts)).ok()?;
    let _ = diff.find_similar(Some(git2::DiffFindOptions::new().renames(true)));
    Some(diff)
}

/// Work tree against the index; path: only that file (None: all)
fn workdir_diff<'r>(repo: &'r git2::Repository, index: &git2::Index, path: Option<&[u8]>) -> Option<git2::Diff<'r>> {
    let mut opts = diff_options(true);
    if let Some(path) = path {
        opts.pathspec(path.to_vec()).disable_pathspec_match(true);
    }
    repo.diff_index_to_workdir(Some(index), Some(&mut opts)).ok()
}

/// The path of a delta: the new one, else the old one (None if neither)
fn delta_path<'a>(d: &git2::DiffDelta<'a>) -> Option<&'a [u8]> {
    d.new_file().path_bytes().or_else(|| d.old_file().path_bytes())
}

/// The change of delta d (number i) of diff, with its line counts
fn change_of(diff: &git2::Diff, d: &git2::DiffDelta, i: usize, group: ChangeGroup) -> GitChange {
    let path = delta_path(d);
    let mut old_path = None;
    if d.status() == Delta::Renamed && d.old_file().path_bytes() != path {
        old_path = d.old_file().path_bytes().map(glib::cstring);
    }
    let mut c = GitChange {
        path: glib::cstring(path.unwrap_or_default()),
        old_path,
        group,
        status: status_letter(d.status()),
        added: -1,
        removed: -1,
    };
    if let Ok(Some(patch)) = git2::Patch::from_diff(diff, i) {
        if !patch.delta().flags().is_binary() {
            let (_, added, removed) = patch.line_stats().unwrap_or((0, 0, 0));
            c.added = added.min(i32::MAX as usize) as c_int;
            c.removed = removed.min(i32::MAX as usize) as c_int;
        }
    }
    c
}

/// Add the deltas of diff that belong to group (untracked: only the
/// untracked files, else all but those) to out, up to max. false when
/// cancelled.
fn collect(
    out: &mut Vec<GitChange>,
    diff: Option<&git2::Diff>,
    group: ChangeGroup,
    max: c_uint,
    more: &mut bool,
    cancellable: Option<&gio::Cancellable>,
) -> bool {
    let Some(diff) = diff else { return true };
    for (i, d) in diff.deltas().enumerate() {
        if d.status() == Delta::Unmodified || d.status() == Delta::Ignored {
            continue;
        }
        let untracked = d.status() == Delta::Untracked;
        if untracked != (group == ChangeGroup::Untracked) {
            continue;
        }
        if cancelled(cancellable) {
            return false;
        }
        if max > 0 && out.len() >= max as usize {
            *more = true;
            return true;
        }
        out.push(change_of(diff, &d, i, group));
    }
    true
}

/// The changes of the work tree at root, staged ones first, then the
/// others, then the untracked files; at most max (0: all), the second
/// value true when some were left out. None when root is not a work tree
/// or when cancelled.
pub fn git_read_changes(
    root: &[u8],
    max: c_uint,
    cancellable: Option<&gio::Cancellable>,
) -> Option<(Vec<GitChange>, bool)> {
    let repo = git_lib_repo(root)?;
    let mut left_out = false;
    let mut out = Vec::new();
    let index = repo.index().ok()?;
    let staged = staged_diff(&repo, &index);
    let work = if cancelled(cancellable) { None } else { workdir_diff(&repo, &index, None) };
    let ok = !cancelled(cancellable)
        && collect(&mut out, staged.as_ref(), ChangeGroup::Staged, max, &mut left_out, cancellable)
        && collect(&mut out, work.as_ref(), ChangeGroup::Unstaged, max, &mut left_out, cancellable)
        && collect(&mut out, work.as_ref(), ChangeGroup::Untracked, max, &mut left_out, cancellable);
    ok.then_some((out, left_out))
}

/// How many changes the work tree at root has (a file staged and changed
/// again counts twice), -1 when it cannot be read or when cancelled
pub fn git_count_changes(root: &[u8], cancellable: Option<&gio::Cancellable>) -> c_int {
    let Some(repo) = git_lib_repo(root) else { return -1 };
    let mut count: c_int = -1;
    let mut opts = git2::StatusOptions::new();
    opts.show(git2::StatusShow::IndexAndWorkdir)
        .include_untracked(true)
        .recurse_untracked_dirs(true)
        .renames_head_to_index(true);
    if !cancelled(cancellable) {
        if let Ok(list) = repo.statuses(Some(&mut opts)) {
            count = 0;
            for e in list.iter() {
                let status = e.status().bits();
                if status & STATUS_CONFLICTED != 0 {
                    count += 1; // one change, not staged
                    continue;
                }
                count += (status & INDEX_FLAGS != 0) as c_int;
                count += (status & WORKDIR_FLAGS != 0) as c_int;
            }
        }
    }
    drop(repo);
    if cancelled(cancellable) {
        -1
    } else {
        count
    }
}

/// The patch of the delta of diff whose new (or old) path is path, "" if
/// there is none
fn patch_of(diff: &git2::Diff, path: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    for (i, d) in diff.deltas().enumerate() {
        if delta_path(&d) != Some(path) {
            continue;
        }
        if let Ok(Some(mut patch)) = git2::Patch::from_diff(diff, i) {
            let _ = patch.print(&mut |delta, _hunk, line| {
                let no_content = delta.old_file().size() == 0 && delta.new_file().size() == 0;
                git_lib_patch_text(&mut out, line.origin() as u8, line.content(), no_content);
                true
            });
        }
        break;
    }
    glib::make_valid(&out)
}

/// The patch of the change of path in group (valid UTF-8), "" when it has
/// none; None when path is empty or the work tree cannot be read
pub fn git_change_patch(root: &[u8], path: &[u8], group: ChangeGroup) -> Option<Vec<u8>> {
    if path.is_empty() {
        return None;
    }
    let repo = git_lib_repo(root)?;
    let path = glib::until_nul(path);
    let index = repo.index().ok()?;
    // Staged: the whole index, for the renames (a path filter would keep
    // only the new name, an added file); the work tree: that file only
    let diff =
        if group == ChangeGroup::Staged { staged_diff(&repo, &index) } else { workdir_diff(&repo, &index, Some(path)) };
    diff.map(|diff| patch_of(&diff, path))
}
