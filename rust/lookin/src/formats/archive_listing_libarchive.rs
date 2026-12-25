//! The formats of libarchive for archive_listing (`have_libarchive`): every
//! archive it reads, and single compressed files through its raw format.

use super::{
    is_cancelled, ArchiveEntry, ArchiveListing, ENTRY_DIR, ENTRY_FILE, ENTRY_HARDLINK, ENTRY_OTHER, ENTRY_SYMLINK,
    GZIP_TAR_MAX_US, INNER_HEAD,
};
use crate::gettext::{tr, N_};
use crate::glib;
use gtk4::gio::{Cancellable, IOErrorEnum};
use gtk4::glib::Error;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::ptr::null_mut;

const ARCHIVE_OK: c_int = 0;
const ARCHIVE_WARN: c_int = -20;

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

}

/// An archive of libarchive, freed when dropped
struct Reader(*mut Archive);

impl Drop for Reader {
    fn drop(&mut self) {
        // SAFETY: an archive of archive_read_new(), freed once
        unsafe { archive_read_free(self.0) };
    }
}

/// What an entry header says
struct EntryInfo {
    name: Option<Vec<u8>>,
    filetype: u32,
    hardlink: Option<Vec<u8>>,
    symlink: Option<Vec<u8>>,
    size: i64,
    /// -1 when not set
    mtime: i64,
    encrypted: bool,
}

impl Reader {
    /// The archive at path read with every filter, and every format or the
    /// raw one; none when libarchive cannot open it
    fn open(path: &CStr, raw: bool) -> Option<Reader> {
        // SAFETY: a new archive, freed by the Reader; a C string path
        unsafe {
            let a = Reader(archive_read_new());
            archive_read_support_filter_all(a.0);
            if raw {
                archive_read_support_format_raw(a.0);
            } else {
                archive_read_support_format_all(a.0);
            }
            (archive_read_open_filename(a.0, path.as_ptr(), 64 * 1024) == ARCHIVE_OK).then_some(a)
        }
    }

    /// The next header (the data of the current entry skipped first when
    /// skip): its status, and what it says when it was read
    fn next_entry(&mut self, skip: bool) -> (c_int, Option<EntryInfo>) {
        let mut e = null_mut();
        // SAFETY: an open archive and an entry location; the entry, when
        // read, is valid until the next header; its strings are NULL or C
        // strings it keeps, copied here
        unsafe {
            if skip {
                archive_read_data_skip(self.0);
            }
            let rc = archive_read_next_header(self.0, &mut e);
            if e.is_null() || (rc != ARCHIVE_OK && rc != ARCHIVE_WARN) {
                return (rc, None);
            }
            let string = |p: *const c_char| glib::cstr(p).map(<[u8]>::to_vec);
            let info = EntryInfo {
                name: string(archive_entry_pathname_utf8(e)).or_else(|| string(archive_entry_pathname(e))),
                filetype: archive_entry_filetype(e) as u32,
                hardlink: string(archive_entry_hardlink(e)),
                symlink: string(archive_entry_symlink(e)),
                size: archive_entry_size(e),
                mtime: if archive_entry_mtime_is_set(e) != 0 { archive_entry_mtime(e) } else { -1 },
                encrypted: archive_entry_is_encrypted(e) != 0,
            };
            (rc, Some(info))
        }
    }

    fn error_string(&self) -> Option<Vec<u8>> {
        // SAFETY: an archive; NULL or a C string it keeps
        unsafe { glib::cstr(archive_error_string(self.0)).map(<[u8]>::to_vec) }
    }

    /// Data of the current entry into buf: the bytes read, <= 0 at the end
    /// or on an error
    fn read_data(&mut self, buf: &mut [u8]) -> isize {
        // SAFETY: an open archive; buf holds its length
        unsafe { archive_read_data(self.0, buf.as_mut_ptr().cast(), buf.len()) }
    }

