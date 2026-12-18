//! Read-only access to the entries of a ZIP archive (stored or deflated,
//! ZIP64 included, no encryption) (src/formats/zip_reader.h)

use crate::gettext::tr;
use crate::glib::{self, cstr, cstring, Gboolean};
use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_uint, c_void, CString};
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

// GIOErrorEnum
use gtk4::gio::ffi::G_IO_ERROR_NOT_FOUND as IO_ERROR_NOT_FOUND;
use gtk4::gio::ffi::G_IO_ERROR_NOT_SUPPORTED as IO_ERROR_NOT_SUPPORTED;
use gtk4::gio::ffi::G_IO_ERROR_INVALID_DATA as IO_ERROR_INVALID_DATA;
use gtk4::gio::ffi::G_IO_ERROR_MESSAGE_TOO_LARGE as IO_ERROR_MESSAGE_TOO_LARGE;
// GSeekType
use gtk4::glib::ffi::G_SEEK_SET as SEEK_SET;
use gtk4::glib::ffi::G_SEEK_END as SEEK_END;
// GConverterResult, GConverterFlags, GZlibCompressorFormat
use gtk4::gio::ffi::G_CONVERTER_ERROR as CONVERTER_ERROR;
use gtk4::gio::ffi::G_CONVERTER_FINISHED as CONVERTER_FINISHED;
const CONVERTER_INPUT_AT_END: c_int = gtk4::gio::ffi::G_CONVERTER_INPUT_AT_END as c_int;
const ZLIB_FORMAT_RAW: c_int = 2;

type GError = *mut c_void;

extern "C" {
    fn g_io_error_quark() -> u32;
    fn g_set_error_literal(error: *mut GError, domain: u32, code: c_int, message: *const c_char);
    fn g_error_free(error: GError);
    fn g_seekable_get_type() -> usize;
    fn g_type_check_instance_is_a(instance: *mut c_void, iface: usize) -> Gboolean;
    fn g_seekable_can_seek(seekable: *mut c_void) -> Gboolean;
    fn g_seekable_seek(seekable: *mut c_void, offset: i64, kind: c_int, cancellable: *mut c_void, error: *mut GError) -> Gboolean;
    fn g_seekable_tell(seekable: *mut c_void) -> i64;
    fn g_input_stream_read_all(stream: *mut c_void, buffer: *mut c_void, count: usize, read: *mut usize, cancellable: *mut c_void, error: *mut GError) -> Gboolean;
    fn g_file_new_for_path(path: *const c_char) -> *mut c_void;
    fn g_file_read(file: *mut c_void, cancellable: *mut c_void, error: *mut GError) -> *mut c_void;
    fn g_memory_input_stream_new_from_bytes(bytes: *mut c_void) -> *mut c_void;
    fn g_zlib_decompressor_new(format: c_int) -> *mut c_void;
    fn g_converter_convert(converter: *mut c_void, inbuf: *const c_void, inbuf_size: usize, outbuf: *mut c_void, outbuf_size: usize, flags: c_int, bytes_read: *mut usize, bytes_written: *mut usize, error: *mut GError) -> c_int;
    fn g_format_size(size: u64) -> *mut c_char;
    fn g_date_time_new_utc(year: c_int, month: c_int, day: c_int, hour: c_int, minute: c_int, seconds: f64) -> *mut glib::GDateTime;
}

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

/// ZipReader (opaque to C)
pub struct ZipReader {
    /// Seekable
    stream: *mut c_void,
    archive_size: u64,
    /// In central directory order
    entries: Vec<Entry>,
    /// Name -> index in entries (first one wins)
    by_name: HashMap<Vec<u8>, usize>,
}

/// ZipEntryInfo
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

fn u16_at(p: &[u8], i: usize) -> u16 {
    u16::from_le_bytes([p[i], p[i + 1]])
}

fn u32_at(p: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([p[i], p[i + 1], p[i + 2], p[i + 3]])
}

