//! Unit tests of tree_nav (rust/lookin/src/explorer/tree_nav.rs): moves
//! through the visible rows (first, last, next, previous, pages, clamped at
//! the ends, from the first row when none is selected), lookup by name (top
//! level, bookmarks skipped) and by path (rows before bookmarks, folders
//! expanded, a row rebuilt while expanding looked up again), reveal_row and
//! its quiet form, the handler blocked, explorer_set_view. Needs a display:
//! skipped without one.

use lookin::core::app_types::app_static;
use crate::support::display::{no_display, window};
use crate::support::{borrowed, cstr, iterate, setenv, Suite};
use gtk4::ffi as g;
use gtk4::glib::gobject_ffi as gobject;
use lookin::core::app_types::AppData;
use lookin::explorer::explorer_row::{
    explorer_row_append, explorer_row_append_container, explorer_row_child, explorer_row_n_children, explorer_row_remove_children, ExplorerRow,
};
use lookin::explorer::explorer_tree::*;
use lookin::explorer::tree_nav::*;
use std::cell::Cell;
use std::ffi::{c_int, c_void};
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "tree_nav",
    display: true,
    cases: &[("moves", moves), ("lookup", lookup), ("reveal", reveal), ("view", view)],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

type Row = *mut ExplorerRow;

thread_local! {
    static HANDLED: Cell<i32> = const { Cell::new(0) };
    static REBUILD: Cell<bool> = const { Cell::new(false) };
}

fn spin(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        if !iterate(false) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

unsafe extern "C" fn on_selection(_tree: *mut c_void, _data: *mut c_void) {
    HANDLED.set(HANDLED.get() + 1);
}

/// As the bookmarks view: the children of an expanded folder made again
unsafe extern "C" fn on_toggled(_tree: *mut c_void, row: Row, expanded: c_int, _data: *mut c_void) {
    if expanded == 0 || !REBUILD.get() {
        return;
    }
    // SAFETY: row is a live row of the tree; the old children are kept
    // referenced while copied
    unsafe {
        let old: Vec<Row> = (0..explorer_row_n_children(row))
            .map(|i| {
                let k = explorer_row_child(row, i);
                gobject::g_object_ref(k.cast());
                k
            })
            .collect();
        explorer_row_remove_children(row);
        for k in old {
            explorer_row_append(row, (*k).type_, (*k).name, (*k).label, (*k).path);
            gobject::g_object_unref(k.cast());
        }
    }
}

fn connect(instance: *mut c_void, signal: &std::ffi::CStr, handler: unsafe extern "C" fn()) -> std::ffi::c_ulong {
    // SAFETY: a live GObject; the handler has the signal's signature
    unsafe { gobject::g_signal_connect_data(instance.cast(), signal.as_ptr(), Some(handler), null_mut(), None, 0) }
}

struct Fixture {
    app: *mut AppData,
    win: *mut g::GtkWidget,
    d1: Row,
    d2: Row,
    f: Row,
    inn: Row,
    bm: Row,
}

fn append(parent: Row, ty: &str, name: &str, label: &str, path: &str, container: bool) -> Row {
    let (t, n, l, p) = (cstr(ty), cstr(name), cstr(label), cstr(path));
    // SAFETY: a live row, C strings
    unsafe {
        if container {
            explorer_row_append_container(parent, t.as_ptr(), n.as_ptr(), l.as_ptr(), p.as_ptr())
        } else {
            explorer_row_append(parent, t.as_ptr(), n.as_ptr(), l.as_ptr(), p.as_ptr())
        }
    }
}

/// d1 (in), f, d2 (x), bm -> /d1/in; 40 files after
fn setup() -> Fixture {
    let app: *mut AppData = crate::support::app::app_new();
    // SAFETY: the fixture's app
    let tree = unsafe {
        (*app).tree.set_ptr(explorer_tree_new().cast());
        (*app).tree.ptr()
    };
    // SAFETY: a live tree
    let root = unsafe { explorer_tree_get_root(tree.cast()) };
    let bm = append(root, "bookmark", "in", "mark", "/d1/in", false);
    let d1 = append(root, "dir", "d1", "d1", "/d1", true);
    let inn = append(d1, "file", "in", "in", "/d1/in", false);
    let f = append(root, "file", "f", "f", "/f", false);
    let d2 = append(root, "dir", "d2", "d2", "/d2", true);
    append(d2, "file", "x", "x", "/d2/x", false);
    for i in 0..40 {
        let n = format!("n{i}");
        append(root, "file", &n, &n, &n, false);
    }
    HANDLED.set(0);
    REBUILD.set(false);
    // SAFETY: handlers of the signals' signatures
    unsafe {
        let sel: unsafe extern "C" fn(*mut c_void, *mut c_void) = on_selection;
        let tog: unsafe extern "C" fn(*mut c_void, Row, c_int, *mut c_void) = on_toggled;
        (*app).selection_changed_id.set(connect(tree.cast(), c"selection-changed", std::mem::transmute::<_, unsafe extern "C" fn()>(sel)));
        connect(tree.cast(), c"row-toggled", std::mem::transmute::<_, unsafe extern "C" fn()>(tog));
    }
    // SAFETY: GTK is started; the tree's widget goes into the test's window
    let win = unsafe {
        let scroll = g::gtk_scrolled_window_new();
        g::gtk_scrolled_window_set_child(scroll.cast(), explorer_tree_get_widget(tree.cast()).cast());
        g::gtk_widget_set_size_request(scroll, 200, 150);
        window(scroll)
    };
    spin(100);
    Fixture { app, win, d1, d2, f, inn, bm }
}

fn teardown(fx: Fixture) {
    // SAFETY: the fixture's window, tree and app
    unsafe { g::gtk_window_destroy(fx.win.cast()) };
    spin(20);
    // SAFETY: as above
    unsafe {
        gobject::g_object_unref((*fx.app).tree.ptr().cast());
    }
}

fn tree(fx: &Fixture) -> Tree {
    // SAFETY: the fixture's app
    unsafe { (*fx.app).tree.ptr().cast() }
}

fn selected_row(fx: &Fixture) -> Row {
    tree_nav_selected(app_static(fx.app))
}

fn selected(fx: &Fixture) -> Option<&'static str> {
    let row = selected_row(fx);
    if row.is_null() {
        None
    } else {
        // SAFETY: a live row
        unsafe { borrowed((*row).label) }
    }
}

