//! The file preview of the viewer (preview/viewer.rs, load_file_content):
//! the file is read in a worker thread (one read serves the detection of
//! its kind and its text), its structured preview, rendered document or
//! text built there, and the result put in the preview on the interface
//! thread. Results are kept in a cache and shown again at once.

use crate::core::app_events::app_emit;
use crate::core::app_events::AppEvent;
use crate::core::app_types::App;
use crate::core::file_types::FileKind;
use crate::core::file_types::{file_content_is_text, file_kind_detect, file_kind_from_name};
use crate::core::profile;
use crate::core::text_encoding;
use crate::core::vfs::vfs_is_remote;
use crate::gettext::tr;
use crate::glib::{path_from_bytes, printf_s, printf_strs, Arg};
use crate::gtk_glue::set_data_ptr;
use crate::markup::html::html_parse;
use crate::markup::html_tags::ensure_html_tags;
use crate::markup::markdown::ensure_markdown_tags;
use crate::markup::markdown_parse::markdown_parse;
use crate::markup::md_out::MdOut;
use crate::markup::md_show::md_out_show;
use crate::org::org_doc::OrgVisibility;
use crate::org::org_fold::org_fold_state;
use crate::org::org_render::{org_render_parse, OrgLineInfo};
use crate::org::orgmode::orgmode_show;
use crate::preview::preview_busy::DisplayKind;
use crate::preview::preview_busy::{preview_busy_learn, preview_busy_show_then, preview_busy_start, preview_busy_stop};
use crate::preview::preview_cache::{FileStamp, PreviewCache};
use crate::preview::preview_doc::OwnedDoc;
use crate::preview::preview_doc::{PreviewDoc, PreviewFold, TableView};
use crate::preview::preview_doc_view::preview_doc_show;
use crate::preview::preview_folding::{preview_folding_shown, preview_folding_state};
use crate::preview::preview_formats::{preview_format_hex_dump, PreviewInput};
use crate::preview::preview_full::{preview_full_reset, preview_full_update_shown, preview_full_wanted};
use crate::preview::preview_location::preview_location_shown;
use crate::preview::preview_media::{preview_media_leave_players, preview_media_show};
use crate::preview::preview_source::{preview_source_local, preview_source_stamp, PreviewSource};
use crate::preview::preview_state::{
    self, preview_state_page, preview_state_raw, preview_state_set_page, preview_state_set_slides, preview_state_zoom,
};
use crate::preview::preview_symbols::preview_symbols_start;
use crate::preview::preview_sync::{preview_sync_loading, preview_sync_showing, preview_sync_text_lines};
use crate::preview::preview_table::{
    preview_table_reset, preview_table_shown, preview_table_state, PREVIEW_TABLE_MAX_BYTES,
};
use crate::preview::text_chunks::{text_chunks_start, text_chunks_stop};
use crate::search::search::search_forget_viewer_match;
use crate::theme::text_style::{code_file, view_monospace, view_text_padding, viewer_language};
use crate::widgets::{color_column, diff_gutter};
use gtk4::gio::prelude::CancellableExt;
use gtk4::prelude::*;
use std::rc::Rc;
use std::sync::atomic::{AtomicI32, Ordering};

use crate::core::app_types::{PREVIEW_BYTES, PREVIEW_THRESHOLD};
use crate::core::file_types::FILE_SNIFF_BYTES;

/// The text encodings named here
const UTF8: &str = "UTF-8";
const UTF8_BOM: &str = "UTF-8 BOM";

/// An Org preview's line maps
type OrgLines = Vec<OrgLineInfo>;
/// A copy of the Org fold state (the lines folded by hand)
type OrgFolded = Option<std::collections::HashSet<i32>>;
/// A copy of the fold state of the file (preview_folding_state())
type Fold = Option<PreviewFold>;

