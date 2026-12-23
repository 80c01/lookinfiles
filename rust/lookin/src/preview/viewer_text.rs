//! The file preview of the viewer (preview/viewer.rs, load_file_content):
//! the file is read in a worker thread (one read serves the detection of
//! its kind and its text), its structured preview, rendered document or
//! text built there, and the result put in the preview on the interface
//! thread. Results are kept in a cache and shown again at once.

use crate::core::app_events::{app_emit, APP_EVENT_STATUS_CHANGED};
use crate::core::app_types::App;
use crate::core::file_types::{file_content_is_text, file_kind_detect, file_kind_from_name, file_kind_is_media,
                              file_kind_label};
use crate::core::profile;
use crate::core::text_encoding;
use crate::core::vfs::vfs_is_remote;
use crate::gettext::tr;
use crate::glib::{printf_s, printf_strs, Arg, Gboolean, FALSE, TRUE};
use crate::markup::html::html_parse;
use crate::markup::html_tags::ensure_html_tags;
use gtk4::gio::prelude::CancellableExt;
use gtk4::glib::translate::{from_glib_none, ToGlibPtr};
use crate::markup::markdown::ensure_markdown_tags;
use crate::markup::markdown_parse::markdown_parse;
use crate::markup::md_out::MdOut;
use crate::markup::md_show::md_out_show;
use crate::org::org_fold::org_fold_state;
use crate::org::org_render::{org_render_parse, OrgLineInfo};
use crate::org::orgmode::orgmode_show;
use crate::preview::preview_busy::{preview_busy_expect_slow, preview_busy_learn, preview_busy_show_then,
                                   preview_busy_start, preview_busy_stop};
use crate::preview::preview_cache::{FileStamp, PreviewCache};
use crate::preview::preview_doc::{PreviewDoc, PreviewFold, TableView};
use crate::preview::preview_doc::OwnedDoc;
use gtk4::prelude::*;
use crate::preview::preview_doc_view::preview_doc_show;
use crate::preview::preview_folding::{preview_folding_shown, preview_folding_state};
use crate::preview::preview_formats::{kind, preview_format_build, preview_format_has_builder,
                                      preview_format_has_raw_builder, preview_format_hex_dump,
                                      preview_format_reads_file, PreviewInput};
use crate::preview::preview_full::{preview_full_path, preview_full_reset, preview_full_update_shown, preview_full_wanted};
use crate::preview::preview_location::preview_location_shown;
use crate::preview::preview_media::{preview_media_leave_players, preview_media_show};
use crate::preview::preview_source::{preview_source_local, preview_source_stamp, PreviewSource};
use crate::preview::preview_state::{preview_state_encoding, preview_state_page, preview_state_path,
                                    preview_state_raw, preview_state_set_detected, preview_state_set_page,
                                    preview_state_set_slides, preview_state_zoom};
use crate::preview::preview_symbols::preview_symbols_start;
use crate::preview::preview_table::{preview_table_reset, preview_table_shown, preview_table_state, PREVIEW_TABLE_MAX_BYTES};
use crate::preview::preview_sync::{preview_sync_loading, preview_sync_showing, preview_sync_text_lines};
use crate::preview::text_chunks::{text_chunks_start, text_chunks_stop};
use crate::search::search::search_forget_viewer_match;
use crate::theme::text_style::{apply_viewer_language, is_code_file, set_view_monospace, set_view_text_padding};
use crate::widgets::color_column::color_column_set;
use crate::widgets::diff_gutter::{diff_gutter_set_file, diff_gutter_set_line_numbers};
use gtk4::ffi as gtk;
use gtk4::gio::ffi as gio;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_uint, CStr, CString};
use std::rc::Rc;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicI32, Ordering};

use crate::core::app_types::{PREVIEW_BYTES, PREVIEW_THRESHOLD};
use crate::core::file_types::{FILE_KIND_AUDIO, FILE_KIND_HTML, FILE_KIND_MARKDOWN, FILE_KIND_ORG,
                              FILE_KIND_VIDEO, FILE_SNIFF_BYTES};
use crate::preview::preview_busy::{PREVIEW_DISPLAY_DOC, PREVIEW_DISPLAY_RENDERED, PREVIEW_DISPLAY_TEXT};

