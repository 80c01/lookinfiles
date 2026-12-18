//! session_bookmark: saving a workspace as a bookmark (the name asked,
//! stripped, the folder's name when left blank; the workspace file written
//! under sessions/ and the bookmark pointing to it; nothing on Cancel; a
//! message for a workspace without a folder; nothing without the bookmarks
//! loaded) and opening one (the target taken; a message for an invalid
//! target, a missing file, all workspaces in use). Needs a display: skipped
//! without one.

use crate::support::app::{app_new, gstr};
use crate::support::display::{no_display, window};
use crate::support::widget_tree::{children, find, is_type};
use crate::support::{borrowed, cstr, iterate, owned, setenv, tmp_dir, Suite};
use glib::ffi::{g_free, gboolean, gpointer};
use gtk4::ffi as g;
use gtk4::ffi::GtkWidget;
use lookin::core::app_events::app_events_free;
use lookin::core::app_types::{AppData, MAX_VIRTUAL_LAYOUTS};
use lookin::explorer::bookmarks::{bookmarks_free, bookmarks_init};
use lookin::widgets::dialog::{app_dialog_get_type, app_dialog_response, app_dialog_window_overlay_new};
use lookin::workspace::session_bookmark::{session_bookmark_open, session_bookmark_save};
use lookin::workspace::session_store::{session_add_workspace, session_free, session_load, session_new, session_save,
                                       session_snapshot_path, SessionWorkspace};
use std::cell::{Cell, RefCell};
use std::ffi::c_int;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "session_bookmark",
    display: true,
    init: Some(init),
    fini: Some(fini),
    cases: &[
        ("save", save),
        ("save_cancel_and_no_folder", save_cancel_and_no_folder),
        ("open_failures", open_failures),
    ],
};

// AppResponse (widgets/dialog.h)
const APP_RESPONSE_OK: c_int = -5;
const APP_RESPONSE_CANCEL: c_int = -6;
/// SESSION_TARGET_PREFIX (session_store.h)
const SESSION_TARGET_PREFIX: &str = "lookinfiles-session://";

/// the test's folder: configuration and workspaces
static ROOT: OnceLock<PathBuf> = OnceLock::new();

thread_local! {
    static WIN: Cell<*mut GtkWidget> = const { Cell::new(null_mut()) };
    /// text typed in the name entry, None: left
    static TYPED: Cell<Option<&'static str>> = const { Cell::new(None) };
    /// APP_RESPONSE_* given to the dialog
    static ANSWER: Cell<c_int> = const { Cell::new(0) };
    /// the labels of the last dialog, joined
    static SEEN: RefCell<Option<String>> = const { RefCell::new(None) };
    static DIALOGS: Cell<i32> = const { Cell::new(0) };
}

fn root() -> &'static Path {
    ROOT.get().unwrap()
}

fn init() {
    setenv("LANGUAGE", "C");
    let root = tmp_dir("test_session_bookmark-XXXXXX");
    let cfg = root.join("config");
    setenv("XDG_CONFIG_HOME", cfg.to_str().unwrap());
    setenv("XDG_DATA_HOME", root.join("data").to_str().unwrap());
    std::fs::create_dir_all(cfg.join("lookinfiles")).unwrap();
    ROOT.set(root).unwrap();
}

fn fini() {
    let _ = std::process::Command::new("rm").arg("-rf").arg(root()).status();
}

