//! Folding of the editor tabs (editor/editor_fold.rs, docs/code-nav.md):
//! the ranges of a ready language server (textDocument/foldingRange), else
//! the built-in scan (fold_ranges), read again after a pause in the edits;
//! the folded lines hidden by an invisible tag; the fold column of the
//! gutter; the commands of each mode.

use crate::code::code_intel::{code_intel_cancel, code_intel_request_with, CODE_INTEL_RUNNING};
use crate::editor::editor_modes::editor_mode_message;
use crate::code::code_symbol::code_lang_from_name;
use crate::code::fold_ranges::{fold_ranges_compute, fold_ranges_normalize, fold_ranges_starting, fold_style_for_name,
                               FoldRange};
use crate::code::lsp_fold::{lsp_fold_params, lsp_fold_parse};
use crate::core::app_types::{AppData, EditorTab};
use crate::editor::editor_defs::{EDITOR_MODE_EMACS, EDITOR_MODE_NOTEPAD, EDITOR_MODE_ORGMODE};
use crate::editor::editor_modes_private::{EditorModeState, EMACS_MINI_NONE, EMACS_PREFIX_NONE};
use crate::gettext::tr_static;
use crate::glib::{cstr, Gboolean, FALSE};
use crate::gtk_glue::{get_data_ptr, rust_data, set_data_ptr, set_rust_data};
use crate::widgets::diff_gutter::{diff_gutter_queue_draw_all, diff_gutter_set_fold_funcs, DIFF_GUTTER_FOLD_CLOSED,
                                  DIFF_GUTTER_FOLD_NONE, DIFF_GUTTER_FOLD_OPEN};
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::gio::ffi as gio;
use gtk4::glib;
use gtk4::glib::translate::{FromGlibPtrNone, ToGlibPtr};
use gtk4::prelude::*;
use gtk4::{TextBuffer, TextIter, TextMark, TextTag};
use std::cell::{Cell, RefCell};
use std::ffi::{c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;
use std::rc::{Rc, Weak};
use std::time::Duration;

const FOLD_KEY: &str = "editor-fold";
const PREFIX_KEY: &CStr = c"editor-fold-prefix";
const FOLD_DELAY_MS: u64 = 600;
const FOLD_FIRST_DELAY_MS: u64 = 200; // the tab's server is started by then
/// A server that has not answered by then (starting, indexing) is not waited for
const SERVER_WAIT_MS: u64 = 2500;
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
    mark: TextMark, // start of its shown line; right gravity
    lines: c_int,   // lines hidden after it
}

/// The folds of a buffer, its data (FOLD_KEY): no RefCell borrow is held
/// across a call into GTK (a mark moved or deleted runs handlers)
struct Folds {
    app: *mut AppData,
    buffer: glib::WeakRef<TextBuffer>,
    tag: TextTag,                       // invisible
    ranges: RefCell<Vec<FoldRange>>,    // the lines as they are (moved by edits)
    folded: RefCell<Vec<Folded>>,
    timer: RefCell<Option<glib::SourceId>>,      // read the ranges again
    wait_timer: RefCell<Option<glib::SourceId>>, // the server's answer awaited
    serial: Cell<c_uint>,               // of the last reading: older answers are dropped
    server_serial: Cell<c_uint>,        // the reading the server answered
    request: Cell<i64>,                 // the server's request, 0 when none
    cancel: RefCell<Option<gtk4::gio::Cancellable>>, // the built-in scan
    cursor_line: Cell<c_int>,           // where the cursor was before its last move
    adjusting: Cell<bool>,              // the cursor moved here
    orphaned: Cell<bool>,               // timers stopped: no tab showed the buffer
}

impl Drop for Folds {
    fn drop(&mut self) {
        for timer in [&self.timer, &self.wait_timer] {
            if let Some(t) = timer.take() {
                t.remove();
            }
        }
        if let Some(c) = self.cancel.take() {
            c.cancel();
        }
        // the marks go with the buffer
    }
}

type F = Rc<Folds>;

/// Stop a timer if it runs; whether it ran
fn stop(timer: &RefCell<Option<glib::SourceId>>) -> bool {
    let t = timer.take();
    let ran = t.is_some();
    if let Some(t) = t {
        t.remove();
    }
    ran
}

impl Folds {
    fn buffer(&self) -> Option<TextBuffer> {
        self.buffer.upgrade()
    }

