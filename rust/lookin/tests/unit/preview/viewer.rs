//! Unit tests of viewer (rust/lookin/src/preview/viewer.rs and
//! viewer_text.rs) on files of the test: a text file previewed (its text
//! without the final line break, the code font, no wrap, kind and encoding
//! in the preview state), Markdown rendered and raw, binary data as a hex
//! dump, a missing file, a text past PREVIEW_THRESHOLD cut with its header,
//! UTF-16 and Latin-1 converted, the cached preview shown at once when a
//! file comes back, a mailbox's pages stepped with PgDn / PgUp, m switching
//! raw, the scrolling keys and functions, the preview following the
//! explorer's selection (a file, a folder's overview, a placeholder, a row
//! without file: its summary, the Preview tab brought in front), a reload,
//! viewer_explorer_focused(). The worker's end is polled (5 s at most).
//! Needs a display: skipped without one.

use crate::support::display::no_display;
use crate::support::{borrowed, cstr, iterate, owned, setenv, tmp_dir, Suite};
use gtk4::gdk::ffi as gdk;
use gtk4::ffi as g;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use lookin::core::app_events::{app_events_free, app_events_subscribe};
use lookin::core::app_types::AppData;
use lookin::editor::editor_defs::{EDITOR_MODE_NOTEPAD, EDITOR_MODE_VIM};
use lookin::explorer::explorer_row::{explorer_row_insert, ExplorerRow};
use lookin::explorer::explorer_tree::{explorer_tree_get_root, explorer_tree_get_widget, explorer_tree_new,
                                     explorer_tree_select};
use lookin::explorer::fs_watch::monitor_file;
use lookin::preview::preview_state::{preview_state_encoding, preview_state_free, preview_state_kind,
                                     preview_state_name, preview_state_page, preview_state_pages,
                                     preview_state_path, preview_state_raw, preview_state_set_file,
                                     preview_state_set_from_editor, preview_state_set_raw, preview_state_set_zoom,
                                     preview_state_zoom};
use lookin::preview::viewer::{on_selection_changed, on_viewer_key_press, viewer_explorer_focused, viewer_goto,
                              viewer_reload_preview, viewer_scroll_lines, viewer_scroll_page,
                              viewer_show_preview_page};
use lookin::preview::viewer_text::load_file_content;
use lookin::widgets::color_column::{color_column_get, color_column_set, color_column_wrap};
use std::cell::RefCell;
use std::ffi::{c_int, c_uint, c_void};
use std::path::Path;
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "viewer",
    display: true,
    cases: &[("files", files), ("keys", keys), ("selection", selection)],
    ..Suite::BASE
};

/// APP_EVENT_* (src/core/app_events.h)
const APP_EVENT_STATUS_CHANGED: c_int = 1;
const APP_EVENT_LAYOUT_CHANGED: c_int = 3;
const APP_EVENT_CLOSE_TAB: c_int = 10;
/// FILE_KIND_TEXT, FILE_KIND_MARKDOWN (src/core/file_types.h)
const FILE_KIND_TEXT: c_int = 0;
const FILE_KIND_MARKDOWN: c_int = 1;
/// PREVIEW_BYTES, PREVIEW_THRESHOLD (src/core/app_types.h)
const PREVIEW_BYTES: usize = 64 * 1024;
const PREVIEW_THRESHOLD: usize = 512 * 1024;

thread_local! {
    /// The events seen, in order
    static EVENTS: RefCell<String> = const { RefCell::new(String::new()) };
}

fn events() -> String {
    EVENTS.with_borrow(|e| e.clone())
}

fn clear_events() {
    EVENTS.with_borrow_mut(|e| e.clear());
}

unsafe extern "C" fn on_status(_app: *mut AppData) {
    EVENTS.with_borrow_mut(|e| e.push_str("[status]"));
}

unsafe extern "C" fn on_layout(_app: *mut AppData) {
    EVENTS.with_borrow_mut(|e| e.push_str("[layout]"));
}

unsafe extern "C" fn on_close_tab(_app: *mut AppData) {
    EVENTS.with_borrow_mut(|e| e.push_str("[close]"));
}

