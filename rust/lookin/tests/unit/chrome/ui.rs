//! ui on an application of its own (a window with the explorer, the
//! preview notebook and the terminal box; no terminal, no editor): the pane
//! pair built (viewer and terminal, the viewer shrinking only beside, the
//! event), its orientation set again and toggled (the workspace's
//! orientation, the events), the idle that restores the shares, the focus
//! cycle (explorer, preview, back; a hidden explorer skipped), keys
//! (Ctrl+Shift+L toggles, an unknown key not taken, Ctrl+Q quits only a
//! running loop and confirms first), close_shown_tab() with nothing to
//! close, ui_confirm_quit() without unsaved changes saving the session.
//! Needs a display: skipped without.

use crate::support::app::{app_new, notebook, spin, text_view, viewer_box};
use crate::support::display::no_display;
use crate::support::gui::{focus, focus_in, window};
use crate::support::{gdk_key, gdk_mods};
use crate::support::{setenv, tmp_dir, Suite};
use gtk4::gdk::ffi as gdk;
use gtk4::prelude::*;
use gtk4::{glib, Entry, Label, Orientation, Paned, Widget, Window};
use lookin::chrome::ui::*;
use lookin::core::app_events::AppEvent;
use lookin::core::app_events::{app_events_free, app_events_subscribe};
use lookin::core::app_types::App;
use lookin::widgets::dialog::{self, window_overlay_new};
use lookin::workspace::session_store::session_default_path;
use lookin::workspace::workspace::workspace_remove;
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};

pub const SUITE: Suite = Suite {
    name: "ui",
    display: true,
    cases: &[("layout", layout), ("focus", focus_case), ("quit", quit), ("unsaved", unsaved)],
    init: Some(init),
    fini: Some(fini),
    ..Suite::BASE
};

thread_local! {
    static APP: Cell<Option<App>> = const { Cell::new(None) };
    static WIN: RefCell<Option<Window>> = const { RefCell::new(None) };
    static DIR: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
    static PANELS: RefCell<[Option<gtk4::Box>; 2]> = const { RefCell::new([None, None]) };
    static REBUILT: Cell<i32> = const { Cell::new(0) };
    static CHANGED: Cell<i32> = const { Cell::new(0) };
}

fn init() {
    setenv("LANGUAGE", "C");
    let dir = tmp_dir("test_ui-XXXXXX");
    setenv("XDG_CONFIG_HOME", dir.join("config").to_str().unwrap());
    setenv("XDG_DATA_HOME", dir.join("data").to_str().unwrap());
    DIR.set(Some(dir));
}

fn fini() {
    if let Some(dir) = DIR.take() {
        let _ = std::fs::remove_dir_all(dir);
    }
}

fn on_rebuilt(a: App) {
    assert!(std::ptr::eq(a, APP.get().expect("the application")));
    REBUILT.set(REBUILT.get() + 1);
}

fn on_changed(a: App) {
    assert!(std::ptr::eq(a, APP.get().expect("the application")));
    CHANGED.set(CHANGED.get() + 1);
}

fn setup() -> App {
    let dir = DIR.with_borrow(Clone::clone).unwrap();
    let dir = dir.as_os_str().as_encoded_bytes();
    let app = app_new();
    APP.set(Some(app));
    app.explorer.base_dir.set(Some(dir));
    app.workspaces.count.set(1);
    let ws = &app.workspaces.layouts[0];
    ws.files_vis.set(true);
    ws.preview_vis.set(true);
    ws.base_dir.set(Some(dir));
    let tree = Entry::new();
    app.explorer.tree_view.set(Some(tree.upcast_ref()));
    let left = gtk4::Box::new(Orientation::Vertical, 0);
    left.append(&tree);
    app.explorer.panel.set(Some(left.upcast_ref()));
    let viewer = viewer_box(app);
    notebook(app).append_page(&text_view(app), Some(&Label::new(Some("Preview"))));
    // Out of the window until layout_build() places them
    let terminal = gtk4::Box::new(Orientation::Vertical, 0);
    terminal.set_visible(false);
    app.frame.terminal.set(Some(terminal.upcast_ref()));
    PANELS.set([Some(viewer), Some(terminal)]);
    let paned = Paned::builder().start_child(&left).position(200).build();
    app.frame.main_paned.set(Some(&paned));
    let win = window(window_overlay_new(Some(paned.upcast_ref())));
    win.set_default_size(800, 500);
    app.frame.window.set(Some(&win));
    WIN.set(Some(win));
    app_events_subscribe(app, AppEvent::LayoutRebuilt, Some(on_rebuilt));
    app_events_subscribe(app, AppEvent::LayoutChanged, Some(on_changed));
    REBUILT.set(0);
    CHANGED.set(0);
    app
}