    fn ranges(&self) -> Vec<FoldRange> {
        self.ranges.borrow().clone()
    }

    fn n_folded(&self) -> usize {
        self.folded.borrow().len()
    }

    fn folded_lines(&self, i: usize) -> c_int {
        self.folded.borrow()[i].lines
    }
}

/// A reading of the ranges: answers find their buffer again (if still there)
struct Job {
    buffer: glib::WeakRef<TextBuffer>,
    serial: c_uint,
    text: String, // built-in scan
    style: c_int,
    ranges: Option<Vec<FoldRange>>, // its result
}

fn job_new(f: &Folds) -> Job {
    Job { buffer: f.buffer.clone(), serial: f.serial.get(), text: String::new(), style: 0, ranges: None }
}

fn folds_of_buffer(buffer: &TextBuffer) -> Option<F> {
    rust_data::<_, Folds>(buffer, FOLD_KEY)
}

/// Whether folding is attached to this buffer (editor_fold_attach())
pub fn editor_fold_attached(buffer: &TextBuffer) -> bool {
    folds_of_buffer(buffer).is_some()
}

/// The folds of the job's buffer while the job is the last reading
fn job_folds(buffer: &glib::WeakRef<TextBuffer>, serial: c_uint) -> Option<F> {
    folds_of_buffer(&buffer.upgrade()?).filter(|f| f.serial.get() == serial)
}

unsafe fn folds_of(tab: *mut EditorTab) -> Option<F> {
    if tab.is_null() || (*tab).buffer.is_null() || (*tab).mode == EDITOR_MODE_ORGMODE {
        return None;
    }
    folds_of_buffer(&TextBuffer::from_glib_none((*tab).buffer))
}

/// A tab showing the buffer
fn tab_of(f: &Folds) -> *mut EditorTab {
    let Some(b) = f.buffer() else { return null_mut() };
    let b: *mut gtk::GtkTextBuffer = b.to_glib_none().0;
    // SAFETY: f.app is the application (its list of tabs); the timers of
    // its folds stop with the buffer's last view (editor_fold_release())
    unsafe {
        let mut l = (*f.app).editors;
        while !l.is_null() {
            let t = (*l).data as *mut EditorTab;
            if !t.is_null() && (*t).buffer == b {
                return t;
            }
            l = (*l).next;
        }
    }
    null_mut()
}

// --- Folded ranges ---

fn mark_line(b: &TextBuffer, mark: &TextMark) -> c_int {
    b.iter_at_mark(mark).line()
}

/// The hidden text of a fold: its lines after the shown one, with their breaks
fn region(b: &TextBuffer, line: c_int, lines: c_int) -> Option<(TextIter, TextIter)> {
    let n = b.line_count();
    if line + 1 >= n {
        return None;
    }
    let a = b.iter_at_line(line + 1)?;
    let e = if line + lines + 1 < n { b.iter_at_line(line + lines + 1)? } else { b.end_iter() };
    Some((a, e))
}

/// The start lines and lengths of the folds
fn folded_list(f: &Folds, b: &TextBuffer) -> Vec<(c_int, c_int)> {
    f.folded.borrow().iter().map(|fd| (mark_line(b, &fd.mark), fd.lines)).collect()
}

fn folded_index_at(f: &Folds, b: &TextBuffer, line: c_int) -> Option<usize> {
    folded_list(f, b).iter().position(|&(s, _)| s == line)
}

fn folded_remove(f: &Folds, b: &TextBuffer, i: usize) {
    let fd = f.folded.borrow_mut().remove(i);
    b.delete_mark(&fd.mark);
}

/// The outermost fold hiding line (its index and start line), or None
fn folded_hiding(f: &Folds, b: &TextBuffer, line: c_int) -> Option<(usize, c_int)> {
    let mut best = None;
    let mut best_lines = -1;
    for (i, (s, lines)) in folded_list(f, b).into_iter().enumerate() {
        if line > s && line <= s + lines && lines > best_lines {
            best = Some((i, s));
            best_lines = lines;
        }
    }
    best
}

fn place_cursor_line(f: &Folds, b: &TextBuffer, line: c_int, offset: c_int) {
    let Some(mut it) = b.iter_at_line(line) else { return };
    let mut end = it;
    if !end.ends_line() {
        end.forward_to_line_end();
    }
    it.set_line_offset(offset.min(end.line_offset()));
    f.adjusting.set(true);
    b.place_cursor(&it);
    f.adjusting.set(false);
    f.cursor_line.set(line);
}

