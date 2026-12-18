//! editor_fold: the ranges of the built-in scan read after attaching and
//! again after an edit, each command of editor_fold_run() (toggle, close,
//! open, all levels, everything, next and previous; FALSE where there is
//! nothing), the hidden lines, the cursor (stepping over a fold line by
//! line, a jump into one opening it, a hidden cursor moved to its fold's
//! line), edits in a fold opening it and line breaks moving the ranges, a
//! click in the gutter's fold column, the language server (ranges taken, a
//! failed answer, one without folding ranges, a late answer, the request
//! cancelled by the next reading), the Notepad keys (Ctrl+Shift+[ ],
//! Ctrl+K chords) and the Emacs ones (C-c @ sequences, C-g, LaTeX keeping
//! C-c, a .bib file not, editor_fold_emacs_prefix()), keys claimed, Ctrl+Q
//! never, Org-mode and NULL tabs left alone, two views sharing the folds;
//! the ranges moved by edits at their edges, a closed fold drawn, the
//! reading's tab and delay, a server answer as the built-in scan starts or
//! just before the wait ends. The language server is a fake one
//! (support::fake_lsp) asked by the real code_intel; g_task_run_in_thread
//! goes through its hook (to see the scan start); the messages are the
//! texts the real editor_mode_message() puts in the mode's message label
//! (the gtk_label_set_text hook logs them).

use crate::support::app::gstr;
use crate::support::display::{no_display, window};
use crate::support::{borrowed, cstr, fake_lsp, iterate, setenv, tmp_dir, Suite};
use gtk4::ffi as g;
use gtk4::ffi::{GtkTextBuffer, GtkWidget};
use gtk4::gdk::ffi as gdk;
use lookin::code::code_intel::code_intel_shutdown;
use lookin::core::app_types::{AppData, EditorTab};
use lookin::editor::editor_defs::{EDITOR_MODE_EMACS, EDITOR_MODE_NOTEPAD, EDITOR_MODE_ORGMODE, EDITOR_MODE_VIM};
use lookin::editor::editor_fold::*;
use lookin::editor::editor_modes_private::{EditorModeState, EMACS_MINI_NONE, EMACS_PREFIX_NONE};
use lookin::test_hooks;
use lookin::widgets::diff_gutter::{diff_gutter_attach, DIFF_GUTTER_WIDTH};
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::path::PathBuf;
use std::ptr::null_mut;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "editor_fold",
    display: true,
    cases: &[
        ("commands", commands),
        ("cursor", cursor),
        ("edits", edits),
        ("gutter", gutter),
        ("server", server),
        ("notepad_keys", notepad_keys),
        ("emacs_keys", emacs_keys),
        ("split", split),
        ("last_view", last_view),
        ("ranges_moved", ranges_moved),
        ("folds_more", folds_more),
        ("reading_more", reading_more),
        ("server_late", server_late),
    ],
    init: Some(init),
    fini: Some(fini),
    ..Suite::BASE
};

thread_local! {
    static EVENTS: RefCell<String> = const { RefCell::new(String::new()) };
    static PROJECT: RefCell<PathBuf> = RefCell::new(PathBuf::new());
    static PENDING_AT: Cell<Option<Instant>> = const { Cell::new(None) }; // when the server got the last request
    static SCAN_STARTED: Cell<bool> = const { Cell::new(false) }; // g_task_run_in_thread() called
    static SCANS_STARTED: Cell<i32> = const { Cell::new(0) }; // threads started (the built-in scans)
    static SCANS_DONE: Cell<i32> = const { Cell::new(0) }; // their results handed over
    static MSG_LABEL: Cell<*mut GtkWidget> = const { Cell::new(null_mut()) };
}

fn init() {
    setenv("LANGUAGE", "C");
    fake_lsp::init(Some("clangd"), None);
    PROJECT.with(|p| *p.borrow_mut() = tmp_dir("fold-test-XXXXXX"));
    test_hooks::TASK_RUN_IN_THREAD.set(Some(run_in_thread));
    test_hooks::LABEL_SET_TEXT.set(Some(label_set_text));
}

fn fini() {
    fake_lsp::cleanup();
    let _ = std::fs::remove_dir(PROJECT.with(|p| p.borrow().clone()));
}

fn events_push(s: &str) {
    EVENTS.with(|e| e.borrow_mut().push_str(s));
}

fn events_clear() {
    EVENTS.with(|e| e.borrow_mut().clear());
}

unsafe extern "C" fn on_scan_done(_task: *mut c_void, _pspec: *mut c_void, _data: *mut c_void) {
    SCANS_DONE.set(SCANS_DONE.get() + 1);
}

unsafe fn run_in_thread(task: *mut c_void, func: *mut c_void) {
    SCAN_STARTED.set(true);
    SCANS_STARTED.set(SCANS_STARTED.get() + 1);
    // "completed" is notified once the callback has run
    let handler: unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) = on_scan_done;
    // SAFETY: a task; the handler takes (GObject*, GParamSpec*, gpointer);
    // func is the GTaskThreadFunc of the call
    unsafe {
        glib::gobject_ffi::g_signal_connect_data(
            task.cast(), c"notify::completed".as_ptr(),
            Some(std::mem::transmute::<unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void), unsafe extern "C" fn()>(handler)),
            null_mut(), None, 0);
        gtk4::gio::ffi::g_task_run_in_thread(task.cast(), std::mem::transmute::<*mut c_void, gtk4::gio::ffi::GTaskThreadFunc>(func));
    }
}

const FOLDING: &str = "textDocument/foldingRange";

/// The readings started: the built-in scans and the requests of the server
fn readings() -> i32 {
    SCANS_STARTED.get() + fake_lsp::count(FOLDING) as i32
}

/// The message label of the tabs' modes (Notepad's status, Emacs' echo,
/// Vim's command line): each text put there logged
unsafe fn label_set_text(label: *mut c_void, text: *const c_char) {
    // SAFETY: as gtk_label_set_text()
    unsafe {
        g::gtk_label_set_text(label.cast(), text);
        let m = MSG_LABEL.get();
        if !m.is_null() && label as *mut GtkWidget == m {
            events_push(&format!("[{}]", borrowed(text).unwrap_or("(null)")));
        }
    }
}

/// The server answers its last request (JSON), read by the client
fn answer(json: &str) {
    let n = fake_lsp::count(FOLDING);
    assert!(n > 0);
    let (id, _) = fake_lsp::find(FOLDING, n - 1).expect("a request");
    fake_lsp::reply(id, Some(json));
    fake_lsp::barrier();
}

/// The server's last request seen: when it came
fn wait_request(nth: u32) {
    fake_lsp::wait(FOLDING, nth);
    PENDING_AT.set(Some(Instant::now()));
}

// ---------------------------------------------------------------------------

const CODE: &str = concat!(
    "int f(void) {\n", // 0
    "    if (x) {\n",  // 1
    "        a();\n",  // 2
    "    }\n",         // 3
    "    return 0;\n", // 4
    "}\n",             // 5
    "\n",              // 6
    "int g(void) {\n", // 7
    "    b();\n",      // 8
    "}\n",             // 9
);

#[repr(C)]
struct World {
    app: *mut AppData,
    buffer: *mut GtkTextBuffer,
    tab: EditorTab,
    st: EditorModeState,
    win: *mut GtkWidget,
}

fn wait_ms(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        iterate(false);
    }
}

/// Under load the timers fire late: what a test waits for is polled, up to
/// WAIT_CAP. Fixed waits remain only where nothing must happen.
const WAIT_CAP: Duration = Duration::from_secs(5);

