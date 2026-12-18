//! Git repository helpers: root and dir discovery, branch, work tree
//! status, history, file lists (see git/git_utils.rs). Everything but the
//! root and branch lookups goes through libgit2 (no git program); each call
//! opens its own repository, so worker threads may call them.

use crate::gettext::{ntr, tr};
use crate::glib::{self, cstr, strdup, GHashTable, GPtrArray, Gboolean};
use crate::theme::palette::palette_color;
use std::collections::HashSet;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};

#[path = "git_utils_show.rs"]
mod show;
pub use show::git_show_commit;
use crate::git::git_lib::git_lib_open;

type Repo = c_void;
type Reference = c_void;
type Object = c_void;
type StatusList = c_void;

#[repr(C)]
struct Oid {
    id: [u8; 20],
}

/// git_oid as git_repo_info declares it (any build)
#[repr(C, align(8))]
struct OidAny([u8; 64]);

#[repr(C)]
struct StrArray {
    strings: *mut *mut c_char,
    count: usize,
}

#[repr(C)]
struct GitError {
    message: *mut c_char,
    klass: c_int,
}

#[repr(C)]
struct StatusOptions {
    version: c_uint,
    show: c_int,
    flags: c_uint,
    pathspec: StrArray,
    baseline: *mut c_void,
    rename_threshold: u16,
}

#[repr(C)]
struct StatusEntry {
    status: c_uint,
    head_to_index: *mut c_void,
    index_to_workdir: *mut c_void,
}

#[repr(C)]
pub(crate) struct DiffFile {
    id: [u8; 20],
    path: *const c_char,
    size: u64,
    flags: u32,
    mode: u16,
    id_abbrev: u16,
}

#[repr(C)]
pub(crate) struct DiffDelta {
    status: c_int,
    flags: u32,
    similarity: u16,
    nfiles: u16,
    old_file: DiffFile,
    new_file: DiffFile,
}

#[repr(C)]
struct CheckoutOptions {
    version: c_uint,
    checkout_strategy: c_uint,
    disable_filters: c_int,
    dir_mode: c_uint,
    file_mode: c_uint,
    file_open_flags: c_int,
    notify_flags: c_uint,
    notify_cb: *mut c_void,
    notify_payload: *mut c_void,
    progress_cb: *mut c_void,
    progress_payload: *mut c_void,
    paths: StrArray,
    baseline: *mut c_void,
    baseline_index: *mut c_void,
    target_directory: *const c_char,
    ancestor_label: *const c_char,
    our_label: *const c_char,
    their_label: *const c_char,
    perfdata_cb: *mut c_void,
    perfdata_payload: *mut c_void,
}

/// git_index_entry, up to its path
#[repr(C)]
struct IndexEntry {
    times: [u32; 4],
    dev: u32,
    ino: u32,
    mode: u32,
    uid: u32,
    gid: u32,
    file_size: u32,
    id: [u8; 20],
    flags: u16,
    flags_extended: u16,
    path: *const c_char,
}
const _: () = assert!(std::mem::offset_of!(IndexEntry, path) == 64 && std::mem::size_of::<IndexEntry>() == 72);

// git_status_t
const STATUS_CURRENT: c_uint = 0;
const STATUS_INDEX_NEW: c_uint = 1;
const STATUS_INDEX_MODIFIED: c_uint = 2;
const STATUS_INDEX_DELETED: c_uint = 4;
const STATUS_INDEX_RENAMED: c_uint = 8;
const STATUS_INDEX_TYPECHANGE: c_uint = 16;
const STATUS_WT_NEW: c_uint = 128;
const STATUS_WT_MODIFIED: c_uint = 256;
const STATUS_WT_DELETED: c_uint = 512;
const STATUS_WT_TYPECHANGE: c_uint = 1024;
const STATUS_WT_RENAMED: c_uint = 2048;
const STATUS_WT_UNREADABLE: c_uint = 4096;
const STATUS_IGNORED: c_uint = 16384;
const STATUS_CONFLICTED: c_uint = 32768;
/// Changes of the work tree, as `git status -uall` lists them
const WT_CHANGES: c_uint = STATUS_WT_MODIFIED | STATUS_WT_DELETED | STATUS_WT_TYPECHANGE | STATUS_WT_RENAMED | STATUS_WT_UNREADABLE;
const INDEX_CHANGES: c_uint = STATUS_INDEX_NEW | STATUS_INDEX_MODIFIED | STATUS_INDEX_DELETED | STATUS_INDEX_RENAMED | STATUS_INDEX_TYPECHANGE;

const STATUS_SHOW_INDEX_AND_WORKDIR: c_int = 0;
const STATUS_SHOW_WORKDIR_ONLY: c_int = 2;
const STATUS_OPT_INCLUDE_UNTRACKED: c_uint = 1;
const STATUS_OPT_INCLUDE_IGNORED: c_uint = 2;
const STATUS_OPT_EXCLUDE_SUBMODULES: c_uint = 8;
const STATUS_OPT_RECURSE_UNTRACKED_DIRS: c_uint = 16;
const STATUS_OPT_RECURSE_IGNORED_DIRS: c_uint = 64;
const STATUS_OPT_RENAMES_HEAD_TO_INDEX: c_uint = 128;

