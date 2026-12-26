//! disk_usage_list: the column view in its scrolled window (columns,
//! sorted by size, the largest first); a folder's rows (folders, files,
//! the other files summed up, the row to select), their cells (an
//! unreadable folder, a file's empty count, the shares); a row activated (a
//! folder with its node, a file, not the other files); the keys
//! (Backspace, Alt+Up, Left up; Right into a folder only); the context menu
//! (its items, reveal, copy, exclude); the progress of a scan (the folders
//! done so far and the root's files, nothing new kept as it is, the row
//! selected kept); the list cleared; calls on another widget.
//! Needs a display: skipped without one.

use crate::support::app::{notice, spin};
use crate::support::disk_tree::{name_of, TestTree, ROOT};
use crate::support::display::no_display;
use crate::support::gui::{
    all_of, ancestor, child, children, click, click_of, has_class, is, key, label_text, parent, press, render, to,
    tooltip, visible,
};
use crate::support::{cstr, setenv, wait_for, Suite};
use gtk4::gdk::ffi as gdk;
use gtk4::prelude::*;
use gtk4::Widget;
use lookin::core::app_types::App;
use lookin::core::disk_scan::{DiskFolder, DiskNode, DiskScanSnapshot};
use lookin::diskuse::disk_usage_list::*;
use lookin::editor::editor_defs::{EDITOR_MODE_NOTEPAD, EDITOR_MODE_VIM};
use std::cell::RefCell;
use std::ffi::{c_uint, CStr};
use std::time::Duration;

pub const SUITE: Suite = Suite {
    name: "disk_usage_list",
    display: true,
    cases: &[("rows", rows), ("menu", menu_case), ("progress", progress)],
    init: Some(init),
    ..Suite::BASE
};

thread_local! {
    static CALLS: RefCell<String> = const { RefCell::new(String::new()) };
}

fn init() {
    setenv("LANGUAGE", "C");
}

fn calls() -> String {
    CALLS.with(|c| c.borrow().clone())
}

fn clear_calls() {
    CALLS.with(|c| c.borrow_mut().clear());
}

fn push(s: &str) {
    CALLS.with(|c| c.borrow_mut().push_str(s));
}

fn model_of(view: &Widget) -> gtk4::SingleSelection {
    to::<gtk4::ColumnView>(view).model().and_downcast().unwrap()
}

fn n_items(view: &Widget) -> u32 {
    model_of(view).n_items()
}

fn in_list(w: &Widget) -> bool {
    ancestor::<gtk4::ListView>(w).is_some()
}

/// The labels of the rows shown, "|" between
fn labels_rec(w: &Widget, out: &mut String) {
    if is::<gtk4::Label>(w) && in_list(w) {
        out.push_str(&format!("{}|", label_text(w)));
    }
    if is::<gtk4::Popover>(w) {
        return;
    }
    for c in children(w) {
        labels_rec(&c, out);
    }
}

fn cells(view: &Widget) -> String {
    drop(render(view));
    let mut out = String::new();
    labels_rec(view, &mut out);
    out
}

/// The label of a cell holding t
fn cell_label(w: &Widget, t: &str) -> Widget {
    all_of::<gtk4::Label>(w).into_iter().find(|l| l.text() == t && in_list(l.upcast_ref())).expect("a cell").upcast()
}

fn selected_name(list: &Widget) -> Option<String> {
    disk_usage_list_selected_name(list).map(|s| s.into_string().unwrap())
}

/// The column view of a list (held by the list)
fn view_of(list: &Widget) -> Widget {
    disk_usage_list_view(list).expect("a list")
}

fn clear(list: &Widget) {
    disk_usage_list_clear(list);
}

fn position_of(view: &Widget, name: &str) -> c_uint {
    let m = model_of(view);
    let found = (0..m.n_items()).find(|&i| {
        m.set_selected(i);
        selected_name(&parent(view)).as_deref() == Some(name)
    });
    found.expect("a row")
}

/// /r: a (300 bytes, 4 files), b (100, unreadable), f.c (200), 2 more
/// files (50 bytes)
fn folder_new() -> DiskFolder {
    let t = TestTree::new("/r");
    let a = t.dir(ROOT, "a", 300);
    let b = t.dir(ROOT, "b", 100);
    t.file(ROOT, "f.c", 200);
    t.edit(a, |n| n.n_files = 4);
    t.edit(b, |n| n.unreadable = true);
    t.edit(ROOT, |n| (n.size, n.files_count, n.files_size) = (650, 3, 250));
    t.folder(ROOT)
}