fn cursor(b: &TextBuffer) -> (c_int, c_int) {
    let it = b.iter_at_mark(&b.get_insert());
    (it.line(), it.line_offset())
}

/// Hide the folded lines (and nothing else); a hidden cursor goes to the
/// shown line of its fold
fn refresh(f: &Folds, b: &TextBuffer) {
    let (a, e) = b.bounds();
    b.remove_tag(&f.tag, &a, &e);
    for (line, lines) in folded_list(f, b) {
        if let Some((a, e)) = region(b, line, lines) {
            b.apply_tag(&f.tag, &a, &e);
        }
    }
    let (line, offset) = cursor(b);
    if let Some((_, start)) = folded_hiding(f, b, line) {
        place_cursor_line(f, b, start, offset);
    }
    diff_gutter_queue_draw_all();
}

fn fold_range(f: &Folds, b: &TextBuffer, r: FoldRange) {
    if folded_index_at(f, b, r.start).is_some() {
        return;
    }
    let Some(it) = b.iter_at_line(r.start) else { return };
    let mark = b.create_mark(None, &it, false);
    f.folded.borrow_mut().push(Folded { mark, lines: r.end - r.start });
}

/// Remove the folds (from the last) whose hidden region satisfies hit;
/// whether any went
fn open_where(f: &Folds, b: &TextBuffer, hit: impl Fn(&TextIter, &TextIter) -> bool) -> bool {
    let mut opened = false;
    for i in (0..f.n_folded()).rev() {
        let (line, lines) = folded_list(f, b)[i];
        if region(b, line, lines).is_some_and(|(a, e)| hit(&a, &e)) {
            folded_remove(f, b, i);
            opened = true;
        }
    }
    opened
}

// --- Edits ---

/// An edit inside a fold opens it (and the line breaks it adds or removes
/// move the ranges until they are read again)
fn on_insert_text(f: &Folds, b: &TextBuffer, pos: &TextIter, text: &str) {
    if open_where(f, b, |a, e| pos >= a && pos < e) {
        refresh(f, b);
    }
    let added = text.bytes().filter(|&c| c == b'\n').count() as c_int;
    if added == 0 {
        return;
    }
    let line = pos.line();
    for r in f.ranges.borrow_mut().iter_mut() {
        if r.start > line {
            r.start += added;
        }
        if r.end >= line {
            r.end += added;
        }
    }
}