struct TextPreviewTaskData {
    name: String,
    full: Vec<u8>,
    /// a remote file's local copy, for the readers that open a path
    local: Option<Vec<u8>>,
    render_raw: bool,
    /// read to the end, whatever the size (Load Whole File)
    whole: bool,
    /// PreviewInput.page
    page: u32,
    /// PreviewInput.zoom
    zoom: f64,

    // Results populated by the worker thread
    /// detected from the first bytes
    kind: FileKind,
    /// GIO content type of text files (syntax highlighting)
    content_type: Option<String>,
    fsize: i64,
    raw_len: usize,
    preview: bool,
    utf8_text: Option<String>,
    /// structured preview (preview_formats) or hex dump
    doc: Option<OwnedDoc>,
    /// Markdown, HTML or Org parsed for the rendered view
    md: Option<Box<MdOut>>,
    /// Org: OrgLineInfo of the preview lines
    org_lines: OrgLines,
    /// Org fold state at the selection (copy)
    org_folded: OrgFolded,
    org_global_fold: OrgVisibility,
    /// fold state of the file at the selection (copy)
    fold: Fold,
    /// order and filter of its table at the selection (copy)
    table: Option<TableView>,
    /// text encoding detected (none for media and binary content)
    encoding: Option<&'static str>,
    error_msg: Option<String>,
    /// selection time (LOOKIN_DEBUG_PREVIEW timings)
    start_us: i64,
    /// file version read (valid if has_stamp)
    stamp: FileStamp,
    has_stamp: bool,
    /// version of the cached preview already shown (if has_cached)
    cached_stamp: FileStamp,
    has_cached: bool,
    /// the file is still the cached version: nothing was read
    unchanged: bool,
}

/// A preview handed to the worker thread and back
struct SendTd(Box<TextPreviewTaskData>);

// SAFETY: the preview's GLib data (its PreviewDoc, Org line maps, fold
// copies) is its own: made or copied for it, used by one thread at a time
// (the worker, then the interface thread once it is back), as the GTask
// passed it
unsafe impl Send for SendTd {}

impl TextPreviewTaskData {
    fn doc_ref(&self) -> Option<&PreviewDoc> {
        self.doc.as_deref()
    }

    fn text_len(&self) -> usize {
        self.utf8_text.as_ref().map_or(0, |t| t.len())
    }
}

/// The size counted for an entry besides its text (the cache's cost)
const TASK_DATA_BYTES: usize = 240;

impl TextPreviewTaskData {
    /// Media: a copy of a remote file, nothing else is read here
    fn load_media(&mut self, cancel: &gtk4::gio::Cancellable) {
        let player = self.kind == FileKind::Video || self.kind == FileKind::Audio;
        // remote: a copy to open
        match preview_source_local(&self.full, player, Some(cancel)) {
            Ok(local) => self.local = local,
            Err(err) => {
                let format = tr("[ Cannot copy %1$s from the remote machine: %2$s ]");
                self.error_msg =
                    Some(crate::glib::lossy(&printf_strs(&format, &[self.name.as_bytes(), err.message().as_bytes()])));
            }
        }
    }

