//! Unit tests of tree_nav (rust/lookin/src/explorer/tree_nav.rs): moves
//! through the visible rows (first, last, next, previous, pages, clamped at
//! the ends, from the first row when none is selected), lookup by name (top
//! level, bookmarks skipped) and by path (rows before bookmarks, folders
//! expanded, a row rebuilt while expanding looked up again), reveal_row and
//! its quiet form, the handler blocked, explorer_set_view. Needs a display:
//! skipped without one.

use crate::support::app::{app_new, new_tree, spin};
use crate::support::display::no_display;
use crate::support::gui::window;
use crate::support::{setenv, Suite};
use gtk4::prelude::*;
use lookin::core::app_types::App;
use lookin::core::view_modes::SidebarView;
use lookin::explorer::explorer_row::RowObj;
use lookin::explorer::explorer_tree::ExplorerTreeObj;
use std::cell::Cell;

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

thread_local! {
    static HANDLED: Cell<i32> = const { Cell::new(0) };
    static REBUILD: Cell<bool> = const { Cell::new(false) };
}

/// As the bookmarks view: the children of an expanded folder made again
fn on_toggled(row: &RowObj, expanded: bool) {
    if !expanded || !REBUILD.get() {
        return;
    }
    let old = row.children();
    row.remove_children();
    for k in old {
        row.append("file", k.name_bytes(), k.label(), k.path_bytes()).expect("a container");
    }
}

struct Fixture {
    app: App,
    win: gtk4::Window,
    d1: RowObj,
    d2: RowObj,
    f: RowObj,
    inn: RowObj,
    bm: RowObj,
}

fn append(parent: &RowObj, ty: &'static str, name: &str, label: &str, path: &str, container: bool) -> RowObj {
    if container {
        parent.append_container(ty, name, label, path).expect("a container")
    } else {
        parent.append(ty, name, label, path).expect("a container")
    }
}

/// d1 (in), f, d2 (x), bm -> /d1/in; 40 files after
fn setup() -> Fixture {
    let app = app_new();
    let tree = new_tree(app);
    let root = tree.root();
    let bm = append(&root, "bookmark", "in", "mark", "/d1/in", false);
    let d1 = append(&root, "dir", "d1", "d1", "/d1", true);
    let inn = append(&d1, "file", "in", "in", "/d1/in", false);
    let f = append(&root, "file", "f", "f", "/f", false);
    let d2 = append(&root, "dir", "d2", "d2", "/d2", true);
    append(&d2, "file", "x", "x", "/d2/x", false);
    for i in 0..40 {
        let n = format!("n{i}");
        append(&root, "file", &n, &n, &n, false);
    }
    HANDLED.set(0);
    REBUILD.set(false);
    let id = tree.connect_selection_changed(|_| HANDLED.set(HANDLED.get() + 1));
    app.explorer.selection_changed_id.replace(Some(id)); // kept to block it
    tree.connect_row_toggled(|_, row, open| on_toggled(row, open));
    let scroll = gtk4::ScrolledWindow::builder().child(&tree.widget()).width_request(200).height_request(150).build();
    let win = window(&scroll);
    spin(100);
    Fixture { app, win, d1, d2, f, inn, bm }
}

fn teardown(fx: Fixture) {
    fx.win.destroy();
    spin(20);
}

fn tree(fx: &Fixture) -> ExplorerTreeObj {
    fx.app.explorer.tree().expect("a tree")
}

fn selected_row(fx: &Fixture) -> Option<RowObj> {
    fx.app.explorer.selected_row()
}

fn selected(fx: &Fixture) -> Option<String> {
    selected_row(fx).map(|row| row.label())
}

fn visible_row(fx: &Fixture, i: u32) -> RowObj {
    tree(fx).visible_row(i).expect("a visible row")
}

