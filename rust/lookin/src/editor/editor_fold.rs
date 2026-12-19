//! Folding of the editor tabs (editor/editor_fold.rs, docs/code-nav.md):
//! the ranges of a ready language server (textDocument/foldingRange), else
//! the built-in scan (fold_ranges), read again after a pause in the edits;
//! the folded lines hidden by an invisible tag; the fold column of the
//! gutter; the commands of each mode.

use crate::code::code_intel::{code_intel_cancel, code_intel_provides, code_intel_request, CODE_INTEL_RUNNING};
use crate::editor::editor_modes::editor_mode_message;
use crate::formats::json_view::JsonValue;
use crate::code::code_symbol::code_lang_from_name;
use crate::code::fold_ranges::{fold_ranges_compute, fold_ranges_normalize, fold_ranges_starting, fold_style_for_name,
                               FoldRange};
use crate::code::lsp_fold::{lsp_fold_params, lsp_fold_parse};
use crate::core::app_types::{AppData, EditorTab};
use crate::editor::editor_defs::{EDITOR_MODE_EMACS, EDITOR_MODE_NOTEPAD, EDITOR_MODE_ORGMODE};
use crate::editor::editor_modes_private::{connect, EditorModeState, EMACS_MINI_NONE, EMACS_PREFIX_NONE};
use crate::gettext::tr_static;
use crate::glib::{Gboolean, FALSE, TRUE};
use crate::widgets::diff_gutter::{diff_gutter_queue_draw_all, diff_gutter_set_fold_funcs, DIFF_GUTTER_FOLD_CLOSED,
                                  DIFF_GUTTER_FOLD_NONE, DIFF_GUTTER_FOLD_OPEN};
use gtk4::ffi as gtk;
use gtk4::ffi::{GtkTextBuffer, GtkTextIter};
use gtk4::gdk::ffi as gdk;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;

const FOLD_KEY: &CStr = c"editor-fold";
const PREFIX_KEY: &CStr = c"editor-fold-prefix";
const FOLD_DELAY_MS: c_uint = 600;
const FOLD_FIRST_DELAY_MS: c_uint = 200; // the tab's server is started by then
/// A server that has not answered by then (starting, indexing) is not waited for
const SERVER_WAIT_MS: c_uint = 2500;
/// Larger texts are not scanned
const FOLD_MAX_CHARS: c_int = 4 * 1024 * 1024;
/// CODE_LANG_LATEX (code_symbol.rs)
const CODE_LANG_LATEX: c_int = crate::code::code_symbol::LANG_LATEX;

/// EditorFoldAction
pub const EDITOR_FOLD_TOGGLE: c_int = 0;
pub const EDITOR_FOLD_CLOSE: c_int = 1;
pub const EDITOR_FOLD_OPEN: c_int = 2;
pub const EDITOR_FOLD_TOGGLE_ALL_LEVELS: c_int = 3;
pub const EDITOR_FOLD_CLOSE_ALL_LEVELS: c_int = 4;
pub const EDITOR_FOLD_OPEN_ALL_LEVELS: c_int = 5;
pub const EDITOR_FOLD_CLOSE_EVERYTHING: c_int = 6;
pub const EDITOR_FOLD_OPEN_EVERYTHING: c_int = 7;
pub const EDITOR_FOLD_NEXT: c_int = 8;
pub const EDITOR_FOLD_PREVIOUS: c_int = 9;

/// A folded range
struct Folded {
    mark: *mut gtk::GtkTextMark, // start of its shown line; right gravity
    lines: c_int,                // lines hidden after it
}

struct Folds {
    app: *mut AppData,
    buffer: *mut GtkTextBuffer,
    tag: *mut gtk::GtkTextTag,      // invisible
    ranges: *mut glib::GArray,      // FoldRange: the lines as they are (moved by edits)
    folded: Vec<Box<Folded>>,
    timer: c_uint,                  // read the ranges again
    wait_timer: c_uint,             // the server's answer awaited
    serial: c_uint,                 // of the last reading: older answers are dropped
    server_serial: c_uint,          // the reading the server answered
    request: i64,                   // the server's request, 0 when none
    cancel: *mut gio::GCancellable, // the built-in scan
    cursor_line: c_int,             // where the cursor was before its last move
    adjusting: bool,                // the cursor moved here
    orphaned: bool,                 // timers stopped: no tab showed the buffer
}

type F = *mut Folds;

/// A reading of the ranges: answers find their buffer again (if still there)
struct Job {
    buffer: gobject::GWeakRef,
    serial: c_uint,
    text: *mut c_char, // built-in scan
    style: c_int,
    ranges: *mut glib::GArray, // its result
}

unsafe extern "C" fn job_free(p: *mut c_void) {
    let mut j = Box::from_raw(p as *mut Job);
    gobject::g_weak_ref_clear(&mut j.buffer);
    glib::g_free(j.text.cast());
    if !j.ranges.is_null() {
        glib::g_array_unref(j.ranges);
    }
}

unsafe fn job_new(f: F) -> *mut Job {
    let j = Box::into_raw(Box::new(Job {
        buffer: std::mem::zeroed(),
        serial: (*f).serial,
        text: null_mut(),
        style: 0,
        ranges: null_mut(),
    }));
    gobject::g_weak_ref_init(&mut (*j).buffer, (*f).buffer.cast());
    j
}

