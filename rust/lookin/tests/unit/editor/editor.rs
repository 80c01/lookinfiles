//! editor in a window made by hand: the preview notebook (its first page
//! the preview) in the viewer box, the editor panel's box, a viewer buffer
//! for messages. Files of a folder of the test opened as tabs (their text,
//! line ending and final break, the language, the page made current,
//! opened once), a missing or too large file said in the viewer, media
//! previewed only, a binary file refused and another encoding converted
//! (notices), the open hook, the dedicated panel (open there, set / toggle,
//! the tabs moved and back), buffers and untitled tabs (their names),
//! find_tab by any spelling of the path, open_at (the cursor clamped,
//! inside a character: its start), split, views and close_other_views, the
//! current tab, the switch-page handler, closes (asking for a modified
//! file: Cancel keeps it, OK closes), close page / current, the workspace's
//! tabs detached, attached and freed, the workspace's question, saves
//! (written, the preview updated, LaTeX told, the disk changed), buffers
//! saved, the preview paused, tab_write. The code it calls is the real one
//! (preview_state, latex_build); no language server (support/fake_lsp.rs
//! turns them off).

use lookin::core::app_types::App;
use crate::support::app::{gstr, notice, spin};
use crate::support::display::{no_display, window};
use crate::support::{borrowed, cstr, fake_lsp, owned, set_contents, setenv, tmp_dir, Suite};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use lookin::core::app_events::{app_events_subscribe, APP_EVENT_CHROME_CHANGED, APP_EVENT_FILES_CHANGED,
                               APP_EVENT_LAYOUT_CHANGED, APP_EVENT_LAYOUT_REBUILT, APP_EVENT_STATUS_CHANGED};
use lookin::core::app_types::{app_static, AppData, EditorTab};
use lookin::latex::latex_build::latex_build_exists;
use lookin::editor::editor::*;
use lookin::editor::editor_defs::{EDITOR_MODE_EMACS, EDITOR_MODE_NOTEPAD, EDITOR_MODE_ORGMODE, EDITOR_MODE_VIM,
                                  EDITOR_MOVE_DOWN, EDITOR_MOVE_LEFT, EDITOR_MOVE_RIGHT, EDITOR_MOVE_UP};
use lookin::editor::editor_watch::{editor_watch_free, editor_watch_record};
use lookin::preview::preview_state::*;
use lookin::widgets::diff_gutter::diff_gutter_get_line_numbers;
use lookin::widgets::dialog::app_dialog_is_open;
use crate::support::dialog::{app_dialog_dismiss_top, app_dialog_window_overlay_new};
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::path::PathBuf;
use std::ptr::null_mut;
use lookin::core::app_events::{APP_EVENT_LATEX_SAVED, APP_EVENT_PREVIEW_STALE};

pub const SUITE: Suite = Suite {
    name: "editor",
    display: true,
    cases: &[
        ("open", open),
        ("hook_and_dedicated", hook_and_dedicated),
        ("buffers", buffers),
        ("open_at", open_at),
        ("views", views),
        ("current_and_switch", current_and_switch),
        ("close", close),
        ("workspace", workspace),
        ("save", save),
        ("modes_and_language", modes_and_language),
    ],
    init: Some(init),
    fini: Some(fini),
    ..Suite::BASE
};

// AppEvent (core/app_events.rs)
// FileKind (core/file_types.rs)
use lookin::core::file_types::{FILE_KIND_IMAGE, FILE_KIND_TEXT};

thread_local! {
    static EVENTS: RefCell<String> = const { RefCell::new(String::new()) };
    /// the preview's file at the last [stale]
    static SEEN_PATH: RefCell<Option<String>> = const { RefCell::new(None) };
    /// the response to the next question (-1: none expected)
    static ANSWER: Cell<i32> = const { Cell::new(-1) };
    /// the status refreshes not logged
    static QUIET_STATUS: Cell<bool> = const { Cell::new(false) };
    static THE_APP: Cell<*mut AppData> = const { Cell::new(null_mut()) };
    static THE_WIN: Cell<*mut GtkWidget> = const { Cell::new(null_mut()) };
    static THE_DIR: RefCell<PathBuf> = RefCell::new(PathBuf::new());
    static HOOKED: RefCell<String> = const { RefCell::new(String::new()) };
    static HOOK_TAKES: Cell<bool> = const { Cell::new(false) };
}

fn init() {
    setenv("LANGUAGE", "C");
    fake_lsp::init(None, None);
}

fn fini() {
    fake_lsp::cleanup();
}

fn push(s: &str) {
    EVENTS.with(|e| e.borrow_mut().push_str(s));
}

fn events_now() -> String {
    EVENTS.with(|e| e.borrow().clone())
}

fn events_clear() {
    EVENTS.with(|e| e.borrow_mut().clear());
}

fn on_event(what: &str) {
    push(&format!("[{what}]"));
}

fn on_chrome(_app: App) {
    on_event("chrome");
}

fn on_rebuilt(_app: App) {
    on_event("rebuilt");
}

fn on_layout(_app: App) {
    on_event("layout");
}

fn base_of(path: &str) -> String {
    let c = cstr(path);
    // SAFETY: a C string; a new string
    unsafe { owned(glib::ffi::g_path_get_basename(c.as_ptr())).unwrap_or_default() }
}

/// The preview (the real preview_state) made stale: its file, when another
/// than at the last one, with the view the editor gave it
fn on_stale(app: App) {
    // SAFETY: the app of the test
    unsafe {
        let path = borrowed(preview_state_path(app)).map(str::to_string);
        if SEEN_PATH.with(|s| *s.borrow() != path) {
            let base = path.as_deref().map_or("-".to_string(), base_of);
            push(&format!("[preview {} {} raw {} zoom {:.1}{}]", base,
                          borrowed(preview_state_name(app)).unwrap_or("(null)"), preview_state_raw(app),
                          preview_state_zoom(app), if preview_state_from_editor(app) != 0 { " from editor" } else { "" }));
            SEEN_PATH.with(|s| *s.borrow_mut() = path);
        }
    }
    on_event("stale");
}

fn on_files(_app: App) {
    on_event("files");
}

/// latex_build (Rust) on a save with compile-on-save: the file it keeps
fn on_latex_saved(app: App) {
    // SAFETY: the app of the test
    let base = base_of(crate::support::text(&app.latex_saved_path).as_deref().unwrap_or(""));
    push(&format!("[latex saved {base}]"));
}

fn on_status(_app: App) {
    if !QUIET_STATUS.get() {
        on_event("status");
    }
}

