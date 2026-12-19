//! nav_history (rust/lookin/src/explorer/nav_history.rs): folder history per
//! workspace (back / forward skipping deleted folders, several steps at
//! once, the folders before and after), the entry selected when a folder
//! was left, recent folders and files saved in recent.ini. HOME and the XDG
//! directories point to a temporary directory.

use crate::support::{borrowed, cstr, Suite};
use lookin::core::app_types::{AppData, MAX_VIRTUAL_LAYOUTS};
use lookin::explorer::nav_history::*;
use lookin::workspace::session_store::{recent_default_path, recent_list_load};
use std::cell::RefCell;
use std::ffi::c_char;
use std::path::PathBuf;
use std::ptr::null_mut;

pub const SUITE: Suite = Suite {
    name: "nav_history",
    display: false,
    cases: &[
        ("back_forward", back_forward),
        ("shown", shown),
        ("selection", selection),
        ("recent", recent),
    ],
    init: Some(init),
    fini: Some(fini),
};

thread_local! {
    static TMP_HOME: RefCell<String> = RefCell::new(String::new());
}

fn tmp_home() -> String {
    TMP_HOME.with_borrow(String::clone)
}

/// Before any GLib call caches the user directories
fn init() {
    let home = crate::support::tmp_dir("nav_history_test_XXXXXX");
    let home = home.to_str().unwrap().to_owned();
    crate::support::setenv("HOME", &home);
    crate::support::setenv("XDG_CONFIG_HOME", PathBuf::from(&home).join("config").to_str().unwrap());
    TMP_HOME.set(home);
    for d in ["a", "a/x", "b", "c"] {
        std::fs::create_dir_all(dir_path(d)).unwrap();
    }
}

fn fini() {
    let _ = std::fs::remove_dir_all(tmp_home());
}

fn dir_path(name: &str) -> String {
    PathBuf::from(tmp_home()).join("d").join(name).to_str().unwrap().to_owned()
}

fn dup(s: &str) -> *mut c_char {
    let c = cstr(s);
    // SAFETY: a C string copied with g_malloc
    unsafe { glib::ffi::g_strdup(c.as_ptr()) }
}

fn new_app() -> Box<AppData> {
    // SAFETY: AppData is plain data, all zero being g_new0()'s
    let mut app: Box<AppData> = Box::new(unsafe { std::mem::zeroed() });
    app.num_workspaces = 2;
    app
}

fn free_app(mut app: Box<AppData>) {
    for i in 0..MAX_VIRTUAL_LAYOUTS {
        nav_history_workspace_removed(Some(&mut app.workspaces[i]));
    }
    // SAFETY: g_malloc'd or NULL
    unsafe { glib::ffi::g_free(app.base_dir.cast()) };
}

fn set_base(app: &mut AppData, dir: *mut c_char) {
    // SAFETY: the old base_dir is g_malloc'd or NULL
    unsafe { glib::ffi::g_free(app.base_dir.cast()) };
    app.base_dir = dir;
}

fn changed(app: *mut AppData, old: Option<&str>, new: Option<&str>, selected: Option<&str>) {
    nav_history_folder_changed(app, old.map(str::as_bytes), new.map(str::as_bytes), selected.map(str::as_bytes));
}

fn base(app: &AppData) -> Option<String> {
    // SAFETY: NULL or a C string of the app
    unsafe { borrowed(app.base_dir) }.map(str::to_owned)
}

/// The explorer showing dir (as file_list does): base_dir follows
fn go_to(app: &mut AppData, name: &str, selected: Option<&str>) {
    let dir = dir_path(name);
    let old = base(app);
    changed(app, old.as_deref(), Some(&dir), selected);
    set_base(app, dup(&dir));
}

fn assert_base(app: &AppData, name: &str) {
    assert_eq!(base(app), Some(dir_path(name)));
}

/// Show what back / forward / go returned
fn show(app: &mut AppData, dir: Option<Vec<u8>>) {
    let d = String::from_utf8(dir.unwrap()).unwrap();
    let old = base(app);
    changed(app, old.as_deref(), Some(&d), None);
    set_base(app, dup(&d));
}

