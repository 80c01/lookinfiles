//! Read-only access to OLE2 compound files (src/office/ole_reader.h)

use crate::gettext::tr;
use crate::glib::{self, cstr, cstring, Gboolean};
use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::ptr::null_mut;

/// OleEntryType
pub const OLE_ENTRY_STORAGE: c_int = 1;
pub const OLE_ENTRY_STREAM: c_int = 2;

const MAGIC: &[u8; 8] = b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1";
const FREESECT: u32 = 0xFFFF_FFFF;
const ENDOFCHAIN: u32 = 0xFFFF_FFFE;
const NOSTREAM: u32 = 0xFFFF_FFFF;
const MAX_DIR_ENTRIES: usize = 65536;
const MAX_DEPTH: c_int = 32;
// OleEntryType
const STORAGE: u8 = 1;
const STREAM: u8 = 2;
const ROOT: u8 = 5;
// GIOErrorEnum
use gtk4::gio::ffi::G_IO_ERROR_NOT_FOUND as IO_ERROR_NOT_FOUND;
use gtk4::gio::ffi::G_IO_ERROR_IS_DIRECTORY as IO_ERROR_IS_DIRECTORY;
use gtk4::gio::ffi::G_IO_ERROR_NO_SPACE as IO_ERROR_NO_SPACE;
use gtk4::gio::ffi::G_IO_ERROR_INVALID_DATA as IO_ERROR_INVALID_DATA;

extern "C" {
    fn g_io_error_quark() -> u32;
    fn g_set_error_literal(error: *mut *mut c_void, domain: u32, code: c_int, message: *const c_char);
    fn g_mapped_file_new(filename: *const c_char, writable: Gboolean, error: *mut *mut c_void) -> *mut c_void;
    fn g_mapped_file_get_contents(file: *mut c_void) -> *const u8;
    fn g_mapped_file_get_length(file: *mut c_void) -> usize;
    fn g_mapped_file_unref(file: *mut c_void);
    fn g_bytes_ref(bytes: *mut c_void) -> *mut c_void;
    fn g_bytes_unref(bytes: *mut c_void);
    fn g_bytes_get_data(bytes: *mut c_void, size: *mut usize) -> *const c_void;
    fn g_bytes_new_from_bytes(bytes: *mut c_void, offset: usize, length: usize) -> *mut c_void;
    fn g_format_size(size: u64) -> *mut c_char;
}

/// OleEntryInfo
#[repr(C)]
pub struct OleEntryInfo {
    pub name: *const c_char,
    pub path: *const c_char,
    pub type_: c_int,
    pub size: u64,
    pub depth: c_int,
}

struct DirEntry {
    name: CString,
    path: Option<CString>,
    type_: u8,
    left: u32,
    right: u32,
    child: u32,
    start: u32,
    size: u64,
    clsid: [u8; 16],
    depth: c_int,
}

/// OleReader (opaque to C)
pub struct OleReader {
    data: *mut c_void,
    map: *mut c_void,
    buf: *const u8,
    len: usize,
    shift: u32,
    ssz: usize,
    n_sectors: u32,
    mini_cutoff: u32,
    fat: Vec<u32>,
    minifat: Vec<u32>,
    dir: Vec<DirEntry>,
    /// Indexes of dir in tree order, the root left out
    order: Vec<u32>,
    ministream: Option<Vec<u8>>,
}

impl Drop for OleReader {
    fn drop(&mut self) {
        // SAFETY: the references this reader holds
        unsafe {
            if !self.map.is_null() {
                g_mapped_file_unref(self.map);
            }
            if !self.data.is_null() {
                g_bytes_unref(self.data);
            }
        }
    }
}

const MINI_SHIFT: u32 = 6;

fn u16le(p: &[u8]) -> u16 {
    u16::from_le_bytes([p[0], p[1]])
}

fn u32le(p: &[u8]) -> u32 {
    u32::from_le_bytes([p[0], p[1], p[2], p[3]])
}

unsafe fn set_error(error: *mut *mut c_void, code: c_int, message: &[u8]) {
    g_set_error_literal(error, g_io_error_quark(), code, cstring(message).as_ptr());
}

/// "damaged compound file: <what>"
unsafe fn fail(error: *mut *mut c_void, what: &CStr) {
    let m = glib::g_strdup_printf(tr("damaged compound file: %s").as_ptr(), what.as_ptr());
    g_set_error_literal(error, g_io_error_quark(), IO_ERROR_INVALID_DATA, m);
    glib::g_free(m.cast());
}

