//! Unit tests of files_menu (rust/lookin/src/explorer/files_menu.rs) on a
//! folder of the test shown in the files view: the menu of a text file, a
//! binary, an HTML page (with a browser or not), a folder, the folder shown
//! ("." and below the rows), in a git repository; the key of "open in the
//! side panel" by the editor's mode; Compare with the file chosen; Undo when
//! a move can be undone; a file's kind as the preview read it; not in
//! another view. Its entries run (the comparisons open real Diff tabs,
//! support/diff_tab_spy.rs; the launcher of the default application
//! replaced, the hooks test_hooks::FILE_LAUNCHER_*; built with WebKit, the
//! browser tab's engine is the stand-in module of the web_engine tests,
//! tests/fake-webkit/ok of the build folder; the terminal real, its shell a
//! fake, support/terminal_spy.rs; the files opened seen by the editor's open
//! hook); the mouse's back / forward buttons (the button pressed given by
//! the hook test_hooks::GESTURE_SINGLE_GET_CURRENT_BUTTON).
//! Needs a display: skipped without one.

use lookin::core::app_types::app_static;
use lookin::core::app_types::App;
use crate::support::display::no_display;
use crate::support::{borrowed, cstr, diff_tab_spy, iterate, owned, setenv, terminal_spy, tmp_dir, Suite};
use gtk4::ffi as g;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use lookin::core::app_events::{app_events_subscribe, app_notice_get, APP_EVENT_STATUS_CHANGED};
use lookin::core::app_types::AppData;
use lookin::core::vfs::{vfs_mount, vfs_unmount, SshTarget};
use lookin::editor::editor::editor_set_open_hook;
use lookin::explorer::bookmarks::bookmarks_init;
use lookin::explorer::explorer_row::ExplorerRow;
use lookin::explorer::explorer_tree::{explorer_tree_is_expanded, explorer_tree_row_at};
use lookin::explorer::file_list::on_tree_row_toggled;
use lookin::explorer::file_list_nav::reload_directory;
use lookin::explorer::file_moves::{file_moves_rename, file_moves_undo};
use lookin::explorer::files_menu::files_menu_attach;
use lookin::explorer::tree_nav::tree_nav_selected;
use lookin::preview::browser::{browser_available, browser_page_uri};
use lookin::preview::diff_tab::{diff_tab_select_for_compare, diff_tab_selected_for_compare};
use lookin::preview::preview_state::{preview_state_set_detected, preview_state_set_file};
use lookin::test_hooks::{FILE_LAUNCHER_LAUNCH, FILE_LAUNCHER_LAUNCH_FINISH, GESTURE_SINGLE_GET_CURRENT_BUTTON};
use lookin::widgets::dialog::app_dialog_get_type;
use crate::support::dialog::{app_dialog_response, app_dialog_window_overlay_new};
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "files_menu",
    display: true,
    cases: &[("menus", menus), ("actions", actions), ("side_buttons", side_buttons)],
    init: Some(init),
    fini: Some(fini),
    ..Suite::BASE
};

// SidebarView of app_types.rs
use lookin::core::app_types::{SIDEBAR_VIEW_FILES, SIDEBAR_VIEW_REMOTE};
// EditorMode of app_types.rs
use lookin::core::app_types::{EDITOR_MODE_NOTEPAD, EDITOR_MODE_ORGMODE, EDITOR_MODE_VIM};
// FileKind of core/file_types.rs
use lookin::core::file_types::FILE_KIND_TEXT;
// AppResponse of widgets/dialog.h
use lookin::widgets::dialog::APP_RESPONSE_CANCEL;
// GDK_BUTTON_SECONDARY of gdk/gdkenums.h
const BUTTON_SECONDARY: c_uint = gtk4::gdk::ffi::GDK_BUTTON_SECONDARY as c_uint;

type Row = *mut ExplorerRow;
type W = *mut g::GtkWidget;

