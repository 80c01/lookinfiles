//! Unit tests of fs_watch (rust/lookin/src/explorer/fs_watch.rs) on a tree
//! of the test, with real file monitors and the 150 ms debounce: a folder's
//! entries made, removed or renamed (files changed), a file written (git
//! status changed), lock, temporary, backup and .git names ignored, a
//! pending folder change forgotten; the expanded folders that are gone
//! pruned; the previewed file written (preview stale) unless its editor tab
//! keeps the preview or it is a configuration file open in a tab, no longer
//! watched after monitor_file(NULL); the .git folder and its refs (a new
//! remote's folder watched once it appears); fs_watch_git_changed(), and
//! fs_watch_free() dropping a pending refresh.

use crate::support::{cstr, iterate, setenv, tmp_dir, Suite};
use gtk4::glib::ffi as glib;
use lookin::core::app_events::{app_events_free, app_events_subscribe};
use lookin::core::app_types::{AppData, EditorTab};
use lookin::explorer::fs_watch::*;
use lookin::preview::preview_state::{preview_state_free, preview_state_set_file};
use std::cell::RefCell;
use std::ffi::{c_char, c_int};
use std::io::Write;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "fs_watch",
    display: false,
    cases: &[("folders", folders), ("preview", preview), ("git", git)],
    init: Some(init),
    fini: Some(fini),
};

/// APP_EVENT_FILES_CHANGED, APP_EVENT_PREVIEW_STALE, APP_EVENT_GIT_STATUS_CHANGED (src/core/app_events.h)
const APP_EVENT_FILES_CHANGED: c_int = 5;
const APP_EVENT_PREVIEW_STALE: c_int = 6;
const APP_EVENT_GIT_STATUS_CHANGED: c_int = 7;

thread_local! {
    static ROOT: RefCell<PathBuf> = RefCell::new(PathBuf::new());
    static EVENTS: RefCell<String> = const { RefCell::new(String::new()) };
}

/// Before any GLib call caches the user directories
fn init() {
    let root = tmp_dir("test-fs-watch-XXXXXX");
    setenv("HOME", root.to_str().unwrap());
    setenv("XDG_CONFIG_HOME", root.join(".config").to_str().unwrap());
    ROOT.set(root);
}

fn fini() {
    let root = ROOT.with_borrow(PathBuf::clone);
    if std::fs::remove_dir_all(&root).is_err() {
        eprintln!("cannot remove {}", root.display());
    }
}

unsafe extern "C" fn on_files(_app: *mut AppData) {
    EVENTS.with_borrow_mut(|e| e.push('F'));
}

unsafe extern "C" fn on_git(_app: *mut AppData) {
    EVENTS.with_borrow_mut(|e| e.push('G'));
}

unsafe extern "C" fn on_stale(_app: *mut AppData) {
    EVENTS.with_borrow_mut(|e| e.push('P'));
}

fn at(rel: &str) -> PathBuf {
    ROOT.with_borrow(|r| r.join(rel))
}

/// g_strdup() of the path of rel
fn at_dup(rel: &str) -> *mut c_char {
    let c = cstr(at(rel).to_str().unwrap());
    // SAFETY: a C string
    unsafe { glib::g_strdup(c.as_ptr()) }
}

