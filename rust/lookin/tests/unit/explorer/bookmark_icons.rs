//! Unit tests of bookmark_icons (rust/lookin/src/explorer/bookmark_icons.rs):
//! URL targets; the icon of a link from its target's last known kind (file
//! icon, folder, missing, unknown, URL, saved workspace and search); a
//! check that relabels the links to the target only, and selects the
//! selected link again, only when the kind changed and the bookmarks view
//! is shown. Needs a display: skipped without one.

use gtk4::prelude::ObjectType as _;
use gtk4::prelude::Cast;
use lookin::core::app_types::App;
use crate::support::display::{no_display, window};
use crate::support::{cstr, iterate, tmp_dir, Suite};
use gtk4::glib::gobject_ffi as gobject;
use lookin::core::path_kind::{path_kind_check, path_kind_clear, path_kind_lookup};
use lookin::explorer::bookmark_icons::{bookmark_icon_apply, bookmark_icon_check, bookmark_target_is_uri};
use lookin::explorer::explorer_row::RowObj;
use lookin::explorer::tree_nav::tree_nav_tree;
use lookin::search::deep_search_store::deep_search_target_make;
use lookin::workspace::session_store::session_target_make;
use std::cell::{Cell, RefCell};
use std::ffi::{c_int, CStr, CString};
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "bookmark_icons",
    display: true,
    cases: &[("is_uri", is_uri), ("apply", apply), ("check", check)],
    init: Some(init),
    fini: Some(fini),
    ..Suite::BASE
};

// PathKind (core/path_kind.rs), SidebarView (core/app_types.rs)
use lookin::core::path_kind::PATH_KIND_UNKNOWN;
use lookin::core::app_types::{SIDEBAR_VIEW_BOOKMARKS, SIDEBAR_VIEW_FILES};

thread_local! {
    static ROOT: RefCell<PathBuf> = RefCell::new(PathBuf::new());
    static EMITTED: Cell<u32> = const { Cell::new(0) };
}

fn root() -> PathBuf {
    ROOT.with_borrow(PathBuf::clone)
}

fn init() {
    let root = tmp_dir("test-bookmark-icons-XXXXXX");
    std::fs::create_dir(root.join("dir")).unwrap();
    std::fs::write(root.join("notes.md"), "x").unwrap();
    ROOT.with_borrow_mut(|r| *r = root);
}

fn fini() {
    let root = root();
    let _ = std::fs::remove_dir(root.join("dir"));
    let _ = std::fs::remove_file(root.join("notes.md"));
    let _ = std::fs::remove_dir(&root);
}

fn kind(path: &CStr) -> c_int {
    path_kind_lookup(path.to_bytes())
}

fn check_kind(path: &CStr) -> bool {
    path_kind_check(path.to_bytes(), |_, _, _| {})
}

