//! Git on a remote machine, through commands run there
//! (src/git/git_remote.h)

use crate::git::git_state::{git_state_badges, git_state_free, git_state_new, git_state_set_branch, GitState};
use crate::glib::{self, cstr, cstring, strdup, Gboolean, GHashTable, GPtrArray};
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

type KindFunc = unsafe extern "C" fn(*const c_char, c_int, *mut c_void) -> Gboolean;

/// GitBranchInfo (git_utils.h)
#[repr(C)]
struct GitBranchInfo {
    name: *mut c_char,
    is_head: Gboolean,
    is_remote: Gboolean,
}

/// The head of a GError
#[repr(C)]
struct GErrorHead {
    domain: u32,
    code: c_int,
    message: *mut c_char,
}

extern "C" {
    fn git_parse_porcelain(git_root: *const c_char, data: *const c_char, len: usize, branch: *mut *mut c_char, has_upstream: *mut Gboolean, ahead: *mut c_uint, behind: *mut c_uint) -> *mut GHashTable;
    fn git_branch_info_free(info: *mut c_void);
    fn ssh_session_quote(arg: *const c_char) -> *mut c_char;
    fn vfs_exec(path: *const c_char, command: *const c_char, input: *mut c_void, cancel: *mut c_void, status: *mut c_int, out: *mut *mut c_void, error: *mut *mut c_void) -> Gboolean;
    fn g_bytes_get_data(bytes: *mut c_void, size: *mut usize) -> *const c_void;
    fn g_bytes_unref(bytes: *mut c_void);
    fn g_cancellable_is_cancelled(cancel: *mut c_void) -> Gboolean;
    fn g_build_filename(first: *const c_char, ...) -> *mut c_char;
}

/// The output of command run in dir and its exit status; None when it
/// could not run
unsafe fn exec(dir: *const c_char, command: *const c_char, cancel: *mut c_void, error: *mut *mut c_void) -> Option<(*mut c_void, c_int)> {
    let mut status = 0;
    let mut out: *mut c_void = null_mut();
    (vfs_exec(dir, command, null_mut(), cancel, &mut status, &mut out, error) != 0).then_some((out, status))
}

/// The bytes of a GBytes (None for no data)
unsafe fn data<'a>(b: *mut c_void) -> Option<&'a [u8]> {
    let mut len = 0;
    let d = g_bytes_get_data(b, &mut len) as *const u8;
    if d.is_null() {
        None
    } else if len == 0 {
        Some(&[])
    } else {
        Some(std::slice::from_raw_parts(d, len))
    }
}

unsafe fn slice<'a>(data: *const c_char, len: usize) -> &'a [u8] {
    if len == 0 {
        &[]
    } else {
        std::slice::from_raw_parts(data.cast(), len)
    }
}

/// dir less the folders of prefix ("a/b/": two), or NULL when it has fewer
unsafe fn strip_prefix(dir: *const c_char, prefix: &[u8]) -> *mut c_char {
    let mut root = glib::g_canonicalize_filename(dir, std::ptr::null());
    for _ in prefix.iter().filter(|&&c| c == b'/') {
        let up = glib::g_path_get_dirname(root);
        let top = cstr(up) == cstr(root);
        glib::g_free(root.cast());
        root = up;
        if top {
            glib::g_free(root.cast());
            return null_mut();
        }
    }
    root
}

/// # Safety
/// `dir` is a C string; `data` holds len bytes.
#[no_mangle]
pub unsafe extern "C" fn git_remote_parse(dir: *const c_char, data: *const c_char, len: usize) -> *mut GitState {
    let d = slice(data, len);
    let Some(nl) = d.iter().position(|&c| c == b'\n') else { return null_mut() };
    if nl + 1 >= len || d[nl + 1] != 0 {
        return null_mut();
    }
    let root = strip_prefix(dir, &d[..nl]);
    if root.is_null() {
        return null_mut();
    }
    let status = nl + 2;
    let mut branch: *mut c_char = null_mut();
    let mut upstream: Gboolean = 0;
    let (mut ahead, mut behind) = (0, 0);
    let badges = git_parse_porcelain(root, data.add(status), len - status, &mut branch, &mut upstream, &mut ahead, &mut behind);
    let state = git_state_new(badges, root, upstream, ahead, behind);
    git_state_set_branch(state, branch);
    glib::g_free(branch.cast());
    glib::g_free(root.cast());
    state
}