thread_local! {
    static CALLS: RefCell<String> = const { RefCell::new(String::new()) };
    /// the folder of the test
    static ROOT: RefCell<String> = const { RefCell::new(String::new()) };
    /// the launcher's answer: 0 done, 1 dismissed, 2 no application
    static LAUNCH_ERROR: Cell<c_int> = const { Cell::new(0) };
    /// the button pressed, -1: GTK's
    static BUTTON: Cell<c_int> = const { Cell::new(-1) };
    static APP: Cell<*mut AppData> = const { Cell::new(null_mut()) };
    static WIN: Cell<W> = const { Cell::new(null_mut()) };
}

fn init() {
    setenv("LANGUAGE", "C");
    let root = tmp_dir("files_menu-XXXXXX").to_str().unwrap().to_string();
    setenv("HOME", &root);
    let data = format!("{root}/.data");
    setenv("XDG_DATA_HOME", &data);
    setenv("XDG_CONFIG_HOME", &data);
    ROOT.set(root);
    write_file("a.txt", b"text\n");
    write_file("page.html", b"<html></html>\n");
    write_file("data.bin", b"\x00\x01\x02\x00\xff\xfe"); // NULs: binary
    write_file("sub/s.txt", b"s\n");
    write_file("repo/r.txt", b"r\n");
    write_file("repo/d/x.txt", b"x\n");
    write_file("repo/.git/HEAD", b"ref: refs/heads/main\n");
    #[cfg(have_webkit)]
    setenv("LOOKINFILES_MODULEDIR", concat!(env!("LOOKIN_C_LIB_DIR"), "/tests/fake-webkit/ok"));
    FILE_LAUNCHER_LAUNCH.set(Some(fake_launch));
    FILE_LAUNCHER_LAUNCH_FINISH.set(Some(fake_launch_finish));
    GESTURE_SINGLE_GET_CURRENT_BUTTON.set(Some(fake_button));
}

fn fini() {
    FILE_LAUNCHER_LAUNCH.set(None);
    FILE_LAUNCHER_LAUNCH_FINISH.set(None);
    GESTURE_SINGLE_GET_CURRENT_BUTTON.set(None);
    let root = ROOT.with_borrow(String::clone);
    let _ = std::process::Command::new("rm").args(["-rf", &root]).status();
}

fn root() -> String {
    ROOT.with_borrow(String::clone)
}