struct World {
    win: *mut g::GtkWidget,
    view: *mut g::GtkWidget,
    app: *mut AppData,
    dir: String,
}

fn now() -> i64 {
    // SAFETY: a plain GLib call
    unsafe { glib::g_get_monotonic_time() }
}

fn spin(ms: i64) {
    let end = now() + ms * 1000;
    while now() < end {
        if !iterate(false) {
            // SAFETY: a plain GLib call
            unsafe { glib::g_usleep(1000) };
        }
    }
}

/// The reference count of the preview's cancellable, 0 without one
fn job_refs(w: &World) -> u32 {
    // SAFETY: the app; a live cancellable when not NULL
    unsafe {
        let c = (*w.app).preview_cancellable;
        if c.is_null() {
            0
        } else {
            (*(c as *mut gobject::GObject)).ref_count
        }
    }
}

/// The job done: no one but the app holds the preview's cancellable
fn wait_job(w: &World) {
    let end = now() + 5_000_000;
    while now() < end {
        if job_refs(w) <= 1 {
            break;
        }
        if !iterate(false) {
            // SAFETY: a plain GLib call
            unsafe { glib::g_usleep(1000) };
        }
    }
    assert!(job_refs(w) <= 1);
    spin(20);
}

fn world_new() -> World {
    setenv("LANGUAGE", "C");
    clear_events();
    let dir = tmp_dir("test-viewer-XXXXXX").to_str().unwrap().to_string();
    // SAFETY: GTK is started; a zeroed AppData is what g_new0() gave
    let w = unsafe {
        let win = g::gtk_window_new();
        g::gtk_window_set_default_size(win.cast(), 700, 400);
        let view = g::gtk_text_view_new();
        let app: *mut AppData = Box::into_raw(Box::new(std::mem::zeroed()));
        (*app).window = win.cast();
        (*app).text_view = view;
        (*app).buffer = g::gtk_text_view_get_buffer(view.cast());
        let sw = g::gtk_scrolled_window_new();
        g::gtk_widget_set_hexpand(sw, 1);
        g::gtk_widget_set_vexpand(sw, 1);
        g::gtk_scrolled_window_set_child(sw.cast(), view);
        (*app).notebook = g::gtk_notebook_new();
        g::gtk_notebook_append_page((*app).notebook.cast(), color_column_wrap(sw, view),
                                    g::gtk_label_new(c"Preview".as_ptr()));
        (*app).settings.color_column = 80;
        g::gtk_notebook_append_page((*app).notebook.cast(), g::gtk_label_new(c"other".as_ptr()),
                                    g::gtk_label_new(c"Other".as_ptr()));
        (*app).tree = explorer_tree_new();
        (*app).tree_view = explorer_tree_get_widget((*app).tree).cast();
        let tsw = g::gtk_scrolled_window_new();
        g::gtk_widget_set_size_request(tsw, 150, 200);
        g::gtk_scrolled_window_set_child(tsw.cast(), (*app).tree_view.cast());
        let bx = g::gtk_box_new(g::GTK_ORIENTATION_HORIZONTAL, 0);
        g::gtk_box_append(bx.cast(), tsw);
        g::gtk_box_append(bx.cast(), (*app).notebook);
        g::gtk_window_set_child(win.cast(), bx);
        g::gtk_window_present(win.cast());
        app_events_subscribe(app, APP_EVENT_STATUS_CHANGED, Some(on_status));
        app_events_subscribe(app, APP_EVENT_LAYOUT_CHANGED, Some(on_layout));
        app_events_subscribe(app, APP_EVENT_CLOSE_TAB, Some(on_close_tab));
        let handler = std::mem::transmute::<unsafe extern "C" fn(*mut c_void, *mut c_void), unsafe extern "C" fn()>(
            on_selection_changed,
        );
        (*app).selection_changed_id = gobject::g_signal_connect_data((*app).tree.cast(),
                                                                     c"selection-changed".as_ptr(), Some(handler),
                                                                     app.cast(), None, 0);
        World { win, view, app, dir }
    };
    spin(50);
    w
}

