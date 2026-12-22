//! session on the real session_store, layout_store, editor, editor_session
//! and workspace modules (an explorer tree outside the window; the
//! workspaces' state checked: folder, expanded folders, selection, hidden
//! files, sort, view). Saving at quit (workspaces without a folder
//! skipped, the current one, the selection of the files view only, an
//! unknown machine dropped, expanded folders sorted, the panels; a failure
//! printed), a workspace saved on its own (out of range, no folder), opened
//! in a new workspace (missing, garbage, folder gone, all in use, the
//! panels never all hidden), the session restored (folders gone skipped,
//! the current one shown, the explorer focused), NULL calls. Needs a
//! display: skipped without.

use crate::support::app::{app_new, gstr};
use crate::support::display::{no_display, window};
use crate::support::{borrowed, cstr, setenv, tmp_dir, Suite};
use glib::ffi::{g_hash_table_add, g_hash_table_new_full, g_hash_table_size, GHashTable};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use lookin::core::app_events::{app_events_free, app_events_subscribe, APP_EVENT_LAYOUT_CHANGED};
use lookin::core::app_types::{AppData, VirtualLayout, MAX_VIRTUAL_LAYOUTS};
use crate::support::dialog::app_dialog_window_overlay_new;
use lookin::workspace::session::{session_open_workspace, session_restore, session_save_now, session_save_workspace};
use lookin::workspace::session_store::session_default_path;
use lookin::workspace::workspace::workspace_add;
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_int};
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::sync::OnceLock;

pub const SUITE: Suite = Suite {
    name: "session",
    display: true,
    init: Some(init),
    fini: Some(fini),
    cases: &[
        ("save_now", save_now),
        ("save_workspace", save_workspace),
        ("open_workspace", open_workspace),
        ("restore", restore),
    ],
};

// GIOErrorEnum (gio/gioenums.h)
use gtk4::gio::ffi::G_IO_ERROR_FAILED;
use gtk4::gio::ffi::G_IO_ERROR_NOT_FOUND;

static DIR: OnceLock<PathBuf> = OnceLock::new();

thread_local! {
    static APP: Cell<*mut AppData> = const { Cell::new(null_mut()) };
    static WIN: Cell<*mut GtkWidget> = const { Cell::new(null_mut()) };
    static CHANGED: Cell<i32> = const { Cell::new(0) };
    static PRINTED: RefCell<String> = const { RefCell::new(String::new()) };
}

fn dir() -> &'static Path {
    DIR.get().unwrap()
}

fn d() -> String {
    dir().to_str().unwrap().to_string()
}

fn init() {
    setenv("LANGUAGE", "C");
    let dir = tmp_dir("test-session-XXXXXX");
    setenv("XDG_CONFIG_HOME", dir.to_str().unwrap());
    DIR.set(dir).unwrap();
    for mk in ["a", "b", "b/x"] {
        std::fs::create_dir(path_in(mk)).unwrap();
    }
    write_file("b/two.c", "text\n");
}

fn fini() {
    let status = std::process::Command::new("rm").arg("-rf").arg(dir()).status().unwrap();
    assert!(status.success());
}

fn app() -> *mut AppData {
    APP.get()
}

fn str_set() -> *mut GHashTable {
    // SAFETY: a new table of g_malloc'd strings
    unsafe {
        g_hash_table_new_full(Some(glib::ffi::g_str_hash), Some(glib::ffi::g_str_equal), Some(glib::ffi::g_free), None)
    }
}

fn init_workspace(ws: *mut VirtualLayout) {
    // SAFETY: a workspace of the live AppData
    unsafe {
        (*ws).files_vis.set(true);
        (*ws).preview_vis.set(true);
        (*ws).right_frac.set(0.7);
        (*ws).editor_frac.set(0.5);
        (*ws).expanded_paths = str_set().cast();
    }
}

fn base_name(p: *const c_char) -> String {
    // SAFETY: NULL or a C string of the workspace
    match unsafe { borrowed(p) } {
        Some(p) => Path::new(p).file_name().unwrap().to_str().unwrap().to_string(),
        None => "-".to_string(),
    }
}