/// The folds of the job's buffer while the job is the last reading
unsafe fn job_folds(j: *mut Job) -> F {
    let buffer = gobject::g_weak_ref_get(&mut (*j).buffer);
    if buffer.is_null() {
        return null_mut();
    }
    let f = gobject::g_object_get_data(buffer, FOLD_KEY.as_ptr()) as F;
    gobject::g_object_unref(buffer);
    if !f.is_null() && (*f).serial == (*j).serial {
        f
    } else {
        null_mut()
    }
}

unsafe fn folds_of(tab: *mut EditorTab) -> F {
    if tab.is_null() || (*tab).buffer.is_null() || (*tab).mode == EDITOR_MODE_ORGMODE {
        return null_mut();
    }
    gobject::g_object_get_data((*tab).buffer.cast(), FOLD_KEY.as_ptr()) as F
}

/// A tab showing the buffer
unsafe fn tab_of(f: F) -> *mut EditorTab {
    let mut l = (*(*f).app).editors;
    while !l.is_null() {
        let t = (*l).data as *mut EditorTab;
        if !t.is_null() && (*t).buffer == (*f).buffer {
            return t;
        }
        l = (*l).next;
    }
    null_mut()
}

unsafe fn iter() -> GtkTextIter {
    std::mem::zeroed()
}

unsafe fn ranges<'a>(f: F) -> &'a mut [FoldRange] {
    let a = (*f).ranges;
    if (*a).len == 0 {
        &mut []
    } else {
        std::slice::from_raw_parts_mut((*a).data as *mut FoldRange, (*a).len as usize)
    }
}

// --- Folded ranges ---

unsafe fn folded_line(f: F, fd: &Folded) -> c_int {
    let mut it = iter();
    gtk::gtk_text_buffer_get_iter_at_mark((*f).buffer, &mut it, fd.mark);
    gtk::gtk_text_iter_get_line(&it)
}

/// The hidden text of a fold: its lines after the shown one, with their breaks
unsafe fn folded_region(f: F, fd: &Folded, a: &mut GtkTextIter, b: &mut GtkTextIter) -> bool {
    let line = folded_line(f, fd);
    let n = gtk::gtk_text_buffer_get_line_count((*f).buffer);
    if line + 1 >= n {
        return false;
    }
    gtk::gtk_text_buffer_get_iter_at_line((*f).buffer, a, line + 1);
    if line + fd.lines + 1 < n {
        gtk::gtk_text_buffer_get_iter_at_line((*f).buffer, b, line + fd.lines + 1);
    } else {
        gtk::gtk_text_buffer_get_end_iter((*f).buffer, b);
    }
    true
}

unsafe fn folded_index_at(f: F, line: c_int) -> c_int {
    for (i, fd) in (*f).folded.iter().enumerate() {
        if folded_line(f, fd) == line {
            return i as c_int;
        }
    }
    -1
}

unsafe fn folded_remove(f: F, i: usize) {
    let fd = (*f).folded.remove(i);
    gtk::gtk_text_buffer_delete_mark((*f).buffer, fd.mark);
}

/// The outermost fold hiding line (its index), or None
unsafe fn folded_hiding(f: F, line: c_int, start: &mut c_int) -> Option<usize> {
    let mut best = None;
    let mut best_lines = -1;
    for (i, fd) in (*f).folded.iter().enumerate() {
        let s = folded_line(f, fd);
        if line > s && line <= s + fd.lines && fd.lines > best_lines {
            best = Some(i);
            best_lines = fd.lines;
            *start = s;
        }
    }
    best
}

unsafe fn place_cursor_line(f: F, line: c_int, offset: c_int) {
    let mut it = iter();
    gtk::gtk_text_buffer_get_iter_at_line((*f).buffer, &mut it, line);
    let mut end = it;
    if gtk::gtk_text_iter_ends_line(&end) == 0 {
        gtk::gtk_text_iter_forward_to_line_end(&mut end);
    }
    gtk::gtk_text_iter_set_line_offset(&mut it, offset.min(gtk::gtk_text_iter_get_line_offset(&end)));
    (*f).adjusting = true;
    gtk::gtk_text_buffer_place_cursor((*f).buffer, &it);
    (*f).adjusting = false;
    (*f).cursor_line = line;
}

unsafe fn cursor(f: F) -> (c_int, c_int) {
    let mut it = iter();
    gtk::gtk_text_buffer_get_iter_at_mark((*f).buffer, &mut it, gtk::gtk_text_buffer_get_insert((*f).buffer));
    (gtk::gtk_text_iter_get_line(&it), gtk::gtk_text_iter_get_line_offset(&it))
}