fn world_free(w: World) {
    // SAFETY: the world's app and window
    unsafe {
        gobject::g_signal_handler_disconnect((*w.app).tree.cast(), (*w.app).selection_changed_id);
        if !(*w.app).preview_cancellable.is_null() {
            gtk4::gio::ffi::g_cancellable_cancel((*w.app).preview_cancellable.cast());
            wait_job(&w);
            gobject::g_object_unref((*w.app).preview_cancellable.cast());
            (*w.app).preview_cancellable = null_mut();
        }
    }
    spin(80); // a pending selection's frame wait
    // SAFETY: as above
    unsafe {
        monitor_file(w.app, null());
        g::gtk_window_destroy(w.win.cast());
    }
    spin(30);
    // SAFETY: as above; the AppData kept: a watch's source may still hold it
    unsafe {
        gobject::g_object_unref((*w.app).tree.cast());
        preview_state_free(w.app);
        app_events_free(w.app);
    }
    let _ = std::process::Command::new("chmod").args(["-R", "u+rwx", &w.dir]).status();
    let _ = std::process::Command::new("rm").args(["-rf", &w.dir]).status();
}

fn make(w: &World, name: &str, data: &[u8]) -> String {
    let path = format!("{}/{}", w.dir, name);
    std::fs::write(&path, data).unwrap();
    path
}

fn iter() -> g::GtkTextIter {
    // SAFETY: a plain structure, filled by GTK before use
    unsafe { std::mem::zeroed() }
}

fn buffer(w: &World) -> *mut g::GtkTextBuffer {
    // SAFETY: the app
    unsafe { (*w.app).buffer }
}

fn text_of(w: &World) -> String {
    let (mut a, mut b) = (iter(), iter());
    // SAFETY: a live buffer; the text handed over
    unsafe {
        g::gtk_text_buffer_get_bounds(buffer(w), &mut a, &mut b);
        owned(g::gtk_text_buffer_get_slice(buffer(w), &a, &b, 1)).unwrap()
    }
}

fn set_text(w: &World, t: &str) {
    let c = cstr(t);
    // SAFETY: a live buffer
    unsafe { g::gtk_text_buffer_set_text(buffer(w), c.as_ptr(), -1) };
}

fn basename(path: &str) -> String {
    Path::new(path).file_name().unwrap().to_str().unwrap().to_string()
}

fn load_content(w: &World, path: &str) {
    let (n, p) = (cstr(&basename(path)), cstr(path));
    // SAFETY: the app; two strings
    unsafe { load_file_content(w.app, n.as_ptr(), p.as_ptr()) };
}

fn set_file(w: &World, path: &str, name: Option<&str>) {
    let p = cstr(path);
    let n = name.map(cstr);
    // SAFETY: the app; strings or NULL
    unsafe { preview_state_set_file(w.app, p.as_ptr(), n.as_ref().map_or(null(), |c| c.as_ptr())) };
}

fn load(w: &World, path: &str) {
    load_content(w, path);
    set_file(w, path, Some(&basename(path)));
    wait_job(w);
}

fn assert_text(w: &World, want: &str) {
    assert_eq!(text_of(w), want);
}

fn has_tag(w: &World, text: &str, tag: &str) -> bool {
    let t = text_of(w);
    let Some(at) = t.find(text) else {
        return false;
    };
    let offset = t[..at].chars().count() as c_int;
    let name = cstr(tag);
    let mut it = iter();
    // SAFETY: a live buffer
    unsafe {
        g::gtk_text_buffer_get_iter_at_offset(buffer(w), &mut it, offset);
        let tt = g::gtk_text_tag_table_lookup(g::gtk_text_buffer_get_tag_table(buffer(w)), name.as_ptr());
        !tt.is_null() && g::gtk_text_iter_has_tag(&it, tt) != 0
    }
}

fn kind(w: &World) -> c_int {
    // SAFETY: the app
    unsafe { preview_state_kind(w.app) }
}

fn encoding(w: &World) -> Option<String> {
    // SAFETY: the app; a string of the state
    unsafe { borrowed(preview_state_encoding(w.app)).map(str::to_string) }
}

fn monospace(w: &World) -> bool {
    // SAFETY: a live view
    unsafe { g::gtk_text_view_get_monospace(w.view.cast()) != 0 }
}

fn wrap_mode(w: &World) -> c_int {
    // SAFETY: a live view
    unsafe { g::gtk_text_view_get_wrap_mode(w.view.cast()) }
}

