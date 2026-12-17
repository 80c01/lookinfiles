//! The formats of libarchive for archive_listing (`have_libarchive`): every
//! archive it reads, and single compressed files through its raw format.

use super::{add_entry, listing_new, make_valid, set_error, ArchiveListing, GError, ENTRY_DIR, ENTRY_FILE, ENTRY_HARDLINK, ENTRY_OTHER, ENTRY_SYMLINK, GZIP_TAR_MAX_US, INNER_HEAD, IO_ERROR_NOT_SUPPORTED};
use crate::gettext::{tr, N_};
use crate::glib::{self, cstr, Gboolean};
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;

const ARCHIVE_OK: c_int = 0;
const ARCHIVE_WARN: c_int = -20;
const ARCHIVE_FATAL: c_int = -30;

/// AE_IFDIR, AE_IFLNK, AE_IFREG
const AE_IFDIR: u32 = 0o040000;
const AE_IFLNK: u32 = 0o120000;
const AE_IFREG: u32 = 0o100000;

/// mode_t of archive_entry.h (__LA_MODE_T)
#[cfg(any(windows, target_os = "macos"))]
type Mode = u16;
#[cfg(not(any(windows, target_os = "macos")))]
type Mode = u32;

#[repr(C)]
struct Archive {
    _private: [u8; 0],
}

#[repr(C)]
struct Entry {
    _private: [u8; 0],
}

extern "C" {
    fn archive_read_new() -> *mut Archive;
    fn archive_read_support_filter_all(a: *mut Archive) -> c_int;
    fn archive_read_support_format_all(a: *mut Archive) -> c_int;
    fn archive_read_support_format_raw(a: *mut Archive) -> c_int;
    fn archive_read_open_filename(a: *mut Archive, name: *const c_char, block: usize) -> c_int;
    fn archive_error_string(a: *mut Archive) -> *const c_char;
    fn archive_read_free(a: *mut Archive) -> c_int;
    fn archive_read_next_header(a: *mut Archive, entry: *mut *mut Entry) -> c_int;
    fn archive_read_data_skip(a: *mut Archive) -> c_int;
    fn archive_read_data(a: *mut Archive, buf: *mut c_void, size: usize) -> isize;
    fn archive_filter_count(a: *mut Archive) -> c_int;
    fn archive_filter_code(a: *mut Archive, n: c_int) -> c_int;
    fn archive_format(a: *mut Archive) -> c_int;
    fn archive_entry_pathname_utf8(e: *mut Entry) -> *const c_char;
    fn archive_entry_pathname(e: *mut Entry) -> *const c_char;
    fn archive_entry_filetype(e: *mut Entry) -> Mode;
    fn archive_entry_hardlink(e: *mut Entry) -> *const c_char;
    fn archive_entry_symlink(e: *mut Entry) -> *const c_char;
    fn archive_entry_size(e: *mut Entry) -> i64;
    fn archive_entry_mtime_is_set(e: *mut Entry) -> c_int;
    fn archive_entry_mtime(e: *mut Entry) -> i64;
    fn archive_entry_is_encrypted(e: *mut Entry) -> c_int;

    fn g_intern_string(s: *const c_char) -> *const c_char;
    fn g_get_monotonic_time() -> i64;
    fn g_cancellable_is_cancelled(cancellable: *mut c_void) -> Gboolean;
}

/// "xz", "bzip2"... of the outer compression, none if none
unsafe fn filter_label(a: *mut Archive) -> Option<&'static [u8]> {
    for i in 0..archive_filter_count(a) {
        let label: &[u8] = match archive_filter_code(a, i) {
            1 => b"gzip",
            2 => b"bzip2",
            6 => b"xz",
            5 => b"LZMA",
            9 => b"lzip",
            14 => b"Zstandard",
            13 => b"LZ4",
            3 => b"compress",
            _ => continue,
        };
        return Some(label);
    }
    None
}

unsafe fn format_label(a: *mut Archive) -> &'static CStr {
    match archive_format(a) & 0xff0000 {
        0x30000 => N_(c"tar archive"),
        0x10000 => N_(c"cpio archive"),
        0x40000 => N_(c"ISO image"),
        0x50000 => N_(c"ZIP archive"),
        0x70000 => N_(c"ar archive"),
        0xE0000 => N_(c"7-Zip archive"),
        0xC0000 => N_(c"Cabinet archive"),
        0xD0000 => N_(c"RAR archive"),
        0x100000 => N_(c"RAR archive"),
        0xB0000 => N_(c"LHA archive"),
        0xA0000 => N_(c"xar archive"),
        0xF0000 => N_(c"WARC archive"),
        _ => c"archive",
    }
}

