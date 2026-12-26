//! Reading one entry out of an archive (formats/archive_extract.rs): ZIP
//! through zip_reader, the other formats through libarchive
//! (`have_libarchive`).

use crate::core::app_paths::app_cache_path;
use crate::formats::zip_reader::ZipReader;
use crate::gettext::tr;
use crate::glib;
use gtk4::gio::{Cancellable, IOErrorEnum};
use gtk4::glib::Error;
use std::ffi::CStr;

/// A GIOError of a code and a message
fn error(code: IOErrorEnum, message: &[u8]) -> Error {
    glib::io_error(code, message)
}

/// A translated format with one `%s` filled in (g_set_error's printf)
fn format_s(format: &CStr, arg: &[u8]) -> Vec<u8> {
    glib::printf_s(format, arg)
}

/// name ends with suffix (ASCII case ignored) and is longer
fn has_suffix_ci(name: &[u8], suffix: &[u8]) -> bool {
    name.len() > suffix.len() && name[name.len() - suffix.len()..].eq_ignore_ascii_case(suffix)
}

const ZIP_EXTS: &[&[u8]] =
    &[b".zip", b".jar", b".war", b".ear", b".apk", b".aar", b".whl", b".nupkg", b".vsix", b".xpi", b".cbz"];

#[cfg(have_libarchive)]
const LIBARCHIVE_EXTS: &[&[u8]] = &[
    b".tar",
    b".tgz",
    b".tbz",
    b".tbz2",
    b".txz",
    b".tzst",
    b".tar.gz",
    b".tar.bz2",
    b".tar.xz",
    b".tar.zst",
    b".tar.lz",
    b".tar.lzma",
    b".tar.lz4",
    b".tar.z",
    b".7z",
    b".rar",
    b".cbr",
    b".iso",
    b".cpio",
    b".cab",
    b".deb",
    b".rpm",
];
#[cfg(not(have_libarchive))]
const LIBARCHIVE_EXTS: &[&[u8]] = &[];

/// The name is of an archive the explorer opens as a folder
pub fn archive_extract_can_browse(name: &[u8]) -> bool {
    ZIP_EXTS.iter().chain(LIBARCHIVE_EXTS).any(|e| has_suffix_ci(name, e))
}

/// The entry path without empty, "." and ".." components (none if it has a
/// ".." or nothing is left); on Windows '\\' separates too and ':' is refused
pub fn archive_extract_clean_path(entry: &[u8]) -> Option<Vec<u8>> {
    let unified: Vec<u8> =
        if cfg!(windows) { entry.iter().map(|&c| if c == b'\\' { b'/' } else { c }).collect() } else { entry.to_vec() };
    let mut kept: Vec<&[u8]> = Vec::new();
    for part in unified.split(|&c| c == b'/') {
        if part.is_empty() || part == b"." {
            continue;
        }
        if (cfg!(windows) && part.contains(&b':')) || part == b".." {
            return None;
        }
        kept.push(part);
    }
    if kept.is_empty() {
        None
    } else {
        Some(kept.join(&b'/'))
    }
}

/// Size and modification time (seconds) of a file, as g_stat() gives them
fn size_mtime(path: &[u8]) -> Option<(i64, i64)> {
    let m = std::fs::metadata(glib::path_from_bytes(path)).ok()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Some((m.size() as i64, m.mtime()))
    }
    #[cfg(not(unix))]
    {
        let secs = m
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs() as i64);
        Some((m.len() as i64, secs))
    }
}

/// The cache file of an entry of an archive (cache/archive/<sha1 of the
/// archive, its size and time>/<entry>), none for an entry outside the
/// archive or an archive that is gone
pub fn archive_extract_cache_path(archive: &[u8], entry: &[u8]) -> Option<Vec<u8>> {
    let clean = archive_extract_clean_path(entry)?;
    let (size, mtime) = size_mtime(archive)?;
    let key = [glib::until_nul(archive), format!("|{size}|{mtime}").as_bytes()].concat();
    let mut sum = gtk4::glib::Checksum::new(gtk4::glib::ChecksumType::Sha1)?;
    sum.update(&key);
    let id = sum.string()?;
    // native separators all along
    let clean: Vec<u8> = clean.iter().map(|&c| if c == b'/' { std::path::MAIN_SEPARATOR as u8 } else { c }).collect();
    // g_build_filename(): the parts have no separator at their ends
    let path = app_cache_path().join("archive").join(id.as_str()).join(glib::path_from_bytes(&clean));
    Some(glib::path_bytes(&path).into_owned())
}

