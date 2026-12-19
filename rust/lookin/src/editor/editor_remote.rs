//! Opening the file of a remote machine (vfs_is_remote()) in an editor tab
//! (editor/editor_remote.rs): read over SFTP on a worker thread, the tab
//! opened once the text is there.

use crate::core::app_types::{AppData, EditorTab};
use crate::core::vfs::{vfs_is_remote, vfs_read};
use crate::editor::editor::{editor_open_contents, editor_open_text_file};
use crate::editor::editor_defs::EDIT_MAX_BYTES;
use crate::glib::{cstr, cstring};
use gtk4::glib;
use gtk4::glib::translate::{from_glib_full, FromGlibPtrNone};
use gtk4::prelude::*;
use std::ffi::c_void;
use std::ptr::null_mut;

/// The bytes of a remote file (at most max: None for no limit), with the
/// file's size
fn read_remote(path: &[u8], max: Option<u64>) -> (Result<Vec<u8>, glib::Error>, u64) {
    let path = cstring(path);
    let mut size: u64 = 0;
    let mut error: *mut c_void = null_mut();
    // SAFETY: a C string, a size location, no cancellable, an error
    // location whose GError is taken over; the GBytes copied, then dropped
    unsafe {
        let bytes = vfs_read(path.as_ptr(), max.unwrap_or(u64::MAX), &mut size, null_mut(), &mut error);
        if bytes.is_null() {
            let error: Option<glib::Error> = from_glib_full(error.cast::<glib::ffi::GError>());
            return (Err(error.unwrap_or_else(|| glib::Error::new(gtk4::gio::IOErrorEnum::Failed, "error"))), size);
        }
        let bytes: glib::Bytes = from_glib_full(bytes.cast::<glib::ffi::GBytes>());
        (Ok(bytes.to_vec()), size)
    }
}

/// g_file_get_contents() of path, over SFTP for a remote machine's file;
/// waits for it (reload, compare: asked for by the user or after a change
/// was seen)
pub fn editor_remote_get_contents(path: &[u8]) -> Result<Vec<u8>, glib::Error> {
    if vfs_is_remote(path) {
        return read_remote(path, None).0;
    }
    glib::file_get_contents(crate::glib::path_from_bytes(path)).map(|s| s.to_vec())
}

/// The read is done: the tab, or a message in the preview
///
/// # Safety
/// `app` is the application's data.
unsafe fn on_read(app: *mut AppData, name: &[u8], full: &[u8], read: Result<Vec<u8>, glib::Error>, size: u64) {
    let mut l = (*app).editors;
    while !l.is_null() {
        // opened meanwhile: show that tab
        if cstr((*((*l).data as *mut EditorTab)).path) == Some(full) {
            editor_open_text_file(app, cstring(name).as_ptr(), cstring(full).as_ptr());
            return;
        }
        l = (*l).next;
    }
    let name_s = String::from_utf8_lossy(name);
    let msg = if size > EDIT_MAX_BYTES as u64 {
        Some(format!("[ {name_s} is too large to edit ({size} bytes, limit {EDIT_MAX_BYTES}) ]"))
    } else if read.is_err() {
        Some(format!("[ Cannot read: {name_s} ]"))
    } else {
        None
    };
    if let Some(msg) = msg {
        if !(*app).buffer.is_null() {
            gtk4::TextBuffer::from_glib_none((*app).buffer).set_text(&msg);
        }
        return;
    }
    let contents = read.unwrap_or_default();
    let len = contents.len();
    // A NUL-terminated block of g_malloc(), handed over
    let block = glib::ffi::g_malloc(len + 1) as *mut u8;
    std::ptr::copy_nonoverlapping(contents.as_ptr(), block, len);
    *block.add(len) = 0;
    editor_open_contents(app, cstring(name).as_ptr(), cstring(full).as_ptr(), block.cast(), len);
}

/// Open the remote file full in an editor tab once read
///
/// # Safety
/// `app` is the application's data, alive until the read ends.
pub unsafe fn editor_remote_open(app: *mut AppData, name: &[u8], full: &[u8]) {
    let (name, full) = (name.to_vec(), full.to_vec());
    let path = full.clone();
    let read = gtk4::gio::spawn_blocking(move || read_remote(&path, Some(EDIT_MAX_BYTES as u64 + 1)));
    glib::MainContext::default().spawn_local(async move {
        if let Ok((read, size)) = read.await {
            // SAFETY: the application outlives its main loop
            unsafe { on_read(app, &name, &full, read, size) };
        }
    });
}
