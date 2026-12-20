//! Git state of the explorer's folder (git/git_state.rs)

use crate::core::app_slots::Ext;
use crate::glib::{self, cstr, strdup, GHashTable, Gboolean};
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::{c_char, c_uint};
use std::ptr::null_mut;

/// GitState (opaque to C)
pub struct GitState {
    statuses: *mut GHashTable, // full_path -> badge markup, or NULL
    root: *mut c_char,
    has_upstream: bool,
    ahead: c_uint,
    behind: c_uint,
    branch: *mut c_char, // when read with the state (a remote machine's)
}

impl Drop for GitState {
    fn drop(&mut self) {
        // SAFETY: owned by the state
        unsafe {
            if !self.statuses.is_null() {
                glib::g_hash_table_destroy(self.statuses);
            }
            glib::g_free(self.root.cast());
            glib::g_free(self.branch.cast());
        }
    }
}

fn dup(s: *const c_char) -> *mut c_char {
    // SAFETY: NULL or a C string
    unsafe { cstr(s).map_or(null_mut(), strdup) }
}

/// # Safety
/// `statuses` is NULL or a GHashTable of strings (taken); `root` is NULL or a C string.
pub unsafe extern "C" fn git_state_new(statuses: *mut GHashTable, root: *const c_char, has_upstream: Gboolean, ahead: c_uint, behind: c_uint) -> *mut GitState {
    let up = has_upstream != 0;
    Box::into_raw(Box::new(GitState {
        statuses,
        root: dup(root),
        has_upstream: up,
        ahead: if up { ahead } else { 0 },
        behind: if up { behind } else { 0 },
        branch: null_mut(),
    }))
}

/// A new state of statuses (full path -> badge markup; empty: none) for
/// the work tree at root (None: none), with the branch read with it (None:
/// not read)
pub fn git_state_make(statuses: HashMap<Vec<u8>, Vec<u8>>, root: Option<&[u8]>, has_upstream: bool, ahead: c_uint,
                      behind: c_uint, branch: Option<&[u8]>)
                      -> Box<GitState> {
    let up = has_upstream;
    let table = if statuses.is_empty() {
        null_mut()
    } else {
        // SAFETY: a new table of new strings, which it frees
        unsafe {
            let t = glib::g_hash_table_new_full(glib::g_str_hash, glib::g_str_equal, Some(glib::g_free), Some(glib::g_free));
            for (k, v) in statuses {
                glib::g_hash_table_replace(t, strdup(&k).cast(), strdup(&v).cast());
            }
            t
        }
    };
    Box::new(GitState {
        statuses: table,
        root: root.map_or(null_mut(), strdup),
        has_upstream: up,
        ahead: if up { ahead } else { 0 },
        behind: if up { behind } else { 0 },
        branch: branch.map_or(null_mut(), strdup),
    })
}

/// The statuses of a state (full path -> badge markup), copied
pub fn git_state_statuses(state: &GitState) -> HashMap<Vec<u8>, Vec<u8>> {
    if state.statuses.is_null() {
        return HashMap::new();
    }
    // SAFETY: the table of a live state, of strings
    unsafe {
        glib::hash_table_pairs(state.statuses)
            .into_iter()
            .map(|(k, v)| (cstr(k.cast()).unwrap_or_default().to_vec(), cstr(v.cast()).unwrap_or_default().to_vec()))
            .collect()
    }
}

/// # Safety
/// `state` is NULL or from git_state_new().
pub unsafe extern "C" fn git_state_free(state: *mut GitState) {
    if !state.is_null() {
        drop(Box::from_raw(state));
    }
}

/// # Safety
/// `state` is NULL or a state; `branch` is NULL or a C string.
pub unsafe extern "C" fn git_state_set_branch(state: *mut GitState, branch: *const c_char) {
    if let Some(s) = state.as_mut() {
        let b = dup(branch);
        glib::g_free(s.branch.cast());
        s.branch = b;
    }
}

/// # Safety
/// `state` is NULL or a state.
pub unsafe extern "C" fn git_state_branch(state: *const GitState) -> *const c_char {
    state.as_ref().map_or(std::ptr::null(), |s| s.branch)
}

/// # Safety
/// `state` is NULL or a state.
pub unsafe extern "C" fn git_state_root(state: *const GitState) -> *const c_char {
    state.as_ref().map_or(std::ptr::null(), |s| s.root)
}

