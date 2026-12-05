//! The uncommitted changes of a work tree, read through libgit2 (see
//! src/git/git_worktree.h)

use crate::gettext::tr_static;
use crate::glib::{self, GPtrArray, GString, Gboolean};
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};

/// GitChangeGroup
const GIT_CHANGE_STAGED: c_int = 0;
const GIT_CHANGE_UNSTAGED: c_int = 1;
const GIT_CHANGE_UNTRACKED: c_int = 2;

/// GIT_CHANGE_MAX_SIZE
const MAX_SIZE: i64 = 4 * 1024 * 1024;

/// GitChange
#[repr(C)]
pub struct GitChange {
    pub path: *mut c_char,     // from the work tree root, '/' separators
    pub old_path: *mut c_char, // renamed from, or NULL
    pub group: c_int,
    pub status: c_char, // 'M', 'A', 'D', 'R', 'T', 'U', '!'
    pub added: c_int,   // lines added, -1 for a binary file
    pub removed: c_int, // lines removed, -1 for a binary file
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
    fn git_lib_open(root: *const c_char) -> *mut Repo;
    fn git_lib_patch_line(delta: *const c_void, hunk: *const c_void, line: *const c_void, data: *mut c_void) -> c_int;
    fn git_repository_free(repo: *mut Repo);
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
    fn g_cancellable_is_cancelled(cancellable: *mut c_void) -> Gboolean;
}

/// # Safety
/// `data` is NULL or a GitChange of this module
#[no_mangle]
pub unsafe extern "C" fn git_change_free(data: *mut c_void) {
    let c = data.cast::<GitChange>();
    if c.is_null() {
        return;
    }
    glib::g_free((*c).path.cast());
    glib::g_free((*c).old_path.cast());
    glib::g_free(c.cast());
}

#[no_mangle]
pub extern "C" fn git_change_group_title(group: c_int) -> *const c_char {
    match group {
        // TRANSLATORS: the groups of the Changes view of the Git tab
        GIT_CHANGE_STAGED => tr_static("Staged"),
        GIT_CHANGE_UNSTAGED => tr_static("Changes"),
        GIT_CHANGE_UNTRACKED => tr_static("Untracked"),
        _ => c"".as_ptr(),
    }
}

fn status_letter(status: c_int) -> c_char {
    (match status {
        DELTA_ADDED | DELTA_COPIED => b'A',
        DELTA_DELETED => b'D',
        DELTA_RENAMED => b'R',
        DELTA_TYPECHANGE => b'T',
        DELTA_UNTRACKED => b'U',
        DELTA_CONFLICTED => b'!',
        _ => b'M',
    }) as c_char
}

fn cancelled(cancellable: *mut c_void) -> bool {
    // SAFETY: NULL or a GCancellable
    unsafe { g_cancellable_is_cancelled(cancellable) != 0 }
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
unsafe fn change_of(diff: *mut Diff, i: usize, group: c_int) -> *mut GitChange {
    let d = &*git_diff_get_delta(diff, i);
    let path = delta_path(d);
    let path_bytes = glib::cstr(path).unwrap_or_default();
    let mut old_path = null_mut();
    if d.status == DELTA_RENAMED && glib::cstr(d.old_file.path) != glib::cstr(path) {
        old_path = glib::g_strdup(d.old_file.path);
    }
    let mut c = GitChange {
        path: glib::strdup(path_bytes),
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
    let out = glib::g_malloc0(std::mem::size_of::<GitChange>()).cast::<GitChange>();
    out.write(c);
    out
}

/// Add the deltas of diff that belong to group (untracked: only the
/// untracked files, else all but those) to out, up to max. false when
/// cancelled.
unsafe fn collect(out: *mut GPtrArray, diff: *mut Diff, group: c_int, max: c_uint, more: &mut bool, cancellable: *mut c_void) -> bool {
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
        if max > 0 && (*out).len >= max {
            *more = true;
            return true;
        }
        glib::g_ptr_array_add(out, change_of(diff, i, group).cast());
    }
    true
}

/// # Safety
/// `root` is NULL or a C string; `cancellable` NULL or a GCancellable;
/// `more` NULL or a gboolean
#[no_mangle]
pub unsafe extern "C" fn git_read_changes(root: *const c_char, max: c_uint, cancellable: *mut c_void, more: *mut Gboolean) -> *mut GPtrArray {
    let mut left_out = false;
    if !more.is_null() {
        *more = 0;
    }
    let repo = git_lib_open(root);
    if repo.is_null() {
        return null_mut();
    }
    let mut index: *mut Index = null_mut();
    if git_repository_index(&mut index, repo) != 0 {
        git_repository_free(repo);
        return null_mut();
    }
    let out = glib::g_ptr_array_new_with_free_func(Some(git_change_free));
    let staged = staged_diff(repo, index);
    let work = if cancelled(cancellable) { null_mut() } else { workdir_diff(repo, index, null()) };
    let ok = !cancelled(cancellable)
        && collect(out, staged, GIT_CHANGE_STAGED, max, &mut left_out, cancellable)
        && collect(out, work, GIT_CHANGE_UNSTAGED, max, &mut left_out, cancellable)
        && collect(out, work, GIT_CHANGE_UNTRACKED, max, &mut left_out, cancellable);
    git_diff_free(work);
    git_diff_free(staged);
    git_index_free(index);
    git_repository_free(repo);
    if !ok {
        glib::g_ptr_array_unref(out);
        return null_mut();
    }
    if !more.is_null() {
        *more = left_out as Gboolean;
    }
    out
}

/// # Safety
/// `root` is NULL or a C string; `cancellable` NULL or a GCancellable
#[no_mangle]
pub unsafe extern "C" fn git_count_changes(root: *const c_char, cancellable: *mut c_void) -> c_int {
    let repo = git_lib_open(root);
    if repo.is_null() {
        return -1;
    }
    let mut opts: StatusOptions = std::mem::zeroed();
    git_status_options_init(&mut opts, 1);
    opts.show = STATUS_SHOW_INDEX_AND_WORKDIR;
    opts.flags = STATUS_OPT_INCLUDE_UNTRACKED | STATUS_OPT_RECURSE_UNTRACKED_DIRS | STATUS_OPT_RENAMES_HEAD_TO_INDEX;
    let mut list: *mut StatusList = null_mut();
    let mut count: c_int = -1;
    if !cancelled(cancellable) && git_status_list_new(&mut list, repo, &opts) == 0 {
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
    git_repository_free(repo);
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
unsafe fn patch_of(diff: *mut Diff, path: *const c_char) -> *mut c_char {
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
    let text = glib::g_utf8_make_valid(s.str, s.len as isize);
    glib::g_string_free(out, 1);
    text
}

/// # Safety
/// `root` and `path` are NULL or C strings
#[no_mangle]
pub unsafe extern "C" fn git_change_patch(root: *const c_char, path: *const c_char, group: c_int) -> *mut c_char {
    if path.is_null() || *path == 0 {
        return null_mut();
    }
    let repo = git_lib_open(root);
    if repo.is_null() {
        return null_mut();
    }
    let mut index: *mut Index = null_mut();
    let mut text = null_mut();
    if git_repository_index(&mut index, repo) == 0 {
        // Staged: the whole index, for the renames (a path filter would keep
        // only the new name, an added file); the work tree: that file only
        let diff = if group == GIT_CHANGE_STAGED { staged_diff(repo, index) } else { workdir_diff(repo, index, path) };
        if !diff.is_null() {
            text = patch_of(diff, path);
        }
        git_diff_free(diff);
    }
    git_index_free(index);
    git_repository_free(repo);
    text
}