/// The question asked (a dialog of the window): its message logged,
/// answered with `answer`
fn find_button(w: *mut GtkWidget, label: &str) -> *mut GtkWidget {
    // SAFETY: a widget tree
    unsafe {
        if glib::gobject_ffi::g_type_check_instance_is_a(w.cast(), g::gtk_button_get_type()) != 0
            && borrowed(g::gtk_button_get_label(w.cast())) == Some(label)
        {
            return w;
        }
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            let f = find_button(c, label);
            if !f.is_null() {
                return f;
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    null_mut()
}

fn find_label_ending(w: *mut GtkWidget, end: &str) -> *mut GtkWidget {
    // SAFETY: a widget tree
    unsafe {
        if glib::gobject_ffi::g_type_check_instance_is_a(w.cast(), g::gtk_label_get_type()) != 0
            && borrowed(g::gtk_label_get_text(w.cast())).unwrap_or("").ends_with(end)
        {
            return w;
        }
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            let f = find_label_ending(c, end);
            if !f.is_null() {
                return f;
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    null_mut()
}

unsafe extern "C" fn on_answer(_data: *mut c_void) -> glib::ffi::gboolean {
    let win = THE_WIN.get();
    // SAFETY: the window of the test
    unsafe {
        if win.is_null() || app_dialog_is_open(win.cast()) == 0 {
            return glib::ffi::GTRUE;
        }
        let mut l = find_label_ending(win, "Close anyway?");
        if l.is_null() {
            l = find_label_ending(win, "on Disk");
        }
        let text = if l.is_null() { "?".to_string() } else { borrowed(g::gtk_label_get_text(l.cast())).unwrap_or("").to_string() };
        push(&format!("[asked {text}]"));
        assert_ne!(ANSWER.get(), -1);
        if ANSWER.get() == 1 {
            let b = find_button(win, "Close _Without Saving");
            assert!(!b.is_null());
            glib::gobject_ffi::g_signal_emit_by_name(b.cast(), c"clicked".as_ptr());
        } else {
            app_dialog_dismiss_top(win.cast());
        }
    }
    glib::ffi::GTRUE
}

fn add_answer_timeout() {
    // SAFETY: a timeout calling on_answer, never removed (as in C)
    unsafe { glib::ffi::g_timeout_add(5, Some(on_answer), null_mut()) };
}

fn dir() -> PathBuf {
    THE_DIR.with(|d| d.borrow().clone())
}

fn path_in(name: &str) -> String {
    dir().join(name).to_string_lossy().into_owned()
}

fn file_in(name: &str, text: Option<&str>) -> String {
    let path = path_in(name);
    if let Some(t) = text {
        set_contents(&path, t);
    }
    path
}

fn write_bytes(path: &str, bytes: &[u8]) {
    let c = cstr(path);
    // SAFETY: a path, bytes of their length
    unsafe {
        assert_ne!(glib::ffi::g_file_set_contents(c.as_ptr(), bytes.as_ptr().cast(), bytes.len() as isize, null_mut()), 0)
    };
}

fn read(path: &str) -> String {
    std::fs::read_to_string(path).expect("read")
}

/// The preview shows path (the real preview_state), as kind, raw and zoomed
/// (an editor's file shown resets both)
fn shows(app: *mut AppData, path: Option<&str>, kind: c_int) {
    let cp = path.map(cstr);
    let cn = path.map(|p| cstr(&base_of(p)));
    // SAFETY: the app; paths or NULL
    unsafe {
        preview_state_set_file(app_static(app), cp.as_ref().map_or(std::ptr::null(), |c| c.as_ptr()),
                               cn.as_ref().map_or(std::ptr::null(), |c| c.as_ptr()));
        preview_state_set_detected(app_static(app), kind, std::ptr::null(), std::ptr::null());
        preview_state_set_raw(app_static(app), 1);
        preview_state_set_zoom(app_static(app), 3.0);
    }
    SEEN_PATH.with(|s| *s.borrow_mut() = path.map(str::to_string));
}

fn label_new(text: &std::ffi::CStr) -> *mut GtkWidget {
    // SAFETY: GTK started
    unsafe { g::gtk_label_new(text.as_ptr()) }
}

fn world_new() -> *mut AppData {
    // SAFETY: GTK started; a zeroed AppData (valid zeroed)
    unsafe {
        let app = crate::support::app::app_new();
        THE_APP.set(app);
        (*app).num_workspaces.set(1);
        (*app).current_ws.set(0);
        (*app).default_editor_mode.set(EDITOR_MODE_NOTEPAD);
        (*app).settings_update(|s| s.update_preview = 1);
        (*app).text_view.set_ptr(g::gtk_text_view_new());
        (*app).buffer.set_ptr(glib::gobject_ffi::g_object_ref(g::gtk_text_view_get_buffer((*app).text_view.ptr().cast()).cast()).cast());
        crate::support::app::with_notebook(app);
        g::gtk_notebook_append_page((*app).notebook.ptr().cast(), label_new(c"preview"), label_new(c"Preview"));
        (*app).viewer_box.set_ptr(g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0));
        g::gtk_widget_set_hexpand((*app).viewer_box.ptr(), 1);
        g::gtk_box_append((*app).viewer_box.ptr().cast(), (*app).notebook.ptr());
        g::gtk_box_append((*app).viewer_box.ptr().cast(), (*app).text_view.ptr());
        (*app).editor_box.set_ptr(g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0));
        g::gtk_widget_set_hexpand((*app).editor_box.ptr(), 1);
        g::gtk_widget_set_visible((*app).editor_box.ptr(), 0);
        let bx = g::gtk_box_new(g::GTK_ORIENTATION_HORIZONTAL, 0);
        g::gtk_box_append(bx.cast(), (*app).viewer_box.ptr());
        g::gtk_box_append(bx.cast(), (*app).editor_box.ptr());
        let win = window(app_dialog_window_overlay_new(bx));
        THE_WIN.set(win);
        g::gtk_window_set_default_size(win.cast(), 1000, 600);
        (*app).window.set_ptr(win.cast());
        let handler: unsafe extern "C" fn(*mut g::GtkNotebook, *mut GtkWidget, c_uint, *mut c_void) =
            on_editor_switch_page_changed;
        glib::gobject_ffi::g_signal_connect_data((*app).notebook.ptr().cast(), c"switch-page".as_ptr(),
                                                 Some(std::mem::transmute::<_, unsafe extern "C" fn()>(handler)),
                                                 app.cast(), None, 0);
        app_events_subscribe(app_static(app), APP_EVENT_CHROME_CHANGED, Some(on_chrome));
        app_events_subscribe(app_static(app), APP_EVENT_LAYOUT_REBUILT, Some(on_rebuilt));
        app_events_subscribe(app_static(app), APP_EVENT_LAYOUT_CHANGED, Some(on_layout));
        app_events_subscribe(app_static(app), APP_EVENT_PREVIEW_STALE, Some(on_stale));
        app_events_subscribe(app_static(app), APP_EVENT_FILES_CHANGED, Some(on_files));
        app_events_subscribe(app_static(app), APP_EVENT_STATUS_CHANGED, Some(on_status));
        app_events_subscribe(app_static(app), APP_EVENT_LATEX_SAVED, Some(on_latex_saved));
        (*app).settings_update(|s| s.latex_on_save = 1);
        THE_DIR.with(|d| *d.borrow_mut() = tmp_dir("test_editor-XXXXXX"));
        preview_state_free(app_static(app));
        SEEN_PATH.with(|s| *s.borrow_mut() = None);
        ANSWER.set(-1);
        spin(20);
        events_clear();
        app
    }
}

fn world_free() {
    let app = THE_APP.get();
    // SAFETY: the app and window of world_new()
    unsafe {
        editor_watch_free(app_static(app));
        editor_set_open_hook(None);
        let tabs = (*app).editors.borrow().clone();
        editor_free_tabs(app_static(app), tabs, 1);
        (*app).editors.borrow_mut().clear();
        (&mut (*app).workspaces)[0].editors.borrow_mut().clear();
        let win = THE_WIN.get();
        THE_WIN.set(null_mut());
        g::gtk_window_destroy(win.cast());
        spin(20);
        editor_watch_free(app_static(app));
        let _ = std::fs::remove_dir_all(dir());
        glib::gobject_ffi::g_object_unref((*app).buffer.ptr().cast());
        preview_state_free(app_static(app));
    }
    THE_APP.set(null_mut());
    events_clear();
}

/// Run the loop until an event is logged (5 s at most), then 20 ms more for
/// any that follow (deferred refreshes come late on a loaded machine)
fn spin_events() {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while events_now().is_empty() && std::time::Instant::now() < end {
        if !crate::support::iterate(false) {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
    spin(20);
}

#[track_caller]
fn events_are(expected: &str) {
    assert_eq!(events_now(), expected);
    events_clear();
}

fn text_of(b: *mut g::GtkTextBuffer) -> String {
    // SAFETY: a buffer
    unsafe {
        let mut s: g::GtkTextIter = std::mem::zeroed();
        let mut e: g::GtkTextIter = std::mem::zeroed();
        g::gtk_text_buffer_get_bounds(b, &mut s, &mut e);
        owned(g::gtk_text_buffer_get_text(b, &s, &e, 1)).unwrap_or_default()
    }
}

#[track_caller]
fn assert_text(b: *mut g::GtkTextBuffer, expected: &str) {
    assert_eq!(text_of(b), expected);
}

fn page_of(nb: *mut GtkWidget, t: *mut EditorTab) -> c_int {
    // SAFETY: a notebook, a tab
    unsafe { g::gtk_notebook_page_num(nb.cast(), (*t).container.ptr()) }
}

fn cursor(t: *mut EditorTab) -> (c_int, c_int) {
    // SAFETY: a tab's buffer
    unsafe {
        let mut it: g::GtkTextIter = std::mem::zeroed();
        g::gtk_text_buffer_get_iter_at_mark((*t).buffer.ptr(), &mut it, g::gtk_text_buffer_get_insert((*t).buffer.ptr()));
        (g::gtk_text_iter_get_line(&it), g::gtk_text_iter_get_line_index(&it))
    }
}

fn set_text(b: *mut g::GtkTextBuffer, text: &str) {
    let c = cstr(text);
    // SAFETY: a buffer
    unsafe { g::gtk_text_buffer_set_text(b, c.as_ptr(), -1) };
}

fn open_file(app: *mut AppData, name: &str, full: &str) {
    let (n, f) = (cstr(name), cstr(full));
    // SAFETY: NULL or the app, C strings
    unsafe { editor_open_file(app_static(app), n.as_ptr(), f.as_ptr()) };
}

fn find_tab(app: *mut AppData, path: Option<&str>) -> *mut EditorTab {
    let c = path.map(cstr);
    // SAFETY: NULL or the app, a path or NULL
    unsafe { crate::support::editor::raw(editor_find_tab(app_static(app), c.as_ref().map_or(std::ptr::null(), |c| c.as_ptr()))) }
}

fn open_dedicated(app: *mut AppData, name: &str, full: Option<&str>, keep: *mut GtkWidget) -> *mut EditorTab {
    let n = cstr(name);
    let f = full.map(cstr);
    // SAFETY: NULL or the app, C strings or NULL, NULL or a widget
    unsafe { crate::support::editor::raw(editor_open_dedicated(app_static(app), n.as_ptr(), f.as_ref().map_or(std::ptr::null(), |c| c.as_ptr()), keep)) }
}

fn open_at_path(app: *mut AppData, path: Option<&str>, line: c_int, index: c_int) -> *mut EditorTab {
    let c = path.map(cstr);
    // SAFETY: NULL or the app, a path or NULL
    unsafe { crate::support::editor::raw(editor_open_at(app_static(app), c.as_ref().map_or(std::ptr::null(), |c| c.as_ptr()), line, index)) }
}

fn last_tab(app: *mut AppData) -> *mut EditorTab {
    // SAFETY: the app's non-empty list
    unsafe { *crate::support::editor::list_ptrs(&(*app).editors).last().unwrap() }
}

fn cur_page(nb: *mut GtkWidget) -> c_int {
    // SAFETY: a notebook
    unsafe { g::gtk_notebook_get_current_page(nb.cast()) }
}

fn set_page(nb: *mut GtkWidget, i: c_int) {
    // SAFETY: a notebook
    unsafe { g::gtk_notebook_set_current_page(nb.cast(), i) };
}

fn visible(w: *mut GtkWidget) -> bool {
    // SAFETY: a widget
    unsafe { g::gtk_widget_get_visible(w) != 0 }
}

fn is_ancestor(w: *mut GtkWidget, of: *mut GtkWidget) -> bool {
    // SAFETY: widgets
    unsafe { g::gtk_widget_is_ancestor(w, of) != 0 }
}

fn focus() -> *mut GtkWidget {
    // SAFETY: the window of the test
    unsafe { g::gtk_root_get_focus(THE_WIN.get().cast()) }
}

fn modified(b: *mut g::GtkTextBuffer) -> bool {
    // SAFETY: a buffer
    unsafe { g::gtk_text_buffer_get_modified(b) != 0 }
}

// ---------------------------------------------------------------------------

fn open() {
    if no_display() {
        return;
    }
    let app = world_new();
    let a = file_in("a.txt", Some("one\ntwo\n"));
    let dos = file_in("dos.txt", Some("x\r\ny"));
    let org = file_in("plan.org", Some("* TODO\n"));
    // SAFETY: the app, its tabs and widgets
    unsafe {
        // A text file: a tab of the preview notebook, current and focused
        open_file(app, "a.txt", &a);
        assert_eq!((*app).editors.borrow().len(), 1);
        let t = crate::support::editor::list_ptrs(&(*app).editors)[0];
        assert_eq!(crate::support::text(&(*t).name).as_deref(), Some("a.txt"));
        assert_eq!(crate::support::text(&(*t).path).as_deref(), Some(a.as_str()));
        assert!((*t).nb.ptr() == (*app).notebook.ptr());
        assert_text((*t).buffer.ptr(), "one\ntwo"); // the final break kept apart
        assert_eq!((*t).final_break.get().map(|c| c.to_str().unwrap()), Some("\n"));
        assert_eq!((*t).line_ending.get().map(|c| c.to_str().unwrap()), Some("Unix (LF)"));
        assert!(!modified((*t).buffer.ptr()));
        assert!(!(*t).is_buffer.get());
        assert_eq!((*t).mode.get(), EDITOR_MODE_NOTEPAD);
        assert_eq!(page_of((*app).notebook.ptr(), t), 1);
        assert_eq!(cur_page((*app).notebook.ptr()), 1);
        assert!(crate::support::editor::raw((*app).last_focused()) == t);
        let (line, index) = cursor(t);
        assert_eq!(line, 0);
        assert_eq!(index, 0);
        assert!((&(*app).workspaces)[0].editors.borrow().is_empty()); // the shown workspace's tabs are the application's
        assert_eq!((&(*app).workspaces)[0].notebook_page.get(), 1);
        assert!(events_now().contains("[chrome]"));
        events_clear();
        // Again: the same tab, made current
        set_page((*app).notebook.ptr(), 0);
        (*app).set_last_focused(None);
        open_file(app, "a.txt", &a);
        assert_eq!((*app).editors.borrow().len(), 1);
        assert_eq!(cur_page((*app).notebook.ptr()), 1);
        assert!(crate::support::editor::raw((*app).last_focused()) == t);
        // CRLF, no final break; an Org file in Org mode
        open_file(app, "dos.txt", &dos);
        let d = find_tab(app, Some(&dos));
        assert!(!d.is_null());
        assert_eq!((*d).line_ending.get().map(|c| c.to_str().unwrap()), Some("Windows (CRLF)"));
        assert_eq!((*d).final_break.get().map(|c| c.to_str().unwrap()), Some(""));
        assert_eq!(page_of((*app).notebook.ptr(), d), 2);
        (*app).default_editor_mode.set(EDITOR_MODE_VIM);
        open_file(app, "plan.org", &org);
        let o = find_tab(app, Some(&org));
        assert_eq!((*o).mode.get(), EDITOR_MODE_ORGMODE);
        (*app).default_editor_mode.set(EDITOR_MODE_NOTEPAD);
        // find_tab: any spelling of the path; none
        let odd = format!("{}/./sub/../a.txt", dir().to_string_lossy());
        assert!(find_tab(app, Some(&odd)) == t);
        assert!(find_tab(app, Some("/nonexistent/a.txt")).is_null());
        assert!(find_tab(app, None).is_null());
        // Missing: said in the viewer
        let gone = path_in("gone.txt");
        open_file(app, "gone.txt", &gone);
        assert_text((*app).buffer.ptr(), "[ Cannot read: gone.txt ]");
        assert_eq!((*app).editors.borrow().len(), 3);
        // Too large: said
        let big = file_in("big.txt", None);
        {
            use std::io::{Seek, SeekFrom, Write};
            let mut f = std::fs::File::create(&big).expect("created");
            assert_eq!(f.seek(SeekFrom::Start(2 * 1024 * 1024)).expect("seek"), 2 * 1024 * 1024);
            f.write_all(b"x").expect("written");
        }
        open_file(app, "big.txt", &big);
        assert_text((*app).buffer.ptr(), "[ big.txt is too large to edit (2097153 bytes, limit 2097152) ]");
        assert_eq!((*app).editors.borrow().len(), 3);
        // Media: the viewer shown on the preview, no tab
        let png = path_in("pic.png");
        write_bytes(&png, b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR");
        g::gtk_widget_set_visible((*app).viewer_box.ptr(), 0);
        events_clear();
        open_file(app, "pic.png", &png);
        assert!(visible((*app).viewer_box.ptr()));
        assert_eq!(cur_page((*app).notebook.ptr()), 0);
        assert_eq!((*app).editors.borrow().len(), 3);
        assert!(events_now().contains("[chrome][rebuilt]"));
        // The preview's kind when it shows the file: an image kind previews a
        // text file, a text kind opens
        let txt = file_in("shown.txt", Some("text\n"));
        shows(app, Some(&txt), FILE_KIND_IMAGE);
        set_page((*app).notebook.ptr(), 1);
        open_file(app, "shown.txt", &txt);
        assert!(find_tab(app, Some(&txt)).is_null());
        assert_eq!(cur_page((*app).notebook.ptr()), 0);
        preview_state_set_detected(app_static(app), FILE_KIND_TEXT, std::ptr::null(), std::ptr::null());
        open_file(app, "shown.txt", &txt);
        assert!(!find_tab(app, Some(&txt)).is_null());
        shows(app, None, FILE_KIND_TEXT);
        // A binary file: refused (a notice); another encoding: converted
        let bin = path_in("data.bin");
        write_bytes(&bin, b"\x00\x01\x02\xff\x00");
        open_file(app, "data.bin", &bin);
        assert!(find_tab(app, Some(&bin)).is_null());
        assert_eq!(notice(app).as_deref(), Some("data.bin is a binary file: previewed, not edited"));
        let latin = path_in("latin.txt");
        write_bytes(&latin, b"caf\xe9\n");
        open_file(app, "latin.txt", &latin);
        let l = find_tab(app, Some(&latin));
        assert!(!l.is_null());
        let lt = text_of((*l).buffer.ptr()); // valid UTF-8: a Rust String
        assert!(lt.starts_with("caf") && lt.len() > 3);
        let n = notice(app).unwrap_or_default();
        assert!(n.contains("latin.txt read as "));
        assert!(n.ends_with(": saving writes UTF-8"));
        // No notebook: nothing
        let nb = (*app).notebook.ptr();
        (*app).notebook.clear();
        (*app).set_last_focused(None);
        let c = file_in("c.txt", Some("c"));
        open_file(app, "c.txt", &c);
        assert!(find_tab(app, Some(&c)).is_null());
        (*app).notebook.set_ptr(nb);
        // Just the limit: opened
        let mut full = String::new();
        while full.len() < 2 * 1024 * 1024 {
            full.push_str("xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx\n");
        }
        assert_eq!(full.len(), 2 * 1024 * 1024);
        let limit = file_in("limit.txt", Some(&full));
        open_file(app, "limit.txt", &limit);
        assert!(!find_tab(app, Some(&limit)).is_null());
    }
    world_free();
}

unsafe fn on_hook(_app: App, name: *const c_char, full: *const c_char, dedicated: c_int) -> c_int {
    // SAFETY: C strings
    let (name, full) = unsafe { (borrowed(name).unwrap_or(""), borrowed(full).unwrap_or("")) };
    let base = base_of(full);
    HOOKED.with(|h| h.borrow_mut().push_str(&format!("[hook {name} {base} {dedicated}]")));
    HOOK_TAKES.get() as c_int
}

fn hooked_now() -> String {
    HOOKED.with(|h| h.borrow().clone())
}

fn hook_and_dedicated() {
    if no_display() {
        return;
    }
    let app = world_new();
    HOOKED.with(|h| h.borrow_mut().clear());
    let a = file_in("a.txt", Some("a\n"));
    let b = file_in("b.txt", Some("b\n"));
    // SAFETY: the app, its tabs and widgets
    unsafe {
        // The hook takes the file: no tab; the focus kept where asked
        editor_set_open_hook(Some(on_hook));
        HOOK_TAKES.set(true);
        let keep = g::gtk_entry_new();
        g::gtk_box_append((*app).viewer_box.ptr().cast(), keep);
        open_file(app, "a.txt", &a);
        assert!((*app).editors.borrow().is_empty());
        assert!(open_dedicated(app, "b.txt", Some(&b), keep).is_null());
        assert_eq!(hooked_now(), "[hook a.txt a.txt 0][hook b.txt b.txt 1]");
        let f = focus();
        assert!(!f.is_null() && (f == keep || is_ancestor(f, keep)));
        assert!((*app).editors.borrow().is_empty());
        // Declined: opened; open: not asked again
        HOOK_TAKES.set(false);
        HOOKED.with(|h| h.borrow_mut().clear());
        open_file(app, "a.txt", &a);
        let ta = find_tab(app, Some(&a));
        assert!(!ta.is_null());
        open_file(app, "a.txt", &a);
        assert_eq!(hooked_now(), "[hook a.txt a.txt 0]");
        editor_set_open_hook(None);
        // Dedicated: opened in the panel, its notebook made and shown; the
        // focus in the tab, or kept
        events_clear();
        let tb = open_dedicated(app, "b.txt", Some(&b), null_mut());
        assert!(!tb.is_null());
        assert!((*tb).nb.ptr() != (*app).notebook.ptr());
        assert!(is_ancestor((*tb).nb.ptr(), (*app).editor_box.ptr()));
        assert!(visible((*app).editor_box.ptr()));
        assert!(crate::support::editor::raw((*app).last_focused()) == tb);
        assert!(open_dedicated(app, "b.txt", None, null_mut()).is_null());
        let gone = path_in("gone.txt");
        assert!(open_dedicated(app, "gone.txt", Some(&gone), null_mut()).is_null());
        // Again from the preview: moved to the panel, the focus kept
        g::gtk_widget_grab_focus(keep);
        (*app).set_last_focused(Some(&crate::support::editor::tab_rc(ta)));
        assert!(open_dedicated(app, "a.txt", Some(&a), keep) == ta);
        assert!((*ta).nb.ptr() == (*tb).nb.ptr());
        let f = focus();
        assert!(!f.is_null() && (f == keep || is_ancestor(f, keep)));
        // Docked back: every tab in the preview; then to the panel again
        (*app).editor_dedicated.set(true);
        events_clear();
        editor_toggle_dedicated(app_static(app));
        assert!((*ta).nb.ptr() == (*app).notebook.ptr());
        assert!((*tb).nb.ptr() == (*app).notebook.ptr());
        assert!(events_now().starts_with("[layout]"));
        assert!(events_now().contains("[rebuilt]"));
        editor_set_dedicated(app_static(app), 1);
        assert!((*ta).nb.ptr() != (*app).notebook.ptr());
        assert!((*tb).nb.ptr() == (*ta).nb.ptr());
        // the tab in front kept in front (each move makes the moved one current)
        set_page((*ta).nb.ptr(), g::gtk_notebook_page_num((*ta).nb.ptr().cast(), (*ta).container.ptr()));
        g::gtk_widget_grab_focus((*ta).view.ptr());
        (*app).set_last_focused(Some(&crate::support::editor::tab_rc(ta)));
        editor_set_dedicated(app_static(app), 0);
        assert!((*ta).nb.ptr() == (*app).notebook.ptr());
        assert_eq!(cur_page((*app).notebook.ptr()), page_of((*app).notebook.ptr(), ta));
        assert!(crate::support::editor::raw((*app).last_focused()) == ta);
        let nb = (*app).notebook.ptr();
        (*app).notebook.clear();
        editor_set_dedicated(app_static(app), 1); // no preview notebook: nothing
        (*app).notebook.set_ptr(nb);
        assert!((*ta).nb.ptr() == (*app).notebook.ptr());
    }
    world_free();
}

fn buffers() {
    if no_display() {
        return;
    }
    let app = world_new();
    // SAFETY: the app, its tabs and widgets
    unsafe {
        // Untitled: the first free number, an extension; no notebook: none
        let u1 = crate::support::editor::raw(editor_open_untitled(app_static(app), (*app).notebook.ptr().cast(), EDITOR_MODE_EMACS));
        assert_eq!(crate::support::text(&(*u1).name).as_deref(), Some("Untitled-1"));
        assert!(!(*u1).path.is_set());
        assert_eq!((*u1).mode.get(), EDITOR_MODE_EMACS);
        assert_eq!((*u1).line_ending.get().map(|c| c.to_str().unwrap()), Some("Unix (LF)"));
        assert_eq!((*u1).final_break.get().map(|c| c.to_str().unwrap()), Some("\n"));
        assert!(!(*u1).is_buffer.get());
        let u2 = crate::support::editor::raw(editor_open_untitled_as(app_static(app), (*app).notebook.ptr().cast(), EDITOR_MODE_NOTEPAD, c".md".as_ptr()));
        assert_eq!(crate::support::text(&(*u2).name).as_deref(), Some("Untitled-1.md"));
        let u3 = crate::support::editor::raw(editor_open_untitled(app_static(app), (*app).notebook.ptr().cast(), EDITOR_MODE_NOTEPAD));
        assert_eq!(crate::support::text(&(*u3).name).as_deref(), Some("Untitled-2"));
        assert!(crate::support::editor::raw(editor_open_untitled(app_static(app), null_mut(), EDITOR_MODE_NOTEPAD)).is_null());
        assert_eq!(page_of((*app).notebook.ptr(), u3), 3);
        assert!(crate::support::editor::raw((*app).last_focused()) == u3);
        // In a notebook of its own; the dedicated panel hidden: shown
        let own = g::gtk_notebook_new();
        g::gtk_box_append((*app).viewer_box.ptr().cast(), own);
        (*app).editor_dedicated.set(true);
        events_clear();
        let u4 = crate::support::editor::raw(editor_open_untitled(app_static(app), own.cast(), EDITOR_MODE_NOTEPAD));
        assert!(crate::support::editor::raw((*app).last_focused()) == u4);
        assert!(visible((*app).editor_box.ptr()));
        assert!(events_now().contains("[rebuilt]"));
        (*app).editor_dedicated.set(false);
        g::gtk_widget_set_visible((*app).editor_box.ptr(), 0);
        (*app).set_last_focused(Some(&crate::support::editor::tab_rc(u3)));
        // A named buffer: once; its mode
        let s = crate::support::editor::raw(editor_open_buffer(app_static(app), c"*scratch*".as_ptr(), EDITOR_MODE_EMACS));
        assert!(!s.is_null());
        assert!((*s).is_buffer.get());
        assert!(!(*s).path.is_set());
        assert_eq!((*s).mode.get(), EDITOR_MODE_EMACS);
        set_page((*app).notebook.ptr(), 0);
        assert!(crate::support::editor::raw(editor_open_buffer(app_static(app), c"*scratch*".as_ptr(), EDITOR_MODE_VIM)) == s);
        assert_eq!(cur_page((*app).notebook.ptr()), page_of((*app).notebook.ptr(), s));
        assert!(crate::support::editor::raw(editor_open_buffer(app_static(app), std::ptr::null(), EDITOR_MODE_EMACS)).is_null());
        let nb = (*app).notebook.ptr();
        (*app).notebook.clear();
        (*app).set_last_focused(None);
        assert!(crate::support::editor::raw(editor_open_buffer(app_static(app), c"*other*".as_ptr(), EDITOR_MODE_EMACS)).is_null());
        (*app).notebook.set_ptr(nb);
        // A file of the configuration folder: a buffer, saved as it changes
        let cfg_dir = borrowed(glib::ffi::g_get_user_config_dir()).unwrap_or("").to_string();
        let cfg = format!("{cfg_dir}/test_editor-notes.txt");
        let _ = std::fs::create_dir_all(&cfg_dir);
        set_contents(&cfg, "note\n");
        open_file(app, "notes.txt", &cfg);
        let n = find_tab(app, Some(&cfg));
        assert!(!n.is_null());
        assert!((*n).is_buffer.get());
        set_text((*n).buffer.ptr(), "changed");
        assert!(!modified((*n).buffer.ptr())); // written at once
        assert_eq!(read(&cfg), "changed\n");
        // save_all_buffers: the buffers with a file written
        (*n).is_buffer.set(false); // (not at once)
        set_text((*n).buffer.ptr(), "later");
        (*n).is_buffer.set(true);
        editor_save_all_buffers(app_static(app));
        assert!(!modified((*n).buffer.ptr()));
        assert_eq!(read(&cfg), "later\n");
        // A new tab while dedicated and the panel hidden: the panel shown, the
        // workspace dedicated too
        (*app).editor_dedicated.set(true);
        (&mut (*app).workspaces)[0].editor_dedicated.set(false);
        g::gtk_widget_set_visible((*app).editor_box.ptr(), 0);
        assert!(!crate::support::editor::raw(editor_open_buffer(app_static(app), c"*new*".as_ptr(), EDITOR_MODE_EMACS)).is_null());
        assert!(visible((*app).editor_box.ptr()));
        assert!((&(*app).workspaces)[0].editor_dedicated.get());
        (*app).editor_dedicated.set(false);
        g::gtk_widget_set_visible((*app).editor_box.ptr(), 0);
        // the handler without a tab
        let _ = std::fs::remove_file(&cfg);
    }
    world_free();
}

fn open_at() {
    if no_display() {
        return;
    }
    let app = world_new();
    let a = file_in("a.txt", Some("first\nsecond é line\nlast\n"));
    // SAFETY: the app, its tabs and widgets
    unsafe {
        // Not open: opened, the cursor placed and focused
        let t = open_at_path(app, Some(&a), 1, 3);
        assert!(!t.is_null());
        let (line, index) = cursor(t);
        assert_eq!(line, 1);
        assert_eq!(index, 3);
        assert!(crate::support::editor::raw((*app).last_focused()) == t);
        // Clamped: the last line, the line's end; negative: the start
        assert!(open_at_path(app, Some(&a), 9, 99) == t);
        assert_eq!(cursor(t), (2, 4));
        open_at_path(app, Some(&a), 1, 99);
        assert_eq!(cursor(t), (1, 14));
        open_at_path(app, Some(&a), -3, -2);
        assert_eq!(cursor(t), (0, 0));
        // Inside "é" (bytes 7 and 8): its start
        open_at_path(app, Some(&a), 1, 8);
        assert_eq!(cursor(t), (1, 7));
        // Already open elsewhere: switched to
        set_page((*app).notebook.ptr(), 0);
        (*app).set_last_focused(None);
        assert!(open_at_path(app, Some(&a), 0, 2) == t);
        assert_eq!(cur_page((*app).notebook.ptr()), 1);
        assert!(crate::support::editor::raw((*app).last_focused()) == t);
        // Missing, a folder, NULL: nothing
        let gone = path_in("gone.txt");
        set_text((*app).buffer.ptr(), "");
        assert!(open_at_path(app, Some(&gone), 0, 0).is_null());
        assert!(open_at_path(app, Some(&dir().to_string_lossy()), 0, 0).is_null());
        assert_text((*app).buffer.ptr(), ""); // not tried: nothing said
        assert!(open_at_path(app, None, 0, 0).is_null());
        // A media file: previewed only
        let png = path_in("pic.png");
        write_bytes(&png, b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR");
        assert!(open_at_path(app, Some(&png), 0, 0).is_null());
        // center_cursor: scrolls a long text to the cursor
        let mut lines = String::new();
        for i in 0..400 {
            lines.push_str(&format!("line {i}\n"));
        }
        let longf = file_in("long.txt", Some(&lines));
        let lt = open_at_path(app, Some(&longf), 300, 0);
        assert!(!lt.is_null());
        let v = g::gtk_scrollable_get_vadjustment((*lt).view.ptr().cast());
        let mut i = 0;
        while i < 100 && g::gtk_adjustment_get_value(v) == 0.0 {
            spin(20);
            i += 1;
        }
        assert!(g::gtk_adjustment_get_value(v) > 0.0);
    }
    world_free();
}

fn views() {
    if no_display() {
        return;
    }
    let app = world_new();
    let a = file_in("a.txt", Some("abc\n"));
    // SAFETY: the app, its tabs and widgets
    unsafe {
        open_file(app, "a.txt", &a);
        let t = find_tab(app, Some(&a));
        // Line numbers toggled
        let numbers = diff_gutter_get_line_numbers((*t).view.ptr());
        editor_toggle_line_numbers(app_static(app), Some(&crate::support::editor::tab_rc(t)));
        assert_eq!(diff_gutter_get_line_numbers((*t).view.ptr()) != 0, numbers == 0);
        (*app).set_last_focused(Some(&crate::support::editor::tab_rc(t)));
        editor_toggle_line_numbers(app_static(app), None); // the current tab
        assert_eq!(diff_gutter_get_line_numbers((*t).view.ptr()), numbers);
        // Split: the preview tab moved to the panel first, a second view of
        // the file in a notebook right of it, alike
        g::gtk_text_view_set_wrap_mode((*t).view.ptr().cast(), g::GTK_WRAP_WORD);
        editor_split_tab(app_static(app), Some(&crate::support::editor::tab_rc(t)), EDITOR_MOVE_RIGHT);
        assert_eq!((*app).editors.borrow().len(), 2);
        let v = last_tab(app);
        assert!((*t).nb.ptr() != (*app).notebook.ptr());
        assert!((*v).buffer.ptr() == (*t).buffer.ptr());
        assert_eq!(crate::support::text(&(*v).path).as_deref(), Some(a.as_str()));
        assert_eq!(crate::support::text(&(*v).name).as_deref(), Some("a.txt"));
        assert!((*v).nb.ptr() != (*t).nb.ptr());
        assert_eq!(g::gtk_text_view_get_wrap_mode((*v).view.ptr().cast()), g::GTK_WRAP_WORD);
        assert_eq!(diff_gutter_get_line_numbers((*v).view.ptr()), diff_gutter_get_line_numbers((*t).view.ptr()));
        let paned = g::gtk_widget_get_parent((*v).nb.ptr());
        assert!(glib::gobject_ffi::g_type_check_instance_is_a(paned.cast(), g::gtk_paned_get_type()) != 0);
        assert!(g::gtk_orientable_get_orientation(paned.cast()) == g::GTK_ORIENTATION_HORIZONTAL);
        assert!(g::gtk_paned_get_end_child(paned.cast()) == (*v).nb.ptr());
        assert!(crate::support::editor::raw((*app).last_focused()) == v);
        // find_tab: the view in use
        assert!(find_tab(app, Some(&a)) == v);
        // Down, left, up
        editor_split_tab(app_static(app), Some(&crate::support::editor::tab_rc(t)), EDITOR_MOVE_DOWN);
        let w = last_tab(app);
        let paned = g::gtk_widget_get_parent((*w).nb.ptr());
        assert!(g::gtk_orientable_get_orientation(paned.cast()) == g::GTK_ORIENTATION_VERTICAL);
        assert!(g::gtk_paned_get_end_child(paned.cast()) == (*w).nb.ptr());
        editor_split_tab(app_static(app), Some(&crate::support::editor::tab_rc(t)), EDITOR_MOVE_LEFT);
        let x = last_tab(app);
        let paned = g::gtk_widget_get_parent((*x).nb.ptr());
        assert!(g::gtk_orientable_get_orientation(paned.cast()) == g::GTK_ORIENTATION_HORIZONTAL);
        assert!(g::gtk_paned_get_start_child(paned.cast()) == (*x).nb.ptr());
        editor_split_tab(app_static(app), Some(&crate::support::editor::tab_rc(t)), EDITOR_MOVE_UP);
        let y = last_tab(app);
        let paned = g::gtk_widget_get_parent((*y).nb.ptr());
        assert!(g::gtk_orientable_get_orientation(paned.cast()) == g::GTK_ORIENTATION_VERTICAL);
        assert!(g::gtk_paned_get_start_child(paned.cast()) == (*y).nb.ptr());
        // The others closed: t focused
        assert_eq!(editor_close_other_views(app_static(app), &crate::support::editor::tab_rc(t)), 4);
        assert_eq!((*app).editors.borrow().len(), 1);
        assert!(crate::support::editor::raw((*app).last_focused()) == t);
        assert_eq!(editor_close_other_views(app_static(app), &crate::support::editor::tab_rc(t)), 0);
        // add_view into a notebook
        let z = crate::support::editor::raw(editor_add_view(app_static(app), &crate::support::editor::tab_rc(t), (*t).nb.ptr().cast()));
        assert!((*z).nb.ptr() == (*t).nb.ptr());
        assert!((*z).buffer.ptr() == (*t).buffer.ptr());
        assert_eq!(editor_close_other_views(app_static(app), &crate::support::editor::tab_rc(z)), 1);
        // No tab given: the current one
        (*app).set_last_focused(Some(&crate::support::editor::tab_rc(z))); // (t closed above)
        editor_split_tab(app_static(app), None, EDITOR_MOVE_RIGHT);
        assert_eq!((*app).editors.borrow().len(), 2);
        assert_eq!(editor_close_other_views(app_static(app), &crate::support::editor::tab_rc(z)), 1);
        (*app).set_last_focused(None);
        let editors = std::mem::take(&mut *(*app).editors.borrow_mut());
        editor_split_tab(app_static(app), None, EDITOR_MOVE_RIGHT);
        *(*app).editors.borrow_mut() = editors;
        assert_eq!((*app).editors.borrow().len(), 1);
        editor_toggle_line_numbers(app_static(app), None);
    }
    world_free();
}

fn current_and_switch() {
    if no_display() {
        return;
    }
    let app = world_new();
    // SAFETY: the app, its tabs and widgets
    unsafe {
        assert!(crate::support::editor::raw(editor_current_tab(app_static(app))).is_null());
        let a = file_in("a.txt", Some("a\n"));
        let b = file_in("b.txt", Some("b\n"));
        open_file(app, "a.txt", &a);
        open_file(app, "b.txt", &b);
        let ta = find_tab(app, Some(&a));
        let tb = find_tab(app, Some(&b));
        // The last focused; a stale one forgotten: the focused view, else the
        // current page, else the first
        (*app).set_last_focused(Some(&crate::support::editor::tab_rc(ta)));
        assert!(crate::support::editor::raw(editor_current_tab(app_static(app))) == ta);
        (*app).set_last_focused(None); // no tab
        g::gtk_widget_grab_focus((*tb).view.ptr());
        assert!(crate::support::editor::raw(editor_current_tab(app_static(app))) == tb);
        assert!(crate::support::editor::raw((*app).last_focused()) == tb);
        (*app).set_last_focused(None);
        let other = g::gtk_entry_new();
        g::gtk_box_append((*app).viewer_box.ptr().cast(), other);
        g::gtk_widget_grab_focus(other);
        set_page((*app).notebook.ptr(), 2);
        (*app).set_last_focused(None);
        assert!(crate::support::editor::raw(editor_current_tab(app_static(app))) == tb); // the preview's page
        set_page((*app).notebook.ptr(), 0);
        (*app).set_last_focused(None);
        g::gtk_widget_grab_focus(other);
        let stale = EditorTab::new_tab();
        (*app).set_last_focused(Some(&stale));
        assert!(crate::support::editor::raw(editor_current_tab(app_static(app))) == ta); // the first
        assert!(crate::support::editor::raw((*app).last_focused()).is_null()); // the stale one forgotten
        // The panel's current page first when shown
        open_dedicated(app, "b.txt", Some(&b), null_mut());
        g::gtk_widget_grab_focus(other);
        set_page((*app).notebook.ptr(), 1);
        (*app).set_last_focused(None);
        assert!(crate::support::editor::raw(editor_current_tab(app_static(app))) == tb);
        // switch-page: the workspace's page, the tab last focused, the status
        // refreshed once
        editor_set_dedicated(app_static(app), 0);
        set_page((*app).notebook.ptr(), 0);
        spin(20);
        (*app).set_last_focused(None);
        events_clear();
        set_page((*app).notebook.ptr(), page_of((*app).notebook.ptr(), tb));
        assert!(crate::support::editor::raw((*app).last_focused()) == tb);
        assert_eq!((&(*app).workspaces)[0].notebook_page.get(), page_of((*app).notebook.ptr(), tb));
        set_page((*app).notebook.ptr(), page_of((*app).notebook.ptr(), ta));
        spin_events();
        assert_eq!(events_now(), "[status]");
        events_clear();
        // Not while a workspace switches
        (*app).switching_ws.set(true);
        set_page((*app).notebook.ptr(), 0);
        assert_eq!((&(*app).workspaces)[0].notebook_page.get(), page_of((*app).notebook.ptr(), ta));
        (*app).switching_ws.set(false);
        set_page((*app).notebook.ptr(), page_of((*app).notebook.ptr(), ta));
        // Back to the preview showing a modified tab's file: written, the
        // preview made stale; paused: not
        shows(app, Some(&a), FILE_KIND_TEXT);
        set_text((*ta).buffer.ptr(), "edited");
        events_clear();
        set_page((*app).notebook.ptr(), 0);
        assert!(!modified((*ta).buffer.ptr()));
        assert_eq!(read(&a), "edited\n");
        assert!(events_now().starts_with("[stale]"));
        set_page((*app).notebook.ptr(), page_of((*app).notebook.ptr(), ta));
        (*ta).preview_paused.set(true);
        (*app).file_dirty.set(true);
        events_clear();
        set_page((*app).notebook.ptr(), 0);
        assert!(!(*app).file_dirty.get());
        assert!(!events_now().contains("[stale]"));
        (*ta).preview_paused.set(false);
        on_editor_switch_page_changed((*app).notebook.ptr().cast(), null_mut(), 0, null_mut());
    }
    world_free();
}

fn close() {
    if no_display() {
        return;
    }
    let app = world_new();
    add_answer_timeout();
    let a = file_in("a.txt", Some("a\n"));
    let b = file_in("b.txt", Some("b\n"));
    let c = file_in("c.txt", Some("c\n"));
    // SAFETY: the app, its tabs and widgets
    unsafe {
        open_file(app, "a.txt", &a);
        open_file(app, "b.txt", &b);
        open_file(app, "c.txt", &c);
        let ta = find_tab(app, Some(&a));
        let tb = find_tab(app, Some(&b));
        // Unmodified: closed without a question
        editor_close_tab(app_static(app), &crate::support::editor::tab_rc(tb));
        assert!(find_tab(app, Some(&b)).is_null());
        assert_eq!(g::gtk_notebook_get_n_pages((*app).notebook.ptr().cast()), 3);
        // Modified: asked; Cancel keeps it, OK closes
        set_text((*ta).buffer.ptr(), "changed");
        assert!(modified((*ta).buffer.ptr()));
        ANSWER.set(0);
        QUIET_STATUS.set(true); // (the status refreshed as the question goes)
        events_clear();
        editor_close_tab(app_static(app), &crate::support::editor::tab_rc(ta));
        events_are("[asked a.txt has unsaved changes. Close anyway?]");
        assert!(find_tab(app, Some(&a)) == ta);
        assert!(!editor_confirm_discard(app_static(app), &crate::support::editor::tab_rc(ta)));
        events_are("[asked a.txt has unsaved changes. Close anyway?]");
        assert_eq!(editor_confirm_discard_workspace(app_static(app), &(*app).editors), 0);
        events_are("[asked a.txt has unsaved changes. Close anyway?]");
        ANSWER.set(1);
        assert_ne!(editor_confirm_discard_workspace(app_static(app), &(*app).editors), 0);
        events_are("[asked a.txt has unsaved changes. Close anyway?]");
        // a second view keeps the changes: no question
        let v = crate::support::editor::raw(editor_add_view(app_static(app), &crate::support::editor::tab_rc(ta), (*app).notebook.ptr().cast()));
        assert!(editor_confirm_discard(app_static(app), &crate::support::editor::tab_rc(ta)));
        let both = std::cell::RefCell::new(vec![crate::support::editor::tab_rc(ta), crate::support::editor::tab_rc(v)]);
        ANSWER.set(0);
        events_clear();
        assert_ne!(editor_confirm_discard_workspace(app_static(app), &both), 0); // the twin keeps them
        events_are("");
        editor_close_tab(app_static(app), &crate::support::editor::tab_rc(v));
        assert!(!events_now().contains("[asked")); // not asked
        events_clear();
        ANSWER.set(1);
        editor_close_tab(app_static(app), &crate::support::editor::tab_rc(ta));
        assert!(find_tab(app, Some(&a)).is_null());
        events_clear();
        // A buffer with a file: written when it closes
        let tc = find_tab(app, Some(&c));
        (*tc).is_buffer.set(true);
        set_text((*tc).buffer.ptr(), "kept"); // (written at once too)
        editor_close_page(app_static(app), page_of((*app).notebook.ptr(), tc));
        assert!(find_tab(app, Some(&c)).is_null());
        assert_eq!(read(&c), "kept\n");
        // The current tab; the preview's file closed: the preview stale
        open_file(app, "b.txt", &b);
        shows(app, Some(&b), FILE_KIND_TEXT);
        (*app).file_dirty.set(true);
        events_clear();
        editor_close_current(app_static(app));
        assert!((*app).editors.borrow().is_empty());
        assert!(!(*app).file_dirty.get());
        assert!(events_now().contains("[stale]"));
        assert_eq!((&(*app).workspaces)[0].notebook_page.get(), 0);
        editor_close_current(app_static(app));
        editor_close_page(app_static(app), 0); // the preview: no tab
        editor_close_page(app_static(app), -1);
        // The panel left empty: hidden
        open_dedicated(app, "b.txt", Some(&b), null_mut());
        assert!(visible((*app).editor_box.ptr()));
        (*app).file_dirty.set(true); // (the preview shows b.txt: made stale)
        events_clear();
        editor_close_tab(app_static(app), &crate::support::editor::tab_rc(find_tab(app, Some(&b))));
        assert!(!(*app).file_dirty.get());
        assert!(events_now().contains("[stale]"));
        assert!(!visible((*app).editor_box.ptr()));
        assert!(g::gtk_widget_get_first_child((*app).editor_box.ptr()).is_null());
        ANSWER.set(-1);
        QUIET_STATUS.set(false);
    }
    world_free();
}

fn workspace() {
    if no_display() {
        return;
    }
    let app = world_new();
    let a = file_in("a.txt", Some("a\n"));
    let b = file_in("b.txt", Some("b\n"));
    // SAFETY: the app, its tabs and widgets
    unsafe {
        open_file(app, "a.txt", &a);
        open_dedicated(app, "b.txt", Some(&b), null_mut());
        let ta = find_tab(app, Some(&a));
        let tb = find_tab(app, Some(&b));
        let panel_nb = (*tb).nb.ptr();
        // Detached: the preview keeps its own page, the panel's content taken
        let editors = crate::support::editor::list_ptrs(&(*app).editors);
        let panel = editor_detach_tabs(app_static(app));
        assert!(!panel.is_null());
        assert!((*app).editors.borrow().is_empty());
        assert!((*app).editor_notebook.ptr().is_null());
        assert_eq!(g::gtk_notebook_get_n_pages((*app).notebook.ptr().cast()), 1);
        assert!(g::gtk_widget_get_first_child((*app).editor_box.ptr()).is_null());
        assert!(is_ancestor(panel_nb, panel) || panel == panel_nb);
        // Attached back
        editor_attach_tabs(app_static(app), editors.iter().map(|&t| crate::support::editor::tab_rc(t)).collect(), panel);
        assert!(crate::support::editor::list_ptrs(&(*app).editors) == editors);
        assert_eq!(page_of((*app).notebook.ptr(), ta), 1);
        assert!(g::gtk_widget_get_first_child((*app).editor_box.ptr()) == panel);
        assert!((*app).editor_notebook.ptr() == panel_nb);
        // Freed: the window's pages gone, the last focused forgotten
        (*app).set_last_focused(Some(&crate::support::editor::tab_rc(ta)));
        let editors = (*app).editors.borrow().clone();
        editor_free_tabs(app_static(app), editors, 1);
        (*app).editors.borrow_mut().clear();
        (&mut (*app).workspaces)[0].editors.borrow_mut().clear();
        assert!(crate::support::editor::raw((*app).last_focused()).is_null());
        assert_eq!(g::gtk_notebook_get_n_pages((*app).notebook.ptr().cast()), 1);
        assert!(g::gtk_widget_get_first_child((*app).editor_box.ptr()).is_null());
    }
    world_free();
}

fn save() {
    if no_display() {
        return;
    }
    let app = world_new();
    add_answer_timeout();
    let a = file_in("a.md", Some("old\r\nline\r\n"));
    let tex = file_in("doc.tex", Some("x\n"));
    let c = file_in("code.c", Some("int x;\n"));
    // SAFETY: the app, its tabs and widgets
    unsafe {
        assert_eq!(editor_save_current(app_static(app)), 0); // no tab
        open_file(app, "a.md", &a);
        spin(30); // (the status refreshed after the switch)
        let t = find_tab(app, Some(&a));
        set_text((*t).buffer.ptr(), "new\nlines");
        shows(app, None, FILE_KIND_TEXT); // (the preview elsewhere)
        events_clear();
        // Written with the file's final break; the preview of
        // a renderable file updated
        assert_ne!(editor_save_current(app_static(app)), 0);
        assert_eq!(read(&a), "new\nlines\r\n"); // the lines as they are, the final break kept
        assert!(!modified((*t).buffer.ptr()));
        events_are("[files][preview a.md a.md raw 0 zoom 1.0 from editor][stale][status]");
        // Shown already: stale only
        assert!(editor_save_current_force(app_static(app)));
        events_are("[files][stale][status]");
        // Focused again, its file shown already: nothing; another file shown:
        // this one shown
        g::gtk_widget_grab_focus((*app).text_view.ptr());
        spin(30);
        events_clear();
        g::gtk_widget_grab_focus((*t).view.ptr());
        events_are("[status]"); // (the status follows the focus)
        g::gtk_widget_grab_focus((*app).text_view.ptr());
        shows(app, Some(&tex), FILE_KIND_TEXT);
        g::gtk_widget_grab_focus((*t).view.ptr());
        events_are("[preview a.md a.md raw 0 zoom 1.0 from editor][stale][status][status]");
        // Paused: no preview
        editor_set_preview_paused(app_static(app), &crate::support::editor::tab_rc(t), true);
        let ca = cstr(&a);
        assert!(editor_preview_paused(app_static(app), Some(ca.to_bytes())));
        assert_ne!(editor_save_current(app_static(app)), 0);
        events_are("[files]");
        events_clear();
        editor_set_preview_paused(app_static(app), &crate::support::editor::tab_rc(t), false); // what was saved meanwhile shown
        events_are("[stale][status]");
        // Changed on disk: asked (Cancel: not written)
        set_contents(&a, "other\n");
        std::thread::sleep(std::time::Duration::from_millis(20));
        set_contents(&a, "other text\n");
        set_text((*t).buffer.ptr(), "mine");
        ANSWER.set(0);
        events_clear();
        assert_eq!(editor_save_current(app_static(app)), 0);
        // (the watch may ask again as it sees the change)
        assert!(events_now().starts_with("[asked File Changed on Disk]"));
        events_clear();
        assert_eq!(read(&a), "other text\n");
        assert!(editor_save_current_force(app_static(app))); // force: written
        assert_eq!(read(&a), "mine\r\n");
        // A LaTeX document: its PDF built, not previewed
        events_clear();
        assert!(!latex_build_exists(app_static(app)));
        open_file(app, "doc.tex", &tex);
        assert!(latex_build_exists(app_static(app))); // its PDF looked for
        spin(30); // (the status refreshed after the switch)
        events_clear();
        assert_ne!(editor_save_current(app_static(app)), 0);
        events_are("[files][latex saved doc.tex]");
        assert_ne!(editor_tab_updates_preview(&crate::support::editor::tab_rc(find_tab(app, Some(&tex)))), 0);
        // Code: no preview update
        open_file(app, "code.c", &c);
        spin(30); // (the status refreshed after the switch)
        let tc = find_tab(app, Some(&c));
        assert_eq!(editor_tab_updates_preview(&crate::support::editor::tab_rc(tc)), 0);
        assert_ne!(editor_tab_updates_preview(&crate::support::editor::tab_rc(t)), 0);
        events_clear();
        assert_ne!(editor_save_current(app_static(app)), 0);
        events_are("[files]"); // (not a .tex file: nothing compiled)
        // Cannot write: a notice
        let gone = dir().join("no").join("where.c").to_string_lossy().into_owned();
        (*tc).path.set(lookin::glib::take(gstr(&gone)).as_deref());
        editor_watch_record(&crate::support::editor::tab_rc(tc));
        set_text((*tc).buffer.ptr(), "int y;");
        events_clear();
        assert!(editor_save_current_force(app_static(app)));
        events_are("[status]"); // (the notice shown)
        assert!(modified((*tc).buffer.ptr()));
        assert!(notice(app).unwrap_or_default().starts_with("Cannot save code.c: "));
        // No path: nothing
        let u = crate::support::editor::raw(editor_open_untitled(app_static(app), (*app).notebook.ptr().cast(), EDITOR_MODE_NOTEPAD));
        spin(30);
        (*app).set_last_focused(Some(&crate::support::editor::tab_rc(u)));
        assert_eq!(editor_save_current(app_static(app)), 0);
        assert_eq!(editor_tab_updates_preview(&crate::support::editor::tab_rc(u)), 0);
        (*u).is_buffer.set(true);
        (*u).path.set(lookin::glib::take(gstr(&a)).as_deref());
        let uname = (*u).name.take();
        (*u).name.set(lookin::glib::take(gstr("buffer.md")).as_deref());
        assert_eq!(editor_tab_updates_preview(&crate::support::editor::tab_rc(u)), 0); // a buffer
        (*u).name.set(uname.as_deref());
        (*u).path.clear();
        (*u).path.clear();
        (*u).is_buffer.set(false);
        // Paused for every tab; for one file's views
        editor_set_all_preview_paused(app_static(app), 1);
        assert!((*tc).preview_paused.get() && (*t).preview_paused.get() && (*u).preview_paused.get());
        editor_set_all_preview_paused(app_static(app), 0);
        assert!(!((*tc).preview_paused.get() || (*t).preview_paused.get()));
        let tv2 = crate::support::editor::raw(editor_add_view(app_static(app), &crate::support::editor::tab_rc(t), (*app).notebook.ptr().cast()));
        editor_set_preview_paused(app_static(app), &crate::support::editor::tab_rc(tv2), true);
        assert!((*t).preview_paused.get());
        assert!(!(*tc).preview_paused.get());
        let cc = cstr(&c);
        assert!(!editor_preview_paused(app_static(app), Some(cc.to_bytes())));
        assert!(!editor_preview_paused(app_static(app), None));
        editor_set_preview_paused(app_static(app), &crate::support::editor::tab_rc(u), false); // no path
        assert!((*t).preview_paused.get());
        // tab_write to another path: written, the watch not moved
        let copy = path_in("copy.md");
        let ccopy = cstr(&copy);
        let mut error: *mut glib::ffi::GError = null_mut();
        assert_ne!(editor_tab_write(&crate::support::editor::tab_rc(t), ccopy.as_ptr(), (&mut error as *mut *mut glib::ffi::GError).cast()), 0);
        assert!(error.is_null());
        assert_eq!(read(&copy), "mine\r\n");
        let cdir = cstr(&dir().to_string_lossy());
        assert_eq!(editor_tab_write(&crate::support::editor::tab_rc(t), cdir.as_ptr(), (&mut error as *mut *mut glib::ffi::GError).cast()), 0); // a folder
        assert!(!error.is_null());
        glib::ffi::g_clear_error(&mut error);
        ANSWER.set(-1);
    }
    world_free();
}

fn modes_and_language() {
    if no_display() {
        return;
    }
    let app = world_new();
    let a = file_in("a.c", Some("int x;\n"));
    // SAFETY: the app, its tabs and widgets
    unsafe {
        open_file(app, "a.c", &a);
        let t = find_tab(app, Some(&a));
        editor_set_tab_mode(app_static(app), &crate::support::editor::tab_rc(t), EDITOR_MODE_EMACS);
        assert_eq!((*t).mode.get(), EDITOR_MODE_EMACS);
        editor_set_tab_mode(app_static(app), &crate::support::editor::tab_rc(t), EDITOR_MODE_VIM);
        assert_eq!((*t).mode.get(), EDITOR_MODE_VIM);
        #[cfg(have_gsv)]
        {
            extern "C" {
                fn gtk_source_buffer_get_language(buffer: *mut c_void) -> *mut c_void;
                fn gtk_source_language_get_id(language: *mut c_void) -> *const c_char;
                fn gtk_source_buffer_get_highlight_syntax(buffer: *mut c_void) -> c_int;
            }
            let buf: *mut c_void = (*t).buffer.ptr().cast();
            let lang = gtk_source_buffer_get_language(buf);
            assert!(!lang.is_null());
            assert_eq!(borrowed(gtk_source_language_get_id(lang)), Some("c"));
            editor_apply_language((*t).buffer.ptr(), c"notes.unknownext".as_ptr());
            assert!(gtk_source_buffer_get_language(buf).is_null());
            assert_eq!(gtk_source_buffer_get_highlight_syntax(buf), 0);
            editor_apply_language((*t).buffer.ptr(), c"x.py".as_ptr());
            assert_ne!(gtk_source_buffer_get_highlight_syntax(buf), 0);
            assert!(borrowed(gtk_source_language_get_id(gtk_source_buffer_get_language(buf)))
                .unwrap_or("")
                .starts_with("python"));
        }
    }
    world_free();
}
