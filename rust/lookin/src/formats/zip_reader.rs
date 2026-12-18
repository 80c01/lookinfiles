//! Read-only access to the entries of a ZIP archive (stored or deflated,
//! ZIP64 included, no encryption) (formats/zip_reader.rs)

use crate::gettext::tr;
use crate::glib::{self, cstr, io_error, Gboolean};
use ::gio::prelude::*;
use ::gio::IOErrorEnum;
use std::collections::HashMap;
use std::ffi::{c_char, c_uint, c_void, CStr, CString};
use std::ptr::null_mut;

const EOCD_SIZE: usize = 22; // end of central directory record
const EOCD_MAX_COMMENT: usize = 0xFFFF;
const ZIP64_LOCATOR_SIZE: usize = 20;
const ZIP64_EOCD_SIZE: usize = 56;
const CENTRAL_HEADER_SIZE: usize = 46;
const LOCAL_HEADER_SIZE: usize = 30;
const MAX_CENTRAL_DIR: u64 = 64 * 1024 * 1024;

const METHOD_STORED: u16 = 0;
const METHOD_DEFLATED: u16 = 8;
const FLAG_ENCRYPTED: u16 = 0x0001;

/// An error of the reader
pub type ZipError = ::glib::Error;

struct Entry {
    name: CString,
    flags: u16,
    method: u16,
    comp_size: u64,
    size: u64,
    local_offset: u64,
    dos_time: u16,
    dos_date: u16,
}

/// An archive open for reading
pub struct ZipReader {
    /// Seekable
    stream: ::gio::InputStream,
    archive_size: u64,
    /// In central directory order
    entries: Vec<Entry>,
    /// Name -> index in entries (first one wins)
    by_name: HashMap<Vec<u8>, usize>,
}

/// ZipEntryInfo (of the C-shaped zip_reader_get_info())
#[repr(C)]
pub struct ZipEntryInfo {
    pub(crate) name: *const c_char,
    pub(crate) size: u64,
    pub(crate) compressed_size: u64,
    pub(crate) method: u16,
    pub(crate) encrypted: Gboolean,
    pub(crate) is_dir: Gboolean,
    pub(crate) mtime: i64,
}

/// An entry of the archive
#[derive(Clone, Copy, Debug)]
pub struct ZipEntry<'a> {
    pub name: &'a CStr,
    pub size: u64,
    pub compressed_size: u64,
    pub method: u16,
    pub encrypted: bool,
    pub is_dir: bool,
    /// Unix time, -1 when the DOS date is not valid
    pub mtime: i64,
}

fn u16_at(p: &[u8], i: usize) -> u16 {
    u16::from_le_bytes([p[i], p[i + 1]])
}

fn u32_at(p: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([p[i], p[i + 1], p[i + 2], p[i + 3]])
}

fn u64_at(p: &[u8], i: usize) -> u64 {
    u32_at(p, i) as u64 | (u32_at(p, i + 4) as u64) << 32
}

/// "Not a valid ZIP archive: what"
fn invalid(what: CString) -> ZipError {
    io_error(IOErrorEnum::InvalidData, &glib::printf_s(&tr("Not a valid ZIP archive: %s"), what.as_bytes()))
}

impl ZipReader {
    /// Read exactly buf.len() bytes at offset
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<(), ZipError> {
        let len = buf.len() as u64;
        if offset > self.archive_size || len > self.archive_size - offset {
            return Err(invalid(tr("data past the end of the file")));
        }
        let seekable = self.stream.dynamic_cast_ref::<::gio::Seekable>().ok_or_else(|| invalid(tr("truncated file")))?;
        seekable.seek(offset as i64, ::glib::SeekType::Set, None::<&::gio::Cancellable>)?;
        let (got, partial) = self.stream.read_all(&mut *buf, None::<&::gio::Cancellable>)?;
        if let Some(e) = partial {
            return Err(e);
        }
        if got != buf.len() {
            return Err(invalid(tr("truncated file")));
        }
        Ok(())
    }

