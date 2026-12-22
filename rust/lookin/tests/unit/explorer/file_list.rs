//! Unit tests of file_list (rust/lookin/src/explorer/file_list.rs and
//! file_list_nav.rs) on a folder of the test: the rows of a listing
//! (folders first, hidden entries left out, a placeholder in a folder not
//! read yet, an empty or unreadable folder), a folder read when expanded
//! and dropped when collapsed, the listing merged when read again (the rows
//! kept, the selection too), the hidden entries and the sort order, reload
//! and navigate (a file: its folder with it selected), the parent folder
//! and the history, reveal (inside: its folders expanded; outside: its
//! folder shown), Enter on each kind of row (a video: its tab in the real
//! editor panel), the collapse / expand toggle, the other views, and the
//! Git badges (read after the listing, updated in place). The file shown it
//! forgets is seen in the real preview_state; the files opened are seen by
//! the editor's open hook. Needs a display: skipped without one.

use crate::support::display::no_display;
use crate::support::{borrowed, cstr, iterate, owned, setenv, tmp_dir, Suite};
use gtk4::ffi as g;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use lookin::core::app_events::{app_events_subscribe, app_notice, app_notice_get, APP_EVENT_CHROME_CHANGED,
                               APP_EVENT_LAYOUT_CHANGED, APP_EVENT_LAYOUT_REBUILT, APP_EVENT_STATUS_CHANGED};
use lookin::core::app_types::AppData;
use lookin::editor::editor::editor_set_open_hook;
use lookin::explorer::explorer_row::{explorer_row_child, explorer_row_is, explorer_row_n_children, ExplorerRow};
use lookin::explorer::explorer_tree::{explorer_tree_get_root, explorer_tree_get_selected, explorer_tree_get_widget,
                                      explorer_tree_is_expanded, explorer_tree_new, explorer_tree_set_expanded,
                                      explorer_tree_unselect_all};
use lookin::explorer::file_list::{cancel_git_status_scan, files_any_expanded, on_tree_row_toggled, populate_tree,
                                  refresh_git_status_in_place, toggle_collapse_expand_files};
use lookin::explorer::file_list_nav::{activate_selected_entry, cancel_listing_scans, check_listing, cycle_sort_mode,
                                      go_back_directory, go_forward_directory, go_history_directory,
                                      go_to_parent_directory, navigate_to_path, on_row_activated, refresh_listing,
                                      refresh_listing_with_path, reload_directory, reveal_path_in_tree,
                                      toggle_bookmarks_view, toggle_hidden_files, toggle_remote_view};
use lookin::explorer::tree_nav::{select_row, tree_nav_selected};
use lookin::preview::preview_state::{preview_state_path, preview_state_set_detected, preview_state_set_file};
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int, c_void};
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "file_list",
    display: true,
    cases: &[
        ("listing", listing),
        ("hidden_and_sort", hidden_and_sort),
        ("merge", merge),
        ("navigation", navigation),
        ("reveal", reveal),
        ("activate", activate),
        ("views", views),
        ("git", git_case),
    ],
    init: Some(init),
    fini: Some(fini),
    ..Suite::BASE
};

// SidebarView of app_types.rs
use lookin::core::app_types::{SIDEBAR_VIEW_BOOKMARKS, SIDEBAR_VIEW_FILES, SIDEBAR_VIEW_REMOTE};
// FileKind of file_types.rs
use lookin::core::file_types::{FILE_KIND_TEXT, FILE_KIND_VIDEO};

type Row = *mut ExplorerRow;
type Tree = *mut c_void;

thread_local! {
    static CALLS: RefCell<String> = const { RefCell::new(String::new()) };
    /// the folder of the test
    static ROOT: RefCell<String> = const { RefCell::new(String::new()) };
    static APP: Cell<*mut AppData> = const { Cell::new(null_mut()) };
    static TREE: Cell<Tree> = const { Cell::new(null_mut()) };
}

fn init() {
    setenv("LANGUAGE", "C");
    let root = tmp_dir("file-list-XXXXXX").to_str().unwrap().to_string();
    // The trash and the configuration: the test's
    let data = format!("{root}/data");
    setenv("XDG_DATA_HOME", &data);
    setenv("XDG_CONFIG_HOME", &data);
    setenv("GIT_CONFIG_NOSYSTEM", "1");
    ROOT.set(root);
    make_tree();
}

