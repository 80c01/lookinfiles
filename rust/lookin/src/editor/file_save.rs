//! Saving edited text in place (src/editor/file_save.h)

use crate::core::vfs;
use crate::glib::{self, cstr, Gboolean};
use std::ffi::{c_char, c_int, c_void, CString};
use std::path::PathBuf;

const W_OK: c_int = 2;
use gtk4::glib::ffi::G_FILE_ERROR_ACCES as FILE_ERROR_ACCES;
use gtk4::gio::ffi::G_IO_ERROR_PERMISSION_DENIED as IO_ERROR_PERMISSION_DENIED;
const SET_CONTENTS_CONSISTENT: c_int = 1;

extern "C" {
    fn g_access(filename: *const c_char, mode: c_int) -> c_int;
    fn g_file_set_contents_full(filename: *const c_char, contents: *const c_char, length: isize, flags: c_int, mode: c_int, error: *mut *mut c_void) -> Gboolean;
    fn g_set_error(error: *mut *mut c_void, domain: u32, code: c_int, format: *const c_char, ...);
    fn g_file_error_quark() -> u32;
    fn g_io_error_quark() -> u32;
    fn g_error_matches(error: *const c_void, domain: u32, code: c_int) -> Gboolean;
    fn g_propagate_error(dest: *mut *mut c_void, src: *mut c_void);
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

/// # Safety
/// `error` is NULL or a GError location.
unsafe fn read_only(error: *mut *mut c_void, path: &[u8]) {
    let p = glib::cstring(path);
    g_set_error(error, g_file_error_quark(), FILE_ERROR_ACCES, c"%s is read-only".as_ptr(), p.as_ptr());
}

/// A remote machine's file over SFTP (never the local folder it is seen at)
unsafe fn save_remote(path: *const c_char, text: &[u8], error: *mut *mut c_void) -> Gboolean {
    let bytes = glib::bytes_new(text);
    let mut err: *mut c_void = std::ptr::null_mut();
    let ok = vfs::vfs_write(path, bytes, 0o644, &mut err); // links followed, mode kept, atomic
    g_bytes_unref(bytes);
    if ok != 0 {
        if !err.is_null() {
            glib::g_error_free(err);
        }
    } else if g_error_matches(err, g_io_error_quark(), IO_ERROR_PERMISSION_DENIED) != 0 {
        read_only(error, cstr(path).unwrap_or_default());
        glib::g_error_free(err);
    } else {
        g_propagate_error(error, err);
    }
    ok
}

/// # Safety
/// `path` and `text` are C strings (text holds len bytes when len >= 0);
/// `error` is NULL or a GError location.
pub unsafe extern "C" fn file_save_text(path: *const c_char, text: *const c_char, len: isize, error: *mut *mut c_void) -> Gboolean {
    let (Some(p), false) = (cstr(path), text.is_null()) else {
        glib::return_if_fail_warning(c"file_save_text", c"path != NULL && text != NULL");
        return 0;
    };
    let data: &[u8] = if len >= 0 { std::slice::from_raw_parts(text.cast(), len as usize) } else { cstr(text).unwrap_or_default() };
    if vfs::vfs_is_remote(path) != 0 {
        return save_remote(path, data, error);
    }
    let target = resolve_links(p);
    let target_bytes = glib::path_bytes(&target).into_owned();
    let t = CString::new(target_bytes.clone()).unwrap_or_default();
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut mode: c_int = 0o666;
    if let Ok(m) = std::fs::metadata(&target) {
        if g_access(t.as_ptr(), W_OK) != 0 {
            read_only(error, &target_bytes);
            return 0;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            mode = (m.permissions().mode() & 0o7777) as c_int;
        }
        #[cfg(not(unix))]
        let _ = m;
    }
    g_file_set_contents_full(t.as_ptr(), text, len, SET_CONTENTS_CONSISTENT, mode, error)
}