    /// Offset and size of the central directory, and its number of entries
    fn find_central_dir(&self) -> Result<(u64, u64, u64), ZipError> {
        let tail_len = self.archive_size.min((EOCD_SIZE + EOCD_MAX_COMMENT) as u64) as usize;
        if tail_len < EOCD_SIZE {
            return Err(invalid(tr("file too short")));
        }
        let tail_start = self.archive_size - tail_len as u64;
        let mut tail = vec![0u8; tail_len];
        self.read_at(tail_start, &mut tail)?;
        // The record is at the end, followed by a comment of the length it gives
        let mut found = None;
        for i in (0..=tail_len - EOCD_SIZE).rev() {
            if &tail[i..i + 4] == b"PK\x05\x06" {
                if i + EOCD_SIZE + u16_at(&tail, i + 20) as usize == tail_len {
                    found = Some(i);
                    break;
                }
                // Tolerate trailing junk if nothing better
                found = found.or(Some(i));
            }
        }
        let Some(found) = found else {
            return Err(invalid(tr("no end of central directory")));
        };
        let eocd = &tail[found..];
        let eocd_pos = tail_start + found as u64;
        let mut n_entries = u16_at(eocd, 10) as u64;
        let mut cd_size = u32_at(eocd, 12) as u64;
        let mut cd_offset = u32_at(eocd, 16) as u64;
        if n_entries == 0xFFFF || cd_size == 0xFFFF_FFFF || cd_offset == 0xFFFF_FFFF {
            let mut loc = [0u8; ZIP64_LOCATOR_SIZE];
            let mut rec = [0u8; ZIP64_EOCD_SIZE];
            if eocd_pos < ZIP64_LOCATOR_SIZE as u64 || self.read_at(eocd_pos - ZIP64_LOCATOR_SIZE as u64, &mut loc).is_err() || &loc[..4] != b"PK\x06\x07" {
                return Err(invalid(tr("missing ZIP64 locator")));
            }
            self.read_at(u64_at(&loc, 8), &mut rec)?;
            if &rec[..4] != b"PK\x06\x06" {
                return Err(invalid(tr("bad ZIP64 end of central directory")));
            }
            n_entries = u64_at(&rec, 32);
            cd_size = u64_at(&rec, 40);
            cd_offset = u64_at(&rec, 48);
        }
        if cd_offset > self.archive_size || cd_size > self.archive_size - cd_offset {
            return Err(invalid(tr("central directory past the end of the file")));
        }
        if cd_size > MAX_CENTRAL_DIR || n_entries > cd_size / CENTRAL_HEADER_SIZE as u64 {
            return Err(invalid(tr("central directory too large")));
        }
        Ok((cd_offset, cd_size, n_entries))
    }

    fn read_central_dir(&mut self) -> Result<(), ZipError> {
        let (cd_offset, cd_size, n_entries) = self.find_central_dir()?;
        let mut cd = vec![0u8; cd_size as usize];
        self.read_at(cd_offset, &mut cd)?;
        let mut pos = 0;
        for _ in 0..n_entries {
            if pos + CENTRAL_HEADER_SIZE > cd.len() || &cd[pos..pos + 4] != b"PK\x01\x02" {
                return Err(invalid(tr("damaged central directory")));
            }
            let h = &cd[pos..];
            let name_len = u16_at(h, 28) as usize;
            let extra_len = u16_at(h, 30) as usize;
            let comment_len = u16_at(h, 32) as usize;
            let total = CENTRAL_HEADER_SIZE + name_len + extra_len + comment_len;
            if pos + total > cd.len() {
                return Err(invalid(tr("damaged central directory")));
            }
            let name = glib::make_valid(&h[CENTRAL_HEADER_SIZE..CENTRAL_HEADER_SIZE + name_len]);
            let mut e = Entry {
                name: glib::cstring(&name),
                flags: u16_at(h, 8),
                method: u16_at(h, 10),
                comp_size: u32_at(h, 20) as u64,
                size: u32_at(h, 24) as u64,
                local_offset: u32_at(h, 42) as u64,
                dos_time: u16_at(h, 12),
                dos_date: u16_at(h, 14),
            };
            let extra = &h[CENTRAL_HEADER_SIZE + name_len..CENTRAL_HEADER_SIZE + name_len + extra_len];
            apply_zip64_extra(&mut e, extra);
            self.by_name.entry(name).or_insert(self.entries.len());
            self.entries.push(e);
            pos += total;
        }
        Ok(())
    }