/// The folder i of n, as a snapshot holds it
fn node(n: &DiskFolder, i: usize) -> DiskNode {
    n.at(n.read(|_, n| n.children[i])).values()
}

fn app_new() -> (App, gtk4::Window) {
    let app = crate::support::app::app_new();
    let win = gtk4::Window::new();
    app.window.set(Some(&win));
    win.set_default_size(700, 400);
    (app, win)
}

fn show_window(win: &gtk4::Window, list: &Widget) {
    win.set_child(Some(list));
    win.present();
    wait_for(Duration::from_secs(2), || list.is_mapped());
}

/// A handler logging its call: "[what path]"
fn log(what: &'static str) -> Option<Box<dyn Fn(Option<&CStr>)>> {
    Some(Box::new(move |s| push(&format!("[{what} {}]", s.map_or("(null)", |s| s.to_str().unwrap())))))
}

fn handlers(selected: bool, up_reveal: bool, exclude: bool) -> DiskUsageListFns {
    let mut h = DiskUsageListFns::default();
    h.activate = Some(Box::new(|folder, path| {
        push(&format!("[activate {} {}]", folder.map_or("-".to_string(), name_of), path.unwrap().to_str().unwrap()));
    }));
    if up_reveal {
        h.up = Some(Box::new(|| push("[up]")));
        h.reveal = log("reveal");
    }
    if exclude {
        h.exclude = log("exclude");
    }
    if selected {
        h.selected = log("selected");
    }
    h
}

fn show_folder(list: &Widget, folder: &DiskFolder, select: Option<&str>) {
    disk_usage_list_show_folder(list, folder, select.map(cstr).as_deref());
}

fn select(list: &Widget, name: Option<&str>) {
    let s = name.map(cstr);
    disk_usage_list_select(list, s.as_deref());
}

fn show_progress(list: &Widget, snap: &DiskScanSnapshot) {
    disk_usage_list_show_progress(list, c"/r", snap);
}

fn activate(view: &Widget, pos: c_uint) {
    view.emit_by_name::<()>("activate", &[&pos]);
}