    /// Binary content: its structured preview, else a hex dump of the first
    /// PREVIEW_BYTES only, whatever the file size; contents: its len first bytes read
    fn load_binary(
        &mut self,
        mut fp: PreviewSource,
        mut contents: Vec<u8>,
        mut len: usize,
        structured: bool,
        cancel: &gtk4::gio::Cancellable,
    ) {
        let mut err: Option<gtk4::glib::Error> = None;
        if structured {
            // remote: a copy to open
            match preview_source_local(&self.full, false, Some(cancel)) {
                Ok(local) => self.local = local,
                Err(e) => err = Some(e),
            }
            if err.is_none() {
                let input = PreviewInput {
                    path: self.local.as_deref().unwrap_or(&self.full),
                    name: &self.name,
                    size: self.fsize,
                    kind: self.kind,
                    head: &contents[..len.min(FILE_SNIFF_BYTES)],
                    text: None,
                    text_truncated: false,
                    page: self.page,
                    fold: self.fold.as_ref(),
                    table: self.table.as_ref(),
                    raw: self.render_raw,
                    zoom: self.zoom,
                    whole: self.whole,
                };
                match input.build(Some(cancel)) {
                    Ok(doc) => self.doc = Some(doc),
                    Err(e) => err = e.failure(),
                }
            }
        }
        if self.doc.is_none() {
            if contents.len() < PREVIEW_BYTES {
                contents.resize(PREVIEW_BYTES, 0);
            }
            while len < PREVIEW_BYTES && !cancel.is_cancelled() {
                let n = fp.read(&mut contents[len..PREVIEW_BYTES]);
                if n == 0 {
                    break;
                }
                len += n;
            }
            let reason = err.as_ref().map(|e| e.message().as_bytes());
            self.doc =
                Some(preview_format_hex_dump(self.name.as_bytes(), self.kind, self.fsize, &contents[..len], reason));
        }
    }

    /// The text read, in UTF-8, with its encoding
    fn decode(&mut self, contents: Vec<u8>) {
        let len = contents.len();
        self.raw_len = len;
        self.encoding = Some(UTF8);
        if len > 0 && !crate::glib::utf8_valid(&contents) {
            // UTF-16, legacy 8-bit text, or invalid bytes
            let (utf8, encoding) = text_encoding::to_utf8(&contents);
            self.utf8_text = Some(utf8.to_string());
            self.encoding = Some(encoding);
        } else {
            if contents.starts_with(b"\xEF\xBB\xBF") {
                self.encoding = Some(UTF8_BOM);
            }
            self.utf8_text = Some(crate::glib::lossy(&contents));
        }
    }

    /// The structured preview of the text; shown as plain text when it fails
    /// (invalid JSON...)
    fn build_structured(&mut self, cancel: &gtk4::gio::Cancellable) {
        let text = self.utf8_text.as_deref().unwrap_or_default();
        let mut input = PreviewInput {
            path: &self.full,
            name: &self.name,
            size: self.fsize,
            kind: self.kind,
            head: &text.as_bytes()[..text.len().min(FILE_SNIFF_BYTES)],
            text: Some(text),
            text_truncated: self.preview,
            page: self.page,
            fold: self.fold.as_ref(),
            table: self.table.as_ref(),
            raw: self.render_raw,
            zoom: self.zoom,
            whole: self.whole,
        };
        let mut local = None;
        if input.reads_file() {
            // remote: a copy to open
            local = preview_source_local(&self.full, false, Some(cancel)).ok().flatten();
            if let Some(l) = &local {
                input.path = l;
            }
        }
        let doc = input.build(Some(cancel)).ok();
        if local.is_some() {
            self.local = local;
        }
        self.doc = doc;
    }

    /// Rendered documents are parsed here: the UI thread only puts them in the view
    fn render(&mut self) {
        let (name, full) = (self.name.as_bytes(), &self.full);
        let text = self.utf8_text.as_deref().unwrap_or_default();
        match self.kind {
            FileKind::Markdown => {
                self.md = Some(markdown_parse(text.as_bytes(), Some(full), self.preview, Some(name), self.fsize, true));
            }
            FileKind::Html => {
                self.md = Some(html_parse(text.as_bytes(), Some(full), self.preview, Some(name), self.fsize));
            }
            FileKind::Org => {
                let (md, lines) = org_render_parse(
                    text.as_bytes(),
                    Some(&self.full),
                    self.preview,
                    Some(self.name.as_bytes()),
                    self.fsize,
                    self.org_folded.as_ref(),
                    self.org_global_fold,
                );
                self.md = Some(md);
                self.org_lines = lines;
            }
            _ => {}
        }
    }

