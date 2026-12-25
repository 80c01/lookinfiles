//! welcome_tab: the Welcome tab goes right after the Git tab (or the first
//! page), shows the viewer box, holds the focus; its texts (title,
//! sections, the keys of the global mode) follow the mode when the page is
//! mapped again; the Close button, a middle click on the tab and
//! close_shown close it; workspaces hidden, shown and removed. Needs a
//! display: skipped without one.

use crate::support::app::{app_new, notebook, spin, viewer_box};
use crate::support::display::no_display;
use crate::support::gui::{all_of, click, controllers, first, focus_in, last, release};
use crate::support::{setenv, Suite};
use gtk4::prelude::*;
use gtk4::{GestureClick, Label, Orientation, Widget, Window};
use lookin::chrome::welcome_tab::*;
use lookin::core::app_events::{
    app_events_free, app_events_subscribe, APP_EVENT_CHROME_CHANGED, APP_EVENT_LAYOUT_REBUILT,
};
use lookin::core::app_types::App;
use lookin::editor::editor_defs::{EDITOR_MODE_NOTEPAD, EDITOR_MODE_ORGMODE, EDITOR_MODE_VIM};
use std::cell::Cell;

pub const SUITE: Suite = Suite {
    name: "welcome_tab",
    display: true,
    cases: &[("show", show), ("close", close), ("workspaces", workspaces)],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

thread_local! {
    static CHROME_EVENTS: Cell<u32> = const { Cell::new(0) };
    static LAYOUT_EVENTS: Cell<u32> = const { Cell::new(0) };
}

fn on_chrome(_app: App) {
    CHROME_EVENTS.set(CHROME_EVENTS.get() + 1);
}

fn on_layout(_app: App) {
    LAYOUT_EVENTS.set(LAYOUT_EVENTS.get() + 1);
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
    CHROME_EVENTS.set(0);
    LAYOUT_EVENTS.set(0);
    app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, Some(on_chrome));
    app_events_subscribe(app, APP_EVENT_LAYOUT_REBUILT, Some(on_layout));
    app.num_workspaces.set(2);
    let viewer = viewer_box(app);
    let nb = notebook(app);
    for name in ["preview", "other"] {
        nb.append_page(&Label::new(Some(name)), None::<&Widget>);
    }
    viewer.set_visible(false);
    let bx = gtk4::Box::new(Orientation::Horizontal, 0);
    bx.append(&gtk4::Entry::new());
    bx.append(&viewer);
    // Wide enough for the page's wrapped texts
    let win = Window::builder().default_width(1100).default_height(900).child(&bx).build();
    win.present();
    app.window.set(Some(&win));
    settle();
    World { app, win }
}

fn world_free(w: &World) {
    for ws in &w.app.workspaces[..2] {
        ws.welcome_page.clear();
    }
    w.win.destroy();
    settle();
    app_events_free(w.app);
}

fn page_of(app: App) -> Widget {
    app.welcome_page.get().expect("the Welcome page")
}

/// Whether a label of the page holds text
fn has_text(app: App, text: &str) -> bool {
    all_of::<Label>(page_of(app)).iter().any(|l| l.text().contains(text))
}

/// A middle click released on a tab label
fn middle_click(label: Widget) {
    for gesture in controllers::<GestureClick>(label) {
        release(&gesture, 1, 2.0, 2.0);
    }
}

