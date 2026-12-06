//! Polled stamps of remote files (src/core/vfs_watch.h): a watch reads the
//! file's stamp (size, date) over SFTP every few seconds on a worker thread
//! and calls its function on the main thread when it changed. The last
//! stamp read of each path is kept for vfs_watch_stamp().

use super::vfs::{vfs_error_is_connection, vfs_stat, VfsEntry};
use crate::glib::Gboolean;
use std::collections::HashMap;
use std::ffi::{c_char, c_uint, c_void, CStr};
use std::ptr::null_mut;
use std::sync::Mutex;

const WATCH_SECONDS: c_uint = 3; // VFS_WATCH_SECONDS

type VfsWatchFunc = Option<unsafe extern "C" fn(*mut c_void)>;
type AsyncReady = Option<unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void)>;
type TaskThread = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void, *mut c_void);

extern "C" {
    fn g_clear_error(error: *mut *mut c_void);
    fn g_task_new(source: *mut c_void, cancel: *mut c_void, callback: AsyncReady, data: *mut c_void) -> *mut c_void;
    fn g_task_set_task_data(task: *mut c_void, data: *mut c_void, destroy: Option<unsafe extern "C" fn(*mut c_void)>);
    fn g_task_get_task_data(task: *mut c_void) -> *mut c_void;
    fn g_task_run_in_thread(task: *mut c_void, func: TaskThread);
    fn g_task_return_boolean(task: *mut c_void, result: Gboolean);
    fn g_object_unref(object: *mut c_void);
    fn g_timeout_add_seconds(interval: c_uint, func: unsafe extern "C" fn(*mut c_void) -> Gboolean, data: *mut c_void) -> c_uint;
    fn g_source_remove(id: c_uint) -> Gboolean;
}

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
unsafe fn read_stamp(path: *const c_char) -> Option<Known> {
    let mut e = VfsEntry { name: null_mut(), is_dir: 0, is_link: 0, mtime: 0, size: 0 };
    let mut error = null_mut();
    let exists = vfs_stat(path, &mut e, null_mut(), &mut error) != 0;
    let k = Known { exists, size: if exists { e.size } else { 0 }, mtime: if exists { e.mtime } else { 0 } };
    let told = exists || vfs_error_is_connection(error) == 0;
    g_clear_error(&mut error);
    told.then_some(k)
}

/// # Safety
/// `path` a C string; the out pointers NULL or valid.
#[no_mangle]
pub unsafe extern "C" fn vfs_watch_stamp(path: *const c_char, exists: *mut Gboolean, size: *mut i64, mtime: *mut i64) -> Gboolean {
    let key = CStr::from_ptr(path).to_bytes();
    let old = known().as_ref().and_then(|m| m.get(key).copied());
    let k = match old {
        Some(k) => k,
        None => match read_stamp(path) {
            Some(k) => {
                remember(key, k);
                k
            }
            None => return 0,
        },
    };
    if !exists.is_null() {
        *exists = k.exists as Gboolean;
    }
    if !size.is_null() {
        *size = k.size;
    }
    if !mtime.is_null() {
        *mtime = k.mtime;
    }
    1
}

/// # Safety
/// `path` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn vfs_watch_forget(path: *const c_char) {
    if path.is_null() {
        return;
    }
    if let Some(m) = known().as_mut() {
        m.remove(CStr::from_ptr(path).to_bytes());
    }
}

/// Owned by the caller and by a reading running; main thread only
pub struct VfsWatch {
    refs: u32,
    cpath: std::ffi::CString,
    changed: VfsWatchFunc,
    data: *mut c_void,
    timer: c_uint,
    busy: bool, // a reading runs
    dead: bool, // freed by the caller
}

unsafe fn watch_unref(w: *mut VfsWatch) {
    (*w).refs -= 1;
    if (*w).refs == 0 {
        drop(Box::from_raw(w));
    }
}

struct Reading {
    w: *mut VfsWatch,
    path: std::ffi::CString,
    k: Option<Known>,
}

unsafe extern "C" fn reading_free(data: *mut c_void) {
    drop(Box::from_raw(data.cast::<Reading>()));
}

unsafe extern "C" fn reading_thread(task: *mut c_void, _source: *mut c_void, data: *mut c_void, _cancel: *mut c_void) {
    let r = &mut *data.cast::<Reading>();
    r.k = read_stamp(r.path.as_ptr());
    g_task_return_boolean(task, 1);
}

unsafe extern "C" fn on_reading(_source: *mut c_void, res: *mut c_void, _data: *mut c_void) {
    let r = &*g_task_get_task_data(res).cast::<Reading>();
    let w = r.w;
    (*w).busy = false;
    let changed = match r.k {
        Some(k) => remember(r.path.to_bytes(), k),
        None => false,
    };
    if changed && !(*w).dead {
        if let Some(f) = (*w).changed {
            f((*w).data);
        }
    }
    watch_unref(w);
}

/// Read now rather than at the next tick (main thread)
///
/// # Safety
/// `w` NULL or a live watch.
#[no_mangle]
pub unsafe extern "C" fn vfs_watch_poll(w: *mut VfsWatch) {
    if w.is_null() || (*w).busy || (*w).dead {
        return;
    }
    (*w).busy = true;
    (*w).refs += 1;
    let r = Box::into_raw(Box::new(Reading { w, path: (*w).cpath.clone(), k: None }));
    let task = g_task_new(null_mut(), null_mut(), Some(on_reading), null_mut());
    g_task_set_task_data(task, r.cast(), Some(reading_free));
    g_task_run_in_thread(task, reading_thread);
    g_object_unref(task);
}

unsafe extern "C" fn on_tick(data: *mut c_void) -> Gboolean {
    vfs_watch_poll(data.cast());
    1 // G_SOURCE_CONTINUE
}

/// Watch the remote file path (main thread)
///
/// # Safety
/// `path` a C string; `changed` NULL or a function taking `data`.
#[no_mangle]
pub unsafe extern "C" fn vfs_watch_new(path: *const c_char, changed: VfsWatchFunc, data: *mut c_void) -> *mut VfsWatch {
    let p = CStr::from_ptr(path);
    let w = Box::into_raw(Box::new(VfsWatch {
        refs: 1,
        cpath: p.to_owned(),
        changed,
        data,
        timer: 0,
        busy: false,
        dead: false,
    }));
    (*w).timer = g_timeout_add_seconds(WATCH_SECONDS, on_tick, w.cast());
    vfs_watch_poll(w); // a first reading to compare with
    w
}

/// Stop: changed is not called after this
///
/// # Safety
/// `w` NULL or a live watch, not used afterwards.
#[no_mangle]
pub unsafe extern "C" fn vfs_watch_free(w: *mut VfsWatch) {
    if w.is_null() {
        return;
    }
    if (*w).timer != 0 {
        g_source_remove((*w).timer);
    }
    (*w).timer = 0;
    (*w).dead = true;
    watch_unref(w);
}
