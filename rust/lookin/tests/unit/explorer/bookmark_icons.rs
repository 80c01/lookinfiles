//! Unit tests of bookmark_icons (rust/lookin/src/explorer/bookmark_icons.rs):
//! URL targets; the icon of a link from its target's last known kind (file
//! icon, folder, missing, unknown, URL, saved workspace and search); a
//! check that relabels the links to the target only, and selects the
//! selected link again, only when the kind changed and the bookmarks view
//! is shown. Needs a display: skipped without one.

use crate::support::display::{no_display, window};
use crate::support::{borrowed, cstr, iterate, owned, tmp_dir, Suite};
use gtk4::glib::gobject_ffi as gobject;
use lookin::core::app_types::AppData;
use lookin::core::path_kind::{path_kind_check, path_kind_clear, path_kind_lookup};
use lookin::explorer::bookmark_icons::{bookmark_icon_apply, bookmark_icon_check, bookmark_target_is_uri};
use lookin::explorer::explorer_row::{explorer_row_append, explorer_row_append_container, explorer_row_new_root, explorer_row_set_label, ExplorerRow};
use lookin::explorer::explorer_tree::{explorer_tree_get_root, explorer_tree_get_widget, explorer_tree_new, explorer_tree_select, explorer_tree_set_expanded};
use lookin::search::deep_search_store::deep_search_target_make;
use lookin::workspace::session_store::session_target_make;
use std::cell::{Cell, RefCell};
use std::ffi::{c_int, c_void, CStr, CString};
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "bookmark_icons",
    display: true,
    cases: &[("is_uri", is_uri), ("apply", apply), ("check", check)],
    init: Some(init),
    fini: Some(fini),
    ..Suite::BASE
};

// PathKind (src/core/path_kind.h), SidebarView (src/core/app_types.h)
use lookin::core::path_kind::PATH_KIND_UNKNOWN;
use lookin::core::app_types::{SIDEBAR_VIEW_BOOKMARKS, SIDEBAR_VIEW_FILES};

type Row = *mut ExplorerRow;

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

unsafe extern "C" fn on_selection(_tree: *mut c_void, _data: *mut c_void) {
    EMITTED.set(EMITTED.get() + 1);
}

fn kind(path: &CStr) -> c_int {
    // SAFETY: a C string
    unsafe { path_kind_lookup(path.as_ptr()) }
}

fn check_kind(path: &CStr) -> bool {
    // SAFETY: a C string, no callback
    unsafe { path_kind_check(path.as_ptr(), None, null_mut()) != 0 }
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
    let c = t.map(cstr);
    // SAFETY: NULL or a C string
    unsafe { bookmark_target_is_uri(c.as_ref().map_or(null(), |c| c.as_ptr())) != 0 }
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

fn s(p: *const std::ffi::c_char) -> Option<&'static str> {
    // SAFETY: NULL or a string of a live row
    unsafe { borrowed(p) }
}

#[track_caller]
fn assert_icon(row: Row, icon: &str, glyph: &str) {
    // SAFETY: a live row
    unsafe {
        bookmark_icon_apply(row);
        assert_eq!(s((*row).icon_name), Some(icon));
        assert_eq!(s((*row).glyph), Some(glyph));
        assert_eq!(s((*row).label), s((*row).name));
    }
}

fn append(parent: Row, ty: &str, name: &str, label: &str, path: &CStr) -> Row {
    let (t, n, l) = (cstr(ty), cstr(name), cstr(label));
    // SAFETY: a live row, C strings
    unsafe { explorer_row_append(parent, t.as_ptr(), n.as_ptr(), l.as_ptr(), path.as_ptr()) }
}

fn c_path(p: PathBuf) -> CString {
    cstr(p.to_str().unwrap())
}

fn apply() {
    if no_display() {
        return;
    }
    path_kind_clear();
    // SAFETY: a new root row
    let root_row = unsafe { explorer_row_new_root() };
    let file = c_path(root().join("notes.md"));
    let dir = c_path(root().join("dir"));
    let missing = c_path(root().join("missing"));
    let r = append(root_row, "bookmark", "n", "old", &file);
    assert_icon(r, "", "unknown"); // never read
    check_kind(&file);
    wait_kind(&file);
    assert_icon(r, "notes.md", "unknown");
    let r = append(root_row, "bookmark", "d", "old", &dir);
    check_kind(&dir);
    wait_kind(&dir);
    assert_icon(r, "", "folder");
    let r = append(root_row, "bookmark", "m", "old", &missing);
    check_kind(&missing);
    wait_kind(&missing);
    assert_icon(r, "", "missing");
    let r = append(root_row, "bookmark", "u", "old", c"https://example.org");
    assert_icon(r, "", "link");
    // SAFETY: C strings; new strings handed over
    let (ws, search) = unsafe {
        (
            cstr(&owned(session_target_make(c"0123abcd".as_ptr())).unwrap()),
            cstr(&owned(deep_search_target_make(c"0123abcd".as_ptr())).unwrap()),
        )
    };
    let r = append(root_row, "bookmark", "w", "old", &ws);
    assert_icon(r, "", "view-dual");
    let r = append(root_row, "bookmark", "s", "old", &search);
    assert_icon(r, "", "edit-find");
    // SAFETY: the root row's reference
    unsafe { gobject::g_object_unref(root_row.cast()) };
}