/// A set of sector numbers, as the bit arrays of the C
struct Seen(Vec<u8>);

impl Seen {
    fn new(n: u32) -> Self {
        Seen(vec![0; n as usize / 8 + 1])
    }

    /// Whether s was there, then marks it
    fn check(&mut self, s: u32) -> bool {
        let (byte, bit) = (s as usize / 8, 1u8 << (s % 8));
        let was = self.0[byte] & bit != 0;
        self.0[byte] |= bit;
        was
    }
}

impl OleReader {
    fn buf(&self) -> &[u8] {
        if self.len == 0 {
            &[]
        } else {
            // SAFETY: the mapped file or the bytes, held by the reader
            unsafe { std::slice::from_raw_parts(self.buf, self.len) }
        }
    }

    /// Sector s, None when it is outside the file
    fn sector(&self, s: u32) -> Option<&[u8]> {
        if s >= self.n_sectors {
            return None;
        }
        let off = (s as usize + 1) << self.shift;
        self.buf().get(off..off.checked_add(self.ssz)?)
    }

    /// Bytes of a regular chain, at most limit bytes (None when damaged)
    unsafe fn read_chain(&self, start: u32, limit: usize, error: *mut *mut c_void) -> Option<Vec<u8>> {
        let mut out = Vec::new();
        let mut seen = Seen::new(self.fat.len() as u32);
        let mut s = start;
        while s != ENDOFCHAIN && out.len() < limit {
            let p = if (s as usize) < self.fat.len() { self.sector(s) } else { None };
            let Some(p) = p else {
                fail(error, &tr("sector out of range"));
                return None;
            };
            if seen.check(s) {
                fail(error, &tr("loop in a sector chain"));
                return None;
            }
            out.extend_from_slice(&p[..self.ssz.min(limit - out.len())]);
            s = self.fat[s as usize];
        }
        Some(out)
    }

    unsafe fn load_fat(&mut self, h: &[u8], error: *mut *mut c_void) -> bool {
        let n_fat_sectors = u32le(&h[0x2C..]);
        let difat_start = u32le(&h[0x44..]);
        let n_difat = u32le(&h[0x48..]);
        if n_fat_sectors == 0 || n_fat_sectors > self.n_sectors {
            fail(error, &tr("bad FAT size"));
            return false;
        }
        let per = (self.ssz / 4) as u32;
        let mut fat_sectors: Vec<u32> = Vec::with_capacity(n_fat_sectors as usize);
        for i in 0..109 {
            if fat_sectors.len() >= n_fat_sectors as usize {
                break;
            }
            fat_sectors.push(u32le(&h[0x4C + i * 4..]));
        }
        let mut d = difat_start;
        let mut i = 0;
        while i < n_difat && fat_sectors.len() < n_fat_sectors as usize {
            let Some(p) = self.sector(d) else {
                fail(error, &tr("DIFAT sector out of range"));
                return false;
            };
            for j in 0..per as usize - 1 {
                if fat_sectors.len() >= n_fat_sectors as usize {
                    break;
                }
                fat_sectors.push(u32le(&p[j * 4..]));
            }
            d = u32le(&p[(per as usize - 1) * 4..]);
            i += 1;
        }
        if fat_sectors.len() < n_fat_sectors as usize {
            fail(error, &tr("incomplete DIFAT"));
            return false;
        }
        let mut fat = Vec::with_capacity(n_fat_sectors.wrapping_mul(per) as usize);
        for &fs in &fat_sectors {
            let Some(p) = self.sector(fs) else {
                fail(error, &tr("FAT sector out of range"));
                return false;
            };
            fat.extend((0..per as usize).map(|j| u32le(&p[j * 4..])));
        }
        self.fat = fat;
        true
    }

