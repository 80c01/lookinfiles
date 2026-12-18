//! Reading one entry out of an archive (src/formats/archive_extract.h): ZIP
//! through zip_reader, the other formats through libarchive
//! (`have_libarchive`).

use crate::core::app_paths::app_cache_dir;
use crate::formats::zip_reader;
use crate::gettext::tr;
use crate::glib::{self, cstr, cstring, Gboolean};
use std::ffi::{c_char, c_int, c_void, CStr};
use std::ptr::null_mut;

type GError = *mut c_void;

/// G_IO_ERROR_FAILED, NOT_SUPPORTED, CANCELLED
use gtk4::gio::ffi::G_IO_ERROR_FAILED as IO_ERROR_FAILED;
#[cfg(not(have_libarchive))]
use gtk4::gio::ffi::G_IO_ERROR_NOT_SUPPORTED as IO_ERROR_NOT_SUPPORTED;

extern "C" {
    fn g_io_error_quark() -> u32;
    fn g_set_error_literal(error: *mut GError, domain: u32, code: c_int, message: *const c_char);
    fn g_format_size(size: u64) -> *mut c_char;
    fn g_compute_checksum_for_string(kind: c_int, s: *const c_char, len: isize) -> *mut c_char;
    fn g_build_filename(first: *const c_char, ...) -> *mut c_char;
    fn g_file_set_contents(path: *const c_char, contents: *const c_char, len: isize, error: *mut GError) -> Gboolean;
    fn g_bytes_get_data(bytes: *mut c_void, size: *mut usize) -> *const c_void;
    fn g_bytes_unref(bytes: *mut c_void);
}

unsafe fn set_error(error: *mut GError, code: c_int, message: &[u8]) {
    g_set_error_literal(error, g_io_error_quark(), code, cstring(message).as_ptr());
}

/// A translated format with one `%s` filled in (g_set_error's printf)
unsafe fn format_s(format: &CStr, arg: &[u8]) -> Vec<u8> {
    glib::take(glib::g_strdup_printf(format.as_ptr(), cstring(arg).as_ptr())).unwrap_or_default()
}

/// name ends with suffix (ASCII case ignored) and is longer
fn has_suffix_ci(name: &[u8], suffix: &[u8]) -> bool {
    name.len() > suffix.len() && name[name.len() - suffix.len()..].eq_ignore_ascii_case(suffix)
}

const ZIP_EXTS: &[&[u8]] = &[b".zip", b".jar", b".war", b".ear", b".apk", b".aar", b".whl", b".nupkg", b".vsix", b".xpi", b".cbz"];

#[cfg(have_libarchive)]
const LIBARCHIVE_EXTS: &[&[u8]] = &[
    b".tar", b".tgz", b".tbz", b".tbz2", b".txz", b".tzst", b".tar.gz", b".tar.bz2", b".tar.xz", b".tar.zst", b".tar.lz", b".tar.lzma", b".tar.lz4", b".tar.z", b".7z", b".rar", b".cbr", b".iso", b".cpio", b".cab", b".deb", b".rpm",
];
#[cfg(not(have_libarchive))]
const LIBARCHIVE_EXTS: &[&[u8]] = &[];

/// # Safety
/// `name` is NULL or a C string.
pub unsafe extern "C" fn archive_extract_can_browse(name: *const c_char) -> Gboolean {
    let Some(name) = cstr(name) else { return 0 };
    ZIP_EXTS.iter().chain(LIBARCHIVE_EXTS).any(|e| has_suffix_ci(name, e)) as Gboolean
}

/// The entry path without empty, "." and ".." components (none if it has a
/// ".." or nothing is left); on Windows '\\' separates too and ':' is refused
fn clean_path(entry: &[u8]) -> Option<Vec<u8>> {
    let unified: Vec<u8> = if cfg!(windows) { entry.iter().map(|&c| if c == b'\\' { b'/' } else { c }).collect() } else { entry.to_vec() };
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

/// # Safety
/// `entry` is NULL or a C string.
pub unsafe extern "C" fn archive_extract_clean_path(entry: *const c_char) -> *mut c_char {
    match cstr(entry).and_then(clean_path) {
        Some(p) => glib::strdup(&p),
        None => null_mut(),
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
        let secs = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64);
        Some((m.len() as i64, secs))
    }
}