    /// Worker thread: read the first bytes and detect the file kind. Media
    /// viewers read their files themselves; text kinds read the text (up to
    /// PREVIEW_BYTES for large files); kinds with a structured preview build it
    /// (preview_formats), and binary content without one gets a hex dump.
    fn run(&mut self, cancel: &gtk4::gio::Cancellable) {
        if cancel.is_cancelled() {
            return;
        }
        let name = self.name.as_bytes();
        self.kind = file_kind_from_name(name);
        let full = &self.full;
        let stamp = preview_source_stamp(full); // over SFTP for a remote file
        self.has_stamp = stamp.is_some();
        self.stamp = stamp.unwrap_or(self.stamp);
        self.fsize = if self.has_stamp { self.stamp.size } else { -1 };
        if self.has_stamp && self.has_cached && self.stamp == self.cached_stamp {
            self.unchanged = true;
            return;
        }
        // A table sorted or filtered: all of a local file, up to a limit (the
        // builders of these kinds read the file themselves)
        let reads_itself = matches!(self.kind, FileKind::Spreadsheet | FileKind::Ole | FileKind::Database);
        let (threshold, head_bytes) = if self.table.is_some() && !reads_itself && !vfs_is_remote(full) {
            (PREVIEW_TABLE_MAX_BYTES as i64, PREVIEW_TABLE_MAX_BYTES)
        } else {
            (PREVIEW_THRESHOLD, PREVIEW_BYTES)
        };
        self.preview = self.fsize > threshold && !self.whole;
        let fp = if self.fsize >= 0 { PreviewSource::open(full, self.preview, Some(cancel)) } else { None };
        let Some(mut fp) = fp else {
            self.error_msg = Some(crate::glib::lossy(&printf_s(&tr("[ Cannot read: %s ]"), name)));
            return;
        };

        let mut cap = if self.preview { head_bytes } else { self.fsize as usize + 1 };
        cap = cap.max(FILE_SNIFF_BYTES);
        let mut contents = vec![0u8; cap];
        let mut len = fp.read(&mut contents[..FILE_SNIFF_BYTES]);
        self.kind = file_kind_detect(name, &contents[..len]);
        let structured = self.kind.has_builder() && (!self.render_raw || self.kind.has_raw_builder());

        if self.kind.is_media() {
            self.load_media(cancel);
            return;
        }

        // Text kinds, and text content of other kinds (PEM certificates), are
        // read as text; the rest (gzipped manual pages too) as binary
        if !file_content_is_text(&contents[..len]) {
            self.load_binary(fp, contents, len, structured, cancel);
            return;
        }

        // Rest of the text: to the end (the file may have grown), capped for large files
        while !cancel.is_cancelled() {
            if len == cap {
                if self.preview {
                    break;
                }
                cap *= 2;
                contents.resize(cap, 0);
            }
            let n = fp.read(&mut contents[len..cap]);
            if n == 0 {
                break;
            }
            len += n;
        }
        contents.truncate(len);
        let (content_type, _) = gtk4::gio::content_type_guess(
            Some(crate::glib::path_from_bytes(name)),
            &contents[..len.min(FILE_SNIFF_BYTES)],
        );
        self.content_type = Some(content_type.to_string());
        drop(fp);

        if cancel.is_cancelled() {
            return;
        }

        self.decode(contents);

        if structured {
            self.build_structured(cancel);
        }
        if !self.render_raw && self.doc.is_none() {
            self.render();
        }
    }
}

/// Previews already built (the worker's results), shown again at once when a
/// file is selected again or a workspace comes back to it
const PREVIEW_CACHE_ENTRIES: usize = 24;
const PREVIEW_CACHE_BYTES: usize = 16 * 1024 * 1024;

thread_local! {
    /// The interface thread's cache
    static PREVIEW_CACHE: std::cell::RefCell<PreviewCache<Rc<TextPreviewTaskData>>> =
        std::cell::RefCell::new(PreviewCache::new(PREVIEW_CACHE_ENTRIES, PREVIEW_CACHE_BYTES));
}

