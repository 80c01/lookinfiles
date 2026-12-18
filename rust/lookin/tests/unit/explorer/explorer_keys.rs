//! Unit tests of explorer_keys (rust/lookin/src/explorer/explorer_keys.rs)
//! on a folder of the test in the files view: the navigation keys of the
//! modes (down, into a folder and out, C-l's turns, a prefix and the key
//! after it), the view's keys (hidden files, sort, parent, Ctrl+Enter,
//! history, new file / rename / trash / bookmark dialogs, undo, disk usage
//! and deep search of the selected folder, the dedicated editor, e on a
//! text file only), the preview's (play and a video's seek: the real
//! audio and video players, raw, zoom: the real preview_state), help,
//! fullscreen, the key after the game mode's unlock, the other views' keys;
//! the search bar opened, its text and n / N (the real search). The window
//! manager's fullscreen is replaced (the hooks test_hooks::WINDOW_*); the
//! files opened are seen by the editor's open hook.
//! Needs a display: skipped without one.

use crate::support::display::no_display;
use crate::support::{borrowed, cstr, iterate, setenv, tmp_dir, Suite};
use gtk4::ffi as g;
use gtk4::gdk::ffi as gdk;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use lookin::chrome::help::create_help_panel;
use lookin::core::app_events::{app_events_subscribe, app_notice_get, APP_EVENT_CLOSE_TAB,
                               APP_EVENT_FOCUS_NEXT_PANEL, APP_EVENT_LAYOUT_CHANGED, APP_EVENT_STATUS_CHANGED};
use lookin::core::app_types::AppData;
use lookin::editor::editor::editor_set_open_hook;
use lookin::explorer::bookmarks::{bookmarks_add_fixed_at, bookmarks_init};
use lookin::explorer::explorer_keys::on_tree_key_press;
use lookin::explorer::explorer_row::{explorer_row_child, explorer_row_n_children, ExplorerRow};
use lookin::explorer::explorer_tree::{explorer_tree_get_root, explorer_tree_get_widget, explorer_tree_is_expanded,
                                      explorer_tree_new};
use lookin::explorer::file_list::on_tree_row_toggled;
use lookin::explorer::file_list_nav::reload_directory;
use lookin::explorer::file_moves::file_moves_rename;
use lookin::explorer::tree_nav::{explorer_set_view, select_row, tree_nav_selected};
use lookin::media::audio::{audio_preview_free, audio_preview_init, render_audio_preview};
use lookin::media::video::{render_video_preview, video_preview_free, video_preview_init, video_preview_stop};
use lookin::notes::notes::notes_init;
use lookin::preview::preview_state::{preview_state_free, preview_state_raw, preview_state_set_detected,
                                     preview_state_set_file, preview_state_set_raw, preview_state_zoom};
use lookin::search::search::{hide_search, search_bar_new, search_init};
use lookin::test_hooks::{WINDOW_FULLSCREEN, WINDOW_IS_FULLSCREEN, WINDOW_UNFULLSCREEN};
use lookin::widgets::dialog::{app_dialog_get_type, app_dialog_response, app_dialog_window_overlay_new};
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int, c_uint, c_void, CString};
use std::ptr::{null, null_mut};
use lookin::core::app_events::APP_EVENT_PREVIEW_STALE;

pub const SUITE: Suite = Suite {
    name: "explorer_keys",
    display: true,
    cases: &[
        ("navigation", navigation),
        ("view_keys", view_keys),
        ("preview_keys", preview_keys),
        ("unlock_and_views", unlock_and_views),
    ],
    init: Some(init),
    fini: Some(fini),
    ..Suite::BASE
};

// SidebarView of app_types.h
const SIDEBAR_VIEW_FILES: c_int = 0;
const SIDEBAR_VIEW_BOOKMARKS: c_int = 1;
const SIDEBAR_VIEW_NOTES: c_int = 2;
const SIDEBAR_VIEW_REMOTE: c_int = 3;
// EditorMode of app_types.h
const EDITOR_MODE_NOTEPAD: c_int = 0;
const EDITOR_MODE_VIM: c_int = 1;
const EDITOR_MODE_EMACS: c_int = 2;
// NavPrefix of explorer/nav_keys.h
const NAV_PREFIX_CTRL_W: c_int = 3;
// FileKind of core/file_types.h
const FILE_KIND_TEXT: c_int = 0;
const FILE_KIND_MARKDOWN: c_int = 1;
const FILE_KIND_IMAGE: c_int = 4;
const FILE_KIND_VIDEO: c_int = 6;
const FILE_KIND_AUDIO: c_int = 7;
const FILE_KIND_BINARY: c_int = 8;
// AppEvent of core/app_events.h
// AppResponse of widgets/dialog.h
const APP_RESPONSE_CANCEL: c_int = -6;

const SHIFT: c_uint = gdk::GDK_SHIFT_MASK;
const CTRL: c_uint = gdk::GDK_CONTROL_MASK;
const ALT: c_uint = gdk::GDK_ALT_MASK;

type Row = *mut ExplorerRow;
type W = *mut g::GtkWidget;

thread_local! {
    static CALLS: RefCell<String> = const { RefCell::new(String::new()) };
    /// the folder of the test
    static ROOT: RefCell<String> = const { RefCell::new(String::new()) };
    static FULLSCREEN: Cell<bool> = const { Cell::new(false) };
    static APP: Cell<*mut AppData> = const { Cell::new(null_mut()) };
    static WIN: Cell<W> = const { Cell::new(null_mut()) };
    /// the explorer's search bar (search.h, real)
    static SEARCH_BAR: Cell<W> = const { Cell::new(null_mut()) };
    /// In the side panel, the focus first given to a decoy: key() then
    /// tells whether the editor gave it back to the tree (C-o keeps the
    /// focus) or left it ("focus": the editor takes it)
    static DECOY: Cell<W> = const { Cell::new(null_mut()) };
    static SIDE_OPEN: Cell<bool> = const { Cell::new(false) };
    static MEDIA_STACK: Cell<W> = const { Cell::new(null_mut()) };
}

