//! Occurrences of the identifier at the cursor (src/code/code_highlight.h,
//! docs/code-nav.md): 250 ms after the cursor stops on an identifier, its
//! other places in the file are marked (tag "code-occurrence"); a ready
//! server giving documentHighlightProvider says which ones, otherwise (or
//! when it fails) the same whole word. An edit clears them.
//!
//! Written on the C API of GTK, as the C was.

use crate::code::code_intel::{code_intel_byte_index, code_intel_cancel, code_intel_provides, code_intel_request,
                              code_intel_server_column, CODE_INTEL_READY};
use crate::code::code_nav::code_nav_is_code;
use crate::formats::json_view::JsonValue;
use crate::code::code_symbol::{code_is_word_char, code_lang_from_name, code_word_at};
use crate::code::lsp_highlight::lsp_highlight_parse;
use crate::code::lsp_protocol::lsp_params_position;
use crate::core::app_types::{AppData, EditorTab};
use crate::theme::text_tags::text_tag_make;
use gtk4::ffi as gtk;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};

type Widget = gtk::GtkWidget;
type Gboolean = gffi::gboolean;
const FALSE: Gboolean = 0;

const HIGHLIGHT_KEY: &CStr = c"code-highlight";
const HIGHLIGHT_DELAY_MS: c_uint = 250;
const HIGHLIGHT_MAX_CHARS: c_int = 2 * 1024 * 1024;
const HIGHLIGHT_TAG: &CStr = c"code-occurrence";
const PROVIDER: &CStr = c"documentHighlightProvider";

/// LspHighlight (lsp_highlight.h)
#[repr(C)]
struct LspHighlight {
    line: c_int,
    column: c_int,
    end_line: c_int,
    end_column: c_int,
    kind: c_int,
}

struct Highlight {
    app: *mut AppData,
    tab: *mut EditorTab,
    timer: c_uint,
    serial: c_uint,   // of the latest lookup: older answers are dropped
    request: i64,     // the server request running, or 0
    shown: bool,      // the tag is applied
    line: c_int,      // the word last looked up (byte indexes), line -1: none
    start: c_int,
    end: c_int,
}

struct Lookup {
    view: gobject::GWeakRef,
    serial: c_uint,
    word: *mut c_char,
}

unsafe fn highlight_of(tab: *mut EditorTab) -> *mut Highlight {
    if tab.is_null() || (*tab).view.is_null() {
        return null_mut();
    }
    gobject::g_object_get_data((*tab).view.cast(), HIGHLIGHT_KEY.as_ptr()) as *mut Highlight
}

unsafe extern "C" fn lookup_free(p: *mut c_void) {
    let mut l = Box::from_raw(p as *mut Lookup);
    gobject::g_weak_ref_clear(&mut l.view);
    gffi::g_free(l.word.cast());
}

unsafe fn cancel_request(h: &mut Highlight) {
    if h.request != 0 {
        code_intel_cancel(h.app, h.tab, h.request);
    }
    h.request = 0;
}

unsafe fn clear(h: &mut Highlight) {
    h.serial = h.serial.wrapping_add(1);
    cancel_request(h);
    h.line = -1;
    if !h.shown {
        return;
    }
    let buf = (*h.tab).buffer;
    let mut s: gtk::GtkTextIter = std::mem::zeroed();
    let mut e: gtk::GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_bounds(buf, &mut s, &mut e);
    gtk::gtk_text_buffer_remove_tag_by_name(buf, HIGHLIGHT_TAG.as_ptr(), &s, &e);
    h.shown = false;
}

unsafe fn ensure_tag(buf: *mut gtk::GtkTextBuffer) {
    if gtk::gtk_text_tag_table_lookup(gtk::gtk_text_buffer_get_tag_table(buf), HIGHLIGHT_TAG.as_ptr()).is_null() {
        let mut v: gobject::GValue = std::mem::zeroed();
        gobject::g_value_init(&mut v, gobject::G_TYPE_STRING);
        gobject::g_value_set_static_string(&mut v, c"@editor_occurrence".as_ptr());
        let names = [c"background".as_ptr()];
        text_tag_make(buf, HIGHLIGHT_TAG.as_ptr(), FALSE, 1, names.as_ptr(), &v, null(), null());
        gobject::g_value_unset(&mut v);
    }
}

