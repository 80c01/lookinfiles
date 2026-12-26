//! session_bookmark: saving a workspace as a bookmark (the name asked,
//! stripped, the folder's name when left blank; the workspace file written
//! under sessions/ and the bookmark pointing to it; nothing on Cancel; a
//! message for a workspace without a folder; nothing without the bookmarks
//! loaded) and opening one (the target taken; a message for an invalid
//! target, a missing file, all workspaces in use). Needs a display: skipped
//! without one.

use crate::support::app::{app_new, spin, while_ticking};
use crate::support::display::no_display;
use crate::support::gui::{all_of, find, window};
use crate::support::{setenv, tmp_dir, Suite};
use gtk4::prelude::*;
use gtk4::ResponseType;
use lookin::core::app_events::app_events_free;
use lookin::core::app_types::{App, MAX_VIRTUAL_LAYOUTS};
use lookin::core::view_modes::SortMode;
use lookin::explorer::bookmarks::{bookmarks_free, bookmarks_init};
use lookin::widgets::dialog::{window_overlay_new, AppDialog};
use lookin::workspace::session_bookmark::{session_bookmark_open, session_bookmark_save};
use lookin::workspace::session_store::{session_load, session_snapshot_path, Session};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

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

/// SESSION_TARGET_PREFIX (session_store.rs)
const SESSION_TARGET_PREFIX: &str = "lookinfiles-session://";

/// the test's folder: configuration and workspaces
static ROOT: OnceLock<PathBuf> = OnceLock::new();

thread_local! {
    static WIN: RefCell<Option<gtk4::Window>> = const { RefCell::new(None) };
    /// text typed in the name entry, None: left
    static TYPED: Cell<Option<&'static str>> = const { Cell::new(None) };
    /// The response given to the dialog
    static ANSWER: Cell<ResponseType> = const { Cell::new(ResponseType::None) };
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

fn labels(w: &AppDialog) -> String {
    all_of::<gtk4::Label>(w).iter().map(|l| format!("[{}]", l.text())).collect()
}

fn seen() -> String {
    SEEN.with_borrow(|s| s.clone()).expect("a dialog seen")
}

/// The dialog shown answered: its name typed, its labels kept
fn drive() {
    let Some(dialog) = find::<AppDialog>(WIN.with_borrow(Clone::clone).expect("the window")) else { return };
    DIALOGS.set(DIALOGS.get() + 1);
    SEEN.set(Some(labels(&dialog)));
    if let (Some(entry), Some(text)) = (find::<gtk4::Entry>(&dialog), TYPED.get()) {
        entry.set_text(text);
    }
    dialog.response(ANSWER.get());
}

fn new_app(dir: &Path, load: bool) -> App {
    let app = app_new();
    let win = window(window_overlay_new(Some(gtk4::Label::new(Some("x")).upcast_ref())));
    app.frame.window.set(Some(&win));
    WIN.set(Some(win));
    app.workspaces.count.set(1);
    app.workspaces.layouts[0].base_dir.set(Some(path_bytes(dir)));
    app.explorer.base_dir.set(Some(path_bytes(dir)));
    if load {
        bookmarks_init(app);
    }
    SEEN.set(None);
    DIALOGS.set(0);
    app
}

fn path_bytes(p: &Path) -> &[u8] {
    p.as_os_str().as_encoded_bytes()
}

fn free_app(app: App) {
    spin(20);
    WIN.take().expect("the window").destroy();
    spin(20);
    bookmarks_free(app);
    app_events_free(app);
}

fn run_save(app: App) {
    while_ticking(10, drive, || session_bookmark_save(app));
}

fn run_open(app: App, target: &str) {
    app.requests.session_open.set(Some(target.as_bytes()));
    while_ticking(10, drive, || session_bookmark_open(app));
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
    ANSWER.set(ResponseType::Ok);
    run_save(app);
    assert_eq!(DIALOGS.get(), 1);
    assert!(seen().contains("[Name]"));
    assert!(seen().contains("[Save Workspace as Bookmark]"));
    let xml = read_bookmarks();
    assert!(xml.contains("name=\"My work\""));
    let id = saved_id(&xml).expect("a saved workspace");
    assert_eq!(id.len(), 16);
    let s = session_load(&session_snapshot_path(id.as_bytes()).unwrap()).expect("the saved session");
    assert_eq!(std::str::from_utf8(&s.workspaces[0].dir).ok(), dir.to_str());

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
    ANSWER.set(ResponseType::Cancel);
    run_save(app);
    assert_eq!(DIALOGS.get(), 1);
    let xml = read_bookmarks();
    assert!(!xml.contains("Kept"));

    // Out of range: clamped to the last workspace, which is not the
    // current one (its own folder)
    let second = root().join("Second");
    std::fs::create_dir_all(&second).unwrap();
    app.workspaces.count.set(2);
    app.workspaces.layouts[1].base_dir.set(Some(path_bytes(&second)));
    app.requests.session_save.set(5);
    TYPED.set(None);
    ANSWER.set(ResponseType::Ok);
    run_save(app);
    assert_eq!(DIALOGS.get(), 2);
    let xml = read_bookmarks();
    assert!(xml.contains("name=\"Second\""));

    // A workspace without a folder
    app.workspaces.layouts[1].base_dir.clear();
    app.requests.session_save.set(1);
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
    ANSWER.set(ResponseType::Ok);
    run_open(app, "/not/a/target");
    assert!(!app.requests.session_open.is_set());
    assert_eq!(DIALOGS.get(), 1);
    assert!(seen().contains("[Open Workspace]"));
    assert!(seen().contains("[Could not open this workspace:\nunknown error]"));

    run_open(app, &format!("{SESSION_TARGET_PREFIX}0123456789abcdef"));
    assert!(!app.requests.session_open.is_set());
    assert!(seen().contains("The saved workspace is missing or unreadable"));

    // A saved workspace whose folder exists, all workspaces in use
    let path = session_snapshot_path(b"00ff").expect("snapshot path");
    std::fs::create_dir_all(Path::new(std::str::from_utf8(&path).unwrap()).parent().unwrap()).unwrap();
    let mut s = Session::new();
    s.add_workspace(root().to_str().unwrap().as_bytes(), &[], None, false, SortMode::Name, &[]);
    assert!(s.save(&path).is_ok());
    app.workspaces.count.set(MAX_VIRTUAL_LAYOUTS as i32);
    run_open(app, &format!("{SESSION_TARGET_PREFIX}00ff"));
    assert_eq!(DIALOGS.get(), 3);
    assert!(seen().contains(&format!("All {MAX_VIRTUAL_LAYOUTS} workspaces are in use")));
    app.workspaces.count.set(1);
    free_app(app);
}
