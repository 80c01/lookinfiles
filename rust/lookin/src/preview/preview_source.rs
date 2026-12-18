//! The bytes of a file for a preview, local or remote (preview/preview_source.rs):
//! read on a worker thread, from the disk or over SFTP for the file of a
//! remote machine (vfs.rs). No AppData, no widgets.

use crate::core::app_types::PREVIEW_BYTES;
use crate::core::vfs::{vfs_is_remote, vfs_read, vfs_stat, VfsEntry};
use crate::core::vfs_cache::{vfs_cache_copy, vfs_cache_trim};
use crate::glib::{cstr, cstring, path_from_bytes};
use crate::media::image_utils::image_file_set_func;
use crate::preview::preview_cache::{stamp_of, FileStamp};
use gtk4::gio;
use gtk4::glib;
use gtk4::glib::translate::from_glib_full;
use gtk4::prelude::*;
use std::ffi::{c_char, c_void, CStr};
use std::io::Read;
use std::ptr::null_mut;

/// Larger files: the mount
const COPY_MAX_BYTES: u64 = 64 * 1024 * 1024;
/// Video, audio
const PLAYER_COPY_MAX_BYTES: u64 = 512 * 1024 * 1024;
/// The copies kept, in all
const CACHE_MAX_BYTES: u64 = 1 << 30;
const IMAGE_COPY_MAX_BYTES: u64 = 16 * 1024 * 1024;

// --- The remote files (vfs.rs, still C-shaped) ---

fn cancel_ptr(cancel: Option<&gio::Cancellable>) -> *mut c_void {
    cancel.map_or(null_mut(), |c| c.as_ptr().cast())
}

fn is_remote(path: &CStr) -> bool {
    vfs_is_remote(path.to_bytes())
}

/// The size and modification time (s) of a remote file
fn remote_stat(path: &CStr) -> Option<(i64, i64)> {
    // SAFETY: a C string, an entry to fill (its name is not set by a stat)
    // and an error location, freed
    unsafe {
        let mut e: VfsEntry = std::mem::zeroed();
        let mut error: *mut c_void = null_mut();
        if vfs_stat(path.as_ptr(), &mut e, null_mut(), &mut error) != 0 {
            return Some((e.size, e.mtime));
        }
        drop(from_glib_full::<_, TakeError>(error as *mut glib::ffi::GError));
        None
    }
}

/// The first max bytes of a remote file
fn remote_read(path: &CStr, max: u64, cancel: Option<&gio::Cancellable>) -> Option<glib::Bytes> {
    // SAFETY: a C string, a GCancellable or NULL, an error location; the
    // result is a new GBytes or NULL (then the error is set, freed)
    unsafe {
        let mut error: *mut c_void = null_mut();
        let bytes = vfs_read(path.as_ptr(), max, null_mut(), cancel_ptr(cancel), &mut error);
        if bytes.is_null() {
            drop(from_glib_full::<_, TakeError>(error as *mut glib::ffi::GError));
            return None;
        }
        Some(from_glib_full(bytes as *mut glib::ffi::GBytes))
    }
}

/// A local copy of a remote file of at most max bytes (vfs_cache.rs)
fn cache_copy(path: &CStr, max: u64, cancel: Option<&gio::Cancellable>) -> Result<Vec<u8>, glib::Error> {
    vfs_cache_copy(path.to_bytes(), max, cancel)
}

/// The error set at a GError location (handed over), if any
type TakeError = Option<glib::Error>;

// --- API ---

/// The stamp of path (as stamp_of(); a remote file's has no inode)
pub fn preview_source_stamp(path: &[u8]) -> Option<FileStamp> {
    let c = cstring(path);
    if is_remote(&c) {
        let (size, mtime) = remote_stat(&c)?;
        return Some(FileStamp { size, mtime_ns: mtime.wrapping_mul(1_000_000_000), inode: 0 });
    }
    stamp_of(path)
}

enum Source {
    /// A local file (or the mount)
    File(std::fs::File),
    /// A remote file's bytes, and how many were read
    Mem(glib::Bytes, usize),
}

/// A file opened for a preview
pub struct PreviewSource(Source);

impl PreviewSource {
    /// path opened for reading, None when it cannot be read: a remote file
    /// is read at once (its first PREVIEW_BYTES when head, else all of it),
    /// a local one as it is read
    pub fn open(path: &[u8], head: bool, cancel: Option<&gio::Cancellable>) -> Option<PreviewSource> {
        let c = cstring(path);
        if is_remote(&c) {
            let bytes = remote_read(&c, if head { PREVIEW_BYTES as u64 } else { u64::MAX }, cancel)?;
            return Some(PreviewSource(Source::Mem(bytes, 0)));
        }
        std::fs::File::open(path_from_bytes(path)).ok().map(|f| PreviewSource(Source::File(f)))
    }

    /// Up to buf.len() bytes into buf (fewer at the end only); 0 at the end
    pub fn read(&mut self, buf: &mut [u8]) -> usize {
        match &mut self.0 {
            Source::File(f) => {
                let mut len = 0;
                while len < buf.len() {
                    match f.read(&mut buf[len..]) {
                        Ok(0) => break,
                        Ok(n) => len += n,
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                        Err(_) => break,
                    }
                }
                len
            }
            Source::Mem(bytes, pos) => {
                let rest = &bytes[*pos..];
                let k = buf.len().min(rest.len());
                buf[..k].copy_from_slice(&rest[..k]);
                *pos += k;
                k
            }
        }
    }
}

/// The file to decode for a picture of a document; a remote machine's
/// picture is copied (up to 16 MB) off the main thread only, and none on it
pub fn preview_source_image_file(path: &[u8]) -> Option<Vec<u8>> {
    let c = cstring(path);
    if !is_remote(&c) {
        return std::fs::metadata(path_from_bytes(path)).is_ok_and(|m| m.is_file()).then(|| path.to_vec());
    }
    if glib::MainContext::default().is_owner() {
        return None;
    }
    let local = cache_copy(&c, IMAGE_COPY_MAX_BYTES, None).ok()?;
    vfs_cache_trim(CACHE_MAX_BYTES);
    Some(local)
}

/// image_file_set_func()'s function
unsafe extern "C" fn image_file(path: *const c_char) -> *mut c_char {
    cstr(path).and_then(preview_source_image_file).map_or(null_mut(), |p| crate::glib::strdup(&p))
}

/// The pictures of documents through preview_source_image_file() (copies of
/// a remote machine's pictures)
pub fn preview_source_use_for_images() {
    // SAFETY: a function taking a C string and returning a new one or NULL
    unsafe { image_file_set_func(Some(image_file)) };
}

/// A local copy of a remote machine's file (up to 64 MB, 512 MB for a
/// player); None when path is not remote, an error when it cannot be copied
pub fn preview_source_local(path: &[u8], player: bool, cancel: Option<&gio::Cancellable>)
                            -> Result<Option<Vec<u8>>, glib::Error> {
    let c = cstring(path);
    if !is_remote(&c) {
        return Ok(None);
    }
    let local = cache_copy(&c, if player { PLAYER_COPY_MAX_BYTES } else { COPY_MAX_BYTES }, cancel)?;
    vfs_cache_trim(CACHE_MAX_BYTES);
    Ok(Some(local))
}