fn u64_at(p: &[u8], i: usize) -> u64 {
    u32_at(p, i) as u64 | (u32_at(p, i + 4) as u64) << 32
}

unsafe fn set_error(error: *mut GError, code: c_int, message: &[u8]) {
    g_set_error_literal(error, g_io_error_quark(), code, cstring(message).as_ptr());
}

/// "Not a valid ZIP archive: what"
unsafe fn set_invalid(error: *mut GError, what: CString) -> bool {
    let msg = glib::g_strdup_printf(tr("Not a valid ZIP archive: %s").as_ptr(), what.as_ptr());
    set_error(error, IO_ERROR_INVALID_DATA, &glib::take(msg).unwrap_or_default());
    false
}

impl ZipReader {
    /// Read exactly buf.len() bytes at offset
    unsafe fn read_at(&self, offset: u64, buf: &mut [u8], error: *mut GError) -> bool {
        let len = buf.len() as u64;
        if offset > self.archive_size || len > self.archive_size - offset {
            return set_invalid(error, tr("data past the end of the file"));
        }
        if g_seekable_seek(self.stream, offset as i64, SEEK_SET, null_mut(), error) == 0 {
            return false;
        }
        let mut got = 0;
        if g_input_stream_read_all(self.stream, buf.as_mut_ptr().cast(), buf.len(), &mut got, null_mut(), error) == 0 {
            return false;
        }
        if got != buf.len() {
            return set_invalid(error, tr("truncated file"));
        }
        true
    }