fn init() {
    setenv("LANGUAGE", "C");
    let root = tmp_dir("explorer_keys-XXXXXX").to_str().unwrap().to_string();
    setenv("HOME", &root);
    let data = format!("{root}/.data");
    setenv("XDG_DATA_HOME", &data);
    setenv("XDG_CONFIG_HOME", &data);
    setenv("PATH", "/usr/bin:/bin");
    ROOT.set(root);
    write_file("a.txt", b"text\n");
    write_file("b.md", b"# b\n");
    write_file("pic.png", b"\x89PNG\r\n\x1a\n");
    write_file("movie.mp4", b"m");
    write_file("song.mp3", b"ID3");
    write_file(".hidden.txt", b"h\n");
    for i in 0..14 {
        write_file(&format!("f{i:02}.txt"), b"f\n");
    }
    write_file("sub/s.txt", b"s\n");
    write_file("sub/deep/d.txt", b"d\n");
    write_file("other/o.txt", b"o\n");
    // An empty archive
    let mut empty_zip = [0u8; 22];
    empty_zip[..4].copy_from_slice(b"PK\x05\x06");
    let _ = std::fs::write(at("arch.zip"), empty_zip);
    WINDOW_FULLSCREEN.set(Some(fake_fullscreen));
    WINDOW_UNFULLSCREEN.set(Some(fake_unfullscreen));
    WINDOW_IS_FULLSCREEN.set(Some(fake_is_fullscreen));
}

fn fini() {
    WINDOW_FULLSCREEN.set(None);
    WINDOW_UNFULLSCREEN.set(None);
    WINDOW_IS_FULLSCREEN.set(None);
    let root = ROOT.with_borrow(String::clone);
    let _ = std::process::Command::new("rm").args(["-rf", &root]).status();
}

unsafe fn fake_fullscreen(_w: *mut c_void) {
    calls_push("[fullscreen]");
    FULLSCREEN.set(true);
}

unsafe fn fake_unfullscreen(_w: *mut c_void) {
    calls_push("[unfullscreen]");
    FULLSCREEN.set(false);
}

unsafe fn fake_is_fullscreen(_w: *mut c_void) -> i32 {
    FULLSCREEN.get() as i32
}

fn calls() -> String {
    CALLS.with_borrow(String::clone)
}

fn calls_push(s: &str) {
    CALLS.with_borrow_mut(|c| c.push_str(s));
}

fn calls_clear() {
    CALLS.with_borrow_mut(String::clear);
}

fn app() -> *mut AppData {
    APP.get()
}

fn root() -> String {
    ROOT.with_borrow(String::clone)
}

fn at(r: &str) -> String {
    if r.is_empty() { root() } else { format!("{}/{r}", root()) }
}

/// The editor's open hook (a file without a tab): the file opened, as a
/// page of its own
unsafe extern "C" fn on_open(_app: *mut AppData, name: *const c_char, _full: *const c_char,
                             dedicated: glib::gboolean) -> glib::gboolean {
    // SAFETY: a C string
    let name = unsafe { borrowed(name) }.unwrap_or("(null)").to_string();
    if dedicated != 0 {
        calls_push(&format!("[side {name}"));
        // SAFETY: the decoy entry
        unsafe { g::gtk_widget_grab_focus(DECOY.get()) };
        SIDE_OPEN.set(true);
    } else {
        calls_push(&format!("[editor {name}]"));
    }
    glib::GTRUE
}

