//! The uncommitted changes of a work tree, read through libgit2 (see
//! git/git_worktree.rs)

use crate::gettext::tr_static;
use crate::glib::{self, GString};
use crate::git::git_lib::{git_lib_open, git_lib_patch_line, GitRepo};
use gtk4::gio;
use gtk4::prelude::*;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::ptr::{null, null_mut};

pub const GIT_CHANGE_GROUPS: usize = 3;

/// GitChangeGroup
/// GitChangeGroup
pub const GIT_CHANGE_STAGED: c_int = 0;
pub const GIT_CHANGE_UNSTAGED: c_int = 1;
pub const GIT_CHANGE_UNTRACKED: c_int = 2;

/// GIT_CHANGE_MAX_SIZE
const MAX_SIZE: i64 = 4 * 1024 * 1024;

/// A changed file of a work tree
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GitChange {
    /// From the work tree root, '/' separators
    pub path: CString,
    /// Renamed from
    pub old_path: Option<CString>,
    pub group: c_int,
    /// 'M', 'A', 'D', 'R', 'T', 'U', '!'
    pub status: u8,
    /// Lines added, -1 for a binary file
    pub added: c_int,
    /// Lines removed, -1 for a binary file
    pub removed: c_int,
}

// libgit2 (git2.h, checked against libgit2 1.9 with offsetof)
type Repo = c_void;
type Index = c_void;
type Tree = c_void;
type Diff = c_void;
type Patch = c_void;
type StatusList = c_void;

#[repr(C)]
struct StrArray {
    strings: *mut *mut c_char,
    count: usize,
}

#[repr(C)]
struct DiffOptions {
    version: c_uint,
    flags: u32,
    ignore_submodules: c_int,
    pathspec: StrArray,
    notify_cb: *mut c_void,
    progress_cb: *mut c_void,
    payload: *mut c_void,
    context_lines: u32,
    interhunk_lines: u32,
    oid_type: c_int,
    id_abbrev: u16,
    max_size: i64,
    old_prefix: *const c_char,
    new_prefix: *const c_char,
}

#[repr(C)]
struct DiffFindOptions {
    version: c_uint,
    flags: u32,
    rename_threshold: u16,
    rename_from_rewrite_threshold: u16,
    copy_threshold: u16,
    break_rewrite_threshold: u16,
    rename_limit: usize,
    metric: *mut c_void,
}

#[repr(C)]
struct StatusOptions {
    version: c_uint,
    show: c_int,
    flags: c_uint,
    pathspec: StrArray,
    baseline: *mut Tree,
    rename_threshold: u16,
}

#[repr(C)]
struct StatusEntry {
    status: c_uint,
    head_to_index: *mut c_void,
    index_to_workdir: *mut c_void,
}

#[repr(C)]
struct DiffFile {
    id: [u8; 20],
    path: *const c_char,
    size: u64,
    flags: u32,
    mode: u16,
    id_abbrev: u16,
}

#[repr(C)]
struct DiffDelta {
    status: c_int,
    flags: u32,
    similarity: u16,
    nfiles: u16,
    old_file: DiffFile,
    new_file: DiffFile,
}

const DELTA_UNMODIFIED: c_int = 0;
const DELTA_ADDED: c_int = 1;
const DELTA_DELETED: c_int = 2;
const DELTA_RENAMED: c_int = 4;
const DELTA_COPIED: c_int = 5;
const DELTA_IGNORED: c_int = 6;
const DELTA_UNTRACKED: c_int = 7;
const DELTA_TYPECHANGE: c_int = 8;
const DELTA_CONFLICTED: c_int = 10;

const DIFF_INCLUDE_UNTRACKED: u32 = 0x8;
const DIFF_RECURSE_UNTRACKED_DIRS: u32 = 0x10;
const DIFF_INCLUDE_TYPECHANGE: u32 = 0x40;
const DIFF_DISABLE_PATHSPEC_MATCH: u32 = 0x1000;
const DIFF_INDENT_HEURISTIC: u32 = 0x40000;
const DIFF_SHOW_UNTRACKED_CONTENT: u32 = 0x200_0000;
const DIFF_FLAG_BINARY: u32 = 0x1;
const DIFF_FIND_RENAMES: u32 = 0x1;

const STATUS_SHOW_INDEX_AND_WORKDIR: c_int = 0;
const STATUS_OPT_INCLUDE_UNTRACKED: c_uint = 0x1;
const STATUS_OPT_RECURSE_UNTRACKED_DIRS: c_uint = 0x10;
const STATUS_OPT_RENAMES_HEAD_TO_INDEX: c_uint = 0x80;