/// Hide the folded lines (and nothing else); a hidden cursor goes to the
/// shown line of its fold
unsafe fn refresh(f: F) {
    let (mut a, mut b) = (iter(), iter());
    gtk::gtk_text_buffer_get_bounds((*f).buffer, &mut a, &mut b);
    gtk::gtk_text_buffer_remove_tag((*f).buffer, (*f).tag, &a, &b);
    for i in 0..(*f).folded.len() {
        let fd: *const Folded = &*(&(*f).folded)[i];
        if folded_region(f, &*fd, &mut a, &mut b) {
            gtk::gtk_text_buffer_apply_tag((*f).buffer, (*f).tag, &a, &b);
        }
    }
    let (line, offset) = cursor(f);
    let mut start = 0;
    if folded_hiding(f, line, &mut start).is_some() {
        place_cursor_line(f, start, offset);
    }
    diff_gutter_queue_draw_all();
}

unsafe fn fold_range(f: F, r: FoldRange) {
    if folded_index_at(f, r.start) >= 0 {
        return;
    }
    let mut it = iter();
    gtk::gtk_text_buffer_get_iter_at_line((*f).buffer, &mut it, r.start);
    let mark = gtk::gtk_text_buffer_create_mark((*f).buffer, std::ptr::null(), &it, FALSE);
    (*f).folded.push(Box::new(Folded { mark, lines: r.end - r.start }));
}

// --- Edits ---

/// An edit inside a fold opens it (and the line breaks it adds or removes
/// move the ranges until they are read again)
unsafe extern "C" fn on_insert_text(_buffer: *mut GtkTextBuffer, pos: *mut GtkTextIter, text: *mut c_char, len: c_int,
                                    data: *mut c_void) {
    let f = data as F;
    let mut opened = false;
    let mut i = (*f).folded.len() as isize - 1;
    while i >= 0 {
        let (mut a, mut b) = (iter(), iter());
        let fd: *const Folded = &*(&(*f).folded)[i as usize];
        if folded_region(f, &*fd, &mut a, &mut b)
            && gtk::gtk_text_iter_compare(pos, &a) >= 0
            && gtk::gtk_text_iter_compare(pos, &b) < 0
        {
            folded_remove(f, i as usize);
            opened = true;
        }
        i -= 1;
    }
    if opened {
        refresh(f);
    }
    let bytes = std::slice::from_raw_parts(text as *const u8, len.max(0) as usize);
    let added = bytes.iter().filter(|&&c| c == b'\n').count() as c_int;
    if added == 0 {
        return;
    }
    let line = gtk::gtk_text_iter_get_line(pos);
    for r in ranges(f) {
        if r.start > line {
            r.start += added;
        }
        if r.end >= line {
            r.end += added;
        }
    }
}

unsafe extern "C" fn on_delete_range(_buffer: *mut GtkTextBuffer, start: *mut GtkTextIter, end: *mut GtkTextIter,
                                     data: *mut c_void) {
    let f = data as F;
    let mut opened = false;
    let mut i = (*f).folded.len() as isize - 1;
    while i >= 0 {
        let (mut a, mut b) = (iter(), iter());
        let fd: *const Folded = &*(&(*f).folded)[i as usize];
        // The hidden lines, or the break before them
        if folded_region(f, &*fd, &mut a, &mut b)
            && gtk::gtk_text_iter_compare(start, &b) < 0
            && gtk::gtk_text_iter_compare(end, &a) >= 0
        {
            folded_remove(f, i as usize);
            opened = true;
        }
        i -= 1;
    }
    if opened {
        refresh(f);
    }
    let first = gtk::gtk_text_iter_get_line(start);
    let removed = gtk::gtk_text_iter_get_line(end) - first;
    if removed == 0 {
        return;
    }
    for r in ranges(f) {
        if r.start > first + removed {
            r.start -= removed;
        } else if r.start > first {
            // gone
            r.start = -1;
            r.end = -1;
        }
        if r.end > first {
            r.end = (r.end - removed).max(first);
        }
    }
    let mut v = ranges(f).to_vec();
    fold_ranges_normalize(&mut v, -1);
    glib::g_array_unref((*f).ranges);
    (*f).ranges = crate::glib::array_from(&v).cast();
}

// --- The cursor ---

/// A line-by-line move steps over a fold; any other move into one opens it
unsafe extern "C" fn on_mark_set(buffer: *mut GtkTextBuffer, where_: *const GtkTextIter, mark: *mut gtk::GtkTextMark,
                                 data: *mut c_void) {
    let f = data as F;
    if mark != gtk::gtk_text_buffer_get_insert(buffer) || (*f).adjusting {
        return;
    }
    let line = gtk::gtk_text_iter_get_line(where_);
    let from = (*f).cursor_line;
    (*f).cursor_line = line;
    let mut start = 0;
    let fd = if (*f).folded.is_empty() { None } else { folded_hiding(f, line, &mut start) };
    let Some(fd) = fd else { return };
    let end = start + (&(*f).folded)[fd].lines;
    let offset = gtk::gtk_text_iter_get_line_offset(where_);
    if from == start && line == start + 1 {
        place_cursor_line(f, if end + 1 < gtk::gtk_text_buffer_get_line_count(buffer) { end + 1 } else { start }, offset);
        return;
    }
    if from == end + 1 && line == end {
        place_cursor_line(f, start, offset);
        return;
    }
    while let Some(i) = folded_hiding(f, line, &mut start) {
        folded_remove(f, i);
    }
    refresh(f);
}

// --- Reading the ranges ---