    unsafe fn load_dir(&mut self, start: u32, error: *mut *mut c_void) -> bool {
        let Some(raw) = self.read_chain(start, MAX_DIR_ENTRIES * 128, error) else { return false };
        let n = raw.len() / 128;
        if n == 0 {
            fail(error, &tr("empty directory"));
            return false;
        }
        self.dir = raw
            .chunks_exact(128)
            .map(|e| {
                let mut size = u32le(&e[0x78..]) as u64;
                if self.shift == 12 {
                    size |= (u32le(&e[0x7C..]) as u64) << 32;
                }
                let mut clsid = [0u8; 16];
                clsid.copy_from_slice(&e[0x50..0x60]);
                DirEntry {
                    name: utf16_name(e, u16le(&e[0x40..])),
                    path: None,
                    type_: e[0x42],
                    left: u32le(&e[0x44..]),
                    right: u32le(&e[0x48..]),
                    child: u32le(&e[0x4C..]),
                    start: u32le(&e[0x74..]),
                    size,
                    clsid,
                    depth: 0,
                }
            })
            .collect();
        if self.dir[0].type_ != ROOT {
            fail(error, &tr("no root entry"));
            return false;
        }
        true
    }

    /// Children of a storage (the nodes of its sibling tree), sorted by name
    fn children_of(&self, child: u32, seen: &mut [bool]) -> Vec<u32> {
        let mut out = Vec::new();
        let mut stack = Vec::new();
        if child != NOSTREAM {
            stack.push(child);
        }
        while let Some(i) = stack.pop() {
            if i as usize >= self.dir.len() || seen[i as usize] {
                continue; // out of range or loop
            }
            seen[i as usize] = true;
            let d = &self.dir[i as usize];
            if d.type_ == STORAGE || d.type_ == STREAM {
                out.push(i);
            }
            if d.left != NOSTREAM {
                stack.push(d.left);
            }
            if d.right != NOSTREAM {
                stack.push(d.right);
            }
        }
        out.sort_by(|&a, &b| ascii_casecmp(self.dir[a as usize].name.as_bytes(), self.dir[b as usize].name.as_bytes()));
        out
    }

    fn walk(&mut self, child: u32, prefix: Option<CString>, depth: c_int, seen: &mut [bool]) {
        if depth > MAX_DEPTH {
            return;
        }
        for i in self.children_of(child, seen) {
            let d = &mut self.dir[i as usize];
            let path = match &prefix {
                Some(p) => cstring(&[p.as_bytes(), b"/", d.name.as_bytes()].concat()),
                None => d.name.clone(),
            };
            d.path = Some(path.clone());
            d.depth = depth;
            self.order.push(i);
            let (type_, kid) = (d.type_, d.child);
            if type_ == STORAGE {
                self.walk(kid, Some(path), depth + 1, seen);
            }
        }
    }

    fn entry(&self, i: c_uint) -> Option<&DirEntry> {
        self.order.get(i as usize).map(|&k| &self.dir[k as usize])
    }

    fn find(&self, path: &[u8]) -> Option<usize> {
        self.order.iter().position(|&k| self.dir[k as usize].path.as_ref().is_some_and(|p| ascii_casecmp(p.as_bytes(), path).is_eq()))
    }
}

/// g_ascii_strcasecmp()
fn ascii_casecmp(a: &[u8], b: &[u8]) -> std::cmp::Ordering {
    a.iter().map(u8::to_ascii_lowercase).cmp(b.iter().map(u8::to_ascii_lowercase))
}

/// The name of an entry: UTF-16LE of bytes bytes, its final NUL left out
fn utf16_name(p: &[u8], bytes: u16) -> CString {
    if !(2..=64).contains(&bytes) {
        return CString::default();
    }
    let n = bytes as usize / 2 - 1;
    let w: Vec<u16> = (0..n).map(|i| u16le(&p[i * 2..])).collect();
    // SAFETY: n UTF-16 units; GLib returns a new string or NULL
    let s = unsafe { glib::take(glib::g_utf16_to_utf8(w.as_ptr(), n as std::ffi::c_long, null_mut(), null_mut(), null_mut())) };
    let s = s.unwrap_or_else(|| w.iter().map(|&c| if c < 0x80 { c as u8 } else { b'?' }).collect());
    cstring(glib::until_nul(&s))
}