/// Replace dest by a file holding data (written next to it, then renamed)
fn write_dest(dest: &[u8], data: &[u8]) -> Result<(), Error> {
    let dir = glib::dirname(dest);
    if gtk4::glib::mkdir_with_parents(glib::path_from_bytes(&dir), 0o700) != 0 {
        return Err(error(IOErrorEnum::Failed, &format_s(&tr("cannot create %s"), &dir)));
    }
    gtk4::glib::file_set_contents(glib::path_from_bytes(dest), data)
}

fn extract_zip(archive: &[u8], entry: &[u8], dest: &[u8], max_size: u64) -> Result<(), Error> {
    let zip = ZipReader::open(archive)?;
    if !zip.has(entry) {
        return Err(error(IOErrorEnum::Failed, &format_s(&tr("no such entry: %s"), entry)));
    }
    if let Some(size) = zip.size(entry).filter(|&s| s > max_size) {
        return Err(error(IOErrorEnum::Failed, &format_s(&tr("entry too large (%s)"), &glib::format_size(size))));
    }
    let data = zip.read(entry, max_size as usize)?;
    write_dest(dest, &data)
}

#[cfg(have_libarchive)]
mod libarchive {
    use super::{error, format_s, write_dest};
    use crate::gettext::tr;
    use crate::glib;
    use gtk4::gio::{prelude::CancellableExt, Cancellable, IOErrorEnum};
    use gtk4::glib::Error;
    use std::ffi::{c_char, c_int, c_void, CStr};
    use std::ptr::null_mut;

    const ARCHIVE_OK: c_int = 0;
    /// AE_IFREG
    const AE_IFREG: u32 = 0o100000;
    const CHUNK: usize = 64 * 1024;

    #[repr(C)]
    struct Archive {
        _private: [u8; 0],
    }

    #[repr(C)]
    struct Entry {
        _private: [u8; 0],
    }

    /// mode_t of archive_entry.h (__LA_MODE_T)
    #[cfg(any(windows, target_os = "macos"))]
    type Mode = u16;
    #[cfg(not(any(windows, target_os = "macos")))]
    type Mode = u32;

    extern "C" {
        fn archive_read_new() -> *mut Archive;
        fn archive_read_support_filter_all(a: *mut Archive) -> c_int;
        fn archive_read_support_format_all(a: *mut Archive) -> c_int;
        fn archive_read_open_filename(a: *mut Archive, name: *const c_char, block: usize) -> c_int;
        fn archive_error_string(a: *mut Archive) -> *const c_char;
        fn archive_read_free(a: *mut Archive) -> c_int;
        fn archive_read_next_header(a: *mut Archive, entry: *mut *mut Entry) -> c_int;
        fn archive_read_data_skip(a: *mut Archive) -> c_int;
        fn archive_read_data(a: *mut Archive, buf: *mut c_void, size: usize) -> isize;
        fn archive_entry_pathname_utf8(e: *mut Entry) -> *const c_char;
        fn archive_entry_pathname(e: *mut Entry) -> *const c_char;
        fn archive_entry_filetype(e: *mut Entry) -> Mode;
        fn archive_entry_size_is_set(e: *mut Entry) -> c_int;
        fn archive_entry_size(e: *mut Entry) -> i64;
    }

    /// What an entry header says
    struct EntryInfo {
        name: Option<Vec<u8>>,
        filetype: u32,
        /// None when not set
        size: Option<i64>,
    }

    /// The archive, freed when dropped
    struct Reader(*mut Archive);

    impl Drop for Reader {
        fn drop(&mut self) {
            // SAFETY: an archive of archive_read_new(), freed once
            unsafe { archive_read_free(self.0) };
        }
    }

    impl Reader {
        /// The archive at path with every filter and format; Err: the
        /// reader, to tell why it could not open it
        fn open(path: &CStr) -> Result<Reader, Reader> {
            // SAFETY: a new archive, freed by the Reader; a C string path
            unsafe {
                let a = Reader(archive_read_new());
                archive_read_support_filter_all(a.0);
                archive_read_support_format_all(a.0);
                if archive_read_open_filename(a.0, path.as_ptr(), 64 * 1024) == ARCHIVE_OK {
                    Ok(a)
                } else {
                    Err(a)
                }
            }
        }

        fn error_string(&self) -> Option<Vec<u8>> {
            // SAFETY: an archive; NULL or a C string it keeps
            unsafe { glib::cstr(archive_error_string(self.0)).map(<[u8]>::to_vec) }
        }

