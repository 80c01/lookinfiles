//! Large text files loaded chunk by chunk on scroll
//! (preview/text_chunks.rs): the viewer shows the first PREVIEW_BYTES;
//! scrolling near the end loads the next chunk in a worker thread and
//! appends it, up to TEXT_CHUNKS_MAX_BYTES in all. Any new preview stops it.
//!
//! Written on the C API of GTK, as the C was.

use crate::core::app_types::AppData;
use crate::core::text_encoding;
use crate::core::vfs::{vfs_is_remote, vfs_read_range};
use crate::preview::preview_full::{preview_full_path, preview_full_update};
use crate::widgets::color_column::color_column_set;
use crate::widgets::diff_gutter::diff_gutter_set_line_numbers;
use gtk4::ffi as gtk;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_void};
use std::ptr::null_mut;

use crate::core::app_types::PREVIEW_BYTES;
/// text_chunks.rs
const TEXT_CHUNKS_MAX_BYTES: i64 = 8 * 1024 * 1024;

struct TextChunks {
    path: *mut c_char,
    /// Next byte to read
    offset: i64,
    size: i64,
    /// Bytes shown so far
    loaded: i64,
    first_line: c_int,
    line_numbers: bool,
    /// A chunk being read, or NULL
    loading: *mut gio::GCancellable,
    active: bool,
}

extern "C" {
    fn g_format_size(size: u64) -> *mut c_char;
}

unsafe fn chunks_of(app: *mut AppData) -> *mut TextChunks {
    if (*app).text_chunks.is_null() {
        (*app).text_chunks = Box::into_raw(Box::new(TextChunks {
            path: null_mut(),
            offset: 0,
            size: 0,
            loaded: 0,
            first_line: 0,
            line_numbers: false,
            loading: null_mut(),
            active: false,
        }))
        .cast();
    }
    (*app).text_chunks.cast()
}

/// Stop loading chunks (a new preview)
///
/// # Safety
/// `app` the application's data.
pub unsafe extern "C" fn text_chunks_stop(app: *mut AppData) {
    let c = chunks_of(app);
    if !(*c).loading.is_null() {
        gio::g_cancellable_cancel((*c).loading);
        gobject::g_object_unref((*c).loading.cast());
        (*c).loading = null_mut();
    }
    glib::g_free((*c).path.cast());
    (*c).path = null_mut();
    (*c).active = false;
}

struct ChunkTask {
    app: *mut AppData,
    path: *mut c_char,
    offset: i64,
    /// The chunk, UTF-8, ending at a line end when possible
    text: *mut c_char,
    /// Bytes of the file it covers
    bytes: usize,
}

unsafe extern "C" fn chunk_task_free(data: *mut c_void) {
    let t = Box::from_raw(data as *mut ChunkTask);
    glib::g_free(t.path.cast());
    glib::g_free(t.text.cast());
}

/// Up to PREVIEW_BYTES bytes of path from offset on (over SFTP for a remote
/// machine's file); None when it cannot be read
unsafe fn read_chunk(path: *const c_char, offset: i64, cancel: *mut gio::GCancellable) -> Option<Vec<u8>> {
    if vfs_is_remote(crate::glib::cstr(path).unwrap_or_default()) {
        let bytes = vfs_read_range(path, offset as u64, PREVIEW_BYTES as u64, null_mut(), cancel.cast(), null_mut())
            as *mut glib::GBytes;
        if bytes.is_null() {
            return None;
        }
        let mut len = 0usize;
        let data = glib::g_bytes_get_data(bytes, &mut len) as *const u8;
        let n = len.min(PREVIEW_BYTES);
        let v = if n == 0 { Vec::new() } else { std::slice::from_raw_parts(data, n).to_vec() };
        glib::g_bytes_unref(bytes);
        return Some(v);
    }
    let fp = libc::fopen(path, c"rb".as_ptr());
    if fp.is_null() {
        return None;
    }
    let mut buf = vec![0u8; PREVIEW_BYTES];
    let mut n = 0;
    #[cfg(unix)]
    let seeked = libc::fseeko(fp, offset as libc::off_t, libc::SEEK_SET) == 0;
    #[cfg(windows)]
    let seeked = {
        extern "C" {
            fn _fseeki64(fp: *mut libc::FILE, offset: i64, whence: std::ffi::c_int) -> std::ffi::c_int;
        }
        _fseeki64(fp, offset as i64, libc::SEEK_SET) == 0
    };
    if seeked {
        n = libc::fread(buf.as_mut_ptr().cast(), 1, PREVIEW_BYTES, fp);
    }
    libc::fclose(fp);
    buf.truncate(n);
    Some(buf)
}

unsafe extern "C" fn chunk_thread(task: *mut gio::GTask, _source: *mut gobject::GObject, data: *mut c_void,
                                  cancellable: *mut gio::GCancellable) {
    let t = &mut *(data as *mut ChunkTask);
    if let Some(buf) = read_chunk(t.path, t.offset, cancellable) {
        let n = buf.len();
        // Skip the rest of a character cut by the previous chunk, and end
        // at the last line break so lines are not split
        let mut start = 0;
        while start < n && start < 3 && (buf[start] & 0xC0) == 0x80 {
            start += 1;
        }
        let mut end = n;
        if n == PREVIEW_BYTES {
            // g_strrstr_len() in the C: the search stops at a NUL byte
            let lim = buf[start..n].iter().position(|&b| b == 0).map_or(n, |i| start + i);
            if let Some(i) = buf[start..lim].iter().rposition(|&b| b == b'\n') {
                end = start + i + 1;
            }
        }
        t.bytes = end;
        t.text = gtk4::glib::translate::IntoGlibPtr::into_glib_ptr(text_encoding::to_utf8(&buf[start..end]).0);
    }
    gio::g_task_return_boolean(task, 1);
}

