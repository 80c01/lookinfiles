//! Unit tests of fs_watch (rust/lookin/src/explorer/fs_watch.rs) on a tree
//! of the test, with real file monitors and the 150 ms debounce: a folder's
//! entries made, removed or renamed (files changed), a file written (git
//! status changed), lock, temporary, backup and .git names ignored, a
//! pending folder change forgotten; the expanded folders that are gone
//! pruned; the previewed file written (preview stale) unless its editor tab
//! keeps the preview or it is a configuration file open in a tab, no longer
//! watched after monitor_file(NULL); the .git folder and its refs (a new
//! remote's folder watched once it appears); fs_watch_git_changed(), and
//! Explorer::fs_watch_free() dropping a pending refresh.

use crate::support::app::app_new;
use crate::support::editor::{list_push, tab_new};
use crate::support::{iterate, setenv, tmp_dir, Suite};
use lookin::core::app_events::AppEvent;
use lookin::core::app_events::{app_events_free, app_events_subscribe};
use lookin::core::app_types::App;
use lookin::explorer::fs_watch::*;
use lookin::preview::preview_state;
use std::cell::RefCell;
use std::io::Write;
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "fs_watch",
    display: false,
    cases: &[("folders", folders), ("preview", preview), ("git", git)],
    init: Some(init),
    fini: Some(fini),
};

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

fn on_files(_app: App) {
    EVENTS.with_borrow_mut(|e| e.push('F'));
}

fn on_git(_app: App) {
    EVENTS.with_borrow_mut(|e| e.push('G'));
}

fn on_stale(_app: App) {
    EVENTS.with_borrow_mut(|e| e.push('P'));
}

fn at(rel: &str) -> PathBuf {
    ROOT.with_borrow(|r| r.join(rel))
}