/// Every whole word equal to word
unsafe fn highlight_words(h: &mut Highlight, word: *const c_char) {
    let buf = (*h.tab).buffer;
    let lang = code_lang_from_name((*h.tab).path);
    ensure_tag(buf);
    let mut from: gtk::GtkTextIter = std::mem::zeroed();
    let mut ms: gtk::GtkTextIter = std::mem::zeroed();
    let mut me: gtk::GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_start_iter(buf, &mut from);
    while gtk::gtk_text_iter_forward_search(&from, word, gtk::GTK_TEXT_SEARCH_TEXT_ONLY, &mut ms, &mut me, null())
          != FALSE
    {
        let mut before = ms;
        let start_ok = gtk::gtk_text_iter_backward_char(&mut before) == FALSE
                       || code_is_word_char(lang, gtk::gtk_text_iter_get_char(&before)) == FALSE;
        let end_ok =
            gtk::gtk_text_iter_is_end(&me) != FALSE || code_is_word_char(lang, gtk::gtk_text_iter_get_char(&me)) == FALSE;
        if start_ok && end_ok {
            gtk::gtk_text_buffer_apply_tag_by_name(buf, HIGHLIGHT_TAG.as_ptr(), &ms, &me);
            h.shown = true;
        }
        from = me;
    }
}

/// The iter at a byte index of line, clamped to the line; FALSE past the end
unsafe fn iter_at(buf: *mut gtk::GtkTextBuffer, it: &mut gtk::GtkTextIter, line: c_int, index: c_int) -> bool {
    if line >= gtk::gtk_text_buffer_get_line_count(buf) {
        return false;
    }
    gtk::gtk_text_buffer_get_iter_at_line(buf, it, line);
    let mut end = *it;
    if gtk::gtk_text_iter_ends_line(&end) == FALSE {
        gtk::gtk_text_iter_forward_to_line_end(&mut end);
    }
    let len = gtk::gtk_text_iter_get_line_index(&end);
    gtk::gtk_text_buffer_get_iter_at_line_index(buf, it, line, index.clamp(0, len));
    true
}

/// The Highlight of the view a lookup was made for, NULL when gone
unsafe fn lookup_highlight(l: &mut Lookup) -> *mut Highlight {
    let view = gobject::g_weak_ref_get(&mut l.view);
    if view.is_null() {
        return null_mut();
    }
    let h = gobject::g_object_get_data(view, HIGHLIGHT_KEY.as_ptr()) as *mut Highlight;
    gobject::g_object_unref(view);
    h
}

unsafe extern "C" fn on_server_highlights(app: *mut AppData, tab: *mut EditorTab, result: *const JsonValue,
                                          utf8: Gboolean, data: *mut c_void) {
    let l = &mut *(data as *mut Lookup);
    let h = lookup_highlight(l);
    if h.is_null() || (*h).tab != tab || l.serial != (*h).serial {
        return;
    }
    let h = &mut *h;
    h.request = 0;
    let places = lsp_highlight_parse(result.cast());
    if places.is_null() {
        highlight_words(h, l.word); // the server failed: whole words
        return;
    }
    let buf = (*tab).buffer;
    ensure_tag(buf);
    let items = std::slice::from_raw_parts((*places).data as *const LspHighlight, (*places).len as usize);
    for p in items {
        let mut s: gtk::GtkTextIter = std::mem::zeroed();
        let mut e: gtk::GtkTextIter = std::mem::zeroed();
        if !iter_at(buf, &mut s, p.line, code_intel_byte_index(app, (*tab).path, p.line, p.column, utf8))
           || !iter_at(buf, &mut e, p.end_line, code_intel_byte_index(app, (*tab).path, p.end_line, p.end_column, utf8))
           || gtk::gtk_text_iter_compare(&s, &e) >= 0
        {
            continue;
        }
        gtk::gtk_text_buffer_apply_tag_by_name(buf, HIGHLIGHT_TAG.as_ptr(), &s, &e);
        h.shown = true;
    }
    gffi::g_array_unref(places.cast());
}