fn fini() {
    let app = APP.get();
    if !app.is_null() {
        // SAFETY: the app
        unsafe { cancel_listing_scans(app) };
    }
    let locked = at("d/locked");
    // (the C ignored the result)
    let _ = std::fs::set_permissions(&locked, std::os::unix::fs::PermissionsExt::from_mode(0o700));
    let root = ROOT.with_borrow(String::clone);
    let _ = std::process::Command::new("rm").args(["-rf", &root]).status();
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

fn tree() -> Tree {
    TREE.get()
}

fn rel(path: *const c_char) -> String {
    // SAFETY: NULL or a C string
    match unsafe { borrowed(path) } {
        None => "(null)".to_string(),
        Some(p) => {
            let root = ROOT.with_borrow(String::clone);
            p.strip_prefix(root.as_str()).unwrap_or(p).to_string()
        }
    }
}

/// reload_directory() forgets the file shown (the real preview_state): a
/// marker file is put in the preview, and the next event (or the calls
/// cleared) logs its loss with the folder shown then
const MARK: &std::ffi::CStr = c"/fltest-mark";

unsafe fn note_reload(app: *mut AppData) {
    // SAFETY: the app
    unsafe {
        if preview_state_path(app).is_null() {
            calls_push(&format!("[reload {}]", rel((*app).base_dir.cstring().as_deref().map_or(std::ptr::null(), std::ffi::CStr::as_ptr))));
            preview_state_set_file(app, MARK.as_ptr(), c"mark".as_ptr());
        }
    }
}

/// The editor's open hook (a file without a tab): the file opened
unsafe extern "C" fn on_open(_app: *mut AppData, name: *const c_char, path: *const c_char,
                             _dedicated: glib::gboolean) -> glib::gboolean {
    // SAFETY: C strings
    calls_push(&format!("[editor {} {}]", unsafe { borrowed(name) }.unwrap_or("(null)"), rel(path)));
    glib::GTRUE
}

unsafe extern "C" fn on_chrome(app: *mut AppData) {
    // SAFETY: the app
    unsafe { note_reload(app) };
    calls_push("[chrome]");
}

unsafe extern "C" fn on_status(app: *mut AppData) {
    // SAFETY: the app; the notice kept by app_events
    let n = unsafe { borrowed(app_notice_get(app, null_mut(), null_mut())) };
    calls_push(&format!("[status {}]", n.unwrap_or("-")));
}

unsafe extern "C" fn on_layout(_app: *mut AppData) {
    calls_push("[layout]");
}

unsafe extern "C" fn on_rebuilt(_app: *mut AppData) {
    calls_push("[rebuilt]");
}

unsafe extern "C" fn on_selection(t: Tree, _data: *mut c_void) {
    // SAFETY: the tree; its selected row
    let label = unsafe {
        let row = explorer_tree_get_selected(t);
        if row.is_null() { "-".to_string() } else { borrowed((*row).label).unwrap().to_string() }
    };
    calls_push(&format!("[selection {label}]"));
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

/// The scans done (a directory listing, a level, git)
fn settle() {
    spin(300);
    let mut i = 0;
    // SAFETY: the app
    while i < 100 && unsafe { (*app()).dir_scan_pending.get() } {
        spin(50);
        i += 1;
    }
    spin(300);
}

fn at(r: &str) -> String {
    ROOT.with_borrow(|root| format!("{root}/{r}"))
}

fn write_file(r: &str, text: &str) {
    let p = at(r);
    // (the C ignored failures here)
    let _ = std::fs::create_dir_all(std::path::Path::new(&p).parent().unwrap());
    let _ = std::fs::write(&p, text);
}

fn git(dir: &str, args: &[&str]) {
    // (the C ignored the result)
    let _ = std::process::Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(args)
        .current_dir(at(dir))
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
}

fn n_children(row: Row) -> u32 {
    // SAFETY: a live row
    unsafe { explorer_row_n_children(row) }
}

fn child(row: Row, i: u32) -> Row {
    // SAFETY: a live row
    unsafe { explorer_row_child(row, i) }
}

fn is_expanded(row: Row) -> bool {
    // SAFETY: the tree, a live row
    unsafe { explorer_tree_is_expanded(tree(), row) != 0 }
}

fn set_expanded(row: Row, expanded: bool) {
    // SAFETY: the tree, a live row
    unsafe { explorer_tree_set_expanded(tree(), row, expanded as glib::gboolean) };
}

fn root_row() -> Row {
    // SAFETY: the tree
    unsafe { explorer_tree_get_root(tree()) }
}

/// The rows below parent: " name" (a folder "name/", expanded "+{...}", a
/// badge "[M]")
fn rows_text(s: &mut String, parent: Row) {
    for i in 0..n_children(parent) {
        let c = child(parent, i);
        // SAFETY: a live row and its strings
        unsafe {
            let dir = explorer_row_is(c, c"dir".as_ptr()) != 0;
            s.push_str(&format!(" {}{}", borrowed((*c).label).unwrap(), if dir { "/" } else { "" }));
            if !(*c).badge.is_null() && *(*c).badge != 0 {
                let mut plain: *mut c_char = null_mut();
                gtk4::pango::ffi::pango_parse_markup((*c).badge, -1, 0, null_mut(), &mut plain, null_mut(), null_mut());
                s.push_str(&format!("[{}]", owned(plain).unwrap_or_default()));
            }
        }
        if is_expanded(c) {
            s.push_str("+{");
            rows_text(s, c);
            s.push_str(" }");
        }
    }
}

fn rows() -> String {
    let mut s = String::new();
    rows_text(&mut s, root_row());
    s
}

/// Listings and git badges arrive asynchronously: under load (make check)
/// they may land after settle(), so poll up to 5 s before comparing
fn assert_rows(expected: &str) {
    let mut text = rows();
    let end = now() + 5_000_000;
    while text != expected && now() < end {
        spin(50);
        text = rows();
    }
    assert_eq!(text, expected);
}

/// The row of path (relative to the folder of the test)
fn find_in(parent: Row, path: &str) -> Row {
    for i in 0..n_children(parent) {
        let c = child(parent, i);
        // SAFETY: a live row
        if unsafe { borrowed((*c).path) } == Some(path) {
            return c;
        }
        let r = find_in(c, path);
        if !r.is_null() {
            return r;
        }
    }
    null_mut()
}

fn find(r: &str) -> Row {
    find_in(root_row(), &at(r))
}

fn selected() -> String {
    // SAFETY: the app
    let row = unsafe { tree_nav_selected(app()) };
    // SAFETY: a live row
    if row.is_null() { "-".to_string() } else { rel(unsafe { (*row).path }) }
}

fn expanded_text() -> String {
    let mut keys = Vec::new();
    // SAFETY: the app's set of paths
    unsafe {
        let mut it: glib::GHashTableIter = std::mem::zeroed();
        glib::g_hash_table_iter_init(&mut it, (*app()).expanded_paths);
        let mut k: glib::gpointer = null_mut();
        while glib::g_hash_table_iter_next(&mut it, &mut k, null_mut()) != 0 {
            keys.push(rel(k as *const c_char));
        }
    }
    keys.sort();
    keys.iter().map(|k| format!(" {k}")).collect()
}

fn assert_expanded(expected: &str) {
    assert_eq!(expanded_text(), expected);
}

fn make_tree() {
    write_file("d/a/x.txt", "x\n");
    write_file("d/a/sub/s.c", "int s;\n");
    let _ = std::fs::create_dir_all(at("d/b"));
    write_file("d/locked/l.txt", "l\n");
    let _ = std::fs::set_permissions(at("d/locked"), std::os::unix::fs::PermissionsExt::from_mode(0));
    write_file("d/f.txt", "text\n");
    write_file("d/.hid.txt", "h\n");
    write_file("d/z.zip", "PK\x03\x04");
    const MP4: [u8; 16] = [0, 0, 0, 0x18, b'f', b't', b'y', b'p', b'i', b's', b'o', b'm', 0, 0, 0, 0];
    let _ = std::fs::write(at("d/movie.mp4"), MP4);
    const PNG: [u8; 12] = [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n', 0, 0, 0, 0];
    let _ = std::fs::write(at("d/pic.png"), PNG);
    // A repository: README changed, lib/l.c committed, new.txt untracked
    write_file("repo/README", "readme\n");
    write_file("repo/lib/l.c", "int l;\n");
    git("repo", &["init", "-q"]);
    git("repo", &["add", "README", "lib/l.c"]);
    git("repo", &["commit", "-q", "-m", "c"]);
    write_file("repo/README", "changed\n");
    write_file("repo/new.txt", "new\n");
}

/// The video tab shown in the editor panel (the real video_tab and
/// editor_notebooks): its name and path, read from its label (icon, name;
/// the path as tooltip)
fn video_tab_shown() -> String {
    // SAFETY: the app's widgets
    unsafe {
        let nb = g::gtk_widget_get_first_child((*app()).editor_box.ptr());
        if nb.is_null() || gobject::g_type_check_instance_is_a(nb.cast(), g::gtk_notebook_get_type()) == 0 {
            return "none".to_string();
        }
        let page = g::gtk_notebook_get_nth_page(nb.cast(), g::gtk_notebook_get_current_page(nb.cast()));
        let label = g::gtk_notebook_get_tab_label(nb.cast(), page);
        let name = g::gtk_widget_get_next_sibling(g::gtk_widget_get_first_child(label));
        format!(
            "[video {} {}] of {}",
            borrowed(g::gtk_label_get_label(name.cast())).unwrap(),
            rel(g::gtk_widget_get_tooltip_text(label)),
            g::gtk_notebook_get_n_pages(nb.cast())
        )
    }
}

unsafe fn connect(object: *mut c_void, signal: &std::ffi::CStr, handler: *const (), data: *mut c_void) -> u64 {
    // SAFETY: handler has the signal's signature
    unsafe {
        let handler = std::mem::transmute::<*const (), unsafe extern "C" fn()>(handler);
        gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None, 0) as u64
    }
}

fn setup(dir: &str) {
    if app().is_null() {
        calls_clear();
        // SAFETY: GTK started; a zeroed AppData given its widgets (kept, as in the C)
        unsafe {
            editor_set_open_hook(Some(on_open));
            let app = crate::support::app::app_new();
            APP.set(app);
            (*app).expanded_paths = glib::g_hash_table_new_full(Some(glib::g_str_hash), Some(glib::g_str_equal),
                                                                Some(glib::g_free), None);
            (*app).num_workspaces.set(1);
            let t = explorer_tree_new();
            TREE.set(t);
            (*app).tree.set_ptr(t.cast());
            (*app).tree_view.set_ptr(explorer_tree_get_widget(t));
            connect(t.cast(), c"row-toggled", on_tree_row_toggled as *const (), app.cast());
            connect(t.cast(), c"row-activated", on_row_activated as *const (), app.cast());
            crate::support::app::with_viewer(app);
            (*app).preview_stack.set_ptr(g::gtk_stack_new());
            g::gtk_stack_add_named((*app).preview_stack.ptr().cast(), (*app).text_view.ptr(), c"text".as_ptr());
            crate::support::app::with_notebook(app);
            g::gtk_notebook_append_page((*app).notebook.ptr().cast(), (*app).preview_stack.ptr(), null_mut());
            g::gtk_notebook_append_page((*app).notebook.ptr().cast(), g::gtk_label_new(c"x".as_ptr()), null_mut());
            g::gtk_box_append((*app).viewer_box.ptr().cast(), (*app).notebook.ptr());
            let scroll = g::gtk_scrolled_window_new();
            g::gtk_scrolled_window_set_child(scroll.cast(), (*app).tree_view.ptr());
            let bx = g::gtk_box_new(g::GTK_ORIENTATION_HORIZONTAL, 0);
            g::gtk_box_append(bx.cast(), scroll);
            g::gtk_box_append(bx.cast(), (*app).viewer_box.ptr());
            (*app).editor_box.set_ptr(g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0)); // video tabs
            g::gtk_box_append(bx.cast(), (*app).editor_box.ptr());
            let win = g::gtk_window_new();
            g::gtk_window_set_default_size(win.cast(), 600, 900);
            g::gtk_window_set_child(win.cast(), bx);
            g::gtk_window_present(win.cast());
            (*app).window.set_ptr(win.cast());
            app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, Some(on_chrome));
            app_events_subscribe(app, APP_EVENT_STATUS_CHANGED, Some(on_status));
            app_events_subscribe(app, APP_EVENT_LAYOUT_CHANGED, Some(on_layout));
            app_events_subscribe(app, APP_EVENT_LAYOUT_REBUILT, Some(on_rebuilt));
        }
    }
    let app = app();
    // SAFETY: the app
    unsafe { cancel_listing_scans(app) };
    settle();
    // SAFETY: the app
    unsafe {
        glib::g_hash_table_remove_all((*app).expanded_paths);
        (*app).sidebar_view.set(SIDEBAR_VIEW_FILES);
        (*app).show_hidden.set(false);
        (*app).sort_mode.set(0);
        (*app).base_dir.set(lookin::glib::take(crate::support::app::gstr(&at(dir))).as_deref()); // first: the git scan that follows reads it
        let d = cstr(&at(dir));
        populate_tree(app, d.as_ptr(), 0, 0);
    }
    settle();
    // SAFETY: the app
    unsafe {
        app_notice(app, null(), 0);
        note_reload(app);
    }
    calls_clear();
}

