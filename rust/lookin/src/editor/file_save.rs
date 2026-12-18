//! Saving edited text in place (editor/file_save.rs)

use crate::core::vfs;
use crate::glib::{self, Gboolean};
use gtk4::glib::translate::from_glib_full;
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::path::{Path, PathBuf};

const W_OK: c_int = 2;
const SET_CONTENTS_CONSISTENT: c_int = 1;

extern "C" {
    fn g_access(filename: *const c_char, mode: c_int) -> c_int;
    fn g_file_set_contents_full(filename: *const c_char, contents: *const c_char, length: isize, flags: c_int, mode: c_int, error: *mut *mut c_void) -> Gboolean;
    fn g_bytes_unref(bytes: *mut c_void);
}

/// The file a chain of symbolic links ends at (path itself when it is not
/// a link); gives up after a few hops (a loop then fails at the write)
fn resolve_links(path: &[u8]) -> PathBuf {
    let mut current = glib::path_from_bytes(path);
    for _ in 0..32 {
        let Ok(target) = std::fs::read_link(&current) else { break };
        current = if target.is_absolute() { target } else { current.parent().map_or(target.clone(), |d| d.join(&target)) };
    }
    current
}

/// "<path> is read-only" (G_FILE_ERROR_ACCES)
fn read_only(path: &[u8]) -> gtk4::glib::Error {
    let message = format!("{} is read-only", String::from_utf8_lossy(path));
    gtk4::glib::Error::new(gtk4::glib::FileError::Acces, &message)
}

/// A failure's GError, "error" when it gave none
fn failure(error: Option<gtk4::glib::Error>) -> gtk4::glib::Error {
    error.unwrap_or_else(|| gtk4::glib::Error::new(gtk4::gio::IOErrorEnum::Failed, "error"))
}

/// A remote machine's file over SFTP (never the local folder it is seen
/// at); None for a local path
fn save_remote(path: &CStr, text: &[u8]) -> Option<Result<(), gtk4::glib::Error>> {
    let mut err = std::ptr::null_mut();
    // SAFETY: a C string, a GBytes of ours unreffed once, an error location
    // whose GError is taken over
    let (ok, error): (bool, Option<gtk4::glib::Error>) = unsafe {
        if vfs::vfs_is_remote(path.as_ptr()) == 0 {
            return None;
        }
        let bytes = glib::bytes_new(text);
        let ok = vfs::vfs_write(path.as_ptr(), bytes, 0o644, &mut err); // links followed, mode kept, atomic
        g_bytes_unref(bytes);
        (ok != 0, from_glib_full(err.cast::<gtk4::glib::ffi::GError>()))
    };
    if ok {
        return Some(Ok(()));
    }
    let error = failure(error);
    if error.matches(gtk4::gio::IOErrorEnum::PermissionDenied) {
        return Some(Err(read_only(path.to_bytes())));
    }
    Some(Err(error))
}

/// g_file_set_contents_full(), G_FILE_SET_CONTENTS_CONSISTENT, of a file
/// that exists (refused when it cannot be written: g_access() W_OK) or not
fn write_local(path: &CStr, text: &[u8], exists: bool, mode: c_int) -> Result<(), gtk4::glib::Error> {
    let mut err = std::ptr::null_mut();
    // SAFETY: a C string, text and its length, an error location whose
    // GError is taken over
    let (ok, error): (bool, Option<gtk4::glib::Error>) = unsafe {
        if exists && g_access(path.as_ptr(), W_OK) != 0 {
            return Err(read_only(path.to_bytes()));
        }
        let ok = g_file_set_contents_full(path.as_ptr(), text.as_ptr().cast(), text.len() as isize, SET_CONTENTS_CONSISTENT, mode, &mut err);
        (ok != 0, from_glib_full(err.cast::<gtk4::glib::ffi::GError>()))
    };
    if ok {
        Ok(())
    } else {
        Err(failure(error))
    }
}

/// Write text into the file at path, in place: a remote machine's file over
/// SFTP; a local one at the end of its symbolic links, its mode kept, a
/// read-only one refused (G_FILE_ERROR_ACCES)
pub fn file_save_text(path: &[u8], text: &[u8]) -> Result<(), gtk4::glib::Error> {
    if let Some(saved) = save_remote(&glib::cstring(path), text) {
        return saved;
    }
    let target: PathBuf = resolve_links(path);
    let target_bytes = glib::path_bytes(Path::new(&target)).into_owned();
    let t = CString::new(target_bytes.clone()).unwrap_or_default();
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut mode: c_int = 0o666;
    let meta = std::fs::metadata(&target);
    if let Ok(m) = &meta {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            mode = (m.permissions().mode() & 0o7777) as c_int;
        }
        #[cfg(not(unix))]
        let _ = m;
    }
    write_local(&t, text, meta.is_ok(), mode)
}