/// Cache key: the file and the settings the worker built the preview with
fn preview_cache_key(
    full: &[u8],
    render_raw: bool,
    page: u32,
    whole: bool,
    fold: &Fold,
    table: &Option<TableView>,
    zoom: f64,
) -> Vec<u8> {
    let folds = fold.as_ref().map(PreviewFold::signature).unwrap_or_default().into_bytes();
    let mut key = format!("{}:{}:{}:", render_raw as i32, page, whole as i32).into_bytes();
    key.extend_from_slice(&folds);
    key.extend_from_slice(format!(":{zoom:.3}:").as_bytes());
    key.extend_from_slice(table.as_ref().map(TableView::signature).unwrap_or_default().as_bytes());
    key.push(b':');
    key.extend_from_slice(full);
    key
}

impl TextPreviewTaskData {
    /// Keep the results of a finished worker
    fn cache(self) {
        if !self.has_stamp || self.error_msg.is_some() {
            return;
        }
        let doc_size = self.doc_ref().map_or(0, PreviewDoc::size);
        let bytes = TASK_DATA_BYTES + self.md.as_ref().map_or(0, |md| md.text.len() * 2) + self.text_len() + doc_size;
        let key =
            preview_cache_key(&self.full, self.render_raw, self.page, self.whole, &self.fold, &self.table, self.zoom);
        let stamp = self.stamp;
        // (the previews dropped only free memory: no call back into the cache)
        PREVIEW_CACHE.with(|c| c.borrow_mut().insert(&key, stamp, Rc::new(self), bytes));
    }
}

/// LOOKIN_DEBUG_PREVIEW=1 or LOOKIN_PROFILE: time from the selection to the
/// preview on screen
fn debug_preview_timings() -> bool {
    static ENABLED: AtomicI32 = AtomicI32::new(-1);
    let mut v = ENABLED.load(Ordering::Relaxed);
    if v < 0 {
        v = (std::env::var_os("LOOKIN_DEBUG_PREVIEW").is_some() || profile::enabled()) as i32;
        ENABLED.store(v, Ordering::Relaxed);
    }
    v != 0
}

/// A preview timing line: in the profile when it is on, else on stderr
fn preview_timing(text: &str) {
    if profile::enabled() {
        profile::log(text.as_bytes());
    } else {
        eprintln!("{text}");
    }
}

impl TextPreviewTaskData {
    /// What showing td puts in the buffer, and how many bytes
    fn display(&self) -> (DisplayKind, usize) {
        if self.error_msg.is_some() || self.kind.is_media() {
            return (DisplayKind::Text, 0);
        }
        if let Some(doc) = &self.doc {
            return (DisplayKind::Doc, doc.text().len());
        }
        let rendered = !self.render_raw && matches!(self.kind, FileKind::Markdown | FileKind::Html | FileKind::Org);
        (if rendered { DisplayKind::Rendered } else { DisplayKind::Text }, self.text_len())
    }
}

/// Show td, timed for the next predictions of the display cost
fn display_text_preview(app: App, td: &TextPreviewTaskData) {
    {
        let (kind, bytes) = td.display();
        let start_us = gtk4::glib::monotonic_time();
        show_text_preview(app, td);
        preview_busy_learn(app, kind, bytes, start_us);
    }
}

impl FileKind {
    /// A PDF or a picture: rendered by its own worker, under a new cancellable
    fn has_own_worker(self) -> bool {
        self.is_media() && self != FileKind::Audio && self != FileKind::Video
    }
}

/// The cancellable is still the current preview's
fn is_current(app: App, cancellable: &gtk4::gio::Cancellable) -> bool {
    !cancellable.is_cancelled() && app.preview.cancellable.get().as_ref() == Some(cancellable)
}