fn joined(list: Vec<Vec<u8>>) -> String {
    let n = tmp_home().len() + 3; // "<tmp>/d/"
    let parts: Vec<String> = list
        .iter()
        .map(|p| {
            let s = std::str::from_utf8(p).unwrap();
            if s.len() > n { s[n..].to_owned() } else { s.to_owned() }
        })
        .collect();
    parts.join(" ")
}

fn folders(app: &mut AppData, back: bool) -> String {
    joined(nav_history_folders(app, back))
}

fn assert_folders(app: &mut AppData, back: bool, want: &str) {
    assert_eq!(folders(app, back), want);
}

fn can_go(app: *mut AppData, back: bool) -> bool {
    nav_history_can_go(app, back)
}

fn back(app: &mut AppData) -> Option<Vec<u8>> {
    nav_history_back(app)
}

fn forward(app: &mut AppData) -> Option<Vec<u8>> {
    nav_history_forward(app)
}

fn go(app: &mut AppData, back: bool, steps: u32) -> Option<Vec<u8>> {
    nav_history_go(app, back, steps)
}

fn back_forward() {
    let mut app = new_app();
    let a = &mut *app;
    assert!(!can_go(a, true));
    assert!(back(a).is_none()); // no base_dir
    go_to(a, "a", None);
    go_to(a, "b", None);
    go_to(a, "c", None);
    go_to(a, "c", None); // the same folder: nothing
    assert_folders(a, true, "b a");
    assert_folders(a, false, "");
    assert!(can_go(a, true));
    assert!(!can_go(a, false));

    let d = back(a);
    show(a, d);
    assert_base(a, "b");
    assert_folders(a, true, "a");
    assert_folders(a, false, "c");
    assert!(can_go(a, false));
    let d = forward(a);
    show(a, d);
    assert_base(a, "c");
    assert!(!can_go(a, false)); // on the last one
    assert!(forward(a).is_none());

    // Two steps back at once, then one forward
    let d = go(a, true, 2);
    show(a, d);
    assert_base(a, "a");
    assert_folders(a, false, "b c");
    assert!(!can_go(a, true));
    assert!(go(a, true, 1).is_none());
    assert!(go(a, false, 0).is_none());
    assert!(go(a, false, 3).is_none()); // past the last one
    let d = go(a, false, 2); // the last one
    show(a, d);
    assert_base(a, "c");
    let d = go(a, true, 1);
    show(a, d);
    assert_base(a, "b");

    // A new folder drops the ones after
    go_to(a, "a/x", None);
    assert_folders(a, true, "b a");
    assert_folders(a, false, "");

    // A deleted folder is skipped by back, refused by go
    let b = dir_path("b");
    let _ = std::fs::remove_dir(&b);
    assert!(go(a, true, 1).is_none());
    let d = back(a);
    show(a, d);
    assert_base(a, "a");
    assert!(std::fs::create_dir_all(&b).is_ok());

    // Each workspace its own history; one out of range has none
    a.current_ws = 1;
    assert_folders(a, true, "");
    a.current_ws = 5;
    assert!(!can_go(a, true));
    assert!(go(a, true, 1).is_none());
    a.num_workspaces = 1; // workspace 1 out of range: no history
    a.current_ws = 1;
    go_to(a, "a", None);
    go_to(a, "b", None);
    assert!(!can_go(a, true));
    a.num_workspaces = 2;
    a.current_ws = 0;
    assert_folders(a, false, "b a/x"); // the folder skipped is kept
    nav_history_workspace_removed(Some(&mut a.workspaces[0]));
    assert!(a.workspaces[0].dir_history.is_null());
    assert_folders(a, false, "");
    nav_history_workspace_removed(None);
    assert!(!can_go(null_mut(), true));
    free_app(app);
}