unsafe extern "C" fn highlight_params(app: *mut AppData, _tab: *mut EditorTab, path: *const c_char, utf8: Gboolean,
                                      data: *mut c_void) -> *mut c_char {
    let l = &mut *(data as *mut Lookup);
    let h = lookup_highlight(l);
    if h.is_null() || (*h).line < 0 {
        return null_mut();
    }
    let h = &*h;
    lsp_params_position(path, h.line, code_intel_server_column(app, path, h.line, h.start, utf8), -1)
}

unsafe extern "C" fn on_timer(data: *mut c_void) -> Gboolean {
    let h = &mut *(data as *mut Highlight);
    h.timer = 0;
    let buf = (*h.tab).buffer;
    let mut it: gtk::GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_iter_at_mark(buf, &mut it, gtk::gtk_text_buffer_get_insert(buf));
    let mut word: *mut c_char = null_mut();
    let line = gtk::gtk_text_iter_get_line(&it);
    let (mut ws, mut we) = (0, 0);
    if gtk::gtk_text_buffer_get_has_selection(buf) == FALSE
       && gtk::gtk_text_buffer_get_char_count(buf) < HIGHLIGHT_MAX_CHARS
       && code_nav_is_code(h.tab) != FALSE
    {
        let mut s = it;
        gtk::gtk_text_iter_set_line_offset(&mut s, 0);
        let mut e = s;
        if gtk::gtk_text_iter_ends_line(&e) == FALSE {
            gtk::gtk_text_iter_forward_to_line_end(&mut e);
        }
        let text = gtk::gtk_text_iter_get_slice(&s, &e);
        if code_word_at(text, -1, gtk::gtk_text_iter_get_line_index(&it), code_lang_from_name((*h.tab).path), &mut ws,
                        &mut we)
           != FALSE
        {
            word = gffi::g_strndup(text.add(ws as usize), (we - ws) as usize);
        }
        gffi::g_free(text.cast());
    }
    // Still in the word looked up, with no edit since: nothing changes
    if !word.is_null() && h.line == line && h.start == ws && h.end == we {
        gffi::g_free(word.cast());
        return gffi::G_SOURCE_REMOVE;
    }
    clear(h);
    if word.is_null() {
        return gffi::G_SOURCE_REMOVE;
    }
    h.line = line;
    h.start = ws;
    h.end = we;
    if code_intel_provides(h.app, h.tab, CODE_INTEL_READY, PROVIDER.as_ptr()) != FALSE {
        let l = Box::into_raw(Box::new(Lookup { view: std::mem::zeroed(), serial: h.serial, word: gffi::g_strdup(word) }));
        gobject::g_weak_ref_init(&mut (*l).view, (*h.tab).view.cast());
        h.request = code_intel_request(h.app, h.tab, CODE_INTEL_READY, PROVIDER.as_ptr(),
                                       c"textDocument/documentHighlight".as_ptr(), Some(highlight_params),
                                       Some(on_server_highlights), l.cast(), Some(lookup_free));
    }
    if h.request == 0 {
        highlight_words(h, word);
    }
    gffi::g_free(word.cast());
    gffi::G_SOURCE_REMOVE
}

unsafe fn schedule(h: *mut Highlight) {
    if (*h).timer != 0 {
        gffi::g_source_remove((*h).timer);
    }
    (*h).timer = gffi::g_timeout_add(HIGHLIGHT_DELAY_MS, Some(on_timer), h.cast());
}

/// An edit may make or break occurrences, and moves them: look again
unsafe fn on_edit(h: *mut Highlight) {
    if (*h).line < 0 && !(*h).shown {
        return;
    }
    clear(&mut *h);
    schedule(h);
}

unsafe extern "C" fn on_insert_text(_buffer: *mut gtk::GtkTextBuffer, _at: *mut gtk::GtkTextIter, _text: *mut c_char,
                                    _len: c_int, data: *mut c_void) {
    on_edit(data.cast());
}

