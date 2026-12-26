//! Cache of the last previews built (preview/preview_cache.rs)
//!
//! The caches hold a few dozen entries: a list in use order, searched
//! from its start, is faster than a hash table at that size.

#![forbid(unsafe_code)]

use crate::glib;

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
        let secs = m
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs() as i64);
        Some(FileStamp { size: m.len() as i64, mtime_ns: secs * 1_000_000_000, inode: 0 })
    }
}

struct Entry<V> {
    key: Vec<u8>,
    stamp: FileStamp,
    value: V,
    bytes: usize,
}

/// The last values built, by key, with the stamp of their file: at most
/// max_entries of them and max_bytes in all (the least recently used go
/// first; a value goes when it is dropped)
pub struct PreviewCache<V> {
    order: Vec<Entry<V>>, // most recently used first
    max_entries: usize,
    max_bytes: usize,
    bytes: usize,
}

impl<V> PreviewCache<V> {
    pub fn new(max_entries: usize, max_bytes: usize) -> Self {
        PreviewCache { order: Vec::new(), max_entries: max_entries.max(1), max_bytes, bytes: 0 }
    }

    fn position(&self, key: &[u8]) -> Option<usize> {
        self.order.iter().position(|e| e.key == key)
    }

    fn drop_at(&mut self, i: usize) {
        let e = self.order.remove(i);
        self.bytes -= e.bytes;
    }

    /// The value of key with the stamp it was given with, now the most
    /// recently used
    pub fn lookup(&mut self, key: &[u8]) -> Option<(&mut V, FileStamp)> {
        let i = self.position(key)?;
        let e = self.order.remove(i);
        self.order.insert(0, e);
        let e = &mut self.order[0];
        Some((&mut e.value, e.stamp))
    }

    /// Keep value (of the given size) for key, in place of the one it had;
    /// a value larger than the cache is dropped at once
    pub fn insert(&mut self, key: &[u8], stamp: FileStamp, value: V, bytes: usize) {
        self.remove(key);
        if bytes > self.max_bytes {
            return;
        }
        self.order.insert(0, Entry { key: key.to_vec(), stamp, value, bytes });
        self.bytes += bytes;
        while self.order.len() > self.max_entries || self.bytes > self.max_bytes {
            self.drop_at(self.order.len() - 1);
        }
    }

    pub fn remove(&mut self, key: &[u8]) {
        if let Some(i) = self.position(key) {
            self.drop_at(i);
        }
    }

    /// The number of values kept
    pub fn count(&self) -> usize {
        self.order.len()
    }

    /// Their size
    pub fn bytes(&self) -> usize {
        self.bytes
    }
}