/// note_reload() then the calls cleared
fn reset_calls() {
    // SAFETY: the app
    unsafe { note_reload(app()) };
    calls_clear();
}

fn with_path(path: &str, f: unsafe extern "C" fn(*mut AppData, *const c_char)) {
    let p = cstr(&at(path));
    // SAFETY: the app, a C string
    unsafe { f(app(), p.as_ptr()) };
}

fn base_dir() -> String {
    // SAFETY: the app
    rel(unsafe { (*app()).base_dir.cstring().as_deref().map_or(std::ptr::null(), std::ffi::CStr::as_ptr) })
}

fn call(f: unsafe extern "C" fn(*mut AppData)) {
    // SAFETY: the app
    unsafe { f(app()) };
}

fn any_expanded() -> bool {
    // SAFETY: the app
    unsafe { files_any_expanded(app()) != 0 }
}

fn listing() {
    if no_display() {
        return;
    }
    setup("d");
    // Folders first, a placeholder in each; no hidden entry
    assert_rows(" a/ b/ locked/ f.txt movie.mp4 pic.png z.zip");
    // A folder read when expanded, kept as expanded
    set_expanded(find("d/a"), true);
    settle();
    assert_rows(" a/+{ sub/ x.txt } b/ locked/ f.txt movie.mp4 pic.png z.zip");
    assert_expanded(" /d/a");
    assert_eq!(calls(), "[layout]");
    // An empty folder, an unreadable one
    set_expanded(find("d/b"), true);
    set_expanded(find("d/locked"), true);
    settle();
    assert_rows(" a/+{ sub/ x.txt } b/+{   (empty) } locked/+{   (cannot read directory) } f.txt movie.mp4 pic.png z.zip");
    // A subfolder expanded, then its parent collapsed: both forgotten, the
    // parent's rows dropped
    set_expanded(find("d/a/sub"), true);
    settle();
    assert_expanded(" /d/a /d/a/sub /d/b /d/locked");
    set_expanded(find("d/a"), false);
    settle();
    assert_expanded(" /d/b /d/locked");
    assert_eq!(n_children(find("d/a")), 1);
    // SAFETY: a live row
    assert!(unsafe { (*find("d/a")).loaded } == 0);
    // Collapsed before its level is read: left collapsed and not read
    set_expanded(find("d/a"), true);
    set_expanded(find("d/a"), false);
    settle();
    assert_eq!(n_children(find("d/a")), 1);
    // SAFETY: a live row
    assert!(unsafe { (*find("d/a")).loaded } == 0);
    // The collapse / expand toggle: something expanded, so all collapse;
    // every folder forgotten, one not shown too (no row collapsed then)
    set_expanded(find("d/b"), false);
    set_expanded(find("d/locked"), false);
    // SAFETY: the app's set of paths takes the string
    unsafe { glib::g_hash_table_add((*app()).expanded_paths, crate::support::app::gstr(&at("d/gone")).cast()) };
    assert!(any_expanded());
    call(toggle_collapse_expand_files);
    settle();
    assert_expanded("");
    set_expanded(find("d/b"), true);
    set_expanded(find("d/locked"), true);
    settle();
    assert!(any_expanded());
    call(toggle_collapse_expand_files);
    settle();
    assert!(!any_expanded());
    assert_expanded("");
    // then every folder below the root expanded
    call(toggle_collapse_expand_files);
    settle();
    assert!(any_expanded());
    assert!(calls().contains("[layout]"));
    // SAFETY: NULL allowed
    assert!(unsafe { files_any_expanded(null_mut()) } == 0);
    // An empty root folder: no "(empty)" row at the top
    with_path("d/b", reload_directory);
    settle();
    assert_rows("");
}