fn rows() {
    if no_display() {
        return;
    }
    clear_calls();
    let (app, win) = app_new();
    let h = handlers(true, true, true);
    let list = &disk_usage_list_new(app, h);
    show_window(&win, list);
    assert!(is::<gtk4::ScrolledWindow>(list));
    let view = &view_of(list);
    assert!(is::<gtk4::ColumnView>(view));
    assert_eq!(view.widget_name(), "disk-usage-list");
    assert!(has_class(view, "data-table"));
    let cols = to::<gtk4::ColumnView>(view).columns();
    let titles: Vec<_> = (0..cols.n_items())
        .map(|i| cols.item(i).and_downcast::<gtk4::ColumnViewColumn>().unwrap().title().unwrap())
        .collect();
    assert_eq!(titles, ["Name", "Share", "Size", "Files", "Last Change"]);
    assert!(selected_name(list).is_none());
    let root = folder_new();
    show_folder(list, &root, None);
    assert_eq!(n_items(view), 4);
    assert_eq!(selected_name(list).as_deref(), Some("a"));
    assert_eq!(calls(), "[selected a]");
    clear_calls();
    let shown = cells(view);
    let date = glib::DateTime::from_unix_local(1700000000).unwrap().format("%Y-%m-%d").unwrap();
    let want = format!(
        "a|46.2%|300 bytes|4||f.c|30.8%|200 bytes||{date}|\
         b (unreadable)|15.4%|?|?||2 other files|7.7%|50 bytes|2||"
    );
    assert_eq!(shown, want);
    assert!(has_class(cell_label(view, "b (unreadable)"), "cell-muted"));
    assert!(has_class(cell_label(view, "2 other files"), "cell-muted"));
    assert!(!has_class(cell_label(view, "a"), "cell-muted"));
    assert_eq!(tooltip(cell_label(view, "f.c")).as_deref(), Some("/r/f.c"));

    // The row to select, and select()
    show_folder(list, &root, Some("b"));
    assert_eq!(selected_name(list).as_deref(), Some("b"));
    select(list, Some("f.c"));
    assert_eq!(selected_name(list).as_deref(), Some("f.c"));
    select(list, None);
    assert_eq!(selected_name(list).as_deref(), Some("f.c"));
    select(list, Some("gone"));
    assert_eq!(selected_name(list).as_deref(), Some("a"));
    clear_calls();

    // Activated: a folder with its node, a file, not the other files
    let pos_a = position_of(view, "a");
    let pos_f = position_of(view, "f.c");
    let pos_other = position_of(view, "2 other files");
    clear_calls();
    activate(view, pos_a);
    activate(view, pos_f);
    activate(view, pos_other);
    assert_eq!(calls(), "[activate a /r/a][activate - /r/f.c]");
    clear_calls();

    // Keys
    assert!(key(view, gdk::GDK_KEY_BackSpace, 0));
    assert!(key(view, gdk::GDK_KEY_Up, gdk::GDK_ALT_MASK));
    assert!(key(view, gdk::GDK_KEY_Left, 0));
    assert!(!key(view, gdk::GDK_KEY_BackSpace, gdk::GDK_CONTROL_MASK));
    assert!(!key(view, gdk::GDK_KEY_F7, 0));
    assert_eq!(calls(), "[up][up][up]");
    position_of(view, "f.c");
    clear_calls();
    assert!(key(view, gdk::GDK_KEY_Right, 0)); // a file: nothing
    position_of(view, "a");
    assert!(key(view, gdk::GDK_KEY_Right, 0));
    assert_eq!(calls(), "[selected a][activate a /r/a]");
    clear_calls();
    app.default_editor_mode.set(EDITOR_MODE_VIM);
    assert!(key(view, gdk::GDK_KEY_h, 0));
    assert!(key(view, gdk::GDK_KEY_l, 0));
    assert_eq!(calls(), "[up][activate a /r/a]");
    clear_calls();
    app.default_editor_mode.set(EDITOR_MODE_NOTEPAD);

    // Cleared
    clear(list);
    assert_eq!(n_items(view), 0);
    assert!(selected_name(list).is_none());
    assert_eq!(calls(), "[selected (null)]");

    // Calls on another widget
    let label = &gtk4::Label::new(Some("x")).upcast::<Widget>();
    show_folder(label, &root, None);
    show_progress(label, &DiskScanSnapshot::default());
    assert!(disk_usage_list_view(label).is_none());
    assert!(selected_name(label).is_none());
    win.destroy();
    clear_calls();
}

/// The context menu of the row named name: its items' texts
fn menu(view: &Widget, name: &str, items: &mut String) -> Option<gtk4::Popover> {
    render(view);
    let cell = parent(cell_label(view, name));
    press(&click_of(cell, gdk::GDK_BUTTON_SECONDARY), 1, 5.0, 5.0);
    let pop: gtk4::Popover = to(children(view).into_iter().rfind(|c| is::<gtk4::Popover>(c) && visible(c))?);
    for b in children(pop.child().unwrap()) {
        let Ok(b) = b.downcast::<gtk4::Button>() else {
            items.push_str("-|");
            continue;
        };
        for t in children(b.child().unwrap()) {
            items.push_str(&format!("{} ", label_text(t)));
        }
        items.push('|');
    }
    Some(pop)
}

/// The menus left (a popover never shown is never closed) unparented
fn menus_drop(view: &Widget) {
    spin(50);
    for c in children(view) {
        if is::<gtk4::Popover>(&c) {
            c.unparent();
        }
    }
}

/// Click item k of the menu, then let its action run
fn menu_click(pop: &Option<gtk4::Popover>, k: usize) {
    click(child(pop.as_ref().expect("a menu").child().unwrap(), k));
    spin(100);
}

