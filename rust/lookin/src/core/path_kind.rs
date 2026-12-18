//! Whether a path is a folder, a file or missing, read in a worker thread
//! (core/path_kind.rs). Main thread only.

#![forbid(unsafe_code)]

use crate::glib;
use crate::mainloop;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ffi::c_int;

/// PathKind
pub const PATH_KIND_UNKNOWN: c_int = 0;
pub const PATH_KIND_DIR: c_int = 1;
pub const PATH_KIND_FILE: c_int = 2;
pub const PATH_KIND_MISSING: c_int = 3;

const UNKNOWN: c_int = 0;
const DIR: c_int = 1;
const FILE: c_int = 2;
const MISSING: c_int = 3;

#[derive(Default)]
struct Tables {
    kinds: HashMap<Vec<u8>, c_int>,
    running: HashSet<Vec<u8>>,
}

thread_local! {
    static TABLES: RefCell<Tables> = RefCell::default();
}

/// One stat, following symlinks
fn kind_of(path: &[u8]) -> c_int {
    match std::fs::metadata(glib::path_from_bytes(path)) {
        Ok(m) if m.is_dir() => DIR,
        Ok(_) => FILE,
        Err(_) => MISSING,
    }
}

/// The kind of path read last, PATH_KIND_UNKNOWN when never read
pub fn path_kind_lookup(path: &[u8]) -> c_int {
    TABLES.with(|t| t.borrow().kinds.get(path).copied().unwrap_or(UNKNOWN))
}

/// Read the kind of path in a worker thread, then done(path, old kind, new
/// kind) on this thread; false (done dropped) for an empty path or one
/// being read
pub fn path_kind_check(path: &[u8], done: impl FnOnce(&[u8], c_int, c_int) + 'static) -> bool {
    if path.is_empty() {
        return false;
    }
    let path = path.to_vec();
    if !TABLES.with(|t| t.borrow_mut().running.insert(path.clone())) {
        return false;
    }
    let for_thread = path.clone();
    mainloop::run_in_thread(
        move || kind_of(&for_thread),
        move |kind| {
            let old = TABLES.with(|t| {
                let mut t = t.borrow_mut();
                t.running.remove(&path);
                t.kinds.insert(path.clone(), kind).unwrap_or(UNKNOWN)
            });
            done(&path, old, kind);
        },
    );
    true
}

/// Forget the kinds read
pub fn path_kind_clear() {
    TABLES.with(|t| t.borrow_mut().kinds.clear());
}