    fn lookup(&self, name: &[u8]) -> Option<&Entry> {
        self.by_name.get(name).map(|&i| &self.entries[i])
    }

    fn from_stream(stream: ::gio::InputStream) -> Result<ZipReader, ZipError> {
        let mut zip = ZipReader { stream, archive_size: 0, entries: Vec::new(), by_name: HashMap::new() };
        let not_seekable = || io_error(IOErrorEnum::NotSupported, tr("Stream is not seekable").to_bytes());
        let seekable = zip.stream.dynamic_cast_ref::<::gio::Seekable>().filter(|s| s.can_seek()).ok_or_else(not_seekable)?;
        seekable.seek(0, ::glib::SeekType::End, None::<&::gio::Cancellable>)?;
        zip.archive_size = seekable.tell() as u64;
        zip.read_central_dir()?;
        Ok(zip)
    }

    /// The archive at path
    pub fn open(path: &[u8]) -> Result<ZipReader, ZipError> {
        let stream = ::gio::File::for_path(glib::path_from_bytes(path)).read(None::<&::gio::Cancellable>)?;
        Self::from_stream(stream.upcast())
    }

    /// The archive in data (a reference is kept)
    pub fn from_bytes(data: &::glib::Bytes) -> Result<ZipReader, ZipError> {
        Self::from_stream(::gio::MemoryInputStream::from_bytes(data).upcast())
    }

    /// Its entries, in central directory order
    pub fn n_entries(&self) -> c_uint {
        self.entries.len() as c_uint
    }

    /// The name of entry i
    pub fn name(&self, i: c_uint) -> Option<&CStr> {
        self.entries.get(i as usize).map(|e| e.name.as_c_str())
    }

    /// Entry i
    pub fn info(&self, i: c_uint) -> Option<ZipEntry<'_>> {
        let e = self.entries.get(i as usize)?;
        // DOS date and time: local time, 2-second precision
        let year = 1980 + (e.dos_date >> 9) as i32;
        let month = ((e.dos_date >> 5) & 0x0F) as i32;
        let day = (e.dos_date & 0x1F) as i32;
        let hour = (e.dos_time >> 11) as i32;
        let minute = ((e.dos_time >> 5) & 0x3F) as i32;
        let mut mtime = -1;
        if (1..=12).contains(&month) && (1..=31).contains(&day) && hour < 24 && minute < 60 {
            if let Ok(dt) = ::glib::DateTime::from_utc(year, month, day, hour, minute, (e.dos_time & 0x1F) as f64 * 2.0) {
                mtime = dt.to_unix();
            }
        }
        Some(ZipEntry {
            name: &e.name,
            size: e.size,
            compressed_size: e.comp_size,
            method: e.method,
            encrypted: e.flags & FLAG_ENCRYPTED != 0,
            is_dir: e.name.to_bytes().ends_with(b"/"),
            mtime,
        })
    }

    /// Whether there is an entry of that name
    pub fn has(&self, name: &[u8]) -> bool {
        self.lookup(name).is_some()
    }

    /// The uncompressed size of an entry
    pub fn size(&self, name: &[u8]) -> Option<u64> {
        self.lookup(name).map(|e| e.size)
    }

    /// The bytes of an entry, when it holds at most max_size bytes
    pub fn read(&self, name: &[u8], max_size: usize) -> Result<Vec<u8>, ZipError> {
        let with_name = |format: CString| glib::printf_s(&format, name);
        let Some(e) = self.lookup(name) else {
            return Err(io_error(IOErrorEnum::NotFound, &with_name(tr("No entry %s in the archive"))));
        };
        if e.flags & FLAG_ENCRYPTED != 0 {
            return Err(io_error(IOErrorEnum::NotSupported, &with_name(tr("ZIP entry %s is encrypted"))));
        }
        if e.method != METHOD_STORED && e.method != METHOD_DEFLATED {
            let msg = glib::printf(&tr("ZIP entry %1$s uses an unsupported compression method (%2$u)"), &[glib::Arg::S(name), glib::Arg::U(e.method as u32)]);
            return Err(io_error(IOErrorEnum::NotSupported, &msg));
        }
        if e.size > max_size as u64 {
            let size = glib::format_size(e.size);
            let msg = glib::printf(&tr("ZIP entry %1$s is too large (%2$s)"), &[glib::Arg::S(name), glib::Arg::S(&size)]);
            return Err(io_error(IOErrorEnum::MessageTooLarge, &msg));
        }
        // DEFLATE never grows data by more than a few bytes per 16 KB block
        if (e.method == METHOD_STORED && e.comp_size != e.size) || (e.method == METHOD_DEFLATED && e.comp_size > e.size.wrapping_add(e.size / 64).wrapping_add(1024)) {
            return Err(io_error(IOErrorEnum::InvalidData, &with_name(tr("Damaged ZIP entry %s: inconsistent sizes"))));
        }
        let mut local = [0u8; LOCAL_HEADER_SIZE];
        self.read_at(e.local_offset, &mut local)?;
        if &local[..4] != b"PK\x03\x04" {
            return Err(invalid(tr("bad local file header")));
        }
        let data_offset = e.local_offset.wrapping_add(LOCAL_HEADER_SIZE as u64 + u16_at(&local, 26) as u64 + u16_at(&local, 28) as u64);
        let size = e.size as usize;
        if e.method == METHOD_STORED {
            let mut out = vec![0u8; size];
            self.read_at(data_offset, &mut out)?;
            return Ok(out);
        }
        let mut input = vec![0u8; e.comp_size as usize];
        self.read_at(data_offset, &mut input)?;
        // A spare byte, so that data longer than announced is detected
        let mut out = vec![0u8; size + 1];
        inflate_raw(&input, &mut out, size, name)?;
        out.truncate(size);
        Ok(out)
    }
}