const BRANCH_LOCAL: c_int = 1;
const BRANCH_REMOTE: c_int = 2;
const BRANCH_ALL: c_int = 3;
const OBJECT_COMMIT: c_int = 1;
const OBJECT_BLOB: c_int = 3;
const CHECKOUT_SAFE: c_uint = 0;

// PaletteRole
const PAL_GIT_MODIFIED: c_int = 40;
const PAL_GIT_ADDED: c_int = 41;
const PAL_GIT_DELETED: c_int = 42;
const PAL_GIT_CONFLICT: c_int = 43;
const PAL_GIT_RENAMED: c_int = 44;

// GitFileKind
const FILE_TRACKED: c_int = 0;
const FILE_UNTRACKED: c_int = 1;
const FILE_IGNORED: c_int = 2;

const G_FILE_TEST_IS_DIR: c_int = gtk4::glib::ffi::G_FILE_TEST_IS_DIR as c_int;
const G_FILE_TEST_EXISTS: c_int = gtk4::glib::ffi::G_FILE_TEST_EXISTS as c_int;

type GitKindFunc = unsafe extern "C" fn(*const c_char, c_int, *mut c_void) -> Gboolean;
type GitFileFunc = unsafe extern "C" fn(*const c_char, *mut c_void) -> Gboolean;