fn set_raw(w: &World, raw: bool) {
    // SAFETY: the app
    unsafe { preview_state_set_raw(w.app, raw as _) };
}

fn raw(w: &World) -> bool {
    // SAFETY: the app
    unsafe { preview_state_raw(w.app) != 0 }
}

fn reload(w: &World) {
    // SAFETY: the app
    unsafe { viewer_reload_preview(w.app) };
}

fn files() {
    if no_display() {
        return;
    }
    let w = world_new();
    // Text: without its final line break, the code font, no wrap
    let a = make(&w, "a.txt", b"hello\nworld\n");
    load(&w, &a);
    assert_text(&w, "hello\nworld");
    assert_eq!(kind(&w), FILE_KIND_TEXT);
    assert_eq!(encoding(&w).as_deref(), Some("UTF-8"));
    assert!(monospace(&w));
    assert_eq!(wrap_mode(&w), g::GTK_WRAP_NONE);
    // Markdown rendered, then raw
    let md = make(&w, "doc.md", b"# Title\n\nSome *text*.\n");
    load(&w, &md);
    let t = text_of(&w);
    assert!(t.contains("Title"));
    assert!(!t.contains("# Title"));
    assert!(!t.contains("*text*"));
    assert!(has_tag(&w, "Title", "md_h1"));
    assert_eq!(kind(&w), FILE_KIND_MARKDOWN);
    assert!(!monospace(&w));
    assert_eq!(wrap_mode(&w), g::GTK_WRAP_WORD_CHAR);
    set_raw(&w, true);
    load(&w, &md);
    assert_text(&w, "# Title\n\nSome *text*.");
    set_raw(&w, false);
    // Binary data: a hex dump
    let bin = make(&w, "data.bin", b"\x01\x02\x03\x00\xff binary");
    load(&w, &bin);
    assert!(text_of(&w).contains("01 02 03 00 ff"));
    // Code (a shebang of no known language too) gets the colour column, plain text not
    // SAFETY: a live view
    unsafe { color_column_set(w.view, 0) };
    let plain = make(&w, "plain", b"hi there\n");
    load(&w, &plain);
    // SAFETY: a live view
    assert_eq!(unsafe { color_column_get(w.view) }, 0);
    let tool = make(&w, "tool", b"#!/opt/zork-interp\nhi there\n");
    load(&w, &tool);
    // SAFETY: a live view
    assert_eq!(unsafe { color_column_get(w.view) }, 80);
    // Big binary data: its first PREVIEW_BYTES dumped
    let bigbin_data: Vec<u8> = (0..100000).map(|i: i32| if i % 7 == 0 { 0 } else { (0xf0 + i % 9) as u8 }).collect();
    let bigbin = make(&w, "big.bin", &bigbin_data);
    load(&w, &bigbin);
    assert!(text_of(&w).contains("Showing the first 65.5")); // then a no-break space, "kB"
    // Missing
    let missing = format!("{}/missing.txt", w.dir);
    load(&w, &missing);
    assert_text(&w, "[ Cannot read: missing.txt ]");
    // Past PREVIEW_THRESHOLD: cut, with its header
    let mut big = String::new();
    let mut i = 0;
    while big.len() < PREVIEW_THRESHOLD + 1000 {
        big.push_str(&format!("line {i}\n"));
        i += 1;
    }
    let bp = make(&w, "big.txt", big.as_bytes());
    let size =
        format!("[ PREVIEW ] big.txt ({} bytes total)\nLarge file: {} bytes shown, ", big.len(), PREVIEW_BYTES);
    load(&w, &bp);
    let t = text_of(&w);
    assert!(t.starts_with(&size), "{:?}", &t[..t.len().min(200)]);
    assert!(t.contains("\nline 0\nline 1\n"));
    assert!(!t.contains("line 60000\n"));
    // UTF-16 and Latin-1: converted
    let u16 = make(&w, "u16.txt", b"\xff\xfeh\0i\0\n\0");
    load(&w, &u16);
    assert_text(&w, "hi");
    assert_ne!(encoding(&w).as_deref(), Some("UTF-8"));
    let lat = make(&w, "lat.txt", b"caf\xe9 cr\xe8me br\xfbl\xe9e\n");
    load(&w, &lat);
    assert_text(&w, "café crème brûlée");
    assert_eq!(encoding(&w).as_deref(), Some("Windows-1252"));
    let bom = make(&w, "bom.txt", b"\xef\xbb\xbfwith bom\n");
    load(&w, &bom);
    assert_eq!(encoding(&w).as_deref(), Some("UTF-8 BOM"));
    // Back to a file seen before: its cached preview drawn at once
    load_content(&w, &a);
    assert_text(&w, "hello\nworld");
    wait_job(&w);
    // A file shown again after a change: read again
    set_file(&w, &a, Some("a.txt"));
    std::fs::write(&a, "changed\n").unwrap();
    reload(&w);
    wait_job(&w);
    assert_text(&w, "changed");
    // The state without a name: reloaded under the file's own
    set_file(&w, &md, None);
    reload(&w);
    wait_job(&w);
    let t = text_of(&w);
    assert!(t.contains("Title"));
    assert!(!t.contains("# Title"));
    world_free(w);
}