/// Workspace i as restored: folder (base name), expanded folders,
/// selection (base name), hidden files, sort, view
fn ws_state(i: usize) -> String {
    // SAFETY: a workspace of the live AppData
    unsafe {
        let ws = &(*app()).workspaces[i];
        format!(
            "{} {} {} {} {} {}",
            base_name(ws.base_dir.cstring().as_deref().map_or(std::ptr::null(), std::ffi::CStr::as_ptr)),
            g_hash_table_size(ws.expanded_paths.cast()),
            base_name(ws.selected_path.cstring().as_deref().map_or(std::ptr::null(), std::ffi::CStr::as_ptr)),
            i32::from(ws.show_hidden.get()),
            ws.sort_mode.get(),
            ws.sidebar_view.get()
        )
    }
}

fn assert_ws(i: usize, want: &str) {
    assert_eq!(ws_state(i), want);
}

unsafe extern "C" fn on_changed(_a: *mut AppData) {
    CHANGED.set(CHANGED.get() + 1);
}

fn path_in(rel: &str) -> PathBuf {
    dir().join(rel)
}

fn gpath(rel: &str) -> *mut c_char {
    gstr(path_in(rel).to_str().unwrap())
}

fn default_path() -> PathBuf {
    PathBuf::from(session_default_path().into_string().unwrap())
}

fn setup(n: c_int) {
    let app = app_new();
    APP.set(app);
    // SAFETY: GTK initialized; the AppData given the widgets the modules use
    unsafe {
        (*app).num_workspaces.set(n);
        (*app).text_view.set_ptr(g::gtk_text_view_new());
        (*app).buffer.set_ptr(glib::gobject_ffi::g_object_ref(g::gtk_text_view_get_buffer((*app).text_view.ptr().cast()).cast()).cast());
        crate::support::app::with_notebook(app);
        (*app).left_vbox.set_ptr(g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0));
        (*app).base_dir.set(lookin::glib::take(gstr(&d())).as_deref());
        (*app).start_dir.set(lookin::glib::take(gstr(&d())).as_deref());
        (*app).expanded_paths = str_set().cast();
        crate::support::app::with_tree(app);
        g::gtk_box_append((*app).left_vbox.ptr().cast(), (*app).tree_view.ptr());
        let bx = g::gtk_box_new(g::GTK_ORIENTATION_HORIZONTAL, 0);
        g::gtk_box_append(bx.cast(), (*app).left_vbox.ptr());
        g::gtk_box_append(bx.cast(), (*app).notebook.ptr());
        g::gtk_box_append(bx.cast(), (*app).text_view.ptr());
        let win = window(app_dialog_window_overlay_new(bx));
        WIN.set(win);
        (*app).window.set_ptr(win.cast());
        for i in 0..n as usize {
            init_workspace(&mut (*app).workspaces[i]);
        }
        app_events_subscribe(app, APP_EVENT_LAYOUT_CHANGED, Some(on_changed));
    }
    CHANGED.set(0);
    let _ = std::fs::remove_file(default_path());
}

fn teardown() {
    let app = app();
    // SAFETY: the AppData and window of setup()
    unsafe {
        // The listing the real workspace started ends with the window
        if !(*app).dir_cancellable.ptr().is_null() {
            gio::ffi::g_cancellable_cancel((*app).dir_cancellable.ptr().cast());
        }
        g::gtk_window_destroy(WIN.get().cast());
        app_events_free(app);
        glib::gobject_ffi::g_object_unref((*app).buffer.ptr().cast());
    }
}

fn session_text() -> Option<String> {
    std::fs::read_to_string(default_path()).ok()
}

unsafe extern "C" fn on_print(text: *const c_char) {
    // SAFETY: the text printed
    let t = unsafe { borrowed(text) }.unwrap_or("").to_string();
    PRINTED.with_borrow_mut(|p| p.push_str(&t));
}

fn save_now_of(app: *mut AppData) {
    session_save_now(app);
}