fn wait_until(cond: fn(i32) -> bool, from: i32) {
    let end = Instant::now() + WAIT_CAP;
    while !cond(from) && Instant::now() < end {
        if !iterate(false) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    let mut i = 0;
    while i < 20 && iterate(false) {
        i += 1;
    }
}

fn read_since(from: i32) -> bool {
    readings() > from && SCANS_DONE.get() == SCANS_STARTED.get()
}

fn scanned_since(from: i32) -> bool {
    SCANS_STARTED.get() > from && SCANS_DONE.get() == SCANS_STARTED.get()
}

/// The next reading made: asked to the server, or scanned with its result
fn wait_reading() {
    let from = readings();
    wait_until(read_since, from);
    assert!(readings() > from);
}

/// The next built-in scan run, its result taken
fn wait_scan() {
    wait_until(scanned_since, SCANS_STARTED.get());
}

/// The scans running done
fn wait_scans() {
    wait_until(scanned_since, SCANS_STARTED.get() - 1);
}

/// t and st zeroed, then the view of the world's buffer on path
unsafe fn view_init(w: *mut World, t: *mut EditorTab, st: *mut EditorModeState, path: &str, mode: c_int) {
    // SAFETY: the caller's tab and state (valid zeroed), the world
    unsafe {
        std::ptr::write_bytes(t, 0, 1);
        std::ptr::write_bytes(st, 0, 1);
        (*t).app = (*w).app;
        (*t).path = match path.strip_prefix("/p/") {
            Some(rest) => gstr(&PROJECT.with(|p| p.borrow().join(rest)).to_string_lossy()),
            None => gstr(path),
        };
        (*t).name = glib::ffi::g_path_get_basename(cstr(path).as_ptr());
        (*t).buffer = (*w).buffer;
        (*t).mode = mode;
        (*t).mode_state = st.cast();
        (*st).tab = t;
        if MSG_LABEL.get().is_null() {
            MSG_LABEL.set(glib::gobject_ffi::g_object_ref_sink(g::gtk_label_new(null_mut()).cast()).cast());
        }
        let m = MSG_LABEL.get();
        (*st).np_status_label = m;
        (*st).emacs_mb_echo = m;
        (*st).vim_cl_echo = m;
        (*t).view = g::gtk_text_view_new_with_buffer((*w).buffer);
        diff_gutter_attach((*t).view, 1);
        (*(*w).app).editors = glib::ffi::g_list_append((*(*w).app).editors.cast(), t.cast()).cast();
    }
}

const CAPS_FOLDING: &str = "{\"positionEncoding\":\"utf-8\",\"foldingRangeProvider\":true}";

/// The tab on path ("/p/": the project), its folds attached and read; the
/// fake server serves C, ready, when server (with caps), else none
fn world_server(text: &str, path: &str, mode: c_int, caps: Option<&str>) -> *mut World {
    fake_lsp::reset();
    fake_lsp::serve(if caps.is_some() { Some("c") } else { None });
    if let Some(c) = caps {
        fake_lsp::caps(c);
    }
    // SAFETY: a zeroed World (valid zeroed), GTK started
    unsafe {
        let w = Box::into_raw(Box::new(std::mem::zeroed::<World>()));
        (*w).app = glib::ffi::g_malloc0(std::mem::size_of::<AppData>()) as *mut AppData;
        (*w).buffer = g::gtk_text_buffer_new(null_mut());
        let c = cstr(text);
        g::gtk_text_buffer_set_text((*w).buffer, c.as_ptr(), -1);
        let mut start = std::mem::zeroed::<g::GtkTextIter>();
        g::gtk_text_buffer_get_start_iter((*w).buffer, &mut start);
        g::gtk_text_buffer_place_cursor((*w).buffer, &start);
        view_init(w, &mut (*w).tab, &mut (*w).st, path, mode);
        let sw = g::gtk_scrolled_window_new();
        g::gtk_scrolled_window_set_child(sw.cast(), (*w).tab.view);
        g::gtk_widget_set_size_request(sw, 360, 400);
        (*w).win = window(sw);
        if caps.is_some() {
            fake_lsp::ready((*w).app, &mut (*w).tab);
        }
        events_clear();
        editor_fold_attach((*w).app, &mut (*w).tab);
        wait_reading(); // the first reading, the scan or the server's
        w
    }
}

fn world_new(text: &str, path: &str, mode: c_int) -> *mut World {
    world_server(text, path, mode, None)
}

fn world_free(w: *mut World) {
    // SAFETY: a world of world_server(), freed once
    unsafe {
        code_intel_shutdown((*w).app);
        editor_fold_release(&mut (*w).tab);
        g::gtk_window_destroy((*w).win.cast());
        glib::ffi::g_list_free((*(*w).app).editors.cast());
        glib::ffi::g_free((*w).tab.path.cast());
        glib::ffi::g_free((*w).tab.name.cast());
        glib::gobject_ffi::g_object_unref((*w).buffer.cast());
        glib::ffi::g_free((*w).app.cast());
        drop(Box::from_raw(w));
    }
    wait_ms(20);
}

/// The hidden lines, as "a-b" spans of line numbers
fn hidden(b: *mut GtkTextBuffer) -> String {
    let mut s = String::new();
    // SAFETY: a buffer, its tags
    unsafe {
        let n = g::gtk_text_buffer_get_line_count(b);
        let mut from = -1;
        for line in 0..=n {
            let mut inv = false;
            if line < n {
                let mut it = std::mem::zeroed::<g::GtkTextIter>();
                g::gtk_text_buffer_get_iter_at_line(b, &mut it, line);
                let tags = g::gtk_text_iter_get_tags(&it);
                let mut l = tags;
                while !l.is_null() {
                    let mut v: c_int = 0;
                    glib::gobject_ffi::g_object_get((*l).data.cast(), c"invisible".as_ptr(), &mut v as *mut c_int,
                                                    std::ptr::null::<c_char>());
                    inv = inv || v != 0;
                    l = (*l).next;
                }
                glib::ffi::g_slist_free(tags);
            }
            if inv && from < 0 {
                from = line;
            }
            if !inv && from >= 0 {
                s.push_str(&format!("{}{}-{}", if s.is_empty() { "" } else { " " }, from, line - 1));
                from = -1;
            }
        }
    }
    s
}

fn assert_hidden(w: *mut World, expected: &str) {
    // SAFETY: a world
    assert_eq!(hidden(unsafe { (*w).buffer }), expected);
}

fn insert_iter(w: *mut World) -> g::GtkTextIter {
    // SAFETY: a world's buffer
    unsafe {
        let mut it = std::mem::zeroed::<g::GtkTextIter>();
        g::gtk_text_buffer_get_iter_at_mark((*w).buffer, &mut it, g::gtk_text_buffer_get_insert((*w).buffer));
        it
    }
}

fn cursor_line(w: *mut World) -> i32 {
    let it = insert_iter(w);
    // SAFETY: an iterator
    unsafe { g::gtk_text_iter_get_line(&it) }
}

fn cursor_offset(w: *mut World) -> i32 {
    let it = insert_iter(w);
    // SAFETY: an iterator
    unsafe { g::gtk_text_iter_get_line_offset(&it) }
}

fn put(w: *mut World, line: i32, offset: i32) {
    // SAFETY: a world's buffer
    unsafe {
        let mut it = std::mem::zeroed::<g::GtkTextIter>();
        g::gtk_text_buffer_get_iter_at_line_offset((*w).buffer, &mut it, line, offset);
        g::gtk_text_buffer_place_cursor((*w).buffer, &it);
    }
}

fn run(w: *mut World, a: c_int) -> bool {
    // SAFETY: a world's tab
    unsafe { editor_fold_run(&mut (*w).tab, a) != 0 }
}

fn run_at(w: *mut World, line: i32, a: c_int) -> bool {
    put(w, line, 0);
    run(w, a)
}

fn assert_events(expected: &str) {
    EVENTS.with(|e| {
        assert_eq!(*e.borrow(), expected);
        e.borrow_mut().clear();
    });
}

fn tabp(w: *mut World) -> *mut EditorTab {
    // SAFETY: a world
    unsafe { &mut (*w).tab }
}

// ---------------------------------------------------------------------------

fn commands() {
    if no_display() {
        return;
    }
    let w = world_new(CODE, "/p/main.c", EDITOR_MODE_NOTEPAD);
    // No server: the built-in scan after the first delay
    assert_events("");
    assert_hidden(w, "");
    // Toggle: closed then opened
    assert!(run_at(w, 0, EDITOR_FOLD_TOGGLE));
    assert_hidden(w, "1-4");
    assert!(run_at(w, 0, EDITOR_FOLD_TOGGLE));
    assert_hidden(w, "");
    // Close inside: the innermost range open, then the next one out; the
    // cursor hidden goes to its fold's line (offset kept where it can)
    put(w, 2, 6);
    assert!(run(w, EDITOR_FOLD_CLOSE));
    assert_hidden(w, "2-2");
    assert_eq!(cursor_line(w), 1);
    assert_eq!(cursor_offset(w), 6);
    assert!(run(w, EDITOR_FOLD_CLOSE));
    assert_hidden(w, "1-4");
    assert_eq!(cursor_line(w), 0);
    assert!(!run(w, EDITOR_FOLD_CLOSE)); // all closed
    // Open: the outer one; the inner stays closed
    assert!(run(w, EDITOR_FOLD_OPEN));
    assert_hidden(w, "2-2");
    assert!(!run_at(w, 0, EDITOR_FOLD_OPEN)); // not folded
    assert!(run_at(w, 1, EDITOR_FOLD_OPEN));
    assert_hidden(w, "");
    // A line outside any range
    assert!(!run_at(w, 6, EDITOR_FOLD_CLOSE));
    assert!(!run_at(w, 6, EDITOR_FOLD_TOGGLE));
    assert!(!run_at(w, 6, EDITOR_FOLD_CLOSE_ALL_LEVELS));
    assert!(!run_at(w, 6, EDITOR_FOLD_TOGGLE_ALL_LEVELS));
    // All levels: every range holding the line, opened together
    assert!(run_at(w, 2, EDITOR_FOLD_CLOSE_ALL_LEVELS));
    assert_hidden(w, "1-4");
    assert_eq!(cursor_line(w), 0);
    assert!(run(w, EDITOR_FOLD_OPEN_ALL_LEVELS));
    assert_hidden(w, "");
    assert!(!run(w, EDITOR_FOLD_OPEN_ALL_LEVELS));
    assert!(run_at(w, 2, EDITOR_FOLD_TOGGLE_ALL_LEVELS));
    assert_hidden(w, "1-4");
    assert!(run(w, EDITOR_FOLD_TOGGLE_ALL_LEVELS));
    assert_hidden(w, "");
    // Toggle on a line inside a range closes it
    assert!(run_at(w, 4, EDITOR_FOLD_TOGGLE));
    assert_hidden(w, "1-4");
    // Everything
    assert!(run(w, EDITOR_FOLD_CLOSE_EVERYTHING));
    assert_hidden(w, "1-4 8-8");
    assert!(run(w, EDITOR_FOLD_OPEN_EVERYTHING));
    assert_hidden(w, "");
    assert!(run(w, EDITOR_FOLD_OPEN_EVERYTHING)); // ranges there
    // Next and previous: range starts and ends, over closed folds
    put(w, 0, 3);
    assert!(run(w, EDITOR_FOLD_NEXT));
    assert_eq!(cursor_line(w), 1);
    assert_eq!(cursor_offset(w), 0);
    assert!(run(w, EDITOR_FOLD_NEXT));
    assert_eq!(cursor_line(w), 7);
    assert!(!run(w, EDITOR_FOLD_NEXT));
    assert!(run(w, EDITOR_FOLD_PREVIOUS));
    assert_eq!(cursor_line(w), 4);
    assert!(run(w, EDITOR_FOLD_PREVIOUS));
    assert_eq!(cursor_line(w), 2);
    assert!(!run(w, EDITOR_FOLD_PREVIOUS));
    run_at(w, 1, EDITOR_FOLD_CLOSE);
    put(w, 0, 0);
    assert!(run(w, EDITOR_FOLD_NEXT));
    assert_eq!(cursor_line(w), 1);
    run_at(w, 0, EDITOR_FOLD_CLOSE);
    put(w, 0, 0);
    assert!(run(w, EDITOR_FOLD_NEXT)); // the inner one is hidden
    assert_eq!(cursor_line(w), 7);
    assert!(run(w, EDITOR_FOLD_PREVIOUS)); // an end hidden: its fold's line
    assert_eq!(cursor_line(w), 0);
    // NULL tab, Org-mode tab: nothing
    // SAFETY: NULL, the world's tab
    unsafe {
        assert_eq!(editor_fold_run(null_mut(), EDITOR_FOLD_TOGGLE), 0);
        (*w).tab.mode = EDITOR_MODE_ORGMODE;
        assert!(!run(w, EDITOR_FOLD_OPEN_EVERYTHING));
        (*w).tab.mode = EDITOR_MODE_NOTEPAD;
    }
    assert_events("");
    world_free(w);

    // No range at all
    let w = world_new("plain\ntext\n", "/p/notes.txt", EDITOR_MODE_NOTEPAD);
    assert!(!run(w, EDITOR_FOLD_CLOSE_EVERYTHING));
    assert!(!run(w, EDITOR_FOLD_OPEN_EVERYTHING));
    assert!(!run(w, EDITOR_FOLD_NEXT));
    assert!(!run(w, EDITOR_FOLD_PREVIOUS));
    world_free(w);
}

fn cursor() {
    if no_display() {
        return;
    }
    let w = world_new(CODE, "/p/main.c", EDITOR_MODE_NOTEPAD);
    run_at(w, 0, EDITOR_FOLD_CLOSE);
    assert_hidden(w, "1-4");
    // Down from the fold's line: over it; up from below it: back to it
    put(w, 0, 3);
    put(w, 1, 3);
    assert_eq!(cursor_line(w), 5);
    assert_eq!(cursor_offset(w), 1); // the line's end
    put(w, 6, 0);
    put(w, 5, 1);
    put(w, 4, 1);
    assert_eq!(cursor_line(w), 0);
    assert_eq!(cursor_offset(w), 1);
    assert_hidden(w, "1-4");
    // A jump into it opens it
    put(w, 8, 0);
    put(w, 3, 2);
    assert_eq!(cursor_line(w), 3);
    assert_hidden(w, "");
    // Nested folds: a jump opens every fold around
    run_at(w, 2, EDITOR_FOLD_CLOSE_ALL_LEVELS);
    put(w, 8, 0);
    put(w, 2, 0);
    assert_hidden(w, "");
    world_free(w);
    // A fold to the end: down from its line stays there
    let w = world_new("def g():\n    return 1\n    pass", "/p/tool.py", EDITOR_MODE_NOTEPAD);
    run_at(w, 0, EDITOR_FOLD_CLOSE);
    assert_hidden(w, "1-2");
    put(w, 0, 2);
    put(w, 1, 2);
    assert_eq!(cursor_line(w), 0);
    assert_eq!(cursor_offset(w), 2);
    assert_hidden(w, "1-2");
    world_free(w);
}

fn iter_at(w: *mut World, line: i32, offset: i32) -> g::GtkTextIter {
    // SAFETY: a world's buffer
    unsafe {
        let mut it = std::mem::zeroed::<g::GtkTextIter>();
        g::gtk_text_buffer_get_iter_at_line_offset((*w).buffer, &mut it, line, offset);
        it
    }
}

fn insert(w: *mut World, it: &mut g::GtkTextIter, text: &str) {
    let c = cstr(text);
    // SAFETY: a world's buffer and one of its iterators
    unsafe { g::gtk_text_buffer_insert((*w).buffer, it, c.as_ptr(), -1) };
}

fn delete(w: *mut World, a: &mut g::GtkTextIter, b: &mut g::GtkTextIter) {
    // SAFETY: a world's buffer and two of its iterators
    unsafe { g::gtk_text_buffer_delete((*w).buffer, a, b) };
}

fn set_text(w: *mut World, text: &str) {
    let c = cstr(text);
    // SAFETY: a world's buffer
    unsafe { g::gtk_text_buffer_set_text((*w).buffer, c.as_ptr(), -1) };
}

fn insert_at_cursor(w: *mut World, text: &str) {
    let c = cstr(text);
    // SAFETY: a world's buffer
    unsafe { g::gtk_text_buffer_insert_at_cursor((*w).buffer, c.as_ptr(), -1) };
}

fn edits() {
    if no_display() {
        return;
    }
    let w = world_new(CODE, "/p/main.c", EDITOR_MODE_NOTEPAD);
    // Text typed in the hidden lines opens the fold
    run_at(w, 0, EDITOR_FOLD_CLOSE);
    let mut it = iter_at(w, 4, 2);
    insert(w, &mut it, "z");
    assert_hidden(w, "");
    // On its shown line: it stays
    run_at(w, 0, EDITOR_FOLD_CLOSE);
    let mut it = iter_at(w, 0, 3);
    insert(w, &mut it, "y");
    assert_hidden(w, "1-4");
    // Deleting its line break opens it
    let mut b = iter_at(w, 1, 0);
    let mut a = b;
    // SAFETY: an iterator
    unsafe { g::gtk_text_iter_backward_char(&mut a) };
    delete(w, &mut a, &mut b);
    assert_hidden(w, "");
    insert(w, &mut a, "\n");
    wait_reading(); // read again
    // Line breaks above move the ranges before they are read again (not
    // one typed at the start of a range's own line)
    let mut it = iter_at(w, 6, 0);
    insert(w, &mut it, "\n\n");
    assert!(!run_at(w, 7, EDITOR_FOLD_CLOSE));
    assert!(run_at(w, 9, EDITOR_FOLD_CLOSE));
    assert_hidden(w, "10-10");
    run_at(w, 9, EDITOR_FOLD_OPEN);
    // Lines removed above too
    let mut a = iter_at(w, 6, 0);
    let mut b = iter_at(w, 8, 0);
    delete(w, &mut a, &mut b);
    assert!(run_at(w, 7, EDITOR_FOLD_CLOSE));
    assert_hidden(w, "8-8");
    run_at(w, 7, EDITOR_FOLD_OPEN);
    // A range whose line went is gone
    let mut a = iter_at(w, 6, 0);
    let mut b = iter_at(w, 8, 0);
    delete(w, &mut a, &mut b); // the blank line and "int g"
    assert!(!run_at(w, 6, EDITOR_FOLD_CLOSE));
    assert!(run_at(w, 0, EDITOR_FOLD_CLOSE));
    assert_hidden(w, "1-4");
    // Read again after the pause: the new text's ranges, a fold kept while
    // its range still starts there
    set_text(w, CODE);
    wait_reading();
    run_at(w, 0, EDITOR_FOLD_CLOSE);
    run_at(w, 7, EDITOR_FOLD_CLOSE);
    let mut it = iter_at(w, 7, 0);
    insert(w, &mut it, "x;\n"); // g moves down a line
    let mut it = iter_at(w, 9, 0);
    insert(w, &mut it, "    c();\n"); // in g: opens it
    wait_reading();
    assert_hidden(w, "1-4");
    assert!(run_at(w, 8, EDITOR_FOLD_CLOSE));
    assert_hidden(w, "1-4 9-10");
    world_free(w);
}

fn gutter_of(t: *mut EditorTab) -> *mut GtkWidget {
    // SAFETY: a tab's view and its gutter
    unsafe {
        let child = g::gtk_text_view_get_gutter((*t).view.cast(), g::GTK_TEXT_WINDOW_LEFT);
        let mut c = if child.is_null() { null_mut() } else { g::gtk_widget_get_first_child(child) };
        while !c.is_null() {
            if glib::gobject_ffi::g_type_check_instance_is_a(c.cast(), g::gtk_drawing_area_get_type()) != 0 {
                return c;
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    null_mut()
}

/// A press in the fold column at line
fn click_fold(w: *mut World, line: i32) {
    let gw = gutter_of(tabp(w));
    assert!(!gw.is_null());
    // SAFETY: the gutter, its controllers; "pressed" takes (gint, gdouble,
    // gdouble)
    unsafe {
        let mut click: *mut c_void = null_mut();
        let ctl = g::gtk_widget_observe_controllers(gw);
        let mut i = 0;
        while i < gtk4::gio::ffi::g_list_model_get_n_items(ctl) && click.is_null() {
            let c = gtk4::gio::ffi::g_list_model_get_item(ctl, i);
            if glib::gobject_ffi::g_type_check_instance_is_a(c.cast(), g::gtk_gesture_click_get_type()) != 0 {
                click = c.cast();
            }
            glib::gobject_ffi::g_object_unref(c.cast());
            i += 1;
        }
        glib::gobject_ffi::g_object_unref(ctl.cast());
        assert!(!click.is_null());
        let mut it = std::mem::zeroed::<g::GtkTextIter>();
        g::gtk_text_buffer_get_iter_at_line((*w).buffer, &mut it, line);
        let (mut y, mut h, mut wy) = (0, 0, 0);
        g::gtk_text_view_get_line_yrange((*w).tab.view.cast(), &it, &mut y, &mut h);
        g::gtk_text_view_buffer_to_window_coords((*w).tab.view.cast(), g::GTK_TEXT_WINDOW_LEFT, 0, y + h / 2,
                                                 null_mut(), &mut wy);
        glib::gobject_ffi::g_signal_emit_by_name(click.cast(), c"pressed".as_ptr(), 1 as c_int,
                                                 (g::gtk_widget_get_width(gw) - DIFF_GUTTER_WIDTH - 2) as f64,
                                                 wy as f64);
    }
}

fn gutter() {
    if no_display() {
        return;
    }
    let w = world_new(CODE, "/p/main.c", EDITOR_MODE_NOTEPAD);
    put(w, 9, 0);
    click_fold(w, 0); // a range start: folded
    assert_hidden(w, "1-4");
    assert_eq!(cursor_line(w), 9);
    click_fold(w, 0); // folded: opened
    assert_hidden(w, "");
    click_fold(w, 1);
    assert_hidden(w, "2-2");
    click_fold(w, 1);
    // No range there: the cursor goes to the line
    click_fold(w, 4);
    assert_hidden(w, "");
    assert_eq!(cursor_line(w), 4);
    // Released: no fold column any more
    // SAFETY: the world's tab, NULL
    unsafe { editor_fold_release(tabp(w)) };
    put(w, 9, 0);
    click_fold(w, 0);
    assert_hidden(w, "");
    assert_eq!(cursor_line(w), 0);
    // SAFETY: the world's app and tab, NULL
    unsafe {
        editor_fold_release(null_mut());
        // Attached again: the folds kept
        editor_fold_attach((*w).app, tabp(w));
    }
    click_fold(w, 7);
    assert_hidden(w, "8-8");
    world_free(w);
}

fn server() {
    if no_display() {
        return;
    }
    let s0 = SCANS_STARTED.get();
    let w = world_server(CODE, "/p/main.c", EDITOR_MODE_NOTEPAD, Some(CAPS_FOLDING));
    let (_, params) = fake_lsp::find(FOLDING, 0).expect("a request");
    let uri = format!("\"uri\":\"file://{}/main.c\"", PROJECT.with(|p| p.borrow().to_string_lossy().into_owned()));
    assert!(params.contains(&uri));
    assert_eq!(SCANS_STARTED.get(), s0);
    // Nothing until it answers: its ranges taken
    assert!(!run_at(w, 0, EDITOR_FOLD_CLOSE));
    answer("[{\"startLine\":2,\"endLine\":4}]");
    assert!(!run_at(w, 0, EDITOR_FOLD_CLOSE));
    assert!(run_at(w, 2, EDITOR_FOLD_CLOSE));
    assert_hidden(w, "3-4");
    // Not replaced by a late scan
    wait_ms(2800);
    assert!(!run_at(w, 0, EDITOR_FOLD_CLOSE));
    assert_eq!(SCANS_STARTED.get(), s0);
    // An edit: the pending reading cancelled by the next one
    insert_at_cursor(w, " ");
    wait_reading();
    assert_eq!(fake_lsp::count(FOLDING), 2);
    insert_at_cursor(w, " ");
    wait_reading();
    assert_eq!(fake_lsp::count(FOLDING), 3);
    assert_eq!(fake_lsp::count("$/cancelRequest"), 1);
    assert_events("");
    // A failed answer: the built-in scan at once
    answer("{\"bad\":1}");
    wait_scans();
    assert!(run_at(w, 0, EDITOR_FOLD_CLOSE));
    run_at(w, 0, EDITOR_FOLD_OPEN);
    // An answer for older text: dropped
    insert_at_cursor(w, " ");
    wait_reading();
    events_clear();
    insert_at_cursor(w, " ");
    answer("[{\"startLine\":7,\"endLine\":9}]");
    assert!(run_at(w, 0, EDITOR_FOLD_CLOSE)); // the scan's ranges kept
    run_at(w, 0, EDITOR_FOLD_OPEN);
    wait_reading();
    // No answer: the scan after a while
    set_text(w, "int h(void) {\n    q();\n}\n");
    wait_reading();
    assert!(!run_at(w, 0, EDITOR_FOLD_CLOSE));
    wait_scan();
    assert!(run_at(w, 0, EDITOR_FOLD_CLOSE));
    assert_hidden(w, "1-1");
    world_free(w);

    // A server without folding ranges: the scan at once
    let w = world_server(CODE, "/p/main.c", EDITOR_MODE_NOTEPAD, Some("{\"hoverProvider\":true}"));
    assert_eq!(fake_lsp::count(FOLDING), 0);
    assert!(run_at(w, 0, EDITOR_FOLD_CLOSE));
    world_free(w);
}

fn key(w: *mut World, keyval: u32, state: gdk::GdkModifierType) -> bool {
    // SAFETY: a world's tab
    unsafe { editor_fold_handle_key(tabp(w), keyval as c_uint, state as c_uint) != 0 }
}

fn claims(t: *mut EditorTab, keyval: u32, state: gdk::GdkModifierType) -> bool {
    // SAFETY: NULL or a tab
    unsafe { editor_fold_claims_key(t, keyval as c_uint, state as c_uint) != 0 }
}

fn notepad_keys() {
    if no_display() {
        return;
    }
    let w = world_new(CODE, "/p/main.c", EDITOR_MODE_NOTEPAD);
    events_clear();
    let cs = gdk::GDK_CONTROL_MASK | gdk::GDK_SHIFT_MASK;
    put(w, 2, 0);
    assert!(key(w, gdk::GDK_KEY_braceleft as u32, cs));
    assert_hidden(w, "2-2");
    assert!(key(w, gdk::GDK_KEY_bracketleft as u32, cs));
    assert_hidden(w, "1-4");
    assert!(key(w, gdk::GDK_KEY_braceright as u32, cs));
    assert_hidden(w, "2-2");
    assert_events("");
    assert!(key(w, gdk::GDK_KEY_bracketright as u32, cs)); // nothing to open on line 0
    assert_events("[No fold here]");
    put(w, 1, 0);
    assert!(key(w, gdk::GDK_KEY_bracketright as u32, cs));
    assert_hidden(w, "");
    assert_events("");
    // Not without Ctrl, nor with Alt
    assert!(!key(w, gdk::GDK_KEY_braceleft as u32, gdk::GDK_SHIFT_MASK));
    assert!(!key(w, gdk::GDK_KEY_braceleft as u32, cs | gdk::GDK_ALT_MASK));
    assert!(!key(w, gdk::GDK_KEY_bracketleft as u32, gdk::GDK_CONTROL_MASK));
    // The Ctrl+K chords
    let chords: [(i32, &str); 8] = [
        (gdk::GDK_KEY_l, "1-4"),
        (gdk::GDK_KEY_L, ""),
        (gdk::GDK_KEY_bracketleft, "1-4"),
        (gdk::GDK_KEY_bracketright, ""),
        (gdk::GDK_KEY_0, "1-4 8-8"),
        (gdk::GDK_KEY_j, ""),
        (gdk::GDK_KEY_agrave, "1-4 8-8"),
        (gdk::GDK_KEY_J, ""),
    ];
    // SAFETY: the world's tab and state
    unsafe {
        for (keyval, hid) in chords {
            put(w, 0, 0);
            (*w).st.np_chord_k = 1;
            assert!(claims(tabp(w), keyval as u32, gdk::GDK_CONTROL_MASK));
            assert!(key(w, keyval as u32, gdk::GDK_CONTROL_MASK));
            assert_eq!((*w).st.np_chord_k, 0);
            assert_hidden(w, hid);
            assert_events("[]");
        }
        // Another key ends nothing here; Ctrl+Q is never claimed
        (*w).st.np_chord_k = 1;
        assert!(!claims(tabp(w), gdk::GDK_KEY_x as u32, gdk::GDK_CONTROL_MASK));
        assert!(!key(w, gdk::GDK_KEY_x as u32, gdk::GDK_CONTROL_MASK));
        assert_ne!((*w).st.np_chord_k, 0);
        assert!(!claims(tabp(w), gdk::GDK_KEY_l as u32, 0));
        assert!(!claims(tabp(w), gdk::GDK_KEY_q as u32, gdk::GDK_CONTROL_MASK));
        assert!(!claims(tabp(w), gdk::GDK_KEY_Q as u32, gdk::GDK_CONTROL_MASK));
        // A chord with nothing to do
        put(w, 6, 0);
        assert!(key(w, gdk::GDK_KEY_l as u32, gdk::GDK_CONTROL_MASK));
        assert_events("[][No fold here]");
        (*w).st.np_chord_k = 0;
        assert!(!claims(tabp(w), gdk::GDK_KEY_l as u32, gdk::GDK_CONTROL_MASK));
        // Modifiers alone, other modes, no state, Org-mode
        assert!(!key(w, gdk::GDK_KEY_Control_L as u32, gdk::GDK_CONTROL_MASK));
        assert!(!key(w, gdk::GDK_KEY_ISO_Level3_Shift as u32, 0));
        (*w).tab.mode = EDITOR_MODE_VIM;
        assert!(!key(w, gdk::GDK_KEY_braceleft as u32, cs));
        (*w).st.np_chord_k = 1;
        assert!(!claims(tabp(w), gdk::GDK_KEY_l as u32, gdk::GDK_CONTROL_MASK));
        (*w).st.np_chord_k = 0;
        (*w).tab.mode = EDITOR_MODE_ORGMODE;
        assert!(!key(w, gdk::GDK_KEY_braceleft as u32, cs));
        (*w).st.np_chord_k = 1;
        assert!(!claims(tabp(w), gdk::GDK_KEY_l as u32, gdk::GDK_CONTROL_MASK));
        (*w).tab.mode = EDITOR_MODE_NOTEPAD;
        (*w).tab.mode_state = null_mut();
        assert!(!key(w, gdk::GDK_KEY_braceleft as u32, cs));
        assert!(!claims(tabp(w), gdk::GDK_KEY_l as u32, gdk::GDK_CONTROL_MASK));
        (*w).tab.mode_state = (&mut (*w).st as *mut EditorModeState).cast();
        assert_eq!(editor_fold_handle_key(null_mut(), gdk::GDK_KEY_braceleft as c_uint, cs as c_uint), 0);
        assert!(!claims(null_mut(), gdk::GDK_KEY_l as u32, gdk::GDK_CONTROL_MASK));
    }
    assert_hidden(w, "");
    world_free(w);
}

fn prefix(w: *mut World) -> isize {
    // SAFETY: a world's view
    unsafe { glib::gobject_ffi::g_object_get_data((*w).tab.view.cast(), c"editor-fold-prefix".as_ptr()) as isize }
}

fn emacs_keys() {
    if no_display() {
        return;
    }
    let w = world_new(CODE, "/p/main.c", EDITOR_MODE_EMACS);
    events_clear();
    let c = gdk::GDK_CONTROL_MASK;
    let cm = gdk::GDK_CONTROL_MASK | gdk::GDK_ALT_MASK;
    // C-c @ C-c: toggle
    put(w, 0, 0);
    assert!(!claims(tabp(w), gdk::GDK_KEY_c as u32, c));
    assert!(key(w, gdk::GDK_KEY_c as u32, c));
    assert!(claims(tabp(w), gdk::GDK_KEY_at as u32, 0));
    assert!(key(w, gdk::GDK_KEY_at as u32, 0));
    assert!(key(w, gdk::GDK_KEY_c as u32, c));
    assert_events("[C-c-][C-c @-][]");
    assert_hidden(w, "1-4");
    assert_eq!(prefix(w), 0);
    assert!(!claims(tabp(w), gdk::GDK_KEY_c as u32, c));
    // Each command after C-c @
    let cmds: [(i32, gdk::GdkModifierType, &str, &str); 13] = [
        (gdk::GDK_KEY_e, gdk::GDK_CONTROL_MASK, "", "[]"),
        (gdk::GDK_KEY_h, gdk::GDK_CONTROL_MASK, "1-4", "[]"),
        (gdk::GDK_KEY_s, gdk::GDK_CONTROL_MASK, "", "[]"),
        (gdk::GDK_KEY_d, gdk::GDK_CONTROL_MASK, "1-4", "[]"),
        (gdk::GDK_KEY_a, gdk::GDK_CONTROL_MASK, "", "[]"),
        (gdk::GDK_KEY_t, gdk::GDK_CONTROL_MASK, "1-4 8-8", "[]"),
        (gdk::GDK_KEY_S, gdk::GDK_CONTROL_MASK | gdk::GDK_ALT_MASK, "", "[]"),
        (gdk::GDK_KEY_H, gdk::GDK_CONTROL_MASK | gdk::GDK_ALT_MASK, "1-4 8-8", "[]"),
        (gdk::GDK_KEY_s, gdk::GDK_CONTROL_MASK | gdk::GDK_ALT_MASK, "", "[]"),
        (gdk::GDK_KEY_g, gdk::GDK_CONTROL_MASK, "", "[][Quit]"),
        (gdk::GDK_KEY_x, 0, "", "[][C-c @: C-c, C-h, C-s, C-M-h or C-M-s]"),
        (gdk::GDK_KEY_h, 0, "", "[][C-c @: C-c, C-h, C-s, C-M-h or C-M-s]"),
        (gdk::GDK_KEY_h, gdk::GDK_ALT_MASK, "", "[][C-c @: C-c, C-h, C-s, C-M-h or C-M-s]"),
    ];
    // SAFETY: the world's tab and state, NULL
    unsafe {
        for (keyval, state, hid, ev) in cmds {
            put(w, 0, 0);
            editor_fold_emacs_prefix(tabp(w));
            assert_events("[C-c @-]");
            assert!(key(w, keyval as u32, state));
            assert_hidden(w, hid);
            assert_events(ev);
        }
        // Nothing to do there
        put(w, 6, 0);
        editor_fold_emacs_prefix(tabp(w));
        assert!(key(w, gdk::GDK_KEY_h as u32, c));
        assert_events("[C-c @-][][No fold here]");
        // C-c then something else, or C-g
        assert!(key(w, gdk::GDK_KEY_c as u32, c));
        assert!(key(w, gdk::GDK_KEY_x as u32, 0));
        assert!(key(w, gdk::GDK_KEY_c as u32, c));
        assert!(key(w, gdk::GDK_KEY_g as u32, c));
        assert!(key(w, gdk::GDK_KEY_c as u32, c));
        assert!(key(w, gdk::GDK_KEY_at as u32, c));
        assert_events("[C-c-][C-c: C-c @ for folds][C-c-][Quit][C-c-][C-c: C-c @ for folds]");
        assert_eq!(prefix(w), 0);
        // Not while another prefix or the minibuffer is active, nor with Alt
        (*w).st.emacs_prefix = EMACS_PREFIX_NONE + 1;
        assert!(!key(w, gdk::GDK_KEY_c as u32, c));
        (*w).st.emacs_prefix = EMACS_PREFIX_NONE;
        (*w).st.emacs_mini_mode = EMACS_MINI_NONE + 1;
        assert!(!key(w, gdk::GDK_KEY_c as u32, c));
        (*w).st.emacs_mini_mode = EMACS_MINI_NONE;
        assert!(!key(w, gdk::GDK_KEY_c as u32, cm));
        assert!(!key(w, gdk::GDK_KEY_c as u32, 0));
        // Modifiers alone keep the prefix
        assert!(key(w, gdk::GDK_KEY_c as u32, c));
        assert!(!key(w, gdk::GDK_KEY_Shift_L as u32, 0));
        assert!(!key(w, gdk::GDK_KEY_Hyper_R as u32, 0));
        assert!(!key(w, gdk::GDK_KEY_ISO_Level3_Shift as u32, 0));
        assert_ne!(prefix(w), 0);
        assert!(!claims(tabp(w), gdk::GDK_KEY_q as u32, c));
        assert!(key(w, gdk::GDK_KEY_g as u32, c));
        assert_events("[C-c-][Quit]");
        editor_fold_emacs_prefix(null_mut());
    }
    world_free(w);

    // LaTeX keeps C-c (its own prefix hands C-c @ over); a .bib file not
    let w = world_new("\\begin{x}\n a\n\\end{x}\n", "/p/doc.tex", EDITOR_MODE_EMACS);
    assert!(!key(w, gdk::GDK_KEY_c as u32, c));
    world_free(w);
    let w = world_new("x", "/p/doc.TEX", EDITOR_MODE_EMACS);
    assert!(!key(w, gdk::GDK_KEY_c as u32, c));
    world_free(w);
    let w = world_new("@book{a,\n t = 1\n}\n", "/p/refs.bib", EDITOR_MODE_EMACS);
    assert!(key(w, gdk::GDK_KEY_c as u32, c));
    world_free(w);
    let w = world_new("x", "/p/REFS.BIB", EDITOR_MODE_EMACS);
    assert!(key(w, gdk::GDK_KEY_c as u32, c));
    world_free(w);
    let w = world_new("x", "/p/noext", EDITOR_MODE_EMACS);
    assert!(key(w, gdk::GDK_KEY_c as u32, c));
    world_free(w);
}

fn split() {
    if no_display() {
        return;
    }
    let w = world_new(CODE, "/p/main.c", EDITOR_MODE_NOTEPAD);
    // SAFETY: the world, a second tab and state (zeroed by view_init), freed
    // here
    unsafe {
        let mut t2: EditorTab = std::mem::zeroed();
        let mut st2: EditorModeState = std::mem::zeroed();
        view_init(w, &mut t2, &mut st2, "/p/main.c", EDITOR_MODE_NOTEPAD);
        glib::gobject_ffi::g_object_ref_sink(t2.view.cast());
        editor_fold_attach((*w).app, &mut t2);
        // The folds are the buffer's: one per buffer, shared
        let tags = g::gtk_text_tag_table_get_size(g::gtk_text_buffer_get_tag_table((*w).buffer));
        run_at(w, 0, EDITOR_FOLD_CLOSE);
        assert_hidden(w, "1-4");
        assert_ne!(editor_fold_run(&mut t2, EDITOR_FOLD_OPEN), 0);
        assert_hidden(w, "");
        assert_eq!(g::gtk_text_tag_table_get_size(g::gtk_text_buffer_get_tag_table((*w).buffer)), tags);
        // The first view gone: the other keeps reading the ranges
        editor_fold_release(tabp(w));
        (*(*w).app).editors = glib::ffi::g_list_remove((*(*w).app).editors.cast(), tabp(w).cast()).cast();
        set_text(w, "int h(void) {\n    q();\n}\n");
        wait_reading();
        put(w, 0, 0);
        assert_ne!(editor_fold_run(&mut t2, EDITOR_FOLD_CLOSE), 0);
        assert_hidden(w, "1-1");
        // No tab left: the readings stop
        (*(*w).app).editors =
            glib::ffi::g_list_remove((*(*w).app).editors.cast(), (&mut t2 as *mut EditorTab).cast()).cast();
        set_text(w, CODE);
        wait_ms(900);
        assert!(!run_at(w, 7, EDITOR_FOLD_CLOSE));
        editor_fold_release(&mut t2);
        glib::gobject_ffi::g_object_unref(t2.view.cast());
        glib::ffi::g_free(t2.path.cast());
        glib::ffi::g_free(t2.name.cast());
        // No app, no buffer, no view: nothing attached
        let mut none: EditorTab = std::mem::zeroed();
        editor_fold_attach((*w).app, &mut none);
        editor_fold_attach(null_mut(), tabp(w));
        editor_fold_attach((*w).app, null_mut());
        editor_fold_release(&mut none);
    }
    world_free(w);
}

fn insert_end(w: *mut World, text: &str) {
    // SAFETY: a world's buffer
    unsafe {
        let mut end = std::mem::zeroed::<g::GtkTextIter>();
        g::gtk_text_buffer_get_end_iter((*w).buffer, &mut end);
        insert(w, &mut end, text);
    }
}

/// A reading pending when a view goes: kept while another view shows the
/// buffer; stopped with the last one (its timer read the app, which can be
/// freed before the buffer goes), made again once the buffer is shown
fn last_view() {
    if no_display() {
        return;
    }
    let w = world_new(CODE, "/p/main.c", EDITOR_MODE_NOTEPAD);
    // SAFETY: the world, a second tab and state (zeroed by view_init), freed
    // here
    unsafe {
        let mut t2: EditorTab = std::mem::zeroed();
        let mut st2: EditorModeState = std::mem::zeroed();
        view_init(w, &mut t2, &mut st2, "/p/main.c", EDITOR_MODE_NOTEPAD);
        glib::gobject_ffi::g_object_ref_sink(t2.view.cast());
        editor_fold_attach((*w).app, &mut t2);
        insert_end(w, " ");
        let r0 = readings();
        editor_fold_release(&mut t2);
        (*(*w).app).editors =
            glib::ffi::g_list_remove((*(*w).app).editors.cast(), (&mut t2 as *mut EditorTab).cast()).cast();
        wait_reading();
        assert!(readings() > r0);
        insert_end(w, " ");
        let r0 = readings();
        editor_fold_release(tabp(w));
        wait_ms(900);
        assert_eq!(readings(), r0);
        editor_fold_attach((*w).app, tabp(w));
        wait_reading();
        assert!(readings() > r0);
        glib::gobject_ffi::g_object_unref(t2.view.cast());
        glib::ffi::g_free(t2.path.cast());
        glib::ffi::g_free(t2.name.cast());
    }
    world_free(w);
}

/// The main loop run until cond is set or the time until
fn loop_until(cond: Option<&Cell<bool>>, until: Instant) {
    while cond.is_none_or(|c| !c.get()) && Instant::now() < until {
        if !iterate(false) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

fn reset(w: *mut World) {
    run(w, EDITOR_FOLD_OPEN_EVERYTHING);
    set_text(w, CODE);
    wait_reading();
}

fn insert_at(w: *mut World, line: i32, offset: i32, text: &str) {
    let mut it = iter_at(w, line, offset);
    insert(w, &mut it, text);
}

fn delete_lines(w: *mut World, from: i32, from_offset: i32, to: i32, to_offset: i32) {
    let mut a = iter_at(w, from, from_offset);
    let mut b = iter_at(w, to, to_offset);
    delete(w, &mut a, &mut b);
}

fn ranges_moved() {
    if no_display() {
        return;
    }
    let w = world_new(CODE, "/p/main.c", EDITOR_MODE_NOTEPAD);
    // A line break typed inside a range's first line: its start stays
    insert_at(w, 7, 4, "\n");
    assert!(run_at(w, 7, EDITOR_FOLD_CLOSE));
    assert_hidden(w, "8-9");
    reset(w);
    // In its last line: its end moves down
    insert_at(w, 4, 4, "\n");
    assert!(run_at(w, 0, EDITOR_FOLD_CLOSE));
    assert_hidden(w, "1-5");
    reset(w);
    // Lines removed up to a range's line: the range goes with them
    delete_lines(w, 5, 0, 7, 0);
    assert!(!run_at(w, 5, EDITOR_FOLD_CLOSE));
    reset(w);
    // A range's end removed: it ends where the removal starts
    delete_lines(w, 3, 0, 7, 0);
    assert!(run_at(w, 0, EDITOR_FOLD_CLOSE));
    assert_hidden(w, "1-3");
    reset(w);
    // Text typed just after a fold's hidden lines: it stays
    run_at(w, 0, EDITOR_FOLD_CLOSE);
    insert_at(w, 5, 0, " ");
    assert_hidden(w, "1-4");
    // A line break on a fold's line: the hidden text moves with it until
    // the next reading, which counts the fold's lines again
    insert_at(w, 0, 13, "\n");
    assert_hidden(w, "2-5");
    click_fold(w, 7); // no fold there: the cursor moved, nothing redone
    assert_hidden(w, "2-5");
    wait_reading();
    assert_hidden(w, "1-5");
    world_free(w);

    // A line joined into a range's first line: the range is gone
    let w = world_new("x = 1\ndef g():\n    a\n    b\n    c\n", "/p/tool.py", EDITOR_MODE_NOTEPAD);
    delete_lines(w, 0, 4, 1, 3);
    assert!(!run_at(w, 0, EDITOR_FOLD_CLOSE));
    world_free(w);
}

fn folds_more() {
    if no_display() {
        return;
    }
    let w = world_new(CODE, "/p/main.c", EDITOR_MODE_NOTEPAD);
    // Over a fold and back up from below it
    run_at(w, 0, EDITOR_FOLD_CLOSE);
    put(w, 0, 0);
    put(w, 1, 0);
    assert_eq!(cursor_line(w), 5);
    put(w, 4, 0);
    assert_eq!(cursor_line(w), 0);
    assert_hidden(w, "1-4");
    // Into its first or last hidden line from elsewhere: opened
    put(w, 8, 0);
    put(w, 1, 0);
    assert_hidden(w, "");
    assert_eq!(cursor_line(w), 1);
    run_at(w, 0, EDITOR_FOLD_CLOSE);
    put(w, 8, 0);
    put(w, 4, 0);
    assert_hidden(w, "");
    assert_eq!(cursor_line(w), 4);
    // A hidden cursor goes to the outermost fold's line
    put(w, 2, 0);
    assert!(run(w, EDITOR_FOLD_CLOSE_EVERYTHING));
    assert_eq!(cursor_line(w), 0);
    // Closed twice: one fold, opened once
    assert!(run(w, EDITOR_FOLD_CLOSE_EVERYTHING));
    assert!(run_at(w, 0, EDITOR_FOLD_OPEN));
    assert_hidden(w, "2-2 8-8");
    // All levels opened: only the folds inside
    assert!(run(w, EDITOR_FOLD_CLOSE_EVERYTHING));
    assert!(run_at(w, 0, EDITOR_FOLD_OPEN_ALL_LEVELS));
    assert_hidden(w, "8-8");
    run(w, EDITOR_FOLD_OPEN_EVERYTHING);
    world_free(w);
}

/// The fold column of the gutter at line, drawn: its pixels (RGBA)
fn fold_cell(w: *mut World, line: i32) -> Vec<u8> {
    let gw = gutter_of(tabp(w));
    // SAFETY: the gutter, drawn by its renderer; the texture's pixels read
    // into a buffer of their size
    unsafe {
        let p = g::gtk_widget_paintable_new(gw);
        let snap = g::gtk_snapshot_new();
        let width = g::gtk_widget_get_width(gw);
        let height = g::gtk_widget_get_height(gw);
        gdk::gdk_paintable_snapshot(p.cast(), snap.cast(), width as f64, height as f64);
        let node = g::gtk_snapshot_free_to_node(snap);
        assert!(!node.is_null());
        let r = g::gtk_native_get_renderer(g::gtk_widget_get_native(gw));
        let rect = gtk4::graphene::ffi::graphene_rect_t {
            origin: gtk4::graphene::ffi::graphene_point_t { x: 0.0, y: 0.0 },
            size: gtk4::graphene::ffi::graphene_size_t { width: width as f32, height: height as f32 },
        };
        let tex = gtk4::gsk::ffi::gsk_renderer_render_texture(r, node, &rect);
        let tw = gdk::gdk_texture_get_width(tex);
        let th = gdk::gdk_texture_get_height(tex);
        let mut px = vec![0u8; tw as usize * th as usize * 4];
        gdk::gdk_texture_download(tex, px.as_mut_ptr(), tw as usize * 4);
        let mut it = std::mem::zeroed::<g::GtkTextIter>();
        g::gtk_text_buffer_get_iter_at_line((*w).buffer, &mut it, line);
        let (mut y, mut h, mut wy) = (0, 0, 0);
        g::gtk_text_view_get_line_yrange((*w).tab.view.cast(), &it, &mut y, &mut h);
        g::gtk_text_view_buffer_to_window_coords((*w).tab.view.cast(), g::GTK_TEXT_WINDOW_LEFT, 0, y, null_mut(),
                                                 &mut wy);
        let mut out = Vec::new();
        let x0 = 0.max(tw - DIFF_GUTTER_WIDTH - 10);
        let x1 = 0.max(tw - DIFF_GUTTER_WIDTH);
        for row in 0.max(wy)..th.min(wy + h) {
            let start = (row as usize * tw as usize + x0 as usize) * 4;
            out.extend_from_slice(&px[start..start + (x1 - x0) as usize * 4]);
        }
        glib::gobject_ffi::g_object_unref(tex.cast());
        gtk4::gsk::ffi::gsk_render_node_unref(node);
        glib::gobject_ffi::g_object_unref(p.cast());
        out
    }
}

fn reading_more() {
    if no_display() {
        return;
    }
    let w = world_new(CODE, "/p/main.c", EDITOR_MODE_NOTEPAD);
    // A closed fold drawn otherwise than an open one
    run_at(w, 0, EDITOR_FOLD_CLOSE);
    put(w, 9, 0);
    wait_ms(100);
    let closed = fold_cell(w, 0);
    let open = fold_cell(w, 7);
    assert!(!closed.is_empty());
    assert_eq!(closed.len(), open.len());
    assert_ne!(open, closed);
    run(w, EDITOR_FOLD_OPEN_EVERYTHING);
    // Read again only after the pause
    events_clear();
    insert_at_cursor(w, " ");
    wait_ms(100); // the pause is 600 ms
    assert_events("");
    wait_reading();
    assert_events("");
    // The reading is the buffer's tab's (a C file), not the first tab's
    // SAFETY: GTK started, the world's app; the decoy stays alive while in
    // the app's tabs
    unsafe {
        let other = g::gtk_text_buffer_new(null_mut());
        let mut decoy: EditorTab = std::mem::zeroed();
        decoy.path = c"/p/notes.md".as_ptr() as *mut c_char;
        decoy.buffer = other;
        (*(*w).app).editors =
            glib::ffi::g_list_prepend((*(*w).app).editors.cast(), (&mut decoy as *mut EditorTab).cast()).cast();
        insert_at_cursor(w, " ");
        wait_reading();
        assert!(run_at(w, 0, EDITOR_FOLD_CLOSE));
        (*(*w).app).editors =
            glib::ffi::g_list_remove((*(*w).app).editors.cast(), (&mut decoy as *mut EditorTab).cast()).cast();
        glib::gobject_ffi::g_object_unref(other.cast());
    }
    world_free(w);
}

fn server_late() {
    if no_display() {
        return;
    }
    // The built-in scan started past the wait, the answer before its
    // result: the answer kept
    let w = world_server(CODE, "/p/main.c", EDITOR_MODE_NOTEPAD, Some(CAPS_FOLDING));
    wait_request(0);
    SCAN_STARTED.set(false);
    let pending_at = PENDING_AT.get().expect("a request seen");
    SCAN_STARTED.with(|s| loop_until(Some(s), pending_at + Duration::from_millis(2500) + WAIT_CAP));
    assert!(SCAN_STARTED.get());
    answer("[{\"startLine\":7,\"endLine\":9}]");
    wait_scans(); // the scan's result comes after the answer
    assert!(!run_at(w, 0, EDITOR_FOLD_CLOSE));
    assert!(run_at(w, 7, EDITOR_FOLD_CLOSE));
    world_free(w);
    // Answered before the wait ends, then an edit: no scan at the end of
    // the wait
    let w = world_server(CODE, "/p/main.c", EDITOR_MODE_NOTEPAD, Some(CAPS_FOLDING));
    wait_request(0);
    SCAN_STARTED.set(false);
    let pending_at = PENDING_AT.get().expect("a request seen");
    loop_until(None, pending_at + Duration::from_millis(2200));
    answer("[{\"startLine\":7,\"endLine\":9}]");
    // Under load the answer may come past the wait (2.5 s): then the scan
    // has run, and this case cannot be told
    let in_time = !SCAN_STARTED.get();
    insert_end(w, " ");
    loop_until(None, pending_at + Duration::from_millis(2750));
    if in_time {
        assert!(!run_at(w, 0, EDITOR_FOLD_CLOSE));
    } else {
        eprintln!("answered past the wait: not checked");
    }
    world_free(w);
    // Overlapping ranges: a hidden cursor goes to its fold's line, even
    // one another fold hides
    let w = world_server(CODE, "/p/main.c", EDITOR_MODE_NOTEPAD, Some(CAPS_FOLDING));
    answer("[{\"startLine\":0,\"endLine\":2},{\"startLine\":1,\"endLine\":5}]");
    put(w, 4, 0);
    assert!(run(w, EDITOR_FOLD_CLOSE_EVERYTHING));
    assert_hidden(w, "1-5");
    assert_eq!(cursor_line(w), 1);
    world_free(w);
}
