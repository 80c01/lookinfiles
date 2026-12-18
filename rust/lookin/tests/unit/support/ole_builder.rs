//! Builds small OLE2 compound files in memory (version 3, 512 byte
//! sectors): streams under the root or in storages ("Dir/Stream"), short
//! ones in the mini stream. The sibling trees are degenerate (right links
//! only), which readers must accept: tests/ole_builder.h.

use glib::ffi::{g_bytes_new, GBytes};

pub const OB_END: u32 = 0xFFFFFFFE;
pub const OB_FREE: u32 = 0xFFFFFFFF;
pub const OB_FATSECT: u32 = 0xFFFFFFFD;
pub const OB_NONE: u32 = 0xFFFFFFFF;

struct ObEntry {
    name: String,
    parent: i32, // index of the parent entry (0: root)
    kind: u8,    // 1 storage, 2 stream, 5 root
    data: Vec<u8>,
    start: u32,
    child: u32,
    right: u32,
}

pub struct OleBuilder {
    entries: Vec<ObEntry>,
}

/// ob_put16: v little-endian in p[0..2]
pub fn ob_put16(p: &mut [u8], v: u32) {
    p[0] = v as u8;
    p[1] = (v >> 8) as u8;
}

/// ob_put32: v little-endian in p[0..4]
pub fn ob_put32(p: &mut [u8], v: u32) {
    p[..4].copy_from_slice(&v.to_le_bytes());
}

impl Default for OleBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl OleBuilder {
    pub fn new() -> Self {
        let root = ObEntry { name: "Root Entry".into(), parent: -1, kind: 5, data: Vec::new(), start: 0, child: 0, right: 0 };
        OleBuilder { entries: vec![root] }
    }

    fn find(&self, name: &str, parent: i32) -> Option<usize> {
        (1..self.entries.len()).find(|&i| self.entries[i].parent == parent && self.entries[i].name == name)
    }

    /// Add a stream at path ("Stream" or "Storage/Stream"), creating storages
    pub fn add(&mut self, path: &str, data: &[u8]) {
        let parts: Vec<&str> = path.split('/').collect();
        let mut parent = 0i32;
        for part in &parts[..parts.len() - 1] {
            let s = match self.find(part, parent) {
                Some(s) => s,
                None => {
                    self.entries.push(ObEntry { name: part.to_string(), parent, kind: 1, data: Vec::new(), start: 0, child: 0, right: 0 });
                    self.entries.len() - 1
                }
            };
            parent = s as i32;
        }
        let name = parts[parts.len() - 1].to_string();
        self.entries.push(ObEntry { name, parent, kind: 2, data: data.to_vec(), start: 0, child: 0, right: 0 });
    }