fn moves() {
    if no_display() {
        return;
    }
    let fx = setup();
    let app = fx.app;
    assert!(selected_row(&fx).is_none());
    app.explorer.select_prev_row(); // none selected: the first
    assert_eq!(selected(&fx).as_deref(), Some("mark"));
    app.explorer.select_prev_row();
    assert_eq!(selected(&fx).as_deref(), Some("mark"));
    app.explorer.select_next_row();
    assert_eq!(selected(&fx).as_deref(), Some("d1"));
    app.explorer.select_last_row();
    assert_eq!(selected(&fx).as_deref(), Some("n39"));
    app.explorer.select_next_row();
    assert_eq!(selected(&fx).as_deref(), Some("n39"));
    app.explorer.select_first();
    let page = tree(&fx).page_rows();
    assert!(page > 1);
    app.explorer.page_down_rows();
    assert_eq!(tree(&fx).position(&selected_row(&fx).expect("a selection")), Some(page as u32));
    app.explorer.page_up_rows();
    assert_eq!(selected(&fx).as_deref(), Some("mark"));
    app.explorer.page_up_rows();
    assert_eq!(selected(&fx).as_deref(), Some("mark"));
    // Less than a page above: clamped to the first row
    app.explorer.select(&visible_row(&fx, 2));
    app.explorer.page_up_rows();
    assert_eq!(selected(&fx).as_deref(), Some("mark"));
    // Scrolling the selected row
    app.explorer.select(&visible_row(&fx, 20));
    let vadj = tree(&fx).widget().downcast::<gtk4::ListView>().unwrap().vadjustment().unwrap();
    let h = vadj.upper() / tree(&fx).n_visible() as f64;
    app.explorer.top_selected_row();
    assert!((vadj.value() - 20.0 * h).abs() < 0.01);
    app.explorer.bottom_selected_row();
    assert!((vadj.value() - (21.0 * h - vadj.page_size())).abs() < 0.01);
    app.explorer.center_selected_row();
    assert!((vadj.value() - (20.0 * h - 0.5 * (vadj.page_size() - h))).abs() < 0.01);
    // The same row again: the handler again
    let before = HANDLED.get();
    app.explorer.select(&selected_row(&fx).expect("a selection"));
    assert_eq!(HANDLED.get(), before + 1);
    teardown(fx);
}

fn by_name(app: App, name: &str) -> bool {
    app.explorer.select_by_name(name.as_bytes())
}

fn by_path(app: App, path: &str) -> bool {
    app.explorer.select_by_path(path.as_bytes())
}

fn lookup() {
    if no_display() {
        return;
    }
    let fx = setup();
    let app = fx.app;
    // By name: top level only, bookmarks skipped
    assert!(!by_name(app, "in"));
    assert!(by_name(app, "f"));
    assert_eq!(selected(&fx).as_deref(), Some("f"));
    assert!(!by_name(app, "zz"));
    // By path: the row before the bookmark, its folder expanded
    assert!(by_path(app, "/d1/in"));
    assert_eq!(selected(&fx).as_deref(), Some("in"));
    assert!(tree(&fx).is_expanded(&fx.d1));
    assert!(!by_path(app, "/none"));
    // A bookmark's target only a bookmark has: the bookmark
    append(&tree(&fx).root(), "bookmark", "o", "other", "/elsewhere", false);
    assert!(by_path(app, "/elsewhere"));
    assert_eq!(selected(&fx).as_deref(), Some("other"));
    // Rebuilt while expanding: the new copy selected
    REBUILD.set(true);
    assert!(by_path(app, "/d2/x"));
    assert_eq!(selected(&fx).as_deref(), Some("x"));
    assert!(tree(&fx).selected().and_then(|r| r.parent_or_root()) == Some(fx.d2.clone()));
    teardown(fx);
}

fn reveal() {
    if no_display() {
        return;
    }
    let fx = setup();
    let app = fx.app;
    assert!(app.explorer.reveal(&fx.inn));
    assert_eq!(selected(&fx).as_deref(), Some("in"));
    tree(&fx).collapse_all();
    let before = HANDLED.get();
    assert!(app.explorer.reveal_quietly(&fx.inn));
    assert_eq!(selected(&fx).as_deref(), Some("in"));
    assert_eq!(HANDLED.get(), before); // quietly
                                       // Rebuilt while expanding: the row is gone, nothing selected
    tree(&fx).collapse_all();
    tree(&fx).unselect_all();
    REBUILD.set(true);
    let x = fx.d2.child(0).expect("a child");
    assert!(!app.explorer.reveal(&x));
    assert!(selected_row(&fx).is_none());
    // Blocked: no handler call
    let before = HANDLED.get();
    app.explorer.block_selection();
    app.explorer.select(&fx.f);
    app.explorer.unblock_selection();
    assert_eq!(HANDLED.get(), before);
    app.explorer.select(&fx.bm);
    assert_eq!(HANDLED.get(), before + 1);
    teardown(fx);
}

fn view() {
    let app = app_new();
    assert!(app.explorer.selected_row().is_none());
    // No tree or no handler: blocking does nothing
    app.explorer.block_selection();
    app.explorer.unblock_selection();
    assert!(!app.explorer.set_view(SidebarView::Files));
    assert!(app.explorer.set_view(SidebarView::Notes));
    assert_eq!(app.explorer.view.get(), SidebarView::Notes);
    assert!(!app.explorer.set_view(SidebarView::Notes));
}