fn hidden_and_sort() {
    if no_display() {
        return;
    }
    setup("d");
    call(toggle_hidden_files);
    settle();
    // SAFETY: the app
    assert!(unsafe { (*app()).show_hidden.get() });
    assert_rows(" ./ a/ b/ locked/ .hid.txt f.txt movie.mp4 pic.png z.zip"); // the folder itself too
    // SAFETY: a live row
    assert!(unsafe { (*child(root_row(), 0)).children }.is_null()); // not expandable
    assert!(calls().contains("[chrome]"));
    call(toggle_hidden_files);
    settle();
    assert_rows(" a/ b/ locked/ f.txt movie.mp4 pic.png z.zip");
    reset_calls();
    // SAFETY: the app
    let before = unsafe { (*app()).sort_mode.get() };
    call(cycle_sort_mode);
    settle();
    // SAFETY: the app
    assert_ne!(unsafe { (*app()).sort_mode.get() }, before);
    assert!(calls().contains("[status"));
}

fn select(row: Row) {
    // SAFETY: the app, a live row
    unsafe { select_row(app(), row) };
}

fn unlink(r: &str) {
    // (the C ignored the result)
    let _ = std::fs::remove_file(at(r));
}

fn merge() {
    if no_display() {
        return;
    }
    setup("d");
    set_expanded(find("d/a"), true);
    settle();
    select(find("d/f.txt"));
    let kept = find("d/a/x.txt");
    let folder = find("d/a");
    // A file made: the listing merged, the rows there kept
    write_file("d/a/y.txt", "y\n");
    write_file("d/g.txt", "g\n");
    call(refresh_listing);
    settle();
    assert_rows(" a/+{ sub/ x.txt y.txt } b/ locked/ f.txt g.txt movie.mp4 pic.png z.zip");
    assert!(find("d/a/x.txt") == kept);
    assert!(find("d/a") == folder);
    assert_eq!(selected(), "/d/f.txt");
    // Nothing changed: a check leaves everything
    reset_calls();
    call(check_listing);
    settle();
    assert!(find("d/a/x.txt") == kept);
    assert_eq!(selected(), "/d/f.txt");
    // SAFETY: NULL allowed
    unsafe { check_listing(null_mut()) };
    // Removed: their rows go
    unlink("d/a/y.txt");
    unlink("d/g.txt");
    // refresh_listing_with_path: that entry selected
    with_path("d/a/x.txt", refresh_listing_with_path);
    settle();
    assert_rows(" a/+{ sub/ x.txt } b/ locked/ f.txt movie.mp4 pic.png z.zip");
    assert_eq!(selected(), "/d/a/x.txt");
    // Read again during a workspace switch, a file made, the entry selected
    // kept: the selection told again (the preview shows this workspace's)
    write_file("d/n.txt", "");
    // SAFETY: the tree; the handler disconnected below
    let id = unsafe { connect(tree().cast(), c"selection-changed", on_selection as *const (), null_mut()) };
    reset_calls();
    // SAFETY: the app
    unsafe { (*app()).switching_ws.set(true) };
    with_path("d/a/x.txt", refresh_listing_with_path);
    // SAFETY: the app
    unsafe { (*app()).switching_ws.set(false) };
    settle();
    unlink("d/n.txt");
    // SAFETY: our handler
    unsafe { gobject::g_signal_handler_disconnect(tree().cast(), id as _) };
    assert_eq!(selected(), "/d/a/x.txt");
    assert!(calls().contains("[selection x.txt]"));
    // Many changes at once: the level made again, the expansion kept
    set_expanded(find("d/a/sub"), true);
    settle();
    // SAFETY: our reference, dropped below
    let old = unsafe { gobject::g_object_ref(find("d/f.txt").cast()) } as Row;
    for i in 0..70 {
        write_file(&format!("d/m{i:02}"), "");
    }
    call(refresh_listing);
    settle();
    assert!(!find("d/m69").is_null());
    assert!(is_expanded(find("d/a")));
    assert!(find("d/f.txt") != old);
    assert!(is_expanded(find("d/a/sub"))); // below too
    // SAFETY: our reference
    unsafe { gobject::g_object_unref(old.cast()) };
    for i in 0..70 {
        unlink(&format!("d/m{i:02}"));
    }
}