unsafe fn apply_ranges(f: F, new_ranges: *mut glib::GArray) {
    glib::g_array_unref((*f).ranges);
    (*f).ranges = new_ranges;
    // A fold stays while a range still starts on its line
    let mut i = (*f).folded.len() as isize - 1;
    while i >= 0 {
        let line = folded_line(f, &(&(*f).folded)[i as usize]);
        let k = fold_ranges_starting(ranges(f), line);
        if k < 0 {
            folded_remove(f, i as usize);
        } else {
            let r = ranges(f)[k as usize];
            (&mut (*f).folded)[i as usize].lines = r.end - r.start;
        }
        i -= 1;
    }
    refresh(f);
}

unsafe extern "C" fn scan_worker(task: *mut gio::GTask, _src: *mut gobject::GObject, task_data: *mut c_void,
                                 cancel: *mut gio::GCancellable) {
    let j = task_data as *mut Job;
    if gio::g_cancellable_is_cancelled(cancel) == 0 {
        (*j).ranges = crate::glib::array_from(&fold_ranges_compute(crate::glib::cstr((*j).text).unwrap_or_default(), (*j).style)).cast();
    }
    gio::g_task_return_boolean(task, (gio::g_cancellable_is_cancelled(cancel) == 0) as Gboolean);
}

unsafe extern "C" fn on_scanned(_src: *mut gobject::GObject, res: *mut gio::GAsyncResult, _data: *mut c_void) {
    let task = res as *mut gio::GTask;
    if gio::g_task_propagate_boolean(task, null_mut()) == 0 {
        return;
    }
    let j = gio::g_task_get_task_data(task) as *mut Job;
    let f = job_folds(j);
    if f.is_null() || (*f).server_serial == (*j).serial || (*j).ranges.is_null() {
        return;
    }
    let r = std::mem::replace(&mut (*j).ranges, null_mut());
    apply_ranges(f, r);
}

unsafe fn start_scan(f: F, tab: *mut EditorTab) {
    if !(*f).cancel.is_null() {
        gio::g_cancellable_cancel((*f).cancel);
        gobject::g_object_unref((*f).cancel.cast());
        (*f).cancel = null_mut();
    }
    if gtk::gtk_text_buffer_get_char_count((*f).buffer) > FOLD_MAX_CHARS {
        apply_ranges(f, glib::g_array_new(FALSE, FALSE, std::mem::size_of::<FoldRange>() as c_uint));
        return;
    }
    let j = job_new(f);
    let (mut a, mut b) = (iter(), iter());
    gtk::gtk_text_buffer_get_bounds((*f).buffer, &mut a, &mut b);
    (*j).text = gtk::gtk_text_buffer_get_text((*f).buffer, &a, &b, TRUE);
    (*j).style = fold_style_for_name(crate::glib::cstr((*tab).path));
    (*f).cancel = gio::g_cancellable_new();
    let task = gio::g_task_new(null_mut(), (*f).cancel, Some(on_scanned), null_mut());
    gio::g_task_set_task_data(task, j.cast(), Some(job_free));
    crate::test_hooks::g_task_run_in_thread(task.cast(), scan_worker as *mut std::ffi::c_void);
    gobject::g_object_unref(task.cast());
}

unsafe extern "C" fn on_server_late(data: *mut c_void) -> Gboolean {
    let f = data as F;
    (*f).wait_timer = 0;
    let tab = tab_of(f);
    if !tab.is_null() {
        start_scan(f, tab);
    }
    glib::G_SOURCE_REMOVE
}

unsafe extern "C" fn server_params(_app: *mut AppData, _tab: *mut EditorTab, path: *const c_char, _utf8: Gboolean,
                                   _data: *mut c_void) -> *mut c_char {
    crate::glib::strdup(&lsp_fold_params(crate::glib::cstr(path).unwrap_or_default()))
}

unsafe extern "C" fn on_server_ranges(_app: *mut AppData, _tab: *mut EditorTab, result: *const JsonValue,
                                      _utf8: Gboolean, data: *mut c_void) {
    let f = job_folds(data as *mut Job);
    if f.is_null() {
        return;
    }
    (*f).request = 0;
    let r = lsp_fold_parse(result.as_ref(), gtk::gtk_text_buffer_get_line_count((*f).buffer));
    let Some(r) = r else {
        // Failed: the built-in scan, unless it already runs
        if (*f).wait_timer != 0 {
            glib::g_source_remove((*f).wait_timer);
            on_server_late(f.cast());
        }
        return;
    };
    if (*f).wait_timer != 0 {
        glib::g_source_remove((*f).wait_timer);
        (*f).wait_timer = 0;
    }
    (*f).server_serial = (*f).serial;
    apply_ranges(f, crate::glib::array_from(&r).cast());
}