fn menu_case() {
    if no_display() {
        return;
    }
    clear_calls();
    let (app, win) = app_new();
    let h = handlers(false, true, true);
    let list = &disk_usage_list_new(app, h);
    show_window(&win, list);
    let view = &view_of(list);
    let root = folder_new();
    show_folder(list, &root, None);
    let mut items = String::new();
    let pop = &menu(view, "f.c", &mut items);
    assert!(pop.is_some());
    assert_eq!(items, "Show in Explorer Enter |Copy Path |-|Exclude from the Calculation |");
    assert_eq!(selected_name(list).as_deref(), Some("f.c"));
    menu_click(pop, 0);
    assert_eq!(calls(), "[reveal /r/f.c]");
    clear_calls();
    items.clear();
    let pop = &menu(view, "a", &mut items);
    assert_eq!(items, "Open Folder Enter |Show in Explorer |Copy Path |-|Exclude from the Calculation |");
    menu_click(pop, 4);
    items.clear();
    let pop = &menu(view, "a", &mut items);
    menu_click(pop, 0);
    assert_eq!(calls(), "[exclude /r/a][activate a /r/a]");
    clear_calls();
    items.clear();
    let pop = &menu(view, "a", &mut items);
    menu_click(pop, 2);
    assert_eq!(notice(app).as_deref(), Some("Copied “/r/a”"));
    // The other files: no menu
    items.clear();
    assert!(menu(view, "2 other files", &mut items).is_none());
    assert_eq!(calls(), "");
    menus_drop(view);
    win.destroy();

    // No exclude handler: no such item; a folder without its node (while
    // the scan runs): no Open Folder
    let (app, win) = app_new();
    let h2 = handlers(false, true, false);
    let list = &disk_usage_list_new(app, h2);
    show_window(&win, list);
    let view = &view_of(list);
    let snap = DiskScanSnapshot { top: vec![node(&root, 0)], size: 650, ..Default::default() };
    show_progress(list, &snap);
    items.clear();
    let pop = &menu(view, "a", &mut items);
    assert_eq!(items, "Show in Explorer |Copy Path |");
    pop.as_ref().unwrap().popdown();
    menus_drop(view);
    win.destroy();
    spin(50);
    clear_calls();
}

fn progress() {
    if no_display() {
        return;
    }
    clear_calls();
    let (app, win) = app_new();
    let h = handlers(true, false, false);
    let list = &disk_usage_list_new(app, h);
    show_window(&win, list);
    let view = &view_of(list);
    let root = folder_new();
    let mut snap = DiskScanSnapshot { size: 1000, ..Default::default() };
    // Nothing yet: no row
    show_progress(list, &snap);
    assert_eq!(n_items(view), 0);
    snap.top.push(node(&root, 1));
    show_progress(list, &snap);
    assert_eq!(n_items(view), 1);
    assert_eq!(calls(), "[selected b]");
    clear_calls();
    // A folder more, the root's files: the row selected kept
    snap.top.push(node(&root, 0));
    snap.top_total = 2;
    snap.root_files_count = 3;
    snap.root_files_size = 250;
    show_progress(list, &snap);
    assert_eq!(n_items(view), 3);
    assert_eq!(selected_name(list).as_deref(), Some("b"));
    assert!(cells(view).starts_with("a|30.0%|300 bytes|4||3 files|25.0%|250 bytes|3||b (unreadable)|"));
    // While it runs a folder has no node
    clear_calls();
    activate(view, 0);
    assert_eq!(calls(), "[activate - /r/a]");
    clear_calls();
    // Cleared: shown again; then nothing new (the same folders, the files
    // still there): kept as it is
    clear(list);
    clear_calls();
    show_progress(list, &snap);
    assert_eq!(n_items(view), 3);
    select(list, Some("a"));
    snap.root_files_size = 1;
    show_progress(list, &snap);
    assert_eq!(selected_name(list).as_deref(), Some("a"));
    assert!(cells(view).contains("|3 files|25.0%|250 bytes|")); // nothing new: as it was
                                                                // Without the root's files: cleared, all shown again
    snap.top_total = 0;
    snap.root_files_count = 0;
    snap.root_files_size = 0;
    show_progress(list, &snap);
    assert_eq!(n_items(view), 2);
    clear(list);
    assert_eq!(n_items(view), 0);
    show_progress(list, &snap);
    assert_eq!(n_items(view), 2);
    snap.top_total = 2;
    snap.root_files_count = 3;
    snap.root_files_size = 250;
    // A folder shown afterwards: the progress starts again
    show_folder(list, &root, None);
    show_progress(list, &snap);
    assert_eq!(n_items(view), 3);
    assert!(cells(view).contains("|3 files|"));
    win.destroy();
    clear_calls();
}
