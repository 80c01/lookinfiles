//! help: the cheat sheet lists the keys of the global mode under their
//! sections, filters them by every word of the filter field (section, key
//! or description), says when none matches; toggle_help_panel() shows it
//! with every key again, keeps the explorer width, gives the focus back to
//! the explorer or the viewer; its keys: ? and Escape close, the search key
//! of the mode goes to the filter field, Escape or Enter there back to the
//! panel. Needs a display: skipped without one.

use crate::support::app::{app_new, spin};
use crate::support::display::no_display;
use crate::support::gui::{child, children, click, controller, emit, find, first, focus as focus_of, focus_in, has_class, key_to,
                          label_text, to, visible, window};
use crate::support::{setenv, Suite};
use gtk4::gdk::ffi as gdk;
use gtk4::prelude::*;
use gtk4::{Label, Orientation, SearchEntry, Widget, Window};
use lookin::chrome::help::{create_help_panel, toggle_help_panel};
use lookin::core::app_events::{app_events_free, app_events_subscribe, APP_EVENT_LAYOUT_CHANGED, APP_EVENT_LAYOUT_REBUILT};
use lookin::core::app_types::App;
use lookin::editor::editor_defs::{EDITOR_MODE_NOTEPAD, EDITOR_MODE_ORGMODE, EDITOR_MODE_VIM};
use std::cell::Cell;
use std::ffi::c_int;