unsafe extern "C" fn on_timer(data: *mut c_void) -> Gboolean {
    let f = data as F;
    (*f).timer = 0;
    let tab = tab_of(f);
    if tab.is_null() {
        return glib::G_SOURCE_REMOVE;
    }
    (*f).serial += 1;
    if (*f).wait_timer != 0 {
        glib::g_source_remove((*f).wait_timer);
        (*f).wait_timer = 0;
    }
    if (*f).request > 0 {
        code_intel_cancel((*f).app, tab, (*f).request);
        (*f).request = 0;
    }
    let provider = c"foldingRangeProvider".as_ptr();
    if code_intel_provides((*f).app, tab, CODE_INTEL_RUNNING, provider) != 0 {
        (*f).request = code_intel_request((*f).app, tab, CODE_INTEL_RUNNING, provider,
                                          c"textDocument/foldingRange".as_ptr(), Some(server_params),
                                          Some(on_server_ranges), job_new(f).cast(), Some(job_free));
        if (*f).request > 0 {
            (*f).wait_timer = glib::g_timeout_add(SERVER_WAIT_MS, Some(on_server_late), f.cast());
            return glib::G_SOURCE_REMOVE;
        }
    }
    start_scan(f, tab);
    glib::G_SOURCE_REMOVE
}

unsafe fn schedule(f: F, delay: c_uint) {
    if (*f).timer != 0 {
        glib::g_source_remove((*f).timer);
    }
    (*f).timer = glib::g_timeout_add(delay, Some(on_timer), f.cast());
}

unsafe extern "C" fn on_changed(_buffer: *mut GtkTextBuffer, data: *mut c_void) {
    let f = data as F;
    (*f).serial += 1; // answers for the text before are dropped
    schedule(f, FOLD_DELAY_MS);
    diff_gutter_queue_draw_all();
}

unsafe extern "C" fn folds_free(p: *mut c_void) {
    let f = Box::from_raw(p as F);
    if f.timer != 0 {
        glib::g_source_remove(f.timer);
    }
    if f.wait_timer != 0 {
        glib::g_source_remove(f.wait_timer);
    }
    if !f.cancel.is_null() {
        gio::g_cancellable_cancel(f.cancel);
        gobject::g_object_unref(f.cancel.cast());
    }
    glib::g_array_unref(f.ranges);
    // the marks go with the buffer
}

// --- The gutter ---

unsafe extern "C" fn gutter_state(_view: *mut gtk::GtkTextView, line: c_int, data: *mut c_void) -> c_uint {
    let f = folds_of(data.cast());
    if f.is_null() {
        return DIFF_GUTTER_FOLD_NONE;
    }
    if folded_index_at(f, line) >= 0 {
        return DIFF_GUTTER_FOLD_CLOSED;
    }
    if fold_ranges_starting(ranges(f), line) >= 0 {
        DIFF_GUTTER_FOLD_OPEN
    } else {
        DIFF_GUTTER_FOLD_NONE
    }
}

unsafe extern "C" fn gutter_click(view: *mut gtk::GtkTextView, line: c_int, data: *mut c_void) {
    let f = folds_of(data.cast());
    if f.is_null() {
        return;
    }
    let i = folded_index_at(f, line);
    if i >= 0 {
        folded_remove(f, i as usize);
    } else {
        let k = fold_ranges_starting(ranges(f), line);
        if k < 0 {
            return;
        }
        fold_range(f, ranges(f)[k as usize]);
    }
    refresh(f);
    gtk::gtk_widget_grab_focus(view.cast());
}

/// Fold tab's buffer (once per buffer: the views of a split file share it)
/// and show the fold column in its gutter
///
/// # Safety
/// `app` and `tab` are NULL or the application and one of its tabs.
pub unsafe extern "C" fn editor_fold_attach(app: *mut AppData, tab: *mut EditorTab) {
    if app.is_null() || tab.is_null() || (*tab).buffer.is_null() || (*tab).view.is_null() {
        return;
    }
    diff_gutter_set_fold_funcs((*tab).view, Some(gutter_state), Some(gutter_click), tab.cast());
    let known = gobject::g_object_get_data((*tab).buffer.cast(), FOLD_KEY.as_ptr()) as F;
    if !known.is_null() {
        if (*known).orphaned {
            // Shown again after its last view went: read it again
            (*known).orphaned = false;
            schedule(known, FOLD_FIRST_DELAY_MS);
        }
        return;
    }
    let tag = gtk::gtk_text_buffer_create_tag((*tab).buffer, std::ptr::null(), c"invisible".as_ptr(), TRUE,
                                              std::ptr::null::<c_char>());
    let f = Box::into_raw(Box::new(Folds {
        app,
        buffer: (*tab).buffer,
        tag,
        ranges: glib::g_array_new(FALSE, FALSE, std::mem::size_of::<FoldRange>() as c_uint),
        folded: Vec::new(),
        timer: 0,
        wait_timer: 0,
        serial: 0,
        server_serial: 0,
        request: 0,
        cancel: null_mut(),
        cursor_line: 0,
        adjusting: false,
        orphaned: false,
    }));
    (*f).cursor_line = cursor(f).0;
    gobject::g_object_set_data_full((*tab).buffer.cast(), FOLD_KEY.as_ptr(), f.cast(), Some(folds_free));
    connect((*tab).buffer.cast(), c"insert-text", on_insert_text as *const (), f.cast(), 0);
    connect((*tab).buffer.cast(), c"delete-range", on_delete_range as *const (), f.cast(), 0);
    connect((*tab).buffer.cast(), c"mark-set", on_mark_set as *const (), f.cast(), 0);
    connect((*tab).buffer.cast(), c"changed", on_changed as *const (), f.cast(), 0);
    schedule(f, FOLD_FIRST_DELAY_MS);
}

