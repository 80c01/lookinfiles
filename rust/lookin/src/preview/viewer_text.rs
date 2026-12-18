//! The file preview of the viewer (preview/viewer.rs, load_file_content):
//! the file is read in a worker thread (one read serves the detection of
//! its kind and its text), its structured preview, rendered document or
//! text built there, and the result put in the preview on the interface
//! thread. Results are kept in a cache and shown again at once.
//!
//! Written on the C API of GTK, as the C was (src/preview/viewer.c).

use crate::core::app_events::{app_emit, APP_EVENT_STATUS_CHANGED};
use crate::core::app_types::AppData;
use crate::core::file_types::{file_content_is_text, file_kind_detect, file_kind_from_name, file_kind_is_media,
                              file_kind_label};
use crate::core::profile;
use crate::core::text_encoding;
use crate::gettext::tr;
use crate::glib::{Gboolean, FALSE, TRUE};
use crate::markup::html::html_parse;
use crate::markup::html_tags::ensure_html_tags;
use gtk4::glib::translate::{from_glib_none, IntoGlibPtr};
use crate::markup::markdown::ensure_markdown_tags;
use crate::markup::markdown_parse::markdown_parse;
use crate::markup::md_out::MdOut;
use crate::markup::md_show::md_out_show;
use crate::org::org_fold::org_fold_state_copy;
use crate::org::org_render::org_render_parse;
use crate::org::orgmode::orgmode_show;
use crate::preview::preview_busy::{preview_busy_expect_slow, preview_busy_learn, preview_busy_show_then,
                                   preview_busy_start, preview_busy_stop};
use crate::preview::preview_cache::{FileStamp, PreviewCache};
use crate::preview::preview_doc::{preview_doc_free, preview_doc_size, preview_fold_free, preview_fold_signature,
                                  PreviewDoc, PreviewFold};
use crate::preview::preview_doc_view::preview_doc_show;
use crate::preview::preview_folding::{preview_folding_shown, preview_folding_state};
use crate::preview::preview_formats::{preview_format_build, preview_format_has_builder,
                                      preview_format_has_raw_builder, preview_format_hex_dump,
                                      preview_format_reads_file, PreviewInput};
use crate::preview::preview_full::{preview_full_reset, preview_full_update_shown, preview_full_wanted};
use crate::preview::preview_location::preview_location_shown;
use crate::preview::preview_media::{preview_media_leave_players, preview_media_show};
use crate::preview::preview_source::{preview_source_local, preview_source_stamp, PreviewSource};
use crate::preview::preview_state::{preview_state_encoding, preview_state_page, preview_state_path,
                                    preview_state_raw, preview_state_set_detected, preview_state_set_page,
                                    preview_state_set_slides, preview_state_zoom};
use crate::preview::preview_symbols::preview_symbols_start;
use crate::preview::preview_sync::{preview_sync_loading, preview_sync_showing, preview_sync_text_lines};
use crate::preview::text_chunks::{text_chunks_start, text_chunks_stop};
use crate::search::search::search_forget_viewer_match;
use crate::theme::text_style::{apply_viewer_language, is_code_file, set_view_monospace, set_view_text_padding};
use crate::widgets::color_column::color_column_set;
use crate::widgets::diff_gutter::{diff_gutter_set_file, diff_gutter_set_line_numbers};
use gtk4::ffi as gtk;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicI32, Ordering};

use crate::core::app_types::{PREVIEW_BYTES, PREVIEW_THRESHOLD};
use crate::core::file_types::{FILE_KIND_AUDIO, FILE_KIND_HTML, FILE_KIND_MARKDOWN, FILE_KIND_ORG,
                              FILE_KIND_VIDEO, FILE_SNIFF_BYTES};
use crate::preview::preview_busy::{PREVIEW_DISPLAY_DOC, PREVIEW_DISPLAY_RENDERED, PREVIEW_DISPLAY_TEXT};

extern "C" {
    fn g_utf8_validate(s: *const c_char, max_len: isize, end: *mut *const c_char) -> Gboolean;
    fn g_printerr(format: *const c_char, ...);
}

/// The text encodings named here (static strings, as text_encoding.rs's)
const UTF8: &CStr = c"UTF-8";
const UTF8_BOM: &CStr = c"UTF-8 BOM";