/// # Safety
/// `data` holds len bytes.
#[no_mangle]
pub unsafe extern "C" fn git_remote_parse_branches(data: *const c_char, len: usize) -> *mut GPtrArray {
    unsafe extern "C" fn info_free(p: *mut c_void) {
        git_branch_info_free(p);
    }
    let out = glib::g_ptr_array_new_with_free_func(Some(info_free));
    // g_strndup(): up to a NUL
    let text = glib::until_nul(slice(data, len));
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
        let b = glib::g_malloc0(std::mem::size_of::<GitBranchInfo>()) as *mut GitBranchInfo;
        *b = GitBranchInfo { name: strdup(name), is_head: (line.first() == Some(&b'*')) as Gboolean, is_remote: remote as Gboolean };
        glib::g_ptr_array_add(out, b.cast());
    }
    let a = &*out;
    if a.len > 0 {
        let items = std::slice::from_raw_parts_mut(a.pdata as *mut *const GitBranchInfo, a.len as usize);
        // Local ones first, then by name (stable, as g_ptr_array_sort())
        items.sort_by(|&x, &y| ((*x).is_remote != 0).cmp(&((*y).is_remote != 0)).then_with(|| cstr((*x).name).cmp(&cstr((*y).name))));
    }
    out
}

/// # Safety
/// `dir` is a C string; `cancel` NULL or a GCancellable.
#[no_mangle]
pub unsafe extern "C" fn git_remote_list_branches(dir: *const c_char, cancel: *mut c_void) -> *mut GPtrArray {
    let Some((out, status)) = exec(dir, BRANCHES_COMMAND.as_ptr(), cancel, null_mut()) else { return null_mut() };
    let mut branches = null_mut();
    if status == 0 {
        let d = data(out).unwrap_or_default();
        branches = git_remote_parse_branches(if d.is_empty() { c"".as_ptr() } else { d.as_ptr().cast() }, d.len());
    }
    g_bytes_unref(out);
    branches
}

/// # Safety
/// `dir` and `branch` are C strings; `error_msg` a location.
#[no_mangle]
pub unsafe extern "C" fn git_remote_checkout(dir: *const c_char, branch: *const c_char, error_msg: *mut *mut c_char) -> Gboolean {
    *error_msg = null_mut();
    let b = cstr(branch).unwrap_or_default();
    // "origin/x": the local x (git makes it track origin/x when it is new)
    let slash = b.iter().position(|&c| c == b'/');
    let local = match slash {
        Some(s) if s + 1 < b.len() => &b[s + 1..],
        _ => b,
    };
    let q_local = glib::take(ssh_session_quote(cstring(local).as_ptr())).unwrap_or_default();
    let q_branch = glib::take(ssh_session_quote(branch)).unwrap_or_default();
    let cmd = if slash.is_some() {
        [&b"git checkout "[..], &q_local, b" 2>&1 || git checkout --track ", &q_branch, b" 2>&1"].concat()
    } else {
        [&b"git checkout "[..], &q_local, b" 2>&1"].concat()
    };
    let mut error: *mut c_void = null_mut();
    let mut ok = 1;
    match exec(dir, cstring(&cmd).as_ptr(), null_mut(), &mut error) {
        None => {
            *error_msg = glib::g_strdup((*(error as *mut GErrorHead)).message);
            glib::g_error_free(error);
            ok = 0;
        }
        Some((out, status)) => {
            if status != 0 {
                let text = glib::make_valid(data(out).unwrap_or_default());
                let text = glib::strip(&text);
                // git's last word (error: ...)
                let last = text.iter().rposition(|&c| c == b'\n').map_or(text, |i| &text[i + 1..]);
                *error_msg = strdup(last);
                ok = 0;
            }
            if !out.is_null() {
                g_bytes_unref(out);
            }
        }
    }
    ok
}

/// The state of the repository dir is in; outside: dir is in none
unsafe fn scan_one(dir: *const c_char, cancel: *mut c_void, outside: &mut bool) -> *mut GitState {
    *outside = false;
    let Some((out, status)) = exec(dir, STATUS_COMMAND.as_ptr(), cancel, null_mut()) else { return null_mut() };
    let mut state = null_mut();
    if status == 0 {
        if let Some(d) = data(out) {
            state = git_remote_parse(dir, if d.is_empty() { c"".as_ptr() } else { d.as_ptr().cast() }, d.len());
        }
    }
    *outside = status == 3;
    g_bytes_unref(out);
    state
}

/// # Safety
/// `dir` is a C string; `cancel` NULL or a GCancellable.
#[no_mangle]
pub unsafe extern "C" fn git_remote_scan(dir: *const c_char, cancel: *mut c_void) -> *mut GitState {
    let mut outside = false;
    let state = scan_one(dir, cancel, &mut outside);
    if !state.is_null() || !outside {
        return state;
    }
    // In no repository: the badges of the repositories just below, as here
    let Some((out, _)) = exec(dir, CHILDREN_COMMAND.as_ptr(), cancel, null_mut()) else { return null_mut() };
    let d = data(out).unwrap_or_default();
    let children = git_remote_parse_children(dir, if d.is_empty() { c"".as_ptr() } else { d.as_ptr().cast() }, d.len(), CHILD_REPOS_MAX);
    g_bytes_unref(out);
    let mut all = glib::g_hash_table_new_full(glib::g_str_hash, glib::g_str_equal, Some(glib::g_free), Some(glib::g_free));
    for &child_dir in glib::ptr_array_items::<c_char>(children) {
        if g_cancellable_is_cancelled(cancel) != 0 {
            break;
        }
        let child = scan_one(child_dir, cancel, &mut outside);
        let badges = git_state_badges(child);
        if !badges.is_null() {
            let mut it = std::mem::MaybeUninit::<glib::GHashTableIter>::uninit();
            glib::g_hash_table_iter_init(it.as_mut_ptr(), badges);
            let (mut k, mut v) = (null_mut(), null_mut());
            while glib::g_hash_table_iter_next(it.as_mut_ptr(), &mut k, &mut v) != 0 {
                glib::g_hash_table_replace(all, glib::g_strdup(k.cast()).cast(), glib::g_strdup(v.cast()).cast());
            }
        }
        git_state_free(child);
    }
    glib::g_ptr_array_unref(children);
    if glib::g_hash_table_size(all) == 0 {
        glib::g_hash_table_destroy(all);
        all = null_mut();
    }
    // No repository of its own: no branch
    git_state_new(all, std::ptr::null(), 0, 0, 0)
}

