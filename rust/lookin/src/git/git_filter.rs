//! A filter of a disk scan by git (src/git/git_filter.h)

use crate::glib::{self, cstr, Gboolean};
use std::collections::HashSet;
use std::ffi::{c_char, c_int, c_void};
use std::ptr::null_mut;

// GitFilterMode
const MODE_NONE: c_int = 0;
const MODE_REPO: c_int = 1;
// DiskFilterVerdict
const KEEP: c_int = 0;
const SKIP: c_int = 1;
const ALL: c_int = 2;

type DiskScanFilter = unsafe extern "C" fn(*const c_char, Gboolean, *mut c_void) -> c_int;
type GitKindFunc = unsafe extern "C" fn(*const c_char, c_int, *mut c_void) -> Gboolean;

extern "C" {
    fn g_canonicalize_filename(filename: *const c_char, relative_to: *const c_char) -> *mut c_char;
    fn g_cancellable_is_cancelled(cancellable: *mut c_void) -> Gboolean;
    fn find_git_root(start_dir: *const c_char) -> *mut c_char;
    fn git_path_prefix(top: *const c_char, path: *const c_char) -> *mut c_char;
    fn git_list_files_by_kind(root: *const c_char, with_ignored: Gboolean, func: GitKindFunc, data: *mut c_void) -> Gboolean;
    fn disk_scan_set_filter(scan: *mut c_void, filter: DiskScanFilter, data: *mut c_void);
}

/// GitFilter (opaque to C)
pub struct GitFilter {
    mode: c_int,
    /// The root is the top of the work tree
    top: bool,
    /// The root below the top (git_path_prefix())
    prefix: Vec<u8>,
    cancel: *mut c_void,
    /// Entries listed below the root, '/'-separated (a folder among them:
    /// a nested repository)
    listed: HashSet<Vec<u8>>,
    /// Folders holding a listed entry, at any depth
    holders: HashSet<Vec<u8>>,
}

/// # Safety
/// `f` is NULL or from git_filter_new().
#[no_mangle]
pub unsafe extern "C" fn git_filter_free(f: *mut GitFilter) {
    if !f.is_null() {
        drop(Box::from_raw(f));
    }
}

unsafe extern "C" fn on_listed(rel: *const c_char, _kind: c_int, data: *mut c_void) -> Gboolean {
    let f = &mut *(data as *mut GitFilter);
    if g_cancellable_is_cancelled(f.cancel) != 0 {
        return 0;
    }
    let rel = cstr(rel).unwrap_or_default();
    if !f.prefix.is_empty() && !rel.starts_with(&f.prefix) {
        return 1;
    }
    let mut r = &rel[f.prefix.len()..];
    while let [rest @ .., b'/'] = r {
        r = rest; // "repo/": a nested repository
    }
    if r.is_empty() {
        return 1;
    }
    // Its folders hold it (the ones above a folder already in are in)
    let mut dir = r;
    while let Some(slash) = dir.iter().rposition(|&c| c == b'/') {
        dir = &dir[..slash];
        if !f.holders.insert(dir.to_vec()) {
            break;
        }
    }
    f.listed.insert(r.to_vec());
    1
}

/// # Safety
/// `root` is NULL or a C string; `cancel` NULL or a GCancellable.
#[no_mangle]
pub unsafe extern "C" fn git_filter_new(root: *const c_char, mode: c_int, cancel: *mut c_void) -> *mut GitFilter {
    if root.is_null() || mode == MODE_NONE {
        return null_mut();
    }
    let canon = g_canonicalize_filename(root, std::ptr::null());
    let top = find_git_root(canon);
    if top.is_null() {
        glib::g_free(canon.cast());
        return null_mut();
    }
    let prefix = glib::take(git_path_prefix(top, canon)).unwrap_or_default();
    let mut f = Box::new(GitFilter { mode, top: cstr(canon) == cstr(top), prefix, cancel, listed: HashSet::new(), holders: HashSet::new() });
    let ok = git_list_files_by_kind(top, 0, on_listed, (&mut *f as *mut GitFilter).cast()) != 0 && g_cancellable_is_cancelled(cancel) == 0;
    f.cancel = null_mut();
    glib::g_free(top.cast());
    glib::g_free(canon.cast());
    if ok {
        Box::into_raw(f)
    } else {
        null_mut()
    }
}

/// # Safety
/// `rel` is a C string; `filter` a GitFilter.
#[no_mangle]
pub unsafe extern "C" fn git_filter_check(rel: *const c_char, dir: Gboolean, filter: *mut c_void) -> c_int {
    let f = &*(filter as *const GitFilter);
    let rel = cstr(rel).unwrap_or_default();
    #[cfg(windows)]
    let norm: Vec<u8> = rel.iter().map(|&c| if c == b'\\' { b'/' } else { c }).collect();
    #[cfg(windows)]
    let rel = &norm[..];
    let dir = dir != 0;
    let listed = f.listed.contains(rel);
    let holder = dir && f.holders.contains(rel);
    let history = dir && f.top && rel == b".git";
    if f.mode == MODE_REPO {
        if !dir {
            return if listed { KEEP } else { SKIP };
        }
        if listed {
            return ALL; // a nested repository, whole
        }
        return if holder { KEEP } else { SKIP };
    }
    // The ignored files
    if !dir {
        return if listed { SKIP } else { KEEP };
    }
    if listed || history {
        return SKIP;
    }
    if holder {
        KEEP
    } else {
        ALL // nothing listed below: all ignored
    }
}

/// # Safety
/// `filter` is NULL or a GitFilter that outlives the reading; `scan` a
/// DiskScan.
#[no_mangle]
pub unsafe extern "C" fn git_filter_apply(filter: *mut GitFilter, scan: *mut c_void) {
    if !filter.is_null() {
        disk_scan_set_filter(scan, git_filter_check, filter.cast());
    }
}
