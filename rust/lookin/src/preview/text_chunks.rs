//! Large text files loaded chunk by chunk on scroll
//! (preview/text_chunks.rs): the viewer shows the first PREVIEW_BYTES;
//! scrolling near the end loads the next chunk in a worker thread and
//! appends it, up to TEXT_CHUNKS_MAX_BYTES in all. Any new preview stops it.

use crate::core::app_types::{AppData, PREVIEW_BYTES};
use crate::core::text_encoding;
use crate::core::vfs::{vfs_is_remote, vfs_read_range};
use crate::preview::preview_full::preview_full_update;
use crate::widgets::color_column::color_column_set;
use crate::widgets::diff_gutter::diff_gutter_set_line_numbers;
use gtk4::gio;
use gtk4::glib;
use gtk4::glib::translate::{from_glib_full, from_glib_none, ToGlibPtr};
use gtk4::prelude::*;
use std::cell::RefCell;
use std::ffi::{c_char, c_int, CStr};
use std::io::{Read, Seek, SeekFrom};
use std::ptr::null_mut;

/// text_chunks.rs
const TEXT_CHUNKS_MAX_BYTES: i64 = 8 * 1024 * 1024;

#[derive(Default)]
struct TextChunks {
    path: Option<Vec<u8>>,
    /// Next byte to read
    offset: i64,
    size: i64,
    /// Bytes shown so far
    loaded: i64,
    first_line: c_int,
    line_numbers: bool,
    /// A chunk being read
    loading: Option<gio::Cancellable>,
    active: bool,
}

/// The state of app, created on first use
///
/// # Safety
/// `app` the application's data.
unsafe fn chunks_of<'a>(app: *mut AppData) -> &'a RefCell<TextChunks> {
    if (*app).text_chunks.is_null() {
        (*app).text_chunks = Box::into_raw(Box::new(RefCell::new(TextChunks::default()))).cast();
    }
    &*(*app).text_chunks.cast::<RefCell<TextChunks>>()
}

/// Stop loading chunks (a new preview)
///
/// # Safety
/// `app` the application's data.
pub unsafe fn text_chunks_stop(app: *mut AppData) {
    let loading = {
        let mut c = chunks_of(app).borrow_mut();
        c.path = None;
        c.active = false;
        c.loading.take()
    };
    if let Some(l) = loading {
        l.cancel();
    }
}

/// Up to PREVIEW_BYTES bytes of a remote machine's file from offset on
fn read_remote(path: &[u8], offset: i64, cancel: &gio::Cancellable) -> Option<Vec<u8>> {
    let c = crate::glib::cstring(path);
    // SAFETY: a C string, a cancellable; the result is a new GBytes or NULL
    let cancel_ptr: *mut gio::ffi::GCancellable = cancel.to_glib_none().0;
    let bytes: Option<glib::Bytes> = unsafe {
        let b = vfs_read_range(c.as_ptr(), offset as u64, PREVIEW_BYTES as u64, null_mut(), cancel_ptr.cast(), null_mut());
        (!b.is_null()).then(|| from_glib_full(b as *mut glib::ffi::GBytes))
    };
    let bytes = bytes?;
    Some(bytes[..bytes.len().min(PREVIEW_BYTES)].to_vec())
}

/// Up to PREVIEW_BYTES bytes of path from offset on (over SFTP for a remote
/// machine's file); None when it cannot be read
fn read_chunk(path: &[u8], offset: i64, cancel: &gio::Cancellable) -> Option<Vec<u8>> {
    if vfs_is_remote(path) {
        return read_remote(path, offset, cancel);
    }
    let mut f = std::fs::File::open(crate::glib::path_from_bytes(path)).ok()?;
    let mut buf = vec![0u8; PREVIEW_BYTES];
    let mut n = 0;
    if offset >= 0 && f.seek(SeekFrom::Start(offset as u64)).is_ok() {
        while n < buf.len() {
            match f.read(&mut buf[n..]) {
                Ok(0) => break,
                Ok(k) => n += k,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => break,
            }
        }
    }
    buf.truncate(n);
    Some(buf)
}

/// The chunk read at offset, UTF-8, ending at a line end when possible,
/// and the bytes of the file it covers
fn chunk_text(path: &[u8], offset: i64, cancel: &gio::Cancellable) -> Option<(Vec<u8>, usize)> {
    let buf = read_chunk(path, offset, cancel)?;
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
    // Read as a C string: up to a NUL
    let text = crate::glib::until_nul(text_encoding::to_utf8(&buf[start..end]).0.as_bytes()).to_vec();
    Some((text, end))
}

