//! Whether a path is a folder, a file or missing, read in a worker thread
//! (core/path_kind.rs). Main thread only.

#![forbid(unsafe_code)]

use crate::glib;
use crate::mainloop;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

/// What is at a path
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PathKind {
    Unknown,
    Dir,
    File,
    Missing,
}

#[derive(Default)]
struct Tables {
    kinds: HashMap<Vec<u8>, PathKind>,
    running: HashSet<Vec<u8>>,
}

thread_local! {
    static TABLES: RefCell<Tables> = RefCell::default();
}

/// One stat, following symlinks
fn kind_of(path: &[u8]) -> PathKind {
    match std::fs::metadata(glib::path_from_bytes(path)) {
        Ok(m) if m.is_dir() => PathKind::Dir,
        Ok(_) => PathKind::File,
        Err(_) => PathKind::Missing,
    }
}

/// The kind of path read last, PathKind::Unknown when never read
pub fn path_kind_lookup(path: &[u8]) -> PathKind {
    TABLES.with(|t| t.borrow().kinds.get(path).copied().unwrap_or(PathKind::Unknown))
}

/// Read the kind of path in a worker thread, then done(path, old kind, new
/// kind) on this thread; false (done dropped) for an empty path or one
/// being read
pub fn path_kind_check(path: &[u8], done: impl FnOnce(&[u8], PathKind, PathKind) + 'static) -> bool {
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
                t.kinds.insert(path.clone(), kind).unwrap_or(PathKind::Unknown)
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