/// The main loop run until path's kind is read (at most 2 s)
fn wait_kind(path: &CStr) {
    let end = Instant::now() + Duration::from_secs(2);
    while kind(path) == PATH_KIND_UNKNOWN && Instant::now() < end {
        if !iterate(false) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    for _ in 0..20 {
        iterate(false);
    }
}

fn is_uri_of(t: Option<&str>) -> bool {
    bookmark_target_is_uri(t.unwrap_or_default().as_bytes())
}

fn is_uri() {
    assert!(is_uri_of(Some("https://example.org")));
    assert!(is_uri_of(Some("sftp://host/path")));
    assert!(!is_uri_of(None));
    assert!(!is_uri_of(Some("/home/x")));
    assert!(!is_uri_of(Some("mailto:x"))); // no "://"
    assert!(!is_uri_of(Some("://x"))); // no scheme
    assert!(!is_uri_of(Some("1a://b"))); // a scheme starts with a letter
}

#[track_caller]
fn assert_icon(row: &RowObj, icon: &str, glyph: &str) {
    bookmark_icon_apply(row);
    assert_eq!(row.icon_name(), icon);
    assert_eq!(row.glyph(), glyph);
    assert_eq!(row.label(), row.name());
}

fn append(parent: &RowObj, ty: &'static str, name: &str, label: &str, path: &CStr) -> RowObj {
    parent.append(ty, name, label, path.to_bytes()).expect("a container")
}

fn c_path(p: PathBuf) -> CString {
    cstr(p.to_str().unwrap())
}

fn apply() {
    if no_display() {
        return;
    }
    path_kind_clear();
    let root_row = RowObj::new_root();
    let file = c_path(root().join("notes.md"));
    let dir = c_path(root().join("dir"));
    let missing = c_path(root().join("missing"));
    let r = append(&root_row, "bookmark", "n", "old", &file);
    assert_icon(&r, "", "unknown"); // never read
    check_kind(&file);
    wait_kind(&file);
    assert_icon(&r, "notes.md", "unknown");
    let r = append(&root_row, "bookmark", "d", "old", &dir);
    check_kind(&dir);
    wait_kind(&dir);
    assert_icon(&r, "", "folder");
    let r = append(&root_row, "bookmark", "m", "old", &missing);
    check_kind(&missing);
    wait_kind(&missing);
    assert_icon(&r, "", "missing");
    let r = append(&root_row, "bookmark", "u", "old", c"https://example.org");
    assert_icon(&r, "", "link");
    let (ws, search) = (
        cstr(&String::from_utf8(session_target_make(b"0123abcd").unwrap()).unwrap()),
        cstr(&String::from_utf8(deep_search_target_make(b"0123abcd").unwrap()).unwrap()),
    );
    let r = append(&root_row, "bookmark", "w", "old", &ws);
    assert_icon(&r, "", "view-dual");
    let r = append(&root_row, "bookmark", "s", "old", &search);
    assert_icon(&r, "", "edit-find");
}

fn icon_check(app: App, target: &CStr) {
    bookmark_icon_check(app, target.to_bytes());
}

fn set_label(row: &RowObj, label: &str) {
    row.set_label(label);
}

fn check() {
    if no_display() {
        return;
    }
    path_kind_clear();
    let target_path = root().join("dir");
    let target = c_path(target_path.clone());
    let other = c_path(root().join("notes.md"));
    // SAFETY: a zeroed AppData is what g_new0() gave; GTK is started; the
    // tree's widget goes into the test's window
    let (app, win) = unsafe {
        let app: App = crate::support::app::app_new();
        crate::support::app::new_tree(app);
        (*app).sidebar_view.set(SIDEBAR_VIEW_BOOKMARKS);
        let win = window(tree_nav_tree(app).expect("a tree").widget().as_ptr());
        (app, win)
    };
    let tree = tree_nav_tree(app).expect("a tree");
    let top = tree.root();
    let group = top.append_container("folder", "g", "g", "").expect("a container");
    let link = append(&group, "bookmark", "link", "old", &target);
    let not_link = append(&top, "file", "file", "old", &target);
    let to_other = append(&top, "bookmark", "other", "old", &other);
    tree.set_expanded(&group, true);
    tree.select(&link);
    tree.connect_selection_changed(|_| EMITTED.set(EMITTED.get() + 1));
    EMITTED.set(0);
    // A URL: nothing read
    icon_check(app, c"https://example.org");
    for _ in 0..50 {
        iterate(false);
    }
    for _ in 0..300 {
        // a check would end within 300 ms
        iterate(false);
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(kind(&target), PATH_KIND_UNKNOWN);
    assert_eq!(kind(c"https://example.org"), PATH_KIND_UNKNOWN);
    // Read: the links to it relabelled (a link inside a group too), the
    // selected one selected again
    icon_check(app, &target);
    wait_kind(&target);
    assert_eq!(link.glyph(), "folder");
    assert_eq!(link.label(), "link");
    assert_eq!(not_link.label(), "old");
    assert_eq!(to_other.label(), "old");
    assert_eq!(EMITTED.get(), 1);
    // Read again, the same kind: nothing
    set_label(&link, "again");
    icon_check(app, &target);
    let mut i = 0;
    while i < 100 && !check_kind(&target) {
        iterate(false);
        std::thread::sleep(Duration::from_millis(1));
        i += 1;
    }
    for _ in 0..50 {
        iterate(false);
    }
    assert_eq!(link.label(), "again");
    assert_eq!(EMITTED.get(), 1);
    // Another view shown: relabelled on the bookmarks view only
    let _ = std::fs::remove_dir(&target_path);
    (*app).sidebar_view.set(SIDEBAR_VIEW_FILES);
    path_kind_clear();
    icon_check(app, &target);
    wait_kind(&target);
    assert_eq!(link.label(), "again");
    // Another link selected: relabelled, not selected again
    (*app).sidebar_view.set(SIDEBAR_VIEW_BOOKMARKS);
    tree.select(&to_other);
    EMITTED.set(0);
    std::fs::create_dir(&target_path).unwrap();
    path_kind_clear();
    icon_check(app, &target);
    wait_kind(&target);
    assert_eq!(link.label(), "link");
    assert_eq!(link.glyph(), "folder");
    assert_eq!(EMITTED.get(), 0);
    // A row not a link selected, to the target: not selected again
    tree.select(&not_link);
    EMITTED.set(0);
    let _ = std::fs::remove_dir(&target_path);
    path_kind_clear();
    icon_check(app, &target);
    wait_kind(&target);
    assert_eq!(link.glyph(), "missing");
    assert_eq!(EMITTED.get(), 0);
    std::fs::create_dir(&target_path).unwrap();

    // No tree: nothing relabelled
    set_label(&link, "kept");
    let _ = std::fs::remove_dir(&target_path);
    path_kind_clear();
    (*app).tree.clear();
    icon_check(app, &target);
    wait_kind(&target);
    // SAFETY: a live row
    assert_eq!(link.label(), "kept");
    // SAFETY: the case's app, window and tree
    unsafe {
        app.tree.set(Some(tree.upcast_ref()));
        std::fs::create_dir(&target_path).unwrap();
        gtk4::ffi::gtk_window_destroy(win.cast());
        gobject::g_object_unref((*app).tree.ptr().cast());
    }
}