pub const SUITE: Suite = Suite {
    name: "help",
    display: true,
    cases: &[("sheet", sheet_case), ("toggle", toggle), ("vim_keys", vim_keys)],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

struct World {
    app: App,
    win: Window,
}

thread_local! {
    static LAYOUT_EVENTS: Cell<u32> = const { Cell::new(0) };
    static REBUILT_EVENTS: Cell<u32> = const { Cell::new(0) };
}

fn on_layout(_app: App) {
    LAYOUT_EVENTS.set(LAYOUT_EVENTS.get() + 1);
}

fn on_rebuilt(_app: App) {
    REBUILT_EVENTS.set(REBUILT_EVENTS.get() + 1);
}

fn settle() {
    spin(100);
}

fn world_new(mode: c_int) -> World {
    let app = app_new();
    LAYOUT_EVENTS.set(0);
    REBUILT_EVENTS.set(0);
    app_events_subscribe(app, APP_EVENT_LAYOUT_CHANGED, Some(on_layout));
    app_events_subscribe(app, APP_EVENT_LAYOUT_REBUILT, Some(on_rebuilt));
    app.num_workspaces.set(1);
    app.workspaces[0].main_frac.set(0.3);
    app.default_editor_mode.set(mode);
    let rows = gtk4::SingleSelection::new(Some(gtk4::StringList::new(&["a", "b"])));
    let tree = gtk4::ListView::new(Some(rows), Some(gtk4::SignalListItemFactory::new()));
    tree.set_focusable(true);
    app.tree_view.set(Some(tree.upcast_ref()));
    let left = gtk4::Box::new(Orientation::Vertical, 0);
    left.set_size_request(100, -1);
    left.append(&tree);
    app.left_vbox.set(Some(left.upcast_ref()));
    let text = gtk4::TextView::new();
    app.text_view.set(Some(text.upcast_ref()));
    let viewer = gtk4::Box::new(Orientation::Vertical, 0);
    viewer.append(&text);
    app.viewer_box.set(Some(viewer.upcast_ref()));
    let paned = gtk4::Paned::builder().start_child(&left).end_child(&viewer).hexpand(true).build();
    app.main_paned.set(Some(paned.upcast_ref()));
    let hbox = gtk4::Box::new(Orientation::Horizontal, 0);
    app.workspace_hbox.set(Some(hbox.upcast_ref()));
    // A field first: where GTK would put the focus left by the panel
    hbox.append(&gtk4::Entry::new());
    hbox.append(&paned);
    hbox.append(&create_help_panel(app));
    let win = window(&hbox);
    win.set_default_size(1000, 700);
    app.window.set(Some(&win));
    paned.set_position(400);
    settle();
    World { app, win }
}

fn world_free(w: &World) {
    w.win.destroy();
    settle();
    app_events_free(w.app);
}

fn help(app: App) -> Widget {
    app.help_window.get().expect("the panel")
}

fn field(app: App) -> SearchEntry {
    find(help(app)).expect("the filter field")
}

/// The grid's labels, one per line (sections marked with #)
fn sheet(app: App) -> String {
    let grid = find::<gtk4::Grid>(help(app)).unwrap();
    let mark = |l: &Widget| if has_class(l, "help-section") { "# " } else { "" };
    children(grid).iter().map(|l| format!("{}{}\n", mark(l), label_text(l))).collect()
}

fn count_lines(text: &str, prefix: &str) -> usize {
    text.lines().filter(|l| l.starts_with(prefix)).count()
}

fn filter(app: App, text: &str) {
    field(app).set_text(text);
    emit(&field(app), "search-changed");
}

fn press(app: App, key: c_int, mods: u32) -> bool {
    let handled = key_to(&controller(help(app)), key, mods);
    settle();
    handled
}

fn focus(w: &World) -> Option<Widget> {
    focus_of(&w.win)
}

fn sheet_case() {
    if no_display() {
        return;
    }
    let w = &world_new(EDITOR_MODE_VIM);
    let app = w.app;
    // SAFETY (the calls of the case): the world's AppData and widgets
    // The header's title, after its icon
    let title: Label = to(child(first(help(app)), 1));
    assert_eq!(title.label(), "<b>Keyboard Shortcuts</b> (Vim mode)");
    let all = sheet(app);
    assert!(all.starts_with("# Explorer panel\nDown / Up\nMove down / up\nj / k\nMove down / up\n"));
    assert!(!all.contains("\nC-n / C-p\n"));
    assert!(all.contains("\nEnter / Double-click\n"));
    assert!(all.ends_with("Ctrl+Q\nQuit\n"));
    let sections = count_lines(&all, "# ");
    assert!(sections >= 8);
    // Every word, in any field, case and accents ignored
    filter(app, "  EXPLORER  page ");
    let some = sheet(app);
    assert_eq!(some, "# Explorer panel\nPage Down / Page Up\nPage down / up\nCtrl+F / Ctrl+B\nPage down / up\n");
    filter(app, "zzzz qqq");
    let none = sheet(app);
    assert_eq!(none, "No shortcut holds every word of the filter\n");
    // Emacs: its keys, the title says so once shown again
    app.default_editor_mode.set(EDITOR_MODE_ORGMODE);
    toggle_help_panel(app);
    settle();
    assert!(visible(help(app)));
    assert_eq!(title.label(), "<b>Keyboard Shortcuts</b> (Emacs mode)");
    assert_eq!(field(app).text(), "");
    let all = sheet(app);
    assert!(all.contains("\nC-n / C-p\n"));
    assert!(!all.contains("\nj / k\n"));
    world_free(w);
}

fn toggle() {
    if no_display() {
        return;
    }
    let w = &world_new(EDITOR_MODE_NOTEPAD);
    let app = w.app;
    // SAFETY (the calls of the case): the world's AppData and widgets
    assert!(!visible(help(app)));
    toggle_help_panel(app);
    settle();
    assert!(visible(help(app)));
    assert_eq!(LAYOUT_EVENTS.get(), 1);
    assert_eq!(REBUILT_EVENTS.get(), 1);
    assert!((app.workspaces[0].main_frac.get() - 0.4).abs() <= 0.01);
    assert!(focus(w) == Some(help(app)));
    // Ctrl+F: the filter field; Enter there: back to the panel
    assert!(press(app, gdk::GDK_KEY_f, gdk::GDK_CONTROL_MASK));
    assert!(focus_in(&w.win, field(app)));
    assert!(!press(app, gdk::GDK_KEY_question, 0)); // typed into the field
    assert!(press(app, gdk::GDK_KEY_Return, 0));
    assert!(focus(w) == Some(help(app)));
    // / is not the search key of Notepad
    assert!(!press(app, gdk::GDK_KEY_slash, 0));
    assert!(!press(app, gdk::GDK_KEY_a, 0));
    // ?: closed, the focus to the explorer
    assert!(press(app, gdk::GDK_KEY_question, 0));
    assert!(!visible(help(app)));
    assert!(focus_in(&w.win, app.tree_view.get().unwrap()));
    // Explorer hidden: the focus to the viewer, on Escape
    app.left_vbox.get().unwrap().set_visible(false);
    toggle_help_panel(app);
    settle();
    assert!(press(app, gdk::GDK_KEY_Escape, 0));
    assert!(!visible(help(app)));
    assert!(focus(w) == app.text_view.get());
    // The close button
    toggle_help_panel(app);
    settle();
    click(find::<gtk4::Button>(help(app)).unwrap());
    settle();
    assert!(!visible(help(app)));
    world_free(w);
}

fn vim_keys() {
    if no_display() {
        return;
    }
    let w = &world_new(EDITOR_MODE_VIM);
    let app = w.app;
    toggle_help_panel(app);
    settle();
    assert!(press(app, gdk::GDK_KEY_slash, 0));
    assert!(focus_in(&w.win, field(app)));
    assert!(press(app, gdk::GDK_KEY_Escape, 0));
    assert!(visible(help(app)));
    // Keypad Enter in the field: back to the panel too
    assert!(press(app, gdk::GDK_KEY_slash, 0));
    assert!(press(app, gdk::GDK_KEY_KP_Enter, 0));
    assert!(focus(w) == Some(help(app)));
    assert!(press(app, gdk::GDK_KEY_Escape, 0));
    assert!(!visible(help(app)));
    world_free(w);
}