fn key(w: &World, keyval: c_int, mods: gdk::GdkModifierType) -> bool {
    // SAFETY: the app; no controller (unused)
    unsafe { on_viewer_key_press(null_mut(), keyval as c_uint, 0, mods, w.app.cast()) != 0 }
}

fn page(w: &World) -> c_uint {
    // SAFETY: the app
    unsafe { preview_state_page(w.app) }
}

fn keys() {
    if no_display() {
        return;
    }
    let w = world_new();
    // A mailbox: its pages stepped with PgDn / PgUp
    let data = std::fs::read("tests/fixtures/mail/mboxcl.mbox").expect("the mbox fixture");
    let mbox = make(&w, "box.mbox", &data);
    load(&w, &mbox);
    // SAFETY: the app
    let pages = unsafe { preview_state_pages(w.app) };
    if pages > 0 {
        assert_eq!(page(&w), 0);
        assert!(key(&w, gdk::GDK_KEY_Page_Down, 0));
        wait_job(&w);
        assert_eq!(page(&w), 1);
        assert!(key(&w, gdk::GDK_KEY_Page_Up, 0));
        wait_job(&w);
        assert_eq!(page(&w), 0);
        assert!(key(&w, gdk::GDK_KEY_Page_Up, 0)); // at the first: stays
        assert_eq!(page(&w), 0);
        // Raw: PgDn scrolls the text, the page stays
        assert!(key(&w, gdk::GDK_KEY_m, 0));
        wait_job(&w);
        assert!(key(&w, gdk::GDK_KEY_Page_Down, 0));
        wait_job(&w);
        assert_eq!(page(&w), 0);
        assert!(key(&w, gdk::GDK_KEY_m, 0));
        wait_job(&w);
    }
    // m: raw and back, the layout told
    let md = make(&w, "doc.md", b"# Title\n");
    load(&w, &md);
    clear_events();
    assert!(key(&w, gdk::GDK_KEY_m, 0));
    assert!(raw(&w));
    wait_job(&w);
    assert_text(&w, "# Title");
    assert!(events().contains("[layout]"));
    assert!(key(&w, gdk::GDK_KEY_m, 0));
    assert!(!raw(&w));
    wait_job(&w);
    // Not on plain text
    let a = make(&w, "a.txt", b"a\n");
    load(&w, &a);
    assert!(!key(&w, gdk::GDK_KEY_m, 0));
    assert!(!raw(&w));
    // Scrolling: the keys and the functions
    let mut lines = String::new();
    for i in 0..400 {
        lines.push_str(&format!("row {i}\n"));
    }
    let lp = make(&w, "long.txt", lines.as_bytes());
    load(&w, &lp);
    spin(100);
    // SAFETY: a live view
    let v = unsafe { g::gtk_scrollable_get_vadjustment(w.view.cast()) };
    let value = || {
        // SAFETY: a live adjustment
        unsafe { g::gtk_adjustment_get_value(v) }
    };
    let upper = || {
        // SAFETY: a live adjustment
        unsafe { g::gtk_adjustment_get_upper(v) }
    };
    assert_eq!(value(), 0.0);
    // SAFETY: the app
    unsafe { viewer_scroll_lines(w.app, 3) };
    let three = value();
    assert!(three > 0.0);
    // SAFETY: the app
    unsafe { viewer_scroll_lines(w.app, -3) };
    assert_eq!(value(), 0.0);
    // SAFETY: the app
    unsafe { viewer_scroll_page(w.app, 1) };
    // SAFETY: a live adjustment
    assert_eq!(value(), unsafe { g::gtk_adjustment_get_page_size(v) });
    // SAFETY: the app
    unsafe { viewer_scroll_page(w.app, -1) };
    assert_eq!(value(), 0.0);
    assert!(key(&w, gdk::GDK_KEY_Down, 0));
    assert_eq!(value(), three / 3.0);
    assert!(key(&w, gdk::GDK_KEY_Up, 0));
    assert_eq!(value(), 0.0);
    // SAFETY: the app
    unsafe { viewer_goto(w.app, 0) };
    let cap = now() + 3_000_000; // the view validates its lines as it goes
    while value() < upper() / 2.0 && now() < cap {
        spin(10);
    }
    assert!(value() >= upper() / 2.0);
    spin(200);
    // SAFETY: the app
    unsafe { viewer_goto(w.app, 1) };
    let cap = now() + 3_000_000;
    while value() > 20.0 && now() < cap {
        spin(10);
    }
    assert!(value() <= 20.0); // its first line in view (under the padding)
    // End: the last line; Home: the first
    assert!(key(&w, gdk::GDK_KEY_End, 0));
    let cap = now() + 3_000_000;
    while value() < upper() / 2.0 && now() < cap {
        spin(10);
    }
    assert!(value() >= upper() / 2.0);
    spin(200);
    assert!(key(&w, gdk::GDK_KEY_Home, 0));
    let cap = now() + 3_000_000;
    while value() > 20.0 && now() < cap {
        spin(10);
    }
    assert!(value() <= 20.0);
    // Vim keys: Ctrl+W c closes the tab
    // SAFETY: the app
    unsafe { (*w.app).default_editor_mode = EDITOR_MODE_VIM };
    clear_events();
    assert!(key(&w, gdk::GDK_KEY_w, gdk::GDK_CONTROL_MASK));
    assert!(key(&w, gdk::GDK_KEY_c, 0));
    assert_eq!(events(), "[close]");
    // SAFETY: the app
    unsafe { (*w.app).default_editor_mode = EDITOR_MODE_NOTEPAD };
    // Left / Right: the text view's own
    assert!(!key(&w, gdk::GDK_KEY_Left, 0));
    // An unknown key: not the viewer's
    assert!(!key(&w, gdk::GDK_KEY_y, 0));
    world_free(w);
}

