//! Local copies of remote files (core/vfs_cache.rs): read over SFTP once
//! into the cache folder, used again while the remote size and date stay
//! the same; the least recently used copies go past a limit. Worker
//! threads.

use super::vfs::{vfs_read_range, vfs_stat, VfsEntry};
use crate::gettext::tr;
use crate::glib;
use gtk4::gio::{Cancellable, IOErrorEnum};
use gtk4::glib::translate::{from_glib_full, ToGlibPtr};
use gtk4::glib::{Bytes, Checksum, ChecksumType, Error};
use std::collections::HashSet;
use std::io::Write;
use std::ptr::null_mut;
use std::sync::{Condvar, Mutex};

/// "<size> <mtime>" of the remote file copied
const STAMP_FILE: &[u8] = b".stamp";
/// Read over SFTP and written a piece at a time
const PIECE_BYTES: u64 = 8 * 1024 * 1024;

fn build(a: &[u8], b: &[u8]) -> Vec<u8> {
    glib::build_filename(a, b)
}

fn io_error(code: IOErrorEnum, message: &std::ffi::CStr) -> Error {
    Error::new(code, &message.to_string_lossy())
}

/// The GError of a vfs call, taken
fn take_error(error: *mut std::ffi::c_void) -> Error {
    if error.is_null() {
        return Error::new(IOErrorEnum::Failed, "error");
    }
    // SAFETY: a GError set by the call, handed over
    unsafe { from_glib_full(error.cast::<gtk4::glib::ffi::GError>()) }
}

/// The stat of a remote path over SFTP
fn stat(path: &std::ffi::CStr, cancel: Option<&Cancellable>) -> Result<VfsEntry, Error> {
    let mut e = VfsEntry { name: null_mut(), is_dir: 0, is_link: 0, mtime: 0, size: 0 };
    let mut error = null_mut();
    let cancel: *mut gtk4::gio::ffi::GCancellable = cancel.to_glib_none().0;
    // SAFETY: a C string, an entry and an error location of ours
    let ok = unsafe { vfs_stat(path.as_ptr(), &mut e, cancel.cast(), &mut error) } != 0;
    if ok { Ok(e) } else { Err(take_error(error)) }
}

/// max bytes from off of a remote file over SFTP
fn read_range(path: &std::ffi::CStr, off: u64, max: u64, cancel: Option<&Cancellable>) -> Result<Bytes, Error> {
    let mut error = null_mut();
    let cancel: *mut gtk4::gio::ffi::GCancellable = cancel.to_glib_none().0;
    // SAFETY: a C string and an error location of ours; the GBytes and the
    // error handed over
    unsafe {
        let piece = vfs_read_range(path.as_ptr(), off, max, null_mut(), cancel.cast(), &mut error);
        if piece.is_null() { Err(take_error(error)) } else { Ok(from_glib_full(piece.cast::<gtk4::glib::ffi::GBytes>())) }
    }
}

fn os(path: &[u8]) -> std::path::PathBuf {
    glib::path_from_bytes(path)
}

/// The seconds of a file's date
#[cfg(unix)]
fn mtime_of(m: &std::fs::Metadata) -> i64 {
    std::os::unix::fs::MetadataExt::mtime(m)
}

#[cfg(not(unix))]
fn mtime_of(m: &std::fs::Metadata) -> i64 {
    m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64)
}

/// The folder of the copies (app_cache_path()/remote-files)
pub fn vfs_cache_dir() -> Vec<u8> {
    cache_dir()
}

fn cache_dir() -> Vec<u8> {
    let cache = crate::glib::path_bytes(&crate::core::app_paths::app_cache_path()).into_owned();
    build(&cache, b"remote-files")
}

/// The copy folders being made or checked: one copy of a file at a time
/// (two workers copying the same picture would write the same .part)
static BUSY: Mutex<Option<HashSet<Vec<u8>>>> = Mutex::new(None);
static BUSY_DONE: Condvar = Condvar::new();

fn busy_enter(dir: &[u8]) {
    let mut busy = BUSY.lock().unwrap_or_else(|e| e.into_inner());
    while busy.as_ref().is_some_and(|b| b.contains(dir)) {
        busy = BUSY_DONE.wait(busy).unwrap_or_else(|e| e.into_inner());
    }
    busy.get_or_insert_with(HashSet::new).insert(dir.to_vec());
}

fn busy_leave(dir: &[u8]) {
    let mut busy = BUSY.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(b) = busy.as_mut() {
        b.remove(dir);
    }
    BUSY_DONE.notify_all();
}

fn busy_now(dir: &[u8]) -> bool {
    BUSY.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|b| b.contains(dir))
}

fn local_size_is(local: &[u8], size: i64) -> bool {
    std::fs::metadata(os(local)).is_ok_and(|m| m.is_file() && m.len() as i64 == size)
}

/// <cache>/<sha1 of path, 16 digits>: one folder per remote file
fn copy_dir(path: &[u8]) -> Vec<u8> {
    let mut sum = Checksum::new(ChecksumType::Sha1).expect("SHA-1");
    sum.update(path);
    let sum = sum.string().map(|s| s.into_bytes()).unwrap_or_default();
    build(&cache_dir(), &sum[..sum.len().min(16)])
}