/// Raw DEFLATE data -> exactly size bytes in out (out has a spare byte so
/// that data longer than announced is detected)
fn inflate_raw(input: &[u8], out: &mut [u8], size: usize, name: &[u8]) -> Result<(), ZipError> {
    let damaged = |format: CString| io_error(IOErrorEnum::InvalidData, &glib::printf_s(&format, name));
    let conv = ::gio::ZlibDecompressor::new(::gio::ZlibCompressorFormat::Raw);
    let (mut in_pos, mut out_pos) = (0usize, 0usize);
    loop {
        let (res, nread, nwritten) = match conv.convert(&input[in_pos..], &mut out[out_pos..size + 1], ::gio::ConverterFlags::INPUT_AT_END) {
            Ok(r) => r,
            Err(err) => {
                let msg = glib::printf(&tr("Damaged ZIP entry %1$s: %2$s"), &[glib::Arg::S(name), glib::Arg::S(err.message().as_bytes())]);
                return Err(io_error(IOErrorEnum::InvalidData, &msg));
            }
        };
        in_pos += nread;
        out_pos += nwritten;
        if out_pos > size {
            return Err(damaged(tr("Damaged ZIP entry %s: more data than announced")));
        }
        if res == ::gio::ConverterResult::Finished {
            if out_pos != size {
                return Err(damaged(tr("Damaged ZIP entry %s: less data than announced")));
            }
            return Ok(());
        }
        if nread == 0 && nwritten == 0 {
            return Err(damaged(tr("Damaged ZIP entry %s: truncated data")));
        }
    }
}

/// ZIP64 extended information extra field: 64-bit values for the fields
/// set to 0xFFFFFFFF
fn apply_zip64_extra(e: &mut Entry, extra: &[u8]) {
    let (need_size, need_comp, need_offset) = (e.size == 0xFFFF_FFFF, e.comp_size == 0xFFFF_FFFF, e.local_offset == 0xFFFF_FFFF);
    let mut i = 0;
    while i + 4 <= extra.len() {
        let id = u16_at(extra, i);
        let dlen = u16_at(extra, i + 2) as usize;
        if dlen > extra.len() - i - 4 {
            return;
        }
        let d = &extra[i + 4..i + 4 + dlen];
        if id == 0x0001 {
            let mut k = 0;
            if need_size && k + 8 <= dlen {
                e.size = u64_at(d, k);
                k += 8;
            }
            if need_comp && k + 8 <= dlen {
                e.comp_size = u64_at(d, k);
                k += 8;
            }
            if need_offset && k + 8 <= dlen {
                e.local_offset = u64_at(d, k);
            }
            return;
        }
        i += 4 + dlen;
    }
}