/// The folder shown is no step: back skips it, go refuses it
fn shown() {
    let mut app = new_app();
    let a = &mut *app;
    for d in ["a", "b", "c", "a/x", "b/deep"] {
        go_to(a, d, None);
    }
    let d = back(a);
    show(a, d);
    assert_base(a, "a/x");
    let d = back(a);
    show(a, d);
    assert_base(a, "c");
    set_base(a, dup(&dir_path("b"))); // shown without telling the history
    let d = back(a);
    show(a, d);
    assert_base(a, "a"); // b skipped
    set_base(a, dup(&dir_path("c")));
    let d = go(a, false, 1);
    show(a, d);
    assert_base(a, "b");
    set_base(a, dup(&dir_path("c")));
    assert!(go(a, false, 1).is_none()); // c: the one shown
    free_app(app);
}

fn sel_of(app: *mut AppData, dir: Option<&str>) -> Option<String> {
    nav_history_selection(app, dir.map(str::as_bytes)).map(|s| String::from_utf8(s).unwrap())
}

fn selection() {
    let mut app = new_app();
    let ap: *mut AppData = &mut *app;
    // SAFETY: the app, alive until free_app()
    let a = unsafe { &mut *ap };
    go_to(a, "a", None);
    let dir_a = dir_path("a");
    let sel = PathBuf::from(&dir_a).join("x").join("y");
    go_to(a, "b", Some(sel.to_str().unwrap())); // left a with a/x/y selected: its entry "x"
    assert_eq!(sel_of(ap, Some(&dir_a)).as_deref(), Some("x"));
    // Not below the folder, or the folder itself: kept as it was
    let cur = base(a);
    changed(ap, Some(&dir_a), cur.as_deref(), Some(&format!("{dir_a}x/y"))); // "<a>x": a sibling, not below
    assert_eq!(sel_of(ap, Some(&dir_a)).as_deref(), Some("x"));
    changed(ap, Some(&dir_a), cur.as_deref(), Some(&format!("{dir_a}q/y"))); // "<a>q": no '/' after the folder
    assert_eq!(sel_of(ap, Some(&dir_a)).as_deref(), Some("x"));
    changed(ap, Some(&dir_a), cur.as_deref(), Some(&format!("{dir_a}//z")));
    assert_eq!(sel_of(ap, Some(&dir_a)).as_deref(), Some("x"));
    // A folder ending with '/'
    let with = format!("{dir_a}/");
    changed(ap, Some(&with), cur.as_deref(), Some(&format!("{dir_a}/f.txt")));
    assert_eq!(sel_of(ap, Some(&with)).as_deref(), Some("f.txt"));
    assert_eq!(sel_of(ap, None), None);
    assert_eq!(sel_of(null_mut(), Some(&dir_a)), None);
    // At most 200 folders remembered: then forgotten all at once
    for i in 0..200 {
        changed(ap, Some(&format!("/many/{i}")), Some("/elsewhere"), Some(&format!("/many/{i}/f")));
    }
    assert_eq!(sel_of(ap, Some(&dir_a)), None);
    assert_eq!(sel_of(ap, Some("/many/199")).as_deref(), Some("f"));
    assert_eq!(sel_of(ap, Some("/many/198")).as_deref(), Some("f")); // forgotten at 200, before it
    free_app(app);
}

fn recent() {
    let mut app = new_app();
    let a = &mut *app;
    go_to(a, "a", None);
    go_to(a, "b", None);
    let file = PathBuf::from(tmp_home()).join("d").join("a").join("n.md").to_str().unwrap().to_owned();
    nav_history_file_opened(a, Some(file.as_bytes()));
    nav_history_file_opened(a, Some(b"relative.txt")); // not absolute: not kept
    nav_history_file_opened(a, None);
    nav_history_file_opened(null_mut(), Some(file.as_bytes()));
    let recent = nav_history_recent(a);
    let b = dir_path("b");
    let first = |l: &[std::ffi::CString]| l.first().map(|s| s.to_str().unwrap().to_owned());
    assert_eq!(first(&recent.folders), Some(b.clone()));
    assert_eq!(recent.files.len(), 1);
    assert_eq!(first(&recent.files), Some(file.clone()));
    // Saved at once
    let back = recent_list_load(&recent_default_path());
    assert_eq!(first(&back.folders), Some(b));
    assert_eq!(first(&back.files), Some(file));
    free_app(app);
}