/// path copied to local, a piece at a time (never the whole file in memory)
fn copy_pieces(path: &std::ffi::CStr, mut size: u64, local: &[u8], cancel: Option<&Cancellable>) -> Result<(), Error> {
    let mut part = local.to_vec();
    part.extend_from_slice(b".part");
    let Ok(mut f) = std::fs::File::create(os(&part)) else {
        return Err(io_error(IOErrorEnum::Failed, &tr("the cache folder cannot be made")));
    };
    let mut result = Ok(());
    let mut off = 0u64;
    while result.is_ok() && off < size {
        let n = match read_range(path, off, PIECE_BYTES, cancel) {
            Ok(piece) => {
                if piece.is_empty() {
                    size = off; // shorter now: the end
                } else if f.write_all(&piece).is_err() {
                    result = Err(io_error(IOErrorEnum::NoSpace, &tr("the copy cannot be written")));
                }
                piece.len()
            }
            Err(e) => {
                result = Err(e);
                0
            }
        };
        off += n as u64;
    }
    drop(f); // written unbuffered: closed
    if result.is_ok() && std::fs::rename(os(&part), os(local)).is_err() {
        result = Err(io_error(IOErrorEnum::Failed, &tr("the copy cannot be written")));
    }
    if result.is_err() {
        let _ = std::fs::remove_file(os(&part));
    }
    result
}

/// The local copy of the remote file at path, made or reused
pub fn vfs_cache_copy(path: &[u8], max_bytes: u64, cancel: Option<&Cancellable>) -> Result<Vec<u8>, Error> {
    let cpath = glib::cstring(path);
    let path = cpath.to_bytes();
    let e = stat(&cpath, cancel)?;
    if e.is_dir != 0 {
        return Err(io_error(IOErrorEnum::IsDirectory, &tr("a folder, not a file")));
    }
    if e.size as u64 > max_bytes {
        return Err(io_error(IOErrorEnum::NoSpace, &tr("the file is too large to copy")));
    }
    let dir = copy_dir(path);
    let local = build(&dir, glib::basename(path));
    let stamp_path = build(&dir, STAMP_FILE);
    let stamp = format!("{} {}", e.size, e.mtime);

    busy_enter(&dir);
    let fresh = std::fs::read(os(&stamp_path)).is_ok_and(|old| glib::until_nul(&old) == stamp.as_bytes())
        && local_size_is(&local, e.size); // a copy cut short is made again
    let result = if fresh {
        // its date: recently used, trimmed last
        let _ = gtk4::glib::file_set_contents(os(&stamp_path), stamp.as_bytes());
        Ok(local)
    } else {
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        if builder.create(os(&dir)).is_err() {
            Err(io_error(IOErrorEnum::Failed, &tr("the cache folder cannot be made")))
        } else {
            let _ = std::fs::remove_file(os(&stamp_path)); // no stamp while the copy changes
            copy_pieces(&cpath, e.size as u64, &local, cancel)
                .and_then(|()| gtk4::glib::file_set_contents(os(&stamp_path), stamp.as_bytes()))
                .map(|()| local)
        }
    };
    busy_leave(&dir);
    result
}

struct Copy {
    dir: Vec<u8>,
    used: i64, // the stamp's time: when last used
    bytes: u64,
}

/// Remove a copy's folder (its files; never deeper)
fn remove_copy(dir: &[u8]) {
    if let Ok(entries) = std::fs::read_dir(os(dir)) {
        for entry in entries.flatten() {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    let _ = std::fs::remove_dir(os(dir));
}

/// Remove the least recently used copies until they take at most
/// max_bytes; how many were removed
pub fn vfs_cache_trim(max_bytes: u64) -> u32 {
    let base = cache_dir();
    let Ok(entries) = std::fs::read_dir(os(&base)) else { return 0 };
    let mut copies = Vec::new();
    let mut total = 0u64;
    for entry in entries.flatten() {
        let mut c = Copy { dir: build(&base, &glib::path_bytes(std::path::Path::new(&entry.file_name()))), used: 0, bytes: 0 };
        if let Ok(files) = std::fs::read_dir(os(&c.dir)) {
            for f in files.flatten() {
                if let Ok(m) = std::fs::metadata(f.path()) {
                    c.bytes = c.bytes.wrapping_add(m.len());
                    if *glib::path_bytes(std::path::Path::new(&f.file_name())) == *STAMP_FILE {
                        c.used = mtime_of(&m);
                    }
                }
            }
        }
        total = total.wrapping_add(c.bytes);
        copies.push(c);
    }
    copies.sort_by_key(|c| c.used);
    let mut removed = 0;
    for c in &copies {
        if total <= max_bytes {
            break;
        }
        if busy_now(&c.dir) {
            continue; // being made: kept
        }
        remove_copy(&c.dir);
        total = total.wrapping_sub(c.bytes);
        removed += 1;
    }
    removed
}