/// Interned "xz-compressed tar archive" (the listing keeps a static string)
unsafe fn compose_format(filter: Option<&[u8]>, format: &CStr) -> *const c_char {
    match filter {
        None => g_intern_string(format.as_ptr()),
        Some(f) => g_intern_string(glib::cstring(&[f, b"-compressed ", format.to_bytes()].concat()).as_ptr()),
    }
}

unsafe fn open_with(path: *const c_char, raw: bool) -> *mut Archive {
    let a = archive_read_new();
    archive_read_support_filter_all(a);
    if raw {
        archive_read_support_format_raw(a);
    } else {
        archive_read_support_format_all(a);
    }
    if archive_read_open_filename(a, path, 64 * 1024) != ARCHIVE_OK {
        archive_read_free(a);
        return null_mut();
    }
    a
}

/// A single compressed file (raw format), or the error
unsafe fn list_single(path: *const c_char, error: *mut GError) -> *mut ArchiveListing {
    let a = open_with(path, true);
    let mut entry = null_mut();
    if a.is_null() || archive_read_next_header(a, &mut entry) != ARCHIVE_OK || filter_label(a).is_none() {
        let unknown = tr("unknown archive format");
        let message = if a.is_null() || archive_error_string(a).is_null() { unknown.as_ptr() } else { archive_error_string(a) };
        set_error(error, IO_ERROR_NOT_SUPPORTED, message);
        if !a.is_null() {
            archive_read_free(a);
        }
        return null_mut();
    }
    let l = listing_new(compose_format(filter_label(a), N_(c"file")));
    (*l).single = 1;
    let data = glib::g_malloc(INNER_HEAD).cast::<u8>();
    let mut got = 0usize;
    while got < INNER_HEAD {
        let n = archive_read_data(a, data.add(got).cast(), INNER_HEAD - got);
        if n <= 0 {
            break;
        }
        got += n as usize;
    }
    (*l).inner_head = glib::g_bytes_new_take(data.cast(), got);
    archive_read_free(a);
    l
}

pub(super) unsafe fn list(path: *const c_char, max_entries: c_uint, cancellable: *mut c_void, error: *mut GError) -> *mut ArchiveListing {
    let a = open_with(path, false);
    let mut entry = null_mut();
    let mut rc = if a.is_null() { ARCHIVE_FATAL } else { archive_read_next_header(a, &mut entry) };
    if rc != ARCHIVE_OK && rc != ARCHIVE_WARN {
        // Not an archive format: maybe a single compressed file
        if !a.is_null() {
            archive_read_free(a);
        }
        return list_single(path, error);
    }

    let l = listing_new(N_(c"archive").as_ptr());
    let start = g_get_monotonic_time();
    while rc == ARCHIVE_OK || rc == ARCHIVE_WARN {
        let mut name = archive_entry_pathname_utf8(entry);
        if name.is_null() {
            name = archive_entry_pathname(entry);
        }
        let mut kind = match archive_entry_filetype(entry) as u32 {
            AE_IFDIR => ENTRY_DIR,
            AE_IFLNK => ENTRY_SYMLINK,
            AE_IFREG => ENTRY_FILE,
            _ => ENTRY_OTHER,
        };
        if !archive_entry_hardlink(entry).is_null() {
            kind = ENTRY_HARDLINK;
        }
        let target = match kind {
            ENTRY_SYMLINK => archive_entry_symlink(entry),
            ENTRY_HARDLINK => archive_entry_hardlink(entry),
            _ => std::ptr::null(),
        };
        let path_utf8 = glib::g_utf8_make_valid(if name.is_null() { c"".as_ptr() } else { name }, -1);
        let size = if kind == ENTRY_FILE { archive_entry_size(entry) as u64 } else { 0 };
        let mtime = if archive_entry_mtime_is_set(entry) != 0 { archive_entry_mtime(entry) } else { -1 };
        let link = cstr(target).map_or(null_mut(), make_valid_c);
        add_entry(l, max_entries, path_utf8, kind, size, -1, mtime, link, archive_entry_is_encrypted(entry));
        if g_get_monotonic_time() - start > GZIP_TAR_MAX_US || g_cancellable_is_cancelled(cancellable) != 0 {
            (*l).incomplete = 1;
            break;
        }
        archive_read_data_skip(a);
        rc = archive_read_next_header(a, &mut entry);
    }
    (*l).format = compose_format(filter_label(a), format_label(a));
    archive_read_free(a);
    l
}

/// g_utf8_make_valid(s, -1) of a C string's bytes
fn make_valid_c(s: &[u8]) -> *mut c_char {
    // SAFETY: bytes of a C string
    unsafe { make_valid(s) }
}