fn notice() -> Option<String> {
    // SAFETY: the app; the notice kept by app_events
    unsafe { borrowed(app_notice_get(app(), null_mut(), null_mut())).map(str::to_string) }
}

fn navigation() {
    if no_display() {
        return;
    }
    setup("d");
    with_path("d/a", reload_directory);
    settle();
    assert_eq!(base_dir(), "/d/a");
    assert!(calls().starts_with("[chrome][reload /d/a]"));
    assert_rows(" sub/ x.txt");
    assert_eq!(selected(), "/d/a/sub");
    // The folder shown, given as app->base_dir (which the reload frees):
    // read again
    write_file("d/a/y.txt", "y\n");
    // SAFETY: the app; its own base_dir, as in the C
    unsafe { reload_directory(app(), (*app()).base_dir.cstring().as_deref().map_or(std::ptr::null(), std::ffi::CStr::as_ptr)) };
    settle();
    assert_eq!(base_dir(), "/d/a");
    assert_rows(" sub/ x.txt y.txt");
    unlink("d/a/y.txt");
    // Not a folder: nothing
    with_path("d/missing", reload_directory);
    assert_eq!(base_dir(), "/d/a");
    // The parent: the folder left selected
    call(go_to_parent_directory);
    settle();
    assert_eq!(base_dir(), "/d");
    assert_eq!(selected(), "/d/a");
    // A file: its folder, it selected
    with_path("d/a/sub/s.c", navigate_to_path);
    settle();
    assert_eq!(base_dir(), "/d/a/sub");
    assert_eq!(selected(), "/d/a/sub/s.c");
    let s = cstr(&at("d/a/sub/s.c"));
    // SAFETY: NULL allowed
    unsafe { navigate_to_path(null_mut(), s.as_ptr()) };
    // The history: back to /d, its row selected then; forward again
    call(go_back_directory);
    settle();
    assert_eq!(base_dir(), "/d");
    assert_eq!(selected(), "/d/a");
    call(go_forward_directory);
    settle();
    assert_eq!(base_dir(), "/d/a/sub");
    // SAFETY: the app
    unsafe { app_notice(app(), null(), 0) };
    call(go_forward_directory);
    assert_eq!(notice().as_deref(), Some("No later folder"));
    // SAFETY: the app
    unsafe { go_history_directory(app(), 1, 2) };
    settle();
    assert_eq!(base_dir(), "/d/a");
    // back into the parent of the folder shown: the folder selected
    // SAFETY: the app
    unsafe { go_history_directory(app(), 1, 1) };
    settle();
    assert_eq!(base_dir(), "/d");
    // A file not first in its folder: it selected
    with_path("d/f.txt", navigate_to_path);
    settle();
    assert_eq!(selected(), "/d/f.txt");
    // The parent: the folder left selected, not the entry selected before
    with_path("d/b", reload_directory);
    settle();
    call(go_to_parent_directory);
    settle();
    assert_eq!(selected(), "/d/b");
    // Back to a folder that is not the parent, left with nothing selected:
    // its first row, not an entry named as the folder left
    write_file("h/a1/b/f", "");
    write_file("h/b/f", "");
    with_path("h", reload_directory);
    settle();
    // SAFETY: the tree
    unsafe { explorer_tree_unselect_all(tree()) };
    with_path("h/a1/b", reload_directory);
    settle();
    call(go_back_directory);
    settle();
    assert_eq!(base_dir(), "/h");
    assert_eq!(selected(), "/h/a1");
}

