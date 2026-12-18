//! The bytes of a file for a preview, local or remote (preview/preview_source.rs):
//! read on a worker thread, from the disk or over SFTP for the file of a
//! remote machine (vfs.rs). No AppData, no widgets.

use crate::core::vfs::{vfs_is_remote, vfs_read, vfs_stat, VfsEntry};
use crate::core::vfs_cache::{vfs_cache_copy, vfs_cache_trim};
use crate::preview::preview_cache::{stamp_of, FileStamp};
use crate::glib::{Gboolean, FALSE, TRUE};
use gtk4::glib::ffi as gffi;
use std::ffi::{c_char, c_void};
use std::ptr::null_mut;

/// Larger files: the mount
const COPY_MAX_BYTES: u64 = 64 * 1024 * 1024;
/// Video, audio
const PLAYER_COPY_MAX_BYTES: u64 = 512 * 1024 * 1024;
/// The copies kept, in all
const CACHE_MAX_BYTES: u64 = 1 << 30;
const IMAGE_COPY_MAX_BYTES: u64 = 16 * 1024 * 1024;
use crate::core::app_types::PREVIEW_BYTES;

/// G_FILE_TEST_IS_REGULAR
use gtk4::glib::ffi::G_FILE_TEST_IS_REGULAR as FILE_TEST_IS_REGULAR;

/// The opaque PreviewSource of the header
pub struct PreviewSource {
    /// A local file (or the mount)
    fp: *mut libc::FILE,
    /// A remote file's bytes
    mem: *mut gffi::GBytes,
    pos: usize,
}

/// The stamp of path (as file_stamp_read(); a remote file's has no inode)
pub unsafe extern "C" fn preview_source_stamp(path: *const c_char, stamp: *mut FileStamp) -> Gboolean {
    if !path.is_null() && vfs_is_remote(crate::glib::cstr(path).unwrap_or_default()) {
        let mut e: VfsEntry = std::mem::zeroed();
        let mut error: *mut c_void = null_mut();
        if vfs_stat(path, &mut e, null_mut(), &mut error) != 0 {
            (*stamp).size = e.size;
            (*stamp).mtime_ns = e.mtime.wrapping_mul(1_000_000_000);
            (*stamp).inode = 0;
            return TRUE;
        }
        gffi::g_error_free(error as *mut gffi::GError);
        return FALSE;
    }
    match crate::glib::cstr(path).and_then(stamp_of) {
        Some(s) => {
            *stamp = s;
            TRUE
        }
        None => FALSE,
    }
}

/// path opened for reading, NULL when it cannot be read: a remote file is
/// read at once (its first PREVIEW_BYTES when head, else all of it), a local
/// one as it is read
pub unsafe extern "C" fn preview_source_open(path: *const c_char, head: Gboolean, cancel: *mut c_void) -> *mut PreviewSource {
    if path.is_null() {
        return null_mut();
    }
    if vfs_is_remote(crate::glib::cstr(path).unwrap_or_default()) {
        let mut error: *mut c_void = null_mut();
        let bytes = vfs_read(path, if head != 0 { PREVIEW_BYTES as u64 } else { u64::MAX }, null_mut(), cancel, &mut error);
        if !bytes.is_null() {
            return Box::into_raw(Box::new(PreviewSource { fp: null_mut(), mem: bytes as *mut gffi::GBytes, pos: 0 }));
        }
        gffi::g_error_free(error as *mut gffi::GError);
        return null_mut();
    }
    let fp = libc::fopen(path, c"rb".as_ptr());
    if fp.is_null() {
        return null_mut();
    }
    Box::into_raw(Box::new(PreviewSource { fp, mem: null_mut(), pos: 0 }))
}

/// Up to n bytes into buf; 0 at the end
pub unsafe extern "C" fn preview_source_read(src: *mut PreviewSource, buf: *mut c_void, n: usize) -> usize {
    let src = &mut *src;
    if !src.fp.is_null() {
        return libc::fread(buf, 1, n, src.fp);
    }
    let mut len: usize = 0;
    let data = gffi::g_bytes_get_data(src.mem, &mut len) as *const u8;
    // As the C: len - pos never goes below 0 (pos never passes len)
    let k = n.min(len.wrapping_sub(src.pos));
    if k > 0 {
        std::ptr::copy_nonoverlapping(data.add(src.pos), buf as *mut u8, k);
    }
    src.pos += k;
    k
}

pub unsafe extern "C" fn preview_source_close(src: *mut PreviewSource) {
    if src.is_null() {
        return;
    }
    let src = Box::from_raw(src);
    if !src.fp.is_null() {
        libc::fclose(src.fp);
    }
    if !src.mem.is_null() {
        gffi::g_bytes_unref(src.mem);
    }
}

/// For image_file_set_func() (image_utils.rs): the file to decode for a
/// picture of a document; a remote machine's picture is copied (up to 16 MB)
/// off the main thread only, and none on it. Caller frees.
pub unsafe extern "C" fn preview_source_image_file(path: *const c_char) -> *mut c_char {
    if path.is_null() {
        return null_mut();
    }
    if !vfs_is_remote(crate::glib::cstr(path).unwrap_or_default()) {
        return if gffi::g_file_test(path, FILE_TEST_IS_REGULAR) != 0 { gffi::g_strdup(path) } else { null_mut() };
    }
    if gffi::g_main_context_is_owner(gffi::g_main_context_default()) != 0 {
        return null_mut();
    }
    match vfs_cache_copy(crate::glib::cstr(path).unwrap_or_default(), IMAGE_COPY_MAX_BYTES, None) {
        Ok(local) => {
            vfs_cache_trim(CACHE_MAX_BYTES);
            crate::glib::strdup(&local)
        }
        Err(_) => null_mut(),
    }
}

/// A local copy of a remote machine's file (up to 64 MB, 512 MB for a
/// player), NULL when path is not remote or cannot be copied (error says
/// why, unset when path is not remote). Caller frees.
pub unsafe extern "C" fn preview_source_local(path: *const c_char, player: Gboolean, cancel: *mut c_void,
                                              error: *mut *mut c_void) -> *mut c_char {
    if path.is_null() || !vfs_is_remote(crate::glib::cstr(path).unwrap_or_default()) {
        return null_mut();
    }
    let cancel: Option<gtk4::gio::Cancellable> = gtk4::glib::translate::from_glib_none(cancel.cast::<gtk4::gio::ffi::GCancellable>());
    match vfs_cache_copy(crate::glib::cstr(path).unwrap_or_default(), if player != 0 { PLAYER_COPY_MAX_BYTES } else { COPY_MAX_BYTES }, cancel.as_ref()) {
        Ok(local) => {
            vfs_cache_trim(CACHE_MAX_BYTES);
            crate::glib::strdup(&local)
        }
        Err(e) => {
            gffi::g_propagate_error(error.cast(), gtk4::glib::translate::ToGlibPtr::to_glib_full(&e));
            null_mut()
        }
    }
}