    /// The codes of its filters, and its format code
    fn codes(&self) -> (Vec<c_int>, c_int) {
        // SAFETY: an archive, filter indexes below its count
        unsafe {
            (
                (0..archive_filter_count(self.0)).map(|i| archive_filter_code(self.0, i)).collect(),
                archive_format(self.0),
            )
        }
    }

    /// "xz", "bzip2"... of the outer compression, none if none
    fn filter_label(&self) -> Option<&'static [u8]> {
        self.codes().0.into_iter().find_map(|code| {
            Some(match code {
                1 => b"gzip".as_slice(),
                2 => b"bzip2",
                6 => b"xz",
                5 => b"LZMA",
                9 => b"lzip",
                14 => b"Zstandard",
                13 => b"LZ4",
                3 => b"compress",
                _ => return None,
            })
        })
    }

    fn format_label(&self) -> &'static CStr {
        match self.codes().1 & 0xff0000 {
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
}

/// "xz-compressed tar archive"
fn compose_format(filter: Option<&[u8]>, format: &CStr) -> CString {
    match filter {
        None => format.to_owned(),
        Some(f) => glib::cstring(&[f, b"-compressed ", format.to_bytes()].concat()),
    }
}

/// A single compressed file (raw format), or the error
fn list_single(path: &CStr) -> Result<ArchiveListing, Error> {
    let mut a = Reader::open(path, true);
    let header_ok = match a.as_mut() {
        Some(r) => r.next_entry(false).0 == ARCHIVE_OK,
        None => false,
    };
    let mut a = match a {
        Some(r) if header_ok && r.filter_label().is_some() => r,
        other => {
            let message = other
                .as_ref()
                .and_then(Reader::error_string)
                .unwrap_or_else(|| tr("unknown archive format").into_bytes());
            return Err(glib::io_error(IOErrorEnum::NotSupported, &message));
        }
    };
    let mut l = ArchiveListing::new(&compose_format(a.filter_label(), N_(c"file")));
    l.single = true;
    let mut data = vec![0u8; INNER_HEAD];
    let mut got = 0usize;
    while got < INNER_HEAD {
        let n = a.read_data(&mut data[got..]);
        if n <= 0 {
            break;
        }
        got += n as usize;
    }
    data.truncate(got);
    l.inner_head = data;
    Ok(l)
}

pub(super) fn list(
    path: &[u8],
    max_entries: c_uint,
    cancellable: Option<&Cancellable>,
) -> Result<ArchiveListing, Error> {
    let path = glib::cstring(path);
    let Some(mut a) = Reader::open(&path, false) else { return list_single(&path) };
    let (rc, mut entry) = a.next_entry(false);
    if rc != ARCHIVE_OK && rc != ARCHIVE_WARN {
        // Not an archive format: maybe a single compressed file
        drop(a);
        return list_single(&path);
    }

    let mut l = ArchiveListing::new(N_(c"archive"));
    let start = gtk4::glib::monotonic_time();
    while let Some(e) = entry {
        let mut kind = match e.filetype {
            AE_IFDIR => ENTRY_DIR,
            AE_IFLNK => ENTRY_SYMLINK,
            AE_IFREG => ENTRY_FILE,
            _ => ENTRY_OTHER,
        };
        if e.hardlink.is_some() {
            kind = ENTRY_HARDLINK;
        }
        let target = match kind {
            ENTRY_SYMLINK => e.symlink,
            ENTRY_HARDLINK => e.hardlink,
            _ => None,
        };
        let path_utf8 = glib::make_valid(&e.name.unwrap_or_default());
        let size = if kind == ENTRY_FILE { e.size as u64 } else { 0 };
        let link = target.map(|t| glib::make_valid(&t));
        l.add(
            max_entries,
            ArchiveEntry { path: path_utf8, kind, size, packed: -1, mtime: e.mtime, link, encrypted: e.encrypted },
        );
        if gtk4::glib::monotonic_time() - start > GZIP_TAR_MAX_US || is_cancelled(cancellable) {
            l.incomplete = true;
            break;
        }
        entry = a.next_entry(true).1;
    }
    l.format = compose_format(a.filter_label(), a.format_label());
    Ok(l)
}
