//! Saving edited text in place (editor/file_save.rs). The disk may keep a
//! write waiting for seconds (fsync while a project compiles): the UI
//! thread hands its writes to a worker thread. Every write of this module
//! waits for its turn, so that they reach the disk in the order asked.

#![forbid(unsafe_code)]

use crate::core::vfs;
use crate::glib;
use std::ffi::c_int;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// The writes asked and done so far: the one numbered `done` runs
struct Turns {
    asked: u64,
    done: u64,
}

static TURNS: Mutex<Turns> = Mutex::new(Turns { asked: 0, done: 0 });
static TURN_DONE: Condvar = Condvar::new();

fn turns() -> MutexGuard<'static, Turns> {
    TURNS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A place in the order of the writes, given up when dropped
pub struct Turn(u64);

impl Turn {
    /// The next place (the writes asked later wait until it is dropped)
    pub fn take() -> Turn {
        let mut t = turns();
        t.asked += 1;
        Turn(t.asked - 1)
    }

    /// Wait for the writes asked before
    fn wait(&self) {
        drop(TURN_DONE.wait_while(turns(), |t| t.done != self.0));
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        self.wait();
        turns().done += 1;
        TURN_DONE.notify_all();
    }
}

/// Run work (a write) in a worker thread, after the writes asked before;
/// done gets its result on this thread: at once when it is there within
/// patience, else from the main loop
pub fn file_save_in_worker<T: Send + 'static>(patience: Duration, work: impl FnOnce() -> T + Send + 'static,
                                              done: impl FnOnce(T) + 'static) {
    let slot = Arc::new((Mutex::new(None), Condvar::new()));
    let done = Rc::new(RefCell::new(Some(done)));
    let turn = Turn::take();
    let (filled, later, late) = (slot.clone(), slot.clone(), done.clone());
    crate::mainloop::run_in_thread(move || {
        turn.wait();
        let result = work();
        drop(turn);
        *filled.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(result);
        filled.1.notify_all();
    }, move |()| {
        let result = later.0.lock().unwrap_or_else(PoisonError::into_inner).take();
        let done = late.borrow_mut().take();
        if let Some((done, result)) = done.zip(result) {
            done(result);
        }
    });
    if patience.is_zero() {
        return;
    }
    let slot_now = slot.0.lock().unwrap_or_else(PoisonError::into_inner);
    let result = slot.1.wait_timeout_while(slot_now, patience, |r| r.is_none())
        .map_or_else(|e| e.into_inner().0.take(), |(mut r, _)| r.take());
    if let Some(result) = result {
        let done = done.borrow_mut().take();
        if let Some(done) = done {
            done(result);
        }
    }
}

/// Wait for every write asked (at exit)
pub fn file_save_wait() {
    drop(Turn::take());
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
fn save_remote(path: &[u8], text: &[u8]) -> Option<Result<(), gtk4::glib::Error>> {
    if !vfs::vfs_is_remote(path) {
        return None;
    }
    // links followed, mode kept, atomic
    let Err(error) = vfs::vfs_write_contents(path, text, 0o644) else { return Some(Ok(())) };
    let error = failure(error);
    if error.matches(gtk4::gio::IOErrorEnum::PermissionDenied) {
        return Some(Err(read_only(path)));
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
/// read-only one refused (G_FILE_ERROR_ACCES). After the writes asked
/// before; waits for the disk.
pub fn file_save_text(path: &[u8], text: &[u8]) -> Result<(), gtk4::glib::Error> {
    let turn = Turn::take();
    turn.wait();
    write_text(path, text)
}

/// file_save_text() in a worker thread (file_save_in_worker())
pub fn file_save_text_soon(path: Vec<u8>, text: Vec<u8>, patience: Duration,
                           done: impl FnOnce(Result<(), gtk4::glib::Error>) + 'static) {
    file_save_in_worker(patience, move || write_text(&path, &text), done);
}

fn write_text(path: &[u8], text: &[u8]) -> Result<(), gtk4::glib::Error> {
    if let Some(saved) = save_remote(path, text) {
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