/// G_CHECKSUM_SHA1
use gtk4::glib::ffi::G_CHECKSUM_SHA1 as CHECKSUM_SHA1;

/// # Safety
/// `archive` and `entry` are NULL or C strings.
pub unsafe extern "C" fn archive_extract_cache_path(archive: *const c_char, entry: *const c_char) -> *mut c_char {
    let Some(clean) = cstr(entry).and_then(clean_path) else { return null_mut() };
    let Some(archive) = cstr(archive) else { return null_mut() };
    let Some((size, mtime)) = size_mtime(archive) else { return null_mut() };
    let key = cstring(&[archive, format!("|{size}|{mtime}").as_bytes()].concat());
    let id = g_compute_checksum_for_string(CHECKSUM_SHA1, key.as_ptr(), -1);
    let cache = app_cache_dir();
    // native separators all along
    let clean: Vec<u8> = clean.iter().map(|&c| if c == b'/' { std::path::MAIN_SEPARATOR as u8 } else { c }).collect();
    let clean = cstring(&clean);
    let path = g_build_filename(cache, c"archive".as_ptr(), id, clean.as_ptr(), std::ptr::null::<c_char>());
    glib::g_free(cache.cast());
    glib::g_free(id.cast());
    path
}

/// Replace dest by a file holding data (written next to it, then renamed)
unsafe fn write_dest(dest: *const c_char, data: &[u8], error: *mut GError) -> bool {
    let dir = glib::g_path_get_dirname(dest);
    if glib::g_mkdir_with_parents(dir, 0o700) != 0 {
        set_error(error, IO_ERROR_FAILED, &format_s(&tr("cannot create %s"), cstr(dir).unwrap_or_default()));
        glib::g_free(dir.cast());
        return false;
    }
    glib::g_free(dir.cast());
    let data = if data.is_empty() { c"".to_bytes() } else { data };
    g_file_set_contents(dest, data.as_ptr().cast(), data.len() as isize, error) != 0
}

unsafe fn extract_zip(archive: *const c_char, entry: *const c_char, dest: *const c_char, max_size: u64, error: *mut GError) -> bool {
    let zip = zip_reader::zip_reader_open(archive, error);
    if zip.is_null() {
        return false;
    }
    let ok = extract_zip_entry(zip, entry, dest, max_size, error);
    zip_reader::zip_reader_free(zip);
    ok
}

unsafe fn extract_zip_entry(zip: *mut zip_reader::ZipReader, entry: *const c_char, dest: *const c_char, max_size: u64, error: *mut GError) -> bool {
    if zip_reader::zip_reader_has(zip, entry) == 0 {
        set_error(error, IO_ERROR_FAILED, &format_s(&tr("no such entry: %s"), cstr(entry).unwrap_or_default()));
        return false;
    }
    let size = zip_reader::zip_reader_get_size(zip, entry);
    if size >= 0 && size as u64 > max_size {
        let text = glib::take(g_format_size(size as u64)).unwrap_or_default();
        set_error(error, IO_ERROR_FAILED, &format_s(&tr("entry too large (%s)"), &text));
        return false;
    }
    let data = zip_reader::zip_reader_read(zip, entry, max_size as usize, error);
    if data.is_null() {
        return false;
    }
    let mut len = 0usize;
    let bytes = g_bytes_get_data(data, &mut len).cast::<u8>();
    let slice = if bytes.is_null() || len == 0 { &[][..] } else { std::slice::from_raw_parts(bytes, len) };
    let ok = write_dest(dest, slice, error);
    g_bytes_unref(data);
    ok
}

#[cfg(have_libarchive)]
mod libarchive {
    use super::{format_s, set_error, write_dest, GError, IO_ERROR_FAILED};
    use crate::gettext::tr;
    use crate::glib::{self, cstr, Gboolean};
    use std::ffi::{c_char, c_int, c_void};
    use std::ptr::null_mut;

    const NOT_SUPPORTED: c_int = 15;
    const CANCELLED: c_int = 19;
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