fn add_row(w: &World, pos: c_uint, container: bool, type_: &str, name: &str, path: &str) -> *mut ExplorerRow {
    let (t, n, p) = (cstr(type_), cstr(name), cstr(path));
    // SAFETY: the tree's root; strings
    unsafe {
        explorer_row_insert(explorer_tree_get_root((*w.app).tree), pos, container as _, t.as_ptr(), n.as_ptr(),
                            n.as_ptr(), p.as_ptr())
    }
}

fn select(w: &World, row: *mut ExplorerRow) -> bool {
    // SAFETY: the tree and one of its rows
    unsafe { explorer_tree_select((*w.app).tree, row) != 0 }
}

/// Select row, then wait for the explorer's frame and the preview's job
fn select_row_now(w: &World, row: *mut ExplorerRow) {
    assert!(select(w, row));
    spin(300); // the explorer's frame (50 ms at most), under load too
    wait_job(w);
}

fn current_page(w: &World) -> c_int {
    // SAFETY: a live notebook
    unsafe { g::gtk_notebook_get_current_page((*w.app).notebook.cast()) }
}

fn set_page(w: &World, n: c_int) {
    // SAFETY: a live notebook
    unsafe { g::gtk_notebook_set_current_page((*w.app).notebook.cast(), n) };
}

fn state_path(w: &World) -> Option<String> {
    // SAFETY: the app; a string of the state
    unsafe { borrowed(preview_state_path(w.app)).map(str::to_string) }
}