fn at(r: &str) -> String {
    if r.is_empty() { root() } else { format!("{}/{r}", root()) }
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

fn note(what: &str, path: Option<&str>) {
    let root = root();
    let rel = path.map(|p| p.strip_prefix(root.as_str()).unwrap_or(p));
    calls_push(&format!("[{what} {}]", rel.unwrap_or("-")));
}

/// The editor's open hook (a file without a tab): the file opened, as a
/// page of its own (nothing else done)
unsafe extern "C" fn on_open(_a: *mut AppData, name: *const c_char, full: *const c_char,
                             dedicated: glib::gboolean) -> glib::gboolean {
    // SAFETY: C strings
    let (name, full) = unsafe { (borrowed(name).unwrap_or("(null)").to_string(), borrowed(full)) };
    if dedicated != 0 {
        calls_push(&format!("[side {name}]"));
        note("at", full);
    } else {
        calls_push(&format!("[editor {name}]"));
    }
    glib::GTRUE
}

/// The file selected for compare (the real one, no notice)
fn select_compare(path: Option<&str>) {
    let p = path.map(cstr);
    // SAFETY: a throwaway app for the notice, NULL or a C string
    unsafe { diff_tab_select_for_compare(app_static(crate::support::app::app_new()), p.as_ref().map_or(null(), |c| c.as_ptr())) };
}

/// In place of the launcher: the file noted, the answer of LAUNCH_ERROR
unsafe fn fake_launch(launcher: *mut c_void, _parent: *mut c_void, _cancellable: *mut c_void,
                      callback: gio::GAsyncReadyCallback, data: *mut c_void) {
    // SAFETY: a live launcher; a task made and given its answer
    unsafe {
        let path = owned(gio::g_file_get_path(g::gtk_file_launcher_get_file(launcher.cast())));
        note("launch", path.as_deref());
        let task = gio::g_task_new(launcher.cast(), null_mut(), callback, data);
        match LAUNCH_ERROR.get() {
            1 => gio::g_task_return_new_error(task, g::gtk_dialog_error_quark(), g::GTK_DIALOG_ERROR_DISMISSED,
                                              c"dismissed".as_ptr()),
            2 => gio::g_task_return_new_error(task, gio::g_io_error_quark(), gio::G_IO_ERROR_NOT_SUPPORTED,
                                              c"no application".as_ptr()),
            _ => gio::g_task_return_boolean(task, glib::GTRUE),
        }
        gobject::g_object_unref(task.cast());
    }
}

unsafe fn fake_launch_finish(_launcher: *mut c_void, res: *mut c_void, error: *mut *mut c_void) -> i32 {
    // SAFETY: the task of fake_launch()
    unsafe { gio::g_task_propagate_boolean(res.cast(), error.cast()) }
}

unsafe fn fake_button(_gesture: *mut c_void) -> u32 {
    let b = BUTTON.get();
    // GTK's: the press emitted by hand has none
    // SAFETY: a live gesture
    if b >= 0 { b as u32 } else { unsafe { g::gtk_gesture_single_get_current_button(_gesture.cast()) } }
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

fn on_status(a: App) {
    // SAFETY: the app; its notice borrowed
    let text = unsafe { borrowed(app_notice_get(a, null_mut(), null_mut())) }.unwrap_or("(null)").to_string();
    calls_push(&format!("[notice {text}]"));
}

fn is_a(w: *mut c_void, t: glib::GType) -> bool {
    // SAFETY: a live instance
    unsafe { gobject::g_type_check_instance_is_a(w.cast(), t) != 0 }
}

/// The first label in w (its title in a dialog)
fn first_label(w: W) -> Option<String> {
    // SAFETY: a live widget tree
    unsafe {
        if is_a(w.cast(), g::gtk_label_get_type()) {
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
            if is_a(c.cast(), app_dialog_get_type()) && g::gtk_widget_get_visible(c) != 0 {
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
    unsafe { reload_directory(app_static(app()), dir.as_ptr()) };
    // The listing done (slow under a loaded machine), then drawn
    let mut i = 0;
    // SAFETY: the app
    while i < 100 && unsafe { !(*app()).dir_cancellable.ptr().is_null() || (*app()).dir_scan_pending.get() } {
        spin(50);
        i += 1;
    }
    spin(100);
}

fn setup() {
    if app().is_null() {
        // SAFETY: GTK is started; a zeroed AppData is what g_new0() gave
        unsafe {
            editor_set_open_hook(Some(on_open));
            let app: *mut AppData = crate::support::app::app_new();
            APP.set(app);
            (*app).num_workspaces.set(1); // the folders' history
            crate::support::app::with_tree(app);
            let handler = std::mem::transmute::<unsafe extern "C" fn(*mut c_void, Row, glib::gboolean, *mut c_void),
                                                unsafe extern "C" fn()>(on_tree_row_toggled);
            gobject::g_signal_connect_data((*app).tree.ptr().cast(), c"row-toggled".as_ptr(), Some(handler), app.cast(),
                                           None, 0);
            crate::support::app::with_viewer(app);
            crate::support::app::with_notebook(app);
            g::gtk_notebook_append_page((*app).notebook.ptr().cast(), g::gtk_label_new(c"p".as_ptr()),
                                        g::gtk_label_new(c"Preview".as_ptr()));
            g::gtk_box_append((*app).viewer_box.ptr().cast(), (*app).notebook.ptr());
            // A hidden editor panel: Diff tabs open in the preview notebook
            (*app).editor_box.set_ptr(g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0));
            g::gtk_widget_set_visible((*app).editor_box.ptr(), 0);
            g::gtk_box_append((*app).viewer_box.ptr().cast(), (*app).editor_box.ptr());
            let scroll = g::gtk_scrolled_window_new();
            g::gtk_widget_set_size_request(scroll, 300, -1);
            g::gtk_scrolled_window_set_child(scroll.cast(), (*app).tree_view.ptr());
            let bx = g::gtk_box_new(g::GTK_ORIENTATION_HORIZONTAL, 0);
            g::gtk_box_append(bx.cast(), scroll);
            g::gtk_box_append(bx.cast(), (*app).viewer_box.ptr());
            let win = g::gtk_window_new();
            WIN.set(win);
            g::gtk_window_set_default_size(win.cast(), 700, 600);
            g::gtk_window_set_child(win.cast(), app_dialog_window_overlay_new(bx));
            g::gtk_window_present(win.cast());
            (*app).window.set_ptr(win.cast());
            terminal_spy::setup(app);
            app_events_subscribe(app_static(app), APP_EVENT_STATUS_CHANGED, Some(on_status));
            bookmarks_init(app_static(app)); // Bookmark…: its dialog
            let view = (*app).tree_view.ptr();
            (*app).tree_view.clear();
            files_menu_attach(app_static(app)); // no tree: nothing
            (*app).tree_view.set_ptr(view);
            files_menu_attach(app_static(app));
            glib::g_timeout_add(20, Some(answer), null_mut());
        }
    }
    // SAFETY: the app
    unsafe {
        (*app()).sidebar_view.set(SIDEBAR_VIEW_FILES);
        (*app()).show_hidden.set(false);
        (*app()).default_editor_mode.set(EDITOR_MODE_NOTEPAD);
    }
    select_compare(None);
    LAUNCH_ERROR.set(0);
    show("");
    calls_clear();
}

fn tree_view() -> W {
    // SAFETY: the app
    unsafe { (*app()).tree_view.ptr() }
}

fn gesture(b: c_uint) -> *mut g::GtkGesture {
    let mut found = null_mut();
    // SAFETY: the tree view's controllers
    unsafe {
        let list = g::gtk_widget_observe_controllers(tree_view());
        for i in 0..gio::g_list_model_get_n_items(list) {
            let c = gio::g_list_model_get_item(list, i);
            if is_a(c.cast(), g::gtk_gesture_click_get_type())
                && g::gtk_gesture_single_get_button(c.cast()) == b
            {
                found = c.cast();
            }
            gobject::g_object_unref(c.cast());
        }
        gobject::g_object_unref(list.cast());
    }
    found
}

fn popover() -> W {
    let mut found = null_mut();
    // SAFETY: the tree view's children
    unsafe {
        let mut c = g::gtk_widget_get_first_child(tree_view());
        while !c.is_null() {
            if is_a(c.cast(), g::gtk_popover_get_type()) && g::gtk_widget_get_visible(c) != 0 {
                found = c;
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    found
}

fn n_popovers() -> c_int {
    let mut n = 0;
    // SAFETY: the tree view's children
    unsafe {
        let mut c = g::gtk_widget_get_first_child(tree_view());
        while !c.is_null() {
            n += is_a(c.cast(), g::gtk_popover_get_type()) as c_int;
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    n
}

/// The y of the row named name in the tree (-1: none), looked for again
/// while the rows are being laid out
fn row_y(name: &str) -> f64 {
    for _ in 0..50 {
        let mut y = 1.0;
        while y < 560.0 {
            // SAFETY: the app's tree; a live row
            let found = unsafe {
                let row = explorer_tree_row_at((*app()).tree.ptr().cast(), 30.0, y);
                !row.is_null() && borrowed((*row).name) == Some(name)
            };
            if found {
                return y;
            }
            y += 2.0;
        }
        spin(100);
    }
    -1.0
}

fn label_text(w: W) -> String {
    // SAFETY: a live label
    unsafe { borrowed(g::gtk_label_get_text(w.cast())) }.unwrap_or("").to_string()
}

fn collect(w: W, s: &mut String) {
    // SAFETY: a live widget tree
    unsafe {
        if is_a(w.cast(), g::gtk_separator_get_type()) {
            s.push_str("|-");
        }
        if is_a(w.cast(), g::gtk_button_get_type()) {
            let row = g::gtk_button_get_child(w.cast());
            let label = g::gtk_widget_get_first_child(row);
            let key = g::gtk_widget_get_next_sibling(label);
            s.push_str(&format!("|{}", label_text(label)));
            if !key.is_null() {
                s.push_str(&format!(" ({})", label_text(key)));
            }
            return;
        }
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            collect(c, s);
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
}

/// The menu at the row name (None: below the rows): its entries "|label
/// (key)", separators "|-"; None without a menu. Left open.
fn menu_at(name: Option<&str>) -> Option<String> {
    let y = name.map_or(550.0, row_y);
    assert!(y >= 0.0);
    // SAFETY: a live gesture
    unsafe {
        gobject::g_signal_emit_by_name(gesture(BUTTON_SECONDARY).cast(), c"pressed".as_ptr(), 1 as c_int, 30.0f64, y)
    };
    spin(30);
    let pop = popover();
    if pop.is_null() {
        return None;
    }
    let mut s = String::new();
    collect(pop, &mut s);
    Some(s)
}

fn popdown() {
    // SAFETY: the popover shown
    unsafe { g::gtk_popover_popdown(popover().cast()) };
}

fn assert_menu(name: Option<&str>, expected: &str) {
    assert_eq!(menu_at(name).as_deref(), Some(expected));
    popdown();
    spin(30);
}

fn first_entry(w: W) -> W {
    // SAFETY: a GType getter
    if is_a(w.cast(), unsafe { g::gtk_entry_get_type() }) {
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
        let page = (*app()).deep_search_page.ptr();
        if page.is_null() {
            return "-".to_string();
        }
        let text = borrowed(g::gtk_editable_get_text(first_entry(page).cast())).unwrap().to_string();
        let root = root();
        text.strip_prefix(root.as_str()).map_or(text.clone(), str::to_string)
    }
}

/// The entry label of the menu at name clicked: what it did
fn click(name: Option<&str>, label: &str) {
    let _ = menu_at(name);
    let pop = popover();
    let mut todo = std::collections::VecDeque::from([pop]);
    let mut found = null_mut();
    // SAFETY: the popover's widget tree
    unsafe {
        while let Some(w) = todo.pop_front() {
            if is_a(w.cast(), g::gtk_button_get_type())
                && label_text(g::gtk_widget_get_first_child(g::gtk_button_get_child(w.cast()))) == label
            {
                found = w;
                break;
            }
            let mut c = g::gtk_widget_get_first_child(w);
            while !c.is_null() {
                todo.push_back(c);
                c = g::gtk_widget_get_next_sibling(c);
            }
        }
    }
    assert!(!found.is_null(), "no entry {label}");
    calls_clear();
    // SAFETY: a live button; the popover
    unsafe {
        gobject::g_signal_emit_by_name(found.cast(), c"clicked".as_ptr());
        assert_eq!(g::gtk_widget_get_visible(pop), 0); // closed first, the entry run after
    }
    spin(100);
}

fn selected_name() -> Option<String> {
    // SAFETY: the app; a live row
    unsafe {
        let row = tree_nav_selected(app_static(app()));
        if row.is_null() { None } else { borrowed((*row).name).map(str::to_string) }
    }
}

fn set_mode(mode: c_int) {
    // SAFETY: the app
    unsafe { (*app()).default_editor_mode.set(mode) };
}

fn base_dir() -> String {
    // SAFETY: the app
    unsafe { crate::support::text(&(*app()).base_dir).as_deref() }.unwrap_or("(null)").to_string()
}

fn n_pages() -> c_int {
    // SAFETY: the app's notebook
    unsafe { g::gtk_notebook_get_n_pages((*app()).notebook.ptr().cast()) }
}

const FOLDER_MENU: &str = "|New File… (a)|New Folder… (Shift+A)|-|Open Terminal Here|Disk Usage (Shift+S)|\
                           Search Here (Shift+F)|Bookmark… (Ctrl+D)|-|Copy Name|Copy Path";
const TAIL: &str = "|-|Rename… (F2)|Move to Trash… (Delete)|-|Copy Name|Copy Path";

fn menus() {
    if no_display() {
        return;
    }
    setup();
    let text = format!("|Open (Enter / e)|Open in Side Panel{TAIL}|-|Select for Compare|-|Bookmark… (Ctrl+D)");
    assert_menu(Some("a.txt"), &text);
    assert_eq!(selected_name().as_deref(), Some("a.txt"));
    let binary = format!("|Open (Enter)|Open With Default App{TAIL}|-|Bookmark… (Ctrl+D)");
    assert_menu(Some("data.bin"), &binary);
    // The kind the preview read for the file it shows (the real
    // preview_state): a text
    // SAFETY: the app; the selected row's path
    unsafe {
        preview_state_set_file(app_static(app()), (*tree_nav_selected(app_static(app()))).path, c"data.bin".as_ptr());
        preview_state_set_detected(app_static(app()), FILE_KIND_TEXT, null(), null());
    }
    let shown = format!("|Open (Enter / e)|Open in Side Panel{TAIL}|-|Select for Compare|-|Bookmark… (Ctrl+D)");
    assert_menu(Some("data.bin"), &shown);
    // SAFETY: the app
    unsafe { preview_state_set_file(app_static(app()), null(), null()) };
    // An HTML page: in a browser tab when there are browser tabs
    if browser_available() != 0 {
        assert_menu(Some("page.html"),
                    "|Open (Enter / e)|Open in Side Panel|Open in Browser Tab|-|Rename… (F2)|\
                     Move to Trash… (Delete)|-|Copy Name|Copy Path|-|Select for Compare|-|Bookmark… (Ctrl+D)");
    } else {
        assert_menu(Some("page.html"),
                    "|Open (Enter / e)|Open in Side Panel|-|Rename… (F2)|Move to Trash… (Delete)|-|\
                     Copy Name|Copy Path|-|Select for Compare|-|Bookmark… (Ctrl+D)");
    }
    assert_menu(Some("data.bin"), &binary); // not an HTML page
    assert_menu(Some("sub"), "|Open (Enter)|Open Terminal Here|Disk Usage (Shift+S)|Search Here (Shift+F)|-|\
                              Rename… (F2)|Move to Trash… (Delete)|-|Copy Name|Copy Path|-|Bookmark… (Ctrl+D)");
    // Below the rows, ".": the folder shown's; nothing selected below
    assert_menu(None, FOLDER_MENU);
    assert_eq!(selected_name(), None);
    // SAFETY: the app
    unsafe { (*app()).show_hidden.set(true) };
    show("");
    assert_menu(Some("."), FOLDER_MENU);
    assert_eq!(selected_name().as_deref(), Some("."));
    // The side panel's key by the mode
    set_mode(EDITOR_MODE_VIM);
    assert!(menu_at(Some("a.txt")).unwrap().contains("|Open in Side Panel (t)|"));
    popdown();
    set_mode(EDITOR_MODE_ORGMODE);
    assert!(menu_at(Some("a.txt")).unwrap().contains("|Open in Side Panel (C-o)|"));
    popdown();
    // Compare with the file chosen, not itself
    let other = at("sub/s.txt");
    select_compare(Some(&other));
    assert!(menu_at(Some("a.txt")).unwrap().contains("|Select for Compare|Compare with “s.txt”|-|"));
    popdown();
    let this = at("a.txt");
    select_compare(Some(&this));
    assert!(!menu_at(Some("a.txt")).unwrap().contains("Compare with"));
    popdown();
    select_compare(None);
    // In a git repository
    show("repo");
    assert_menu(Some("r.txt"), "|Open (Enter / e)|Open in Side Panel (C-o)|-|Rename… (F2)|Move to Trash… (Delete)|-|\
                                Copy Name|Copy Git Relative Path|Copy Path|-|Select for Compare|Compare with HEAD|-|\
                                Git History|-|Bookmark… (Ctrl+D)");
    assert_menu(None, "|New File… (a)|New Folder… (Shift+A)|-|Open Terminal Here|Disk Usage (Shift+S)|\
                       Search Here (Shift+F)|Bookmark… (Ctrl+D)|-|Copy Name|Copy Git Relative Path|Copy Path");
    // A move to undo
    let (from, to) = (at("repo/m1"), at("repo/m2"));
    // (the C ignored the result)
    let _ = std::fs::write(&from, "m");
    assert!(file_moves_rename(app_static(app()), from.as_bytes(), to.as_bytes()).is_ok());
    assert!(menu_at(None).unwrap().ends_with("|Copy Path|-|Undo (u)"));
    popdown();
    drop(file_moves_undo(app_static(app())));
    // The popovers closed go away
    spin(50);
    assert_eq!(n_popovers(), 0);
    // Another view: no menu
    // SAFETY: the app
    unsafe { (*app()).sidebar_view.set(SIDEBAR_VIEW_REMOTE) };
    assert_eq!(menu_at(Some("r.txt")), None);
}

fn actions() {
    if no_display() {
        return;
    }
    setup();
    click(Some("a.txt"), "Open");
    assert_eq!(calls(), "[editor a.txt]");
    click(Some("a.txt"), "Open in Side Panel");
    assert_eq!(calls(), "[side a.txt][at /a.txt]");
    click(Some("data.bin"), "Open With Default App");
    assert_eq!(calls(), "[launch /data.bin]");
    LAUNCH_ERROR.set(1);
    click(Some("data.bin"), "Open With Default App");
    assert_eq!(calls(), "[launch /data.bin]");
    LAUNCH_ERROR.set(2);
    click(Some("data.bin"), "Open With Default App");
    assert_eq!(calls(), "[launch /data.bin][notice Cannot open with the default application: no application]");
    // On a remote machine: refused
    let target = SshTarget { host: c"files-menu-test-host".as_ptr(), user: null(), port: 0, identity_file: null() };
    let root_c = cstr(&root());
    // SAFETY: C strings, a live target
    unsafe { vfs_mount(root_c.as_ptr(), &target, c"/srv".as_ptr()) };
    click(Some("data.bin"), "Open With Default App");
    // SAFETY: a C string
    vfs_unmount(root_c.to_bytes());
    assert_eq!(calls(), "[notice Opening with another application is not available on a remote machine yet]");
    if browser_available() != 0 {
        let n = n_pages();
        click(Some("page.html"), "Open in Browser Tab");
        assert_eq!(n_pages(), n + 1);
        // SAFETY: the app's notebook and its page
        unsafe {
            let nb = (*app()).notebook.ptr().cast::<g::GtkNotebook>();
            let tab = g::gtk_notebook_get_nth_page(nb, n);
            let uri = borrowed(browser_page_uri(tab)).unwrap().to_string();
            assert!(uri.starts_with("file:///") && uri.ends_with("/page.html"), "{uri}");
            g::gtk_notebook_remove_page(nb, n);
        }
        assert_eq!(calls(), "[notice fake view 1]"); // the stand-in's notice
        calls_clear();
    }
    click(Some("a.txt"), "Rename…");
    assert_eq!(calls(), "[dialog Rename File]");
    click(Some("a.txt"), "Move to Trash…");
    assert_eq!(calls(), "[dialog Delete File]");
    click(Some("a.txt"), "Copy Name");
    assert_eq!(calls(), "[notice Copied “a.txt”]");
    click(Some("a.txt"), "Copy Path");
    assert_eq!(calls(), format!("[notice Copied “{}/a.txt”]", root()));
    click(Some("a.txt"), "Bookmark…");
    assert_eq!(calls(), "[dialog Add Bookmark]");
    click(Some("a.txt"), "Select for Compare");
    assert_eq!(calls(), "[notice Selected “a.txt” for compare]");
    let this = at("a.txt");
    // SAFETY: the app; the path borrowed
    assert_eq!(unsafe { borrowed(diff_tab_selected_for_compare(app_static(app()))) }, Some(this.as_str()));
    let other = at("sub/s.txt");
    select_compare(Some(&other));
    click(Some("a.txt"), "Compare with “s.txt”");
    let mut out = calls();
    assert!(diff_tab_spy::take(WIN.get(), &mut out));
    assert_eq!(out, format!("[diff s.txt ↔ a.txt|{other}|{this}|+1  -1  · 1 hunk|s|text]"));
    click(Some("sub"), "Open Terminal Here");
    assert_eq!(calls(), "");
    #[cfg(have_vte)]
    {
        note("terminal in", terminal_spy::next().as_deref());
        assert_eq!(calls(), "[terminal in /sub]");
    }
    click(Some("sub"), "Search Here");
    assert_eq!(calls(), "");
    assert_eq!(deep_folder(), "/sub");
    click(Some("sub"), "Open");
    // SAFETY: the app's tree, a live row
    assert!(unsafe { explorer_tree_is_expanded((*app()).tree.ptr().cast(), tree_nav_selected(app_static(app()))) } != 0);
    let pages = n_pages();
    click(Some("sub"), "Disk Usage");
    assert_eq!(n_pages(), pages + 1);
    // The folder shown's menu: on the folder
    click(None, "Open Terminal Here");
    assert_eq!(calls(), "");
    #[cfg(have_vte)]
    {
        note("terminal in", terminal_spy::next().as_deref());
        assert_eq!(calls(), "[terminal in ]");
    }
    click(None, "Search Here");
    assert_eq!(calls(), "");
    assert_eq!(deep_folder(), "");
    click(None, "Copy Name");
    let base = std::path::Path::new(&root()).file_name().unwrap().to_str().unwrap().to_string();
    assert_eq!(calls(), format!("[notice Copied “{base}”]"));
    click(None, "New File…");
    assert_eq!(calls(), "[dialog New File]");
    click(None, "New Folder…");
    assert_eq!(calls(), "[dialog New Folder]");
    // In the repository
    show("repo");
    click(Some("r.txt"), "Compare with HEAD");
    let mut out = calls();
    assert!(diff_tab_spy::take(WIN.get(), &mut out));
    assert_eq!(out, "[diff r.txt (HEAD)|r.txt (HEAD)|r.txt (Working Tree)|+1  -0  · 1 hunk||r]");
    click(Some("r.txt"), "Copy Git Relative Path");
    assert_eq!(calls(), "[notice Copied “r.txt”]");
    show("repo/d");
    click(Some("x.txt"), "Copy Git Relative Path");
    assert_eq!(calls(), "[notice Copied “d/x.txt”]");
    show("repo");
    click(Some("r.txt"), "Git History");
    assert_eq!(calls(), ""); // no Git tab here
    // Undo
    let (from, to) = (at("repo/m1"), at("repo/m2"));
    // (the C ignored the result)
    let _ = std::fs::write(&from, "m");
    assert!(file_moves_rename(app_static(app()), from.as_bytes(), to.as_bytes()).is_ok());
    click(None, "Undo");
    assert_eq!(calls(), "[notice Renamed back to “m1”]");
    assert!(std::path::Path::new(&from).exists());
    let _ = std::fs::remove_file(&from);
}

fn press_side(side: *mut g::GtkGesture) {
    // SAFETY: a live gesture
    unsafe { gobject::g_signal_emit_by_name(side.cast(), c"pressed".as_ptr(), 1 as c_int, 10.0f64, 10.0f64) };
}

fn side_buttons() {
    if no_display() {
        return;
    }
    setup();
    show("sub");
    let side = gesture(0);
    assert!(!side.is_null());
    BUTTON.set(8);
    press_side(side);
    assert_eq!(base_dir(), root());
    BUTTON.set(9);
    press_side(side);
    assert!(base_dir().ends_with("/sub"));
    calls_clear();
    press_side(side);
    assert_eq!(calls(), "[notice No later folder]");
    // Another button: left to the others
    calls_clear();
    BUTTON.set(2);
    press_side(side);
    assert_eq!(calls(), "");
    assert!(base_dir().ends_with("/sub"));
    BUTTON.set(-1);
}
