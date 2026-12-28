//! Large text files loaded chunk by chunk on scroll
//! (preview/text_chunks.rs): the viewer shows the first PREVIEW_BYTES;
//! scrolling near the end loads the next chunk in a worker thread and
//! appends it, up to TEXT_CHUNKS_MAX_BYTES in all. Any new preview stops it.

#![forbid(unsafe_code)]

use crate::core::app_types::{App, Preview, PREVIEW_BYTES};
use crate::core::text_encoding;
use crate::core::vfs::{vfs_is_remote, vfs_read_range};
use crate::widgets::{color_column, diff_gutter};
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::RefCell;
use std::io::{Read, Seek, SeekFrom};
use std::rc::Rc;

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
    first_line: i32,
    line_numbers: bool,
    /// A chunk being read
    loading: Option<gio::Cancellable>,
    active: bool,
}

impl Preview {
    /// The state, created on first use
    fn chunks_of(&self) -> Rc<RefCell<TextChunks>> {
        self.ext.get_or_init()
    }

    /// Stop loading chunks (a new preview)
    pub fn text_chunks_stop(&self) {
        let loading = {
            let cell = self.chunks_of();
            let mut c = cell.borrow_mut();
            c.path = None;
            c.active = false;
            c.loading.take()
        };
        if let Some(l) = loading {
            l.cancel();
        }
    }
}

/// Up to PREVIEW_BYTES bytes of a remote machine's file from offset on
fn read_remote(path: &[u8], offset: i64, cancel: &gio::Cancellable) -> Option<Vec<u8>> {
    let (bytes, _) = vfs_read_range(path, offset as u64, PREVIEW_BYTES as u64, Some(cancel)).ok()?;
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
        // The search stops at a NUL byte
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
fn on_chunk_ready(app: App, path: &[u8], chunk: Option<(Vec<u8>, usize)>) {
    let cell = app.preview.chunks_of();
    let (text, bytes, at_end) = {
        let mut c = cell.borrow_mut();
        c.loading = None;
        let Some((text, bytes)) = chunk.filter(|(_, b)| c.active && c.path.as_deref() == Some(path) && *b > 0) else {
            c.active = false;
            return;
        };
        let at_end = c.offset + bytes as i64 >= c.size;
        (text, bytes, at_end)
    };
    let (Some(buffer), Some(view)) = (app.preview.buffer.get(), app.preview.text_view.get()) else { return };
    let mut len = text.len();
    // The file's final line break ends its last line (no empty line after)
    if at_end {
        len -= text_encoding::final_break(&text).len();
    }
    buffer.insert(&mut buffer.end_iter(), &String::from_utf8_lossy(&text[..len]));
    let (offset, size, loaded, first_line, line_numbers, file) = {
        let mut c = cell.borrow_mut();
        c.offset += bytes as i64;
        c.loaded += bytes as i64;
        (c.offset, c.size, c.loaded, c.first_line, c.line_numbers, c.path.clone())
    };
    if line_numbers {
        diff_gutter::set_line_numbers(&view, first_line);
    }
    app.preview.full_update(file.as_deref().map(crate::glib::path_from_bytes).as_deref(), offset, size);
    if offset >= size || loaded >= TEXT_CHUNKS_MAX_BYTES {
        if offset < size {
            let shown = String::from_utf8_lossy(&crate::glib::format_size(loaded as u64)).into_owned();
            // Not translated
            let note = format!("\n[ Showing the first {shown}: the preview stops here; Load Whole File above, or the editor (e), shows the rest ]\n");
            buffer.insert(&mut buffer.end_iter(), &note);
        }
        cell.borrow_mut().active = false;
    }
    // Inserting text hid the column line
    if line_numbers {
        color_column::set(&view, app.settings.get().color_column);
    }
    // Nothing to show in this chunk (it starts with a NUL): the view did not
    // grow, no scroll would ask for the next one
    if len == 0 {
        load_next(app);
    }
}

/// Read the next chunk in a worker
fn load_next(app: App) {
    let (path, offset, cancel) = {
        let cell = app.preview.chunks_of();
        let mut c = cell.borrow_mut();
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
        on_chunk_ready(app, &path, chunk);
    });
}

/// Watch the preview's scrolling (once, at startup)
pub fn text_chunks_attach(app: App) {
    let Some(view) = app.preview.text_view.get() else { return };
    if let Some(vadj) = view.vadjustment() {
        // Near the end of what is shown: load more
        vadj.connect_value_changed(move |adj| {
            if !app.preview.chunks_of().borrow().active {
                return;
            }
            let page = adj.page_size();
            if adj.value() + page >= adj.upper() - page {
                load_next(app);
            }
        });
    }
}

impl Preview {
    /// The preview shows path up to byte offset (of size bytes): load the rest
    /// on scroll
    pub fn text_chunks_start(&self, path: &[u8], offset: i64, size: i64, first_line: i32, line_numbers: bool) {
        self.text_chunks_stop();
        let cell = self.chunks_of();
        let mut c = cell.borrow_mut();
        c.path = Some(path.to_vec());
        c.offset = offset;
        c.size = size;
        c.loaded = offset;
        c.first_line = first_line;
        c.line_numbers = line_numbers;
        c.active = offset < size;
    }
}
