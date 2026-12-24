//! Git state of the explorer's folder (git/git_state.rs)
#![forbid(unsafe_code)]

use crate::core::app_slots::Ext;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// The result of a git scan
#[derive(Default)]
pub struct GitState {
    statuses: HashMap<Vec<u8>, Vec<u8>>, // full path -> badge markup
    root: Option<Vec<u8>>,
    has_upstream: bool,
    ahead: u32,
    behind: u32,
    branch: Option<Vec<u8>>, // when read with the state (a remote machine's)
}

/// A new state of statuses (full path -> badge markup; empty: none) for
/// the work tree at root (None: none), with the branch read with it (None:
/// not read)
pub fn git_state_make(statuses: HashMap<Vec<u8>, Vec<u8>>, root: Option<&[u8]>, has_upstream: bool, ahead: u32,
                      behind: u32, branch: Option<&[u8]>)
                      -> GitState {
    GitState {
        statuses,
        root: root.map(<[u8]>::to_vec),
        has_upstream,
        ahead: if has_upstream { ahead } else { 0 },
        behind: if has_upstream { behind } else { 0 },
        branch: branch.map(<[u8]>::to_vec),
    }
}

impl GitState {
    /// The branch read with the state (None: not read)
    pub fn branch(&self) -> Option<&[u8]> {
        self.branch.as_deref()
    }

    /// The root of the work tree
    pub fn root(&self) -> Option<&[u8]> {
        self.root.as_deref()
    }

    /// path is the root of the work tree or below it
    pub fn covers(&self, path: &[u8]) -> bool {
        let root = self.root().unwrap_or_default();
        !root.is_empty() && path.strip_prefix(root).is_some_and(|r| r.is_empty() || r[0] == b'/')
    }

    /// The statuses: full path -> badge markup
    pub fn statuses(&self) -> &HashMap<Vec<u8>, Vec<u8>> {
        &self.statuses
    }

    /// The statuses, the state given up
    pub fn into_statuses(self) -> HashMap<Vec<u8>, Vec<u8>> {
        self.statuses
    }

    /// The badge markup of path
    pub fn badge(&self, path: &[u8]) -> Option<&[u8]> {
        self.statuses.get(path).map(Vec::as_slice)
    }

    pub fn has_changes(&self) -> bool {
        !self.statuses.is_empty()
    }

    pub fn has_upstream(&self) -> bool {
        self.has_upstream
    }

    /// Commits ahead of the upstream (0 without one)
    pub fn ahead(&self) -> u32 {
        self.ahead
    }

    /// Commits behind the upstream (0 without one)
    pub fn behind(&self) -> u32 {
        self.behind
    }
}

/// a and b have the same badges (no state: none)
pub fn git_state_same_badges(a: Option<&GitState>, b: Option<&GitState>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => a.statuses == b.statuses,
        (Some(s), None) | (None, Some(s)) => s.statuses.is_empty(),
        (None, None) => true,
    }
}

/// a and b show the same in the status bar (no state: no change, no
/// upstream, no branch)
pub fn git_state_same_counts(a: Option<&GitState>, b: Option<&GitState>) -> bool {
    let shown = |s: Option<&GitState>| {
        s.map_or((false, false, 0, 0, None), |s| (s.has_changes(), s.has_upstream, s.ahead, s.behind, s.branch.clone()))
    };
    shown(a) == shown(b)
}

/// The state kept in an Ext (the application's: its explorer's folder; a
/// workspace's: parked while another workspace is shown)
#[derive(Default)]
struct Kept(RefCell<Option<Rc<GitState>>>);

/// The state kept in ext
pub fn git_state_in(ext: &Ext) -> Option<Rc<GitState>> {
    ext.get::<Kept>().and_then(|kept| kept.0.borrow().clone())
}

/// Keep state (None: none) in ext, in place of the one kept before
pub fn git_state_put(ext: &Ext, state: Option<Rc<GitState>>) {
    let old = ext.get_or_init::<Kept>().0.replace(state);
    drop(old);
}

/// Give up the state kept in ext (None: none)
pub fn git_state_take(ext: &Ext) -> Option<Rc<GitState>> {
    ext.get::<Kept>().and_then(|kept| kept.0.take())
}