fn save_now() {
    if no_display() {
        return;
    }
    save_now_of(null_mut());
    setup(3);
    let app = app();
    // Nothing to save: no file
    save_now_of(app);
    assert!(session_text().is_none());
    assert_eq!(CHANGED.get(), 1);
    // SAFETY: workspaces of the live AppData
    unsafe {
        let a = &mut (*app).workspaces[0];
        a.base_dir.set(lookin::glib::take(gpath("a")).as_deref());
        g_hash_table_add(a.expanded_paths.cast(), gpath("a/z").cast());
        g_hash_table_add(a.expanded_paths.cast(), gpath("a/b").cast());
        a.selected_path.set(lookin::glib::take(gpath("a/one.txt")).as_deref());
        a.show_hidden.set(true);
        a.sort_mode.set(2);
        a.remote_id.set(lookin::glib::take(gstr("nowhere")).as_deref()); // no such machine: dropped
        a.files_vis.set(false);
        a.right_orient.set(g::GTK_ORIENTATION_VERTICAL);
        a.main_frac.set(0.25);
        let b = &mut (*app).workspaces[2];
        b.base_dir.set(lookin::glib::take(gpath("b")).as_deref());
        b.selected_path.set(lookin::glib::take(gpath("b/two.c")).as_deref());
        b.sidebar_view.set(1); // bookmarks: no selection kept
        (*app).current_ws.set(2);
    }
    save_now_of(app);
    let text = session_text().expect("the session saved");
    assert!(text.contains("workspaces=2\n"));
    assert!(text.contains("current=2\n"));
    assert!(text.contains(&format!("expanded={}/a/b;{}/a/z;\n", d(), d())));
    assert!(text.contains("one.txt"));
    assert!(!text.contains("two.c"));
    assert!(!text.contains("nowhere"));
    assert!(text.contains("hidden=true\n"));
    assert!(text.contains("sort=2\n"));
    assert!(text.contains("view=1\n"));
    assert!(text.contains("Explorer=false\n"));
    // Stacked in the first workspace's group only
    let second = text.find("[Workspace 2]").expect("a second workspace");
    let below = text.find("TerminalBelow=true\n");
    assert!(below.is_some_and(|b| b < second));
    assert!(!text[second..].contains("TerminalBelow=true\n"));
    assert!(text.contains("ExplorerWidth=0.25"));
    // The current workspace without a folder: the first saved one
    // SAFETY: the live AppData
    unsafe { (*app).current_ws.set(1) };
    save_now_of(app);
    assert!(session_text().unwrap().contains("current=1\n"));
    // Not written: said
    let p = default_path();
    let _ = std::fs::remove_file(&p);
    std::fs::create_dir(&p).unwrap();
    PRINTED.with_borrow_mut(String::clear);
    // SAFETY: the handler put back after the call
    unsafe {
        let old = glib::ffi::g_set_printerr_handler(Some(on_print));
        session_save_now(app);
        glib::ffi::g_set_printerr_handler(old);
    }
    let printed = PRINTED.with_borrow(|p| p.clone());
    assert!(printed.starts_with("[ Could not save the session to "));
    assert!(printed.ends_with(" ]\n"));
    std::fs::remove_dir(&p).unwrap();
    // No workspace at all
    // SAFETY: the live AppData
    unsafe { (*app).num_workspaces.set(0) };
    CHANGED.set(0);
    save_now_of(app);
    assert_eq!(CHANGED.get(), 0);
    // SAFETY: the live AppData
    unsafe { (*app).num_workspaces.set(3) };
    teardown();
}

/// The error of a call kept in e (the first one stays, as in a GError
/// location); true when it is Ok
fn keep(e: &mut Option<glib::Error>, result: Result<(), Option<glib::Error>>) -> bool {
    match result {
        Ok(()) => true,
        Err(err) => {
            if e.is_none() {
                *e = err;
            }
            false
        }
    }
}

/// The error's domain is G_IO_ERROR and its code code
fn assert_io_error(e: &Option<glib::Error>, code: c_int) {
    use glib::translate::IntoGlib;
    // kind() is None for another domain
    assert_eq!(e.as_ref().expect("an error").kind::<gio::IOErrorEnum>().map(|k| k.into_glib()), Some(code));
}

fn message(e: &Option<glib::Error>) -> String {
    e.as_ref().unwrap().message().to_string()
}

fn save_workspace() {
    if no_display() {
        return;
    }
    setup(2);
    let app = app();
    let out = cstr(path_in("saved.ini").to_str().unwrap());
    let mut err: Option<glib::Error> = None;
    assert!(!keep(&mut err, session_save_workspace(null_mut(), 0, &out)));
    assert!(!keep(&mut err, session_save_workspace(app, -1, &out)));
    assert!(!keep(&mut err, session_save_workspace(app, 2, &out)));
    assert!(err.is_none());
    assert_eq!(CHANGED.get(), 0);
    assert!(!keep(&mut err, session_save_workspace(app, 1, &out)));
    assert_io_error(&err, G_IO_ERROR_NOT_FOUND);
    assert_eq!(message(&err), "This workspace has no folder");
    err = None;
    assert!(session_save_workspace(app, 1, &out).is_err());
    // SAFETY: the live AppData
    unsafe { (*app).workspaces[1].base_dir.set(lookin::glib::take(gpath("b")).as_deref())};
    assert!(keep(&mut err, session_save_workspace(app, 1, &out)));
    assert!(err.is_none());
    assert_eq!(CHANGED.get(), 3);
    let text = std::fs::read_to_string(path_in("saved.ini")).unwrap();
    assert!(text.contains("workspaces=1\n"));
    assert!(text.contains("/b\n"));
    std::fs::remove_file(path_in("saved.ini")).unwrap();
    teardown();
}

