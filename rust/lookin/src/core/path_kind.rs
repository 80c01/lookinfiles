//! Whether a path is a folder, a file or missing, read in a worker thread
//! (src/core/path_kind.h). Main thread only.

use crate::glib::{self, cstr, Gboolean};
use crate::mainloop;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ffi::{c_char, c_int, c_void, CString};

/// PathKind
pub const PATH_KIND_UNKNOWN: c_int = 0;
pub const PATH_KIND_DIR: c_int = 1;
pub const PATH_KIND_FILE: c_int = 2;
pub const PATH_KIND_MISSING: c_int = 3;

const UNKNOWN: c_int = 0;
const DIR: c_int = 1;
const FILE: c_int = 2;
const MISSING: c_int = 3;

pub type PathKindFunc = unsafe extern "C" fn(path: *const c_char, old_kind: c_int, new_kind: c_int, data: *mut c_void);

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

/// # Safety
/// `path` is NULL or a C string.
pub unsafe extern "C" fn path_kind_lookup(path: *const c_char) -> c_int {
    cstr(path).map_or(UNKNOWN, |p| TABLES.with(|t| t.borrow().kinds.get(p).copied().unwrap_or(UNKNOWN)))
}

/// # Safety
/// `path` is NULL or a C string; done (may be NULL) is called with data.
pub unsafe extern "C" fn path_kind_check(path: *const c_char, done: Option<PathKindFunc>, data: *mut c_void) -> Gboolean {
    let Some(path) = cstr(path).filter(|p| !p.is_empty()).map(<[u8]>::to_vec) else { return 0 };
    if !TABLES.with(|t| t.borrow_mut().running.insert(path.clone())) {
        return 0;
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
            if let Some(done) = done {
                let c = CString::new(path).unwrap_or_default();
                // SAFETY: the caller's callback with its data
                unsafe { done(c.as_ptr(), old, kind, data) };
            }
        },
    );
    1
}

pub extern "C" fn path_kind_clear() {
    TABLES.with(|t| t.borrow_mut().kinds.clear());
}