        /// The next header (the data of the current entry skipped first
        /// when skip), none at the end or on an error
        fn next_entry(&mut self, skip: bool) -> Option<EntryInfo> {
            let mut e = null_mut();
            // SAFETY: an open archive and an entry location; the entry is
            // valid until the next header, its strings copied here
            unsafe {
                if skip {
                    archive_read_data_skip(self.0);
                }
                if archive_read_next_header(self.0, &mut e) != ARCHIVE_OK {
                    return None;
                }
                let string = |p: *const c_char| glib::cstr(p).map(<[u8]>::to_vec);
                Some(EntryInfo {
                    name: string(archive_entry_pathname_utf8(e)).or_else(|| string(archive_entry_pathname(e))),
                    filetype: archive_entry_filetype(e) as u32,
                    size: (archive_entry_size_is_set(e) != 0).then(|| archive_entry_size(e)),
                })
            }
        }

        /// Data of the current entry into buf: the bytes read, 0 at the
        /// end, < 0 on an error
        fn read_data(&mut self, buf: &mut [u8]) -> isize {
            // SAFETY: an open archive; buf holds its length
            unsafe { archive_read_data(self.0, buf.as_mut_ptr().cast(), buf.len()) }
        }
    }

    fn is_cancelled(cancellable: Option<&Cancellable>) -> bool {
        cancellable.is_some_and(|c| c.is_cancelled())
    }

    pub(super) fn extract(
        archive: &[u8],
        entry: &[u8],
        dest: &[u8],
        max_size: u64,
        cancellable: Option<&Cancellable>,
    ) -> Result<(), Error> {
        let path = glib::cstring(archive);
        let mut a = match Reader::open(&path) {
            Ok(a) => a,
            Err(a) => {
                let message = a.error_string().unwrap_or_else(|| tr("unknown archive format").into_bytes());
                return Err(error(IOErrorEnum::NotSupported, &message));
            }
        };
        let mut skip = false;
        while let Some(e) = a.next_entry(skip) {
            skip = true;
            if is_cancelled(cancellable) {
                return Err(error(IOErrorEnum::Cancelled, tr("cancelled").as_bytes()));
            }
            if glib::make_valid(&e.name.unwrap_or_default()) != entry {
                continue;
            }
            if e.filetype != AE_IFREG {
                return Err(error(IOErrorEnum::Failed, &format_s(&tr("not a regular file: %s"), entry)));
            }
            if let Some(size) = e.size.filter(|&s| s as u64 > max_size) {
                return Err(error(
                    IOErrorEnum::Failed,
                    &format_s(&tr("entry too large (%s)"), &glib::format_size(size as u64)),
                ));
            }
            let mut buf: Vec<u8> = Vec::new();
            let mut chunk = vec![0u8; CHUNK];
            loop {
                let n = a.read_data(&mut chunk);
                if n == 0 {
                    break;
                }
                // guint arithmetic, as the C
                if n < 0 || (buf.len() as u32).wrapping_add(n as u32) as u64 > max_size || is_cancelled(cancellable) {
                    let message = match a.error_string() {
                        Some(e) if n < 0 => e,
                        _ => b"cannot read the entry".to_vec(),
                    };
                    return Err(error(IOErrorEnum::Failed, &message));
                }
                buf.extend_from_slice(&chunk[..n as usize]);
            }
            return write_dest(dest, &buf);
        }
        Err(error(IOErrorEnum::Failed, &format_s(&tr("no such entry: %s"), entry)))
    }
}

/// Writes the entry of an archive to dest (its folders created), when it
/// holds at most max_size bytes; or why it cannot
pub fn archive_extract_entry(
    archive: &[u8],
    entry: &[u8],
    dest: &[u8],
    max_size: u64,
    cancellable: Option<&Cancellable>,
) -> Result<(), Error> {
    let Ok(mut f) = std::fs::File::open(glib::path_from_bytes(archive)) else {
        return Err(error(IOErrorEnum::Failed, &format_s(&tr("cannot open %s"), archive)));
    };
    let mut head = [0u8; 4];
    let mut got = 0;
    while got < head.len() {
        match std::io::Read::read(&mut f, &mut head[got..]) {
            Ok(0) | Err(_) => break,
            Ok(n) => got += n,
        }
    }
    drop(f);
    if got == 4 && &head[..2] == b"PK" && (head[2] == 3 || head[2] == 5) {
        return extract_zip(archive, entry, dest, max_size);
    }
    #[cfg(have_libarchive)]
    {
        libarchive::extract(archive, entry, dest, max_size, cancellable)
    }
    #[cfg(not(have_libarchive))]
    {
        let _ = cancellable;
        Err(error(IOErrorEnum::NotSupported, tr("this format needs libarchive").as_bytes()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean() {
        assert_eq!(archive_extract_clean_path(b"a//./b/"), Some(b"a/b".to_vec()));
        assert_eq!(archive_extract_clean_path(b"a/../b"), None);
        assert_eq!(archive_extract_clean_path(b"./"), None);
        assert!(has_suffix_ci(b"x.ZIP", b".zip"));
        assert!(!has_suffix_ci(b".zip", b".zip"));
    }
}