/// A chunk read: appended when it is still the file followed
///
/// # Safety
/// `app` the application's data.
unsafe fn on_chunk_ready(app: *mut AppData, path: &[u8], chunk: Option<(Vec<u8>, usize)>) {
    let cell = chunks_of(app);
    let (text, bytes, at_end) = {
        let mut c = cell.borrow_mut();
        c.loading = None;
        let Some((text, bytes)) = chunk.filter(|(_, b)| c.active && c.path.as_deref() == Some(path) && *b > 0)
        else {
            c.active = false;
            return;
        };
        let at_end = c.offset + bytes as i64 >= c.size;
        (text, bytes, at_end)
    };
    let buffer: gtk4::TextBuffer = from_glib_none((*app).buffer);
    let mut len = text.len();
    // The file's final line break ends its last line (no empty line after)
    if at_end {
        len -= text_encoding::final_break(&text).to_bytes().len();
    }
    buffer.insert(&mut buffer.end_iter(), &String::from_utf8_lossy(&text[..len]));
    let (offset, size, loaded, first_line, line_numbers, file) = {
        let mut c = cell.borrow_mut();
        c.offset += bytes as i64;
        c.loaded += bytes as i64;
        (c.offset, c.size, c.loaded, c.first_line, c.line_numbers, c.path.clone())
    };
    if line_numbers {
        diff_gutter_set_line_numbers((*app).text_view, first_line);
    }
    preview_full_update(app, file.as_deref().map(crate::glib::path_from_bytes).as_deref(), offset, size);
    if offset >= size || loaded >= TEXT_CHUNKS_MAX_BYTES {
        if offset < size {
            let shown = String::from_utf8_lossy(&crate::glib::format_size(loaded as u64)).into_owned();
            // Not translated, as in the C
            let note = format!("\n[ Showing the first {shown}: the preview stops here; Load Whole File above, or the editor (e), shows the rest ]\n");
            buffer.insert(&mut buffer.end_iter(), &note);
        }
        cell.borrow_mut().active = false;
    }
    // Inserting text hid the column line
    if line_numbers {
        color_column_set((*app).text_view, (*app).settings.color_column);
    }
}

/// # Safety
/// `app` the application's data.
unsafe fn load_next(app: *mut AppData) {
    let (path, offset, cancel) = {
        let mut c = chunks_of(app).borrow_mut();
        if !c.active || c.loading.is_some() {
            return;
        }
        let cancel = gio::Cancellable::new();
        c.loading = Some(cancel.clone());
        (c.path.clone().unwrap_or_default(), c.offset, cancel)
    };
    let worker = {
        let (path, cancel) = (path.clone(), cancel.clone());
        gio::spawn_blocking(move || chunk_text(&path, offset, &cancel))
    };
    glib::MainContext::default().spawn_local(async move {
        let Ok(chunk) = worker.await else { return };
        if cancel.is_cancelled() {
            return;
        }
        // SAFETY: the application's data outlives the previews
        unsafe { on_chunk_ready(app, &path, chunk) };
    });
}

/// Watch the preview's scrolling (once, at startup)
///
/// # Safety
/// `app` the application's data, its text_view a GtkTextView.
pub unsafe fn text_chunks_attach(app: *mut AppData) {
    let view: gtk4::TextView = from_glib_none((*app).text_view.cast::<gtk4::ffi::GtkTextView>());
    if let Some(vadj) = view.vadjustment() {
        // Near the end of what is shown: load more
        vadj.connect_value_changed(move |adj| {
            // SAFETY: the application's data outlives its widgets
            unsafe {
                if !chunks_of(app).borrow().active {
                    return;
                }
                let page = adj.page_size();
                if adj.value() + page >= adj.upper() - page {
                    load_next(app);
                }
            }
        });
    }
}

/// The preview shows path up to byte offset (of size bytes): load the rest
/// on scroll
///
/// # Safety
/// `app` the application's data; path NULL or a string.
pub unsafe fn text_chunks_start(app: *mut AppData, path: *const c_char, offset: i64, size: i64, first_line: c_int,
                                line_numbers: glib::ffi::gboolean) {
    text_chunks_stop(app);
    let mut c = chunks_of(app).borrow_mut();
    c.path = (!path.is_null()).then(|| CStr::from_ptr(path).to_bytes().to_vec());
    c.offset = offset;
    c.size = size;
    c.loaded = offset;
    c.first_line = first_line;
    c.line_numbers = line_numbers != 0;
    c.active = offset < size;
}
