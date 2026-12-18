//! Opening the file of a remote machine (vfs_is_remote()) in an editor tab
//! (editor/editor_remote.rs): read over SFTP on a worker thread, the tab
//! opened once the text is there.

use crate::editor::editor::{editor_open_contents, editor_open_text_file};
use crate::core::app_types::{AppData, EditorTab};
use crate::core::vfs::{vfs_is_remote, vfs_read};
use crate::editor::editor_defs::EDIT_MAX_BYTES;
use crate::glib::{Gboolean, FALSE, TRUE};
use gtk4::ffi as gtk;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_void};
use std::ptr::{null_mut, copy_nonoverlapping};

struct RemoteOpen {
    app: *mut AppData,
    name: *mut c_char,
    full: *mut c_char,
    contents: *mut c_char, // NUL-terminated
    len: usize,
    size: u64, // the file's
    failed: bool,
}

unsafe extern "C" fn remote_open_free(data: *mut c_void) {
    let ro = Box::from_raw(data as *mut RemoteOpen);
    glib::g_free(ro.name.cast());
    glib::g_free(ro.full.cast());
    glib::g_free(ro.contents.cast());
}

/// The bytes as a NUL-terminated block of g_malloc()
unsafe fn terminated(bytes: *mut glib::GBytes, len: &mut usize) -> *mut c_char {
    let mut n: usize = 0;
    let d = glib::g_bytes_get_data(bytes, &mut n) as *const u8;
    let out = glib::g_malloc(n + 1) as *mut u8;
    if n > 0 {
        copy_nonoverlapping(d, out, n);
    }
    *out.add(n) = 0;
    *len = n;
    out.cast()
}

unsafe extern "C" fn read_thread(task: *mut gio::GTask, _source: *mut gobject::GObject, data: *mut c_void,
                                 cancel: *mut gio::GCancellable) {
    let ro = &mut *(data as *mut RemoteOpen);
    let mut error: *mut glib::GError = null_mut();
    let bytes = vfs_read(ro.full, EDIT_MAX_BYTES as u64 + 1, &mut ro.size, cancel.cast(), (&mut error as *mut *mut glib::GError).cast())
        as *mut glib::GBytes;
    if !bytes.is_null() {
        ro.contents = terminated(bytes, &mut ro.len);
        glib::g_bytes_unref(bytes);
    } else {
        ro.failed = true;
    }
    if !error.is_null() {
        glib::g_error_free(error);
    }
    gio::g_task_return_boolean(task, TRUE);
}

unsafe extern "C" fn on_read(_source: *mut gobject::GObject, res: *mut gio::GAsyncResult, _data: *mut c_void) {
    let ro = &mut *(gio::g_task_get_task_data(res as *mut gio::GTask) as *mut RemoteOpen);
    let app = ro.app;
    let mut l = (*app).editors;
    while !l.is_null() {
        // opened meanwhile: show that tab
        if glib::g_strcmp0((*((*l).data as *mut EditorTab)).path, ro.full) == 0 {
            editor_open_text_file(app, ro.name, ro.full);
            return;
        }
        l = (*l).next;
    }
    let mut msg: *mut c_char = null_mut();
    if ro.size > EDIT_MAX_BYTES as u64 {
        msg = glib::g_strdup_printf(c"[ %s is too large to edit (%lu bytes, limit %d) ]".as_ptr(), ro.name, ro.size,
                                    EDIT_MAX_BYTES);
    } else if ro.failed || ro.contents.is_null() {
        msg = glib::g_strdup_printf(c"[ Cannot read: %s ]".as_ptr(), ro.name);
    }
    if !msg.is_null() {
        gtk::gtk_text_buffer_set_text((*app).buffer, msg, -1);
        glib::g_free(msg.cast());
        return;
    }
    let contents = std::mem::replace(&mut ro.contents, null_mut());
    editor_open_contents(app, ro.name, ro.full, contents, ro.len);
}

/// g_file_get_contents() of path, over SFTP for a remote machine's file;
/// waits for it (reload, compare: asked for by the user or after a change
/// was seen)
///
/// # Safety
/// `path` is a C string, `contents` a location, `len` NULL or a location,
/// `error` NULL or a GError location.
pub unsafe extern "C" fn editor_remote_get_contents(path: *const c_char, contents: *mut *mut c_char, len: *mut usize,
                                                    error: *mut *mut glib::GError) -> Gboolean {
    if vfs_is_remote(crate::glib::cstr(path).unwrap_or_default()) {
        let mut err: *mut glib::GError = null_mut();
        let bytes = vfs_read(path, u64::MAX, null_mut(), null_mut(), (&mut err as *mut *mut glib::GError).cast())
            as *mut glib::GBytes;
        if !bytes.is_null() {
            let mut n = 0;
            *contents = terminated(bytes, &mut n);
            if !len.is_null() {
                *len = n;
            }
            glib::g_bytes_unref(bytes);
            return TRUE;
        }
        glib::g_propagate_error(error, err);
        return FALSE;
    }
    glib::g_file_get_contents(path, contents.cast(), len, error)
}

/// Open the remote file full in an editor tab once read
///
/// # Safety
/// `app` is the application's data, `name` and `full` C strings.
pub unsafe extern "C" fn editor_remote_open(app: *mut AppData, name: *const c_char, full: *const c_char) {
    let ro = Box::into_raw(Box::new(RemoteOpen {
        app,
        name: glib::g_strdup(name),
        full: glib::g_strdup(full),
        contents: null_mut(),
        len: 0,
        size: 0,
        failed: false,
    }));
    let task = gio::g_task_new(null_mut(), null_mut(), Some(on_read), null_mut());
    gio::g_task_set_task_data(task, ro.cast(), Some(remote_open_free));
    gio::g_task_run_in_thread(task, Some(read_thread));
    gobject::g_object_unref(task.cast());
}

