//! nav_history (rust/lookin/src/explorer/nav_history.rs): folder history per
//! workspace (back / forward skipping deleted folders, several steps at
//! once, the folders before and after), the entry selected when a folder
//! was left, recent folders and files saved in recent.ini. HOME and the XDG
//! directories point to a temporary directory.

use crate::support::{borrowed, cstr, owned, Suite};
use lookin::core::app_types::{AppData, MAX_VIRTUAL_LAYOUTS};
use lookin::explorer::nav_history::*;
use lookin::glib::ptr_array_items;
use lookin::workspace::session_store::{recent_default_path, recent_list_free, recent_list_load};
use std::cell::RefCell;
use std::ffi::c_char;
use std::path::PathBuf;
use std::ptr::{null, null_mut};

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
        // SAFETY: a workspace of the app
        unsafe { nav_history_workspace_removed(&mut app.workspaces[i]) };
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
    let (o, n, s) = (old.map(cstr), new.map(cstr), selected.map(cstr));
    let p = |c: &Option<std::ffi::CString>| c.as_ref().map_or(null(), |c| c.as_ptr());
    // SAFETY: an app or NULL, C strings or NULL
    unsafe { nav_history_folder_changed(app, p(&o), p(&n), p(&s)) };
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
fn show(app: &mut AppData, dir: *mut c_char) {
    assert!(!dir.is_null());
    // SAFETY: a C string of nav_history
    let d = unsafe { borrowed(dir) }.unwrap().to_owned();
    let old = base(app);
    changed(app, old.as_deref(), Some(&d), None);
    set_base(app, dir);
}

fn joined(list: *mut glib::ffi::GPtrArray) -> String {
    let n = tmp_home().len() + 3; // "<tmp>/d/"
    // SAFETY: a GPtrArray of C strings, unreferenced here
    let parts: Vec<String> = unsafe {
        let v = ptr_array_items::<c_char>(list.cast())
            .iter()
            .map(|&p| {
                let s = borrowed(p).unwrap();
                if s.len() > n { s[n..].to_owned() } else { s.to_owned() }
            })
            .collect();
        glib::ffi::g_ptr_array_unref(list);
        v
    };
    parts.join(" ")
}

fn folders(app: &mut AppData, back: bool) -> String {
    // SAFETY: a live app
    joined(unsafe { nav_history_folders(app, back.into()) }.cast())
}

fn assert_folders(app: &mut AppData, back: bool, want: &str) {
    assert_eq!(folders(app, back), want);
}

fn can_go(app: *mut AppData, back: bool) -> bool {
    // SAFETY: an app or NULL
    unsafe { nav_history_can_go(app, back.into()) != 0 }
}

fn back(app: &mut AppData) -> *mut c_char {
    // SAFETY: a live app
    unsafe { nav_history_back(app) }
}

fn forward(app: &mut AppData) -> *mut c_char {
    // SAFETY: a live app
    unsafe { nav_history_forward(app) }
}

fn go(app: &mut AppData, back: bool, steps: u32) -> *mut c_char {
    // SAFETY: a live app
    unsafe { nav_history_go(app, back.into(), steps) }
}

fn back_forward() {
    let mut app = new_app();
    let a = &mut *app;
    assert!(!can_go(a, true));
    assert!(back(a).is_null()); // no base_dir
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
    assert!(forward(a).is_null());

    // Two steps back at once, then one forward
    let d = go(a, true, 2);
    show(a, d);
    assert_base(a, "a");
    assert_folders(a, false, "b c");
    assert!(!can_go(a, true));
    assert!(go(a, true, 1).is_null());
    assert!(go(a, false, 0).is_null());
    assert!(go(a, false, 3).is_null()); // past the last one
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
    assert!(go(a, true, 1).is_null());
    let d = back(a);
    show(a, d);
    assert_base(a, "a");
    assert!(std::fs::create_dir_all(&b).is_ok());

    // Each workspace its own history; one out of range has none
    a.current_ws = 1;
    assert_folders(a, true, "");
    a.current_ws = 5;
    assert!(!can_go(a, true));
    assert!(go(a, true, 1).is_null());
    a.num_workspaces = 1; // workspace 1 out of range: no history
    a.current_ws = 1;
    go_to(a, "a", None);
    go_to(a, "b", None);
    assert!(!can_go(a, true));
    a.num_workspaces = 2;
    a.current_ws = 0;
    assert_folders(a, false, "b a/x"); // the folder skipped is kept
    // SAFETY: a workspace of the app, then NULL
    unsafe { nav_history_workspace_removed(&mut a.workspaces[0]) };
    assert!(a.workspaces[0].dir_history.is_null());
    assert_folders(a, false, "");
    // SAFETY: NULL is allowed
    unsafe { nav_history_workspace_removed(null_mut()) };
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
    assert!(go(a, false, 1).is_null()); // c: the one shown
    free_app(app);
}

fn sel_of(app: *mut AppData, dir: Option<&str>) -> Option<String> {
    let d = dir.map(cstr);
    // SAFETY: an app or NULL, a C string or NULL; the result is borrowed
    unsafe { borrowed(nav_history_selection(app, d.as_ref().map_or(null(), |d| d.as_ptr()))) }.map(str::to_owned)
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

fn str_at(list: *mut lookin::glib::GPtrArray, i: usize) -> Option<String> {
    // SAFETY: a GPtrArray of C strings
    unsafe { borrowed(ptr_array_items::<c_char>(list)[i]) }.map(str::to_owned)
}

fn recent() {
    let mut app = new_app();
    let a = &mut *app;
    go_to(a, "a", None);
    go_to(a, "b", None);
    let file = PathBuf::from(tmp_home()).join("d").join("a").join("n.md").to_str().unwrap().to_owned();
    let f = cstr(&file);
    // SAFETY: an app or NULL, C strings or NULL
    unsafe {
        nav_history_file_opened(a, f.as_ptr());
        nav_history_file_opened(a, c"relative.txt".as_ptr()); // not absolute: not kept
        nav_history_file_opened(a, null());
        nav_history_file_opened(null_mut(), f.as_ptr());
    }
    // SAFETY: the recent list of nav_history, alive with it
    let recent = unsafe { &*nav_history_recent(a) };
    let b = dir_path("b");
    assert_eq!(str_at(recent.folders, 0), Some(b.clone()));
    // SAFETY: a live GPtrArray
    assert_eq!(unsafe { (*recent.files).len }, 1);
    assert_eq!(str_at(recent.files, 0), Some(file.clone()));
    // Saved at once
    let path = recent_default_path();
    // SAFETY: a C string; the list is freed below
    unsafe {
        let back = recent_list_load(path);
        assert_eq!(str_at((*back).folders, 0), Some(b));
        assert_eq!(str_at((*back).files, 0), Some(file));
        recent_list_free(back);
        drop(owned(path));
    }
    free_app(app);
}