unsafe extern "C" fn on_chunk_ready(_source: *mut gobject::GObject, res: *mut gio::GAsyncResult, _data: *mut c_void) {
    let task: *mut gio::GTask = res.cast();
    let t = &*(gio::g_task_get_task_data(task) as *const ChunkTask);
    if gio::g_cancellable_is_cancelled(gio::g_task_get_cancellable(task)) != 0 {
        return;
    }
    let app = t.app;
    let c = chunks_of(app);
    if !(*c).loading.is_null() {
        gobject::g_object_unref((*c).loading.cast());
        (*c).loading = null_mut();
    }
    if !(*c).active || glib::g_strcmp0((*c).path, t.path) != 0 || t.text.is_null() || t.bytes == 0 {
        (*c).active = false;
        return;
    }
    let mut end = std::mem::zeroed::<gtk::GtkTextIter>();
    gtk::gtk_text_buffer_get_end_iter((*app).buffer, &mut end);
    let mut text_len = libc::strlen(t.text);
    // The file's final line break ends its last line (no empty line after)
    if (*c).offset + t.bytes as i64 >= (*c).size {
        text_len -= text_encoding::final_break(std::slice::from_raw_parts(t.text.cast(), text_len)).to_bytes().len();
    }
    gtk::gtk_text_buffer_insert((*app).buffer, &mut end, t.text, text_len as c_int);
    (*c).offset += t.bytes as i64;
    (*c).loaded += t.bytes as i64;
    if (*c).line_numbers {
        diff_gutter_set_line_numbers((*app).text_view, (*c).first_line);
    }
    preview_full_update(app, preview_full_path((*c).path).as_deref(), (*c).offset, (*c).size);
    if (*c).offset >= (*c).size || (*c).loaded >= TEXT_CHUNKS_MAX_BYTES {
        if (*c).offset < (*c).size {
            let shown = g_format_size((*c).loaded as u64);
            // Not translated, as in the C
            let note = glib::g_strdup_printf(
                c"\n[ Showing the first %s: the preview stops here; Load Whole File above, or the editor (e), shows the rest ]\n"
                    .as_ptr(),
                shown,
            );
            gtk::gtk_text_buffer_get_end_iter((*app).buffer, &mut end);
            gtk::gtk_text_buffer_insert((*app).buffer, &mut end, note, -1);
            glib::g_free(note.cast());
            glib::g_free(shown.cast());
        }
        (*c).active = false;
    }
    // Inserting text hid the column line
    if (*c).line_numbers {
        color_column_set((*app).text_view, (*app).settings.color_column);
    }
}

unsafe fn load_next(app: *mut AppData) {
    let c = chunks_of(app);
    if !(*c).active || !(*c).loading.is_null() {
        return;
    }
    (*c).loading = gio::g_cancellable_new();
    let t = Box::into_raw(Box::new(ChunkTask {
        app,
        path: glib::g_strdup((*c).path),
        offset: (*c).offset,
        text: null_mut(),
        bytes: 0,
    }));
    let task = gio::g_task_new(null_mut(), (*c).loading, Some(on_chunk_ready), null_mut());
    gio::g_task_set_task_data(task, t.cast(), Some(chunk_task_free));
    gio::g_task_run_in_thread(task, Some(chunk_thread));
    gobject::g_object_unref(task.cast());
}

/// Near the end of what is shown: load more
unsafe extern "C" fn on_scrolled(adj: *mut gtk::GtkAdjustment, data: *mut c_void) {
    let app = data as *mut AppData;
    let c = chunks_of(app);
    if !(*c).active {
        return;
    }
    let page = gtk::gtk_adjustment_get_page_size(adj);
    if gtk::gtk_adjustment_get_value(adj) + page >= gtk::gtk_adjustment_get_upper(adj) - page {
        load_next(app);
    }
}

/// Watch the preview's scrolling (once, at startup)
///
/// # Safety
/// `app` the application's data, its text_view a GtkTextView.
pub unsafe extern "C" fn text_chunks_attach(app: *mut AppData) {
    let vadj = gtk::gtk_scrollable_get_vadjustment((*app).text_view.cast());
    if !vadj.is_null() {
        let handler = std::mem::transmute::<unsafe extern "C" fn(*mut gtk::GtkAdjustment, *mut c_void),
                                            unsafe extern "C" fn()>(on_scrolled);
        gobject::g_signal_connect_data(vadj.cast(), c"value-changed".as_ptr(), Some(handler), app.cast(), None, 0);
    }
}

/// The preview shows path up to byte offset (of size bytes): load the rest
/// on scroll
///
/// # Safety
/// `app` the application's data; path NULL or a string.
pub unsafe extern "C" fn text_chunks_start(app: *mut AppData, path: *const c_char, offset: i64, size: i64,
                                           first_line: c_int, line_numbers: glib::gboolean) {
    text_chunks_stop(app);
    let c = chunks_of(app);
    (*c).path = glib::g_strdup(path);
    (*c).offset = offset;
    (*c).size = size;
    (*c).loaded = offset;
    (*c).first_line = first_line;
    (*c).line_numbers = line_numbers != 0;
    (*c).active = offset < size;
}