fn on_delete_range(f: &Folds, b: &TextBuffer, start: &TextIter, end: &TextIter) {
    // The hidden lines, or the break before them
    if open_where(f, b, |a, e| start < e && end >= a) {
        refresh(f, b);
    }
    let first = start.line();
    let removed = end.line() - first;
    if removed == 0 {
        return;
    }
    let mut ranges = f.ranges.borrow_mut();
    for r in ranges.iter_mut() {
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
    fold_ranges_normalize(&mut ranges, -1);
}

// --- The cursor ---

/// A line-by-line move steps over a fold; any other move into one opens it
fn on_mark_set(f: &Folds, b: &TextBuffer, where_: &TextIter, mark: &TextMark) {
    if *mark != b.get_insert() || f.adjusting.get() {
        return;
    }
    let line = where_.line();
    let from = f.cursor_line.replace(line);
    if f.n_folded() == 0 {
        return;
    }
    let Some((fd, start)) = folded_hiding(f, b, line) else { return };
    let end = start + f.folded_lines(fd);
    let offset = where_.line_offset();
    if from == start && line == start + 1 {
        place_cursor_line(f, b, if end + 1 < b.line_count() { end + 1 } else { start }, offset);
        return;
    }
    if from == end + 1 && line == end {
        place_cursor_line(f, b, start, offset);
        return;
    }
    while let Some((i, _)) = folded_hiding(f, b, line) {
        folded_remove(f, b, i);
    }
    refresh(f, b);
}

// --- Reading the ranges ---

fn apply_ranges(f: &Folds, new_ranges: Vec<FoldRange>) {
    let Some(b) = f.buffer() else { return };
    *f.ranges.borrow_mut() = new_ranges;
    // A fold stays while a range still starts on its line
    for i in (0..f.n_folded()).rev() {
        let line = folded_list(f, &b)[i].0;
        let ranges = f.ranges();
        let k = fold_ranges_starting(&ranges, line);
        if k < 0 {
            folded_remove(f, &b, i);
        } else {
            let r = ranges[k as usize];
            f.folded.borrow_mut()[i].lines = r.end - r.start;
        }
    }
    refresh(f, &b);
}

/// The built-in scan of a job (a GTaskThreadFunc: the tests see it start
/// through test_hooks::g_task_run_in_thread())
///
/// SAFETY: task_data is the Job of start_scan(), used by this thread only
/// until the task returns
unsafe extern "C" fn scan_worker(task: *mut gio::GTask, _src: *mut glib::gobject_ffi::GObject, task_data: *mut c_void,
                                 cancel: *mut gio::GCancellable) {
    let j = &mut *(task_data as *mut Job);
    let go = gio::g_cancellable_is_cancelled(cancel) == 0;
    if go {
        j.ranges = Some(fold_ranges_compute(j.text.as_bytes(), j.style));
    }
    gio::g_task_return_boolean(task, (go && gio::g_cancellable_is_cancelled(cancel) == 0) as Gboolean);
}

/// SAFETY: the callback of start_scan()'s task, whose data is a Job
unsafe extern "C" fn on_scanned(_src: *mut glib::gobject_ffi::GObject, res: *mut gio::GAsyncResult, _data: *mut c_void) {
    let task = res as *mut gio::GTask;
    if gio::g_task_propagate_boolean(task, null_mut()) == 0 {
        return;
    }
    let j = &mut *(gio::g_task_get_task_data(task) as *mut Job);
    let Some(f) = job_folds(&j.buffer, j.serial) else { return };
    if f.server_serial.get() == j.serial {
        return;
    }
    if let Some(r) = j.ranges.take() {
        apply_ranges(&f, r);
    }
}

unsafe extern "C" fn job_free(p: *mut c_void) {
    drop(Box::from_raw(p as *mut Job));
}

unsafe fn start_scan(f: &Folds, tab: *mut EditorTab) {
    if let Some(c) = f.cancel.take() {
        c.cancel();
    }
    let Some(b) = f.buffer() else { return };
    if b.char_count() > FOLD_MAX_CHARS {
        apply_ranges(f, Vec::new());
        return;
    }
    let mut j = job_new(f);
    let (s, e) = b.bounds();
    j.text = b.text(&s, &e, true).to_string();
    j.style = fold_style_for_name(cstr((*tab).path));
    let cancel = gtk4::gio::Cancellable::new();
    let task = gio::g_task_new(null_mut(), cancel.to_glib_none().0, Some(on_scanned), null_mut());
    *f.cancel.borrow_mut() = Some(cancel);
    gio::g_task_set_task_data(task, Box::into_raw(Box::new(j)).cast(), Some(job_free));
    crate::test_hooks::g_task_run_in_thread(task.cast(), scan_worker as *mut c_void);
    glib::gobject_ffi::g_object_unref(task.cast());
}

fn on_server_late(f: &Folds) {
    f.wait_timer.take();
    let tab = tab_of(f);
    if !tab.is_null() {
        // SAFETY: a tab of the application
        unsafe { start_scan(f, tab) };
    }
}

fn on_server_ranges(job: Job, result: Option<&crate::formats::json_view::JsonValue>) {
    let Some(f) = job_folds(&job.buffer, job.serial) else { return };
    let Some(b) = f.buffer() else { return };
    f.request.set(0);
    let Some(r) = lsp_fold_parse(result, b.line_count()) else {
        // Failed: the built-in scan, unless it already runs
        if stop(&f.wait_timer) {
            on_server_late(&f);
        }
        return;
    };
    stop(&f.wait_timer);
    f.server_serial.set(f.serial.get());
    apply_ranges(&f, r);
}

fn on_timer(f: &F) {
    f.timer.take();
    let tab = tab_of(f);
    if tab.is_null() {
        return;
    }
    f.serial.set(f.serial.get() + 1);
    stop(&f.wait_timer);
    // SAFETY: tab is a tab of the application f.app
    unsafe {
        if f.request.get() > 0 {
            code_intel_cancel(f.app, tab, f.request.get());
            f.request.set(0);
        }
        let job = job_new(f);
        let request = code_intel_request_with(f.app, tab, CODE_INTEL_RUNNING, Some(c"foldingRangeProvider"),
                                              c"textDocument/foldingRange",
                                              |path, _utf8| Some(lsp_fold_params(path.to_bytes())),
                                              Box::new(move |_app, _tab, result, _utf8| on_server_ranges(job, result)));
        f.request.set(request);
        if request > 0 {
            let weak = Rc::downgrade(f);
            let id = glib::timeout_add_local_once(Duration::from_millis(SERVER_WAIT_MS), move || {
                if let Some(f) = weak.upgrade() {
                    on_server_late(&f);
                }
            });
            *f.wait_timer.borrow_mut() = Some(id);
            return;
        }
        start_scan(f, tab);
    }
}

fn schedule(f: &F, delay: u64) {
    stop(&f.timer);
    let weak: Weak<Folds> = Rc::downgrade(f);
    let id = glib::timeout_add_local_once(Duration::from_millis(delay), move || {
        if let Some(f) = weak.upgrade() {
            on_timer(&f);
        }
    });
    *f.timer.borrow_mut() = Some(id);
}

fn on_changed(f: &F) {
    f.serial.set(f.serial.get() + 1); // answers for the text before are dropped
    schedule(f, FOLD_DELAY_MS);
    diff_gutter_queue_draw_all();
}

// --- The gutter ---

/// SAFETY: data is the tab given to diff_gutter_set_fold_funcs(), alive
/// until editor_fold_release() takes the functions back
unsafe extern "C" fn gutter_state(_view: *mut gtk::GtkTextView, line: c_int, data: *mut c_void) -> c_uint {
    let Some(f) = folds_of(data.cast()) else { return DIFF_GUTTER_FOLD_NONE };
    let Some(b) = f.buffer() else { return DIFF_GUTTER_FOLD_NONE };
    if folded_index_at(&f, &b, line).is_some() {
        return DIFF_GUTTER_FOLD_CLOSED;
    }
    if fold_ranges_starting(&f.ranges.borrow(), line) >= 0 {
        DIFF_GUTTER_FOLD_OPEN
    } else {
        DIFF_GUTTER_FOLD_NONE
    }
}

/// SAFETY: as gutter_state(); view is the tab's text view
unsafe extern "C" fn gutter_click(view: *mut gtk::GtkTextView, line: c_int, data: *mut c_void) {
    let Some(f) = folds_of(data.cast()) else { return };
    let Some(b) = f.buffer() else { return };
    if let Some(i) = folded_index_at(&f, &b, line) {
        folded_remove(&f, &b, i);
    } else {
        let ranges = f.ranges();
        let k = fold_ranges_starting(&ranges, line);
        if k < 0 {
            return;
        }
        fold_range(&f, &b, ranges[k as usize]);
    }
    refresh(&f, &b);
    gtk4::Widget::from_glib_none(view.cast::<gtk::GtkWidget>()).grab_focus();
}

/// Fold tab's buffer (once per buffer: the views of a split file share it)
/// and show the fold column in its gutter
///
/// # Safety
/// `app` and `tab` are NULL or the application and one of its tabs.
pub unsafe fn editor_fold_attach(app: *mut AppData, tab: *mut EditorTab) {
    if app.is_null() || tab.is_null() || (*tab).buffer.is_null() || (*tab).view.is_null() {
        return;
    }
    diff_gutter_set_fold_funcs((*tab).view, Some(gutter_state), Some(gutter_click), tab.cast());
    let buffer = TextBuffer::from_glib_none((*tab).buffer);
    if let Some(known) = folds_of_buffer(&buffer) {
        if known.orphaned.get() {
            // Shown again after its last view went: read it again
            known.orphaned.set(false);
            schedule(&known, FOLD_FIRST_DELAY_MS);
        }
        return;
    }
    let tag = buffer.create_tag(None, &[("invisible", &true)]).expect("an anonymous tag");
    let f = Rc::new(Folds {
        app,
        buffer: buffer.downgrade(),
        tag,
        ranges: RefCell::new(Vec::new()),
        folded: RefCell::new(Vec::new()),
        timer: RefCell::new(None),
        wait_timer: RefCell::new(None),
        serial: Cell::new(0),
        server_serial: Cell::new(0),
        request: Cell::new(0),
        cancel: RefCell::new(None),
        cursor_line: Cell::new(cursor(&buffer).0),
        adjusting: Cell::new(false),
        orphaned: Cell::new(false),
    });
    set_rust_data(&buffer, FOLD_KEY, f.clone());
    // The handlers hold weak references: the buffer's data owns the folds
    let w = Rc::downgrade(&f);
    buffer.connect_insert_text(move |b, pos, text| {
        if let Some(f) = w.upgrade() {
            on_insert_text(&f, b, pos, text);
        }
    });
    let w = Rc::downgrade(&f);
    buffer.connect_delete_range(move |b, start, end| {
        if let Some(f) = w.upgrade() {
            on_delete_range(&f, b, start, end);
        }
    });
    let w = Rc::downgrade(&f);
    buffer.connect_mark_set(move |b, where_, mark| {
        if let Some(f) = w.upgrade() {
            on_mark_set(&f, b, where_, mark);
        }
    });
    let w = Rc::downgrade(&f);
    buffer.connect_changed(move |_| {
        if let Some(f) = w.upgrade() {
            on_changed(&f);
        }
    });
    schedule(&f, FOLD_FIRST_DELAY_MS);
}

/// The view of tab is closing: its gutter forgets it
///
/// # Safety
/// `tab` is NULL or an editor tab.
pub unsafe fn editor_fold_release(tab: *mut EditorTab) {
    if tab.is_null() || (*tab).view.is_null() {
        return;
    }
    diff_gutter_set_fold_funcs((*tab).view, None, None, null_mut());
    // The last view of the buffer: its timers would find no tab (and do
    // nothing), but they read f.app, which may be gone by then (the buffer
    // can outlive it, held by a pending idle of its view)
    if (*tab).buffer.is_null() {
        return;
    }
    let Some(f) = folds_of_buffer(&TextBuffer::from_glib_none((*tab).buffer)) else { return };
    if f.app.is_null() {
        return;
    }
    let mut l = (*f.app).editors;
    while !l.is_null() {
        let t = (*l).data as *mut EditorTab;
        if !t.is_null() && t != tab && (*t).buffer == (*tab).buffer {
            return; // another view (a split) keeps it
        }
        l = (*l).next;
    }
    for timer in [&f.timer, &f.wait_timer] {
        if stop(timer) {
            f.orphaned.set(true);
        }
    }
}

// --- Commands ---

/// The ranges holding line, innermost first
fn ranges_holding(f: &Folds, line: c_int) -> Vec<FoldRange> {
    let mut out = Vec::new();
    for r in f.ranges().into_iter() {
        if r.start > line {
            break;
        }
        if line <= r.end {
            out.insert(0, r);
        }
    }
    out
}

/// Open the folds starting in [first, last]
fn open_between(f: &Folds, b: &TextBuffer, first: c_int, last: c_int) -> bool {
    let mut any = false;
    for i in (0..f.n_folded()).rev() {
        let s = folded_list(f, b)[i].0;
        if s >= first && s <= last {
            folded_remove(f, b, i);
            any = true;
        }
    }
    any
}

fn close_one(f: &Folds, b: &TextBuffer, line: c_int) -> bool {
    for r in ranges_holding(f, line) {
        if folded_index_at(f, b, r.start).is_some() {
            continue;
        }
        fold_range(f, b, r);
        return true;
    }
    false
}

fn close_levels(f: &Folds, b: &TextBuffer, line: c_int) -> bool {
    let holding = ranges_holding(f, line);
    for &r in &holding {
        fold_range(f, b, r);
    }
    !holding.is_empty()
}

/// zO: the fold on the cursor line and every fold inside it
fn open_levels(f: &Folds, b: &TextBuffer, line: c_int) -> bool {
    let Some(i) = folded_index_at(f, b, line) else { return false };
    let lines = f.folded_lines(i);
    open_between(f, b, line, line + lines)
}

fn step(f: &Folds, b: &TextBuffer, line: c_int, forward: bool) -> bool {
    let mut target = -1;
    for r in f.ranges().iter() {
        if forward && r.start > line {
            if folded_hiding(f, b, r.start).is_some() {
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
    if !forward {
        if let Some((_, s)) = folded_hiding(f, b, target) {
            target = s;
        }
    }
    if target == line {
        return false;
    }
    place_cursor_line(f, b, target, 0);
    true
}

/// Run action at the cursor line of tab; FALSE when there was nothing to
/// do (no fold there)
///
/// # Safety
/// `tab` is NULL or an editor tab.
pub unsafe fn editor_fold_run(tab: *mut EditorTab, action: c_int) -> Gboolean {
    let Some(f) = folds_of(tab) else { return FALSE };
    let Some(b) = f.buffer() else { return FALSE };
    fold_run(&f, &b, action) as Gboolean
}

fn fold_run(f: &Folds, b: &TextBuffer, action: c_int) -> bool {
    let line = cursor(b).0;
    let open_here = || {
        let i = folded_index_at(f, b, line);
        if let Some(i) = i {
            folded_remove(f, b, i);
        }
        i.is_some()
    };
    let done = match action {
        EDITOR_FOLD_TOGGLE => open_here() || close_one(f, b, line),
        EDITOR_FOLD_CLOSE => close_one(f, b, line),
        EDITOR_FOLD_OPEN => open_here(),
        EDITOR_FOLD_TOGGLE_ALL_LEVELS => {
            if folded_index_at(f, b, line).is_some() {
                open_levels(f, b, line)
            } else {
                close_levels(f, b, line)
            }
        }
        EDITOR_FOLD_CLOSE_ALL_LEVELS => close_levels(f, b, line),
        EDITOR_FOLD_OPEN_ALL_LEVELS => open_levels(f, b, line),
        EDITOR_FOLD_CLOSE_EVERYTHING => {
            let ranges = f.ranges();
            for &r in &ranges {
                fold_range(f, b, r);
            }
            !ranges.is_empty()
        }
        EDITOR_FOLD_OPEN_EVERYTHING => {
            let done = f.n_folded() > 0 || !f.ranges.borrow().is_empty();
            open_between(f, b, 0, c_int::MAX);
            done
        }
        EDITOR_FOLD_NEXT => return step(f, b, line, true),
        EDITOR_FOLD_PREVIOUS => return step(f, b, line, false),
        _ => false,
    };
    refresh(f, b);
    done
}

// --- Notepad and Emacs keys ---

const PREFIX_NONE: isize = 0;
const PREFIX_C_C: isize = 1;
const PREFIX_C_C_AT: isize = 2;

/// The prefix typed in tab's view (its data PREFIX_KEY, read by the tests)
unsafe fn prefix_of(tab: *mut EditorTab) -> isize {
    get_data_ptr(&gtk4::Widget::from_glib_none((*tab).view), PREFIX_KEY) as isize
}

unsafe fn set_prefix(tab: *mut EditorTab, p: isize) {
    set_data_ptr(&gtk4::Widget::from_glib_none((*tab).view), PREFIX_KEY, p as *mut c_void);
}

unsafe fn run_key(tab: *mut EditorTab, action: c_int) {
    if editor_fold_run(tab, action) == 0 {
        editor_mode_message(tab, tr_static("No fold here"));
    }
}

fn is_letter(keyval: c_uint, lower: c_uint) -> bool {
    // SAFETY: a pure function of GDK
    unsafe { gdk::gdk_keyval_to_lower(keyval) == lower }
}

/// LaTeX tabs have their own C-c prefix, which hands C-c @ over
unsafe fn latex_owns_c_c(tab: *mut EditorTab) -> bool {
    let Some(p) = cstr((*tab).path) else { return false };
    if code_lang_from_name(p) != CODE_LANG_LATEX {
        return false;
    }
    match p.iter().rposition(|&c| c == b'.') {
        None => true,
        Some(i) => !p[i..].eq_ignore_ascii_case(b".bib"),
    }
}

/// C-c @ given (by LaTeX's C-c prefix): the next key is a hideshow command
///
/// # Safety
/// `tab` is NULL or an editor tab.
pub unsafe fn editor_fold_emacs_prefix(tab: *mut EditorTab) {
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
pub unsafe fn editor_fold_claims_key(tab: *mut EditorTab, keyval: c_uint, state: c_uint) -> Gboolean {
    if tab.is_null() || (*tab).mode_state.is_null() || folds_of(tab).is_none() {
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
pub unsafe fn editor_fold_handle_key(tab: *mut EditorTab, keyval: c_uint, state: c_uint) -> Gboolean {
    if tab.is_null() || (*tab).mode_state.is_null() || folds_of(tab).is_none() {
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