/// A worker's result, shown now (still the current preview)
fn finish_text_preview(app: App, td: TextPreviewTaskData, cancellable: &gtk4::gio::Cancellable) {
    if !is_current(app, cancellable) {
        return;
    }
    let ready_us = gtk4::glib::monotonic_time();
    display_text_preview(app, &td);
    if !is_current(app, cancellable) && td.kind.has_own_worker() {
        // The notice lasts until its own worker is done
        preview_busy_start(app, Some(td.name.as_bytes()), app.preview.cancellable.get().as_ref());
    } else {
        preview_busy_stop(app);
    }
    if debug_preview_timings() {
        let end_us = gtk4::glib::monotonic_time();
        let label = td.kind.label().unwrap_or("Text");
        preview_timing(&format!(
            "preview {} [{label}]: {} ms (worker {} ms, display {} ms)",
            td.name.as_str(),
            profile::ms(end_us - td.start_us, 1),
            profile::ms(ready_us - td.start_us, 1),
            profile::ms(end_us - ready_us, 1)
        ));
    }
    td.cache();
}

/// The text of a file put in the preview, with its header when it is cut
fn show_plain_text(app: App, buffer: &gtk4::TextBuffer, view: &gtk4::TextView, td: &TextPreviewTaskData, code: bool) {
    let mut text: Vec<u8> = Vec::new();
    if td.preview {
        let format = tr(
            // TRANSLATORS: %1$s is the file name, %2$s its size in bytes, %3$u the bytes shown
            "[ PREVIEW ] %1$s (%2$s bytes total)\nLarge file: %3$u bytes shown, the rest loads as you scroll down.\n\n",
        );
        let total = td.fsize.to_string();
        text.extend_from_slice(&crate::glib::printf(
            &format,
            &[Arg::S(td.name.as_bytes()), Arg::S(total.as_bytes()), Arg::U(td.raw_len as u32)],
        ));
    }
    // Line numbers start after the truncation header
    let first_line = text.iter().filter(|&&c| c == b'\n').count() as i32;
    let utf8 = td.utf8_text.as_deref().unwrap_or_default();
    text.extend_from_slice(utf8.as_bytes());
    // The final line break ends the last line, as in the editor: a text
    // view would show it as one more, empty, line. A cut preview ends at a
    // break that more text follows.
    if !td.preview {
        let brk = text_encoding::final_break(&text).len();
        text.truncate(text.len() - brk);
    }
    buffer.set_text(&String::from_utf8_lossy(&text));
    preview_sync_text_lines(app, first_line);
    if code {
        diff_gutter::set_line_numbers(view, first_line);
        color_column::set(view, app.settings.get().color_column);
        preview_symbols_start(app, td.name.as_bytes(), Some(utf8.as_bytes()), first_line);
    }
    // Git change bars, for whole files only (a truncated preview has a header)
    if !td.preview {
        diff_gutter::set_file(view, Some(&td.full));
    } else {
        text_chunks_start(app, &td.full, td.raw_len as i64, td.fsize, first_line, code);
    }
}