        fn g_cancellable_is_cancelled(cancellable: *mut c_void) -> Gboolean;
        fn g_format_size(size: u64) -> *mut c_char;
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
        unsafe fn error_string(&self) -> Option<&[u8]> {
            cstr(archive_error_string(self.0))
        }
    }

    pub(super) unsafe fn extract(archive: *const c_char, entry: &[u8], dest: *const c_char, max_size: u64, cancellable: *mut c_void, error: *mut GError) -> bool {
        let a = Reader(archive_read_new());
        archive_read_support_filter_all(a.0);
        archive_read_support_format_all(a.0);
        if archive_read_open_filename(a.0, archive, 64 * 1024) != ARCHIVE_OK {
            let unknown = tr("unknown archive format");
            set_error(error, NOT_SUPPORTED, a.error_string().unwrap_or(unknown.to_bytes()));
            return false;
        }
        let mut ok = false;
        let mut found = false;
        let mut ae = null_mut();
        while archive_read_next_header(a.0, &mut ae) == ARCHIVE_OK {
            if g_cancellable_is_cancelled(cancellable) != 0 {
                set_error(error, CANCELLED, tr("cancelled").to_bytes());
                break;
            }
            let mut name = archive_entry_pathname_utf8(ae);
            if name.is_null() {
                name = archive_entry_pathname(ae);
            }
            let valid = glib::take(glib::g_utf8_make_valid(if name.is_null() { c"".as_ptr() } else { name }, -1)).unwrap_or_default();
            if valid != entry {
                archive_read_data_skip(a.0);
                continue;
            }
            found = true;
            if archive_entry_filetype(ae) as u32 != AE_IFREG {
                set_error(error, IO_ERROR_FAILED, &format_s(&tr("not a regular file: %s"), entry));
                break;
            }
            if archive_entry_size_is_set(ae) != 0 && archive_entry_size(ae) as u64 > max_size {
                let text = glib::take(g_format_size(archive_entry_size(ae) as u64)).unwrap_or_default();
                set_error(error, IO_ERROR_FAILED, &format_s(&tr("entry too large (%s)"), &text));
                break;
            }
            let mut buf: Vec<u8> = Vec::new();
            let mut chunk = vec![0u8; CHUNK];
            let mut read_ok = true;
            loop {
                let n = archive_read_data(a.0, chunk.as_mut_ptr().cast(), CHUNK);
                if n == 0 {
                    break;
                }
                // guint arithmetic, as the C
                if n < 0 || (buf.len() as u32).wrapping_add(n as u32) as u64 > max_size || g_cancellable_is_cancelled(cancellable) != 0 {
                    let message: &[u8] = match a.error_string() {
                        Some(e) if n < 0 => e,
                        _ => b"cannot read the entry",
                    };
                    set_error(error, IO_ERROR_FAILED, message);
                    read_ok = false;
                    break;
                }
                buf.extend_from_slice(&chunk[..n as usize]);
            }
            if read_ok {
                ok = write_dest(dest, &buf, error);
            }
            break;
        }
        if !found && !error.is_null() && (*error).is_null() {
            set_error(error, IO_ERROR_FAILED, &format_s(&tr("no such entry: %s"), entry));
        }
        ok
    }
}

/// # Safety
/// `archive`, `entry` and `dest` are C strings; `cancellable` NULL or a
/// GCancellable; `error` NULL or a GError** to fill.
pub unsafe extern "C" fn archive_extract_entry(archive: *const c_char, entry: *const c_char, dest: *const c_char, max_size: u64, cancellable: *mut c_void, error: *mut GError) -> Gboolean {
    let path = cstr(archive).unwrap_or_default();
    let Ok(mut f) = std::fs::File::open(glib::path_from_bytes(path)) else {
        set_error(error, IO_ERROR_FAILED, &format_s(&tr("cannot open %s"), path));
        return 0;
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
        return extract_zip(archive, entry, dest, max_size, error) as Gboolean;
    }
    #[cfg(have_libarchive)]
    {
        libarchive::extract(archive, cstr(entry).unwrap_or_default(), dest, max_size, cancellable, error) as Gboolean
    }
    #[cfg(not(have_libarchive))]
    {
        let _ = cancellable;
        set_error(error, IO_ERROR_NOT_SUPPORTED, tr("this format needs libarchive").to_bytes());
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean() {
        assert_eq!(clean_path(b"a//./b/"), Some(b"a/b".to_vec()));
        assert_eq!(clean_path(b"a/../b"), None);
        assert_eq!(clean_path(b"./"), None);
        assert!(has_suffix_ci(b"x.ZIP", b".zip"));
        assert!(!has_suffix_ci(b".zip", b".zip"));
    }
}