fn visible_row(fx: &Fixture, i: u32) -> Row {
    // SAFETY: a live tree
    unsafe { explorer_tree_visible_row(tree(fx), i) }
}

fn moves() {
    if no_display() {
        return;
    }
    let fx = setup();
    let app = fx.app;
    assert!(selected_row(&fx).is_null());
    // SAFETY: the fixture's app and tree throughout
    unsafe {
        select_prev_row(app_static(app)); // none selected: the first
        assert_eq!(selected(&fx), Some("mark"));
        select_prev_row(app_static(app));
        assert_eq!(selected(&fx), Some("mark"));
        select_next_row(app_static(app));
        assert_eq!(selected(&fx), Some("d1"));
        select_last_row(app_static(app));
        assert_eq!(selected(&fx), Some("n39"));
        select_next_row(app_static(app));
        assert_eq!(selected(&fx), Some("n39"));
        select_first_row(app_static(app));
        let page = explorer_tree_page_rows(tree(&fx));
        assert!(page > 1);
        page_down_rows(app_static(app));
        assert_eq!(explorer_tree_position(tree(&fx), selected_row(&fx)), page);
        page_up_rows(app_static(app));
        assert_eq!(selected(&fx), Some("mark"));
        page_up_rows(app_static(app));
        assert_eq!(selected(&fx), Some("mark"));
        // Less than a page above: clamped to the first row
        select_row(app_static(app), visible_row(&fx, 2));
        page_up_rows(app_static(app));
        assert_eq!(selected(&fx), Some("mark"));
        // Scrolling the selected row
        select_row(app_static(app), visible_row(&fx, 20));
        let vadj = g::gtk_scrollable_get_vadjustment(explorer_tree_get_widget(tree(&fx)).cast());
        let h = g::gtk_adjustment_get_upper(vadj) / explorer_tree_n_visible(tree(&fx)) as f64;
        top_selected_row(app_static(app));
        assert!((g::gtk_adjustment_get_value(vadj) - 20.0 * h).abs() < 0.01);
        bottom_selected_row(app_static(app));
        assert!((g::gtk_adjustment_get_value(vadj) - (21.0 * h - g::gtk_adjustment_get_page_size(vadj))).abs() < 0.01);
        center_selected_row(app_static(app));
        assert!((g::gtk_adjustment_get_value(vadj) - (20.0 * h - 0.5 * (g::gtk_adjustment_get_page_size(vadj) - h))).abs() < 0.01);
        // select_row(NULL): nothing; the same row again: the handler again
        let before = HANDLED.get();
        select_row(app_static(app), null_mut());
        assert_eq!(HANDLED.get(), before);
        select_row(app_static(app), selected_row(&fx));
        assert_eq!(HANDLED.get(), before + 1);
    }
    teardown(fx);
}