    /// The compound file, as bytes
    pub fn finish_vec(mut self) -> Vec<u8> {
        let n_entries = self.entries.len();
        // Sibling chains (right links) and first children
        for e in &mut self.entries {
            e.child = OB_NONE;
            e.right = OB_NONE;
        }
        for i in (1..n_entries).rev() {
            let p = self.entries[i].parent as usize;
            self.entries[i].right = self.entries[p].child;
            self.entries[p].child = i as u32;
        }
        // Mini stream (streams < 4096 bytes) and regular streams
        let mut mini: Vec<u8> = Vec::new();
        let mut minifat: Vec<u32> = Vec::new();
        let mut n_regular_sectors = 0u32;
        for e in self.entries.iter_mut().skip(1) {
            if e.kind != 2 {
                continue;
            }
            let len = e.data.len();
            if len < 4096 {
                let first = (mini.len() / 64) as u32;
                let count = len.div_ceil(64) as u32;
                e.start = if len > 0 { first } else { OB_END };
                mini.extend_from_slice(&e.data);
                while mini.len() % 64 != 0 {
                    mini.push(0);
                }
                for k in 0..count {
                    minifat.push(if k + 1 < count { first + k + 1 } else { OB_END });
                }
            } else {
                n_regular_sectors += len.div_ceil(512) as u32;
            }
        }
        let n_dir = (n_entries as u32 * 128).div_ceil(512);
        let n_minifat = (minifat.len() as u32 * 4).div_ceil(512);
        let n_mini = (mini.len() as u32).div_ceil(512);
        let content = n_dir + n_minifat + n_mini + n_regular_sectors;
        let mut n_fat = 1u32;
        while n_fat * 128 < n_fat + content {
            n_fat += 1;
        }
        let total = n_fat + content;
        let mut fat = vec![OB_FREE; (n_fat * 128) as usize];
        for f in fat.iter_mut().take(n_fat as usize) {
            *f = OB_FATSECT;
        }
        let mut next = n_fat;
        // Chains of consecutive sectors
        let chain = |fat: &mut Vec<u32>, first: u32, count: u32| {
            for k in 0..count {
                fat[(first + k) as usize] = if k + 1 < count { first + k + 1 } else { OB_END };
            }
        };
        let dir_start = next;
        chain(&mut fat, dir_start, n_dir);
        next += n_dir;
        let minifat_start = if n_minifat > 0 { next } else { OB_END };
        chain(&mut fat, next, n_minifat);
        next += n_minifat;
        let mini_start = if n_mini > 0 { next } else { OB_END };
        chain(&mut fat, next, n_mini);
        next += n_mini;
        self.entries[0].start = mini_start;
        for e in self.entries.iter_mut().skip(1) {
            let len = if e.kind == 2 { e.data.len() } else { 0 };
            if e.kind != 2 || len < 4096 {
                continue;
            }
            let count = len.div_ceil(512) as u32;
            e.start = next;
            chain(&mut fat, next, count);
            next += count;
        }
        let mut out = vec![0u8; ((total + 1) * 512) as usize];
        {
            let h = &mut out[..512];
            h[..8].copy_from_slice(b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1");
            ob_put16(&mut h[0x18..], 0x3E);
            ob_put16(&mut h[0x1A..], 3);
            ob_put16(&mut h[0x1C..], 0xFFFE);
            ob_put16(&mut h[0x1E..], 9);
            ob_put16(&mut h[0x20..], 6);
            ob_put32(&mut h[0x2C..], n_fat);
            ob_put32(&mut h[0x30..], dir_start);
            ob_put32(&mut h[0x38..], 4096);
            ob_put32(&mut h[0x3C..], minifat_start);
            ob_put32(&mut h[0x40..], n_minifat);
            ob_put32(&mut h[0x44..], OB_END);
            ob_put32(&mut h[0x48..], 0);
            for i in 0..109u32 {
                ob_put32(&mut h[(0x4C + i * 4) as usize..], if i < n_fat { i } else { OB_FREE });
            }
        }
        let sector = |s: u32| ((s as usize) + 1) * 512;
        for (i, &f) in fat.iter().enumerate() {
            let at = sector(i as u32 / 128) + (i % 128) * 4;
            ob_put32(&mut out[at..], f);
        }
        let mini_len = mini.len() as u32;
        for (i, e) in self.entries.iter().enumerate() {
            let d = &mut out[sector(dir_start) + i * 128..];
            let w: Vec<u16> = e.name.encode_utf16().collect();
            let n16 = w.len();
            for (k, &c) in w.iter().enumerate().take(31) {
                ob_put16(&mut d[k * 2..], c as u32);
            }
            ob_put16(&mut d[0x40..], ((n16.min(31) + 1) * 2) as u32);
            d[0x42] = e.kind;
            d[0x43] = 1; // black
            ob_put32(&mut d[0x44..], OB_NONE);
            ob_put32(&mut d[0x48..], e.right);
            ob_put32(&mut d[0x4C..], e.child);
            ob_put32(&mut d[0x74..], if e.kind == 1 { 0 } else { e.start });
            ob_put32(&mut d[0x78..], if e.kind == 2 { e.data.len() as u32 } else if e.kind == 5 { mini_len } else { 0 });
        }
        for (i, &m) in minifat.iter().enumerate() {
            let at = sector(minifat_start + i as u32 / 128) + (i % 128) * 4;
            ob_put32(&mut out[at..], m);
        }
        for i in minifat.len()..(n_minifat * 128) as usize {
            let at = sector(minifat_start + i as u32 / 128) + (i % 128) * 4;
            ob_put32(&mut out[at..], OB_FREE);
        }
        if n_mini > 0 {
            let at = sector(mini_start);
            out[at..at + mini.len()].copy_from_slice(&mini);
        }
        for e in self.entries.iter().skip(1) {
            let len = if e.kind == 2 { e.data.len() } else { 0 };
            if e.kind == 2 && len >= 4096 {
                let at = sector(e.start);
                out[at..at + len].copy_from_slice(&e.data);
            }
        }
        out
    }

    /// The compound file as GBytes (the caller unrefs them)
    pub fn finish(self) -> *mut GBytes {
        let v = self.finish_vec();
        // SAFETY: the bytes are copied
        unsafe { g_bytes_new(v.as_ptr().cast(), v.len()) }
    }
}

// --- The C-shaped calls of the readers not moved to the safe API yet ---

use lookin::office::ole_reader::OleReader;
use std::ffi::{c_char, c_void, CStr};

/// A reader of the bytes as a pointer (free with ole_free()), NULL with the
/// error set when they are not a compound file
///
/// # Safety
/// `b` is a GBytes; `error` NULL or a GError location.
pub unsafe fn ole_new_from_bytes(b: *mut GBytes, error: *mut *mut c_void) -> *mut OleReader {
    use glib::translate::from_glib_none;
    let bytes: glib::Bytes = from_glib_none(b);
    ole_result(OleReader::from_bytes(&bytes), error)
}

/// The reader of a file as a pointer (free with ole_free())
///
/// # Safety
/// `path` is a C string; `error` NULL or a GError location.
pub unsafe fn ole_open(path: *const c_char, error: *mut *mut c_void) -> *mut OleReader {
    ole_result(OleReader::open(CStr::from_ptr(path)), error)
}

fn ole_result(r: Result<OleReader, glib::Error>, error: *mut *mut c_void) -> *mut OleReader {
    match r {
        Ok(ole) => Box::into_raw(Box::new(ole)),
        Err(e) => {
            use glib::translate::IntoGlibPtr;
            if !error.is_null() {
                // SAFETY: a GError location
                unsafe { *error = IntoGlibPtr::<*mut glib::ffi::GError>::into_glib_ptr(e).cast() };
            }
            std::ptr::null_mut()
        }
    }
}

/// # Safety
/// `ole` is NULL or of ole_new_from_bytes() / ole_open(), freed once.
pub unsafe fn ole_free(ole: *mut OleReader) {
    if !ole.is_null() {
        drop(Box::from_raw(ole));
    }
}

/// A stream as GBytes, NULL when it cannot be read
///
/// # Safety
/// `ole` is a reader of ole_open(); `path` a C string.
pub unsafe fn ole_read(ole: *mut OleReader, path: *const c_char, max_size: usize) -> *mut GBytes {
    match (*ole).read(CStr::from_ptr(path).to_bytes(), max_size) {
        Ok(d) => g_bytes_new(d.as_ptr().cast(), d.len()),
        Err(_) => std::ptr::null_mut(),
    }
}