/// The text encodings named here
const UTF8: &CStr = c"UTF-8";
const UTF8_BOM: &CStr = c"UTF-8 BOM";

/// An Org preview's line maps
type OrgLines = Vec<OrgLineInfo>;
/// A copy of the Org fold state (the lines folded by hand)
type OrgFolded = Option<std::collections::HashSet<c_int>>;
/// A copy of the fold state of the file (preview_folding_state())
type Fold = Option<PreviewFold>;

struct TextPreviewTaskData {
    name: CString,
    full: CString,
    /// a remote file's local copy, for the readers that open a path
    local: Option<CString>,
    render_raw: bool,
    /// read to the end, whatever the size (Load Whole File)
    whole: bool,
    /// PreviewInput.page
    page: c_uint,
    /// PreviewInput.zoom
    zoom: f64,

    // Results populated by the worker thread
    /// detected from the first bytes
    kind: c_int,
    /// GIO content type of text files (syntax highlighting)
    content_type: Option<CString>,
    fsize: i64,
    raw_len: usize,
    preview: bool,
    utf8_text: Option<CString>,
    /// structured preview (preview_formats) or hex dump
    doc: Option<OwnedDoc>,
    /// Markdown, HTML or Org parsed for the rendered view
    md: Option<Box<MdOut>>,
    /// Org: OrgLineInfo of the preview lines
    org_lines: OrgLines,
    /// Org fold state at the selection (copy)
    org_folded: OrgFolded,
    org_global_fold: c_int,
    /// fold state of the file at the selection (copy)
    fold: Fold,
    /// order and filter of its table at the selection (copy)
    table: Option<TableView>,
    /// text encoding detected (none for media and binary content)
    encoding: Option<&'static CStr>,
    error_msg: Option<CString>,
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
        self.utf8_text.as_ref().map_or(0, |t| t.to_bytes().len())
    }
}

/// sizeof(TextPreviewTaskData) of the C, on 64-bit systems (the cache's cost)
const TASK_DATA_BYTES: usize = 240;

fn encoding_ptr(e: Option<&'static CStr>) -> *const c_char {
    e.map_or(null(), CStr::as_ptr)
}

fn opt_ptr(s: &Option<CString>) -> *const c_char {
    s.as_ref().map_or(null(), |s| s.as_ptr())
}