/// Changes of the index against HEAD, and of the work tree against the
/// index (a conflict is one of them), as git_read_changes() groups them
const INDEX_FLAGS: c_uint = 0x1 | 0x2 | 0x4 | 0x8 | 0x10;
const WORKDIR_FLAGS: c_uint = 0x100 | 0x200 | 0x400 | 0x800 | 0x80 | 0x8000;
const STATUS_CONFLICTED: c_uint = 0x8000;

type LineCb = unsafe extern "C" fn(*const c_void, *const c_void, *const c_void, *mut c_void) -> c_int;

extern "C" {
    fn git_repository_index(out: *mut *mut Index, repo: *mut Repo) -> c_int;
    fn git_index_free(index: *mut Index);
    fn git_revparse_single(out: *mut *mut c_void, repo: *mut Repo, spec: *const c_char) -> c_int;
    fn git_tree_free(tree: *mut Tree);
    fn git_diff_options_init(opts: *mut DiffOptions, version: c_uint) -> c_int;
    fn git_diff_find_options_init(opts: *mut DiffFindOptions, version: c_uint) -> c_int;
    fn git_diff_tree_to_index(diff: *mut *mut Diff, repo: *mut Repo, old_tree: *mut Tree, index: *mut Index, opts: *const DiffOptions) -> c_int;
    fn git_diff_index_to_workdir(diff: *mut *mut Diff, repo: *mut Repo, index: *mut Index, opts: *const DiffOptions) -> c_int;
    fn git_diff_find_similar(diff: *mut Diff, options: *const DiffFindOptions) -> c_int;
    fn git_diff_num_deltas(diff: *const Diff) -> usize;
    fn git_diff_get_delta(diff: *const Diff, idx: usize) -> *const DiffDelta;
    fn git_diff_free(diff: *mut Diff);
    fn git_patch_from_diff(out: *mut *mut Patch, diff: *mut Diff, idx: usize) -> c_int;
    fn git_patch_get_delta(patch: *const Patch) -> *const DiffDelta;
    fn git_patch_line_stats(context: *mut usize, additions: *mut usize, deletions: *mut usize, patch: *const Patch) -> c_int;
    fn git_patch_print(patch: *mut Patch, print_cb: LineCb, payload: *mut c_void) -> c_int;
    fn git_patch_free(patch: *mut Patch);
    fn git_status_options_init(opts: *mut StatusOptions, version: c_uint) -> c_int;
    fn git_status_list_new(out: *mut *mut StatusList, repo: *mut Repo, opts: *const StatusOptions) -> c_int;
    fn git_status_list_entrycount(list: *mut StatusList) -> usize;
    fn git_status_byindex(list: *mut StatusList, idx: usize) -> *const StatusEntry;
    fn git_status_list_free(list: *mut StatusList);
}

/// The title of a group of changes, translated
pub fn git_change_group_title(group: c_int) -> &'static CStr {
    let title = match group {
        // TRANSLATORS: the groups of the Changes view of the Git tab
        GIT_CHANGE_STAGED => tr_static("Staged"),
        GIT_CHANGE_UNSTAGED => tr_static("Changes"),
        GIT_CHANGE_UNTRACKED => tr_static("Untracked"),
        _ => return c"",
    };
    // SAFETY: tr_static() strings live until the process exits
    unsafe { CStr::from_ptr(title) }
}

fn status_letter(status: c_int) -> u8 {
    match status {
        DELTA_ADDED | DELTA_COPIED => b'A',
        DELTA_DELETED => b'D',
        DELTA_RENAMED => b'R',
        DELTA_TYPECHANGE => b'T',
        DELTA_UNTRACKED => b'U',
        DELTA_CONFLICTED => b'!',
        _ => b'M',
    }
}

fn cancelled(cancellable: Option<&gio::Cancellable>) -> bool {
    cancellable.is_some_and(|c| c.is_cancelled())
}

/// The options of both diffs: type changes, git's indent heuristic, big
/// files as binary; with_untracked: the untracked files, one by one, with
/// their content (their lines count as added)
unsafe fn diff_options(with_untracked: bool) -> DiffOptions {
    let mut opts: DiffOptions = std::mem::zeroed();
    git_diff_options_init(&mut opts, 1);
    opts.flags |= DIFF_INCLUDE_TYPECHANGE | DIFF_INDENT_HEURISTIC;
    if with_untracked {
        opts.flags |= DIFF_INCLUDE_UNTRACKED | DIFF_RECURSE_UNTRACKED_DIRS | DIFF_SHOW_UNTRACKED_CONTENT;
    }
    opts.max_size = MAX_SIZE;
    opts
}