fn reveal() {
    if no_display() {
        return;
    }
    setup("d");
    // Inside: its folders expanded, it selected
    with_path("d/a/sub/s.c", reveal_path_in_tree);
    settle();
    assert_eq!(base_dir(), "/d");
    assert_expanded(" /d/a /d/a/sub");
    assert_eq!(selected(), "/d/a/sub/s.c");
    // A folder whose name only starts as the root's: outside
    with_path("d/a", reload_directory);
    settle();
    write_file("d/ab/w.txt", "w\n");
    with_path("d/ab/w.txt", reveal_path_in_tree);
    settle();
    assert_eq!(base_dir(), "/d/ab");
    assert_eq!(selected(), "/d/ab/w.txt");
    let w = cstr(&at("d/ab/w.txt"));
    // SAFETY: NULL allowed
    unsafe { reveal_path_in_tree(null_mut(), w.as_ptr()) };
    let _ = std::process::Command::new("rm").args(["-rf", &at("d/ab")]).status();
}

fn activate() {
    if no_display() {
        return;
    }
    setup("d");
    // A folder: expanded, then collapsed
    select(find("d/a"));
    call(activate_selected_entry);
    settle();
    assert!(is_expanded(find("d/a")));
    call(activate_selected_entry);
    assert!(!is_expanded(find("d/a")));
    // An archive: as a folder
    select(find("d/z.zip"));
    call(activate_selected_entry);
    settle();
    assert!(is_expanded(find("d/z.zip")));
    // A video: a tab of its own
    reset_calls();
    select(find("d/movie.mp4"));
    call(activate_selected_entry);
    assert_eq!(calls(), "[layout][chrome][rebuilt]"); // the editor panel shown
    assert_eq!(video_tab_shown(), "[video movie.mp4 /d/movie.mp4] of 1");
    // as the preview knows it (the file's kind not read again)
    reset_calls();
    let f = cstr(&at("d/f.txt"));
    // SAFETY: the app, C strings
    unsafe {
        preview_state_set_file(app(), f.as_ptr(), c"f.txt".as_ptr());
        preview_state_set_detected(app(), FILE_KIND_VIDEO, null(), null());
    }
    select(find("d/f.txt"));
    call(activate_selected_entry);
    assert_eq!(calls(), "[layout][chrome][rebuilt]");
    assert_eq!(video_tab_shown(), "[video f.txt /d/f.txt] of 2");
    // SAFETY: the app
    unsafe { preview_state_set_detected(app(), FILE_KIND_TEXT, null(), null()) };
    // An image: the viewer shown, the preview in front
    reset_calls();
    // SAFETY: the app's widgets
    unsafe {
        g::gtk_widget_set_visible((*app()).viewer_box.ptr(), 0);
        g::gtk_notebook_set_current_page((*app()).notebook.ptr().cast(), 1);
    }
    select(find("d/pic.png"));
    call(activate_selected_entry);
    // SAFETY: the app's widgets
    unsafe {
        assert!(g::gtk_widget_get_visible((*app()).viewer_box.ptr()) != 0);
        assert_eq!(g::gtk_notebook_get_current_page((*app()).notebook.ptr().cast()), 0);
    }
    assert_eq!(calls(), "[layout][chrome][rebuilt]");
    // A text: the editor (a double click as Enter)
    reset_calls();
    // SAFETY: the tree, a live row
    unsafe { gobject::g_signal_emit_by_name(tree().cast(), c"row-activated".as_ptr(), find("d/f.txt")) };
    assert_eq!(calls(), "[editor f.txt /d/f.txt]");
    assert_eq!(selected(), "/d/f.txt");
    // Nothing selected: nothing
    // SAFETY: the tree
    unsafe { explorer_tree_unselect_all(tree()) };
    reset_calls();
    call(activate_selected_entry);
    assert_eq!(calls(), "");
}