unsafe fn open_buffer(mut ole: Box<OleReader>, error: *mut *mut c_void) -> *mut OleReader {
    let buf = ole.buf();
    if buf.len() < 512 || &buf[..8] != MAGIC {
        set_error(error, IO_ERROR_INVALID_DATA, tr("not a compound file").as_bytes());
        return null_mut();
    }
    let h = buf[..512].to_vec();
    let shift = u16le(&h[0x1E..]) as u32;
    if u16le(&h[0x1C..]) != 0xFFFE || (shift != 9 && shift != 12) || u16le(&h[0x20..]) != 6 {
        fail(error, &tr("unsupported header"));
        return null_mut();
    }
    ole.shift = shift;
    ole.ssz = 1 << shift;
    ole.mini_cutoff = u32le(&h[0x38..]);
    if ole.mini_cutoff == 0 || ole.mini_cutoff > 0x10000 {
        ole.mini_cutoff = 4096;
    }
    ole.n_sectors = if ole.len <= ole.ssz { 0 } else { ((ole.len - 1) / ole.ssz).min(u32::MAX as usize - 1) as u32 };
    if !ole.load_fat(&h, error) || !ole.load_dir(u32le(&h[0x30..]), error) {
        return null_mut();
    }
    // Mini FAT
    let minifat_start = u32le(&h[0x3C..]);
    if minifat_start != ENDOFCHAIN && minifat_start != FREESECT {
        let Some(raw) = ole.read_chain(minifat_start, u32le(&h[0x40..]) as usize * ole.ssz, error) else { return null_mut() };
        ole.minifat = raw.chunks_exact(4).map(u32le).collect();
    }
    let mut seen = vec![false; ole.dir.len()];
    seen[0] = true;
    let child = ole.dir[0].child;
    ole.walk(child, None, 0, &mut seen);
    Box::into_raw(ole)
}

fn empty(data: *mut c_void, map: *mut c_void, buf: *const u8, len: usize) -> Box<OleReader> {
    Box::new(OleReader {
        data,
        map,
        buf,
        len,
        shift: 9,
        ssz: 512,
        n_sectors: 0,
        mini_cutoff: 4096,
        fat: Vec::new(),
        minifat: Vec::new(),
        dir: Vec::new(),
        order: Vec::new(),
        ministream: None,
    })
}

/// # Safety
/// `path` is a C string; `error` NULL or a GError location.
pub unsafe extern "C" fn ole_reader_open(path: *const c_char, error: *mut *mut c_void) -> *mut OleReader {
    let map = g_mapped_file_new(path, 0, error);
    if map.is_null() {
        return null_mut();
    }
    open_buffer(empty(null_mut(), map, g_mapped_file_get_contents(map), g_mapped_file_get_length(map)), error)
}

/// # Safety
/// `data` is a GBytes (a reference is kept); `error` NULL or a GError location.
pub unsafe extern "C" fn ole_reader_new_from_bytes(data: *mut c_void, error: *mut *mut c_void) -> *mut OleReader {
    let data = g_bytes_ref(data);
    let mut len = 0;
    let buf = g_bytes_get_data(data, &mut len);
    open_buffer(empty(data, null_mut(), buf.cast(), len), error)
}

/// # Safety
/// `ole` is NULL or from ole_reader_open() / ole_reader_new_from_bytes().
pub unsafe extern "C" fn ole_reader_free(ole: *mut OleReader) {
    if !ole.is_null() {
        drop(Box::from_raw(ole));
    }
}

/// # Safety
/// `ole` is NULL or an OleReader.
pub unsafe extern "C" fn ole_reader_get_n_entries(ole: *const OleReader) -> c_uint {
    ole.as_ref().map_or(0, |o| o.order.len() as c_uint)
}

/// # Safety
/// `ole` is NULL or an OleReader; `info` points to an OleEntryInfo.
pub unsafe extern "C" fn ole_reader_get_info(ole: *const OleReader, i: c_uint, info: *mut OleEntryInfo) -> Gboolean {
    let Some(d) = ole.as_ref().and_then(|o| o.entry(i)) else { return 0 };
    *info = OleEntryInfo {
        name: d.name.as_ptr(),
        path: d.path.as_ref().map_or(std::ptr::null(), |p| p.as_ptr()),
        type_: d.type_ as c_int,
        size: if d.type_ == STREAM { d.size } else { 0 },
        depth: d.depth,
    };
    1
}

/// # Safety
/// `ole` is NULL or an OleReader; `path` NULL or a C string.
pub unsafe extern "C" fn ole_reader_find(ole: *const OleReader, path: *const c_char) -> c_int {
    match (ole.as_ref(), cstr(path)) {
        (Some(o), Some(p)) => o.find(p).map_or(-1, |i| i as c_int),
        _ => -1,
    }
}

/// # Safety
/// As ole_reader_find().
pub unsafe extern "C" fn ole_reader_has(ole: *const OleReader, path: *const c_char) -> Gboolean {
    (ole_reader_find(ole, path) >= 0) as Gboolean
}