fn show() {
    if no_display() {
        return;
    }
    let w = &world_new();
    let app = w.app;
    let nb = notebook(app);
    app.default_editor_mode.set(EDITOR_MODE_VIM);
    welcome_tab_show(app);
    settle();
    assert!(app.welcome_page.is_set());
    assert!(app.viewer_box.get().unwrap().is_visible());
    assert_eq!(LAYOUT_EVENTS.get(), 1);
    assert_eq!(CHROME_EVENTS.get(), 2);
    // No Git tab: after the first page
    assert_eq!(nb.page_num(&page_of(app)), Some(1));
    assert_eq!(nb.current_page(), Some(1));
    assert!(focus_in(&w.win, page_of(app)));
    assert!(has_text(app, "Welcome to LookinFiles"));
    assert!(has_text(app, "Essential shortcuts (Vim)"));
    assert!(has_text(app, "j / k"));
    assert!(has_text(app, "Vim's keys: hjkl"));
    // Shown again: the same page
    let page = page_of(app);
    nb.set_current_page(Some(0));
    welcome_tab_show(app);
    settle();
    assert!(page_of(app) == page);
    assert_eq!(nb.n_pages(), 3);
    assert_eq!(nb.current_page(), Some(1));
    // Org-mode: the Emacs keys, once mapped again
    app.default_editor_mode.set(EDITOR_MODE_ORGMODE);
    nb.set_current_page(Some(0));
    settle();
    nb.set_current_page(Some(1));
    settle();
    assert!(has_text(app, "Essential shortcuts (Emacs)"));
    assert!(has_text(app, "C-x C-f"));
    assert!(!has_text(app, "j / k"));
    app.default_editor_mode.set(EDITOR_MODE_NOTEPAD);
    nb.set_current_page(Some(0));
    settle();
    nb.set_current_page(Some(1));
    settle();
    assert!(has_text(app, "Essential shortcuts (Notepad)"));
    assert!(has_text(app, "Ctrl+P"));
    // close_shown: not when another page is current
    nb.set_current_page(Some(2));
    settle();
    assert!(welcome_tab_close_shown(app) == 0);
    nb.set_current_page(Some(1));
    settle();
    // Nor when the page is current but not mapped (viewer hidden)
    app.viewer_box.get().unwrap().set_visible(false);
    settle();
    assert!(welcome_tab_close_shown(app) == 0);
    app.viewer_box.get().unwrap().set_visible(true);
    settle();
    assert!(welcome_tab_close_shown(app) != 0);
    assert!(!app.welcome_page.is_set());
    assert_eq!(nb.n_pages(), 2);
    assert!(welcome_tab_close_shown(app) == 0);
    world_free(w);
}

fn close() {
    if no_display() {
        return;
    }
    let w = &world_new();
    let app = w.app;
    let nb = notebook(app);
    welcome_tab_show(app);
    settle();
    // The Close button of the header
    click(last(first(page_of(app))));
    settle();
    assert!(!app.welcome_page.is_set());
    assert_eq!(nb.n_pages(), 2);
    // A middle click on the tab label
    welcome_tab_show(app);
    settle();
    middle_click(nb.tab_label(&page_of(app)).unwrap());
    settle();
    assert!(!app.welcome_page.is_set());
    world_free(w);
}

fn workspaces() {
    if no_display() {
        return;
    }
    let w = &world_new();
    let app = w.app;
    let nb = notebook(app);
    welcome_tab_show(app);
    settle();
    let page = page_of(app);
    let ws0 = &app.workspaces[0];
    let ws1 = &app.workspaces[1];
    welcome_tab_workspace_hidden(app, ws0);
    assert!(!app.welcome_page.is_set());
    assert!(ws0.welcome_page.get().as_ref() == Some(&page));
    assert_eq!(nb.n_pages(), 2);
    welcome_tab_workspace_shown(app, ws1);
    assert!(!app.welcome_page.is_set());
    welcome_tab_workspace_shown(app, ws0);
    assert!(page_of(app) == page);
    assert!(!ws0.welcome_page.is_set());
    assert_eq!(nb.page_num(&page), Some(1));
    // Another workspace removed: the tab stays; the current one: it goes
    app.current_ws.set(0);
    welcome_tab_workspace_removed(app, ws1);
    assert!(page_of(app) == page);
    welcome_tab_workspace_removed(app, ws0);
    assert!(!app.welcome_page.is_set());
    assert_eq!(nb.n_pages(), 2);
    world_free(w);
}