fn icon_check(app: *mut AppData, target: &CStr) {
    // SAFETY: NULL or the case's app, a C string
    unsafe { bookmark_icon_check(app, target.as_ptr()) };
}

fn set_label(row: Row, label: &str) {
    let l = cstr(label);
    // SAFETY: a live row, a C string
    unsafe { explorer_row_set_label(row, l.as_ptr()) };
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
        let app: *mut AppData = Box::into_raw(Box::new(std::mem::zeroed()));
        (*app).tree = explorer_tree_new();
        (*app).sidebar_view = SIDEBAR_VIEW_BOOKMARKS;
        let win = window(explorer_tree_get_widget((*app).tree).cast());
        (app, win)
    };
    // SAFETY: the case's app
    let tree = unsafe { (*app).tree };
    // SAFETY: a live tree
    let top = unsafe { explorer_tree_get_root(tree) };
    let (g, e) = (cstr("g"), cstr(""));
    // SAFETY: a live row, C strings
    let group = unsafe { explorer_row_append_container(top, c"folder".as_ptr(), g.as_ptr(), g.as_ptr(), e.as_ptr()) };
    let link = append(group, "bookmark", "link", "old", &target);
    let not_link = append(top, "file", "file", "old", &target);
    let to_other = append(top, "bookmark", "other", "old", &other);
    // SAFETY: the live tree and its rows; a handler of the signal's signature
    unsafe {
        explorer_tree_set_expanded(tree, group, 1);
        explorer_tree_select(tree, link);
        let cb: unsafe extern "C" fn(*mut c_void, *mut c_void) = on_selection;
        gobject::g_signal_connect_data(
            tree.cast(),
            c"selection-changed".as_ptr(),
            Some(std::mem::transmute::<unsafe extern "C" fn(*mut c_void, *mut c_void), unsafe extern "C" fn()>(cb)),
            null_mut(),
            None,
            0,
        );
    }
    EMITTED.set(0);
    // No app, a URL: nothing read
    icon_check(null_mut(), &target);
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
    // SAFETY: live rows
    unsafe {
        assert_eq!(s((*link).glyph), Some("folder"));
        assert_eq!(s((*link).label), Some("link"));
        assert_eq!(s((*not_link).label), Some("old"));
        assert_eq!(s((*to_other).label), Some("old"));
    }
    assert_eq!(EMITTED.get(), 1);
    // Read again, the same kind: nothing
    set_label(link, "again");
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
    // SAFETY: a live row
    assert_eq!(s(unsafe { (*link).label }), Some("again"));
    assert_eq!(EMITTED.get(), 1);
    // Another view shown: relabelled on the bookmarks view only
    let _ = std::fs::remove_dir(&target_path);
    // SAFETY: the case's app
    unsafe { (*app).sidebar_view = SIDEBAR_VIEW_FILES };
    path_kind_clear();
    icon_check(app, &target);
    wait_kind(&target);
    // SAFETY: a live row
    assert_eq!(s(unsafe { (*link).label }), Some("again"));
    // Another link selected: relabelled, not selected again
    // SAFETY: the case's app and tree
    unsafe {
        (*app).sidebar_view = SIDEBAR_VIEW_BOOKMARKS;
        explorer_tree_select(tree, to_other);
    }
    EMITTED.set(0);
    std::fs::create_dir(&target_path).unwrap();
    path_kind_clear();
    icon_check(app, &target);
    wait_kind(&target);
    // SAFETY: a live row
    unsafe {
        assert_eq!(s((*link).label), Some("link"));
        assert_eq!(s((*link).glyph), Some("folder"));
    }
    assert_eq!(EMITTED.get(), 0);
    // A row not a link selected, to the target: not selected again
    // SAFETY: the case's tree
    unsafe { explorer_tree_select(tree, not_link) };
    EMITTED.set(0);
    let _ = std::fs::remove_dir(&target_path);
    path_kind_clear();
    icon_check(app, &target);
    wait_kind(&target);
    // SAFETY: a live row
    assert_eq!(s(unsafe { (*link).glyph }), Some("missing"));
    assert_eq!(EMITTED.get(), 0);
    std::fs::create_dir(&target_path).unwrap();

    // No tree: nothing relabelled
    set_label(link, "kept");
    let _ = std::fs::remove_dir(&target_path);
    path_kind_clear();
    // SAFETY: the case's app
    unsafe { (*app).tree = null_mut() };
    icon_check(app, &target);
    wait_kind(&target);
    // SAFETY: a live row
    assert_eq!(s(unsafe { (*link).label }), Some("kept"));
    // SAFETY: the case's app, window and tree
    unsafe {
        (*app).tree = tree;
        std::fs::create_dir(&target_path).unwrap();
        gtk4::ffi::gtk_window_destroy(win.cast());
        gobject::g_object_unref(tree.cast());
        drop(Box::from_raw(app));
    }
}