fn show_text_preview(app: App, td: &TextPreviewTaskData) {
    let (doc, name, full) = (td.doc_ref(), td.name.as_bytes(), &td.full);
    let content_type = td.content_type.as_ref().map(|c| c.as_bytes());
    preview_state_set_page(app, preview_state_page(app), doc.map_or(0, |d| d.pages));
    // Text cut at PREVIEW_BYTES, slides only listed: offer the whole file
    let error = td.error_msg.is_some();
    let partial = td.preview && td.utf8_text.is_some() && !error;
    preview_full_update_shown(
        app,
        Some(&path_from_bytes(full)),
        if error { None } else { doc },
        if partial { td.raw_len as i64 } else { -1 },
        td.fsize,
    );
    preview_state_set_slides(app, doc.is_some_and(|d| d.paged) && !error);

    if preview_state::is_path(app, full) && preview_state::set_detected(app, td.kind, td.encoding, content_type) {
        app_emit(app, AppEvent::StatusChanged);
    }

    if td.kind.is_media() && !error {
        preview_table_shown(app, None, &td.full);
        preview_media_show(app, td.kind, name, td.local.as_deref().unwrap_or(&td.full));
        return;
    }
    preview_media_leave_players(app);

    preview_sync_showing(app, full, td.md.as_deref(), !error && doc.is_none_or(|d| !d.scroll_to_end));
    search_forget_viewer_match(app);
    preview_folding_shown(app, None, None);
    preview_location_shown(app, None, None);
    preview_table_shown(app, if error { None } else { doc }, &td.full);
    let (Some(buffer), Some(view)) = (app.preview.buffer.get(), app.preview.text_view.get()) else {
        return;
    };
    set_data_ptr(&buffer, c"minimap_paged", std::ptr::null_mut());
    if let Some(msg) = &td.error_msg {
        viewer_language(Some(&buffer), None, None);
        buffer.set_text(msg.as_str());
        return;
    }

    if let Some(doc) = doc {
        viewer_language(Some(&buffer), None, None);
        preview_doc_show(&view, doc, Some(full), Some(name), td.fsize);
        preview_folding_shown(app, Some(doc), Some(full));
        preview_location_shown(app, Some(doc), Some(full));
        return;
    }

    let is_md = td.kind == FileKind::Markdown && !td.render_raw;
    let is_html = td.kind == FileKind::Html && !td.render_raw;
    let is_org = td.kind == FileKind::Org && !td.render_raw;
    let mut code = false;
    if is_md || is_html || is_org {
        viewer_language(Some(&buffer), None, None);
        view_monospace(&view, false);
        view.set_wrap_mode(gtk4::WrapMode::WordChar);
        view_text_padding(&view);
    } else {
        let ctype = content_type.map(String::from_utf8_lossy);
        let has_lang = viewer_language(Some(&buffer), Some(name), ctype.as_deref());
        code = has_lang
            || code_file(name)
            || td.render_raw
            || td.utf8_text.as_ref().is_some_and(|t| t.as_bytes().starts_with(b"#!"));
        // File contents (code or plain text) in the code font, as in
        // editors; rendered documents use the interface font
        view_monospace(&view, true);
        view.set_wrap_mode(gtk4::WrapMode::None);
        view_text_padding(&view);
    }

    if td.utf8_text.is_none() {
        return;
    }
    if is_md {
        // Parsed by the worker (TextPreviewTaskData::run())
        ensure_markdown_tags(&buffer);
        if let Some(md) = td.md.as_deref() {
            md_out_show(&buffer, Some(&view), md);
        }
    } else if is_html {
        ensure_html_tags(&buffer);
        if let Some(md) = td.md.as_deref() {
            md_out_show(&buffer, Some(&view), md);
        }
    } else if is_org {
        if let Some(md) = td.md.as_deref() {
            orgmode_show(&buffer, Some(&view), md, &td.org_lines);
        }
    } else {
        show_plain_text(app, &buffer, &view, td, code);
    }
}