/// # Safety
/// `ole` is NULL or an OleReader.
pub unsafe extern "C" fn ole_reader_get_root_clsid(ole: *const OleReader) -> *const u8 {
    match ole.as_ref() {
        Some(o) if o.dir[0].clsid.iter().any(|&b| b != 0) => o.dir[0].clsid.as_ptr(),
        _ => std::ptr::null(),
    }
}

/// The bytes of a stream from the mini stream
unsafe fn read_mini(o: &mut OleReader, start: u32, size: usize, error: *mut *mut c_void) -> Option<Vec<u8>> {
    if o.ministream.is_none() {
        let (rs, rsize) = (o.dir[0].start, o.dir[0].size);
        o.ministream = Some(o.read_chain(rs, rsize.min(u32::MAX as u64) as usize, error)?);
    }
    let mini = o.ministream.as_deref().unwrap_or_default();
    let msz = 1usize << MINI_SHIFT;
    let mut out = Vec::with_capacity(size + 1);
    let mut seen = Seen::new(o.minifat.len() as u32);
    let mut s = start;
    while out.len() < size {
        let off = (s as usize) << MINI_SHIFT;
        if s == ENDOFCHAIN || s as usize >= o.minifat.len() || off + msz > mini.len() || seen.check(s) {
            fail(error, &tr("mini stream chain"));
            return None;
        }
        out.extend_from_slice(&mini[off..off + msz.min(size - out.len())]);
        s = o.minifat[s as usize];
    }
    Some(out)
}

/// # Safety
/// `ole` is NULL or an OleReader; `error` NULL or a GError location.
pub unsafe extern "C" fn ole_reader_read_entry(ole: *mut OleReader, i: c_uint, max_size: usize, error: *mut *mut c_void) -> *mut c_void {
    let Some(o) = ole.as_mut() else {
        set_error(error, IO_ERROR_NOT_FOUND, tr("no such stream").as_bytes());
        return null_mut();
    };
    let Some(d) = o.entry(i) else {
        set_error(error, IO_ERROR_NOT_FOUND, tr("no such stream").as_bytes());
        return null_mut();
    };
    if d.type_ != STREAM {
        let m = glib::g_strdup_printf(tr("%s is a storage").as_ptr(), d.name.as_ptr());
        g_set_error_literal(error, g_io_error_quark(), IO_ERROR_IS_DIRECTORY, m);
        glib::g_free(m.cast());
        return null_mut();
    }
    if d.size > max_size as u64 {
        let size = g_format_size(d.size);
        let m = glib::g_strdup_printf(tr("%1$s is too large (%2$s)").as_ptr(), d.name.as_ptr(), size);
        g_set_error_literal(error, g_io_error_quark(), IO_ERROR_NO_SPACE, m);
        glib::g_free(m.cast());
        glib::g_free(size.cast());
        return null_mut();
    }
    let (size, start) = (d.size as usize, d.start);
    let mut out = if size < o.mini_cutoff as usize {
        match read_mini(o, start, size, error) {
            Some(v) => v,
            None => return null_mut(),
        }
    } else {
        let Some(v) = o.read_chain(start, size, error) else { return null_mut() };
        if v.len() < size {
            fail(error, &tr("stream shorter than its size"));
            return null_mut();
        }
        v
    };
    out.push(0); // the NUL after the data, not counted
    let n = out.len();
    let p = glib::g_malloc(n) as *mut u8;
    std::ptr::copy_nonoverlapping(out.as_ptr(), p, n);
    let whole = glib::g_bytes_new_take(p.cast(), n);
    let bytes = g_bytes_new_from_bytes(whole, 0, size);
    g_bytes_unref(whole);
    bytes
}

/// # Safety
/// `ole` is NULL or an OleReader; `path` NULL or a C string; `error` NULL
/// or a GError location.
pub unsafe extern "C" fn ole_reader_read(ole: *mut OleReader, path: *const c_char, max_size: usize, error: *mut *mut c_void) -> *mut c_void {
    let i = ole_reader_find(ole, path);
    if i < 0 {
        let p = if path.is_null() { c"".as_ptr() } else { path };
        let m = glib::g_strdup_printf(tr("no stream %s").as_ptr(), p);
        g_set_error_literal(error, g_io_error_quark(), IO_ERROR_NOT_FOUND, m);
        glib::g_free(m.cast());
        return null_mut();
    }
    ole_reader_read_entry(ole, i as c_uint, max_size, error)
}