/// # Safety
/// `dir` is a C string; `data` holds len bytes.
#[no_mangle]
pub unsafe extern "C" fn git_remote_parse_children(dir: *const c_char, data: *const c_char, len: usize, max: c_uint) -> *mut GPtrArray {
    let out = glib::g_ptr_array_new_with_free_func(Some(glib::g_free));
    let d = slice(data, len);
    let mut p = 0;
    let mut n = 0;
    while p < d.len() && n < max {
        let Some(nul) = d[p..].iter().position(|&c| c == 0).map(|i| p + i) else { break };
        let name = &d[p..nul];
        if !name.is_empty() && !name.contains(&b'/') {
            glib::g_ptr_array_add(out, g_build_filename(dir, data.add(p), std::ptr::null::<c_char>()).cast());
            n += 1;
        }
        p = nul + 1;
    }
    out
}

/// # Safety
/// `dir` is a C string; `cancel` NULL or a GCancellable.
#[no_mangle]
pub unsafe extern "C" fn git_remote_top(dir: *const c_char, cancel: *mut c_void) -> *mut c_char {
    let Some((out, status)) = exec(dir, c"git rev-parse --show-prefix 2>/dev/null".as_ptr(), cancel, null_mut()) else { return null_mut() };
    let mut top = null_mut();
    if status == 0 {
        if let Some(d) = data(out) {
            let line = d.iter().position(|&c| c == b'\n').map_or(d, |nl| &d[..nl]);
            top = strip_prefix(dir, line);
        }
    }
    g_bytes_unref(out);
    top
}

/// # Safety
/// `data` holds len bytes; `func` is called with `user_data`.
#[no_mangle]
pub unsafe extern "C" fn git_remote_parse_files(data: *const c_char, len: usize, func: KindFunc, user_data: *mut c_void) -> Gboolean {
    let d = slice(data, len);
    let mut seen: HashSet<&[u8]> = HashSet::new();
    let mut kind = FILE_TRACKED;
    let (mut go_on, mut split) = (true, false);
    let mut p = 0;
    while go_on && p < d.len() {
        let Some(nul) = d[p..].iter().position(|&c| c == 0).map(|i| p + i) else { break }; // cut short
        let rel = &d[p..nul];
        let rel_ptr = data.add(p);
        p = nul + 1;
        if rel == b"\x01" {
            kind = FILE_UNTRACKED;
            split = true;
        } else if !rel.is_empty() && seen.insert(rel) {
            go_on = func(rel_ptr, kind, user_data) != 0;
        }
    }
    (go_on && split) as Gboolean
}

/// # Safety
/// `top` is a C string; `func` is called with `user_data`; `cancel` NULL
/// or a GCancellable.
#[no_mangle]
pub unsafe extern "C" fn git_remote_list_files_by_kind(top: *const c_char, func: KindFunc, user_data: *mut c_void, cancel: *mut c_void) -> Gboolean {
    let Some((out, status)) = exec(top, FILES_COMMAND.as_ptr(), cancel, null_mut()) else { return 0 };
    let d = data(out).unwrap_or_default();
    let ok = status == 0 && git_remote_parse_files(if d.is_empty() { c"".as_ptr() } else { d.as_ptr().cast() }, d.len(), func, user_data) != 0;
    g_bytes_unref(out);
    ok as Gboolean
}

/// # Safety
/// `dir` is a C string; `cancel` NULL or a GCancellable.
#[no_mangle]
pub unsafe extern "C" fn git_remote_branch(dir: *const c_char, cancel: *mut c_void) -> *mut c_char {
    let Some((out, status)) = exec(dir, c"git rev-parse --abbrev-ref HEAD 2>/dev/null".as_ptr(), cancel, null_mut()) else { return null_mut() };
    let mut branch = null_mut();
    if status == 0 {
        if let Some(d) = data(out).filter(|d| !d.is_empty()) {
            let b = glib::strip(glib::until_nul(d));
            if !b.is_empty() {
                branch = strdup(b);
            }
        }
    }
    g_bytes_unref(out);
    branch
}