fn sidebar_view() -> c_int {
    // SAFETY: the app
    unsafe { (*app()).sidebar_view.get() }
}

fn views() {
    if no_display() {
        return;
    }
    setup("d");
    call(toggle_bookmarks_view);
    assert_eq!(sidebar_view(), SIDEBAR_VIEW_BOOKMARKS);
    call(toggle_bookmarks_view); // again: back to the files
    settle();
    assert_eq!(sidebar_view(), SIDEBAR_VIEW_FILES);
    call(toggle_remote_view);
    assert_eq!(sidebar_view(), SIDEBAR_VIEW_REMOTE);
    // Back to the files from a view other than the bookmarks: the first row
    // selected, then the listing read again selects the entry selected
    // before
    select(find("d/f.txt"));
    // SAFETY: the tree; the handler disconnected below
    let id = unsafe { connect(tree().cast(), c"selection-changed", on_selection as *const (), null_mut()) };
    reset_calls();
    call(toggle_remote_view);
    settle();
    // SAFETY: our handler
    unsafe { gobject::g_signal_handler_disconnect(tree().cast(), id as _) };
    assert!(calls().contains("[selection a]"));
    call(toggle_remote_view);
    call(toggle_bookmarks_view); // from another view: that view
    assert_eq!(sidebar_view(), SIDEBAR_VIEW_BOOKMARKS);
    // The parent from another view: back to the files
    call(go_to_parent_directory);
    settle();
    assert_eq!(sidebar_view(), SIDEBAR_VIEW_FILES);
    assert_eq!(base_dir(), "/d");
    // SAFETY: NULL allowed
    unsafe { toggle_bookmarks_view(null_mut()) };
}

fn git_case() {
    if no_display() {
        return;
    }
    setup("repo");
    settle();
    assert_rows(" lib/ README[M] new.txt[U]");
    set_expanded(find("repo/lib"), true);
    settle();
    assert_rows(" lib/+{ l.c } README[M] new.txt[U]");
    // A file below changed: its badge and its folder's, in place
    write_file("repo/lib/l.c", "int l2;\n");
    let row = find("repo/lib/l.c");
    call(refresh_git_status_in_place);
    settle();
    assert_rows(" lib/[M]+{ l.c[M] } README[M] new.txt[U]");
    assert!(find("repo/lib/l.c") == row);
    // Staged meanwhile, asked again while it runs: the last state
    call(refresh_git_status_in_place);
    git("repo", &["add", "-A"]);
    call(refresh_git_status_in_place);
    settle();
    assert_rows(" lib/[M]+{ l.c[M] } README[M] new.txt[A]");
    // SAFETY: NULL allowed
    unsafe { refresh_git_status_in_place(null_mut()) };
    call(cancel_git_status_scan);
}