/// The view of tab is closing: its gutter forgets it
///
/// # Safety
/// `tab` is NULL or an editor tab.
pub unsafe extern "C" fn editor_fold_release(tab: *mut EditorTab) {
    if tab.is_null() || (*tab).view.is_null() {
        return;
    }
    diff_gutter_set_fold_funcs((*tab).view, None, None, null_mut());
    // The last view of the buffer: its timers would find no tab (and do
    // nothing), but they read f.app, which may be gone by then (the buffer
    // can outlive it, held by a pending idle of its view)
    let f = if (*tab).buffer.is_null() {
        null_mut()
    } else {
        gobject::g_object_get_data((*tab).buffer.cast(), FOLD_KEY.as_ptr()) as F
    };
    if f.is_null() || (*f).app.is_null() {
        return;
    }
    let mut l = (*(*f).app).editors;
    while !l.is_null() {
        let t = (*l).data as *mut EditorTab;
        if !t.is_null() && t != tab && (*t).buffer == (*f).buffer {
            return; // another view (a split) keeps it
        }
        l = (*l).next;
    }
    for timer in [&mut (*f).timer, &mut (*f).wait_timer] {
        if *timer != 0 {
            glib::g_source_remove(*timer);
            *timer = 0;
            (*f).orphaned = true;
        }
    }
}

// --- Commands ---

/// The ranges holding line, innermost first (indexes)
unsafe fn ranges_holding(f: F, line: c_int) -> Vec<usize> {
    let mut out = Vec::new();
    for (i, r) in ranges(f).iter().enumerate() {
        if r.start > line {
            break;
        }
        if line <= r.end {
            out.insert(0, i);
        }
    }
    out
}

/// Open the folds starting in [first, last]
unsafe fn open_between(f: F, first: c_int, last: c_int) -> bool {
    let mut any = false;
    let mut i = (*f).folded.len() as isize - 1;
    while i >= 0 {
        let s = folded_line(f, &(&(*f).folded)[i as usize]);
        if s >= first && s <= last {
            folded_remove(f, i as usize);
            any = true;
        }
        i -= 1;
    }
    any
}

unsafe fn close_one(f: F, line: c_int) -> bool {
    for k in ranges_holding(f, line) {
        let r = ranges(f)[k];
        if folded_index_at(f, r.start) >= 0 {
            continue;
        }
        fold_range(f, r);
        return true;
    }
    false
}

unsafe fn close_levels(f: F, line: c_int) -> bool {
    let holding = ranges_holding(f, line);
    for &k in &holding {
        fold_range(f, ranges(f)[k]);
    }
    !holding.is_empty()
}

/// zO: the fold on the cursor line and every fold inside it
unsafe fn open_levels(f: F, line: c_int) -> bool {
    let i = folded_index_at(f, line);
    if i < 0 {
        return false;
    }
    let lines = (&(*f).folded)[i as usize].lines;
    open_between(f, line, line + lines)
}

unsafe fn step(f: F, line: c_int, forward: bool) -> bool {
    let mut target = -1;
    let mut s = 0;
    for r in ranges(f).iter() {
        if forward && r.start > line {
            if folded_hiding(f, r.start, &mut s).is_some() {
                continue;
            }
            target = r.start;
            break;
        }
        if !forward && r.end < line && r.end > target {
            target = r.end;
        }
    }
    if target < 0 {
        return false;
    }
    if !forward && folded_hiding(f, target, &mut s).is_some() {
        target = s;
    }
    if target == line {
        return false;
    }
    place_cursor_line(f, target, 0);
    true
}

/// Run action at the cursor line of tab; FALSE when there was nothing to
/// do (no fold there)
///
/// # Safety
/// `tab` is NULL or an editor tab.
pub unsafe extern "C" fn editor_fold_run(tab: *mut EditorTab, action: c_int) -> Gboolean {
    let f = folds_of(tab);
    if f.is_null() {
        return FALSE;
    }
    let line = cursor(f).0;
    let done = match action {
        EDITOR_FOLD_TOGGLE => {
            let i = folded_index_at(f, line);
            if i >= 0 {
                folded_remove(f, i as usize);
            }
            i >= 0 || close_one(f, line)
        }
        EDITOR_FOLD_CLOSE => close_one(f, line),
        EDITOR_FOLD_OPEN => {
            let i = folded_index_at(f, line);
            if i >= 0 {
                folded_remove(f, i as usize);
            }
            i >= 0
        }
        EDITOR_FOLD_TOGGLE_ALL_LEVELS => {
            if folded_index_at(f, line) >= 0 {
                open_levels(f, line)
            } else {
                close_levels(f, line)
            }
        }
        EDITOR_FOLD_CLOSE_ALL_LEVELS => close_levels(f, line),
        EDITOR_FOLD_OPEN_ALL_LEVELS => open_levels(f, line),
        EDITOR_FOLD_CLOSE_EVERYTHING => {
            for k in 0..ranges(f).len() {
                fold_range(f, ranges(f)[k]);
            }
            !ranges(f).is_empty()
        }
        EDITOR_FOLD_OPEN_EVERYTHING => {
            let done = !(*f).folded.is_empty() || !ranges(f).is_empty();
            open_between(f, 0, c_int::MAX);
            done
        }
        EDITOR_FOLD_NEXT => return step(f, line, true) as Gboolean,
        EDITOR_FOLD_PREVIOUS => return step(f, line, false) as Gboolean,
        _ => false,
    };
    refresh(f);
    done as Gboolean
}