/// The tree of HEAD, NULL on a branch without commits yet
unsafe fn head_tree(repo: *mut Repo) -> *mut Tree {
    let mut obj: *mut c_void = null_mut();
    if git_revparse_single(&mut obj, repo, c"HEAD^{tree}".as_ptr()) != 0 {
        return null_mut();
    }
    obj
}

/// Index against HEAD, renames found as `git status` finds them
unsafe fn staged_diff(repo: *mut Repo, index: *mut Index) -> *mut Diff {
    let opts = diff_options(false);
    let tree = head_tree(repo);
    let mut diff: *mut Diff = null_mut();
    if git_diff_tree_to_index(&mut diff, repo, tree, index, &opts) == 0 {
        let mut find: DiffFindOptions = std::mem::zeroed();
        git_diff_find_options_init(&mut find, 1);
        find.flags = DIFF_FIND_RENAMES;
        git_diff_find_similar(diff, &find);
    }
    git_tree_free(tree);
    diff
}

/// Work tree against the index; path: only that file (NULL: all)
unsafe fn workdir_diff(repo: *mut Repo, index: *mut Index, path: *const c_char) -> *mut Diff {
    let mut opts = diff_options(true);
    let mut spec: [*mut c_char; 1] = [path.cast_mut()];
    if !path.is_null() {
        opts.pathspec.strings = spec.as_mut_ptr();
        opts.pathspec.count = 1;
        opts.flags |= DIFF_DISABLE_PATHSPEC_MATCH;
    }
    let mut diff: *mut Diff = null_mut();
    if git_diff_index_to_workdir(&mut diff, repo, index, &opts) != 0 {
        return null_mut();
    }
    diff
}

/// The path of a delta: the new one, else the old one (NULL if neither)
unsafe fn delta_path(d: &DiffDelta) -> *const c_char {
    if !d.new_file.path.is_null() {
        d.new_file.path
    } else {
        d.old_file.path
    }
}

/// The change of delta i of diff, with its line counts
unsafe fn change_of(diff: *mut Diff, i: usize, group: c_int) -> GitChange {
    let d = &*git_diff_get_delta(diff, i);
    let path = delta_path(d);
    let path_bytes = glib::cstr(path).unwrap_or_default();
    let mut old_path = None;
    if d.status == DELTA_RENAMED && glib::cstr(d.old_file.path) != glib::cstr(path) {
        old_path = glib::cstr(d.old_file.path).map(glib::cstring);
    }
    let mut c = GitChange {
        path: glib::cstring(path_bytes),
        old_path,
        group,
        status: status_letter(d.status),
        added: -1,
        removed: -1,
    };
    let mut patch: *mut Patch = null_mut();
    if git_patch_from_diff(&mut patch, diff, i) == 0 && !patch.is_null() {
        let pd = &*git_patch_get_delta(patch);
        if pd.flags & DIFF_FLAG_BINARY == 0 {
            let (mut added, mut removed) = (0usize, 0usize);
            git_patch_line_stats(null_mut(), &mut added, &mut removed, patch);
            c.added = added.min(i32::MAX as usize) as c_int;
            c.removed = removed.min(i32::MAX as usize) as c_int;
        }
    }
    git_patch_free(patch);
    c
}

/// Add the deltas of diff that belong to group (untracked: only the
/// untracked files, else all but those) to out, up to max. false when
/// cancelled.
unsafe fn collect(out: &mut Vec<GitChange>, diff: *mut Diff, group: c_int, max: c_uint, more: &mut bool,
                  cancellable: Option<&gio::Cancellable>) -> bool {
    if diff.is_null() {
        return true;
    }
    let n = git_diff_num_deltas(diff);
    for i in 0..n {
        let d = &*git_diff_get_delta(diff, i);
        if d.status == DELTA_UNMODIFIED || d.status == DELTA_IGNORED {
            continue;
        }
        let untracked = d.status == DELTA_UNTRACKED;
        if untracked != (group == GIT_CHANGE_UNTRACKED) {
            continue;
        }
        if cancelled(cancellable) {
            return false;
        }
        if max > 0 && out.len() >= max as usize {
            *more = true;
            return true;
        }
        out.push(change_of(diff, i, group));
    }
    true
}

/// The index of a repository (git_index_free() it), NULL if none
unsafe fn index_of(repo: &GitRepo) -> *mut Index {
    let mut index: *mut Index = null_mut();
    if git_repository_index(&mut index, repo.as_raw()) != 0 {
        return null_mut();
    }
    index
}

