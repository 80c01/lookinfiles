//! status_bar: the explorer bar, the top-bar notice and the preview bar
//! over a real explorer of a Git repository of the test (git_utils,
//! git_state, preview_state, preview_location are the real ones). The
//! branch with its changes and upstream counts, and its tooltip; the sort
//! label (clamped) and its click; the notice in the explorer bar or in the
//! top bar, with or without Undo; the preview bar of a selected file,
//! folder and bookmark (size, type, encoding, date), of an editor tab's
//! file, and only under the preview page; the location at the cursor; the
//! branches popover (rows, Ctrl+Q, a checkout); status_bar_free(). Needs a
//! display: skipped without one.

use crate::support::display::no_display;
use crate::support::{borrowed, cstr, owned, setenv, skip, tmp_dir, Suite};
use glib::ffi as gffi;
use glib::gobject_ffi as gobject;
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use gtk4::gdk::ffi as gdk;
use gtk4::gio::ffi as gio;
use lookin::chrome::status_bar::*;
use lookin::core::app_events::*;
use lookin::core::app_types::{AppData, EditorTab};
use lookin::explorer::explorer_row::{explorer_row_child, explorer_row_n_children, ExplorerRow};
use lookin::explorer::explorer_tree::*;
use lookin::explorer::file_list::on_tree_row_toggled;
use lookin::explorer::file_list_nav::reload_directory;
use lookin::explorer::file_moves::file_moves_rename;
use lookin::explorer::tree_nav::select_row;
use lookin::git::git_state::{git_state_free, git_state_new};
use lookin::preview::preview_doc::{preview_doc_add_path, preview_doc_free, preview_doc_new};
use lookin::preview::preview_location::preview_location_shown;
use lookin::preview::preview_state::{preview_state_set_detected, preview_state_set_file};
use lookin::widgets::dialog::app_dialog_window_overlay_new;
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int, c_uint};
use std::path::Path;
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "status_bar",
    display: true,
    cases: &[
        ("branch", branch_case),
        ("sort", sort_case),
        ("notice", notice_case),
        ("preview_bar", preview_bar_case),
        ("branches", branches_case),
        ("free", free_case),
    ],
    init: Some(init),
    fini: Some(fini),
};

/// APP_EVENT_GIT_STATUS_CHANGED, APP_EVENT_PREVIEW_LOCATION (app_events.h)
const APP_EVENT_GIT_STATUS_CHANGED: c_int = 7;
const APP_EVENT_PREVIEW_LOCATION: c_int = 17;
/// SIDEBAR_VIEW_FILES, SIDEBAR_VIEW_BOOKMARKS (app_types.h)
const SIDEBAR_VIEW_FILES: c_int = 0;
const SIDEBAR_VIEW_BOOKMARKS: c_int = 1;
/// FILE_KIND_TEXT (file_types.h)
const FILE_KIND_TEXT: c_int = 0;

thread_local! {
    static ROOT: RefCell<String> = const { RefCell::new(String::new()) };
    static APP: Cell<*mut AppData> = const { Cell::new(null_mut()) };
    static WIN: Cell<*mut GtkWidget> = const { Cell::new(null_mut()) };
    static EXPLORER_BAR: Cell<*mut GtkWidget> = const { Cell::new(null_mut()) };
    static NOTICE_BOX: Cell<*mut GtkWidget> = const { Cell::new(null_mut()) };
    static PREVIEW_BAR: Cell<*mut GtkWidget> = const { Cell::new(null_mut()) };
    static EVENTS: RefCell<String> = const { RefCell::new(String::new()) };
    static HAVE_GIT: Cell<bool> = const { Cell::new(false) };
}

fn root() -> String {
    ROOT.with(|r| r.borrow().clone())
}

fn app() -> *mut AppData {
    APP.get()
}

fn events() -> String {
    EVENTS.with(|e| e.borrow().clone())
}

fn clear_events() {
    EVENTS.with(|e| e.borrow_mut().clear());
}

fn push(s: &str) {
    EVENTS.with(|e| e.borrow_mut().push_str(s));
}

unsafe extern "C" fn on_status(a: *mut AppData) {
    push("[status]");
    // SAFETY: the AppData of the event
    unsafe { update_status_bar(a) };
}