struct TextPreviewTaskData {
    app: *mut AppData,
    name: *mut c_char,
    full: *mut c_char,
    /// a remote file's local copy, for the readers that open a path
    local: *mut c_char,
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
    content_type: *mut c_char,
    fsize: i64,
    raw_len: usize,
    preview: bool,
    utf8_text: *mut c_char,
    /// structured preview (preview_formats) or hex dump
    doc: *mut PreviewDoc,
    /// Markdown, HTML or Org parsed for the rendered view
    md: Option<Box<MdOut>>,
    /// Org: OrgLineInfo of the preview lines
    org_lines: *mut glib::GPtrArray,
    /// Org fold state at the selection (copy), or NULL
    org_folded: *mut glib::GHashTable,
    org_global_fold: c_int,
    /// fold state of the file at the selection (copy), or NULL
    fold: *mut PreviewFold,
    /// text encoding detected (static string)
    encoding: *const c_char,
    error_msg: *mut c_char,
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

/// sizeof(TextPreviewTaskData) of the C, on 64-bit systems (the cache's cost)
const TASK_DATA_BYTES: usize = 240;

unsafe extern "C" fn text_preview_task_data_free(data: *mut c_void) {
    if data.is_null() {
        return;
    }
    let td = Box::from_raw(data.cast::<TextPreviewTaskData>());
    glib::g_free(td.name.cast());
    glib::g_free(td.full.cast());
    glib::g_free(td.local.cast());
    glib::g_free(td.content_type.cast());
    glib::g_free(td.utf8_text.cast());
    preview_doc_free(td.doc);
    if !td.org_lines.is_null() {
        glib::g_ptr_array_unref(td.org_lines);
    }
    if !td.org_folded.is_null() {
        glib::g_hash_table_unref(td.org_folded);
    }
    preview_fold_free(td.fold);
    glib::g_free(td.error_msg.cast());
}

/// Return the task's result unless it was cancelled
unsafe fn task_done(task: *mut gio::GTask) {
    if gio::g_task_return_error_if_cancelled(task) != FALSE {
        return;
    }
    gio::g_task_return_boolean(task, TRUE);
}

/// Worker thread: read the first bytes and detect the file kind. Media
/// viewers read their files themselves; text kinds read the text (up to
/// PREVIEW_BYTES for large files); kinds with a structured preview build it
/// (preview_formats), and binary content without one gets a hex dump.
unsafe extern "C" fn text_preview_thread_func(task: *mut gio::GTask, _source: *mut gobject::GObject,
                                              task_data: *mut c_void, cancellable: *mut gio::GCancellable) {
    let td = &mut *task_data.cast::<TextPreviewTaskData>();
    if gio::g_task_return_error_if_cancelled(task) != FALSE {
        return;
    }

    td.kind = file_kind_from_name(crate::glib::cstr(td.name).unwrap_or_default());
    let full = CStr::from_ptr(td.full).to_bytes();
    let cancel: Option<gtk4::gio::Cancellable> =
        (!cancellable.is_null()).then(|| gtk4::glib::translate::from_glib_none(cancellable));
    let stamp = preview_source_stamp(full); // over SFTP for a remote file
    td.has_stamp = stamp.is_some();
    td.stamp = stamp.unwrap_or(td.stamp);
    td.fsize = if td.has_stamp { td.stamp.size } else { -1 };
    if td.has_stamp && td.has_cached && td.stamp == td.cached_stamp {
        td.unchanged = true;
        gio::g_task_return_boolean(task, TRUE);
        return;
    }
    td.preview = td.fsize > PREVIEW_THRESHOLD && !td.whole;
    let fp = if td.fsize >= 0 { PreviewSource::open(full, td.preview, cancel.as_ref()) } else { None };
    let Some(mut fp) = fp else {
        td.error_msg = glib::g_strdup_printf(tr("[ Cannot read: %s ]").as_ptr(), td.name);
        gio::g_task_return_boolean(task, TRUE);
        return;
    };
    // Up to n bytes at the end of contents
    let read = |fp: &mut PreviewSource, contents: *mut c_char, len: usize, n: usize| {
        // SAFETY: contents holds at least len + n bytes
        fp.read(std::slice::from_raw_parts_mut(contents.add(len).cast::<u8>(), n))
    };

    let mut cap = if td.preview { PREVIEW_BYTES } else { td.fsize as usize + 1 };
    cap = cap.max(FILE_SNIFF_BYTES);
    let mut contents = glib::g_malloc(cap + 1) as *mut c_char;
    let mut len = read(&mut fp, contents, 0, FILE_SNIFF_BYTES);
    td.kind = file_kind_detect(crate::glib::cstr(td.name).unwrap_or_default(), std::slice::from_raw_parts(contents.cast(), len));
    let structured = preview_format_has_builder(td.kind)
        && (!td.render_raw || preview_format_has_raw_builder(td.kind));
    let mut input = PreviewInput {
        path: CStr::from_ptr(td.full),
        name: CStr::from_ptr(td.name),
        size: td.fsize,
        kind: td.kind,
        head: std::slice::from_raw_parts(contents.cast::<u8>(), len.min(FILE_SNIFF_BYTES)),
        text: None,
        text_truncated: false,
        page: td.page,
        fold: td.fold.as_ref(),
        raw: td.render_raw,
        zoom: td.zoom,
        whole: td.whole,
    };

    if file_kind_is_media(td.kind) {
        let player = td.kind == FILE_KIND_VIDEO || td.kind == FILE_KIND_AUDIO;
        // remote: a copy to open
        match preview_source_local(full, player, cancel.as_ref()) {
            Ok(local) => td.local = local.map_or(null_mut(), |l| crate::glib::strdup(&l)),
            Err(err) => {
                let message = crate::glib::cstring(err.message().as_bytes());
                td.error_msg = glib::g_strdup_printf(tr("[ Cannot copy %1$s from the remote machine: %2$s ]").as_ptr(),
                                                     td.name, message.as_ptr());
            }
        }
        drop(fp);
        glib::g_free(contents.cast());
        gio::g_task_return_boolean(task, TRUE);
        return;
    }

    // Text kinds, and text content of other kinds (PEM certificates), are
    // read as text; the rest (gzipped manual pages too) as binary
    if !file_content_is_text(std::slice::from_raw_parts(contents.cast(), len)) {
        // Binary content: its structured preview, else a hex dump of the
        // first PREVIEW_BYTES only, whatever the file size
        let mut err: *mut glib::GError = null_mut();
        if structured {
            // remote: a copy to open
            match preview_source_local(full, false, cancel.as_ref()) {
                Ok(local) => td.local = local.map_or(null_mut(), |l| crate::glib::strdup(&l)),
                Err(e) => err = e.into_glib_ptr(),
            }
            input.path = CStr::from_ptr(if !td.local.is_null() { td.local } else { td.full });
            if err.is_null() {
                match preview_format_build(&input, cancel.as_ref()) {
                    Ok(doc) => td.doc = doc.into_raw().cast(),
                    Err(e) => err = e.map_or(null_mut(), |e| e.into_glib_ptr()),
                }
            }
        }
        if td.doc.is_null() {
            if cap < PREVIEW_BYTES {
                contents = glib::g_realloc(contents.cast(), PREVIEW_BYTES + 1) as *mut c_char;
            }
            while len < PREVIEW_BYTES && gio::g_cancellable_is_cancelled(cancellable) == FALSE {
                let n = read(&mut fp, contents, len, PREVIEW_BYTES - len);
                if n == 0 {
                    break;
                }
                len += n;
            }
            let reason = if err.is_null() { None } else { crate::glib::cstr((*err).message) };
            td.doc = preview_format_hex_dump(CStr::from_ptr(td.name).to_bytes(), td.kind, td.fsize,
                                             std::slice::from_raw_parts(contents.cast::<u8>(), len), reason)
                .into_raw().cast();
        }
        if !err.is_null() {
            glib::g_error_free(err);
        }
        drop(fp);
        glib::g_free(contents.cast());
        task_done(task);
        return;
    }

    // Rest of the text: to the end (the file may have grown), capped for large files
    while gio::g_cancellable_is_cancelled(cancellable) == FALSE {
        if len == cap {
            if td.preview {
                break;
            }
            cap *= 2;
            contents = glib::g_realloc(contents.cast(), cap + 1) as *mut c_char;
        }
        let n = read(&mut fp, contents, len, cap - len);
        if n == 0 {
            break;
        }
        len += n;
    }
    *contents.add(len) = 0;
    td.content_type = gio::g_content_type_guess(td.name, contents.cast(), len.min(FILE_SNIFF_BYTES), null_mut());
    drop(fp);

    if gio::g_task_return_error_if_cancelled(task) != FALSE {
        glib::g_free(contents.cast());
        return;
    }

    td.raw_len = len;
    td.encoding = UTF8.as_ptr();
    if len > 0 && g_utf8_validate(contents, len as isize, null_mut()) == FALSE {
        // UTF-16, legacy 8-bit text, or invalid bytes
        let (utf8, encoding) = text_encoding::to_utf8(std::slice::from_raw_parts(contents.cast(), len));
        td.utf8_text = gtk4::glib::translate::IntoGlibPtr::into_glib_ptr(utf8);
        td.encoding = encoding.as_ptr();
        glib::g_free(contents.cast());
    } else if len >= 3 && std::slice::from_raw_parts(contents as *const u8, 3) == b"\xEF\xBB\xBF" {
        td.encoding = UTF8_BOM.as_ptr();
        td.utf8_text = contents;
    } else {
        td.utf8_text = contents;
    }

    if structured {
        // Shown as plain text when the structured preview fails (invalid JSON...)
        let text = CStr::from_ptr(td.utf8_text);
        input.head = &text.to_bytes()[..text.to_bytes().len().min(FILE_SNIFF_BYTES)];
        input.text = Some(text);
        input.text_truncated = td.preview;
        if preview_format_reads_file(&input) {
            // remote: a copy to open
            td.local = preview_source_local(full, false, cancel.as_ref()).ok().flatten()
                .map_or(null_mut(), |l| crate::glib::strdup(&l));
            input.path = CStr::from_ptr(if !td.local.is_null() { td.local } else { td.full });
        }
        td.doc = preview_format_build(&input, cancel.as_ref()).map_or(null_mut(), |d| d.into_raw().cast());
    }
    // Rendered documents are parsed here: the UI thread only puts them in the view
    if !td.render_raw && td.doc.is_null() {
        match td.kind {
            FILE_KIND_MARKDOWN => {
                td.md = Some(markdown_parse(crate::glib::cstr(td.utf8_text).unwrap_or_default(), crate::glib::cstr(td.full),
                                            td.preview, crate::glib::cstr(td.name), td.fsize, true));
            }
            FILE_KIND_HTML => {
                td.md = Some(html_parse(crate::glib::cstr(td.utf8_text).unwrap_or_default(), crate::glib::cstr(td.full), td.preview,
                                            crate::glib::cstr(td.name), td.fsize));
            }
            FILE_KIND_ORG => {
                td.md = Some(org_render_parse(td.utf8_text, td.full, td.preview as c_int, td.name, td.fsize,
                                              td.org_folded, td.org_global_fold, &mut td.org_lines));
            }
            _ => {}
        }
    }

    task_done(task);
}

/// Previews already built (the worker's results), shown again at once when a
/// file is selected again or a workspace comes back to it
const PREVIEW_CACHE_ENTRIES: usize = 24;
const PREVIEW_CACHE_BYTES: usize = 16 * 1024 * 1024;

/// A finished preview owned by the cache
struct CachedPreview(*mut TextPreviewTaskData);

impl Drop for CachedPreview {
    fn drop(&mut self) {
        // SAFETY: owned
        unsafe { text_preview_task_data_free(self.0.cast()) };
    }
}

thread_local! {
    /// The interface thread's cache
    static PREVIEW_CACHE: std::cell::RefCell<PreviewCache<CachedPreview>> =
        std::cell::RefCell::new(PreviewCache::new(PREVIEW_CACHE_ENTRIES, PREVIEW_CACHE_BYTES));
}

/// Cache key: the file and the settings the worker built the preview with
unsafe fn preview_cache_key(full: *const c_char, render_raw: bool, page: c_uint, whole: bool,
                            fold: *const PreviewFold, zoom: f64) -> *mut c_char {
    let folds = preview_fold_signature(fold);
    let key = glib::g_strdup_printf(c"%d:%u:%d:%s:%.3f:%s".as_ptr(), render_raw as c_int, page, whole as c_int, folds,
                                    zoom, full);
    glib::g_free(folds.cast());
    key
}

/// Keep the results of a finished worker (moved out of td)
unsafe fn cache_text_preview(td: &mut TextPreviewTaskData) {
    if !td.has_stamp || !td.error_msg.is_null() {
        return;
    }
    let kept = Box::new(TextPreviewTaskData {
        app: td.app,
        name: std::mem::replace(&mut td.name, null_mut()),
        full: std::mem::replace(&mut td.full, null_mut()),
        // The C copied the pointer and left it in td too (freed twice):
        // moved here
        local: std::mem::replace(&mut td.local, null_mut()),
        render_raw: td.render_raw,
        whole: td.whole,
        page: td.page,
        zoom: td.zoom,
        kind: td.kind,
        content_type: std::mem::replace(&mut td.content_type, null_mut()),
        fsize: td.fsize,
        raw_len: td.raw_len,
        preview: td.preview,
        utf8_text: std::mem::replace(&mut td.utf8_text, null_mut()),
        doc: std::mem::replace(&mut td.doc, null_mut()),
        md: td.md.take(),
        org_lines: std::mem::replace(&mut td.org_lines, null_mut()),
        org_folded: std::mem::replace(&mut td.org_folded, null_mut()),
        org_global_fold: td.org_global_fold,
        fold: std::mem::replace(&mut td.fold, null_mut()),
        encoding: td.encoding,
        error_msg: null_mut(),
        start_us: td.start_us,
        stamp: FileStamp { size: td.stamp.size, mtime_ns: td.stamp.mtime_ns, inode: td.stamp.inode },
        has_stamp: td.has_stamp,
        cached_stamp: FileStamp { size: td.cached_stamp.size, mtime_ns: td.cached_stamp.mtime_ns,
                                  inode: td.cached_stamp.inode },
        has_cached: td.has_cached,
        unchanged: td.unchanged,
    });
    let bytes = TASK_DATA_BYTES
        + kept.md.as_ref().map_or(0, |md| md.text.len() * 2)
        + if kept.utf8_text.is_null() { 0 } else { CStr::from_ptr(kept.utf8_text).to_bytes().len() }
        + preview_doc_size(kept.doc);
    let key = preview_cache_key(kept.full, kept.render_raw, kept.page, kept.whole, kept.fold, kept.zoom);
    let stamp = kept.stamp;
    let value = CachedPreview(Box::into_raw(kept));
    // (the previews dropped only free memory: no call back into the cache)
    PREVIEW_CACHE.with(|c| c.borrow_mut().insert(CStr::from_ptr(key).to_bytes(), stamp, value, bytes));
    glib::g_free(key.cast());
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

/// A preview timing line (text, freed here): in the profile when it is on,
/// else on stderr
unsafe fn preview_timing(text: *mut c_char) {
    if profile::enabled() {
        profile::log(CStr::from_ptr(text).to_bytes());
    } else {
        g_printerr(c"%s\n".as_ptr(), text);
    }
    glib::g_free(text.cast());
}

/// What showing td puts in the buffer, and how many bytes
unsafe fn text_preview_display(td: &TextPreviewTaskData, bytes: &mut usize) -> c_int {
    *bytes = 0;
    if !td.error_msg.is_null() || file_kind_is_media(td.kind) {
        return PREVIEW_DISPLAY_TEXT;
    }
    if !td.doc.is_null() {
        *bytes = if (*td.doc).text.is_null() { 0 } else { (*(*td.doc).text).len };
        return PREVIEW_DISPLAY_DOC;
    }
    *bytes = if td.utf8_text.is_null() { 0 } else { CStr::from_ptr(td.utf8_text).to_bytes().len() };
    let rendered = !td.render_raw && matches!(td.kind, FILE_KIND_MARKDOWN | FILE_KIND_HTML | FILE_KIND_ORG);
    if rendered { PREVIEW_DISPLAY_RENDERED } else { PREVIEW_DISPLAY_TEXT }
}

/// Show td, timed for the next predictions of the display cost
unsafe fn display_text_preview(td: &TextPreviewTaskData) {
    let mut bytes = 0usize;
    let kind = text_preview_display(td, &mut bytes);
    let start_us = glib::g_get_monotonic_time();
    show_text_preview(td);
    preview_busy_learn(td.app, kind, bytes, start_us);
}

/// A PDF or a picture: rendered by its own worker, under a new cancellable
fn has_own_worker(kind: c_int) -> bool {
    file_kind_is_media(kind) && kind != FILE_KIND_AUDIO && kind != FILE_KIND_VIDEO
}

/// A worker's result, shown now (still the current preview)
unsafe extern "C" fn finish_text_preview(data: *mut c_void) -> Gboolean {
    let task = data.cast::<gio::GTask>();
    let cancellable = gio::g_task_get_cancellable(task);
    let td = gio::g_task_get_task_data(task).cast::<TextPreviewTaskData>();
    if td.is_null() || gio::g_cancellable_is_cancelled(cancellable) != FALSE
        || cancellable != (*(*td).app).preview_cancellable
    {
        return glib::G_SOURCE_REMOVE;
    }
    let td = &mut *td;
    let app = td.app;
    let ready_us = glib::g_get_monotonic_time();
    display_text_preview(td);
    if cancellable != (*app).preview_cancellable && has_own_worker(td.kind) {
        // The notice lasts until its own worker is done
        preview_busy_start(app, td.name, (*app).preview_cancellable);
    } else {
        preview_busy_stop(app);
    }
    if debug_preview_timings() {
        let end_us = glib::g_get_monotonic_time();
        let label = file_kind_label(td.kind).unwrap_or(c"Text").as_ptr();
        preview_timing(glib::g_strdup_printf(c"preview %s [%s]: %s ms (worker %s ms, display %s ms)".as_ptr(),
                                             td.name, label,
                                             crate::glib::cstring(profile::ms(end_us - td.start_us, 1).as_bytes()).as_ptr(),
                                             crate::glib::cstring(profile::ms(ready_us - td.start_us, 1).as_bytes()).as_ptr(),
                                             crate::glib::cstring(profile::ms(end_us - ready_us, 1).as_bytes()).as_ptr()));
    }
    cache_text_preview(td);
    glib::G_SOURCE_REMOVE
}

unsafe extern "C" fn unref_task(data: *mut c_void) {
    gobject::g_object_unref(data.cast());
}

unsafe extern "C" fn on_text_preview_ready(_source: *mut gobject::GObject, res: *mut gio::GAsyncResult,
                                           _data: *mut c_void) {
    let task = res.cast::<gio::GTask>();
    let cancellable = gio::g_task_get_cancellable(task);
    let td = gio::g_task_get_task_data(task).cast::<TextPreviewTaskData>();
    if td.is_null() || gio::g_cancellable_is_cancelled(cancellable) != FALSE
        || cancellable != (*(*td).app).preview_cancellable
    {
        return;
    }
    let td = &*td;
    if td.unchanged {
        return; // the cached preview shown at the selection is current
    }
    let mut bytes = 0usize;
    let kind = text_preview_display(td, &mut bytes);
    if preview_busy_expect_slow(kind, bytes) != FALSE {
        // The display freezes the window: with the notice on screen
        preview_busy_show_then(td.app, td.name, cancellable, Some(finish_text_preview),
                               gobject::g_object_ref(task.cast()).cast(), Some(unref_task));
        return;
    }
    finish_text_preview(task.cast());
}

/// A cached preview expected to be slow, shown once the notice is on screen
unsafe extern "C" fn display_cached_preview(data: *mut c_void) -> Gboolean {
    let cached = &*data.cast::<TextPreviewTaskData>();
    display_text_preview(cached);
    preview_busy_stop(cached.app);
    glib::G_SOURCE_REMOVE
}

/// The text of a file put in the preview, with its header when it is cut
unsafe fn show_plain_text(app: *mut AppData, td: &TextPreviewTaskData, code: bool) {
    let mut text: Vec<u8> = Vec::new();
    if td.preview {
        let total = glib::g_strdup_printf(c"%lld".as_ptr(), td.fsize as std::ffi::c_longlong);
        // TRANSLATORS: %1$s is the file name, %2$s its size in bytes, %3$u the bytes shown
        let header = glib::g_strdup_printf(
            tr("[ PREVIEW ] %1$s (%2$s bytes total)\nLarge file: %3$u bytes shown, the rest loads as you scroll down.\n\n")
                .as_ptr(),
            td.name, total, td.raw_len as c_uint);
        text.extend_from_slice(CStr::from_ptr(header).to_bytes());
        glib::g_free(header.cast());
        glib::g_free(total.cast());
    }
    // Line numbers start after the truncation header
    let first_line = text.iter().filter(|&&c| c == b'\n').count() as c_int;
    text.extend_from_slice(CStr::from_ptr(td.utf8_text).to_bytes());
    // The final line break ends the last line, as in the editor: a text
    // view would show it as one more, empty, line. A cut preview ends at a
    // break that more text follows.
    if !td.preview {
        text.push(0);
        let len = text.len() - 1;
        let brk = text_encoding::final_break(&text[..len]).to_bytes().len();
        text.truncate(len - brk);
    }
    gtk::gtk_text_buffer_set_text((*app).buffer, text.as_ptr().cast(), text.len() as c_int);
    preview_sync_text_lines(app, first_line);
    if code {
        diff_gutter_set_line_numbers((*app).text_view, first_line);
        color_column_set((*app).text_view, (*app).settings.color_column);
        preview_symbols_start(app, td.name, td.utf8_text, first_line);
    }
    // Git change bars, for whole files only (a truncated preview has a header)
    if !td.preview {
        diff_gutter_set_file((*app).text_view, td.full);
    } else {
        text_chunks_start(app, td.full, td.raw_len as i64, td.fsize, first_line, code as Gboolean);
    }
}

unsafe fn show_text_preview(td: &TextPreviewTaskData) {
    let app = td.app;
    preview_state_set_page(app, preview_state_page(app), if td.doc.is_null() { 0 } else { (*td.doc).pages });
    // Text cut at PREVIEW_BYTES, slides only listed: offer the whole file
    let partial = td.preview && !td.utf8_text.is_null() && td.error_msg.is_null();
    preview_full_update_shown(app, td.full, if td.error_msg.is_null() { td.doc } else { null_mut() },
                              if partial { td.raw_len as i64 } else { -1 }, td.fsize);
    preview_state_set_slides(app, (!td.doc.is_null() && td.error_msg.is_null() && (*td.doc).paged != FALSE)
                             as Gboolean);

    if glib::g_strcmp0(td.full, preview_state_path(app)) == 0
        && preview_state_set_detected(app, td.kind, td.encoding, td.content_type) != FALSE
    {
        app_emit(app, APP_EVENT_STATUS_CHANGED);
    }

    if file_kind_is_media(td.kind) && td.error_msg.is_null() {
        preview_media_show(app, td.kind, td.name, if td.local.is_null() { td.full } else { td.local });
        return;
    }
    preview_media_leave_players(app);

    preview_sync_showing(app, td.full, td.md.as_deref(),
                         (td.error_msg.is_null() && (td.doc.is_null() || (*td.doc).scroll_to_end == FALSE))
                         as Gboolean);
    search_forget_viewer_match(app);
    preview_folding_shown(app, null(), null());
    preview_location_shown(app, null(), null());
    gobject::g_object_set_data((*app).buffer.cast(), c"minimap_paged".as_ptr(), null_mut());

    if !td.error_msg.is_null() {
        apply_viewer_language(app, null(), null());
        gtk::gtk_text_buffer_set_text((*app).buffer, td.error_msg, -1);
        return;
    }

    if !td.doc.is_null() {
        apply_viewer_language(app, null(), null());
        preview_doc_show((*app).text_view.cast(), td.doc, td.full, td.name, td.fsize);
        preview_folding_shown(app, td.doc, td.full);
        preview_location_shown(app, td.doc, td.full);
        return;
    }

    let is_md = td.kind == FILE_KIND_MARKDOWN && !td.render_raw;
    let is_html = td.kind == FILE_KIND_HTML && !td.render_raw;
    let is_org = td.kind == FILE_KIND_ORG && !td.render_raw;
    let mut code = false;
    if is_md || is_html || is_org {
        apply_viewer_language(app, null(), null());
        set_view_monospace((*app).text_view, FALSE);
        gtk::gtk_text_view_set_wrap_mode((*app).text_view.cast(), gtk::GTK_WRAP_WORD_CHAR);
        set_view_text_padding((*app).text_view);
    } else {
        let has_lang = apply_viewer_language(app, td.name, td.content_type) != FALSE;
        code = has_lang || is_code_file(td.name) != FALSE || td.render_raw
            || (!td.utf8_text.is_null() && CStr::from_ptr(td.utf8_text).to_bytes().starts_with(b"#!"));
        // File contents (code or plain text) in the code font, as in
        // editors; rendered documents use the interface font
        set_view_monospace((*app).text_view, TRUE);
        gtk::gtk_text_view_set_wrap_mode((*app).text_view.cast(), gtk::GTK_WRAP_NONE);
        set_view_text_padding((*app).text_view);
    }

    if td.utf8_text.is_null() {
        return;
    }
    let buffer = (*app).buffer;
    let view = (*app).text_view.cast::<gtk::GtkTextView>();
    if is_md {
        // Parsed by the worker (text_preview_thread_func())
        ensure_markdown_tags(&gtk4::glib::translate::from_glib_none(buffer));
        if let Some(md) = td.md.as_deref() {
            md_out_show(&gtk4::glib::translate::from_glib_none(buffer),
                    Option::as_ref(&*gtk4::glib::translate::from_glib_borrow::<_, Option<gtk4::TextView>>(view)), md);
        }
    } else if is_html {
        ensure_html_tags(&from_glib_none(buffer));
        if let Some(md) = td.md.as_deref() {
            md_out_show(&gtk4::glib::translate::from_glib_none(buffer),
                    Option::as_ref(&*gtk4::glib::translate::from_glib_borrow::<_, Option<gtk4::TextView>>(view)), md);
        }
    } else if is_org {
        if let Some(md) = td.md.as_deref() {
            orgmode_show(buffer, view, md, td.org_lines);
        }
    } else {
        show_plain_text(app, td, code);
    }
}

/// Preview a file. Its kind is detected from its content in a worker thread
/// (one read serves detection and text), so the UI thread does no file I/O.
///
/// # Safety
/// `app` the application's data; name and full C strings.
pub unsafe extern "C" fn load_file_content(app: *mut AppData, name: *const c_char, full: *const c_char) {
    preview_sync_loading(app, full);
    text_chunks_stop(app);
    preview_full_reset(app, full);
    if !(*app).preview_cancellable.is_null() {
        gio::g_cancellable_cancel((*app).preview_cancellable);
        gobject::g_object_unref((*app).preview_cancellable.cast());
        (*app).preview_cancellable = null_mut();
    }
    (*app).preview_cancellable = gio::g_cancellable_new();

    let render_raw = preview_state_raw(app) != FALSE;
    let mut td = Box::new(TextPreviewTaskData {
        app,
        name: glib::g_strdup(name),
        full: glib::g_strdup(full),
        local: null_mut(),
        render_raw,
        whole: preview_full_wanted(app, full) != FALSE,
        page: if render_raw { 0 } else { preview_state_page(app) },
        zoom: preview_state_zoom(app),
        kind: 0,
        content_type: null_mut(),
        fsize: 0,
        raw_len: 0,
        preview: false,
        utf8_text: null_mut(),
        doc: null_mut(),
        md: None,
        org_lines: null_mut(),
        org_folded: null_mut(),
        org_global_fold: 0,
        fold: null_mut(),
        encoding: null(),
        error_msg: null_mut(),
        start_us: glib::g_get_monotonic_time(),
        stamp: FileStamp { size: 0, mtime_ns: 0, inode: 0 },
        has_stamp: false,
        cached_stamp: FileStamp { size: 0, mtime_ns: 0, inode: 0 },
        has_cached: false,
        unchanged: false,
    });
    td.org_folded = org_fold_state_copy(app, &mut td.org_global_fold); // for the worker
    td.fold = preview_folding_state(app, full);
    let other = glib::g_strcmp0(full, preview_state_path(app)) != 0;
    if other {
        preview_state_set_page(app, 0, 0);
        // Provisional kind until the content is read
        preview_state_set_detected(app, file_kind_from_name(crate::glib::cstr(name).unwrap_or_default()), preview_state_encoding(app), null());
    }

    // Built before: show it now; the worker only checks the file is
    // unchanged. Not for the file already shown (reloaded because it
    // changed): it would only draw the old content again before the new one.
    let mut cached: *mut TextPreviewTaskData = null_mut();
    if other {
        let key = preview_cache_key(full, td.render_raw, td.page, td.whole, td.fold, td.zoom);
        let k = CStr::from_ptr(key).to_bytes();
        if let Some((p, stamp)) = PREVIEW_CACHE.with(|c| c.borrow_mut().lookup(k).map(|(p, s)| (p.0, s))) {
            cached = p;
            td.cached_stamp = stamp;
        }
        glib::g_free(key.cast());
    }
    if !cached.is_null() {
        td.has_cached = true;
        (*cached).app = app;
        let mut bytes = 0usize;
        let kind = text_preview_display(&*cached, &mut bytes);
        if preview_busy_expect_slow(kind, bytes) != FALSE {
            // Owned by the cache; a newer preview drops the display first
            preview_busy_show_then(app, name, (*app).preview_cancellable, Some(display_cached_preview),
                                   cached.cast(), None);
        } else {
            display_text_preview(&*cached);
        }
        preview_state_set_detected(app, (*cached).kind, (*cached).encoding, (*cached).content_type);
        if debug_preview_timings() {
            preview_timing(glib::g_strdup_printf(c"preview %s [cached]: %s ms".as_ptr(), name,
                                                 crate::glib::cstring(profile::ms(glib::g_get_monotonic_time() - td.start_us, 1).as_bytes()).as_ptr()));
        }
    }

    // A cached PDF or picture: its own worker is rendering it now
    if cached.is_null() || has_own_worker((*cached).kind) {
        preview_busy_start(app, name, (*app).preview_cancellable);
    }

    let task = gio::g_task_new(null_mut(), (*app).preview_cancellable, Some(on_text_preview_ready), null_mut());
    gio::g_task_set_task_data(task, Box::into_raw(td).cast(), Some(text_preview_task_data_free));
    gio::g_task_run_in_thread(task, Some(text_preview_thread_func));
    gobject::g_object_unref(task.cast());
}
