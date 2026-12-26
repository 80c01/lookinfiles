//! launcher_tab, on the real editor: the Applications tab opens in the
//! notebook given, lists the applications (the web browser greyed out with
//! why when missing), filters them by label, description or id (case
//! ignored), moves the selection with the keys of the search field
//! (clamped), opens the selected application in its place (Enter, a click)
//! and closes on Escape or a middle click; workspaces hidden, shown and
//! removed; close_shown. Needs a display: skipped without one.

use crate::support::app::{app_new, label_page, notebook, spin, viewer_box};
use crate::support::display::no_display;
use crate::support::gui::{
    controller, controllers, emit, find, has_class, key_to, label_text, last, release, visible, window,
};
use crate::support::{setenv, tmp_dir, Suite};
use gtk4::gdk::ffi as gdk;
use gtk4::prelude::*;
use gtk4::{GestureClick, ListView, Orientation, SearchEntry, SingleSelection, StringObject, Widget, Window};
use lookin::chrome::launcher_tab::*;
use lookin::core::app_types::{App, VirtualLayout};
use lookin::core::view_modes::EditorMode;
use lookin::editor::editor_notebooks::new_notebook;
use lookin::preview::browser::browser_available;
use lookin::widgets::dialog::window_overlay_new;
use std::cell::RefCell;
use std::path::PathBuf;

pub const SUITE: Suite = Suite {
    name: "launcher_tab",
    display: true,
    cases: &[("list", list), ("open", open), ("workspaces", workspaces)],
    init: Some(init),
    fini: Some(fini),
    ..Suite::BASE
};

thread_local! {
    static DIR: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

fn init() {
    let dir = tmp_dir("test-launcher-tab-XXXXXX");
    setenv("XDG_DATA_HOME", dir.join("data").to_str().unwrap());
    setenv("XDG_CONFIG_HOME", dir.join("config").to_str().unwrap());
    setenv("LANGUAGE", "C");
    DIR.set(Some(dir));
}

fn fini() {
    if let Some(dir) = DIR.take() {
        let _ = std::fs::remove_dir_all(dir);
    }
}

struct World {
    app: App,
    win: Window,
}

fn settle() {
    spin(100);
}

fn world_new() -> World {
    let app = app_new();
    app.workspaces.count.set(2);
    app.workspaces.current.set(0);
    app.editors.default_mode.set(EditorMode::Notepad);
    app.settings_update(|s| s.update_preview = true);
    let text = gtk4::TextView::new();
    app.preview.text_view.set(Some(&text));
    app.preview.buffer.set(Some(&text.buffer()));
    let viewer = viewer_box(app);
    let nb = notebook(app);
    label_page(&nb, "preview", "Preview");
    label_page(&nb, "other", "Other");
    viewer.append(&text);
    let editors = gtk4::Box::new(Orientation::Vertical, 0);
    app.editors.panel.set(Some(editors.upcast_ref()));
    let bx = gtk4::Box::new(Orientation::Horizontal, 0);
    bx.append(&viewer);
    bx.append(&editors);
    let win = window(window_overlay_new(Some(bx.upcast_ref())));
    win.set_default_size(900, 700);
    app.frame.window.set(Some(&win));
    settle();
    World { app, win }
}

fn world_free(w: &World) {
    for ws in &w.app.workspaces.layouts[..2] {
        ws.launcher_pages.clear();
    }
    w.win.destroy();
    settle();
}

fn launcher_at(app: App, i: u32) -> Option<Widget> {
    notebook(app).nth_page(Some(i)).filter(|p| has_class(p, "launcher"))
}

fn sel_of(page: &Widget) -> SingleSelection {
    find::<ListView>(page).and_then(|l| l.model()).and_downcast().unwrap()
}

fn search_entry(page: &Widget) -> SearchEntry {
    find(page).unwrap()
}

fn type_in(page: &Widget, text: &str) {
    let e = search_entry(page);
    e.set_text(text);
    emit(&e, "search-changed");
    settle();
}

fn press(page: &Widget, key: i32, mods: u32) -> bool {
    let handled = key_to(&controller(search_entry(page)), key, mods);
    settle();
    handled
}

/// The title of the row at pos of the filtered list (the app's id)
fn id_at(page: &Widget, pos: u32) -> String {
    sel_of(page).item(pos).and_downcast::<StringObject>().unwrap().string().into()
}

fn list() {
    if no_display() {
        return;
    }
    let w = &world_new();
    let app = w.app;
    launcher_tab_open_in(app, &notebook(app));
    settle();
    let nb = notebook(app);
    assert_eq!(nb.n_pages(), 3);
    assert_eq!(nb.current_page(), Some(2));
    let page = launcher_at(app, 2).unwrap();
    assert!(nb.tab_is_reorderable(&page));
    let sel = sel_of(&page);
    assert_eq!(sel.n_items(), 8);
    assert_eq!(id_at(&page, 0), "web");
    assert_eq!(sel.selected(), 0);
    // The keys: clamped at both ends; with Ctrl: not the tab's
    assert!(press(&page, gdk::GDK_KEY_Up, 0));
    assert_eq!(sel.selected(), 0);
    assert!(press(&page, gdk::GDK_KEY_Page_Down, 0));
    assert_eq!(sel.selected(), 5);
    assert!(press(&page, gdk::GDK_KEY_KP_Page_Down, 0));
    assert_eq!(sel.selected(), 7);
    assert!(press(&page, gdk::GDK_KEY_KP_Up, 0));
    assert_eq!(sel.selected(), 6);
    assert!(!press(&page, gdk::GDK_KEY_Down, gdk::GDK_CONTROL_MASK));
    assert!(!press(&page, gdk::GDK_KEY_a, 0));
    assert_eq!(sel.selected(), 6);
    // The filter: label, description, id; case and blanks ignored
    type_in(&page, "  EMACS ");
    assert_eq!(sel.n_items(), 1);
    assert_eq!(id_at(&page, 0), "emacs");
    type_in(&page, "empty");
    assert_eq!(sel.n_items(), 5);
    assert_eq!(sel.selected(), 0);
    type_in(&page, "ipynb");
    assert_eq!(sel.n_items(), 0);
    let empty = last(&page);
    assert!(visible(&empty));
    assert_eq!(label_text(&empty), "No application matches");
    assert!(press(&page, gdk::GDK_KEY_Down, 0));
    type_in(&page, "jupyter");
    assert!(!visible(&empty));
    assert_eq!(id_at(&page, 0), "jupyter");
    // Escape closes it
    assert!(press(&page, gdk::GDK_KEY_Escape, 0));
    assert_eq!(nb.n_pages(), 2);
    world_free(w);
}

fn open() {
    if no_display() {
        return;
    }
    let w = &world_new();
    let app = w.app;
    let nb = notebook(app);
    nb.set_current_page(Some(0));
    launcher_tab_open_in(app, &nb);
    settle();
    nb.reorder_child(&launcher_at(app, 2).unwrap(), Some(1));
    // Enter on Vim: an editor tab in Vim mode takes the tab's place
    let page = launcher_at(app, 1).unwrap();
    type_in(&page, "vim");
    emit(&search_entry(&page), "activate");
    settle();
    assert_eq!(nb.n_pages(), 3);
    assert!(launcher_at(app, 1).is_none());
    assert_eq!(app.editors.tabs.borrow().len(), 1);
    let tab = app.editors.tabs.borrow()[0].clone();
    assert_eq!(tab.mode.get(), EditorMode::Vim);
    assert_eq!(nb.page_num(&tab.container.get().unwrap()), Some(1));
    assert_eq!(nb.current_page(), Some(1));
    // A click on Notepad, and on the web browser (left as it is without
    // a browser)
    launcher_tab_open_in(app, &nb);
    settle();
    let page = launcher_at(app, 3).unwrap();
    let list: ListView = find(&page).unwrap();
    list.emit_by_name::<()>("activate", &[&0u32]);
    settle();
    assert!(launcher_at(app, 3) == Some(page) || browser_available());
    if !browser_available() {
        list.emit_by_name::<()>("activate", &[&7u32]);
        settle();
        assert_eq!(app.editors.tabs.borrow().len(), 2);
        assert!(launcher_at(app, 3).is_none());
        assert_eq!(nb.current_page(), Some(3));
    }
    // An editor notebook: the tab goes there
    let enb = new_notebook(app);
    app.editors.panel.get().and_downcast::<gtk4::Box>().unwrap().append(&enb);
    settle();
    launcher_tab_open_in(app, &enb);
    settle();
    assert_eq!(enb.n_pages(), 1);
    assert!(has_class(enb.nth_page(Some(0)).unwrap(), "launcher"));
    world_free(w);
}

fn ws(app: App, i: usize) -> &'static VirtualLayout {
    &app.workspaces.layouts[i]
}