unsafe extern "C" fn on_quit(_a: *mut AppData) {
    push("[quit]");
}

unsafe extern "C" fn on_git(_a: *mut AppData) {
    push("[git]");
}

unsafe extern "C" fn on_location(a: *mut AppData) {
    // SAFETY: the AppData of the event
    unsafe { status_bar_show_location(a) };
}

fn spin(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        // SAFETY: GTK initialized
        if unsafe { gffi::g_main_context_iteration(null_mut(), 0) } == 0 {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

/// The folder listed again, its scan waited for
fn reload() {
    let r = cstr(&root());
    // SAFETY: the AppData, a C string
    unsafe { reload_directory(app(), r.as_ptr()) };
    let end = Instant::now() + Duration::from_secs(10);
    while row_named("big.bin").is_null() && Instant::now() < end {
        // SAFETY: GTK initialized
        if unsafe { gffi::g_main_context_iteration(null_mut(), 0) } == 0 {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    spin(50);
}

fn write_file(rel: &str, data: &[u8]) {
    let p = Path::new(&root()).join(rel);
    let _ = std::fs::create_dir_all(p.parent().unwrap());
    let _ = std::fs::write(&p, data);
    let c = cstr(p.to_str().unwrap());
    let t = libc::utimbuf { actime: 1000000000, modtime: 1000000000 };
    // SAFETY: a C string, a utimbuf
    unsafe { libc::utime(c.as_ptr(), &t) };
}

fn git(args: &str) -> bool {
    let cmd = format!("git -C '{}' -c user.name=t -c user.email=t@t -c init.defaultBranch=main {args}", root());
    let c = cstr(&cmd);
    let mut status: c_int = 0;
    // SAFETY: a C string, the status written
    let ok = unsafe { gffi::g_spawn_command_line_sync(c.as_ptr(), null_mut(), null_mut(), &mut status, null_mut()) } != 0;
    ok && status == 0
}

/// The n-th child of w
fn child(w: *mut GtkWidget, n: i32) -> *mut GtkWidget {
    // SAFETY: the children of a live widget
    unsafe {
        let mut c = g::gtk_widget_get_first_child(w);
        let mut i = 0;
        while i < n && !c.is_null() {
            c = g::gtk_widget_get_next_sibling(c);
            i += 1;
        }
        c
    }
}

fn branch() -> *mut GtkWidget {
    child(EXPLORER_BAR.get(), 0)
}

fn notice() -> *mut GtkWidget {
    child(EXPLORER_BAR.get(), 1)
}

fn undo() -> *mut GtkWidget {
    child(EXPLORER_BAR.get(), 2)
}

fn sort() -> *mut GtkWidget {
    child(EXPLORER_BAR.get(), 3)
}

/// Preview bar: selection, location, spacer, size, mtime, type, encoding
fn pv(n: i32) -> *mut GtkWidget {
    child(PREVIEW_BAR.get(), n)
}

fn text(label: *mut GtkWidget) -> String {
    // SAFETY: a live label
    unsafe { borrowed(g::gtk_label_get_text(label.cast())) }.unwrap().to_owned()
}

fn tooltip(w: *mut GtkWidget) -> Option<String> {
    // SAFETY: a live widget
    unsafe { borrowed(g::gtk_widget_get_tooltip_text(w)) }.map(str::to_owned)
}

fn visible(w: *mut GtkWidget) -> bool {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_visible(w) != 0 }
}

fn setup() {
    if !app().is_null() {
        return;
    }
    clear_events();
    // SAFETY: a zeroed AppData (as g_new0) kept to the end, set up as the
    // C test does; on_tree_row_toggled has row-toggled's signature
    unsafe {
        let app = gffi::g_malloc0(std::mem::size_of::<AppData>()) as *mut AppData;
        APP.set(app);
        (*app).expanded_paths = gffi::g_hash_table_new_full(Some(gffi::g_str_hash), Some(gffi::g_str_equal), Some(gffi::g_free), None).cast();
        (*app).num_workspaces = 1;
        (*app).tree = explorer_tree_new().cast();
        (*app).tree_view = explorer_tree_get_widget((*app).tree.cast());
        gobject::g_signal_connect_data(
            (*app).tree.cast(),
            c"row-toggled".as_ptr(),
            Some(std::mem::transmute::<*const (), unsafe extern "C" fn()>(on_tree_row_toggled as *const ())),
            app.cast(),
            None,
            0,
        );
        (*app).text_view = g::gtk_text_view_new();
        (*app).buffer = g::gtk_text_view_get_buffer((*app).text_view.cast());
        (*app).notebook = g::gtk_notebook_new();
        g::gtk_notebook_append_page((*app).notebook.cast(), (*app).text_view, g::gtk_label_new(c"Preview".as_ptr()));
        g::gtk_notebook_append_page((*app).notebook.cast(), g::gtk_label_new(c"2".as_ptr()), g::gtk_label_new(c"Two".as_ptr()));
        (*app).viewer_box = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
        g::gtk_box_append((*app).viewer_box.cast(), (*app).notebook);
        let preview_bar = create_preview_bar(app);
        PREVIEW_BAR.set(preview_bar);
        g::gtk_box_append((*app).viewer_box.cast(), preview_bar);
        (*app).left_vbox = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
        let scroll = g::gtk_scrolled_window_new();
        g::gtk_widget_set_size_request(scroll, 300, 300);
        g::gtk_scrolled_window_set_child(scroll.cast(), (*app).tree_view);
        g::gtk_box_append((*app).left_vbox.cast(), scroll);
        let explorer_bar = create_explorer_bar(app);
        EXPLORER_BAR.set(explorer_bar);
        g::gtk_box_append((*app).left_vbox.cast(), explorer_bar);
        let notice_box = create_topbar_notice(app);
        NOTICE_BOX.set(notice_box);
        let outer = g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0);
        g::gtk_box_append(outer.cast(), notice_box);
        let bx = g::gtk_box_new(g::GTK_ORIENTATION_HORIZONTAL, 0);
        g::gtk_box_append(bx.cast(), (*app).left_vbox);
        g::gtk_box_append(bx.cast(), (*app).viewer_box);
        g::gtk_box_append(outer.cast(), bx);
        let win = g::gtk_window_new();
        WIN.set(win);
        g::gtk_window_set_default_size(win.cast(), 800, 500);
        g::gtk_window_set_child(win.cast(), app_dialog_window_overlay_new(outer));
        g::gtk_window_present(win.cast());
        (*app).window = win.cast();
        app_events_subscribe(app, APP_EVENT_STATUS_CHANGED, Some(on_status));
        app_events_subscribe(app, APP_EVENT_QUIT, Some(on_quit));
        app_events_subscribe(app, APP_EVENT_GIT_STATUS_CHANGED, Some(on_git));
        app_events_subscribe(app, APP_EVENT_PREVIEW_LOCATION, Some(on_location));
        (*app).sidebar_view = SIDEBAR_VIEW_FILES;
        let r = cstr(&root());
        (*app).base_dir = gffi::g_strdup(r.as_ptr());
    }
    reload();
}

fn row_named(name: &str) -> *mut ExplorerRow {
    // SAFETY: the tree's root row and its children
    unsafe {
        let r = explorer_tree_get_root((*app()).tree.cast());
        for i in 0..explorer_row_n_children(r) {
            let c = explorer_row_child(r, i as c_uint);
            if borrowed((*c).name) == Some(name) {
                return c;
            }
        }
    }
    null_mut()
}

fn set_git(changes: bool, upstream: bool, ahead: c_uint, behind: c_uint) {
    // SAFETY: the AppData's state replaced; a table of strings it takes
    unsafe {
        let app = app();
        git_state_free((*app).git_state.cast());
        let statuses = gffi::g_hash_table_new_full(Some(gffi::g_str_hash), Some(gffi::g_str_equal), Some(gffi::g_free), Some(gffi::g_free));
        if changes {
            let p = cstr(Path::new(&root()).join("a.txt").to_str().unwrap());
            gffi::g_hash_table_insert(statuses, gffi::g_strdup(p.as_ptr()).cast(), gffi::g_strdup(c"M".as_ptr()).cast());
        }
        let r = cstr(&root());
        (*app).git_state = git_state_new(statuses.cast(), r.as_ptr(), upstream as c_int, ahead, behind).cast();
    }
}

fn update() {
    // SAFETY: the AppData
    unsafe { update_status_bar(app()) };
}

fn branch_case() {
    if no_display() {
        return;
    }
    setup();
    if !HAVE_GIT.get() {
        skip("no git");
        return;
    }
    set_git(false, false, 0, 0);
    update();
    assert!(visible(branch()));
    assert_eq!(text(branch()), "⎇ main");
    assert_eq!(tooltip(branch()).as_deref(), Some("Git Branch: main\nClick to view branches"));
    set_git(true, true, 2, 1);
    update();
    assert_eq!(text(branch()), "⎇ main * ↑2 ↓1");
    assert_eq!(
        tooltip(branch()).as_deref(),
        Some("Git Branch: main (uncommitted modifications)\n2 commits ahead, 1 commit behind upstream\nClick to view branches")
    );
    set_git(false, true, 1, 0);
    update();
    assert_eq!(tooltip(branch()).as_deref(), Some("Git Branch: main\n1 commit ahead of upstream\nClick to view branches"));
    set_git(false, true, 0, 3);
    update();
    assert_eq!(text(branch()), "⎇ main ↓3");
    assert_eq!(tooltip(branch()).as_deref(), Some("Git Branch: main\n3 commits behind upstream\nClick to view branches"));
    set_git(false, true, 0, 0);
    update();
    assert_eq!(tooltip(branch()).as_deref(), Some("Git Branch: main\nUp to date with upstream\nClick to view branches"));
    // Another view: no branch, no sort
    // SAFETY: the AppData
    unsafe { (*app()).sidebar_view = SIDEBAR_VIEW_BOOKMARKS };
    update();
    assert!(!visible(branch()));
    assert!(!visible(sort()));
    // SAFETY: the AppData
    unsafe { (*app()).sidebar_view = SIDEBAR_VIEW_FILES };
    update();
}

/// A click (pressed 1, 1.0, 1.0) on w's click gestures
fn press(w: *mut GtkWidget) {
    // SAFETY: the widget's controllers (kept by it); pressed (gint,
    // gdouble, gdouble)
    unsafe {
        let ctl = g::gtk_widget_observe_controllers(w);
        for i in 0..gio::g_list_model_get_n_items(ctl) {
            let c = gio::g_list_model_get_item(ctl, i);
            if gobject::g_type_check_instance_is_a(c.cast(), g::gtk_gesture_click_get_type()) != 0 {
                gobject::g_signal_emit_by_name(c.cast(), c"pressed".as_ptr(), 1 as c_int, 1.0f64, 1.0f64);
            }
            gobject::g_object_unref(c.cast());
        }
        gobject::g_object_unref(ctl.cast());
    }
}

fn sort_case() {
    if no_display() {
        return;
    }
    setup();
    const SORTS: [(c_int, &str, &str); 6] = [
        (0, "⇅ Name", "Sorted by Name — Click to Change (o)"),
        (1, "⇅ Date", "Sorted by Date (Newest First) — Click to Change (o)"),
        (2, "⇅ Size", "Sorted by Size (Largest First) — Click to Change (o)"),
        (3, "⇅ Ext", "Sorted by Extension — Click to Change (o)"),
        (9, "⇅ Ext", "Sorted by Extension — Click to Change (o)"),
        (-2, "⇅ Name", "Sorted by Name — Click to Change (o)"),
    ];
    for (mode, label, tip) in SORTS {
        // SAFETY: the AppData
        unsafe { (*app()).sort_mode = mode };
        update();
        assert!(visible(sort()));
        assert_eq!(text(sort()), label);
        assert_eq!(tooltip(sort()).as_deref(), Some(tip));
    }
    // Its click: the next mode
    // SAFETY: the AppData
    unsafe { (*app()).sort_mode = 1 };
    press(sort());
    // SAFETY: the AppData
    unsafe {
        assert_eq!((*app()).sort_mode, 2);
        (*app()).sort_mode = 0;
    }
    reload();
}

fn app_notice_text(t: Option<&str>, undo: bool) {
    let c = t.map(cstr);
    // SAFETY: the AppData, NULL or a C string
    unsafe { app_notice(app(), c.as_ref().map_or(null(), |c| c.as_ptr()), undo as c_int) };
}

fn notice_case() {
    if no_display() {
        return;
    }
    setup();
    app_notice_text(Some("Moved to the trash"), true);
    assert!(visible(notice()));
    assert_eq!(text(notice()), "Moved to the trash");
    assert!(visible(undo()));
    assert!(!visible(NOTICE_BOX.get()));
    app_notice_text(Some("Done"), false);
    assert!(!visible(undo()));
    // The explorer hidden: in the top bar
    // SAFETY: the AppData's widgets
    unsafe { g::gtk_widget_set_visible((*app()).left_vbox, 0) };
    app_notice_text(Some("Renamed"), true);
    assert!(visible(NOTICE_BOX.get()));
    // SAFETY: the notice box's children
    unsafe {
        assert_eq!(text(g::gtk_widget_get_first_child(NOTICE_BOX.get())), "Renamed");
        assert!(visible(g::gtk_widget_get_last_child(NOTICE_BOX.get())));
    }
    assert!(!visible(notice()));
    // SAFETY: the AppData's widgets
    unsafe { g::gtk_widget_set_visible((*app()).left_vbox, 1) };
    app_notice_text(None, false);
    assert!(!visible(notice()));
    assert!(!visible(NOTICE_BOX.get()));
    // Undo clicked: the rename undone
    let from = Path::new(&root()).join("m1.txt");
    let to = Path::new(&root()).join("m2.txt");
    let _ = std::fs::write(&from, "m");
    let (f, t) = (cstr(from.to_str().unwrap()), cstr(to.to_str().unwrap()));
    // SAFETY: the AppData, C strings, no error wanted
    assert!(unsafe { file_moves_rename(app(), f.as_ptr(), t.as_ptr(), null_mut()) } != 0);
    app_notice_text(Some("Renamed"), true);
    // SAFETY: the undo button
    unsafe { gobject::g_signal_emit_by_name(undo().cast(), c"clicked".as_ptr()) };
    assert!(from.exists());
    let _ = std::fs::remove_file(&from);
    reload();
}

fn select_named(name: &str) {
    // SAFETY: the AppData, a row of its tree
    unsafe { select_row(app(), row_named(name)) };
}

fn preview_bar_case() {
    if no_display() {
        return;
    }
    setup();
    let app = app();
    // Nothing selected: only the bar
    // SAFETY: the AppData's tree
    unsafe { explorer_tree_unselect_all((*app).tree.cast()) };
    update();
    assert!(!visible(pv(0)));
    assert!(!visible(pv(3)));
    // A file
    select_named("big.bin");
    update();
    assert!(visible(pv(0)));
    assert_eq!(text(pv(0)), "big.bin");
    let full = Path::new(&root()).join("big.bin").to_str().unwrap().to_owned();
    let full_c = cstr(&full);
    assert_eq!(tooltip(pv(0)), Some(full.clone()));
    assert_eq!(text(pv(3)), "3.0\u{a0}kB");
    assert!(visible(pv(4)));
    // SAFETY: a date time, freed here; the text owned
    let date = unsafe {
        let dt = gffi::g_date_time_new_from_unix_local(1000000000);
        let d = owned(gffi::g_date_time_format(dt, c"Modified %Y-%m-%d %H:%M:%S".as_ptr()));
        gffi::g_date_time_unref(dt);
        d
    };
    assert_eq!(tooltip(pv(4)), date);
    assert_eq!(text(pv(5)), "BIN");
    assert!(!visible(pv(6)));
    // Previewed: its detected kind and encoding
    // SAFETY: the AppData, C strings
    unsafe {
        preview_state_set_file(app, full_c.as_ptr(), c"big.bin".as_ptr());
        preview_state_set_detected(app, FILE_KIND_TEXT, c"UTF-8".as_ptr(), c"text/plain".as_ptr());
    }
    update();
    assert!(visible(pv(6)));
    assert_eq!(text(pv(6)), "UTF-8");
    // A folder: a date, no size
    select_named("sub");
    update();
    assert_eq!(text(pv(5)), "Folder");
    assert!(!visible(pv(3)));
    assert!(visible(pv(4)));
    // An editor tab's file shown, not selected: the bar is the file's
    // SAFETY: the AppData's tree
    unsafe { explorer_tree_unselect_all((*app).tree.cast()) };
    // SAFETY: a zeroed EditorTab (as {0}), its strings kept by the case
    let mut tab: EditorTab = unsafe { std::mem::zeroed() };
    tab.path = full_c.as_ptr() as *mut c_char;
    tab.name = c"tab-name".as_ptr() as *mut c_char;
    // SAFETY: the AppData; the tab lives to the list's end below
    unsafe {
        (*app).editors = gffi::g_list_append(null_mut(), (&mut tab as *mut EditorTab).cast()).cast();
        preview_state_set_file(app, full_c.as_ptr(), null());
    }
    update();
    assert_eq!(text(pv(0)), "tab-name");
    // SAFETY: the AppData, C strings
    unsafe { preview_state_set_file(app, full_c.as_ptr(), c"shown".as_ptr()) };
    update();
    assert_eq!(text(pv(0)), "shown");
    // SAFETY: the list of one tab
    unsafe {
        gffi::g_list_free((*app).editors.cast());
        (*app).editors = null_mut();
    }
    // The location at the cursor
    // SAFETY: a document freed here, the AppData's buffer
    unsafe {
        let doc = preview_doc_new();
        preview_doc_add_path(doc, 0, c"$.a".as_ptr());
        g::gtk_text_buffer_set_text((*app).buffer.cast(), c"{\"a\": 1}\n".as_ptr(), -1);
        preview_location_shown(app, doc, full_c.as_ptr());
        preview_doc_free(doc);
    }
    assert!(visible(pv(1)));
    assert_eq!(text(pv(1)), "$.a");
    // SAFETY: the AppData, a C string
    unsafe {
        preview_location_shown(app, null(), full_c.as_ptr());
    }
    assert!(!visible(pv(1)));
    // SAFETY: the AppData
    unsafe { preview_state_set_file(app, null(), null()) };
    // Another page: the bar hidden
    // SAFETY: the AppData's notebook
    unsafe { g::gtk_notebook_set_current_page((*app).notebook.cast(), 1) };
    update();
    assert!(!visible(PREVIEW_BAR.get()));
    // SAFETY: the AppData's notebook
    unsafe { g::gtk_notebook_set_current_page((*app).notebook.cast(), 0) };
    update();
    assert!(visible(PREVIEW_BAR.get()));
}

fn is_a(w: *mut GtkWidget, t: glib::ffi::GType) -> bool {
    // SAFETY: a live widget
    unsafe { gobject::g_type_check_instance_is_a(w.cast(), t) != 0 }
}

fn children(w: *mut GtkWidget) -> Vec<*mut GtkWidget> {
    let mut out = Vec::new();
    // SAFETY: the children of a live widget
    unsafe {
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            out.push(c);
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    out
}

fn popover() -> *mut GtkWidget {
    // SAFETY: GTK types
    let t = unsafe { g::gtk_popover_get_type() };
    children(branch()).into_iter().find(|c| is_a(*c, t) && visible(*c)).unwrap_or(null_mut())
}

/// The button of w with tooltip tip (depth first)
fn find_button(w: *mut GtkWidget, tip: &str) -> *mut GtkWidget {
    for c in children(w) {
        // SAFETY: GTK types
        if is_a(c, unsafe { g::gtk_button_get_type() }) && tooltip(c).as_deref() == Some(tip) {
            return c;
        }
        let f = find_button(c, tip);
        if !f.is_null() {
            return f;
        }
    }
    null_mut()
}

fn count_buttons(w: *mut GtkWidget) -> i32 {
    // SAFETY: GTK types
    let t = unsafe { g::gtk_button_get_type() };
    children(w).into_iter().map(|c| if is_a(c, t) { 1 } else { count_buttons(c) }).sum()
}

fn press_branch() {
    press(branch());
}

fn head() -> Option<String> {
    std::fs::read_to_string(Path::new(&root()).join(".git").join("HEAD")).ok()
}

fn branches_case() {
    if no_display() {
        return;
    }
    setup();
    if !HAVE_GIT.get() {
        skip("no git");
        return;
    }
    set_git(false, false, 0, 0);
    update();
    press_branch();
    let p = popover();
    assert!(!p.is_null());
    // main (current), feature; a separator, then origin/dev
    let n = count_buttons(p);
    let feature = find_button(p, "Switch to branch feature");
    let current = find_button(p, "Currently checked out branch");
    assert!(!find_button(p, "Switch to remote tracking branch origin/dev").is_null());
    assert_eq!(n, 3);
    assert!(!feature.is_null());
    assert!(!current.is_null());
    // SAFETY: a live button
    assert!(unsafe { g::gtk_widget_has_css_class(current, c"menu-item-current".as_ptr()) } != 0);
    // Ctrl+Q: closed, quit asked
    clear_events();
    let mut any = false;
    // SAFETY: the popover's controllers (kept by it); key-pressed (guint,
    // guint, GdkModifierType) returns a gboolean
    unsafe {
        let ctl = g::gtk_widget_observe_controllers(p);
        let mut i = 0;
        while i < gio::g_list_model_get_n_items(ctl) && !any {
            let c = gio::g_list_model_get_item(ctl, i);
            if gobject::g_type_check_instance_is_a(c.cast(), g::gtk_event_controller_key_get_type()) != 0 {
                let mut taken: gffi::gboolean = 0;
                gobject::g_signal_emit_by_name(c.cast(), c"key-pressed".as_ptr(), gdk::GDK_KEY_a as c_uint, 0 as c_uint, gdk::GDK_CONTROL_MASK, &mut taken as *mut gffi::gboolean);
                assert_eq!(taken, 0);
                gobject::g_signal_emit_by_name(c.cast(), c"key-pressed".as_ptr(), gdk::GDK_KEY_q as c_uint, 0 as c_uint, gdk::GDK_CONTROL_MASK, &mut taken as *mut gffi::gboolean);
                any = taken != 0;
            }
            gobject::g_object_unref(c.cast());
            i += 1;
        }
        gobject::g_object_unref(ctl.cast());
    }
    assert!(any);
    assert_eq!(events(), "[quit]");
    spin(50);
    assert!(popover().is_null());
    // Again; feature clicked: checked out in a thread
    press_branch();
    assert!(!popover().is_null());
    let feature = find_button(popover(), "Switch to branch feature");
    assert!(!feature.is_null());
    clear_events();
    // SAFETY: a live button
    unsafe { gobject::g_signal_emit_by_name(feature.cast(), c"clicked".as_ptr()) };
    let end = Instant::now() + Duration::from_secs(5);
    while !events().contains("[git]") && Instant::now() < end {
        // SAFETY: GTK initialized
        unsafe { gffi::g_main_context_iteration(null_mut(), 0) };
    }
    assert_eq!(head().as_deref(), Some("ref: refs/heads/feature\n"));
    assert_eq!(text(notice()), "Switched to branch “feature”");
    assert_eq!(text(branch()), "⎇ feature");
    spin(50);
    assert!(popover().is_null());
    // Pressed twice: shown, then closed
    press_branch();
    assert!(!popover().is_null());
    press_branch();
    spin(50);
    assert!(popover().is_null());
}

fn free_case() {
    if no_display() {
        return;
    }
    setup();
    // SAFETY: the AppData, NULL
    unsafe {
        status_bar_free(app());
        assert!((*app()).status_bars.is_null());
        update_status_bar(app());
        status_bar_show_location(app());
        update_status_bar(null_mut());
    }
}

fn init() {
    setenv("LANGUAGE", "C");
    setenv("TZ", "UTC");
    let root = tmp_dir("status_bar-XXXXXX");
    ROOT.with(|r| *r.borrow_mut() = root.to_str().unwrap().to_owned());
    let home = root.join(".home");
    setenv("HOME", home.to_str().unwrap());
    let data = home.join(".data");
    setenv("XDG_DATA_HOME", data.to_str().unwrap());
    setenv("XDG_CONFIG_HOME", data.to_str().unwrap());
    setenv("PATH", "/usr/bin:/bin");
    write_file("a.txt", b"text\n");
    write_file("big.bin", &[0u8; 3000]);
    write_file("sub/s.txt", b"s\n");
    write_file(".gitignore", b".home/\nm1.txt\nm2.txt\n");
    HAVE_GIT.set(
        git("init -q")
            && git("add -A")
            && git("commit -q -m one")
            && git("branch feature")
            && git("update-ref refs/remotes/origin/dev HEAD"),
    );
}

fn fini() {
    let _ = std::process::Command::new("rm").arg("-rf").arg(root()).status();
}
