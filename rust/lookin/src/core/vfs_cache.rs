//! Local copies of remote files (src/core/vfs_cache.h): read over SFTP once
//! into the cache folder, used again while the remote size and date stay
//! the same; the least recently used copies go past a limit. Worker
//! threads.

use super::app_paths::app_cache_dir;
use super::vfs::{vfs_read_range, vfs_stat, VfsEntry};
use crate::gettext::tr;
use crate::glib::{self, Gboolean};
use std::collections::HashSet;
use std::ffi::{c_char, c_int, c_void, CStr};
use std::ptr::null_mut;
use std::sync::{Condvar, Mutex};

/// "<size> <mtime>" of the remote file copied
const STAMP_FILE: &[u8] = b".stamp";
/// Read over SFTP and written a piece at a time
const PIECE_BYTES: u64 = 8 * 1024 * 1024;

// GIOErrorEnum
use gtk4::gio::ffi::G_IO_ERROR_FAILED as IO_ERROR_FAILED;
use gtk4::gio::ffi::G_IO_ERROR_IS_DIRECTORY as IO_ERROR_IS_DIRECTORY;
use gtk4::gio::ffi::G_IO_ERROR_NO_SPACE as IO_ERROR_NO_SPACE;

use gtk4::glib::ffi::G_CHECKSUM_SHA1 as CHECKSUM_SHA1;

extern "C" {
    fn g_io_error_quark() -> u32;
    fn g_set_error_literal(error: *mut *mut c_void, domain: u32, code: c_int, message: *const c_char);
    fn g_compute_checksum_for_string(kind: c_int, s: *const c_char, len: isize) -> *mut c_char;
    fn g_file_get_contents(name: *const c_char, contents: *mut *mut c_char, length: *mut usize, error: *mut *mut c_void) -> Gboolean;
    fn g_file_set_contents(name: *const c_char, contents: *const c_char, length: isize, error: *mut *mut c_void) -> Gboolean;
    fn g_mkdir_with_parents(path: *const c_char, mode: c_int) -> c_int;
    fn g_bytes_get_data(bytes: *mut c_void, size: *mut usize) -> *const c_void;
    fn g_bytes_unref(bytes: *mut c_void);
    fn g_build_filename(first: *const c_char, ...) -> *mut c_char;
    fn g_path_get_basename(file_name: *const c_char) -> *mut c_char;
    fn g_fopen(filename: *const c_char, mode: *const c_char) -> *mut libc::FILE;
    fn g_rename(oldfilename: *const c_char, newfilename: *const c_char) -> c_int;
    fn g_unlink(filename: *const c_char) -> c_int;
}

/// g_build_filename(a, b, NULL)
fn build(a: &[u8], b: &[u8]) -> Vec<u8> {
    let (a, b) = (glib::cstring(a), glib::cstring(b));
    // SAFETY: C strings, the list ends with NULL
    unsafe { glib::take(g_build_filename(a.as_ptr(), b.as_ptr(), std::ptr::null::<c_char>())) }.unwrap_or_default()
}

unsafe fn set_error(error: *mut *mut c_void, code: c_int, message: &CStr) {
    g_set_error_literal(error, g_io_error_quark(), code, message.as_ptr());
}

fn os(path: &[u8]) -> std::path::PathBuf {
    glib::path_from_bytes(path)
}

/// The seconds of a file's date
#[cfg(unix)]
fn mtime_of(m: &std::fs::Metadata) -> i64 {
    std::os::unix::fs::MetadataExt::mtime(m)
}

#[cfg(not(unix))]
fn mtime_of(m: &std::fs::Metadata) -> i64 {
    m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64)
}

/// The folder of the copies (app_cache_dir()/remote-files)
pub extern "C" fn vfs_cache_dir() -> *mut c_char {
    glib::strdup(&cache_dir())
}

fn cache_dir() -> Vec<u8> {
    // SAFETY: a new string
    let cache = unsafe { glib::take(app_cache_dir()) }.unwrap_or_default();
    build(&cache, b"remote-files")
}

/// The copy folders being made or checked: one copy of a file at a time
/// (two workers copying the same picture would write the same .part)
static BUSY: Mutex<Option<HashSet<Vec<u8>>>> = Mutex::new(None);
static BUSY_DONE: Condvar = Condvar::new();

fn busy_enter(dir: &[u8]) {
    let mut busy = BUSY.lock().unwrap_or_else(|e| e.into_inner());
    while busy.as_ref().is_some_and(|b| b.contains(dir)) {
        busy = BUSY_DONE.wait(busy).unwrap_or_else(|e| e.into_inner());
    }
    busy.get_or_insert_with(HashSet::new).insert(dir.to_vec());
}

fn busy_leave(dir: &[u8]) {
    let mut busy = BUSY.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(b) = busy.as_mut() {
        b.remove(dir);
    }
    BUSY_DONE.notify_all();
}

fn busy_now(dir: &[u8]) -> bool {
    BUSY.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|b| b.contains(dir))
}

fn local_size_is(local: &[u8], size: i64) -> bool {
    std::fs::metadata(os(local)).is_ok_and(|m| m.is_file() && m.len() as i64 == size)
}

/// <cache>/<sha1 of path, 16 digits>: one folder per remote file
unsafe fn copy_dir(path: *const c_char) -> Vec<u8> {
    let sum = glib::take(g_compute_checksum_for_string(CHECKSUM_SHA1, path, -1)).unwrap_or_default();
    build(&cache_dir(), &sum[..sum.len().min(16)])
}