/// fmt with each %s (or %1$s) replaced by the test's folder
fn fill(fmt: &str) -> String {
    fmt.replace("%1$s", &d()).replace("%s", &d())
}

fn write_file(rel: &str, fmt: &str) {
    std::fs::write(path_in(rel), fill(fmt)).unwrap();
}

/// session_open_workspace(), its error kept in err; a path None is
/// refused as the C refused NULL
fn open(app: *mut AppData, path: Option<&Path>, err: &mut Option<glib::Error>) -> bool {
    let Some(p) = path.map(|p| cstr(p.to_str().unwrap())) else { return false };
    keep(err, session_open_workspace(app, &p))
}

fn open_workspace() {
    if no_display() {
        return;
    }
    setup(1);
    let app = app();
    // SAFETY: the live AppData
    unsafe { (*app).workspaces[0].base_dir.set(lookin::glib::take(gpath("a")).as_deref())};
    let missing = path_in("missing.ini");
    let mut err: Option<glib::Error> = None;
    assert!(!open(null_mut(), Some(&missing), &mut err));
    assert!(!open(app, None, &mut err));
    assert!(err.is_none());
    assert!(!open(app, Some(&missing), &mut err));
    assert_io_error(&err, G_IO_ERROR_NOT_FOUND);
    assert_eq!(message(&err), "The saved workspace is missing or unreadable");
    err = None;
    write_file("garbage.ini", "not a [key file");
    assert!(!open(app, Some(&path_in("garbage.ini")), &mut None));
    write_file("gone.ini", "[Session]\nworkspaces=1\n\n[Workspace 1]\ndir=%s/gone\n");
    assert!(!open(app, Some(&path_in("gone.ini")), &mut err));
    assert_io_error(&err, G_IO_ERROR_NOT_FOUND);
    assert_eq!(message(&err), format!("Folder not found: {}/gone", d()));
    err = None;
    // SAFETY: the live AppData
    let num = || unsafe { (*app).num_workspaces.get() };
    let current = || unsafe { (*app).current_ws.get() };
    assert_eq!(num(), 1);
    // Everything hidden in the file: the preview shown
    write_file(
        "ok.ini",
        "[Session]\nworkspaces=1\n\n[Workspace 1]\ndir=%s/b\nselected=%s/b/two.c\nexpanded=%s/b/x;\n\
         hidden=true\nsort=3\nview=2\nExplorer=false\nPreview=false\nTerminal=false\n\
         EditorPanel=false\nPreviewShare=0.4\n",
    );
    let ok = path_in("ok.ini");
    assert!(open(app, Some(&ok), &mut err));
    assert!(err.is_none());
    assert_eq!(num(), 2);
    assert_eq!(current(), 1);
    assert_ws(1, "b 1 two.c 1 3 2");
    // SAFETY: the live AppData
    unsafe {
        let ws = &(*app).workspaces[1];
        assert!(!ws.files_vis.get());
        assert!(ws.preview_vis.get());
        assert!((ws.right_frac.get() - 0.4).abs() <= 1e-9);
        assert_eq!(ws.right_orient.get(), g::GTK_ORIENTATION_HORIZONTAL);
    }
    // A missing selection is not given
    write_file("nosel.ini", "[Session]\nworkspaces=1\n\n[Workspace 1]\ndir=%s/a\nselected=%s/a/none\n");
    assert!(open(app, Some(&path_in("nosel.ini")), &mut None));
    assert_eq!(num(), 3);
    assert_eq!(current(), 2);
    assert_ws(2, "a 0 - 0 0 0");
    // A machine unknown: added, not restored
    write_file("remote.ini", "[Session]\nworkspaces=1\n\n[Workspace 1]\ndir=/remote/x\nremote=m1\n");
    assert!(!open(app, Some(&path_in("remote.ini")), &mut err));
    assert!(err.is_none());
    assert_eq!(num(), 4); // added in the start folder
    // SAFETY: the live AppData
    assert_eq!(unsafe { crate::support::text(&(*app).workspaces[3].base_dir).as_deref() }, Some(d().as_str()));
    // All in use
    while num() < MAX_VIRTUAL_LAYOUTS as c_int {
        // SAFETY: the live AppData
        unsafe { workspace_add(app) };
    }
    let cur = current();
    assert!(!open(app, Some(&ok), &mut err));
    assert_io_error(&err, G_IO_ERROR_FAILED);
    assert_eq!(message(&err), format!("All {MAX_VIRTUAL_LAYOUTS} workspaces are in use"));
    assert_eq!(num(), MAX_VIRTUAL_LAYOUTS as c_int);
    assert_eq!(current(), cur);
    teardown();
}

