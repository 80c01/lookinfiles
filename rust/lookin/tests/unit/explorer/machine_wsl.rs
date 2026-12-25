//! Unit tests of machine_wsl (rust/lookin/src/explorer/machine_wsl.rs) off
//! Windows, where no distribution is listed: no WSL row appended, the WSL
//! row's expanded state remembered and restored below expanded local
//! machines only, the selection queries, Enter on the WSL row expanding or
//! collapsing it, the keys doing nothing on a distribution never listed.
//! Needs a display: skipped without one.

use crate::support::raw::app_notice_get;
use gtk4::prelude::ObjectType as _;
use lookin::core::app_types::App;
use crate::support::display::{no_display, window};
use crate::support::{iterate, setenv, Suite};
use gtk4::ffi as g;
use lookin::core::app_events::{app_events_free, app_events_subscribe, APP_EVENT_CHROME_CHANGED, APP_EVENT_FILES_CHANGED};
use lookin::explorer::explorer_row::RowObj;
use lookin::explorer::explorer_tree::ExplorerTreeObj;
use lookin::explorer::machine_wsl::*;
use std::cell::RefCell;
use std::ffi::CStr;
use std::ptr::null_mut;

pub const SUITE: Suite = Suite {
    name: "machine_wsl",
    display: true,
    cases: &[("no_listing", no_listing), ("expanded", expanded), ("selection", selection)],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

// RowObj types (explorer/local_machine.rs, explorer/machine_wsl.rs) and
// SIDEBAR_VIEW_REMOTE (core/app_types.rs)
use lookin::explorer::local_machine::LOCAL_MACHINE_ROW;
use lookin::explorer::machine_wsl::MACHINE_WSL_ROW;
const WSL_DISTRO_ROW: &CStr = c"wsl_distro";
use lookin::core::app_types::SIDEBAR_VIEW_REMOTE;

thread_local! {
    static CALLS: RefCell<String> = const { RefCell::new(String::new()) };
}

fn on_event(_app: App) {
    CALLS.with_borrow_mut(|c| c.push_str("[event]"));
}

fn calls() -> String {
    CALLS.with_borrow(String::clone)
}

struct Fixture {
    app: App,
    tree: ExplorerTreeObj,
    win: *mut g::GtkWidget,
    local: RowObj,
    other: RowObj,
    wsl: RowObj,
    wsl2: RowObj,
    distro: RowObj,
    wsl3: RowObj, // below a remote machine: not the module's
}

fn append(parent: &RowObj, ty: &'static CStr, name: &str, path: &str, container: bool) -> RowObj {
    let ty = ty.to_str().unwrap();
    if container {
        parent.append_container(ty, name, name, path).expect("a container")
    } else {
        parent.append(ty, name, name, path).expect("a container")
    }
}

fn set_expanded(tree: &ExplorerTreeObj, row: &RowObj, on: bool) {
    tree.set_expanded(row, on);
}

fn is_expanded(tree: &ExplorerTreeObj, row: &RowObj) -> bool {
    tree.is_expanded(row)
}

fn select(tree: &ExplorerTreeObj, row: &RowObj) {
    tree.select(row);
}

fn fixture_new() -> Fixture {
    CALLS.with_borrow_mut(String::clear);
    // SAFETY: a zeroed AppData is what g_new0() gave; GTK is started
    unsafe {
        let app: App = crate::support::app::app_new();
        app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, Some(on_event));
        app_events_subscribe(app, APP_EVENT_FILES_CHANGED, Some(on_event));
        let tree = crate::support::app::new_tree(app);
        let scroll = g::gtk_scrolled_window_new();
        g::gtk_scrolled_window_set_child(scroll.cast(), tree.widget().as_ptr());
        let win = window(scroll);
        (*app).sidebar_view.set(SIDEBAR_VIEW_REMOTE);
        let root = tree.root();
        let local = append(&root, LOCAL_MACHINE_ROW, "host", "", true);
        let wsl = append(&local, MACHINE_WSL_ROW, "WSL", "", true);
        let distro = append(&wsl, WSL_DISTRO_ROW, "Ubuntu", "Ubuntu", false);
        // A local machine collapsed: its WSL row is not expanded
        let other = append(&root, LOCAL_MACHINE_ROW, "host2", "", true);
        let wsl2 = append(&other, MACHINE_WSL_ROW, "WSL", "", true);
        append(&wsl2, WSL_DISTRO_ROW, "Debian", "Debian", false);
        let remote = append(&root, c"remote", "r", "rem_1", true);
        let wsl3 = append(&remote, MACHINE_WSL_ROW, "WSL", "", true);
        append(&wsl3, WSL_DISTRO_ROW, "Alpine", "Alpine", false);
        set_expanded(&tree, &local, true);
        set_expanded(&tree, &remote, true);
        Fixture { app, tree, win, local, other, wsl, wsl2, distro, wsl3 }
    }
}