    /// Offset and size of the central directory, and its number of entries
    unsafe fn find_central_dir(&self, error: *mut GError) -> Option<(u64, u64, u64)> {
        let tail_len = self.archive_size.min((EOCD_SIZE + EOCD_MAX_COMMENT) as u64) as usize;
        if tail_len < EOCD_SIZE {
            set_invalid(error, tr("file too short"));
            return None;
        }
        let tail_start = self.archive_size - tail_len as u64;
        let mut tail = vec![0u8; tail_len];
        if !self.read_at(tail_start, &mut tail, error) {
            return None;
        }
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
            set_invalid(error, tr("no end of central directory"));
            return None;
        };
        let eocd = &tail[found..];
        let eocd_pos = tail_start + found as u64;
        let mut n_entries = u16_at(eocd, 10) as u64;
        let mut cd_size = u32_at(eocd, 12) as u64;
        let mut cd_offset = u32_at(eocd, 16) as u64;
        if n_entries == 0xFFFF || cd_size == 0xFFFF_FFFF || cd_offset == 0xFFFF_FFFF {
            let mut loc = [0u8; ZIP64_LOCATOR_SIZE];
            let mut rec = [0u8; ZIP64_EOCD_SIZE];
            if eocd_pos < ZIP64_LOCATOR_SIZE as u64 || !self.read_at(eocd_pos - ZIP64_LOCATOR_SIZE as u64, &mut loc, null_mut()) || &loc[..4] != b"PK\x06\x07" {
                set_invalid(error, tr("missing ZIP64 locator"));
                return None;
            }
            if !self.read_at(u64_at(&loc, 8), &mut rec, error) {
                return None;
            }
            if &rec[..4] != b"PK\x06\x06" {
                set_invalid(error, tr("bad ZIP64 end of central directory"));
                return None;
            }
            n_entries = u64_at(&rec, 32);
            cd_size = u64_at(&rec, 40);
            cd_offset = u64_at(&rec, 48);
        }
        if cd_offset > self.archive_size || cd_size > self.archive_size - cd_offset {
            set_invalid(error, tr("central directory past the end of the file"));
            return None;
        }
        if cd_size > MAX_CENTRAL_DIR || n_entries > cd_size / CENTRAL_HEADER_SIZE as u64 {
            set_invalid(error, tr("central directory too large"));
            return None;
        }
        Some((cd_offset, cd_size, n_entries))
    }

    unsafe fn read_central_dir(&mut self, error: *mut GError) -> bool {
        let Some((cd_offset, cd_size, n_entries)) = self.find_central_dir(error) else { return false };
        let mut cd = vec![0u8; cd_size as usize];
        if !self.read_at(cd_offset, &mut cd, error) {
            return false;
        }
        let mut pos = 0;
        for _ in 0..n_entries {
            if pos + CENTRAL_HEADER_SIZE > cd.len() || &cd[pos..pos + 4] != b"PK\x01\x02" {
                return set_invalid(error, tr("damaged central directory"));
            }
            let h = &cd[pos..];
            let name_len = u16_at(h, 28) as usize;
            let extra_len = u16_at(h, 30) as usize;
            let comment_len = u16_at(h, 32) as usize;
            let total = CENTRAL_HEADER_SIZE + name_len + extra_len + comment_len;
            if pos + total > cd.len() {
                return set_invalid(error, tr("damaged central directory"));
            }
            let name = glib::make_valid(&h[CENTRAL_HEADER_SIZE..CENTRAL_HEADER_SIZE + name_len]);
            let mut e = Entry {
                name: cstring(&name),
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
        true
    }

    fn lookup(&self, name: &[u8]) -> Option<&Entry> {
        self.by_name.get(name).map(|&i| &self.entries[i])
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

/// Takes ownership of stream
unsafe fn new_from_stream(stream: *mut c_void, error: *mut GError) -> *mut ZipReader {
    let mut zip = Box::new(ZipReader { stream, archive_size: 0, entries: Vec::new(), by_name: HashMap::new() });
    if g_type_check_instance_is_a(stream, g_seekable_get_type()) == 0 || g_seekable_can_seek(stream) == 0 || g_seekable_seek(stream, 0, SEEK_END, null_mut(), error) == 0 {
        if !error.is_null() && (*error).is_null() {
            set_error(error, IO_ERROR_NOT_SUPPORTED, tr("Stream is not seekable").to_bytes());
        }
        zip_reader_free(Box::into_raw(zip));
        return null_mut();
    }
    zip.archive_size = g_seekable_tell(stream) as u64;
    if !zip.read_central_dir(error) {
        zip_reader_free(Box::into_raw(zip));
        return null_mut();
    }
    Box::into_raw(zip)
}

/// # Safety
/// `path` is a C string; `error` NULL or a GError location.
pub unsafe extern "C" fn zip_reader_open(path: *const c_char, error: *mut GError) -> *mut ZipReader {
    if path.is_null() {
        glib::return_if_fail_warning(c"zip_reader_open", c"path != NULL");
        return null_mut();
    }
    let file = g_file_new_for_path(path);
    let stream = g_file_read(file, null_mut(), error);
    glib::g_object_unref(file);
    if stream.is_null() {
        return null_mut();
    }
    new_from_stream(stream, error)
}

/// # Safety
/// `data` is a GBytes; `error` NULL or a GError location.
pub unsafe extern "C" fn zip_reader_new_from_bytes(data: *mut c_void, error: *mut GError) -> *mut ZipReader {
    if data.is_null() {
        glib::return_if_fail_warning(c"zip_reader_new_from_bytes", c"data != NULL");
        return null_mut();
    }
    new_from_stream(g_memory_input_stream_new_from_bytes(data), error)
}

/// # Safety
/// `zip` is NULL or a reader of zip_reader_open() or _new_from_bytes().
pub unsafe extern "C" fn zip_reader_free(zip: *mut ZipReader) {
    if zip.is_null() {
        return;
    }
    let zip = Box::from_raw(zip);
    if !zip.stream.is_null() {
        glib::g_object_unref(zip.stream);
    }
}

/// # Safety
/// `zip` is a reader.
pub unsafe extern "C" fn zip_reader_get_n_entries(zip: *const ZipReader) -> c_uint {
    (*zip).entries.len() as c_uint
}

/// # Safety
/// `zip` is a reader.
pub unsafe extern "C" fn zip_reader_get_name(zip: *const ZipReader, i: c_uint) -> *const c_char {
    let zip = &*zip;
    match zip.entries.get(i as usize) {
        Some(e) => e.name.as_ptr(),
        None => {
            glib::return_if_fail_warning(c"zip_reader_get_name", c"i < zip->entries->len");
            std::ptr::null()
        }
    }
}

/// # Safety
/// `zip` is a reader; `info` a ZipEntryInfo.
pub unsafe extern "C" fn zip_reader_get_info(zip: *const ZipReader, i: c_uint, info: *mut ZipEntryInfo) -> Gboolean {
    let zip = &*zip;
    let Some(e) = zip.entries.get(i as usize) else { return 0 };
    let info = &mut *info;
    info.name = e.name.as_ptr();
    info.size = e.size;
    info.compressed_size = e.comp_size;
    info.method = e.method;
    info.encrypted = (e.flags & FLAG_ENCRYPTED != 0) as Gboolean;
    info.is_dir = e.name.to_bytes().ends_with(b"/") as Gboolean;
    // DOS date and time: local time, 2-second precision
    let year = 1980 + (e.dos_date >> 9) as c_int;
    let month = ((e.dos_date >> 5) & 0x0F) as c_int;
    let day = (e.dos_date & 0x1F) as c_int;
    let hour = (e.dos_time >> 11) as c_int;
    let minute = ((e.dos_time >> 5) & 0x3F) as c_int;
    info.mtime = -1;
    if (1..=12).contains(&month) && (1..=31).contains(&day) && hour < 24 && minute < 60 {
        let dt = g_date_time_new_utc(year, month, day, hour, minute, (e.dos_time & 0x1F) as f64 * 2.0);
        if !dt.is_null() {
            info.mtime = glib::g_date_time_to_unix(dt);
            glib::g_date_time_unref(dt);
        }
    }
    1
}

/// # Safety
/// `zip` is a reader; `name` a C string.
pub unsafe extern "C" fn zip_reader_has(zip: *const ZipReader, name: *const c_char) -> Gboolean {
    (*zip).lookup(cstr(name).unwrap_or_default()).is_some() as Gboolean
}

/// # Safety
/// `zip` is a reader; `name` a C string.
pub unsafe extern "C" fn zip_reader_get_size(zip: *const ZipReader, name: *const c_char) -> i64 {
    (*zip).lookup(cstr(name).unwrap_or_default()).map_or(-1, |e| e.size as i64)
}

/// A message of a format with the entry name as its %s
unsafe fn with_name(format: CString, name: *const c_char) -> Vec<u8> {
    glib::take(glib::g_strdup_printf(format.as_ptr(), name)).unwrap_or_default()
}

/// Raw DEFLATE data -> exactly size bytes in out (out has a spare byte so
/// that data longer than announced is detected)
unsafe fn inflate_raw(input: &[u8], out: &mut [u8], size: usize, name: *const c_char, error: *mut GError) -> bool {
    let conv = g_zlib_decompressor_new(ZLIB_FORMAT_RAW);
    let (mut in_pos, mut out_pos) = (0usize, 0usize);
    let ok;
    loop {
        let (mut nread, mut nwritten) = (0usize, 0usize);
        let mut err: GError = null_mut();
        let res = g_converter_convert(conv, input.as_ptr().add(in_pos).cast(), input.len() - in_pos, out.as_mut_ptr().add(out_pos).cast(), size + 1 - out_pos, CONVERTER_INPUT_AT_END, &mut nread, &mut nwritten, &mut err);
        in_pos += nread;
        out_pos += nwritten;
        if res == CONVERTER_ERROR {
            let message = (*(err as *const glib::GErrorHead)).message;
            let msg = glib::g_strdup_printf(tr("Damaged ZIP entry %1$s: %2$s").as_ptr(), name, message);
            set_error(error, IO_ERROR_INVALID_DATA, &glib::take(msg).unwrap_or_default());
            g_error_free(err);
            ok = false;
            break;
        }
        if out_pos > size {
            set_error(error, IO_ERROR_INVALID_DATA, &with_name(tr("Damaged ZIP entry %s: more data than announced"), name));
            ok = false;
            break;
        }
        if res == CONVERTER_FINISHED {
            ok = out_pos == size;
            if !ok {
                set_error(error, IO_ERROR_INVALID_DATA, &with_name(tr("Damaged ZIP entry %s: less data than announced"), name));
            }
            break;
        }
        if nread == 0 && nwritten == 0 {
            set_error(error, IO_ERROR_INVALID_DATA, &with_name(tr("Damaged ZIP entry %s: truncated data"), name));
            ok = false;
            break;
        }
    }
    glib::g_object_unref(conv);
    ok
}

/// # Safety
/// `zip` is a reader; `name` a C string; `error` NULL or a GError location.
pub unsafe extern "C" fn zip_reader_read(zip: *mut ZipReader, name: *const c_char, max_size: usize, error: *mut GError) -> *mut c_void {
    if zip.is_null() || name.is_null() {
        glib::return_if_fail_warning(c"zip_reader_read", c"zip != NULL && name != NULL");
        return null_mut();
    }
    let zip = &*zip;
    let Some(e) = zip.lookup(cstr(name).unwrap_or_default()) else {
        set_error(error, IO_ERROR_NOT_FOUND, &with_name(tr("No entry %s in the archive"), name));
        return null_mut();
    };
    if e.flags & FLAG_ENCRYPTED != 0 {
        set_error(error, IO_ERROR_NOT_SUPPORTED, &with_name(tr("ZIP entry %s is encrypted"), name));
        return null_mut();
    }
    if e.method != METHOD_STORED && e.method != METHOD_DEFLATED {
        let msg = glib::g_strdup_printf(tr("ZIP entry %1$s uses an unsupported compression method (%2$u)").as_ptr(), name, e.method as c_uint);
        set_error(error, IO_ERROR_NOT_SUPPORTED, &glib::take(msg).unwrap_or_default());
        return null_mut();
    }
    if e.size > max_size as u64 {
        let size = g_format_size(e.size);
        let msg = glib::g_strdup_printf(tr("ZIP entry %1$s is too large (%2$s)").as_ptr(), name, size);
        glib::g_free(size.cast());
        set_error(error, IO_ERROR_MESSAGE_TOO_LARGE, &glib::take(msg).unwrap_or_default());
        return null_mut();
    }
    // DEFLATE never grows data by more than a few bytes per 16 KB block
    if (e.method == METHOD_STORED && e.comp_size != e.size) || (e.method == METHOD_DEFLATED && e.comp_size > e.size.wrapping_add(e.size / 64).wrapping_add(1024)) {
        set_error(error, IO_ERROR_INVALID_DATA, &with_name(tr("Damaged ZIP entry %s: inconsistent sizes"), name));
        return null_mut();
    }
    let mut local = [0u8; LOCAL_HEADER_SIZE];
    if !zip.read_at(e.local_offset, &mut local, error) {
        return null_mut();
    }
    if &local[..4] != b"PK\x03\x04" {
        set_invalid(error, tr("bad local file header"));
        return null_mut();
    }
    let data_offset = e.local_offset.wrapping_add(LOCAL_HEADER_SIZE as u64 + u16_at(&local, 26) as u64 + u16_at(&local, 28) as u64);
    let size = e.size as usize;
    // Room for the overflow check and the NUL
    let out = glib::g_malloc(size + 2) as *mut u8;
    let buf = std::slice::from_raw_parts_mut(out, size + 2);
    let ok = if e.method == METHOD_STORED {
        zip.read_at(data_offset, &mut buf[..size], error)
    } else {
        let mut input = vec![0u8; e.comp_size as usize];
        zip.read_at(data_offset, &mut input, error) && inflate_raw(&input, buf, size, name, error)
    };
    if !ok {
        glib::g_free(out.cast());
        return null_mut();
    }
    buf[size] = 0;
    // The NUL stays readable past the end of the GBytes data
    glib::g_bytes_new_take(out.cast(), size)
}