fn by_name(app: *mut AppData, name: Option<&str>) -> bool {
    let n = name.map(cstr);
    // SAFETY: the fixture's app, NULL or a C string
    unsafe { select_by_name(app_static(app), n.as_ref().map_or(null(), |n| n.as_ptr())) != 0 }
}

fn by_path(app: *mut AppData, path: Option<&str>) -> bool {
    let p = path.map(cstr);
    // SAFETY: the fixture's app, NULL or a C string
    unsafe { select_by_path(app_static(app), p.as_ref().map_or(null(), |p| p.as_ptr())) != 0 }
}

fn lookup() {
    if no_display() {
        return;
    }
    let fx = setup();
    let app = fx.app;
    // By name: top level only, bookmarks skipped
    assert!(!by_name(app, Some("in")));
    assert!(by_name(app, Some("f")));
    assert_eq!(selected(&fx), Some("f"));
    assert!(!by_name(app, None));
    assert!(!by_name(app, Some("zz")));
    // By path: the row before the bookmark, its folder expanded
    assert!(by_path(app, Some("/d1/in")));
    assert_eq!(selected(&fx), Some("in"));
    // SAFETY: a live tree and row
    assert!(unsafe { explorer_tree_is_expanded(tree(&fx), fx.d1) } != 0);
    assert!(!by_path(app, Some("/none")));
    assert!(!by_path(app, None));
    // A bookmark's target only a bookmark has: the bookmark
    // SAFETY: a live tree
    append(unsafe { explorer_tree_get_root(tree(&fx)) }, "bookmark", "o", "other", "/elsewhere", false);
    assert!(by_path(app, Some("/elsewhere")));
    assert_eq!(selected(&fx), Some("other"));
    // Rebuilt while expanding: the new copy selected
    REBUILD.set(true);
    assert!(by_path(app, Some("/d2/x")));
    assert_eq!(selected(&fx), Some("x"));
    // SAFETY: a live tree; the selected row is live
    assert!(unsafe { (*explorer_tree_get_selected(tree(&fx))).parent } == fx.d2);
    teardown(fx);
}

fn reveal() {
    if no_display() {
        return;
    }
    let fx = setup();
    let app = fx.app;
    // SAFETY: the fixture's app, tree and rows throughout
    unsafe {
        assert_eq!(reveal_row(app_static(app), null_mut()), 0);
        assert!(reveal_row(app_static(app), fx.inn) != 0);
        assert_eq!(selected(&fx), Some("in"));
        explorer_tree_collapse_all(tree(&fx));
        let before = HANDLED.get();
        assert!(reveal_row_quietly(app_static(app), fx.inn) != 0);
        assert_eq!(selected(&fx), Some("in"));
        assert_eq!(HANDLED.get(), before); // quietly
        // Rebuilt while expanding: the row is gone, nothing selected
        explorer_tree_collapse_all(tree(&fx));
        explorer_tree_unselect_all(tree(&fx));
        REBUILD.set(true);
        let x = explorer_row_child(fx.d2, 0);
        gobject::g_object_ref(x.cast());
        assert_eq!(reveal_row(app_static(app), x), 0);
        assert!(selected_row(&fx).is_null());
        gobject::g_object_unref(x.cast());
        // Blocked: no handler call
        let before = HANDLED.get();
        tree_nav_block_selection_handler(app_static(app));
        select_row(app_static(app), fx.f);
        tree_nav_unblock_selection_handler(app_static(app));
        assert_eq!(HANDLED.get(), before);
        select_row(app_static(app), fx.bm);
        assert_eq!(HANDLED.get(), before + 1);
    }
    teardown(fx);
}

fn view() {
    let app: *mut AppData = crate::support::app::app_new();
    // SAFETY: the case's app, then NULL
    unsafe {
        assert!(tree_nav_selected(app_static(app)).is_null());
        // No tree or no handler: blocking does nothing
        tree_nav_block_selection_handler(app_static(app));
        tree_nav_unblock_selection_handler(app_static(app));
        assert_eq!(explorer_set_view(app_static(app), 0), 0);
        assert!(explorer_set_view(app_static(app), 2) != 0);
        assert_eq!((*app).sidebar_view.get(), 2);
        assert_eq!(explorer_set_view(app_static(app), 2), 0);
    }
}
