//! The program's panels for the suites of the workspace modules: the preview
//! notebook and its text view, the editor's box, the terminal panel (its
//! "shell" a fake that waits), two workspaces, in a window. The calls of the
//! real workspace module are counted through the chrome event each emits.

use crate::support::app::{app_new, keep, label_page, new_tree, spin, viewer_box};
use crate::support::gui::window;
use crate::support::{setenv, tmp_dir};
use gtk4::prelude::*;
use lookin::core::app_events::AppEvent;
use lookin::core::app_events::{app_events_free, app_events_subscribe};
use lookin::core::app_types::App;
use lookin::core::view_modes::EditorMode;
use lookin::editor::editor::editor_free_tabs;
use lookin::editor::editor_notebooks::new_notebook as editor_notebook;
use lookin::terminal::terminal::{terminal_free, terminal_init, terminal_workspace_init, terminal_workspace_shown};
use lookin::widgets::dialog::window_overlay_new;
use std::cell::{Cell, RefCell};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::OnceLock;

static DIR: OnceLock<PathBuf> = OnceLock::new();

thread_local! {
    static APP: Cell<Option<App>> = const { Cell::new(None) };
    static WIN: RefCell<Option<gtk4::Window>> = const { RefCell::new(None) };
    /// workspace_show_panels(), workspace_switch(), and the chrome events
    /// of others
    pub static SHOWS: Cell<i32> = const { Cell::new(0) };
    pub static SWITCHES: Cell<i32> = const { Cell::new(0) };
    pub static CHROME: Cell<i32> = const { Cell::new(0) };
    /// 0, or the call seen: 1 show, 2 switch
    static PERIOD: Cell<i32> = const { Cell::new(0) };
}

/// The suite's folder (configuration, the fake shell), removed by fini()
pub fn init() {
    setenv("LANGUAGE", "C");
    let dir = tmp_dir("test-panels-XXXXXX");
    setenv("XDG_CONFIG_HOME", dir.to_str().unwrap());
    let shell = dir.join("shell");
    std::fs::write(&shell, "#!/bin/sh\nexec sleep 600\n").unwrap();
    std::fs::set_permissions(&shell, std::fs::Permissions::from_mode(0o755)).unwrap();
    setenv("SHELL", shell.to_str().unwrap());
    DIR.set(dir).unwrap();
}

pub fn fini() {
    std::fs::remove_dir_all(dir()).unwrap();
}

pub fn dir() -> &'static PathBuf {
    DIR.get().unwrap()
}

pub fn app() -> App {
    APP.get().expect("the application")
}

pub fn win() -> gtk4::Window {
    WIN.with_borrow(Clone::clone).expect("the window")
}

/// What setup() makes
pub struct Panels {
    pub workspaces: i32,
    pub current: i32,
    /// the editor's own panel, with its notebook
    pub dedicated: bool,
    /// the explorer the real workspace lists into (outside the window)
    pub tree: bool,
    /// the Layouts button of the top bar, shown or not
    pub button: Option<bool>,
}

impl Panels {
    pub const BASE: Panels = Panels { workspaces: 2, current: 0, dedicated: true, tree: false, button: None };
}

// The real workspace: workspace_switch() and workspace_show_panels() seen by
// the chrome event each emits while workspaces.switching is set, one per call (until
// an event comes with workspaces.switching unset; a terminal spawned for the panel
// emits one before, the rows selected after). A switch clears
// games.just_unlocked before its event, showing the panels does not: it
// is kept set here.

fn on_any_event(a: App) {
    assert!(std::ptr::eq(a, app()));
    if !a.workspaces.switching.get() {
        PERIOD.set(0);
    }
}

fn on_chrome(app: App) {
    on_any_event(app);
    if !app.workspaces.switching.get() {
        CHROME.set(CHROME.get() + 1);
        return;
    }
    let kind = if app.games.just_unlocked.get() { 1 } else { 2 };
    app.games.just_unlocked.set(true);
    if kind <= PERIOD.get() {
        return; // (a show seen first was the switch's)
    }
    if PERIOD.get() == 1 {
        SHOWS.set(SHOWS.get() - 1);
    }
    let count = if kind == 1 { &SHOWS } else { &SWITCHES };
    count.set(count.get() + 1);
    PERIOD.set(kind);
}

/// The application and its window; app() and win() give them
pub fn setup(p: &Panels) -> App {
    let app = app_new();
    APP.set(Some(app));
    app.explorer.base_dir.set(Some(dir().to_str().unwrap().as_bytes()));
    app.workspaces.count.set(p.workspaces);
    app.workspaces.current.set(p.current);
    app.editors.default_mode.set(EditorMode::Notepad);
    let bx = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    let viewer = viewer_box(app);
    viewer.set_hexpand(true);
    label_page(&crate::support::app::notebook(app), "preview", "Preview");
    let text = gtk4::TextView::new();
    app.preview.text_view.set(Some(&text));
    app.preview.buffer.set(Some(&keep(text.buffer())));
    viewer.append(&text);
    bx.append(&viewer);
    let editor = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    editor.set_hexpand(true);
    app.editors.panel.set(Some(editor.upcast_ref()));
    bx.append(&editor);
    let scroll = gtk4::ScrolledWindow::new();
    app.frame.terminal.set(Some(scroll.upcast_ref()));
    bx.append(&scroll);
    let top = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    if let Some(shown) = p.button {
        let button = gtk4::Button::with_label("Layouts");
        button.set_visible(shown);
        app.workspaces.button.set(Some(button.upcast_ref()));
        top.append(&button);
    }
    top.append(&bx);
    let win = window(window_overlay_new(Some(top.upcast_ref())));
    win.set_default_size(900, 500);
    app.frame.window.set(Some(&win));
    WIN.set(Some(win));
    if p.tree {
        let view = keep(new_tree(app).widget());
        app.explorer.tree_view.set(Some(&view));
    }
    terminal_init(app, Some(&scroll));
    for ws in &app.workspaces.layouts[..p.workspaces as usize] {
        ws.files_vis.set(true);
        ws.preview_vis.set(true);
        ws.right_frac.set(0.7);
        ws.editor_frac.set(0.5);
        ws.editor_dedicated.set(p.dedicated);
        terminal_workspace_init(app, ws);
    }
    terminal_workspace_shown(app, &app.workspaces.layouts[p.current as usize]);
    if p.dedicated {
        app.editors.dedicated.set(true);
        let nb = editor_notebook(app);
        app.editors.notebook.set(Some(&nb));
        editor.append(&nb);
    }
    for e in AppEvent::ALL {
        app_events_subscribe(app, e, Some(if e == AppEvent::ChromeChanged { on_chrome } else { on_any_event }));
    }
    for count in [&SHOWS, &SWITCHES, &CHROME, &PERIOD] {
        count.set(0);
    }
    app.games.just_unlocked.set(true);
    app
}

/// The application of setup() closed. It is kept: idle callbacks may still
/// point to it
pub fn teardown() {
    let app = app();
    // A listing the real workspace started ends with the window
    if let Some(listing) = app.explorer.cancellable.get() {
        listing.cancel();
    }
    let tabs = app.editors.tabs.borrow().clone();
    editor_free_tabs(app, tabs, true);
    app.editors.tabs.borrow_mut().clear();
    for ws in &app.workspaces.layouts[..2] {
        ws.editors.borrow_mut().clear();
    }
    WIN.take().expect("the window").destroy();
    app.frame.terminal.clear();
    spin(30);
    terminal_free(app);
    app_events_free(app);
}