fn put(rel: &str, text: &str) {
    let p = at(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    // in place: g_file_set_contents() renames
    let mut f = std::fs::File::create(&p).unwrap();
    f.write_all(text.as_bytes()).unwrap();
}

fn make_dir(rel: &str) {
    std::fs::create_dir_all(at(rel)).unwrap();
}

fn remove_file(rel: &str) {
    let _ = std::fs::remove_file(at(rel));
}

fn run_for(us: u64, sleep: bool) {
    let end = Instant::now() + Duration::from_micros(us);
    while Instant::now() < end {
        if !iterate(false) && sleep {
            std::thread::sleep(Duration::from_micros(2000));
        }
    }
}

/// The main loop run 500 ms: the monitors' events and the debounce. The
/// events seen, then forgotten.
fn settle() -> String {
    run_for(500_000, true);
    EVENTS.with_borrow_mut(std::mem::take)
}

#[track_caller]
fn assert_events(want: &str) {
    assert_eq!(settle(), want);
}

fn new_app() -> *mut AppData {
    // SAFETY: a zeroed AppData is what g_new0() gave
    let app: *mut AppData = Box::into_raw(Box::new(unsafe { std::mem::zeroed() }));
    // SAFETY: the app; handlers of the right type
    unsafe {
        app_events_subscribe(app, APP_EVENT_FILES_CHANGED, Some(on_files));
        app_events_subscribe(app, APP_EVENT_GIT_STATUS_CHANGED, Some(on_git));
        app_events_subscribe(app, APP_EVENT_PREVIEW_STALE, Some(on_stale));
    }
    app
}

fn free_app(app: *mut AppData) {
    // SAFETY: the app of new_app()
    unsafe {
        fs_watch_free(app);
        assert!((*app).fs_watch.is_null());
        fs_watch_free(app); // twice: nothing
        fs_watch_free(null_mut());
        preview_state_free(app);
        app_events_free(app);
        if !(*app).expanded_paths.is_null() {
            glib::g_hash_table_destroy((*app).expanded_paths);
        }
        glib::g_free((*app).base_dir.cast());
        drop(Box::from_raw(app));
    }
}

fn set_base(app: *mut AppData, rel: Option<&str>) {
    // SAFETY: the app
    unsafe {
        glib::g_free((*app).base_dir.cast());
        (*app).base_dir = rel.map_or(null_mut(), at_dup);
    }
}

fn expand(app: *mut AppData, rel: &str) {
    // SAFETY: the app's set of g_strdup'ed paths
    unsafe { glib::g_hash_table_add((*app).expanded_paths, at_dup(rel).cast()) };
}

fn remove_all_expanded(app: *mut AppData) {
    // SAFETY: the app's set
    unsafe { glib::g_hash_table_remove_all((*app).expanded_paths) };
}

fn show(app: *mut AppData, rel: Option<&str>, name: Option<&str>) {
    let p = rel.map(|r| cstr(at(r).to_str().unwrap()));
    let n = name.map(cstr);
    // SAFETY: the app; NULL or C strings
    unsafe {
        preview_state_set_file(app, p.as_ref().map_or(null(), |p| p.as_ptr()), n.as_ref().map_or(null(), |n| n.as_ptr()))
    };
}

fn watch_file(app: *mut AppData, rel: Option<&str>) {
    let p = rel.map(|r| cstr(at(r).to_str().unwrap()));
    // SAFETY: the app; NULL or a C string
    unsafe { monitor_file(app, p.as_ref().map_or(null(), |p| p.as_ptr())) };
}

fn folders() {
    let app = new_app();
    make_dir("w/a");
    make_dir("w/b");
    put("w/f.txt", "x");
    set_base(app, Some("w"));
    // SAFETY: the app throughout
    unsafe {
        (*app).expanded_paths =
            glib::g_hash_table_new_full(Some(glib::g_str_hash), Some(glib::g_str_equal), Some(glib::g_free), None);
        expand(app, "w/a");
        expand(app, "w/gone"); // missing: pruned
        sync_directory_monitors(app);
        sync_directory_monitors(null_mut());
        assert_eq!(glib::g_hash_table_size((*app).expanded_paths), 1);
    }
    assert_events("");
    // An entry made: the files changed, once for several
    put("w/new.txt", "x");
    put("w/a/in.c", "x");
    assert_events("F");
    // Removed, renamed
    remove_file("w/new.txt");
    assert_events("F");
    std::fs::rename(at("w/f.txt"), at("w/g.txt")).unwrap();
    assert_events("F");
    // Written: the git status only
    put("w/g.txt", "more");
    assert_events("G");
    // A folder not expanded: not watched
    put("w/b/h", "x");
    assert_events("");
    put("w/b/h", "changed");
    assert_events("");
    // Locks, temporary and backup files, .git: ignored
    put("w/x.lock", "x");
    put("w/x.tmp", "x");
    put("w/x~", "x");
    make_dir("w/.git");
    assert_events("");
    // A pending folder change forgotten (the listing is read anyway)
    put("w/forgot.txt", "x");
    run_for(50_000, false);
    // SAFETY: the app
    unsafe { fs_watch_forget_dir_changes(app) };
    assert_events("G"); // its writing still told
    // Collapsed: no longer watched; expanded again: watched
    remove_all_expanded(app);
    // SAFETY: the app
    unsafe { monitor_directory(app) };
    put("w/a/in2.c", "x");
    assert_events("");
    expand(app, "w/a");
    // SAFETY: the app
    unsafe { monitor_directory(app) };
    put("w/a/in3.c", "x");
    assert_events("F");
    // Another folder shown: the old one no longer watched
    set_base(app, Some("w/b"));
    remove_all_expanded(app);
    // SAFETY: the app
    unsafe { sync_directory_monitors(app) };
    put("w/other.txt", "x");
    assert_events("");
    put("w/b/i", "x");
    assert_events("F");
    // A refresh pending at the end: dropped
    put("w/b/j", "x");
    run_for(50_000, false);
    // SAFETY: the app
    unsafe { fs_watch_free(app) };
    assert_events("");
    free_app(app);
}

fn preview() {
    let app = new_app();
    put("p/shown.md", "x");
    show(app, Some("p/shown.md"), Some("shown.md"));
    watch_file(app, Some("p/shown.md"));
    put("p/shown.md", "changed");
    assert_events("GP");
    // SAFETY: the app
    assert_eq!(unsafe { (*app).file_dirty }, 0);
    // Its editor tab keeps the preview (Update Preview unchecked)
    // SAFETY: a zeroed EditorTab is what g_new0() gave
    let tab: *mut EditorTab = Box::into_raw(Box::new(unsafe { std::mem::zeroed() }));
    // SAFETY: the tab and the app's list of tabs throughout
    unsafe {
        (*tab).path = at_dup("p/shown.md");
        (*tab).preview_paused = 1;
        (*app).editors = glib::g_list_append((*app).editors, null_mut());
        (*app).editors = glib::g_list_append((*app).editors, tab.cast());
    }
    put("p/shown.md", "again");
    assert_events("G");
    // SAFETY: the tab
    unsafe { (*tab).preview_paused = 0 };
    put("p/shown.md", "and again");
    assert_events("GP"); // a tab not paused, outside the configuration
    // Removed: stale too
    remove_file("p/shown.md");
    assert_events("GP");
    // No preview: not stale
    put("p/shown.md", "back");
    watch_file(app, Some("p/shown.md"));
    show(app, None, None);
    put("p/shown.md", "x");
    assert_events("G");
    // No longer watched
    show(app, Some("p/shown.md"), Some("shown.md"));
    watch_file(app, None);
    put("p/shown.md", "y");
    assert_events("");
    // A configuration file open in a tab: the tab is the one edited
    // SAFETY: GLib's string, valid for the process
    let config = PathBuf::from(unsafe { crate::support::borrowed(glib::g_get_user_config_dir()) }.unwrap());
    let cfg = config.join("lookin-test.ini");
    std::fs::create_dir_all(&config).unwrap();
    std::fs::write(&cfg, "a").unwrap();
    let cfg_c = cstr(cfg.to_str().unwrap());
    // SAFETY: the app; C strings
    unsafe {
        preview_state_set_file(app, cfg_c.as_ptr(), c"lookin-test.ini".as_ptr());
        monitor_file(app, cfg_c.as_ptr());
    }
    put(".config/lookin-test.ini", "b");
    assert_events("GP"); // no tab on it
    // SAFETY: the tab
    unsafe {
        glib::g_free((*tab).path.cast());
        (*tab).path = glib::g_strdup(cfg_c.as_ptr());
    }
    put(".config/lookin-test.ini", "c");
    assert_events("G");
    // Another file of a watched folder written: not the preview
    watch_file(app, None);
    set_base(app, Some("p"));
    // SAFETY: the app
    unsafe { sync_directory_monitors(app) };
    show(app, Some("p/shown.md"), Some("shown.md"));
    put("p/other.md", "o");
    assert_events("F");
    put("p/other.md", "written");
    assert_events("G");
    set_base(app, None);
    // The file previewed in a watched folder: written, stale
    watch_file(app, None);
    set_base(app, Some("p"));
    // SAFETY: the app
    unsafe { sync_directory_monitors(app) };
    show(app, Some("p/shown.md"), Some("shown.md"));
    put("p/shown.md", "z");
    assert_events("GP");
    // SAFETY: the app's list and the tab
    unsafe {
        glib::g_list_free((*app).editors);
        (*app).editors = null_mut();
        glib::g_free((*tab).path.cast());
        drop(Box::from_raw(tab));
    }
    free_app(app);
}

fn git() {
    let app = new_app();
    make_dir("repo/.git/refs/heads");
    make_dir("repo/.git/refs/tags");
    make_dir("repo/.git/objects");
    put("repo/.git/HEAD", "ref: refs/heads/main\n");
    put("repo/src/main.c", "x");
    set_base(app, Some("repo/src"));
    // SAFETY: the app
    unsafe {
        sync_directory_monitors(app);
        sync_directory_monitors(app); // the same .git: kept
    }
    // .git written: the git status, not the files
    put("repo/.git/index", "x");
    assert_events("G");
    put("repo/.git/index.lock", "x");
    assert_events("");
    // A branch written in refs/heads
    put("repo/.git/refs/heads/main", "0123");
    assert_events("G");
    // A first fetch: refs/remotes/origin made, then watched
    make_dir("repo/.git/refs/remotes");
    assert_events("G");
    make_dir("repo/.git/refs/remotes/origin");
    assert_events("G");
    put("repo/.git/refs/remotes/origin/main", "4567");
    assert_events("G");
    // Out of the repository: .git no longer watched
    set_base(app, Some("plain")); // not "w": the first test gave it a .git
    make_dir("plain");
    // SAFETY: the app
    unsafe { sync_directory_monitors(app) };
    put("repo/.git/index", "y");
    assert_events("");
    // Asked (window focused again)
    // SAFETY: the app
    unsafe {
        fs_watch_git_changed(app);
        fs_watch_git_changed(app);
    }
    assert_events("G");
    // schedule_refresh() with nothing pending: no event
    // SAFETY: the app
    unsafe { schedule_refresh(app) };
    assert_events("");
    // Asked twice, then freed: nothing runs later
    // SAFETY: the app throughout
    unsafe {
        (*app).file_dirty = 1;
        show(app, Some("plain"), Some("plain"));
        fs_watch_git_changed(app);
        schedule_refresh(app);
        schedule_refresh(app);
        fs_watch_free(app);
    }
    assert_events("");
    // SAFETY: the app
    unsafe {
        assert!((*app).fs_watch.is_null());
        assert!((*app).file_dirty != 0);
    }
    free_app(app);
}