unsafe extern "C" fn on_delete_range(_buffer: *mut gtk::GtkTextBuffer, _s: *mut gtk::GtkTextIter,
                                     _e: *mut gtk::GtkTextIter, data: *mut c_void) {
    on_edit(data.cast());
}

unsafe extern "C" fn on_cursor_moved(_buffer: *mut gobject::GObject, _pspec: *mut gobject::GParamSpec, data: *mut c_void) {
    let h = data as *mut Highlight;
    if (*(*h).tab).view_passive != FALSE {
        return; // another view of the split file moved it
    }
    schedule(h);
}

unsafe extern "C" fn on_view_destroy(view: *mut Widget, data: *mut c_void) {
    let h = &mut *(data as *mut Highlight);
    if h.timer != 0 {
        gffi::g_source_remove(h.timer);
    }
    h.timer = 0;
    cancel_request(h);
    h.serial = h.serial.wrapping_add(1);
    gobject::g_signal_handlers_disconnect_matched((*h.tab).buffer.cast(), gobject::G_SIGNAL_MATCH_DATA, 0, 0, null_mut(),
                                                  null_mut(), data);
    gobject::g_signal_handlers_disconnect_matched(view.cast(), gobject::G_SIGNAL_MATCH_FUNC | gobject::G_SIGNAL_MATCH_DATA,
                                                  0, 0, null_mut(), on_view_destroy as *mut c_void, data);
    gobject::g_object_set_data(view.cast(), HIGHLIGHT_KEY.as_ptr(), null_mut()); // frees h
}

/// Stop marking the occurrences in tab (its view is going)
///
/// # Safety
/// `tab` is NULL or an editor tab.
#[no_mangle]
pub unsafe extern "C" fn code_highlight_detach(tab: *mut EditorTab) {
    let h = highlight_of(tab);
    if !h.is_null() {
        on_view_destroy((*tab).view, h.cast());
    }
}

unsafe extern "C" fn highlight_free(data: *mut c_void) {
    drop(Box::from_raw(data as *mut Highlight));
}

unsafe fn connect(object: *mut c_void, signal: &CStr, handler: *const (), data: *mut c_void, after: bool) {
    let handler = std::mem::transmute::<*const (), unsafe extern "C" fn()>(handler);
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None,
                                   if after { gobject::G_CONNECT_AFTER } else { 0 });
}

type DestroyHandler = unsafe extern "C" fn(*mut Widget, *mut c_void);
type InsertHandler = unsafe extern "C" fn(*mut gtk::GtkTextBuffer, *mut gtk::GtkTextIter, *mut c_char, c_int, *mut c_void);
type DeleteHandler = unsafe extern "C" fn(*mut gtk::GtkTextBuffer, *mut gtk::GtkTextIter, *mut gtk::GtkTextIter, *mut c_void);
type NotifyHandler = unsafe extern "C" fn(*mut gobject::GObject, *mut gobject::GParamSpec, *mut c_void);

/// Mark the occurrences of the identifier at the cursor of tab (once per
/// view)
///
/// # Safety
/// `app` is the application's data; `tab` is NULL or an editor tab.
#[no_mangle]
pub unsafe extern "C" fn code_highlight_attach(app: *mut AppData, tab: *mut EditorTab) {
    if tab.is_null() || (*tab).view.is_null() || (*tab).buffer.is_null() || !highlight_of(tab).is_null() {
        return;
    }
    let h = Box::into_raw(Box::new(Highlight { app, tab, timer: 0, serial: 0, request: 0, shown: false, line: -1, start: 0,
                                               end: 0 }));
    gobject::g_object_set_data_full((*tab).view.cast(), HIGHLIGHT_KEY.as_ptr(), h.cast(), Some(highlight_free));
    connect((*tab).view.cast(), c"destroy", on_view_destroy as DestroyHandler as *const (), h.cast(), false);
    connect((*tab).buffer.cast(), c"insert-text", on_insert_text as InsertHandler as *const (), h.cast(), true);
    connect((*tab).buffer.cast(), c"delete-range", on_delete_range as DeleteHandler as *const (), h.cast(), true);
    connect((*tab).buffer.cast(), c"notify::cursor-position", on_cursor_moved as NotifyHandler as *const (), h.cast(),
            false);
}