fn win() -> Window {
    WIN.with_borrow(Clone::clone).expect("the window")
}

fn teardown() {
    PANELS.take();
    WIN.take().expect("the window").destroy();
    app_events_free(APP.get().expect("the application"));
}

fn key(app: App, keyval: i32, state: u32) -> bool {
    on_window_key_press(app, gdk_key(keyval as u32), gdk_mods(state))
}

fn layout() {
    if no_display() {
        return;
    }
    let app = setup();
    layout_build(app, Orientation::Horizontal);
    let rp: Paned = app.frame.right_paned.get().unwrap();
    assert!(app.frame.main_paned.get().unwrap().end_child().as_ref() == Some(rp.upcast_ref()));
    assert!(rp.start_child() == app.preview.panel.get());
    assert!(rp.end_child() == app.frame.terminal.get());
    assert!(!rp.resizes_start_child());
    assert!(rp.resizes_end_child());
    assert!(rp.shrinks_start_child()); // beside: the viewer shrinks
    assert!(rp.shrinks_end_child());
    assert_eq!(app.frame.terminal.get().unwrap().size_request(), (120, 80));
    assert_eq!(REBUILT.get(), 1);
    // Built again: the same pair, stacked; the viewer no longer shrinks
    layout_build(app, Orientation::Vertical);
    assert!(app.frame.right_paned.get().as_ref() == Some(rp.upcast_ref()));
    assert_eq!(rp.orientation(), Orientation::Vertical);
    assert!(!rp.shrinks_start_child());
    assert_eq!(REBUILT.get(), 2);
    // Toggled: beside again, the workspace records it
    layout_toggle(app);
    assert_eq!(rp.orientation(), Orientation::Horizontal);
    assert_eq!(app.workspaces.layouts[0].right_orient.get(), gtk4::Orientation::Horizontal);
    assert!(rp.shrinks_start_child());
    assert_eq!(CHANGED.get(), 1);
    assert_eq!(REBUILT.get(), 3);
    // Ctrl+Shift+L toggles too; a plain key is not the window's
    assert!(key(app, gdk::GDK_KEY_L, gdk::GDK_CONTROL_MASK | gdk::GDK_SHIFT_MASK));
    assert_eq!(app.workspaces.layouts[0].right_orient.get(), gtk4::Orientation::Vertical);
    assert_eq!(CHANGED.get(), 2);
    assert!(!key(app, gdk::GDK_KEY_a, 0));
    assert!(!key(app, gdk::GDK_KEY_L, gdk::GDK_SHIFT_MASK));
    assert!(!key(app, gdk::GDK_KEY_l, gdk::GDK_CONTROL_MASK));
    assert_eq!(CHANGED.get(), 2);
    // The idle restoring the shares: once
    assert!(!layout_position_idle(app));
    assert_eq!(REBUILT.get(), 5);
    teardown();
}

fn focus_of() -> Option<Widget> {
    focus(&win())
}

fn focus_case() {
    if no_display() {
        return;
    }
    let app = setup();
    layout_build(app, Orientation::Horizontal);
    spin(100);
    app.explorer.tree_view.get().unwrap().grab_focus();
    focus_next_panel(app);
    spin(30);
    assert!(focus_of() == app.preview.text_view.widget());
    focus_next_panel(app); // two panels: back to the explorer
    spin(30);
    assert!(focus_in(&win(), app.explorer.tree_view.get().unwrap()));
    focus_prev_panel(app);
    spin(30);
    assert!(focus_of() == app.preview.text_view.widget());
    // Alt+Left / Alt+Right: the same cycle
    assert!(key(app, gdk::GDK_KEY_Left, gdk::GDK_ALT_MASK));
    spin(30);
    assert!(focus_in(&win(), app.explorer.tree_view.get().unwrap()));
    // The explorer hidden: only the preview
    app.explorer.panel.get().unwrap().set_visible(false);
    focus_adjacent_panel(1, app);
    spin(30);
    assert!(focus_of() == app.preview.text_view.widget());
    focus_adjacent_panel(-1, app);
    spin(30);
    assert!(focus_of() == app.preview.text_view.widget());
    // Nothing to close
    close_shown_tab(app);
    assert_eq!(notebook(app).n_pages(), 1);
    teardown();
}