/// The changes of the work tree at root, staged ones first, then the
/// others, then the untracked files; at most max (0: all), the second
/// value true when some were left out. None when root is not a work tree
/// or when cancelled.
pub fn git_read_changes(root: &[u8], max: c_uint, cancellable: Option<&gio::Cancellable>)
                        -> Option<(Vec<GitChange>, bool)> {
    let repo = git_lib_open(root)?;
    let mut left_out = false;
    let mut out = Vec::new();
    // SAFETY: libgit2 on the repository opened; each object freed once
    unsafe {
        let index = index_of(&repo);
        if index.is_null() {
            return None;
        }
        let staged = staged_diff(repo.as_raw(), index);
        let work = if cancelled(cancellable) { null_mut() } else { workdir_diff(repo.as_raw(), index, null()) };
        let ok = !cancelled(cancellable)
            && collect(&mut out, staged, GIT_CHANGE_STAGED, max, &mut left_out, cancellable)
            && collect(&mut out, work, GIT_CHANGE_UNSTAGED, max, &mut left_out, cancellable)
            && collect(&mut out, work, GIT_CHANGE_UNTRACKED, max, &mut left_out, cancellable);
        git_diff_free(work);
        git_diff_free(staged);
        git_index_free(index);
        ok.then_some((out, left_out))
    }
}

/// How many changes the work tree at root has (a file staged and changed
/// again counts twice), -1 when it cannot be read or when cancelled
pub fn git_count_changes(root: &[u8], cancellable: Option<&gio::Cancellable>) -> c_int {
    let Some(repo) = git_lib_open(root) else { return -1 };
    let mut count: c_int = -1;
    // SAFETY: libgit2 on the repository opened; the list freed once
    unsafe {
        let mut opts: StatusOptions = std::mem::zeroed();
        git_status_options_init(&mut opts, 1);
        opts.show = STATUS_SHOW_INDEX_AND_WORKDIR;
        opts.flags = STATUS_OPT_INCLUDE_UNTRACKED | STATUS_OPT_RECURSE_UNTRACKED_DIRS | STATUS_OPT_RENAMES_HEAD_TO_INDEX;
        let mut list: *mut StatusList = null_mut();
        if !cancelled(cancellable) && git_status_list_new(&mut list, repo.as_raw(), &opts) == 0 {
            count = 0;
            let n = git_status_list_entrycount(list);
            for i in 0..n {
                let e = &*git_status_byindex(list, i);
                if e.status & STATUS_CONFLICTED != 0 {
                    count += 1; // one change, not staged
                    continue;
                }
                count += (e.status & INDEX_FLAGS != 0) as c_int;
                count += (e.status & WORKDIR_FLAGS != 0) as c_int;
            }
            git_status_list_free(list);
        }
    }
    drop(repo);
    if cancelled(cancellable) {
        -1
    } else {
        count
    }
}

unsafe extern "C" fn print_line(delta: *const c_void, hunk: *const c_void, line: *const c_void, data: *mut c_void) -> c_int {
    git_lib_patch_line(delta, hunk, line, data)
}

/// The patch of the delta of diff whose new (or old) path is path, "" if
/// there is none
unsafe fn patch_of(diff: *mut Diff, path: *const c_char) -> Vec<u8> {
    let out = glib::g_string_new(null());
    let n = git_diff_num_deltas(diff);
    let want = CStr::from_ptr(path).to_bytes();
    for i in 0..n {
        let d = &*git_diff_get_delta(diff, i);
        if glib::cstr(delta_path(d)) != Some(want) {
            continue;
        }
        let mut patch: *mut Patch = null_mut();
        if git_patch_from_diff(&mut patch, diff, i) == 0 && !patch.is_null() {
            git_patch_print(patch, print_line, out.cast());
        }
        git_patch_free(patch);
        break;
    }
    let s: &GString = &*out;
    let text = glib::make_valid(if s.len == 0 { &[] } else { std::slice::from_raw_parts(s.str.cast::<u8>(), s.len) });
    glib::g_string_free(out, 1);
    text
}

/// The patch of the change of path in group (valid UTF-8), "" when it has
/// none; None when path is empty or the work tree cannot be read
pub fn git_change_patch(root: &[u8], path: &[u8], group: c_int) -> Option<Vec<u8>> {
    if path.is_empty() {
        return None;
    }
    let repo = git_lib_open(root)?;
    let path = glib::cstring(path);
    // SAFETY: libgit2 on the repository opened; each object freed once
    unsafe {
        let index = index_of(&repo);
        if index.is_null() {
            return None;
        }
        // Staged: the whole index, for the renames (a path filter would keep
        // only the new name, an added file); the work tree: that file only
        let diff = if group == GIT_CHANGE_STAGED {
            staged_diff(repo.as_raw(), index)
        } else {
            workdir_diff(repo.as_raw(), index, path.as_ptr())
        };
        let text = (!diff.is_null()).then(|| patch_of(diff, path.as_ptr()));
        git_diff_free(diff);
        git_index_free(index);
        text
    }
}