fn fixture_free(f: Fixture) {
    // SAFETY: the fixture's window, tree and app
    unsafe {
        g::gtk_window_destroy(f.win.cast());
        glib::gobject_ffi::g_object_unref((*f.app).tree.ptr().cast());
        app_events_free(f.app);
    }
    while iterate(false) {}
}

fn no_listing() {
    if no_display() {
        return;
    }
    let f = fixture_new();
    // Never listed off Windows: no row, no event
    let row = append(&f.tree.root(), LOCAL_MACHINE_ROW, "h", "", true);
    let obj = Some(row.clone());
    machine_wsl_append(obj.as_ref(), f.app);
    machine_wsl_append(None, f.app);
    machine_wsl_forget();
    machine_wsl_append(obj.as_ref(), f.app);
    assert_eq!(row.n_children(), 0);
    assert!(machine_wsl_find(b"Ubuntu").is_none());
    assert!(machine_wsl_find(b"").is_none());
    assert_eq!(calls(), "");
    let _ = f.other;
    fixture_free(f);
}

fn toggled(row: &RowObj, expanded: bool) -> bool {
    machine_wsl_row_toggled(row, expanded)
}

fn restore(app: App, root: &RowObj) {
    machine_wsl_restore_expanded(app, root);
}

fn expanded() {
    if no_display() {
        return;
    }
    let f = fixture_new();
    let root = f.tree.root();
    machine_wsl_set_expanded(true);
    restore(f.app, &root);
    assert!(is_expanded(&f.tree, &f.wsl));
    assert!(!is_expanded(&f.tree, &f.wsl2));
    assert!(!is_expanded(&f.tree, &f.wsl3)); // a remote machine's
    // Collapsed: remembered, not expanded again
    assert!(toggled(&f.wsl, false));
    set_expanded(&f.tree, &f.wsl, false);
    restore(f.app, &root);
    assert!(!is_expanded(&f.tree, &f.wsl));
    assert!(toggled(&f.wsl, true));
    restore(f.app, &root);
    assert!(is_expanded(&f.tree, &f.wsl));
    // Other rows are not the module's
    assert!(!toggled(&f.distro, false));
    assert!(!toggled(&f.local, false));
    machine_wsl_set_expanded(false);
    set_expanded(&f.tree, &f.wsl, false);
    restore(f.app, &root);
    assert!(!is_expanded(&f.tree, &f.wsl));
    machine_wsl_set_expanded(true);
    fixture_free(f);
}

fn selection() {
    if no_display() {
        return;
    }
    let f = fixture_new();
    set_expanded(&f.tree, &f.wsl, true);
    select(&f.tree, &f.wsl);
    // SAFETY: NULL or the fixture's app throughout
    unsafe {
        assert!(machine_wsl_owns_selected(f.app));
        assert!(machine_wsl_selected(f.app).is_none());
        // Enter on the WSL row: collapsed, then expanded
        machine_wsl_activate_selected(f.app);
        assert!(!is_expanded(&f.tree, &f.wsl));
        machine_wsl_activate_selected(f.app);
        assert!(is_expanded(&f.tree, &f.wsl));
        // A distribution never listed: nothing
        select(&f.tree, &f.distro);
        assert!(machine_wsl_owns_selected(f.app));
        assert!(machine_wsl_selected(f.app).is_none());
        machine_wsl_activate_selected(f.app);
        machine_wsl_terminal_selected(f.app);
        machine_wsl_stop_selected(f.app);
        assert_eq!(calls(), "");
        assert!(app_notice_get(f.app, null_mut(), null_mut()).is_null());
        select(&f.tree, &f.local);
        assert!(!machine_wsl_owns_selected(f.app));
    }
    fixture_free(f);
}