/// # Safety
/// `state` is NULL or a state; `path` is NULL or a C string.
pub unsafe extern "C" fn git_state_covers(state: *const GitState, path: *const c_char) -> Gboolean {
    let root = cstr(git_state_root(state)).unwrap_or_default();
    let covers = !root.is_empty() && cstr(path).is_some_and(|p| p.strip_prefix(root).is_some_and(|r| r.is_empty() || r[0] == b'/'));
    covers as Gboolean
}

/// # Safety
/// `state` is NULL or a state.
pub unsafe extern "C" fn git_state_badges(state: *const GitState) -> *mut GHashTable {
    state.as_ref().map_or(null_mut(), |s| s.statuses)
}

/// # Safety
/// `state` is NULL or a state; `path` is NULL or a C string.
pub unsafe extern "C" fn git_state_badge(state: *const GitState, path: *const c_char) -> *const c_char {
    let table = git_state_badges(state);
    if table.is_null() || path.is_null() {
        return std::ptr::null();
    }
    glib::g_hash_table_lookup(table, path.cast()) as *const c_char
}

/// # Safety
/// `state` is NULL or a state.
pub unsafe extern "C" fn git_state_has_changes(state: *const GitState) -> Gboolean {
    let table = git_state_badges(state);
    (!table.is_null() && glib::g_hash_table_size(table) > 0) as Gboolean
}

/// # Safety
/// `state` is NULL or a state.
pub unsafe extern "C" fn git_state_has_upstream(state: *const GitState) -> Gboolean {
    state.as_ref().is_some_and(|s| s.has_upstream) as Gboolean
}

/// # Safety
/// `state` is NULL or a state.
pub unsafe extern "C" fn git_state_ahead(state: *const GitState) -> c_uint {
    state.as_ref().map_or(0, |s| s.ahead)
}

/// # Safety
/// `state` is NULL or a state.
pub unsafe extern "C" fn git_state_behind(state: *const GitState) -> c_uint {
    state.as_ref().map_or(0, |s| s.behind)
}

/// # Safety
/// `a` and `b` are NULL or states.
pub unsafe extern "C" fn git_state_same_badges(a: *const GitState, b: *const GitState) -> Gboolean {
    let (ma, mb) = (git_state_badges(a), git_state_badges(b));
    let size = |m: *mut GHashTable| if m.is_null() { 0 } else { glib::g_hash_table_size(m) };
    let n = size(ma);
    if n != size(mb) {
        return 0;
    }
    if n == 0 {
        return 1;
    }
    let same = glib::hash_table_pairs(ma).iter().all(|&(k, v)| cstr(v.cast()) == cstr(glib::g_hash_table_lookup(mb, k).cast()));
    same as Gboolean
}

/// # Safety
/// `a` and `b` are NULL or states.
pub unsafe extern "C" fn git_state_same_counts(a: *const GitState, b: *const GitState) -> Gboolean {
    let same = git_state_has_changes(a) == git_state_has_changes(b)
        && git_state_has_upstream(a) == git_state_has_upstream(b)
        && git_state_ahead(a) == git_state_ahead(b)
        && git_state_behind(a) == git_state_behind(b)
        && cstr(git_state_branch(a)) == cstr(git_state_branch(b));
    same as Gboolean
}

/// The state kept in an Ext (the application's: its explorer's folder; a
/// workspace's: parked while another workspace is shown)
#[derive(Default)]
struct Kept(RefCell<Option<Box<GitState>>>);

/// The state kept in ext, or NULL; alive until the next git_state_put() or
/// git_state_take() on ext
pub fn git_state_in(ext: &Ext) -> *const GitState {
    let Some(kept) = ext.get::<Kept>() else { return std::ptr::null() };
    let state = kept.0.borrow();
    state.as_deref().map_or(std::ptr::null(), |s| s as *const GitState)
}

/// Keep state (None: none) in ext; the state kept before is freed
pub fn git_state_put(ext: &Ext, state: Option<Box<GitState>>) {
    let old = ext.get_or_init::<Kept>().0.replace(state);
    drop(old);
}

/// Give up the state kept in ext (None: none)
pub fn git_state_take(ext: &Ext) -> Option<Box<GitState>> {
    ext.get::<Kept>().and_then(|kept| kept.0.take())
}