fn quit() {
    if no_display() {
        return;
    }
    let app = setup();
    layout_build(app, Orientation::Horizontal);
    let session = String::from_utf8(session_default_path()).unwrap();
    let session = Path::new(&session);
    let _ = std::fs::remove_file(session);
    // No unsaved change: confirmed, the session saved
    assert!(ui_confirm_quit(app));
    assert!(session.exists());
    // Ctrl+Q: taken; a loop that does not run is left alone
    let main_loop = glib::MainLoop::new(None, false);
    app.frame.main_loop.set(Some(main_loop.clone()));
    let _ = std::fs::remove_file(session);
    assert!(key(app, gdk::GDK_KEY_q, gdk::GDK_CONTROL_MASK));
    assert!(session.exists()); // confirmed first
    assert!(!main_loop.is_running());
    // A running loop: left
    glib::idle_add_local_once(move || ui_quit(app));
    main_loop.run(); // returns once ui_quit() leaves it
    assert!(!main_loop.is_running());
    app.frame.main_loop.clear();
    ui_quit(app); // no loop: nothing
    teardown();
}

/// Run f with every question answered Cancel: its result and how many there were
fn cancelling<R>(app: App, f: impl FnOnce() -> R) -> (R, i32) {
    let window: Window = app.frame.window.get().and_downcast().expect("the window");
    let asked = std::rc::Rc::new(Cell::new(0));
    let count = asked.clone();
    let answer = glib::timeout_add_local(std::time::Duration::from_millis(5), move || {
        if dialog::is_open(&window) {
            count.set(count.get() + 1);
            dialog::dismiss_top(&window);
        }
        glib::ControlFlow::Continue
    });
    let r = f();
    answer.remove();
    (r, asked.get())
}

/// Unsaved changes are asked about in the workspace shown (its tabs are in
/// AppData.editors.tabs) as in the others (parked in their own list)
fn unsaved() {
    if no_display() {
        return;
    }
    let app = setup();
    layout_build(app, Orientation::Horizontal);
    app.workspaces.count.set(2);
    let buffer = gtk4::TextBuffer::new(None);
    let tab = crate::support::editor::tab_new(app, Some("/nowhere/a.txt"));
    tab.name.set(Some(b"a.txt"));
    tab.buffer.set(Some(&buffer));
    app.editors.tabs.borrow_mut().push(tab.clone());
    assert_eq!(app.workspace_tabs(0).len(), 1);
    assert!(app.workspace_tabs(1).is_empty());

    // Saved: no question
    buffer.set_modified(false);
    assert_eq!(cancelling(app, || ui_confirm_quit(app)), (true, 0));
    // Modified, in the workspace shown: Cancel keeps the application and the workspace
    buffer.set_modified(true);
    assert_eq!(cancelling(app, || ui_confirm_quit(app)), (false, 1));
    assert_eq!(cancelling(app, || workspace_remove(app, 0)).1, 1);
    assert_eq!(app.workspaces.count.get(), 2);
    // The same in a workspace not shown
    app.editors.tabs.borrow_mut().clear();
    app.workspaces.layouts[1].editors.borrow_mut().push(tab.clone());
    assert_eq!(app.workspace_tabs(1).len(), 1);
    assert_eq!(cancelling(app, || ui_confirm_quit(app)), (false, 1));
    assert_eq!(cancelling(app, || workspace_remove(app, 1)).1, 1);
    assert_eq!(app.workspaces.count.get(), 2);

    app.workspaces.layouts[1].editors.borrow_mut().clear();
    app.workspaces.count.set(1);
    teardown();
}