fn write_session(fmt: &str) {
    let p = default_path();
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(&p, fill(fmt)).unwrap();
}

fn restore_of(app: *mut AppData) -> bool {
    session_restore(app)
}

fn focus() -> *mut GtkWidget {
    // SAFETY: the live test window
    unsafe { g::gtk_window_get_focus(WIN.get().cast()) }
}

fn hide_explorer_focus_text() {
    // SAFETY: the live AppData's widgets
    unsafe {
        g::gtk_widget_set_visible((*app()).left_vbox.ptr(), 0);
        g::gtk_widget_grab_focus((*app()).text_view.ptr());
    }
}

fn restore() {
    if no_display() {
        return;
    }
    assert!(!restore_of(null_mut()));
    setup(1);
    let num = || unsafe { (*app()).num_workspaces.get() };
    let current = || unsafe { (*app()).current_ws.get() };
    assert!(!restore_of(app()));
    write_session("[Session]\nworkspaces=1\n\n[Workspace 1]\ndir=%s/gone\n");
    assert!(!restore_of(app()));
    assert_eq!(num(), 1);
    // The gone one skipped, the third current
    write_session(
        "[Session]\nworkspaces=3\ncurrent=3\n\n[Workspace 1]\ndir=%s/a\n\n[Workspace 2]\ndir=%s/gone\n\n\
         [Workspace 3]\ndir=%s/b\n",
    );
    assert!(restore_of(app()));
    assert_eq!(num(), 2);
    assert_eq!(current(), 1);
    assert_ws(0, "a 0 - 0 0 0");
    assert_ws(1, "b 0 - 0 0 0");
    // SAFETY: the live AppData
    assert!(focus() == unsafe { (*app()).tree_view.ptr() });
    teardown();
    // The first current: shown again; the explorer hidden keeps the focus
    setup(1);
    write_session(
        "[Session]\nworkspaces=2\ncurrent=1\n\n[Workspace 1]\ndir=%s/a\nExplorer=false\n\n[Workspace 2]\n\
         dir=%s/b\n",
    );
    hide_explorer_focus_text();
    assert!(restore_of(app()));
    assert_eq!(num(), 2);
    assert_eq!(current(), 0);
    assert_ws(0, "a 0 - 0 0 0");
    assert_ws(1, "b 0 - 0 0 0");
    // SAFETY: the live AppData
    assert!(focus() == unsafe { (*app()).text_view.ptr() });
    teardown();
    // A machine unknown counts as shown
    setup(1);
    write_session(
        "[Session]\nworkspaces=2\ncurrent=2\n\n[Workspace 1]\ndir=/remote/x\nremote=m1\n\n[Workspace 2]\n\
         dir=%s/b\nExplorer=false\n",
    );
    hide_explorer_focus_text(); // the current one shown: the focus stays
    assert!(restore_of(app()));
    assert_eq!(num(), 2);
    assert_eq!(current(), 1);
    assert_ws(1, "b 0 - 0 0 0");
    // SAFETY: the live AppData
    assert!(focus() == unsafe { (*app()).text_view.ptr() });
    teardown();
    // At most MAX_VIRTUAL_LAYOUTS
    setup(1);
    let mut t = String::from("[Session]\nworkspaces=10\n");
    for i in 1..=10 {
        t.push_str(&format!("\n[Workspace {i}]\ndir=%1$s/a\n"));
    }
    write_session(&t);
    assert!(restore_of(app()));
    assert_eq!(num(), MAX_VIRTUAL_LAYOUTS as c_int);
    teardown();
}
