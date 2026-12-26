//! Polled stamps of remote files (core/vfs_watch.rs): a watch reads the
//! file's stamp (size, date) over SFTP every few seconds on a worker thread
//! and calls its function on the main thread when it changed. The last
//! stamp read of each path is kept for vfs_watch_stamp().

use super::vfs::{vfs_error_is_connection, vfs_stat};
use gtk4::glib;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::CString;
use std::rc::{Rc, Weak};
use std::sync::Mutex;

const WATCH_SECONDS: u32 = 3; // VFS_WATCH_SECONDS

#[derive(Clone, Copy, Default, PartialEq)]
struct Known {
    exists: bool,
    size: i64,
    mtime: i64,
}

/// path -> the last reading
static KNOWN: Mutex<Option<HashMap<Vec<u8>, Known>>> = Mutex::new(None);

fn known() -> std::sync::MutexGuard<'static, Option<HashMap<Vec<u8>, Known>>> {
    KNOWN.lock().unwrap_or_else(|e| e.into_inner())
}

/// Store a reading; true when it differs from the one before (none
/// before: false, nothing to compare with)
fn remember(path: &[u8], k: Known) -> bool {
    let mut map = known();
    let old = map.get_or_insert_with(HashMap::new).insert(path.to_vec(), k);
    matches!(old, Some(o) if o != k)
}

/// A reading over SFTP; None when the session could not tell
fn read_stamp(path: &CString) -> Option<Known> {
    match vfs_stat(path.to_bytes(), None) {
        Ok(s) => Some(Known { exists: true, size: s.size, mtime: s.mtime }),
        Err(e) if vfs_error_is_connection(&e) => None,
        Err(_) => Some(Known::default()),
    }
}

/// The last reading of path (read now over SFTP when there is none):
/// exists, size, mtime in seconds; None when unknown (no SFTP session)
pub fn vfs_watch_stamp(path: &[u8]) -> Option<(bool, i64, i64)> {
    let key = crate::glib::until_nul(path);
    let old = known().as_ref().and_then(|m| m.get(key).copied());
    let k = match old {
        Some(k) => k,
        None => {
            let k = read_stamp(&crate::glib::cstring(key))?;
            remember(key, k);
            k
        }
    };
    Some((k.exists, k.size, k.mtime))
}

/// Forget the last reading of path: the next stamp is read again
pub fn vfs_watch_forget(path: &[u8]) {
    if let Some(m) = known().as_mut() {
        m.remove(crate::glib::until_nul(path));
    }
}

/// The state of a watch, shared with its timer and a reading running;
/// main thread only
struct Inner {
    cpath: CString,
    changed: Box<dyn Fn()>,
    timer: RefCell<Option<glib::SourceId>>,
    busy: Cell<bool>, // a reading runs
    dead: Cell<bool>, // freed by the caller
}

/// A remote file watched: its stamp polled every few seconds; changed is
/// called (main thread) when it changes, never after the watch is dropped
pub struct VfsWatch(Rc<Inner>);

fn poll(w: &Rc<Inner>) {
    if w.busy.get() || w.dead.get() {
        return;
    }
    w.busy.set(true);
    let w = w.clone(); // kept while the reading runs
    let path = w.cpath.clone();
    let reading = gtk4::gio::spawn_blocking(move || read_stamp(&path));
    glib::MainContext::default().spawn_local(async move {
        let k = reading.await.ok().flatten();
        w.busy.set(false);
        let changed = match k {
            Some(k) => remember(w.cpath.to_bytes(), k),
            None => false,
        };
        if changed && !w.dead.get() {
            (w.changed)();
        }
    });
}

impl VfsWatch {
    /// Read now rather than at the next tick (main thread)
    pub fn poll(&self) {
        poll(&self.0);
    }
}

/// Watch the remote file path (main thread)
pub fn vfs_watch_new(path: &[u8], changed: Box<dyn Fn()>) -> VfsWatch {
    let w = Rc::new(Inner {
        cpath: crate::glib::cstring(path),
        changed,
        timer: RefCell::new(None),
        busy: Cell::new(false),
        dead: Cell::new(false),
    });
    let weak: Weak<Inner> = Rc::downgrade(&w);
    let timer = glib::timeout_add_seconds_local(WATCH_SECONDS, move || {
        if let Some(w) = weak.upgrade() {
            poll(&w);
        }
        glib::ControlFlow::Continue
    });
    *w.timer.borrow_mut() = Some(timer);
    poll(&w); // a first reading to compare with
    VfsWatch(w)
}

impl Drop for VfsWatch {
    /// Stop: changed is not called after this
    fn drop(&mut self) {
        let timer = self.0.timer.borrow_mut().take();
        if let Some(t) = timer {
            t.remove();
        }
        self.0.dead.set(true);
    }
}
