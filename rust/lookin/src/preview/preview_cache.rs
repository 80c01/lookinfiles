//! Cache of the last previews built (src/preview/preview_cache.h)
//!
//! The caches hold a few dozen entries: a list in use order, searched
//! from its start, is faster than a hash table at that size.

use crate::glib::{self, cstr, GDestroyNotify, Gboolean};
use std::ffi::{c_char, c_uint, c_void};

/// FileStamp: what identifies a file's version
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FileStamp {
    pub size: i64,
    pub mtime_ns: i64,
    pub inode: u64,
}

/// The stamp of the file at path (symlinks followed)
pub fn stamp_of(path: &[u8]) -> Option<FileStamp> {
    let m = std::fs::metadata(glib::path_from_bytes(path)).ok()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Some(FileStamp { size: m.size() as i64, mtime_ns: m.mtime() * 1_000_000_000 + m.mtime_nsec(), inode: m.ino() })
    }
    #[cfg(not(unix))]
    {
        // Seconds only and no inode, as g_stat() gives them on Windows
        let secs = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64);
        Some(FileStamp { size: m.len() as i64, mtime_ns: secs * 1_000_000_000, inode: 0 })
    }
}

/// # Safety
/// `path` is NULL or a C string; `stamp` is valid.
#[no_mangle]
pub unsafe extern "C" fn file_stamp_read(path: *const c_char, stamp: *mut FileStamp) -> Gboolean {
    match cstr(path).and_then(stamp_of) {
        Some(s) => {
            *stamp = s;
            1
        }
        None => 0,
    }
}

/// # Safety
/// `a` and `b` are valid.
#[no_mangle]
pub unsafe extern "C" fn file_stamp_equal(a: *const FileStamp, b: *const FileStamp) -> Gboolean {
    (*a == *b) as Gboolean
}

struct Entry {
    key: Vec<u8>,
    stamp: FileStamp,
    value: *mut c_void,
    bytes: usize,
}

/// PreviewCache (opaque to C)
pub struct PreviewCache {
    order: Vec<Entry>, // most recently used first
    max_entries: usize,
    max_bytes: usize,
    bytes: usize,
    free_value: Option<GDestroyNotify>,
}

impl PreviewCache {
    fn free(&self, value: *mut c_void) {
        if let (Some(free), false) = (self.free_value, value.is_null()) {
            // SAFETY: the value was given with this function to free it
            unsafe { free(value) }
        }
    }

    fn position(&self, key: &[u8]) -> Option<usize> {
        self.order.iter().position(|e| e.key == key)
    }

    fn drop_at(&mut self, i: usize) {
        let e = self.order.remove(i);
        self.bytes -= e.bytes;
        self.free(e.value);
    }

    fn remove(&mut self, key: &[u8]) {
        if let Some(i) = self.position(key) {
            self.drop_at(i);
        }
    }
}

impl Drop for PreviewCache {
    fn drop(&mut self) {
        while !self.order.is_empty() {
            self.drop_at(0);
        }
    }
}

#[no_mangle]
pub extern "C" fn preview_cache_new(max_entries: c_uint, max_bytes: usize, free_value: Option<GDestroyNotify>) -> *mut PreviewCache {
    Box::into_raw(Box::new(PreviewCache { order: Vec::new(), max_entries: max_entries.max(1) as usize, max_bytes, bytes: 0, free_value }))
}

/// # Safety
/// `cache` is NULL or from preview_cache_new().
#[no_mangle]
pub unsafe extern "C" fn preview_cache_free(cache: *mut PreviewCache) {
    if !cache.is_null() {
        drop(Box::from_raw(cache));
    }
}

/// # Safety
/// `cache` is a cache; `key` is NULL or a C string; `stamp` is NULL or valid.
#[no_mangle]
pub unsafe extern "C" fn preview_cache_lookup(cache: *mut PreviewCache, key: *const c_char, stamp: *mut FileStamp) -> *mut c_void {
    let cache = &mut *cache;
    let Some(i) = cstr(key).and_then(|k| cache.position(k)) else { return std::ptr::null_mut() };
    let e = cache.order.remove(i);
    cache.order.insert(0, e);
    let e = &cache.order[0];
    if !stamp.is_null() {
        *stamp = e.stamp;
    }
    e.value
}

/// # Safety
/// `cache` is a cache; `key` is a C string; `stamp` is valid.
#[no_mangle]
pub unsafe extern "C" fn preview_cache_insert(cache: *mut PreviewCache, key: *const c_char, stamp: *const FileStamp, value: *mut c_void, bytes: usize) {
    let cache = &mut *cache;
    let key = cstr(key).unwrap_or_default();
    cache.remove(key);
    if bytes > cache.max_bytes {
        cache.free(value);
        return;
    }
    cache.order.insert(0, Entry { key: key.to_vec(), stamp: *stamp, value, bytes });
    cache.bytes += bytes;
    while cache.order.len() > cache.max_entries || cache.bytes > cache.max_bytes {
        cache.drop_at(cache.order.len() - 1);
    }
}

/// # Safety
/// `cache` is a cache; `key` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn preview_cache_remove(cache: *mut PreviewCache, key: *const c_char) {
    if let Some(k) = cstr(key) {
        (*cache).remove(k);
    }
}

/// # Safety
/// `cache` is a cache.
#[no_mangle]
pub unsafe extern "C" fn preview_cache_count(cache: *const PreviewCache) -> c_uint {
    (*cache).order.len() as c_uint
}

/// # Safety
/// `cache` is a cache.
#[no_mangle]
pub unsafe extern "C" fn preview_cache_bytes(cache: *const PreviewCache) -> usize {
    (*cache).bytes
}