/// path copied to local, a piece at a time (never the whole file in memory)
unsafe fn copy_pieces(path: *const c_char, mut size: u64, local: &[u8], cancel: *mut c_void, error: *mut *mut c_void) -> bool {
    let mut part = local.to_vec();
    part.extend_from_slice(b".part");
    let part_c = glib::cstring(&part);
    let f = g_fopen(part_c.as_ptr(), c"wb".as_ptr());
    if f.is_null() {
        set_error(error, IO_ERROR_FAILED, &tr("the cache folder cannot be made"));
        return false;
    }
    let mut ok = true;
    let mut off = 0u64;
    while ok && off < size {
        let piece = vfs_read_range(path, off, PIECE_BYTES, null_mut(), cancel, error);
        let mut n = 0usize;
        let d = if piece.is_null() { std::ptr::null() } else { g_bytes_get_data(piece, &mut n) };
        ok = !piece.is_null() && (n == 0 || libc::fwrite(d, 1, n, f) == n);
        if !piece.is_null() && n == 0 {
            size = off; // shorter now: the end
        }
        if !piece.is_null() && !ok {
            set_error(error, IO_ERROR_NO_SPACE, &tr("the copy cannot be written"));
        }
        if !piece.is_null() {
            g_bytes_unref(piece);
        }
        off += n as u64;
    }
    ok = libc::fclose(f) == 0 && ok;
    let local_c = glib::cstring(local);
    if ok && g_rename(part_c.as_ptr(), local_c.as_ptr()) != 0 {
        set_error(error, IO_ERROR_FAILED, &tr("the copy cannot be written"));
        ok = false;
    }
    if !ok {
        g_unlink(part_c.as_ptr());
    }
    ok
}

/// The local copy of the remote file at path, made or reused
///
/// # Safety
/// `path` a C string; `cancel` NULL or a GCancellable; `error` NULL or a
/// GError location.
pub unsafe extern "C" fn vfs_cache_copy(path: *const c_char, max_bytes: u64, cancel: *mut c_void, error: *mut *mut c_void) -> *mut c_char {
    let mut e = VfsEntry { name: null_mut(), is_dir: 0, is_link: 0, mtime: 0, size: 0 };
    if vfs_stat(path, &mut e, cancel, error) == 0 {
        return null_mut();
    }
    if e.is_dir != 0 {
        set_error(error, IO_ERROR_IS_DIRECTORY, &tr("a folder, not a file"));
        return null_mut();
    }
    if e.size as u64 > max_bytes {
        set_error(error, IO_ERROR_NO_SPACE, &tr("the file is too large to copy"));
        return null_mut();
    }
    let dir = copy_dir(path);
    let name = glib::take(g_path_get_basename(path)).unwrap_or_default();
    let local = build(&dir, &name);
    let stamp_path = glib::cstring(&build(&dir, STAMP_FILE));
    let stamp = glib::cstring(format!("{} {}", e.size, e.mtime).as_bytes());

    busy_enter(&dir);
    let mut old = null_mut();
    let fresh = g_file_get_contents(stamp_path.as_ptr(), &mut old, null_mut(), null_mut()) != 0
        && CStr::from_ptr(old) == stamp.as_c_str()
        && local_size_is(&local, e.size); // a copy cut short is made again
    glib::g_free(old.cast());
    let mut result = glib::strdup(&local);
    if fresh {
        // its date: recently used, trimmed last
        g_file_set_contents(stamp_path.as_ptr(), stamp.as_ptr(), -1, null_mut());
    } else {
        let dir_c = glib::cstring(&dir);
        let mut ok = g_mkdir_with_parents(dir_c.as_ptr(), 0o700) == 0;
        if !ok {
            set_error(error, IO_ERROR_FAILED, &tr("the cache folder cannot be made"));
        } else {
            g_unlink(stamp_path.as_ptr()); // no stamp while the copy changes
            ok = copy_pieces(path, e.size as u64, &local, cancel, error) && g_file_set_contents(stamp_path.as_ptr(), stamp.as_ptr(), -1, error) != 0;
        }
        if !ok {
            glib::g_free(result.cast());
            result = null_mut();
        }
    }
    busy_leave(&dir);
    result
}

struct Copy {
    dir: Vec<u8>,
    used: i64, // the stamp's time: when last used
    bytes: u64,
}

/// Remove a copy's folder (its files; never deeper)
fn remove_copy(dir: &[u8]) {
    if let Ok(entries) = std::fs::read_dir(os(dir)) {
        for entry in entries.flatten() {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    let _ = std::fs::remove_dir(os(dir));
}

/// Remove the least recently used copies until they take at most
/// max_bytes; how many were removed
pub extern "C" fn vfs_cache_trim(max_bytes: u64) -> u32 {
    let base = cache_dir();
    let Ok(entries) = std::fs::read_dir(os(&base)) else { return 0 };
    let mut copies = Vec::new();
    let mut total = 0u64;
    for entry in entries.flatten() {
        let mut c = Copy { dir: build(&base, &glib::path_bytes(std::path::Path::new(&entry.file_name()))), used: 0, bytes: 0 };
        if let Ok(files) = std::fs::read_dir(os(&c.dir)) {
            for f in files.flatten() {
                if let Ok(m) = std::fs::metadata(f.path()) {
                    c.bytes = c.bytes.wrapping_add(m.len());
                    if *glib::path_bytes(std::path::Path::new(&f.file_name())) == *STAMP_FILE {
                        c.used = mtime_of(&m);
                    }
                }
            }
        }
        total = total.wrapping_add(c.bytes);
        copies.push(c);
    }
    copies.sort_by_key(|c| c.used);
    let mut removed = 0;
    for c in &copies {
        if total <= max_bytes {
            break;
        }
        if busy_now(&c.dir) {
            continue; // being made: kept
        }
        remove_copy(&c.dir);
        total = total.wrapping_sub(c.bytes);
        removed += 1;
    }
    removed
}