/// A middle click released on a tab label
fn middle_click(label: Widget) {
    for gesture in controllers::<GestureClick>(label) {
        release(&gesture, 1, 2.0, 2.0);
    }
}

fn no_pages(app: App) -> bool {
    ws(app, 0).launcher_pages.is_empty()
}

fn close_shown(app: App) -> bool {
    app.frame.launcher_tab_close_shown()
}

fn workspaces() {
    if no_display() {
        return;
    }
    let w = &world_new();
    let app = w.app;
    let nb = notebook(app);
    launcher_tab_open_in(app, &nb);
    launcher_tab_open_in(app, &nb);
    settle();
    assert_eq!(nb.n_pages(), 4);
    // close_shown: the current one only, when the focus is in it or not
    app.preview.text_view.get().unwrap().grab_focus();
    nb.set_current_page(Some(0));
    settle();
    assert!(!close_shown(app));
    nb.set_current_page(Some(3));
    settle();
    assert!(close_shown(app));
    assert_eq!(nb.n_pages(), 3);
    launcher_tab_open_in(app, &nb);
    settle();
    // Hidden: both go aside; shown: back at their places
    launcher_tab_workspace_hidden(&app.frame.notebook, ws(app, 0));
    settle();
    assert_eq!(nb.n_pages(), 2);
    assert_eq!(ws(app, 0).launcher_pages.len(), 2);
    launcher_tab_workspace_shown(&app.frame.notebook, ws(app, 0));
    settle();
    assert_eq!(nb.n_pages(), 4);
    assert!(launcher_at(app, 2).is_some());
    assert!(launcher_at(app, 3).is_some());
    assert!(no_pages(app));
    // Removed: another workspace's tabs only; the current workspace's tabs go
    launcher_tab_workspace_removed(app, ws(app, 1));
    assert_eq!(nb.n_pages(), 4);
    launcher_tab_workspace_hidden(&app.frame.notebook, ws(app, 0));
    launcher_tab_workspace_removed(app, ws(app, 0));
    assert!(no_pages(app));
    launcher_tab_workspace_shown(&app.frame.notebook, ws(app, 0));
    settle();
    assert_eq!(nb.n_pages(), 2);
    // A middle click on the label closes it
    launcher_tab_open_in(app, &nb);
    settle();
    middle_click(nb.tab_label(&launcher_at(app, 2).unwrap()).unwrap());
    settle();
    assert_eq!(nb.n_pages(), 2);
    world_free(w);
}