extern "C" {
    fn g_canonicalize_filename(filename: *const c_char, relative_to: *const c_char) -> *mut c_char;
    fn g_build_filename(first: *const c_char, ...) -> *mut c_char;
    fn g_file_test(filename: *const c_char, test: c_int) -> Gboolean;
    fn g_path_is_absolute(file_name: *const c_char) -> Gboolean;
    fn g_file_get_contents(filename: *const c_char, contents: *mut *mut c_char, length: *mut usize, error: *mut *mut c_void) -> Gboolean;
    fn g_dir_open(path: *const c_char, flags: c_uint, error: *mut *mut c_void) -> *mut c_void;
    fn g_dir_read_name(dir: *mut c_void) -> *const c_char;
    fn g_dir_close(dir: *mut c_void);
    fn g_ptr_array_sort(array: *mut GPtrArray, compare: unsafe extern "C" fn(*const c_void, *const c_void) -> c_int);
    // git/git_lib.rs
    fn git_error_last() -> *const GitError;
    fn git_repository_free(repo: *mut Repo);
    fn git_repository_index(out: *mut *mut c_void, repo: *mut Repo) -> c_int;
    fn git_repository_head(out: *mut *mut Reference, repo: *mut Repo) -> c_int;
    fn git_repository_head_detached(repo: *mut Repo) -> c_int;
    fn git_repository_set_head(repo: *mut Repo, refname: *const c_char) -> c_int;
    fn git_index_free(index: *mut c_void);
    fn git_index_entrycount(index: *const c_void) -> usize;
    fn git_index_get_byindex(index: *mut c_void, n: usize) -> *const IndexEntry;
    fn git_status_options_init(opts: *mut StatusOptions, version: c_uint) -> c_int;
    fn git_status_list_new(out: *mut *mut StatusList, repo: *mut Repo, opts: *const StatusOptions) -> c_int;
    fn git_status_list_entrycount(list: *mut StatusList) -> usize;
    fn git_status_byindex(list: *mut StatusList, idx: usize) -> *const StatusEntry;
    fn git_status_list_free(list: *mut StatusList);
    fn git_branch_iterator_new(out: *mut *mut c_void, repo: *mut Repo, flags: c_int) -> c_int;
    fn git_branch_next(out: *mut *mut Reference, out_type: *mut c_int, iter: *mut c_void) -> c_int;
    fn git_branch_iterator_free(iter: *mut c_void);
    fn git_branch_name(out: *mut *const c_char, r: *const Reference) -> c_int;
    fn git_branch_is_head(r: *const Reference) -> c_int;
    fn git_branch_lookup(out: *mut *mut Reference, repo: *mut Repo, name: *const c_char, branch_type: c_int) -> c_int;
    fn git_branch_create(out: *mut *mut Reference, repo: *mut Repo, name: *const c_char, target: *const Object, force: c_int) -> c_int;
    fn git_branch_set_upstream(branch: *mut Reference, upstream_name: *const c_char) -> c_int;
    fn git_branch_upstream(out: *mut *mut Reference, branch: *const Reference) -> c_int;
    fn git_reference_target(r: *const Reference) -> *const Oid;
    fn git_reference_resolve(out: *mut *mut Reference, r: *const Reference) -> c_int;
    fn git_reference_is_branch(r: *const Reference) -> c_int;
    fn git_reference_name(r: *const Reference) -> *const c_char;
    fn git_reference_peel(out: *mut *mut Object, r: *const Reference, kind: c_int) -> c_int;
    fn git_reference_free(r: *mut Reference);
    fn git_object_free(object: *mut c_void);
    fn git_oid_tostr(out: *mut c_char, n: usize, id: *const Oid) -> *mut c_char;
    fn git_checkout_options_init(opts: *mut CheckoutOptions, version: c_uint) -> c_int;
    fn git_checkout_tree(repo: *mut Repo, treeish: *const Object, opts: *const CheckoutOptions) -> c_int;
    fn git_graph_ahead_behind(ahead: *mut usize, behind: *mut usize, repo: *mut Repo, local: *const OidAny, upstream: *const OidAny) -> c_int;
    fn git_revparse_single(out: *mut *mut c_void, repo: *mut Repo, spec: *const c_char) -> c_int;
    fn git_tree_entry_bypath(out: *mut *mut c_void, root: *const c_void, path: *const c_char) -> c_int;
    fn git_tree_entry_type(entry: *const c_void) -> c_int;
    fn git_tree_entry_id(entry: *const c_void) -> *const c_void;
    fn git_tree_entry_free(entry: *mut c_void);
    fn git_blob_lookup(out: *mut *mut c_void, repo: *mut Repo, id: *const c_void) -> c_int;
    fn git_blob_rawcontent(blob: *const c_void) -> *const c_void;
    fn git_blob_rawsize(blob: *const c_void) -> u64;
    fn git_blob_free(blob: *mut c_void);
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

unsafe fn build2(a: *const c_char, b: *const c_char) -> *mut c_char {
    g_build_filename(a, b, null::<c_char>())
}

fn file_test(path: &[u8], test: c_int) -> bool {
    let c = glib::cstring(path);
    // SAFETY: a C string
    unsafe { g_file_test(c.as_ptr(), test) != 0 }
}

/// g_canonicalize_filename() of path (relative to the current directory)
pub(crate) fn canonical(path: &[u8]) -> Vec<u8> {
    let c = glib::cstring(path);
    // SAFETY: a C string; the result is a new string
    unsafe { glib::take(g_canonicalize_filename(c.as_ptr(), null())) }.unwrap_or_default()
}

fn dirname(path: &[u8]) -> Vec<u8> {
    glib::dirname(path)
}

fn build(a: &[u8], b: &[u8]) -> Vec<u8> {
    let (a, b) = (glib::cstring(a), glib::cstring(b));
    // SAFETY: C strings; the result is a new string
    unsafe { glib::take(build2(a.as_ptr(), b.as_ptr())) }.unwrap_or_default()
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

pub(crate) fn find_root(start_dir: &[u8]) -> Option<Vec<u8>> {
    if start_dir.is_empty() || has_dot_git_component(start_dir) {
        return None;
    }
    let mut curr = canonical(start_dir);
    while !curr.is_empty() {
        if file_test(&build(&curr, b".git"), G_FILE_TEST_EXISTS) {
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

fn out(v: Option<Vec<u8>>) -> *mut c_char {
    v.map_or(null_mut(), |v| strdup(&v))
}

/// # Safety
/// `start_dir` is NULL or a C string
pub unsafe extern "C" fn find_git_root(start_dir: *const c_char) -> *mut c_char {
    out(cstr(start_dir).and_then(find_root))
}

/// # Safety
/// `top` and `path` are C strings
pub unsafe extern "C" fn git_path_prefix(top: *const c_char, path: *const c_char) -> *mut c_char {
    strdup(&path_prefix(cstr(top).unwrap_or_default(), cstr(path).unwrap_or_default()))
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

/// # Safety
/// `path` is NULL or a C string
pub unsafe extern "C" fn git_relative_path(path: *const c_char) -> *mut c_char {
    if path.is_null() || g_path_is_absolute(path) == 0 {
        return null_mut();
    }
    let full = glib::take(g_canonicalize_filename(path, null())).unwrap_or_default();
    let start = if file_test(&full, G_FILE_TEST_IS_DIR) { full.clone() } else { dirname(&full) };
    let rel = find_root(&start).and_then(|root| if full == root { Some(b".".to_vec()) } else { path_below(&root, &full) });
    out(rel)
}

/// Explorer badge: the status letter in bold, in the role's colour
fn badge_markup(role: c_int, letter: &[u8]) -> Vec<u8> {
    // SAFETY: a static colour name
    let colour = unsafe { cstr(palette_color(role)) }.unwrap_or_default();
    [b"<span foreground=\"", colour, b"\" weight=\"bold\">", letter, b"</span>"].concat()
}

unsafe fn table_replace(table: *mut GHashTable, key: &[u8], value: &[u8]) {
    glib::g_hash_table_replace(table, strdup(key).cast(), strdup(value).cast());
}

unsafe fn table_lookup<'a>(table: *mut GHashTable, key: &[u8]) -> Option<&'a [u8]> {
    let k = glib::cstring(key);
    cstr(glib::g_hash_table_lookup(table, k.as_ptr().cast()).cast())
}

/// Record the badge of git_root/rel and roll it up to its parent folders
unsafe fn add_status(statuses: *mut GHashTable, git_root: &[u8], rel: &[u8], role: c_int, letter: &[u8], is_modified: bool, is_untracked: bool) {
    let root_len = git_root.len();
    let full_path = canonical(&build(git_root, rel));
    // Store file's status
    table_replace(statuses, &full_path, &badge_markup(role, letter));
    // Rollup to parent directories up to git_root
    let mut parent = dirname(&full_path);
    loop {
        let under_root = parent == git_root || (parent.len() > root_len && parent.starts_with(git_root) && (parent[root_len] == b'/' || parent[root_len] == b'\\'));
        if !under_root {
            break;
        }
        let existing = table_lookup(statuses, &parent);
        if is_modified {
            // Modification takes precedence over untracked
            if existing.is_none_or(|e| !e.windows(3).any(|w| w == b">M<")) {
                table_replace(statuses, &parent, &badge_markup(PAL_GIT_MODIFIED, b"M"));
            }
        } else if is_untracked && existing.is_none() {
            table_replace(statuses, &parent, &badge_markup(PAL_GIT_ADDED, b"U"));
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
unsafe fn scan_git_repo_into(statuses: *mut GHashTable, raw_root: &[u8]) {
    let git_root = canonical(raw_root);
    let c_root = glib::cstring(&git_root);
    let repo = git_lib_open(c_root.as_ptr());
    let mut list: *mut StatusList = null_mut();
    let mut opts: StatusOptions = std::mem::zeroed();
    git_status_options_init(&mut opts, 1);
    opts.show = STATUS_SHOW_INDEX_AND_WORKDIR;
    opts.flags = STATUS_OPT_INCLUDE_UNTRACKED | STATUS_OPT_RECURSE_UNTRACKED_DIRS | STATUS_OPT_RENAMES_HEAD_TO_INDEX;
    if repo.is_null() || git_status_list_new(&mut list, repo, &opts) != 0 {
        git_repository_free(repo);
        return;
    }
    for i in 0..git_status_list_entrycount(list) {
        let e = &*git_status_byindex(list, i);
        let st = e.status;
        if st == STATUS_CURRENT || st & STATUS_IGNORED != 0 {
            continue;
        }
        // The new name of a renamed file
        let delta = if !e.index_to_workdir.is_null() { e.index_to_workdir } else { e.head_to_index }.cast::<DiffDelta>();
        let rel = if delta.is_null() { None } else { cstr((*delta).new_file.path) };
        let Some(rel) = rel.filter(|r| !r.is_empty()) else { continue };
        let (mut role, mut letter, mut is_untracked) = (PAL_GIT_MODIFIED, &b"M"[..], false);
        if st & STATUS_CONFLICTED != 0 {
            (role, letter) = (PAL_GIT_CONFLICT, b"!");
        } else if st & STATUS_WT_NEW != 0 && st & INDEX_CHANGES == 0 {
            (role, letter, is_untracked) = (PAL_GIT_ADDED, b"U", true);
        } else if st & STATUS_INDEX_NEW != 0 && st & WT_CHANGES == 0 {
            (role, letter) = (PAL_GIT_ADDED, b"A"); // added to the index, unchanged since
        } else if st & (STATUS_INDEX_DELETED | STATUS_WT_DELETED) != 0 {
            (role, letter) = (PAL_GIT_DELETED, b"D");
        } else if st & (STATUS_INDEX_RENAMED | STATUS_WT_RENAMED) != 0 {
            (role, letter) = (PAL_GIT_RENAMED, b"R");
        }
        add_status(statuses, &git_root, rel, role, letter, !is_untracked, is_untracked);
    }
    git_status_list_free(list);
    git_repository_free(repo);
}

/// The branch line of `git status --branch`: "## main...origin/main [ahead 1,
/// behind 2]", "## No commits yet on main", "## HEAD (no branch)"
fn parse_branch_line(line: &[u8]) -> (Vec<u8>, bool, c_uint, c_uint) {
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
    let number = |word: &[u8]| -> c_uint {
        counts.and_then(|c| find(c, word).map(|i| glib::ascii_strtoull(&c[i + word.len()..], 10).0 as c_uint)).unwrap_or(0)
    };
    (branch, dots.is_some(), number(b"ahead "), number(b"behind "))
}

/// # Safety
/// `git_root` is a C string; `data` holds len bytes; the outputs are writable
pub unsafe extern "C" fn git_parse_porcelain(
    git_root: *const c_char,
    data: *const c_char,
    len: usize,
    branch: *mut *mut c_char,
    has_upstream: *mut Gboolean,
    ahead: *mut c_uint,
    behind: *mut c_uint,
) -> *mut GHashTable {
    *branch = null_mut();
    *has_upstream = 0;
    *ahead = 0;
    *behind = 0;
    let statuses = glib::g_hash_table_new_full(glib::g_str_hash, glib::g_str_equal, Some(glib::g_free), Some(glib::g_free));
    let root = glib::take(g_canonicalize_filename(git_root, null())).unwrap_or_default();
    let data: &[u8] = if len == 0 { &[] } else { std::slice::from_raw_parts(data.cast(), len) };
    let mut p = 0;
    while p < data.len() {
        let Some(nul) = data[p..].iter().position(|&c| c == 0).map(|i| p + i) else { break }; // cut short
        let entry = &data[p..nul];
        p = nul + 1;
        if entry.starts_with(b"## ") {
            glib::g_free((*branch).cast());
            let (name, upstream, a, b) = parse_branch_line(entry);
            *branch = strdup(&name);
            *has_upstream = upstream as Gboolean;
            *ahead = a;
            *behind = b;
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
            add_status(statuses, &root, plain, role, letter, !untracked, untracked);
        }
    }
    if glib::g_hash_table_size(statuses) == 0 {
        glib::g_hash_table_destroy(statuses);
        return null_mut();
    }
    statuses
}

/// # Safety
/// `dir` is NULL or a C string
pub unsafe extern "C" fn scan_git_statuses(dir: *const c_char) -> *mut GHashTable {
    let Some(d) = cstr(dir).filter(|d| !d.is_empty()) else { return null_mut() };
    let statuses = glib::g_hash_table_new_full(glib::g_str_hash, glib::g_str_equal, Some(glib::g_free), Some(glib::g_free));
    if let Some(root) = find_root(d) {
        scan_git_repo_into(statuses, &root);
    } else if g_file_test(dir, G_FILE_TEST_IS_DIR) != 0 {
        // dir is in no repository: the repositories just below it
        let gdir = g_dir_open(dir, 0, null_mut());
        if !gdir.is_null() {
            loop {
                let name = g_dir_read_name(gdir);
                if name.is_null() {
                    break;
                }
                let sub = glib::take(build2(dir, name)).unwrap_or_default();
                if file_test(&build(&sub, b".git"), G_FILE_TEST_EXISTS) {
                    scan_git_repo_into(statuses, &sub);
                }
            }
            g_dir_close(gdir);
        }
    }
    if glib::g_hash_table_size(statuses) == 0 {
        glib::g_hash_table_destroy(statuses);
        return null_mut();
    }
    statuses
}

/// The contents of a file, up to its first NUL (as C reads them)
fn contents(path: &[u8]) -> Option<Vec<u8>> {
    let c = glib::cstring(path);
    let mut text: *mut c_char = null_mut();
    // SAFETY: a C string and an output; the contents are a new string
    unsafe {
        if g_file_get_contents(c.as_ptr(), &mut text, null_mut(), null_mut()) == 0 {
            return None;
        }
        glib::take(text)
    }
    .map(|t| glib::until_nul(&t).to_vec())
}

/// g_strstrip()
fn strip(s: &[u8]) -> &[u8] {
    glib::strip(s)
}

fn resolve_dir(git_root: &[u8]) -> Option<Vec<u8>> {
    let dot_git = build(git_root, b".git");
    if file_test(&dot_git, G_FILE_TEST_IS_DIR) {
        return Some(dot_git);
    }
    let text = contents(&dot_git)?;
    let p = strip(text.strip_prefix(b"gitdir:")?);
    let c = glib::cstring(p);
    // SAFETY: a C string
    if unsafe { g_path_is_absolute(c.as_ptr()) } != 0 {
        Some(p.to_vec())
    } else {
        Some(build(git_root, p))
    }
}

/// # Safety
/// `git_root` is NULL or a C string
pub unsafe extern "C" fn git_resolve_dir(git_root: *const c_char) -> *mut c_char {
    out(cstr(git_root).and_then(resolve_dir))
}

/// # Safety
/// `dir` is NULL or a C string
pub unsafe extern "C" fn git_read_branch(dir: *const c_char) -> *mut c_char {
    let Some(git_dir) = cstr(dir).and_then(find_root).and_then(|root| resolve_dir(&root)) else { return null_mut() };
    let Some(head) = contents(&build(&git_dir, b"HEAD")) else { return null_mut() };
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
    out(branch.map(<[u8]>::to_vec))
}

/// GitBranchInfo
#[repr(C)]
pub struct GitBranchInfo {
    pub name: *mut c_char,
    pub is_head: Gboolean,
    pub is_remote: Gboolean,
}

/// # Safety
/// `data` is NULL or a GitBranchInfo of this module
pub unsafe extern "C" fn git_branch_info_free(data: *mut c_void) {
    let info = data.cast::<GitBranchInfo>();
    if info.is_null() {
        return;
    }
    glib::g_free((*info).name.cast());
    glib::g_free(info.cast());
}

unsafe extern "C" fn compare_branches(a: *const c_void, b: *const c_void) -> c_int {
    let ba = &**a.cast::<*const GitBranchInfo>();
    let bb = &**b.cast::<*const GitBranchInfo>();
    if ba.is_head != bb.is_head {
        return if ba.is_head != 0 { -1 } else { 1 };
    }
    if ba.is_remote != bb.is_remote {
        return if ba.is_remote != 0 { 1 } else { -1 };
    }
    glib::ascii_casecmp(cstr(ba.name).unwrap_or_default(), cstr(bb.name).unwrap_or_default()) as c_int
}

unsafe fn branch_info(name: &[u8], is_head: bool, is_remote: bool) -> *mut c_void {
    let info = glib::g_malloc0(std::mem::size_of::<GitBranchInfo>()).cast::<GitBranchInfo>();
    (*info).name = strdup(name);
    (*info).is_head = is_head as Gboolean;
    (*info).is_remote = is_remote as Gboolean;
    info.cast()
}

unsafe fn open_repo_of(dir: &[u8]) -> *mut Repo {
    match find_root(dir) {
        Some(root) => {
            let c = glib::cstring(&root);
            git_lib_open(c.as_ptr())
        }
        None => null_mut(),
    }
}

/// # Safety
/// `dir` is NULL or a C string
pub unsafe extern "C" fn git_list_branches(dir: *const c_char) -> *mut GPtrArray {
    let Some(d) = cstr(dir).filter(|d| !d.is_empty()) else { return null_mut() };
    let repo = open_repo_of(d);
    if repo.is_null() {
        return null_mut();
    }
    let branches = glib::g_ptr_array_new_with_free_func(Some(git_branch_info_free));
    let mut iter: *mut c_void = null_mut();
    if git_branch_iterator_new(&mut iter, repo, BRANCH_ALL) == 0 {
        let mut r: *mut Reference = null_mut();
        let mut kind: c_int = 0;
        while git_branch_next(&mut r, &mut kind, iter) == 0 {
            let mut name: *const c_char = null();
            if git_branch_name(&mut name, r) == 0 {
                if let Some(n) = cstr(name) {
                    if kind != BRANCH_REMOTE || !n.ends_with(b"/HEAD") {
                        glib::g_ptr_array_add(branches, branch_info(n, git_branch_is_head(r) == 1, kind == BRANCH_REMOTE));
                    }
                }
            }
            git_reference_free(r);
        }
        git_branch_iterator_free(iter);
    }
    if git_repository_head_detached(repo) == 1 {
        let mut head: *mut Reference = null_mut();
        if git_repository_head(&mut head, repo) == 0 {
            let oid = git_reference_target(head);
            let mut short = [0 as c_char; 8];
            if !oid.is_null() {
                git_oid_tostr(short.as_mut_ptr(), short.len(), oid);
            }
            let sha = CStr::from_ptr(short.as_ptr()).to_bytes();
            glib::g_ptr_array_add(branches, branch_info(&[b"(HEAD detached at ", sha, b")"].concat(), true, false));
            git_reference_free(head);
        }
    }
    git_repository_free(repo);
    g_ptr_array_sort(branches, compare_branches);
    branches
}

/// The message of libgit2's last error, or fallback
unsafe fn last_error(fallback: &[u8]) -> Vec<u8> {
    let e = git_error_last();
    match e.as_ref().and_then(|e| cstr(e.message)) {
        Some(m) => m.to_vec(),
        None => fallback.to_vec(),
    }
}

/// # Safety
/// `dir` and `branch_name` are NULL or C strings; `error_msg` NULL or writable
pub unsafe extern "C" fn git_checkout_branch(dir: *const c_char, branch_name: *const c_char, error_msg: *mut *mut c_char) -> Gboolean {
    let fail = move |msg: Vec<u8>| {
        if !error_msg.is_null() {
            *error_msg = strdup(&msg);
        }
        0
    };
    if !error_msg.is_null() {
        *error_msg = null_mut();
    }
    let (Some(d), Some(name)) = (cstr(dir), cstr(branch_name).filter(|n| !n.is_empty())) else { return fail(b"Invalid argument".to_vec()) };
    let Some(root) = find_root(d) else { return fail(b"Not in a Git repository".to_vec()) };
    let c_root = glib::cstring(&root);
    let repo = git_lib_open(c_root.as_ptr());
    if repo.is_null() {
        return fail(b"Failed to open repository".to_vec());
    }

    let mut branch_ref: *mut Reference = null_mut();
    if git_branch_lookup(&mut branch_ref, repo, branch_name, BRANCH_LOCAL) != 0 {
        let mut remote_ref: *mut Reference = null_mut();
        if git_branch_lookup(&mut remote_ref, repo, branch_name, BRANCH_REMOTE) == 0 {
            let local = match name.iter().position(|&c| c == b'/') {
                Some(i) => &name[i + 1..],
                None => name,
            };
            let c_local = glib::cstring(local);
            if git_branch_lookup(&mut branch_ref, repo, c_local.as_ptr(), BRANCH_LOCAL) != 0 {
                let mut commit: *mut Object = null_mut();
                if git_reference_peel(&mut commit, remote_ref, OBJECT_COMMIT) == 0 {
                    git_branch_create(&mut branch_ref, repo, c_local.as_ptr(), commit, 0);
                    if !branch_ref.is_null() {
                        git_branch_set_upstream(branch_ref, branch_name);
                    }
                    git_object_free(commit);
                }
            }
            git_reference_free(remote_ref);
        }
    }
    if branch_ref.is_null() {
        let msg = last_error(b"Branch not found");
        git_repository_free(repo);
        return fail(msg);
    }

    let mut treeish: *mut Object = null_mut();
    if git_reference_peel(&mut treeish, branch_ref, OBJECT_COMMIT) != 0 {
        let msg = last_error(b"Failed to resolve commit");
        git_reference_free(branch_ref);
        git_repository_free(repo);
        return fail(msg);
    }
    let mut opts: CheckoutOptions = std::mem::zeroed();
    git_checkout_options_init(&mut opts, 1);
    opts.checkout_strategy = CHECKOUT_SAFE;
    let err = git_checkout_tree(repo, treeish, &opts);
    git_object_free(treeish);
    if err != 0 {
        let msg = last_error(b"Conflict prevents checkout");
        git_reference_free(branch_ref);
        git_repository_free(repo);
        return fail(msg);
    }
    let err = git_repository_set_head(repo, git_reference_name(branch_ref));
    git_reference_free(branch_ref);
    git_repository_free(repo);
    if err != 0 {
        return fail(last_error(b"Failed to set HEAD"));
    }
    1
}

/// # Safety
/// `dir` is NULL or a C string; `ahead` and `behind` NULL or writable
pub unsafe extern "C" fn git_read_ahead_behind(dir: *const c_char, ahead: *mut c_uint, behind: *mut c_uint) -> Gboolean {
    if !ahead.is_null() {
        *ahead = 0;
    }
    if !behind.is_null() {
        *behind = 0;
    }
    let Some(d) = cstr(dir).filter(|d| !d.is_empty()) else { return 0 };
    let repo = open_repo_of(d);
    if repo.is_null() {
        return 0;
    }
    let mut head: *mut Reference = null_mut();
    if git_repository_head(&mut head, repo) != 0 {
        git_repository_free(repo);
        return 0;
    }
    let mut upstream: *mut Reference = null_mut();
    if git_reference_is_branch(head) == 0 || git_branch_upstream(&mut upstream, head) != 0 {
        git_reference_free(head);
        git_repository_free(repo);
        return 0;
    }
    let target = |r: *mut Reference, resolved: &mut *mut Reference| {
        let mut oid = git_reference_target(r);
        if oid.is_null() && git_reference_resolve(resolved, r) == 0 {
            oid = git_reference_target(*resolved);
        }
        oid
    };
    let (mut resolved_head, mut resolved_upstream) = (null_mut(), null_mut());
    let local_oid = target(head, &mut resolved_head);
    let upstream_oid = target(upstream, &mut resolved_upstream);
    let mut ok = 0;
    if !local_oid.is_null() && !upstream_oid.is_null() {
        let (mut a, mut b) = (0usize, 0usize);
        if git_graph_ahead_behind(&mut a, &mut b, repo, local_oid.cast(), upstream_oid.cast()) == 0 {
            if !ahead.is_null() {
                *ahead = a as c_uint;
            }
            if !behind.is_null() {
                *behind = b as c_uint;
            }
            ok = 1;
        }
    }
    for r in [resolved_upstream, resolved_head, upstream, head] {
        if !r.is_null() {
            git_reference_free(r);
        }
    }
    git_repository_free(repo);
    ok
}

/// # Safety
/// `path` is NULL or a C string; `len` writable
pub unsafe extern "C" fn git_read_head_blob(path: *const c_char, len: *mut usize) -> *mut c_char {
    *len = 0;
    if path.is_null() {
        return null_mut();
    }
    let full = glib::take(g_canonicalize_filename(path, null())).unwrap_or_default();
    let Some(root) = find_root(&dirname(&full)) else { return null_mut() };
    let Some(rel) = path_below(&root, &full) else { return null_mut() };
    let c_root = glib::cstring(&root);
    let repo = git_lib_open(c_root.as_ptr());
    if repo.is_null() {
        return null_mut();
    }
    let c_rel = glib::cstring(&rel);
    let mut result = null_mut();
    let (mut tree, mut entry, mut blob) = (null_mut(), null_mut(), null_mut());
    if git_revparse_single(&mut tree, repo, c"HEAD^{tree}".as_ptr()) == 0
        && git_tree_entry_bypath(&mut entry, tree, c_rel.as_ptr()) == 0
        && git_tree_entry_type(entry) == OBJECT_BLOB
        && git_blob_lookup(&mut blob, repo, git_tree_entry_id(entry)) == 0
    {
        let size = git_blob_rawsize(blob) as usize;
        let raw = if size == 0 { &[][..] } else { std::slice::from_raw_parts(git_blob_rawcontent(blob).cast::<u8>(), size) };
        let text = glib::until_nul(raw);
        *len = text.len();
        result = strdup(text);
    }
    git_blob_free(blob);
    git_tree_entry_free(entry);
    git_object_free(tree);
    git_repository_free(repo);
    result
}

/// GitCommitInfo
#[repr(C)]
pub struct GitCommitInfo {
    pub hash: *mut c_char,
    pub short_hash: *mut c_char,
    pub subject: *mut c_char,
    pub message: *mut c_char,
    pub author: *mut c_char,
    pub date: *mut c_char,
    pub time: i64,
    pub parents: *mut *mut c_char,
}

/// # Safety
/// `data` is NULL or a GitCommitInfo
pub unsafe extern "C" fn git_commit_info_free(data: *mut c_void) {
    let c = data.cast::<GitCommitInfo>();
    let Some(info) = c.as_ref() else { return };
    for s in [info.hash, info.short_hash, info.subject, info.message, info.author, info.date] {
        glib::g_free(s.cast());
    }
    glib::g_strfreev_notify(info.parents.cast());
    glib::g_free(c.cast());
}

/// printf of a translated "%d ..." format
fn printf_d(format: &CStr, v: c_int) -> *mut c_char {
    // SAFETY: a format taking one int
    unsafe { glib::g_strdup_printf(format.as_ptr(), v) }
}

/// "3 days ago"
fn units_ago(n: i64, unit: usize) -> *mut c_char {
    let k = n as std::ffi::c_ulong as u64;
    let format = match unit {
        0 => ntr("%d second ago", "%d seconds ago", k),
        1 => ntr("%d minute ago", "%d minutes ago", k),
        2 => ntr("%d hour ago", "%d hours ago", k),
        3 => ntr("%d day ago", "%d days ago", k),
        4 => ntr("%d week ago", "%d weeks ago", k),
        5 => ntr("%d month ago", "%d months ago", k),
        _ => ntr("%d year ago", "%d years ago", k),
    };
    printf_d(&format, n as c_int)
}

/// Same steps and rounding as git (show_date_relative() in date.c)
pub extern "C" fn git_relative_date(seconds: i64) -> *mut c_char {
    const SECOND: usize = 0;
    const MINUTE: usize = 1;
    const HOUR: usize = 2;
    const DAY: usize = 3;
    const WEEK: usize = 4;
    const MONTH: usize = 5;
    const YEAR: usize = 6;
    if seconds < 0 {
        return strdup(tr("in the future").as_bytes());
    }
    let mut diff = seconds;
    if diff < 90 {
        return units_ago(diff, SECOND);
    }
    diff = (diff + 30) / 60; // minutes
    if diff < 90 {
        return units_ago(diff, MINUTE);
    }
    diff = (diff + 30) / 60; // hours
    if diff < 36 {
        return units_ago(diff, HOUR);
    }
    diff = (diff + 12) / 24; // days
    if diff < 14 {
        return units_ago(diff, DAY);
    }
    if diff < 70 {
        return units_ago((diff + 3) / 7, WEEK);
    }
    if diff < 365 {
        return units_ago((diff + 15) / 30, MONTH);
    }
    if diff < 1825 {
        let total_months = (diff * 12 * 2 + 365) / (365 * 2);
        let (years, months) = (total_months / 12, total_months % 12);
        if months == 0 {
            return units_ago(years, YEAR);
        }
        // SAFETY: new strings, freed here
        unsafe {
            let y = glib::take(printf_d(&ntr("%d year", "%d years", years as std::ffi::c_ulong as u64), years as c_int)).unwrap_or_default();
            let m = glib::take(printf_d(&ntr("%d month", "%d months", months as std::ffi::c_ulong as u64), months as c_int)).unwrap_or_default();
            let (y, m) = (glib::cstring(&y), glib::cstring(&m));
            // TRANSLATORS: "1 year, 2 months ago"
            return glib::g_strdup_printf(tr("%1$s, %2$s ago").as_ptr(), y.as_ptr(), m.as_ptr());
        }
    }
    units_ago((diff + 183) / 365, YEAR)
}

/// # Safety
/// `root` is a C string; `func` is called with `data`
pub unsafe extern "C" fn git_list_files_by_kind(root: *const c_char, with_ignored: Gboolean, func: GitKindFunc, data: *mut c_void) -> Gboolean {
    let mut each = |rel: &[u8], kind: c_int| {
        let rel = glib::cstring(rel);
        func(rel.as_ptr(), kind, data) != 0
    };
    list_files_by_kind(cstr(root).unwrap_or_default(), with_ignored != 0, &mut each) as Gboolean
}

/// Call func on each file of the work tree of root, '/'-separated relative
/// paths with their kind (FILE_TRACKED, FILE_UNTRACKED, FILE_IGNORED with
/// with_ignored) until it returns false; false when root is no repository
pub fn list_files_by_kind(root: &[u8], with_ignored: bool, func: &mut dyn FnMut(&[u8], c_int) -> bool) -> bool {
    let root = glib::cstring(root);
    // SAFETY: libgit2 calls on a repository and lists opened and freed
    // here; the entries are read before their list is freed
    unsafe { list_files_by_kind_git(root.as_ptr(), with_ignored, func) }
}

unsafe fn list_files_by_kind_git(root: *const c_char, with_ignored: bool, func: &mut dyn FnMut(&[u8], c_int) -> bool) -> bool {
    let repo = git_lib_open(root);
    if repo.is_null() {
        return false;
    }
    let mut index: *mut c_void = null_mut();
    if git_repository_index(&mut index, repo) != 0 {
        git_repository_free(repo);
        return false;
    }
    // A file in conflict has an index entry per side: listed once
    let mut seen: HashSet<Vec<u8>> = HashSet::new();
    let mut go_on = true;
    let count = git_index_entrycount(index);
    let mut i = 0;
    while go_on && i < count {
        let e = git_index_get_byindex(index, i);
        if let Some(e) = e.as_ref() {
            let path = cstr(e.path).unwrap_or_default();
            if seen.insert(path.to_vec()) {
                go_on = func(path, FILE_TRACKED);
            }
        }
        i += 1;
    }
    git_index_free(index);

    let mut list: *mut StatusList = null_mut();
    let mut opts: StatusOptions = std::mem::zeroed();
    git_status_options_init(&mut opts, 1);
    opts.show = STATUS_SHOW_WORKDIR_ONLY;
    opts.flags = STATUS_OPT_INCLUDE_UNTRACKED | STATUS_OPT_RECURSE_UNTRACKED_DIRS | STATUS_OPT_EXCLUDE_SUBMODULES;
    if with_ignored {
        opts.flags |= STATUS_OPT_INCLUDE_IGNORED | STATUS_OPT_RECURSE_IGNORED_DIRS;
    }
    if go_on && git_status_list_new(&mut list, repo, &opts) == 0 {
        let count = git_status_list_entrycount(list);
        let mut i = 0;
        while go_on && i < count {
            let e = &*git_status_byindex(list, i);
            i += 1;
            if e.status & (STATUS_WT_NEW | STATUS_IGNORED) == 0 || e.index_to_workdir.is_null() {
                continue;
            }
            let rel = (*e.index_to_workdir.cast::<DiffDelta>()).new_file.path;
            if let Some(r) = cstr(rel) {
                if seen.insert(r.to_vec()) {
                    go_on = func(r, if e.status & STATUS_IGNORED != 0 { FILE_IGNORED } else { FILE_UNTRACKED });
                }
            }
        }
        git_status_list_free(list);
    }
    git_repository_free(repo);
    true
}

struct AnyKind {
    func: GitFileFunc,
    data: *mut c_void,
}

unsafe extern "C" fn any_kind(rel: *const c_char, _kind: c_int, data: *mut c_void) -> Gboolean {
    let a = &*data.cast::<AnyKind>();
    (a.func)(rel, a.data)
}

/// # Safety
/// `root` is a C string; `func` is called with `data`
pub unsafe extern "C" fn git_list_files(root: *const c_char, with_ignored: Gboolean, func: GitFileFunc, data: *mut c_void) -> Gboolean {
    let mut a = AnyKind { func, data };
    git_list_files_by_kind(root, with_ignored, any_kind, (&mut a as *mut AnyKind).cast())
}