/// Worker thread: read the first bytes and detect the file kind. Media
/// viewers read their files themselves; text kinds read the text (up to
/// PREVIEW_BYTES for large files); kinds with a structured preview build it
/// (preview_formats), and binary content without one gets a hex dump.
fn text_preview_work(td: &mut TextPreviewTaskData, cancel: &gtk4::gio::Cancellable) {
    if cancel.is_cancelled() {
        return;
    }
    let name = td.name.to_bytes();
    td.kind = file_kind_from_name(name);
    let full = td.full.to_bytes();
    let stamp = preview_source_stamp(full); // over SFTP for a remote file
    td.has_stamp = stamp.is_some();
    td.stamp = stamp.unwrap_or(td.stamp);
    td.fsize = if td.has_stamp { td.stamp.size } else { -1 };
    if td.has_stamp && td.has_cached && td.stamp == td.cached_stamp {
        td.unchanged = true;
        return;
    }
    // A table sorted or filtered: all of a local file, up to a limit (the
    // builders of these kinds read the file themselves)
    let reads_itself = matches!(td.kind, kind::SPREADSHEET | kind::OLE | kind::DATABASE);
    let (threshold, head_bytes) = if td.table.is_some() && !reads_itself && !vfs_is_remote(full) {
        (PREVIEW_TABLE_MAX_BYTES as i64, PREVIEW_TABLE_MAX_BYTES)
    } else {
        (PREVIEW_THRESHOLD, PREVIEW_BYTES)
    };
    td.preview = td.fsize > threshold && !td.whole;
    let fp = if td.fsize >= 0 { PreviewSource::open(full, td.preview, Some(cancel)) } else { None };
    let Some(mut fp) = fp else {
        td.error_msg = Some(crate::glib::cstring(&printf_s(&tr("[ Cannot read: %s ]"), name)));
        return;
    };

    let mut cap = if td.preview { head_bytes } else { td.fsize as usize + 1 };
    cap = cap.max(FILE_SNIFF_BYTES);
    let mut contents = vec![0u8; cap];
    let mut len = fp.read(&mut contents[..FILE_SNIFF_BYTES]);
    td.kind = file_kind_detect(name, &contents[..len]);
    let structured = preview_format_has_builder(td.kind)
        && (!td.render_raw || preview_format_has_raw_builder(td.kind));

    if file_kind_is_media(td.kind) {
        let player = td.kind == FILE_KIND_VIDEO || td.kind == FILE_KIND_AUDIO;
        // remote: a copy to open
        match preview_source_local(full, player, Some(cancel)) {
            Ok(local) => td.local = local.map(|l| crate::glib::cstring(&l)),
            Err(err) => {
                let format = tr("[ Cannot copy %1$s from the remote machine: %2$s ]");
                td.error_msg = Some(crate::glib::cstring(&printf_strs(&format, &[name, err.message().as_bytes()])));
            }
        }
        return;
    }

    // Text kinds, and text content of other kinds (PEM certificates), are
    // read as text; the rest (gzipped manual pages too) as binary
    if !file_content_is_text(&contents[..len]) {
        // Binary content: its structured preview, else a hex dump of the
        // first PREVIEW_BYTES only, whatever the file size
        let mut err: Option<gtk4::glib::Error> = None;
        if structured {
            // remote: a copy to open
            match preview_source_local(full, false, Some(cancel)) {
                Ok(local) => td.local = local.map(|l| crate::glib::cstring(&l)),
                Err(e) => err = Some(e),
            }
            if err.is_none() {
                let input = PreviewInput {
                    path: td.local.as_deref().unwrap_or(&td.full),
                    name: &td.name,
                    size: td.fsize,
                    kind: td.kind,
                    head: &contents[..len.min(FILE_SNIFF_BYTES)],
                    text: None,
                    text_truncated: false,
                    page: td.page,
                    fold: td.fold.as_ref(),
                    table: td.table.as_ref(),
                    raw: td.render_raw,
                    zoom: td.zoom,
                    whole: td.whole,
                };
                match preview_format_build(&input, Some(cancel)) {
                    Ok(doc) => td.doc = Some(doc),
                    Err(e) => err = e,
                }
            }
        }
        if td.doc.is_none() {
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
            td.doc = Some(preview_format_hex_dump(td.name.to_bytes(), td.kind, td.fsize, &contents[..len], reason));
        }
        return;
    }

    // Rest of the text: to the end (the file may have grown), capped for large files
    while !cancel.is_cancelled() {
        if len == cap {
            if td.preview {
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
    let (content_type, _) = gtk4::gio::content_type_guess(Some(crate::glib::path_from_bytes(name)),
                                                          &contents[..len.min(FILE_SNIFF_BYTES)]);
    td.content_type = Some(crate::glib::cstring(content_type.as_bytes()));
    drop(fp);

    if cancel.is_cancelled() {
        return;
    }

    td.raw_len = len;
    td.encoding = Some(UTF8);
    if len > 0 && !crate::glib::utf8_valid(&contents) {
        // UTF-16, legacy 8-bit text, or invalid bytes
        let (utf8, encoding) = text_encoding::to_utf8(&contents);
        td.utf8_text = Some(crate::glib::cstring(utf8.as_bytes()));
        td.encoding = Some(encoding);
    } else {
        if contents.starts_with(b"\xEF\xBB\xBF") {
            td.encoding = Some(UTF8_BOM);
        }
        td.utf8_text = Some(crate::glib::cstring(&contents));
    }
    drop(contents);
    let text = td.utf8_text.as_deref().unwrap_or_default();

    if structured {
        // Shown as plain text when the structured preview fails (invalid JSON...)
        let mut input = PreviewInput {
            path: &td.full,
            name: &td.name,
            size: td.fsize,
            kind: td.kind,
            head: &text.to_bytes()[..text.to_bytes().len().min(FILE_SNIFF_BYTES)],
            text: Some(text),
            text_truncated: td.preview,
            page: td.page,
            fold: td.fold.as_ref(),
            table: td.table.as_ref(),
            raw: td.render_raw,
            zoom: td.zoom,
            whole: td.whole,
        };
        let mut local = None;
        if preview_format_reads_file(&input) {
            // remote: a copy to open
            local = preview_source_local(full, false, Some(cancel)).ok().flatten().map(|l| crate::glib::cstring(&l));
            if let Some(l) = &local {
                input.path = l;
            }
        }
        let doc = preview_format_build(&input, Some(cancel)).ok();
        if local.is_some() {
            td.local = local;
        }
        td.doc = doc;
    }
    // Rendered documents are parsed here: the UI thread only puts them in the view
    if !td.render_raw && td.doc.is_none() {
        let text = td.utf8_text.as_deref().unwrap_or_default();
        match td.kind {
            FILE_KIND_MARKDOWN => {
                td.md = Some(markdown_parse(text.to_bytes(), Some(full), td.preview, Some(name), td.fsize, true));
            }
            FILE_KIND_HTML => {
                td.md = Some(html_parse(text.to_bytes(), Some(full), td.preview, Some(name), td.fsize));
            }
            FILE_KIND_ORG => {
                let (md, lines) = org_render_parse(text.to_bytes(), Some(td.full.to_bytes()), td.preview,
                                                   Some(td.name.to_bytes()), td.fsize, td.org_folded.as_ref(),
                                                   td.org_global_fold);
                td.md = Some(md);
                td.org_lines = lines;
            }
            _ => {}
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
fn preview_cache_key(full: &CStr, render_raw: bool, page: c_uint, whole: bool, fold: &Fold, table: &Option<TableView>, zoom: f64) -> Vec<u8> {
    let folds = fold.as_ref().map(PreviewFold::signature).unwrap_or_default().into_bytes();
    let mut key = format!("{}:{}:{}:", render_raw as c_int, page, whole as c_int).into_bytes();
    key.extend_from_slice(&folds);
    key.extend_from_slice(format!(":{zoom:.3}:").as_bytes());
    key.extend_from_slice(table.as_ref().map(TableView::signature).unwrap_or_default().as_bytes());
    key.push(b':');
    key.extend_from_slice(full.to_bytes());
    key
}

/// Keep the results of a finished worker
fn cache_text_preview(td: TextPreviewTaskData) {
    if !td.has_stamp || td.error_msg.is_some() {
        return;
    }
    let doc_size = td.doc_ref().map_or(0, PreviewDoc::size);
    let bytes = TASK_DATA_BYTES + td.md.as_ref().map_or(0, |md| md.text.len() * 2) + td.text_len() + doc_size;
    let key = preview_cache_key(&td.full, td.render_raw, td.page, td.whole, &td.fold, &td.table, td.zoom);
    let stamp = td.stamp;
    // (the previews dropped only free memory: no call back into the cache)
    PREVIEW_CACHE.with(|c| c.borrow_mut().insert(&key, stamp, Rc::new(td), bytes));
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

/// What showing td puts in the buffer, and how many bytes
fn text_preview_display(td: &TextPreviewTaskData) -> (c_int, usize) {
    if td.error_msg.is_some() || file_kind_is_media(td.kind) {
        return (PREVIEW_DISPLAY_TEXT, 0);
    }
    if let Some(doc) = &td.doc {
        return (PREVIEW_DISPLAY_DOC, doc.text().len());
    }
    let rendered = !td.render_raw && matches!(td.kind, FILE_KIND_MARKDOWN | FILE_KIND_HTML | FILE_KIND_ORG);
    (if rendered { PREVIEW_DISPLAY_RENDERED } else { PREVIEW_DISPLAY_TEXT }, td.text_len())
}

/// Show td, timed for the next predictions of the display cost
fn display_text_preview(app: App, td: &TextPreviewTaskData) {
    {
        let (kind, bytes) = text_preview_display(td);
        let start_us = gtk4::glib::monotonic_time();
        show_text_preview(app, td);
        preview_busy_learn(app, kind, bytes, start_us);
    }
}

/// A PDF or a picture: rendered by its own worker, under a new cancellable
fn has_own_worker(kind: c_int) -> bool {
    file_kind_is_media(kind) && kind != FILE_KIND_AUDIO && kind != FILE_KIND_VIDEO
}

/// The cancellable is still the current preview's (current: the
/// application's preview_cancellable)
fn is_current(current: *mut gio::GCancellable, cancellable: &gtk4::gio::Cancellable) -> bool {
    let raw: *mut gio::GCancellable = cancellable.to_glib_none().0;
    !cancellable.is_cancelled() && raw == current
}

/// A worker's result, shown now (still the current preview)
fn finish_text_preview(app: App, td: TextPreviewTaskData, cancellable: &gtk4::gio::Cancellable) {
    // SAFETY: the application's widgets and open tabs, used on the GTK thread
    unsafe {
        if !is_current(app.preview_cancellable.ptr(), cancellable) {
            return;
        }
        let ready_us = gtk4::glib::monotonic_time();
        display_text_preview(app, &td);
        if !is_current(app.preview_cancellable.ptr(), cancellable) && has_own_worker(td.kind) {
            // The notice lasts until its own worker is done
            preview_busy_start(app, td.name.as_ptr(), app.preview_cancellable.ptr());
        } else {
            preview_busy_stop(app);
        }
        if debug_preview_timings() {
            let end_us = gtk4::glib::monotonic_time();
            let label = file_kind_label(td.kind).unwrap_or(c"Text").to_string_lossy();
            preview_timing(&format!("preview {} [{label}]: {} ms (worker {} ms, display {} ms)", td.name.to_string_lossy(),
                                    profile::ms(end_us - td.start_us, 1), profile::ms(ready_us - td.start_us, 1),
                                    profile::ms(end_us - ready_us, 1)));
        }
        cache_text_preview(td);
    }
}

/// The text of a file put in the preview, with its header when it is cut
fn show_plain_text(app: App, td: &TextPreviewTaskData, code: bool) {
    // SAFETY: the application's widgets and open tabs, used on the GTK thread
    unsafe {
        let mut text: Vec<u8> = Vec::new();
        if td.preview {
            // TRANSLATORS: %1$s is the file name, %2$s its size in bytes, %3$u the bytes shown
            let format = tr("[ PREVIEW ] %1$s (%2$s bytes total)\nLarge file: %3$u bytes shown, the rest loads as you scroll down.\n\n");
            let total = td.fsize.to_string();
            text.extend_from_slice(&crate::glib::printf(&format, &[Arg::S(td.name.to_bytes()), Arg::S(total.as_bytes()),
                                                                  Arg::U(td.raw_len as c_uint)]));
        }
        // Line numbers start after the truncation header
        let first_line = text.iter().filter(|&&c| c == b'\n').count() as c_int;
        let utf8 = td.utf8_text.as_deref().unwrap_or_default();
        text.extend_from_slice(utf8.to_bytes());
        // The final line break ends the last line, as in the editor: a text
        // view would show it as one more, empty, line. A cut preview ends at a
        // break that more text follows.
        if !td.preview {
            let brk = text_encoding::final_break(&text).to_bytes().len();
            text.truncate(text.len() - brk);
        }
        let buffer: gtk4::TextBuffer = from_glib_none(app.buffer.ptr());
        buffer.set_text(&String::from_utf8_lossy(&text));
        preview_sync_text_lines(app, first_line);
        if code {
            diff_gutter_set_line_numbers(app.text_view.ptr(), first_line);
            color_column_set(app.text_view.ptr(), app.settings.get().color_column);
            preview_symbols_start(app, td.name.to_bytes(), Some(utf8.to_bytes()), first_line);
        }
        // Git change bars, for whole files only (a truncated preview has a header)
        if !td.preview {
            diff_gutter_set_file(app.text_view.ptr(), td.full.as_ptr());
        } else {
            text_chunks_start(app, td.full.as_ptr(), td.raw_len as i64, td.fsize, first_line, code as Gboolean);
        }
    }
}

fn show_text_preview(app: App, td: &TextPreviewTaskData) {
    // SAFETY: the application's widgets and open tabs, used on the GTK thread
    unsafe {
        let doc = td.doc_ref();
        preview_state_set_page(app, preview_state_page(app), doc.map_or(0, |d| d.pages));
        // Text cut at PREVIEW_BYTES, slides only listed: offer the whole file
        let error = td.error_msg.is_some();
        let partial = td.preview && td.utf8_text.is_some() && !error;
        preview_full_update_shown(app, Some(&crate::glib::path_from_bytes(td.full.to_bytes())),
                                  if error { None } else { doc },
                                  if partial { td.raw_len as i64 } else { -1 }, td.fsize);
        preview_state_set_slides(app, (doc.is_some_and(|d| d.paged) && !error) as Gboolean);

        if crate::glib::cstr(preview_state_path(app)) == Some(td.full.to_bytes())
            && preview_state_set_detected(app, td.kind, encoding_ptr(td.encoding), opt_ptr(&td.content_type)) != FALSE
        {
            app_emit(app, APP_EVENT_STATUS_CHANGED);
        }

        if file_kind_is_media(td.kind) && !error {
            preview_table_shown(app, None, td.full.to_bytes());
            preview_media_show(app, td.kind, td.name.as_ptr(), td.local.as_deref().unwrap_or(&td.full).as_ptr());
            return;
        }
        preview_media_leave_players(app);

        preview_sync_showing(app, td.full.as_ptr(), td.md.as_deref(),
                             (!error && doc.is_none_or(|d| !d.scroll_to_end)) as Gboolean);
        search_forget_viewer_match(app);
        preview_folding_shown(app, None, null());
        preview_location_shown(app, None, null());
        preview_table_shown(app, if error { None } else { doc }, td.full.to_bytes());
        gobject::g_object_set_data(app.buffer.ptr().cast(), c"minimap_paged".as_ptr(), null_mut());

        let buffer: gtk4::TextBuffer = from_glib_none(app.buffer.ptr());
        if let Some(msg) = &td.error_msg {
            apply_viewer_language(app, null(), null());
            buffer.set_text(&msg.to_string_lossy());
            return;
        }

        if let Some(doc) = doc {
            apply_viewer_language(app, null(), null());
            let view: gtk4::TextView = from_glib_none(app.text_view.ptr().cast::<gtk4::ffi::GtkTextView>());
            preview_doc_show(&view, doc, Some(td.full.to_bytes()), Some(td.name.to_bytes()), td.fsize);
            preview_folding_shown(app, Some(doc), td.full.as_ptr());
            preview_location_shown(app, Some(doc), td.full.as_ptr());
            return;
        }

        let is_md = td.kind == FILE_KIND_MARKDOWN && !td.render_raw;
        let is_html = td.kind == FILE_KIND_HTML && !td.render_raw;
        let is_org = td.kind == FILE_KIND_ORG && !td.render_raw;
        let view: gtk4::TextView = from_glib_none(app.text_view.ptr().cast::<gtk::GtkTextView>());
        let mut code = false;
        if is_md || is_html || is_org {
            apply_viewer_language(app, null(), null());
            set_view_monospace(app.text_view.ptr(), FALSE);
            view.set_wrap_mode(gtk4::WrapMode::WordChar);
            set_view_text_padding(app.text_view.ptr());
        } else {
            let has_lang = apply_viewer_language(app, td.name.as_ptr(), opt_ptr(&td.content_type)) != FALSE;
            code = has_lang || is_code_file(td.name.as_ptr()) != FALSE || td.render_raw
                || td.utf8_text.as_ref().is_some_and(|t| t.to_bytes().starts_with(b"#!"));
            // File contents (code or plain text) in the code font, as in
            // editors; rendered documents use the interface font
            set_view_monospace(app.text_view.ptr(), TRUE);
            view.set_wrap_mode(gtk4::WrapMode::None);
            set_view_text_padding(app.text_view.ptr());
        }

        if td.utf8_text.is_none() {
            return;
        }
        if is_md {
            // Parsed by the worker (text_preview_work())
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
            show_plain_text(app, td, code);
        }
    }
}

/// Preview a file. Its kind is detected from its content in a worker thread
/// (one read serves detection and text), so the UI thread does no file I/O.
///
/// # Safety
/// `app` the application's data; name and full C strings.
pub unsafe fn load_file_content(app: App, name: *const c_char, full: *const c_char) {
    preview_sync_loading(app, full);
    text_chunks_stop(app);
    preview_full_reset(app, preview_full_path(full).as_deref());
    preview_table_reset(app, crate::glib::cstr(full));
    if let Some(old) = app.preview_cancellable.take() {
        old.cancel();
    }
    let cancellable = gtk4::gio::Cancellable::new();
    app.preview_cancellable.set(Some(cancellable.clone()));

    let render_raw = preview_state_raw(app) != FALSE;
    let (org_folded, org_global_fold) = org_fold_state(app); // a copy for the worker
    let name_c = crate::glib::cstring(crate::glib::cstr(name).unwrap_or_default());
    let full_c = crate::glib::cstring(crate::glib::cstr(full).unwrap_or_default());
    let mut td = Box::new(TextPreviewTaskData {
        name: name_c,
        full: full_c,
        local: None,
        render_raw,
        whole: preview_full_wanted(app, preview_full_path(full).as_deref()),
        page: if render_raw { 0 } else { preview_state_page(app) },
        zoom: preview_state_zoom(app),
        kind: 0,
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
        table: if render_raw { None } else { preview_table_state(app, crate::glib::cstr(full).unwrap_or_default()) },
        encoding: None,
        error_msg: None,
        start_us: gtk4::glib::monotonic_time(),
        stamp: FileStamp { size: 0, mtime_ns: 0, inode: 0 },
        has_stamp: false,
        cached_stamp: FileStamp { size: 0, mtime_ns: 0, inode: 0 },
        has_cached: false,
        unchanged: false,
    });
    let other = crate::glib::cstr(preview_state_path(app)) != Some(td.full.to_bytes());
    if other {
        preview_state_set_page(app, 0, 0);
        // Provisional kind until the content is read
        preview_state_set_detected(app, file_kind_from_name(td.name.to_bytes()), preview_state_encoding(app), null());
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
        let (kind, bytes) = text_preview_display(cached);
        if preview_busy_expect_slow(kind, bytes) != FALSE {
            // A newer preview drops the display first
            let shown = cached.clone();
            preview_busy_show_then(app, name, app.preview_cancellable.ptr(), Box::new(move || {
                display_text_preview(app, &shown);
                preview_busy_stop(app);
            }));
        } else {
            display_text_preview(app, cached);
        }
        preview_state_set_detected(app, cached.kind, encoding_ptr(cached.encoding), opt_ptr(&cached.content_type));
        if debug_preview_timings() {
            preview_timing(&format!("preview {} [cached]: {} ms", td.name.to_string_lossy(),
                                    profile::ms(gtk4::glib::monotonic_time() - td.start_us, 1)));
        }
    }

    // A cached PDF or picture: its own worker is rendering it now
    if cached.as_ref().is_none_or(|c| has_own_worker(c.kind)) {
        preview_busy_start(app, name, app.preview_cancellable.ptr());
    }

    let job = SendTd(td);
    let cancel = cancellable.clone();
    let worker = gtk4::gio::spawn_blocking(move || {
        let mut job = job;
        text_preview_work(&mut job.0, &cancel);
        job
    });
    gtk4::glib::MainContext::default().spawn_local(async move {
        let Ok(job) = worker.await else { return };
        let td = *job.0;
        let current = app.preview_cancellable.ptr();
        if !is_current(current, &cancellable) || td.unchanged {
            return; // unchanged: the cached preview shown at the selection is current
        }
        let (kind, bytes) = text_preview_display(&td);
        let raw: *mut gio::GCancellable = cancellable.to_glib_none().0;
        let name = td.name.clone();
        let display: Box<dyn FnOnce()> = Box::new(move || {
            finish_text_preview(app, td, &cancellable)
        });
        if preview_busy_expect_slow(kind, bytes) != FALSE {
            // The display freezes the window: with the notice on screen
            // SAFETY: as above; a C string, the cancellable
            unsafe { preview_busy_show_then(app, name.as_ptr(), raw, display) };
        } else {
            display();
        }
    });
}