/// What the preview shows (the real preview_state): path named name, of kind
fn shows(path: Option<&str>, name: Option<&str>, kind: c_int) {
    let p = path.map(cstr);
    let n = name.map(cstr);
    // SAFETY: the app; NULL or C strings
    unsafe {
        preview_state_set_file(app(), p.as_ref().map_or(null(), |c| c.as_ptr()),
                               n.as_ref().map_or(null(), |c| c.as_ptr()));
        preview_state_set_detected(app(), kind, null(), null());
    }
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

unsafe extern "C" fn on_status(a: *mut AppData) {
    // SAFETY: the app; its notice borrowed
    let text = unsafe { borrowed(app_notice_get(a, null_mut(), null_mut())) }.unwrap_or("(null)").to_string();
    calls_push(&format!("[notice {text}]"));
}

unsafe extern "C" fn on_layout(_a: *mut AppData) {
    calls_push("[layout]");
}

unsafe extern "C" fn on_stale(_a: *mut AppData) {
    calls_push("[stale]");
}

unsafe extern "C" fn on_next(_a: *mut AppData) {
    calls_push("[next panel]");
}

unsafe extern "C" fn on_close(_a: *mut AppData) {
    calls_push("[close tab]");
}

fn is_a(w: W, t: glib::GType) -> bool {
    // SAFETY: a live instance
    unsafe { gobject::g_type_check_instance_is_a(w.cast(), t) != 0 }
}

/// The first label in w (its title in a dialog)
fn first_label(w: W) -> Option<String> {
    // SAFETY: a live widget tree
    unsafe {
        if is_a(w, g::gtk_label_get_type()) {
            return borrowed(g::gtk_label_get_text(w.cast())).map(str::to_string);
        }
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            if let Some(t) = first_label(c) {
                return Some(t);
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    None
}

/// A dialog shown: its title noted, cancelled
unsafe extern "C" fn answer(_data: glib::gpointer) -> glib::gboolean {
    // SAFETY: the window of the test and its overlay's children
    unsafe {
        let overlay = g::gtk_window_get_child(WIN.get().cast());
        let mut c = g::gtk_widget_get_first_child(overlay);
        while !c.is_null() {
            if is_a(c, app_dialog_get_type()) && g::gtk_widget_get_visible(c) != 0 {
                calls_push(&format!("[dialog {}]", first_label(c).unwrap_or_else(|| "(null)".to_string())));
                app_dialog_response(c.cast(), APP_RESPONSE_CANCEL);
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    glib::G_SOURCE_CONTINUE
}

fn write_file(rel: &str, text: &[u8]) {
    let p = at(rel);
    // (the C ignored failures here)
    use std::os::unix::fs::DirBuilderExt;
    let _ = std::fs::DirBuilder::new().recursive(true).mode(0o700).create(std::path::Path::new(&p).parent().unwrap());
    let _ = std::fs::write(&p, text);
}

fn show(rel: &str) {
    let dir = cstr(&at(rel));
    // SAFETY: the app; a C string
    unsafe { reload_directory(app(), dir.as_ptr()) };
    // The listing done (slow under a loaded machine), then drawn
    let mut i = 0;
    // SAFETY: the app
    while i < 100 && unsafe { !(*app()).dir_cancellable.is_null() || (*app()).dir_scan_pending != 0 } {
        spin(50);
        i += 1;
    }
    spin(80);
}

fn setup() {
    if app().is_null() {
        // SAFETY: GTK is started; a zeroed AppData is what g_new0() gave
        unsafe {
            let app: *mut AppData = Box::into_raw(Box::new(std::mem::zeroed()));
            APP.set(app);
            (*app).expanded_paths =
                glib::g_hash_table_new_full(Some(glib::g_str_hash), Some(glib::g_str_equal), Some(glib::g_free), None);
            (*app).num_workspaces = 1;
            (*app).tree = explorer_tree_new();
            (*app).tree_view = explorer_tree_get_widget((*app).tree).cast();
            let handler = std::mem::transmute::<unsafe extern "C" fn(*mut c_void, Row, glib::gboolean, *mut c_void),
                                                unsafe extern "C" fn()>(on_tree_row_toggled);
            gobject::g_signal_connect_data((*app).tree.cast(), c"row-toggled".as_ptr(), Some(handler), app.cast(),
                                           None, 0);
            (*app).text_view = g::gtk_text_view_new();
            (*app).buffer = g::gtk_text_view_get_buffer((*app).text_view.cast());
            (*app).notebook = g::gtk_notebook_new();
            g::gtk_notebook_append_page((*app).notebook.cast(), g::gtk_label_new(c"p".as_ptr()),
                                        g::gtk_label_new(c"Preview".as_ptr()));
            g::gtk_notebook_append_page((*app).notebook.cast(), g::gtk_label_new(c"2".as_ptr()),
                                        g::gtk_label_new(c"Two".as_ptr()));
            (*app).viewer_box = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
            g::gtk_box_append((*app).viewer_box.cast(), (*app).notebook);
            create_help_panel(null_mut(), app); // the real cheat sheet
            g::gtk_box_append((*app).viewer_box.cast(), (*app).help_window);
            let scroll = g::gtk_scrolled_window_new();
            g::gtk_widget_set_size_request(scroll, 300, -1);
            g::gtk_scrolled_window_set_child(scroll.cast(), (*app).tree_view);
            g::gtk_widget_set_vexpand(scroll, 1);
            search_init(app);
            let search_bar = search_bar_new(app, 0).cast::<g::GtkWidget>();
            SEARCH_BAR.set(search_bar);
            let left = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
            g::gtk_box_append(left.cast(), scroll);
            g::gtk_box_append(left.cast(), search_bar);
            let bx = g::gtk_box_new(g::GTK_ORIENTATION_HORIZONTAL, 0);
            g::gtk_box_append(bx.cast(), left);
            g::gtk_box_append(bx.cast(), (*app).viewer_box);
            let decoy = g::gtk_entry_new();
            DECOY.set(decoy);
            g::gtk_box_append(bx.cast(), decoy);
            editor_set_open_hook(Some(on_open));
            let win = g::gtk_window_new();
            WIN.set(win);
            g::gtk_window_set_default_size(win.cast(), 700, 600);
            g::gtk_window_set_child(win.cast(), app_dialog_window_overlay_new(bx));
            g::gtk_window_present(win.cast());
            (*app).window = win.cast();
            app_events_subscribe(app, APP_EVENT_STATUS_CHANGED, Some(on_status));
            app_events_subscribe(app, APP_EVENT_LAYOUT_CHANGED, Some(on_layout));
            app_events_subscribe(app, APP_EVENT_PREVIEW_STALE, Some(on_stale));
            app_events_subscribe(app, APP_EVENT_FOCUS_NEXT_PANEL, Some(on_next));
            app_events_subscribe(app, APP_EVENT_CLOSE_TAB, Some(on_close));
            bookmarks_init(app);
            notes_init(app);
            glib::g_timeout_add(20, Some(answer), null_mut());
        }
    }
    let app = app();
    // SAFETY: the app
    unsafe {
        explorer_set_view(app, SIDEBAR_VIEW_FILES);
        (*app).show_hidden = 0;
        (*app).sort_mode = 0;
        (*app).nav_prefix = 0;
        (*app).nav_recenter_step = 0;
        (*app).default_editor_mode = EDITOR_MODE_NOTEPAD;
        preview_state_free(app); // nothing shown, rendered, zoom 1
        g::gtk_widget_set_visible((*app).help_window, 0);
    }
    show("");
    calls_clear();
}

fn first_entry(w: W) -> W {
    // SAFETY: a GType getter
    if is_a(w, unsafe { g::gtk_entry_get_type() }) {
        return w;
    }
    // SAFETY: a live widget tree
    unsafe {
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            let e = first_entry(c);
            if !e.is_null() {
                return e;
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    null_mut()
}

/// The folder field of the Deep Search tab (the real deep_search_tab),
/// relative to the test's folder; "-" without the tab
fn deep_folder() -> String {
    // SAFETY: the app; its page and entry
    unsafe {
        let page = (*app()).deep_search_page;
        if page.is_null() {
            return "-".to_string();
        }
        let text = borrowed(g::gtk_editable_get_text(first_entry(page).cast())).unwrap().to_string();
        let root = root();
        text.strip_prefix(root.as_str()).map_or(text.clone(), str::to_string)
    }
}

fn find_named(w: W, name: &str) -> W {
    // SAFETY: a live widget tree
    unsafe {
        if borrowed(g::gtk_widget_get_name(w)) == Some(name) {
            return w;
        }
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            let f = find_named(c, name);
            if !f.is_null() {
                return f;
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    null_mut()
}

/// The real audio and video players in a preview stack of their own, muted
fn media_begin() {
    // SAFETY: the app; widgets made here
    unsafe {
        let stack = gobject::g_object_ref_sink(g::gtk_stack_new().cast()).cast::<g::GtkWidget>();
        MEDIA_STACK.set(stack);
        g::gtk_stack_add_named(stack.cast(), g::gtk_label_new(c"text".as_ptr()), c"text".as_ptr());
        (*app()).preview_stack = stack;
        audio_preview_init(app());
        video_preview_init(app());
        g::gtk_media_stream_set_muted(audio_stream(), 1);
        g::gtk_media_stream_set_muted(video_stream(), 1);
    }
}

fn audio_stream() -> *mut g::GtkMediaStream {
    // SAFETY: the media controls of the stack
    unsafe { g::gtk_media_controls_get_media_stream(find_named(MEDIA_STACK.get(), "audio-controls").cast()) }
}

fn video_stream() -> *mut g::GtkMediaStream {
    // SAFETY: the video of the stack
    unsafe { g::gtk_video_get_media_stream(find_named(MEDIA_STACK.get(), "video-player").cast()) }
}

fn media_end() {
    let app = app();
    // SAFETY: the app, its players and the stack
    unsafe {
        audio_preview_free(app);
        let v = video_stream();
        video_preview_free(app);
        g::gtk_media_file_clear(v.cast());
        if !(*app).preview_cancellable.is_null() {
            gtk4::gio::ffi::g_cancellable_cancel((*app).preview_cancellable.cast());
        }
    }
    spin(50);
    // SAFETY: as above
    unsafe {
        if !(*app).preview_cancellable.is_null() {
            gobject::g_object_unref((*app).preview_cancellable.cast());
            (*app).preview_cancellable = null_mut();
        }
        (*app).preview_stack = null_mut();
        gobject::g_object_unref(MEDIA_STACK.get().cast());
        MEDIA_STACK.set(null_mut());
    }
}

fn press(keyval: c_uint, state: c_uint) -> bool {
    // SAFETY: the app
    unsafe { on_tree_key_press(null_mut(), keyval, 0, state, app().cast()) != 0 }
}

fn key(keyval: c_uint, state: c_uint) -> bool {
    let taken = press(keyval, state);
    spin(40);
    if SIDE_OPEN.get() {
        // SAFETY: the window and the tree view
        let tree = unsafe {
            let focus = g::gtk_root_get_focus(WIN.get().cast());
            let view = (*app()).tree_view;
            !focus.is_null() && (focus == view || g::gtk_widget_is_ancestor(focus, view) != 0)
        };
        calls_push(if tree { " tree]" } else { " focus]" });
        SIDE_OPEN.set(false);
    }
    taken
}

fn selected() -> String {
    // SAFETY: the app; a live row
    unsafe {
        let row = tree_nav_selected(app());
        if row.is_null() { "-".to_string() } else { borrowed((*row).name).unwrap().to_string() }
    }
}

/// The entry and the prompt of the explorer's search bar
fn search_entry() -> W {
    // SAFETY: the search bar's widgets
    unsafe {
        let mut w = g::gtk_widget_get_first_child(g::gtk_widget_get_first_child(SEARCH_BAR.get()));
        while !w.is_null() && !is_a(w, g::gtk_entry_get_type()) {
            w = g::gtk_widget_get_next_sibling(w);
        }
        w
    }
}

fn search_prompt() -> String {
    // SAFETY: the search bar's label
    unsafe {
        let label = g::gtk_widget_get_first_child(g::gtk_widget_get_first_child(SEARCH_BAR.get()));
        borrowed(g::gtk_label_get_text(label.cast())).unwrap().to_string()
    }
}

fn root_row() -> Row {
    // SAFETY: the app's tree
    unsafe { explorer_tree_get_root((*app()).tree) }
}

fn select_name(name: &str) {
    let r = root_row();
    // SAFETY: live rows
    unsafe {
        for i in 0..explorer_row_n_children(r) {
            let c = explorer_row_child(r, i);
            if borrowed((*c).name) == Some(name) {
                select_row(app(), c);
                return;
            }
        }
    }
    unreachable!("no row {name}");
}

/// The row named name anywhere in the tree
fn find_row(parent: Row, name: &str) -> Row {
    // SAFETY: live rows
    unsafe {
        for i in 0..explorer_row_n_children(parent) {
            let c = explorer_row_child(parent, i);
            if borrowed((*c).name) == Some(name) {
                return c;
            }
            let f = find_row(c, name);
            if !f.is_null() {
                return f;
            }
        }
    }
    null_mut()
}

/// The rows of an expanded folder read (its placeholder gone), up to 5 s
fn wait_children(row: Row) {
    for _ in 0..100 {
        // SAFETY: a live row
        let read = unsafe {
            !row.is_null() && explorer_row_n_children(row) > 0 && {
                let first = explorer_row_child(row, 0);
                !(*first).name.is_null() && *(*first).name != 0
            }
        };
        if read {
            break;
        }
        spin(50);
    }
    spin(50);
}

fn scroll_value() -> f64 {
    // SAFETY: the tree view's scrolled window
    unsafe {
        let scroll = g::gtk_widget_get_ancestor((*app()).tree_view, g::gtk_scrolled_window_get_type());
        g::gtk_adjustment_get_value(g::gtk_scrolled_window_get_vadjustment(scroll.cast()))
    }
}

fn sel_expanded() -> bool {
    // SAFETY: the app's tree, a live row
    unsafe { explorer_tree_is_expanded((*app()).tree, tree_nav_selected(app())) != 0 }
}

fn visible(w: W) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_visible(w) != 0 }
}

fn help_visible() -> bool {
    // SAFETY: the app
    visible(unsafe { (*app()).help_window })
}

fn set_mode(mode: c_int) {
    // SAFETY: the app
    unsafe { (*app()).default_editor_mode = mode };
}

fn nav_prefix() -> c_int {
    // SAFETY: the app
    unsafe { (*app()).nav_prefix }
}

fn set_nav_prefix(p: c_int) {
    // SAFETY: the app
    unsafe { (*app()).nav_prefix = p };
}

fn recenter_step() -> c_int {
    // SAFETY: the app
    unsafe { (*app()).nav_recenter_step }
}

fn base_dir() -> String {
    // SAFETY: the app
    unsafe { borrowed((*app()).base_dir) }.unwrap_or("(null)").to_string()
}

fn show_hidden() -> bool {
    // SAFETY: the app
    unsafe { (*app()).show_hidden != 0 }
}

fn sidebar_view() -> c_int {
    // SAFETY: the app
    unsafe { (*app()).sidebar_view }
}

fn set_default_size(w: c_int, h: c_int) {
    // SAFETY: the window
    unsafe { g::gtk_window_set_default_size(WIN.get().cast(), w, h) };
}

fn n_pages() -> c_int {
    // SAFETY: the app's notebook
    unsafe { g::gtk_notebook_get_n_pages((*app()).notebook.cast()) }
}

fn hide_search_bar() {
    // SAFETY: the app
    unsafe { hide_search(app()) };
}

fn navigation() {
    if no_display() {
        return;
    }
    setup();
    // Notepad: Home, Down, Right into a folder, Right to its first child, Left out
    assert!(key(gdk::GDK_KEY_Home as c_uint, 0));
    assert_eq!(selected(), "other");
    assert!(key(gdk::GDK_KEY_Down as c_uint, 0));
    assert_eq!(selected(), "sub");
    assert!(key(gdk::GDK_KEY_Right as c_uint, 0));
    assert!(sel_expanded());
    // SAFETY: the app
    wait_children(unsafe { tree_nav_selected(app()) }); // its rows read
    assert!(key(gdk::GDK_KEY_Right as c_uint, 0));
    assert_eq!(selected(), "deep");
    assert!(key(gdk::GDK_KEY_Left as c_uint, 0));
    assert_eq!(selected(), "sub");
    assert!(key(gdk::GDK_KEY_Left as c_uint, 0));
    assert!(!sel_expanded());
    // Space: a folder expanded and collapsed
    assert!(key(gdk::GDK_KEY_space as c_uint, 0));
    assert!(sel_expanded());
    assert!(key(gdk::GDK_KEY_space as c_uint, 0));
    assert!(!sel_expanded());
    assert!(key(gdk::GDK_KEY_End as c_uint, 0));
    assert_eq!(selected(), "song.mp3");
    // Vim: j, k, gg, G; t the dedicated editor (focus), C-w w the next panel
    set_mode(EDITOR_MODE_VIM);
    assert!(key(gdk::GDK_KEY_k as c_uint, 0));
    assert_eq!(selected(), "pic.png");
    assert!(key(gdk::GDK_KEY_g as c_uint, 0));
    assert_ne!(nav_prefix(), 0);
    assert!(key(gdk::GDK_KEY_g as c_uint, 0));
    assert_eq!(selected(), "other");
    assert_eq!(nav_prefix(), 0);
    assert!(key(gdk::GDK_KEY_G as c_uint, SHIFT));
    assert_eq!(selected(), "song.mp3");
    assert!(key(gdk::GDK_KEY_k as c_uint, 0));
    assert!(key(gdk::GDK_KEY_k as c_uint, 0));
    assert!(key(gdk::GDK_KEY_k as c_uint, 0));
    assert_eq!(selected(), "f13.txt");
    calls_clear();
    assert!(key(gdk::GDK_KEY_t as c_uint, 0));
    assert_eq!(calls(), "[side f13.txt focus]");
    calls_clear();
    assert!(key(gdk::GDK_KEY_w as c_uint, CTRL));
    assert!(key(gdk::GDK_KEY_w as c_uint, 0));
    assert_eq!(calls(), "[next panel]");
    calls_clear();
    assert!(key(gdk::GDK_KEY_w as c_uint, CTRL));
    assert!(key(gdk::GDK_KEY_c as c_uint, 0));
    assert_eq!(calls(), "[close tab]");
    // gt: the next tab of the notebook
    assert!(key(gdk::GDK_KEY_g as c_uint, 0));
    assert!(key(gdk::GDK_KEY_t as c_uint, 0));
    // SAFETY: the app's notebook
    assert_eq!(unsafe { g::gtk_notebook_get_current_page((*app()).notebook.cast()) }, 1);
    // / and n: the search bar opens (Vim's), its text selects, n and N move
    calls_clear();
    assert!(key(gdk::GDK_KEY_slash as c_uint, 0));
    assert!(visible(SEARCH_BAR.get()));
    assert_eq!(search_prompt(), "/");
    // SAFETY: the search entry
    unsafe { g::gtk_editable_set_text(search_entry().cast(), c"mp".as_ptr()) };
    assert_eq!(selected(), "movie.mp4");
    assert!(key(gdk::GDK_KEY_n as c_uint, 0));
    assert_eq!(selected(), "song.mp3");
    assert!(key(gdk::GDK_KEY_N as c_uint, SHIFT));
    assert_eq!(selected(), "movie.mp4");
    hide_search_bar();
    select_name("f13.txt");
    assert!(key(gdk::GDK_KEY_question as c_uint, SHIFT)); // ? the help, not a search
    assert!(help_visible());
    assert!(!visible(SEARCH_BAR.get()));
    assert!(key(gdk::GDK_KEY_question as c_uint, SHIFT));
    // Emacs: C-o the dedicated editor, the focus kept; C-l in turns; C-x o
    set_mode(EDITOR_MODE_EMACS);
    calls_clear();
    assert!(key(gdk::GDK_KEY_o as c_uint, CTRL));
    assert_eq!(calls(), "[side f13.txt tree]");
    calls_clear();
    assert!(key(gdk::GDK_KEY_r as c_uint, CTRL));
    assert!(visible(SEARCH_BAR.get()));
    assert_eq!(search_prompt(), "I-search backward: ");
    hide_search_bar();
    assert!(key(gdk::GDK_KEY_l as c_uint, CTRL));
    assert_eq!(recenter_step(), 1);
    assert!(key(gdk::GDK_KEY_l as c_uint, CTRL));
    assert_eq!(recenter_step(), 2);
    assert!(key(gdk::GDK_KEY_l as c_uint, CTRL));
    assert_eq!(recenter_step(), 0);
    assert!(key(gdk::GDK_KEY_l as c_uint, CTRL));
    assert!(key(gdk::GDK_KEY_n as c_uint, CTRL));
    assert_eq!(recenter_step(), 0);
    assert_eq!(selected(), "movie.mp4");
    calls_clear();
    assert!(key(gdk::GDK_KEY_x as c_uint, CTRL));
    assert!(key(gdk::GDK_KEY_q as c_uint, 0)); // the key after C-x is the prefix's
    assert_eq!(calls(), "");
    assert_eq!(nav_prefix(), 0);
    assert!(key(gdk::GDK_KEY_x as c_uint, CTRL));
    assert!(key(gdk::GDK_KEY_o as c_uint, 0));
    assert_eq!(calls(), "[next panel]");
    // C-v / M-v pages, M-g as a prefix
    assert!(key(gdk::GDK_KEY_less as c_uint, ALT | SHIFT));
    assert_eq!(selected(), "other");
    assert!(key(gdk::GDK_KEY_v as c_uint, CTRL));
    assert_ne!(selected(), "other");
    // C-l's turns where the rows scroll: center, top, bottom
    set_default_size(700, 160);
    spin(300);
    select_name("f05.txt");
    // SAFETY: the app
    unsafe { (*app()).nav_recenter_step = 0 };
    assert!(key(gdk::GDK_KEY_l as c_uint, CTRL));
    spin(200);
    let center = scroll_value();
    assert!(key(gdk::GDK_KEY_l as c_uint, CTRL));
    spin(200);
    let top = scroll_value();
    assert!(key(gdk::GDK_KEY_l as c_uint, CTRL));
    spin(200);
    let bottom = scroll_value();
    assert!(top > center, "{top} > {center}");
    assert!(bottom < center, "{bottom} < {center}");
    set_default_size(700, 600);
    spin(300);
}

fn view_keys() {
    if no_display() {
        return;
    }
    setup();
    // Hidden files, the sort
    assert!(key(gdk::GDK_KEY_i as c_uint, 0));
    assert!(show_hidden());
    assert!(key(gdk::GDK_KEY_I as c_uint, SHIFT));
    assert!(!show_hidden());
    assert!(key(gdk::GDK_KEY_o as c_uint, 0));
    // SAFETY: the app
    assert_eq!(unsafe { (*app()).sort_mode }, 1);
    // Dialogs: a, A, r, F2, d, Delete, Ctrl+D (cancelled)
    select_name("a.txt");
    calls_clear();
    const DIALOG_KEYS: [c_int; 7] = [gdk::GDK_KEY_a, gdk::GDK_KEY_A, gdk::GDK_KEY_r, gdk::GDK_KEY_F2, gdk::GDK_KEY_d,
                                     gdk::GDK_KEY_Delete, gdk::GDK_KEY_KP_Delete];
    const DIALOGS: [&str; 7] = ["[dialog New File]", "[dialog New Folder]", "[dialog Rename File]",
                                "[dialog Rename File]", "[dialog Delete File]", "[dialog Delete File]",
                                "[dialog Delete File]"];
    for (k, d) in DIALOG_KEYS.iter().zip(DIALOGS) {
        calls_clear();
        assert!(key(*k as c_uint, 0));
        spin(60);
        assert_eq!(calls(), d);
    }
    calls_clear();
    assert!(key(gdk::GDK_KEY_d as c_uint, CTRL));
    spin(60);
    assert_eq!(calls(), "[dialog Add Bookmark]");
    assert!(!key(gdk::GDK_KEY_D as c_uint, SHIFT));
    // R and U: not rename, not undo
    calls_clear();
    assert!(!key(gdk::GDK_KEY_R as c_uint, SHIFT));
    assert!(!key(gdk::GDK_KEY_U as c_uint, SHIFT));
    spin(60);
    assert_eq!(calls(), "");
    // Ctrl+Enter on a file: nothing
    let shown = base_dir();
    assert!(key(gdk::GDK_KEY_Return as c_uint, CTRL));
    spin(100);
    assert_eq!(base_dir(), shown);
    assert_eq!(calls(), "");
    assert!(key(gdk::GDK_KEY_r as c_uint, CTRL)); // the notes' key: nothing here
    // e: a text file in the editor; not a picture
    calls_clear();
    assert!(key(gdk::GDK_KEY_e as c_uint, 0));
    assert_eq!(calls(), "[editor a.txt]");
    assert!(!key(gdk::GDK_KEY_e as c_uint, CTRL));
    select_name("pic.png");
    assert!(!key(gdk::GDK_KEY_e as c_uint, 0));
    // The preview's kind when it shows the row
    let pic = at("pic.png");
    shows(Some(&pic), Some("pic.png"), FILE_KIND_TEXT);
    calls_clear();
    assert!(key(gdk::GDK_KEY_e as c_uint, 0));
    assert_eq!(calls(), "[editor pic.png]"); // no seek: no video shown
    shows(None, None, FILE_KIND_TEXT);
    // Not a folder
    select_name("other");
    calls_clear();
    assert!(!key(gdk::GDK_KEY_e as c_uint, 0));
    assert_eq!(calls(), "");
    // Space on an archive: its contents
    select_name("arch.zip");
    assert!(key(gdk::GDK_KEY_space as c_uint, 0));
    assert!(sel_expanded());
    assert!(key(gdk::GDK_KEY_space as c_uint, 0));
    // F on a file of a folder expanded: that folder
    select_name("other");
    assert!(key(gdk::GDK_KEY_space as c_uint, 0));
    // SAFETY: the app
    wait_children(unsafe { tree_nav_selected(app()) });
    let o = find_row(root_row(), "o.txt");
    assert!(!o.is_null());
    // SAFETY: the app, a live row
    unsafe { select_row(app(), o) };
    calls_clear();
    assert!(key(gdk::GDK_KEY_F as c_uint, SHIFT));
    assert_eq!(calls(), "");
    assert_eq!(deep_folder(), "/other");
    assert!(!key(gdk::GDK_KEY_F as c_uint, SHIFT | ALT));
    // Enter: open; on a folder Ctrl+Enter shows it
    select_name("sub");
    assert!(key(gdk::GDK_KEY_Return as c_uint, CTRL));
    assert!(base_dir().ends_with("/sub"));
    // S and F: the selected folder or the file's, else the folder shown
    select_name("s.txt");
    calls_clear();
    assert!(key(gdk::GDK_KEY_F as c_uint, SHIFT));
    assert_eq!(calls(), "");
    assert_eq!(deep_folder(), "/sub");
    assert!(!key(gdk::GDK_KEY_F as c_uint, SHIFT | CTRL));
    let pages = n_pages();
    assert!(key(gdk::GDK_KEY_S as c_uint, SHIFT));
    assert_eq!(n_pages(), pages + 1);
    assert!(!key(gdk::GDK_KEY_S as c_uint, SHIFT | ALT));
    select_name("deep");
    calls_clear();
    assert!(key(gdk::GDK_KEY_F as c_uint, SHIFT));
    assert_eq!(calls(), "");
    assert_eq!(deep_folder(), "/sub/deep");
    // BackSpace and Alt+Up: the parent; H and L: the history
    assert!(key(gdk::GDK_KEY_BackSpace as c_uint, 0));
    assert_eq!(base_dir(), root());
    assert!(key(gdk::GDK_KEY_H as c_uint, SHIFT));
    assert!(base_dir().ends_with("/sub"));
    assert!(key(gdk::GDK_KEY_L as c_uint, SHIFT));
    assert_eq!(base_dir(), root());
    assert!(!key(gdk::GDK_KEY_L as c_uint, SHIFT | CTRL));
    show("sub");
    assert!(key(gdk::GDK_KEY_Up as c_uint, ALT));
    assert_eq!(base_dir(), root());
    assert!(!key(gdk::GDK_KEY_Up as c_uint, ALT | CTRL));
    // u: undo
    let (from, to) = (at("m1"), at("m2"));
    // (the C ignored the result)
    let _ = std::fs::write(&from, "m");
    let (from_c, to_c) = (cstr(&from), cstr(&to));
    // SAFETY: the app; C strings
    assert!(unsafe { file_moves_rename(app(), from_c.as_ptr(), to_c.as_ptr(), null_mut()) } != 0);
    calls_clear();
    assert!(key(gdk::GDK_KEY_u as c_uint, 0));
    assert!(calls().starts_with("[notice Renamed back to “m1”]"), "{}", calls());
    let _ = std::fs::remove_file(&from);
    // ?, Escape: the help; f: fullscreen
    assert!(key(gdk::GDK_KEY_question as c_uint, 0));
    assert!(help_visible());
    assert!(!key(gdk::GDK_KEY_question as c_uint, CTRL));
    assert!(key(gdk::GDK_KEY_Escape as c_uint, 0));
    assert!(!help_visible());
    assert!(!key(gdk::GDK_KEY_Escape as c_uint, 0));
    assert!(key(gdk::GDK_KEY_f as c_uint, 0));
    assert!(FULLSCREEN.get());
    assert!(key(gdk::GDK_KEY_f as c_uint, 0));
    assert!(!FULLSCREEN.get());
    // Ctrl+F, Ctrl+Alt+F: never fullscreen, in any mode
    for mode in [EDITOR_MODE_NOTEPAD, EDITOR_MODE_VIM, EDITOR_MODE_EMACS] {
        set_mode(mode);
        key(gdk::GDK_KEY_f as c_uint, CTRL);
        set_nav_prefix(0);
        assert!(!FULLSCREEN.get());
        assert!(!key(gdk::GDK_KEY_f as c_uint, CTRL | ALT)); // no navigation key: let through
        set_nav_prefix(0);
        assert!(!FULLSCREEN.get());
    }
    set_mode(EDITOR_MODE_NOTEPAD);
    // The key after Vim's Ctrl+W is the prefix's: i does not show the hidden files
    set_nav_prefix(NAV_PREFIX_CTRL_W);
    assert!(key(gdk::GDK_KEY_i as c_uint, 0));
    assert!(!show_hidden());
    // The view switched: Ctrl+A bookmarks, Ctrl+U notes
    assert!(key(gdk::GDK_KEY_a as c_uint, CTRL));
    assert_eq!(sidebar_view(), SIDEBAR_VIEW_BOOKMARKS);
    assert!(key(gdk::GDK_KEY_a as c_uint, CTRL));
    assert_eq!(sidebar_view(), SIDEBAR_VIEW_FILES);
    assert!(key(gdk::GDK_KEY_u as c_uint, CTRL));
    assert_eq!(sidebar_view(), SIDEBAR_VIEW_NOTES);
    // Not the files view: no file keys
    assert!(key(gdk::GDK_KEY_i as c_uint, 0));
    assert!(!show_hidden());
    assert!(!key(gdk::GDK_KEY_H as c_uint, SHIFT));
    assert!(!key(gdk::GDK_KEY_S as c_uint, SHIFT));
    assert!(key(gdk::GDK_KEY_u as c_uint, CTRL));
    assert_eq!(sidebar_view(), SIDEBAR_VIEW_FILES);
    assert!(!key(gdk::GDK_KEY_y as c_uint, 0));
}

fn playing(s: *mut g::GtkMediaStream) -> bool {
    // SAFETY: a live stream
    unsafe { g::gtk_media_stream_get_playing(s) != 0 }
}

/// The stream plays: only built with GStreamer (the program's own player);
/// GTK's own streams in the tests (GTK_MEDIA=none) never do
fn assert_plays(s: *mut g::GtkMediaStream) {
    #[cfg(have_gstreamer)]
    assert!(playing(s));
    #[cfg(not(have_gstreamer))]
    let _ = s;
}

fn preview_keys() {
    if no_display() {
        return;
    }
    setup();
    let app = app();
    select_name("movie.mp4");
    media_begin();
    // A video shown: space and p play it and pause it (no main loop in
    // between: the stream's own news, an error on this file, comes later);
    // not raw, not without a name
    let shown = cstr(&at("movie.mp4"));
    shows(Some(&at("movie.mp4")), Some("movie.mp4"), FILE_KIND_VIDEO);
    // SAFETY: the app; C strings
    unsafe { render_video_preview(app, c"movie.mp4".as_ptr(), shown.as_ptr()) };
    assert!(press(gdk::GDK_KEY_space as c_uint, 0));
    assert_plays(video_stream());
    assert!(press(gdk::GDK_KEY_p as c_uint, 0));
    assert!(!playing(video_stream()));
    assert!(press(gdk::GDK_KEY_P as c_uint, SHIFT));
    assert_plays(video_stream());
    // SAFETY: a live stream
    unsafe { g::gtk_media_stream_pause(video_stream()) };
    assert_eq!(calls(), "");
    // SAFETY: the app
    unsafe { preview_state_set_detected(app, FILE_KIND_AUDIO, null(), null()) };
    // The audio player: no file loaded, nothing to play
    let stream = audio_stream();
    assert!(key(gdk::GDK_KEY_p as c_uint, 0));
    assert!(!playing(stream));
    // A file loaded: p plays it, then pauses it (no main loop in between:
    // the stream's own news, an error on this text, comes later)
    let song = at("song.ogg");
    // (the C ignored the result)
    let _ = std::fs::write(&song, "not a song");
    let song_c = cstr(&song);
    // SAFETY: the app; C strings
    unsafe { render_audio_preview(app, c"song.ogg".as_ptr(), song_c.as_ptr()) };
    assert!(press(gdk::GDK_KEY_p as c_uint, 0));
    assert_plays(stream);
    assert!(press(gdk::GDK_KEY_p as c_uint, 0));
    assert!(!playing(stream));
    assert!(!playing(video_stream()));
    assert_eq!(calls(), "");
    media_end();
    let _ = std::fs::remove_file(&song);
    // SAFETY: the app
    unsafe { preview_state_set_raw(app, 1) };
    assert!(!key(gdk::GDK_KEY_p as c_uint, 0));
    // SAFETY: the app
    unsafe { preview_state_set_raw(app, 0) };
    shows(Some("/x/song.ogg"), None, FILE_KIND_AUDIO); // no name
    assert!(!key(gdk::GDK_KEY_p as c_uint, 0));
    assert!(key(gdk::GDK_KEY_space as c_uint, 0)); // taken all the same
    // m: raw, on a renderable kind only, the preview rendered again
    shows(Some("/x/b.md"), Some("b.md"), FILE_KIND_MARKDOWN);
    calls_clear();
    assert!(key(gdk::GDK_KEY_m as c_uint, 0));
    assert_eq!(calls(), "[layout][stale]");
    // SAFETY: the app
    assert!(unsafe { preview_state_raw(app) } != 0);
    calls_clear();
    assert!(key(gdk::GDK_KEY_M as c_uint, SHIFT));
    assert_eq!(calls(), "[layout][stale]");
    // SAFETY: the app
    assert_eq!(unsafe { preview_state_raw(app) }, 0);
    shows(Some("/x/b.md"), None, FILE_KIND_MARKDOWN); // no name
    assert!(!key(gdk::GDK_KEY_m as c_uint, 0));
    shows(Some("/x/b.bin"), Some("b.bin"), FILE_KIND_BINARY);
    assert!(!key(gdk::GDK_KEY_m as c_uint, 0));
    // SAFETY: the app
    assert_eq!(unsafe { preview_state_raw(app) }, 0);
    // + on a picture: its zoom
    // SAFETY: the app
    unsafe { preview_state_set_detected(app, FILE_KIND_IMAGE, null(), null()) };
    calls_clear();
    set_nav_prefix(1);
    assert!(key(gdk::GDK_KEY_plus as c_uint, 0));
    assert_eq!(calls(), "[stale]");
    // SAFETY: the app
    assert_eq!(unsafe { preview_state_zoom(app) }, 1.25);
    assert_eq!(nav_prefix(), 0);
    assert!(!key(gdk::GDK_KEY_plus as c_uint, CTRL));
    // After Vim's Ctrl+W, + is the prefix's: no zoom
    set_mode(EDITOR_MODE_VIM);
    set_nav_prefix(NAV_PREFIX_CTRL_W);
    calls_clear();
    assert!(key(gdk::GDK_KEY_plus as c_uint, 0));
    assert_eq!(calls(), "");
    // SAFETY: the app
    assert_eq!(unsafe { preview_state_zoom(app) }, 1.25);
    set_mode(EDITOR_MODE_NOTEPAD);
    // Left on the video shown, the selected row's (sub/s.txt, a video for
    // the preview): a seek, taken by the real player with the file loaded
    // (seekable or not); without it, Left goes up to the folder
    let movie = at("movie.mp4");
    select_name("sub");
    assert!(key(gdk::GDK_KEY_Right as c_uint, 0));
    // SAFETY: the app
    wait_children(unsafe { tree_nav_selected(app) });
    assert!(key(gdk::GDK_KEY_Right as c_uint, 0));
    assert!(key(gdk::GDK_KEY_Down as c_uint, 0));
    assert_eq!(selected(), "s.txt");
    let nested = at("sub/s.txt");
    shows(Some(&nested), Some("s.txt"), FILE_KIND_VIDEO);
    media_begin();
    let nested_c = cstr(&nested);
    // SAFETY: the app; C strings
    unsafe { render_video_preview(app, c"s.txt".as_ptr(), nested_c.as_ptr()) };
    calls_clear();
    assert!(key(gdk::GDK_KEY_Left as c_uint, 0));
    assert_eq!(selected(), "s.txt");
    // SAFETY: the app
    unsafe { video_preview_stop(app) }; // no file: not taken
    assert!(key(gdk::GDK_KEY_Left as c_uint, 0));
    assert_eq!(selected(), "sub");
    assert_eq!(calls(), "");
    assert!(key(gdk::GDK_KEY_Left as c_uint, 0)); // folded again
    assert!(!sel_expanded());
    media_end();
    shows(Some(&movie), Some("movie.mp4"), FILE_KIND_VIDEO);
    // Not the row shown, or a prefix pending: no seek
    select_name("a.txt");
    calls_clear();
    assert!(key(gdk::GDK_KEY_Right as c_uint, 0));
    assert_eq!(calls(), "");
    shows(None, None, FILE_KIND_TEXT);
}

fn unlock_and_views() {
    if no_display() {
        return;
    }
    setup();
    let app = app();
    select_name("sub");
    // After the game mode's unlock, Return or Space is eaten once
    // SAFETY: the app
    unsafe { (*app).game_mode_just_unlocked = 1 };
    assert!(key(gdk::GDK_KEY_space as c_uint, 0));
    // SAFETY: the app
    assert_eq!(unsafe { (*app).game_mode_just_unlocked }, 0);
    assert!(!sel_expanded());
    // SAFETY: the app
    unsafe { (*app).game_mode_just_unlocked = 1 };
    assert!(key(gdk::GDK_KEY_Down as c_uint, 0));
    // SAFETY: the app
    assert_eq!(unsafe { (*app).game_mode_just_unlocked }, 0);
    assert_ne!(selected(), "sub");
    // The bookmarks view's keys go to it; o sorts it
    // SAFETY: the app
    unsafe { explorer_set_view(app, SIDEBAR_VIEW_BOOKMARKS) };
    calls_clear();
    assert!(key(gdk::GDK_KEY_a as c_uint, 0));
    spin(60);
    assert_eq!(calls(), "[dialog Add Bookmark]");
    assert!(key(gdk::GDK_KEY_o as c_uint, 0));
    // Ctrl+Enter on a bookmark of a folder: no folder row, nothing
    let sub: CString = cstr(&at("sub"));
    // SAFETY: the app; C strings
    unsafe { bookmarks_add_fixed_at(app, c"Sub".as_ptr(), sub.as_ptr(), 0) };
    assert_eq!(selected(), "Sub");
    let shown = base_dir();
    assert!(key(gdk::GDK_KEY_Return as c_uint, CTRL));
    spin(100);
    assert_eq!(base_dir(), shown);
    // The notes view: r edits the note, F2 too
    // SAFETY: the app
    unsafe { explorer_set_view(app, SIDEBAR_VIEW_NOTES) };
    assert!(key(gdk::GDK_KEY_F2 as c_uint, 0));
    assert!(key(gdk::GDK_KEY_o as c_uint, 0));
    // The machines view: t its terminal
    // SAFETY: the app
    unsafe { explorer_set_view(app, SIDEBAR_VIEW_REMOTE) };
    assert!(key(gdk::GDK_KEY_F5 as c_uint, 0));
}