// --- The C-shaped interface, for the callers not moved to ZipReader yet ---

type GError = *mut c_void;

/// A reader as a pointer, NULL with the error stored
unsafe fn boxed(r: Result<ZipReader, ZipError>, error: *mut GError) -> *mut ZipReader {
    match r {
        Ok(zip) => Box::into_raw(Box::new(zip)),
        Err(e) => {
            glib::set_gerror(error, e);
            null_mut()
        }
    }
}

/// # Safety
/// `path` is a C string; `error` NULL or a GError location.
pub unsafe extern "C" fn zip_reader_open(path: *const c_char, error: *mut GError) -> *mut ZipReader {
    if path.is_null() {
        glib::return_if_fail_warning(c"zip_reader_open", c"path != NULL");
        return null_mut();
    }
    boxed(ZipReader::open(CStr::from_ptr(path).to_bytes()), error)
}

/// # Safety
/// `data` is a GBytes; `error` NULL or a GError location.
pub unsafe extern "C" fn zip_reader_new_from_bytes(data: *mut c_void, error: *mut GError) -> *mut ZipReader {
    use ::glib::translate::from_glib_none;
    if data.is_null() {
        glib::return_if_fail_warning(c"zip_reader_new_from_bytes", c"data != NULL");
        return null_mut();
    }
    let bytes: ::glib::Bytes = from_glib_none(data.cast::<::glib::ffi::GBytes>());
    boxed(ZipReader::from_bytes(&bytes), error)
}

/// # Safety
/// `zip` is NULL or a reader of zip_reader_open() or _new_from_bytes().
pub unsafe extern "C" fn zip_reader_free(zip: *mut ZipReader) {
    if !zip.is_null() {
        drop(Box::from_raw(zip));
    }
}

/// # Safety
/// `zip` is a reader.
pub unsafe extern "C" fn zip_reader_get_n_entries(zip: *const ZipReader) -> c_uint {
    (*zip).n_entries()
}

/// # Safety
/// `zip` is a reader.
pub unsafe extern "C" fn zip_reader_get_name(zip: *const ZipReader, i: c_uint) -> *const c_char {
    match (*zip).name(i) {
        Some(n) => n.as_ptr(),
        None => {
            glib::return_if_fail_warning(c"zip_reader_get_name", c"i < zip->entries->len");
            std::ptr::null()
        }
    }
}

/// # Safety
/// `zip` is a reader; `info` a ZipEntryInfo.
pub unsafe extern "C" fn zip_reader_get_info(zip: *const ZipReader, i: c_uint, info: *mut ZipEntryInfo) -> Gboolean {
    let Some(e) = (*zip).info(i) else { return 0 };
    *info = ZipEntryInfo {
        name: e.name.as_ptr(),
        size: e.size,
        compressed_size: e.compressed_size,
        method: e.method,
        encrypted: e.encrypted as Gboolean,
        is_dir: e.is_dir as Gboolean,
        mtime: e.mtime,
    };
    1
}

/// # Safety
/// `zip` is a reader; `name` a C string.
pub unsafe extern "C" fn zip_reader_has(zip: *const ZipReader, name: *const c_char) -> Gboolean {
    (*zip).has(cstr(name).unwrap_or_default()) as Gboolean
}

/// # Safety
/// `zip` is a reader; `name` a C string.
pub unsafe extern "C" fn zip_reader_get_size(zip: *const ZipReader, name: *const c_char) -> i64 {
    (*zip).size(cstr(name).unwrap_or_default()).map_or(-1, |s| s as i64)
}

/// # Safety
/// `zip` is a reader; `name` a C string; `error` NULL or a GError location.
pub unsafe extern "C" fn zip_reader_read(zip: *mut ZipReader, name: *const c_char, max_size: usize, error: *mut GError) -> *mut c_void {
    if zip.is_null() || name.is_null() {
        glib::return_if_fail_warning(c"zip_reader_read", c"zip != NULL && name != NULL");
        return null_mut();
    }
    match (*zip).read(CStr::from_ptr(name).to_bytes(), max_size) {
        // The NUL stays readable past the end of the GBytes data
        Ok(data) => glib::bytes_new_nul(&data),
        Err(e) => {
            glib::set_gerror(error, e);
            null_mut()
        }
    }
}