fn state_name(w: &World) -> Option<String> {
    // SAFETY: the app; a string of the state
    unsafe { borrowed(preview_state_name(w.app)).map(str::to_string) }
}

fn selection() {
    if no_display() {
        return;
    }
    let w = world_new();
    let a = make(&w, "a.txt", b"alpha\n");
    let b = make(&w, "b.txt", b"beta\n");
    let sub = format!("{}/sub", w.dir);
    std::fs::create_dir(&sub).unwrap();
    let ra = add_row(&w, 0, false, "file", "a.txt", &a);
    let rb = add_row(&w, 1, false, "file", "b.txt", &b);
    let rs = add_row(&w, 2, true, "dir", "sub", &sub);
    let rp = add_row(&w, 3, false, "-", "(empty)", "");
    let rh = add_row(&w, 4, false, "container_hint", "No containers", "docker");
    let rn = add_row(&w, 5, false, "note", "My note", &a);
    // A file: previewed, the Preview tab in front, the file watched
    set_page(&w, 1);
    clear_events();
    select_row_now(&w, ra);
    assert_text(&w, "alpha");
    assert_eq!(state_path(&w).as_deref(), Some(a.as_str()));
    assert_eq!(state_name(&w).as_deref(), Some("a.txt"));
    assert_eq!(current_page(&w), 0);
    // the status again once the content gave the file's type
    assert_eq!(events(), "[layout][status][status]");
    // Another: raw and zoom reset for another name
    set_raw(&w, true);
    // SAFETY: the app
    unsafe { preview_state_set_zoom(w.app, 2.0) };
    select_row_now(&w, rb);
    assert_text(&w, "beta");
    assert!(!raw(&w));
    // SAFETY: the app
    assert_eq!(unsafe { preview_state_zoom(w.app) }, 1.0);
    // Two rows in a row: only the last one previewed
    select(&w, ra);
    select(&w, rb);
    spin(300);
    wait_job(&w);
    assert_text(&w, "beta");
    // A folder: its overview, no file in the state
    select_row_now(&w, rs);
    let t = text_of(&w);
    assert!(t.contains("sub\n"));
    assert!(t.contains("(empty)"));
    assert!(state_path(&w).is_none());
    // Reloaded: the overview again
    set_text(&w, "");
    reload(&w);
    wait_job(&w);
    assert!(text_of(&w).contains("sub\n"));
    // A placeholder: nothing previewed, the status told
    set_text(&w, "kept");
    clear_events();
    select_row_now(&w, rp);
    assert_text(&w, "kept");
    assert_eq!(events(), "[status]");
    // A row without a file: its summary, no file in the state
    select_row_now(&w, rh);
    assert_text(&w, "No containers\n");
    assert!(monospace(&w));
    assert!(state_path(&w).is_none());
    // A note: its kind from its file's name
    select_row_now(&w, rn);
    assert_text(&w, "alpha");
    assert_eq!(state_name(&w).as_deref(), Some("a.txt"));
    // The same row again, unchanged: not read again
    set_text(&w, "same");
    select_row_now(&w, rb);
    select_row_now(&w, rb);
    assert_text(&w, "beta");
    // Shown from the editor: the explorer's row comes back when it has the
    // focus, the page in front left alone
    let c = make(&w, "c.txt", b"gamma\n");
    load(&w, &c);
    assert_text(&w, "gamma");
    // SAFETY: the app
    unsafe { preview_state_set_from_editor(w.app) };
    set_page(&w, 1);
    // SAFETY: the app
    unsafe { viewer_explorer_focused(w.app) };
    wait_job(&w);
    assert_text(&w, "beta");
    assert_eq!(current_page(&w), 1);
    // SAFETY: the app, then NULL
    unsafe { viewer_show_preview_page(w.app) };
    assert_eq!(current_page(&w), 0);
    // SAFETY: NULL is allowed
    unsafe { viewer_show_preview_page(null_mut()) };
    // Not from the editor: nothing
    set_text(&w, "left");
    // SAFETY: the app
    unsafe { viewer_explorer_focused(w.app) };
    wait_job(&w);
    assert_text(&w, "left");
    world_free(w);
}