fn spin(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        if !iterate(false) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

fn labels(w: *mut GtkWidget, out: &mut String) {
    if is_type(w, unsafe { g::gtk_label_get_type() }) {
        // SAFETY: a label
        let t = unsafe { borrowed(g::gtk_label_get_text(w.cast())) }.unwrap_or("");
        out.push_str(&format!("[{t}]"));
    }
    for c in children(w) {
        labels(c, out);
    }
}

fn seen() -> String {
    SEEN.with_borrow(|s| s.clone()).expect("a dialog seen")
}

unsafe extern "C" fn drive(_data: gpointer) -> gboolean {
    // SAFETY: the test window is live while the source runs
    unsafe {
        let dialog = find(g::gtk_window_get_child(WIN.get().cast()), app_dialog_get_type(), 0);
        if dialog.is_null() {
            return glib::ffi::GTRUE;
        }
        DIALOGS.set(DIALOGS.get() + 1);
        let mut s = String::new();
        labels(dialog, &mut s);
        SEEN.set(Some(s));
        let entry = find(dialog, g::gtk_entry_get_type(), 0);
        if let (false, Some(t)) = (entry.is_null(), TYPED.get()) {
            let t = cstr(t);
            g::gtk_editable_set_text(entry.cast(), t.as_ptr());
        }
        app_dialog_response(dialog.cast(), ANSWER.get());
    }
    glib::ffi::GTRUE
}

fn new_app(dir: &Path, load: bool) -> *mut AppData {
    let app = app_new();
    // SAFETY: GTK initialized; a zeroed AppData given its window and folder
    unsafe {
        let win = window(app_dialog_window_overlay_new(g::gtk_label_new(c"x".as_ptr())));
        WIN.set(win);
        (*app).window = win.cast();
        (*app).num_workspaces = 1;
        (*app).workspaces[0].base_dir = gstr(dir.to_str().unwrap());
        (*app).base_dir = gstr(dir.to_str().unwrap());
        if load {
            bookmarks_init(app);
        }
    }
    SEEN.set(None);
    DIALOGS.set(0);
    app
}

fn free_app(app: *mut AppData) {
    spin(20);
    // SAFETY: the window and AppData of new_app()
    unsafe {
        g::gtk_window_destroy(WIN.get().cast());
        spin(20);
        bookmarks_free(app);
        for i in 0..MAX_VIRTUAL_LAYOUTS {
            g_free((*app).workspaces[i].base_dir.cast());
        }
        g_free((*app).base_dir.cast());
        g_free((*app).session_open_target.cast());
        app_events_free(app);
        g_free(app.cast());
    }
}

fn run_save(app: *mut AppData) {
    // SAFETY: a live AppData; the source removed before it returns
    unsafe {
        let id = glib::ffi::g_timeout_add(10, Some(drive), null_mut());
        session_bookmark_save(app);
        glib::ffi::g_source_remove(id);
    }
}

fn run_open(app: *mut AppData, target: &str) {
    // SAFETY: as run_save()
    unsafe {
        (*app).session_open_target = gstr(target);
        let id = glib::ffi::g_timeout_add(10, Some(drive), null_mut());
        session_bookmark_open(app);
        glib::ffi::g_source_remove(id);
    }
}

fn config_file(name: &str) -> PathBuf {
    root().join("config").join("lookinfiles").join(name)
}

fn read_bookmarks() -> String {
    std::fs::read_to_string(config_file("bookmarks.xml")).unwrap_or_default()
}

/// The id of the first saved workspace in bookmarks.xml, None when none
fn saved_id(xml: &str) -> Option<String> {
    let p = &xml[xml.find(SESSION_TARGET_PREFIX)? + SESSION_TARGET_PREFIX.len()..];
    Some(p.chars().take_while(|c| c.is_ascii_hexdigit()).collect())
}

fn reset_config() {
    let _ = std::fs::remove_file(config_file("bookmarks.xml"));
}

fn save() {
    if no_display() {
        return;
    }
    reset_config();
    let dir = root().join("Projects");
    std::fs::create_dir_all(&dir).unwrap();
    let app = new_app(&dir, true);
    TYPED.set(Some(" \t My work \t "));
    ANSWER.set(APP_RESPONSE_OK);
    run_save(app);
    assert_eq!(DIALOGS.get(), 1);
    assert!(seen().contains("[Name]"));
    assert!(seen().contains("[Save Workspace as Bookmark]"));
    let xml = read_bookmarks();
    assert!(xml.contains("name=\"My work\""));
    let id = saved_id(&xml).expect("a saved workspace");
    assert_eq!(id.len(), 16);
    let cid = cstr(&id);
    // SAFETY: a C string; the path and session freed
    unsafe {
        let path = session_snapshot_path(cid.as_ptr());
        let s = session_load(path);
        assert!(!s.is_null());
        let w = *(*(*s).workspaces).pdata as *mut SessionWorkspace;
        assert_eq!(borrowed((*w).dir), dir.to_str());
        session_free(s);
        g_free(path.cast());
    }

    // Left blank: the folder's name
    TYPED.set(Some("  "));
    run_save(app);
    let xml = read_bookmarks();
    assert!(xml.contains("name=\"Projects\""));
    free_app(app);
}

fn save_cancel_and_no_folder() {
    if no_display() {
        return;
    }
    reset_config();
    let dir = root().join("Other");
    std::fs::create_dir_all(&dir).unwrap();
    let app = new_app(&dir, true);
    TYPED.set(Some("Kept"));
    ANSWER.set(APP_RESPONSE_CANCEL);
    run_save(app);
    assert_eq!(DIALOGS.get(), 1);
    let xml = read_bookmarks();
    assert!(!xml.contains("Kept"));

    // Out of range: clamped to the last workspace, which is not the
    // current one (its own folder)
    let second = root().join("Second");
    std::fs::create_dir_all(&second).unwrap();
    // SAFETY: a live AppData
    unsafe {
        (*app).num_workspaces = 2;
        (*app).workspaces[1].base_dir = gstr(second.to_str().unwrap());
        (*app).session_save_ws = 5;
    }
    TYPED.set(None);
    ANSWER.set(APP_RESPONSE_OK);
    run_save(app);
    assert_eq!(DIALOGS.get(), 2);
    let xml = read_bookmarks();
    assert!(xml.contains("name=\"Second\""));

    // A workspace without a folder
    // SAFETY: a live AppData; the folder g_malloc'd
    unsafe {
        g_free((*app).workspaces[1].base_dir.cast());
        (*app).workspaces[1].base_dir = null_mut();
        (*app).session_save_ws = 1;
    }
    run_save(app);
    assert_eq!(DIALOGS.get(), 3);
    assert!(seen().contains("[This workspace has no folder to save.]"));
    free_app(app);

    // The bookmarks not loaded: nothing asked
    let app = new_app(&dir, false);
    run_save(app);
    assert_eq!(DIALOGS.get(), 0);
    free_app(app);
}

fn open_failures() {
    if no_display() {
        return;
    }
    let app = new_app(root(), true);
    ANSWER.set(APP_RESPONSE_OK);
    run_open(app, "/not/a/target");
    // SAFETY: a live AppData
    assert!(unsafe { (*app).session_open_target }.is_null());
    assert_eq!(DIALOGS.get(), 1);
    assert!(seen().contains("[Open Workspace]"));
    assert!(seen().contains("[Could not open this workspace:\nunknown error]"));

    run_open(app, &format!("{SESSION_TARGET_PREFIX}0123456789abcdef"));
    // SAFETY: a live AppData
    assert!(unsafe { (*app).session_open_target }.is_null());
    assert!(seen().contains("The saved workspace is missing or unreadable"));

    // A saved workspace whose folder exists, all workspaces in use
    // SAFETY: C strings; the path g_malloc'd, the session freed
    unsafe {
        let path = owned(session_snapshot_path(c"00ff".as_ptr())).expect("snapshot path");
        std::fs::create_dir_all(Path::new(&path).parent().unwrap()).unwrap();
        let s = session_new();
        let r = cstr(root().to_str().unwrap());
        session_add_workspace(s, r.as_ptr(), null(), null(), 0, 0, null());
        let p = cstr(&path);
        assert!(session_save(s, p.as_ptr(), null_mut()) != 0);
        session_free(s);
        (*app).num_workspaces = MAX_VIRTUAL_LAYOUTS as c_int;
    }
    run_open(app, &format!("{SESSION_TARGET_PREFIX}00ff"));
    assert_eq!(DIALOGS.get(), 3);
    assert!(seen().contains(&format!("All {MAX_VIRTUAL_LAYOUTS} workspaces are in use")));
    // SAFETY: a live AppData
    unsafe { (*app).num_workspaces = 1 };
    free_app(app);

    // NULL: nothing
    // SAFETY: NULL is allowed
    unsafe { session_bookmark_open(null_mut()) };
}
