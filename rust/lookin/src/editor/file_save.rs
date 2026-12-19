//! Saving edited text in place (editor/file_save.rs)

use crate::core::vfs;
use crate::glib;
use gtk4::glib::translate::{from_glib_full, ToGlibPtr};
use std::ffi::{c_int, CStr};
use std::path::{Path, PathBuf};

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
    // SAFETY: a C string, a GBytes of ours (vfs_write() takes its own ref), an error location
    // whose GError is taken over
    let (ok, error): (bool, Option<gtk4::glib::Error>) = unsafe {
        if !vfs::vfs_is_remote(path.to_bytes()) {
            return None;
        }
        let bytes = gtk4::glib::Bytes::from(text);
        let ok = vfs::vfs_write(path.as_ptr(), ToGlibPtr::<*const gtk4::glib::ffi::GBytes>::to_glib_none(&bytes).0 as *mut std::ffi::c_void, 0o644, &mut err); // links followed, mode kept, atomic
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

/// The file at path cannot be written (g_access() W_OK: access() on Unix,
/// the read-only attribute on Windows)
fn not_writable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        nix::unistd::access(path, nix::unistd::AccessFlags::W_OK).is_err()
    }
    #[cfg(not(unix))]
    {
        std::fs::metadata(path).map_or(true, |m| m.permissions().readonly())
    }
}

/// g_file_set_contents_full(), G_FILE_SET_CONTENTS_CONSISTENT, of a file
/// that exists (refused when it cannot be written) or not
fn write_local(path: &Path, text: &[u8], exists: bool, mode: c_int) -> Result<(), gtk4::glib::Error> {
    if exists && not_writable(path) {
        return Err(read_only(&glib::path_bytes(path)));
    }
    gtk4::glib::file_set_contents_full(path, text, gtk4::glib::FileSetContentsFlags::CONSISTENT, mode)
}

/// Write text into the file at path, in place: a remote machine's file over
/// SFTP; a local one at the end of its symbolic links, its mode kept, a
/// read-only one refused (G_FILE_ERROR_ACCES)
pub fn file_save_text(path: &[u8], text: &[u8]) -> Result<(), gtk4::glib::Error> {
    if let Some(saved) = save_remote(&glib::cstring(path), text) {
        return saved;
    }
    let target: PathBuf = resolve_links(path);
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
    write_local(&target, text, meta.is_ok(), mode)
}