// --- Notepad and Emacs keys ---

const PREFIX_NONE: isize = 0;
const PREFIX_C_C: isize = 1;
const PREFIX_C_C_AT: isize = 2;

unsafe fn prefix_of(tab: *mut EditorTab) -> isize {
    gobject::g_object_get_data((*tab).view.cast(), PREFIX_KEY.as_ptr()) as isize
}

unsafe fn set_prefix(tab: *mut EditorTab, p: isize) {
    gobject::g_object_set_data((*tab).view.cast(), PREFIX_KEY.as_ptr(), p as *mut c_void);
}

unsafe fn run_key(tab: *mut EditorTab, action: c_int) {
    if editor_fold_run(tab, action) == 0 {
        editor_mode_message(tab, tr_static("No fold here"));
    }
}

unsafe fn is_letter(keyval: c_uint, lower: c_uint) -> bool {
    gdk::gdk_keyval_to_lower(keyval) == lower
}

/// LaTeX tabs have their own C-c prefix, which hands C-c @ over
unsafe fn latex_owns_c_c(tab: *mut EditorTab) -> bool {
    if (*tab).path.is_null() || code_lang_from_name(crate::glib::cstr((*tab).path).unwrap_or_default()) != CODE_LANG_LATEX {
        return false;
    }
    let p = CStr::from_ptr((*tab).path).to_bytes();
    match p.iter().rposition(|&c| c == b'.') {
        None => true,
        Some(i) => !p[i..].eq_ignore_ascii_case(b".bib"),
    }
}

/// C-c @ given (by LaTeX's C-c prefix): the next key is a hideshow command
///
/// # Safety
/// `tab` is NULL or an editor tab.
pub unsafe extern "C" fn editor_fold_emacs_prefix(tab: *mut EditorTab) {
    if tab.is_null() || (*tab).view.is_null() {
        return;
    }
    set_prefix(tab, PREFIX_C_C_AT);
    editor_mode_message(tab, c"C-c @-".as_ptr());
}

/// hideshow: C-c @ C-c / C-e toggle, C-h / C-d hide, C-s show, C-M-h / C-t
/// hide all, C-M-s / C-a show all
unsafe fn emacs_command(tab: *mut EditorTab, keyval: c_uint, ctrl: bool, alt: bool) {
    editor_mode_message(tab, c"".as_ptr());
    if ctrl && alt && is_letter(keyval, gdk::GDK_KEY_h as c_uint) {
        run_key(tab, EDITOR_FOLD_CLOSE_EVERYTHING);
    } else if ctrl && alt && is_letter(keyval, gdk::GDK_KEY_s as c_uint) {
        run_key(tab, EDITOR_FOLD_OPEN_EVERYTHING);
    } else if ctrl && (is_letter(keyval, gdk::GDK_KEY_c as c_uint) || is_letter(keyval, gdk::GDK_KEY_e as c_uint)) {
        run_key(tab, EDITOR_FOLD_TOGGLE);
    } else if ctrl && (is_letter(keyval, gdk::GDK_KEY_h as c_uint) || is_letter(keyval, gdk::GDK_KEY_d as c_uint)) {
        run_key(tab, EDITOR_FOLD_CLOSE);
    } else if ctrl && is_letter(keyval, gdk::GDK_KEY_s as c_uint) {
        run_key(tab, EDITOR_FOLD_OPEN);
    } else if ctrl && is_letter(keyval, gdk::GDK_KEY_t as c_uint) {
        run_key(tab, EDITOR_FOLD_CLOSE_EVERYTHING);
    } else if ctrl && is_letter(keyval, gdk::GDK_KEY_a as c_uint) {
        run_key(tab, EDITOR_FOLD_OPEN_EVERYTHING);
    } else if ctrl && is_letter(keyval, gdk::GDK_KEY_g as c_uint) {
        editor_mode_message(tab, c"Quit".as_ptr());
    } else {
        editor_mode_message(tab, c"C-c @: C-c, C-h, C-s, C-M-h or C-M-s".as_ptr());
    }
}

unsafe fn emacs_key(tab: *mut EditorTab, st: *mut EditorModeState, keyval: c_uint, state: c_uint) -> bool {
    let ctrl = state & gdk::GDK_CONTROL_MASK != 0;
    let alt = state & gdk::GDK_ALT_MASK != 0;
    let prefix = prefix_of(tab);
    if prefix != PREFIX_NONE {
        set_prefix(tab, PREFIX_NONE);
        if prefix == PREFIX_C_C_AT {
            emacs_command(tab, keyval, ctrl, alt);
        } else if !ctrl && !alt && keyval == gdk::GDK_KEY_at as c_uint {
            editor_fold_emacs_prefix(tab);
        } else {
            editor_mode_message(tab, if ctrl && is_letter(keyval, gdk::GDK_KEY_g as c_uint) {
                c"Quit".as_ptr()
            } else {
                c"C-c: C-c @ for folds".as_ptr()
            });
        }
        return true;
    }
    if ctrl
        && !alt
        && is_letter(keyval, gdk::GDK_KEY_c as c_uint)
        && (*st).emacs_prefix == EMACS_PREFIX_NONE
        && (*st).emacs_mini_mode == EMACS_MINI_NONE
        && !latex_owns_c_c(tab)
    {
        set_prefix(tab, PREFIX_C_C);
        editor_mode_message(tab, c"C-c-".as_ptr());
        return true;
    }
    false
}