/// Preview a file. Its kind is detected from its content in a worker thread
/// (one read serves detection and text), so the UI thread does no file I/O.
pub fn load_file_content(app: App, name: &[u8], full: &[u8]) {
    preview_sync_loading(app, full);
    text_chunks_stop(app);
    let full_path = path_from_bytes(full);
    preview_full_reset(app, Some(&full_path));
    preview_table_reset(app, Some(full));
    if let Some(old) = app.preview.cancellable.take() {
        old.cancel();
    }
    let cancellable = gtk4::gio::Cancellable::new();
    app.preview.cancellable.set(Some(cancellable.clone()));

    let render_raw = preview_state_raw(app);
    let (org_folded, org_global_fold) = org_fold_state(app); // a copy for the worker
    let mut td = Box::new(TextPreviewTaskData {
        name: crate::glib::lossy(name),
        full: full.to_vec(),
        local: None,
        render_raw,
        whole: preview_full_wanted(app, Some(&full_path)),
        page: if render_raw { 0 } else { preview_state_page(app) },
        zoom: preview_state_zoom(app),
        kind: FileKind::Text,
        content_type: None,
        fsize: 0,
        raw_len: 0,
        preview: false,
        utf8_text: None,
        doc: None,
        md: None,
        org_lines: Vec::new(),
        org_folded,
        org_global_fold,
        fold: preview_folding_state(app, full),
        table: if render_raw { None } else { preview_table_state(app, full) },
        encoding: None,
        error_msg: None,
        start_us: gtk4::glib::monotonic_time(),
        stamp: FileStamp { size: 0, mtime_ns: 0, inode: 0 },
        has_stamp: false,
        cached_stamp: FileStamp { size: 0, mtime_ns: 0, inode: 0 },
        has_cached: false,
        unchanged: false,
    });
    let other = !preview_state::is_path(app, full);
    if other {
        preview_state_set_page(app, 0, 0);
        // Provisional kind until the content is read
        preview_state::set_detected(app, file_kind_from_name(name), preview_state::encoding(app), None);
    }

    // Built before: show it now; the worker only checks the file is
    // unchanged. Not for the file already shown (reloaded because it
    // changed): it would only draw the old content again before the new one.
    let mut cached: Option<Rc<TextPreviewTaskData>> = None;
    if other {
        let key = preview_cache_key(&td.full, td.render_raw, td.page, td.whole, &td.fold, &td.table, td.zoom);
        if let Some((p, stamp)) = PREVIEW_CACHE.with(|c| c.borrow_mut().lookup(&key).map(|(p, s)| (p.clone(), s))) {
            td.cached_stamp = stamp;
            cached = Some(p);
        }
    }
    if let Some(cached) = &cached {
        td.has_cached = true;
        let (kind, bytes) = cached.display();
        if kind.expects_slow(bytes) {
            // A newer preview drops the display first
            let shown = cached.clone();
            preview_busy_show_then(
                app,
                name,
                app.preview.cancellable.get().as_ref(),
                Box::new(move || {
                    display_text_preview(app, &shown);
                    preview_busy_stop(app);
                }),
            );
        } else {
            display_text_preview(app, cached);
        }
        preview_state::set_detected(
            app,
            cached.kind,
            cached.encoding,
            cached.content_type.as_ref().map(|c| c.as_bytes()),
        );
        if debug_preview_timings() {
            preview_timing(&format!(
                "preview {} [cached]: {} ms",
                td.name.as_str(),
                profile::ms(gtk4::glib::monotonic_time() - td.start_us, 1)
            ));
        }
    }

    // A cached PDF or picture: its own worker is rendering it now
    if cached.as_ref().is_none_or(|c| c.kind.has_own_worker()) {
        preview_busy_start(app, Some(name), app.preview.cancellable.get().as_ref());
    }

    let job = SendTd(td);
    let cancel = cancellable.clone();
    let worker = gtk4::gio::spawn_blocking(move || {
        let mut job = job;
        job.0.run(&cancel);
        job
    });
    gtk4::glib::MainContext::default().spawn_local(async move {
        let Ok(job) = worker.await else { return };
        let td = *job.0;
        if !is_current(app, &cancellable) || td.unchanged {
            return; // unchanged: the cached preview shown at the selection is current
        }
        let (kind, bytes) = td.display();
        let (name, current) = (td.name.clone(), cancellable.clone());
        let display: Box<dyn FnOnce()> = Box::new(move || finish_text_preview(app, td, &cancellable));
        if kind.expects_slow(bytes) {
            // The display freezes the window: with the notice on screen
            preview_busy_show_then(app, name.as_bytes(), Some(&current), display);
        } else {
            display();
        }
    });
}
