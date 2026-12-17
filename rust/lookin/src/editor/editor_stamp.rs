//! Disk version tracking for open editor buffers (src/editor/editor_stamp.h)

use crate::core::{vfs, vfs_watch};
use crate::glib::{cstr, Gboolean};
use crate::preview::preview_cache::{stamp_of, FileStamp};
use std::ffi::c_char;

/// EditorStamp
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct EditorStamp {
    pub valid: Gboolean,
    pub exists: Gboolean,
    pub file: FileStamp,
}

/// # Safety
/// `path` is NULL or a C string.
unsafe fn read(path: *const c_char) -> EditorStamp {
    let mut out = EditorStamp::default();
    let Some(p) = cstr(path).filter(|p| !p.is_empty()) else { return out };
    out.valid = 1;
    let stamp = if vfs::vfs_is_remote(path) != 0 {
        // The last reading over SFTP (no wait): seconds, no inode. Unknown
        // (no SFTP session): not valid, so nothing is taken as changed
        let (mut exists, mut size, mut mtime) = (0, 0i64, 0i64);
        if vfs_watch::vfs_watch_stamp(path, &mut exists, &mut size, &mut mtime) == 0 {
            out.valid = 0;
            return out;
        }
        (exists != 0).then_some(FileStamp { size, mtime_ns: mtime.wrapping_mul(1_000_000_000), inode: 0 })
    } else {
        stamp_of(p)
    };
    if let Some(s) = stamp {
        out.exists = 1;
        out.file = s;
    }
    out
}

fn equal(a: &EditorStamp, b: &EditorStamp) -> bool {
    a.valid != 0 && b.valid != 0 && a.exists == b.exists && (a.exists == 0 || a.file == b.file)
}

/// # Safety
/// `path` is NULL or a C string; `out` is NULL or valid.
#[no_mangle]
pub unsafe extern "C" fn editor_stamp_read(path: *const c_char, out: *mut EditorStamp) -> Gboolean {
    let s = read(path);
    if !out.is_null() {
        *out = s;
    }
    s.exists
}

/// # Safety
/// `a` and `b` are NULL or valid.
#[no_mangle]
pub unsafe extern "C" fn editor_stamp_equal(a: *const EditorStamp, b: *const EditorStamp) -> Gboolean {
    match (a.as_ref(), b.as_ref()) {
        (Some(a), Some(b)) => equal(a, b) as Gboolean,
        _ => 0,
    }
}

/// # Safety
/// `path` is NULL or a C string; `recorded` and `current` are NULL or valid.
#[no_mangle]
pub unsafe extern "C" fn editor_stamp_changed(path: *const c_char, recorded: *const EditorStamp, current: *mut EditorStamp) -> Gboolean {
    let now = read(path);
    if !current.is_null() {
        *current = now;
    }
    match recorded.as_ref() {
        Some(r) if r.valid != 0 && now.valid != 0 => !equal(r, &now) as Gboolean,
        _ => 0,
    }
}