/// Ctrl+Shift+[ / ], and the second key of Ctrl+K: Ctrl+L, Ctrl+[, Ctrl+],
/// Ctrl+0, Ctrl+J
unsafe fn notepad_key(tab: *mut EditorTab, st: *mut EditorModeState, keyval: c_uint, state: c_uint) -> bool {
    let ctrl = state & gdk::GDK_CONTROL_MASK != 0;
    let shift = state & gdk::GDK_SHIFT_MASK != 0;
    let alt = state & gdk::GDK_ALT_MASK != 0;
    if !ctrl || alt {
        return false;
    }
    if (*st).np_chord_k != 0 {
        let action = if is_letter(keyval, gdk::GDK_KEY_l as c_uint) {
            EDITOR_FOLD_TOGGLE
        } else if keyval == gdk::GDK_KEY_bracketleft as c_uint {
            EDITOR_FOLD_CLOSE_ALL_LEVELS
        } else if keyval == gdk::GDK_KEY_bracketright as c_uint {
            EDITOR_FOLD_OPEN_ALL_LEVELS
        } else if keyval == gdk::GDK_KEY_0 as c_uint || keyval == gdk::GDK_KEY_agrave as c_uint {
            EDITOR_FOLD_CLOSE_EVERYTHING
        } else if is_letter(keyval, gdk::GDK_KEY_j as c_uint) {
            EDITOR_FOLD_OPEN_EVERYTHING
        } else {
            return false;
        };
        (*st).np_chord_k = FALSE;
        editor_mode_message(tab, c"".as_ptr());
        run_key(tab, action);
        return true;
    }
    if shift && (keyval == gdk::GDK_KEY_braceleft as c_uint || keyval == gdk::GDK_KEY_bracketleft as c_uint) {
        run_key(tab, EDITOR_FOLD_CLOSE);
        return true;
    }
    if shift && (keyval == gdk::GDK_KEY_braceright as c_uint || keyval == gdk::GDK_KEY_bracketright as c_uint) {
        run_key(tab, EDITOR_FOLD_OPEN);
        return true;
    }
    false
}

/// Whether editor_fold_handle_key() takes this key before the mode
///
/// # Safety
/// `tab` is NULL or an editor tab.
pub unsafe extern "C" fn editor_fold_claims_key(tab: *mut EditorTab, keyval: c_uint, state: c_uint) -> Gboolean {
    if tab.is_null() || (*tab).mode_state.is_null() || folds_of(tab).is_null() {
        return FALSE;
    }
    let ctrl = state & gdk::GDK_CONTROL_MASK != 0;
    if ctrl && is_letter(keyval, gdk::GDK_KEY_q as c_uint) {
        return FALSE; // Ctrl+Q always quits
    }
    let st = (*tab).mode_state as *mut EditorModeState;
    if (*tab).mode == EDITOR_MODE_EMACS {
        return (prefix_of(tab) != PREFIX_NONE) as Gboolean;
    }
    ((*tab).mode == EDITOR_MODE_NOTEPAD
        && (*st).np_chord_k != 0
        && ctrl
        && (keyval == gdk::GDK_KEY_0 as c_uint
            || keyval == gdk::GDK_KEY_agrave as c_uint
            || is_letter(keyval, gdk::GDK_KEY_j as c_uint)
            || is_letter(keyval, gdk::GDK_KEY_l as c_uint)
            || keyval == gdk::GDK_KEY_bracketleft as c_uint
            || keyval == gdk::GDK_KEY_bracketright as c_uint)) as Gboolean
}

/// The fold keys of Notepad and Emacs mode; TRUE when taken
///
/// # Safety
/// `tab` is NULL or an editor tab.
pub unsafe extern "C" fn editor_fold_handle_key(tab: *mut EditorTab, keyval: c_uint, state: c_uint) -> Gboolean {
    if tab.is_null() || (*tab).mode_state.is_null() || folds_of(tab).is_null() {
        return FALSE;
    }
    if (keyval >= gdk::GDK_KEY_Shift_L as c_uint && keyval <= gdk::GDK_KEY_Hyper_R as c_uint)
        || keyval == gdk::GDK_KEY_ISO_Level3_Shift as c_uint
    {
        return FALSE;
    }
    let st = (*tab).mode_state as *mut EditorModeState;
    match (*tab).mode {
        EDITOR_MODE_NOTEPAD => notepad_key(tab, st, keyval, state) as Gboolean,
        EDITOR_MODE_EMACS => emacs_key(tab, st, keyval, state) as Gboolean,
        _ => FALSE,
    }
}