fn bytes(rel: &str) -> Vec<u8> {
    at(rel).into_os_string().into_encoded_bytes()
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

fn new_app() -> App {
    let app = app_new();
    app_events_subscribe(app, AppEvent::FilesChanged, Some(on_files));
    app_events_subscribe(app, AppEvent::GitStatusChanged, Some(on_git));
    app_events_subscribe(app, AppEvent::PreviewStale, Some(on_stale));
    app
}

fn free_app(app: App) {
    app.explorer.fs_watch_free();
    assert!(!app.explorer.fs_watch_has_state());
    app.explorer.fs_watch_free(); // twice: nothing
    preview_state::preview_state_free(app);
    app_events_free(app);
    app.explorer.expanded_paths.borrow_mut().clear();
    app.explorer.base_dir.clear();
}

fn set_base(app: App, rel: Option<&str>) {
    app.explorer.base_dir.set(rel.map(bytes).as_deref());
}

fn expand(app: App, rel: &str) {
    app.explorer.expanded_paths.borrow_mut().insert(bytes(rel));
}

fn remove_all_expanded(app: App) {
    app.explorer.expanded_paths.borrow_mut().clear();
}

fn show(app: App, rel: Option<&str>, name: Option<&str>) {
    preview_state::set_file(app, rel.map(bytes).as_deref(), name.map(str::as_bytes));
}

fn watch(app: App, rel: Option<&str>) {
    watch_file(app, rel.map(bytes).as_deref());
}

fn folders() {
    let app = new_app();
    make_dir("w/a");
    make_dir("w/b");
    put("w/f.txt", "x");
    set_base(app, Some("w"));
    expand(app, "w/a");
    expand(app, "w/gone"); // missing: pruned
    sync_directory_monitors(app);
    assert_eq!(app.explorer.expanded_paths.borrow().len(), 1);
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
    app.explorer.fs_watch_forget_dir_changes();
    assert_events("G"); // its writing still told
                        // Collapsed: no longer watched; expanded again: watched
    remove_all_expanded(app);
    monitor_directory(app);
    put("w/a/in2.c", "x");
    assert_events("");
    expand(app, "w/a");
    monitor_directory(app);
    put("w/a/in3.c", "x");
    assert_events("F");
    // Another folder shown: the old one no longer watched
    set_base(app, Some("w/b"));
    remove_all_expanded(app);
    sync_directory_monitors(app);
    put("w/other.txt", "x");
    assert_events("");
    put("w/b/i", "x");
    assert_events("F");
    // A refresh pending at the end: dropped
    put("w/b/j", "x");
    run_for(50_000, false);
    app.explorer.fs_watch_free();
    assert_events("");
    free_app(app);
}

fn preview() {
    let app = new_app();
    put("p/shown.md", "x");
    show(app, Some("p/shown.md"), Some("shown.md"));
    watch(app, Some("p/shown.md"));
    put("p/shown.md", "changed");
    assert_events("GP");
    assert!(!app.preview.file_dirty.get());
    // Its editor tab keeps the preview (Update Preview unchecked)
    let tab = tab_new(None, None);
    tab.path.set(Some(&bytes("p/shown.md")));
    tab.preview_paused.set(true);
    list_push(&app.editors.tabs, &tab);
    put("p/shown.md", "again");
    assert_events("G");
    tab.preview_paused.set(false);
    put("p/shown.md", "and again");
    assert_events("GP"); // a tab not paused, outside the configuration
                         // Removed: stale too
    remove_file("p/shown.md");
    assert_events("GP");
    // No preview: not stale
    put("p/shown.md", "back");
    watch(app, Some("p/shown.md"));
    show(app, None, None);
    put("p/shown.md", "x");
    assert_events("G");
    // No longer watched
    show(app, Some("p/shown.md"), Some("shown.md"));
    watch(app, None);
    put("p/shown.md", "y");
    assert_events("");
    // A configuration file open in a tab: the tab is the one edited
    let config = gtk4::glib::user_config_dir();
    let cfg = config.join("lookin-test.ini");
    std::fs::create_dir_all(&config).unwrap();
    std::fs::write(&cfg, "a").unwrap();
    let cfg_path = cfg.to_str().unwrap().as_bytes();
    preview_state::set_file(app, Some(cfg_path), Some(b"lookin-test.ini"));
    watch_file(app, Some(cfg_path));
    put(".config/lookin-test.ini", "b");
    assert_events("GP"); // no tab on it
    tab.path.set(Some(cfg_path));
    put(".config/lookin-test.ini", "c");
    assert_events("G");
    // Another file of a watched folder written: not the preview
    watch(app, None);
    set_base(app, Some("p"));
    sync_directory_monitors(app);
    show(app, Some("p/shown.md"), Some("shown.md"));
    put("p/other.md", "o");
    assert_events("F");
    put("p/other.md", "written");
    assert_events("G");
    set_base(app, None);
    // The file previewed in a watched folder: written, stale
    watch(app, None);
    set_base(app, Some("p"));
    sync_directory_monitors(app);
    show(app, Some("p/shown.md"), Some("shown.md"));
    put("p/shown.md", "z");
    assert_events("GP");
    app.editors.tabs.borrow_mut().clear();
    tab.path.clear();
    drop(tab);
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
    sync_directory_monitors(app);
    sync_directory_monitors(app); // the same .git: kept;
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
    sync_directory_monitors(app);
    put("repo/.git/index", "y");
    assert_events("");
    // Asked (window focused again)
    fs_watch_git_changed(app);
    fs_watch_git_changed(app);
    assert_events("G");
    // schedule_refresh() with nothing pending: no event
    schedule_refresh(app);
    assert_events("");
    // Asked twice, then freed: nothing runs later
    app.preview.file_dirty.set(true);
    show(app, Some("plain"), Some("plain"));
    fs_watch_git_changed(app);
    schedule_refresh(app);
    schedule_refresh(app);
    app.explorer.fs_watch_free();
    assert_events("");
    assert!(!app.explorer.fs_watch_has_state());
    assert!(app.preview.file_dirty.get());
    free_app(app);
}
