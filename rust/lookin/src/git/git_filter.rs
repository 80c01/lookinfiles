//! A filter of a disk scan by git (git/git_filter.rs)

use crate::core::disk_scan::{disk_scan_set_filter, DiskScan};
use crate::git::git_utils::{canonical, find_git_root, list_files_by_kind, path_prefix};
use crate::glib::{cstr, Gboolean};
use gio::prelude::*;
use std::collections::HashSet;
use std::ffi::{c_char, c_int, c_void};

/// GitFilterMode
pub const GIT_FILTER_NONE: c_int = 0;
pub const GIT_FILTER_REPO: c_int = 1;
pub const GIT_FILTER_IGNORED: c_int = 2;

// GitFilterMode
const MODE_NONE: c_int = 0;
const MODE_REPO: c_int = 1;
// DiskFilterVerdict
const KEEP: c_int = 0;
const SKIP: c_int = 1;
const ALL: c_int = 2;

/// The files of a work tree (GIT_FILTER_REPO) or its ignored files
/// (GIT_FILTER_IGNORED), for a disk scan
pub struct GitFilter {
    mode: c_int,
    /// The root is the top of the work tree
    top: bool,
    /// The root below the top (git_path_prefix())
    prefix: Vec<u8>,
    /// Entries listed below the root, '/'-separated (a folder among them:
    /// a nested repository)
    listed: HashSet<Vec<u8>>,
    /// Folders holding a listed entry, at any depth
    holders: HashSet<Vec<u8>>,
}

impl GitFilter {
    fn add(&mut self, rel: &[u8]) {
        if !self.prefix.is_empty() && !rel.starts_with(&self.prefix) {
            return;
        }
        let mut r = &rel[self.prefix.len()..];
        while let [rest @ .., b'/'] = r {
            r = rest; // "repo/": a nested repository
        }
        if r.is_empty() {
            return;
        }
        // Its folders hold it (the ones above a folder already in are in)
        let mut dir = r;
        while let Some(slash) = dir.iter().rposition(|&c| c == b'/') {
            dir = &dir[..slash];
            if !self.holders.insert(dir.to_vec()) {
                break;
            }
        }
        self.listed.insert(r.to_vec());
    }

    /// The filter of the scan of root (a folder in a work tree); None for
    /// GIT_FILTER_NONE, outside a work tree, or cancelled
    pub fn new(root: &[u8], mode: c_int, cancel: Option<&gio::Cancellable>) -> Option<GitFilter> {
        if mode == MODE_NONE {
            return None;
        }
        let cancelled = || cancel.is_some_and(|c| c.is_cancelled());
        let canon = canonical(root);
        let top = find_git_root(&canon)?;
        let prefix = path_prefix(&top, &canon);
        let mut f = GitFilter { mode, top: canon == top, prefix, listed: HashSet::new(), holders: HashSet::new() };
        let listed = list_files_by_kind(&top, false, &mut |rel, _kind| {
            if cancelled() {
                return false;
            }
            f.add(rel);
            true
        });
        (listed && !cancelled()).then_some(f)
    }

    /// The verdict on an entry of the scan (DiskFilterVerdict): rel its
    /// path below the root, dir for a folder
    pub fn check(&self, rel: &[u8], dir: bool) -> c_int {
        #[cfg(windows)]
        let norm: Vec<u8> = rel.iter().map(|&c| if c == b'\\' { b'/' } else { c }).collect();
        #[cfg(windows)]
        let rel = &norm[..];
        let listed = self.listed.contains(rel);
        let holder = dir && self.holders.contains(rel);
        let history = dir && self.top && rel == b".git";
        if self.mode == MODE_REPO {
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
}

/// The filter function of disk_scan_set_filter()
unsafe extern "C" fn check(rel: *const c_char, dir: Gboolean, filter: *mut c_void) -> c_int {
    (*(filter as *const GitFilter)).check(cstr(rel).unwrap_or_default(), dir != 0)
}

/// Filter the scan by filter (the scan's API is still C-shaped)
///
/// # Safety
/// `scan` is a DiskScan; `filter` outlives its reading and does not move.
pub unsafe fn git_filter_apply(filter: &GitFilter, scan: *mut DiskScan) {
    disk_scan_set_filter(scan, Some(check), filter as *const GitFilter as *mut c_void);
}
