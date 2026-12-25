//! A filter of a disk scan by git (git/git_filter.rs)
#![forbid(unsafe_code)]

use crate::core::disk_scan::DiskScan;
use crate::core::disk_scan::Verdict;
use crate::git::git_utils::{canonical, find_git_root, list_files_by_kind, path_prefix};
use gio::prelude::*;
use std::collections::HashSet;

/// What the explorer hides from Git
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FilterMode {
    None,
    Repo,
    Ignored,
}

/// The files of a work tree (FilterMode::Repo) or its ignored files
/// (FilterMode::Ignored), for a disk scan
pub struct GitFilter {
    mode: FilterMode,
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
    /// FilterMode::None, outside a work tree, or cancelled
    pub fn new(root: &[u8], mode: FilterMode, cancel: Option<&gio::Cancellable>) -> Option<GitFilter> {
        if mode == FilterMode::None {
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

    /// The verdict on an entry of the scan (Verdict): rel its
    /// path below the root, dir for a folder
    pub fn check(&self, rel: &[u8], dir: bool) -> Verdict {
        #[cfg(windows)]
        let norm: Vec<u8> = rel.iter().map(|&c| if c == b'\\' { b'/' } else { c }).collect();
        #[cfg(windows)]
        let rel = &norm[..];
        let listed = self.listed.contains(rel);
        let holder = dir && self.holders.contains(rel);
        let history = dir && self.top && rel == b".git";
        if self.mode == FilterMode::Repo {
            if !dir {
                return if listed { Verdict::Keep } else { Verdict::Skip };
            }
            if listed {
                return Verdict::All; // a nested repository, whole
            }
            return if holder { Verdict::Keep } else { Verdict::Skip };
        }
        // The ignored files
        if !dir {
            return if listed { Verdict::Skip } else { Verdict::Keep };
        }
        if listed || history {
            return Verdict::Skip;
        }
        if holder {
            Verdict::Keep
        } else {
            Verdict::All // nothing listed below: all ignored
        }
    }
}

/// Filter the scan by filter
pub fn git_filter_apply(filter: GitFilter, scan: &mut DiskScan) {
    scan.set_filter(Some(Box::new(move |rel, dir| filter.check(rel, dir))));
}
