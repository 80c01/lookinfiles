//! command_palette: not shown without an application, a window, or over
//! another dialog; the commands listed (without a tab only those that need
//! none; with one, all, their keys in Notepad mode only for the tab's
//! commands), the query (the order, the characters matched highlighted),
//! the keys of the entry (move, clamp, Ctrl+N / P / J / K, Escape; Ctrl+Q
//! not swallowed), a command run (Enter, Run, a row: Quit, Stop Task's
//! notice, Themes opening the Appearance page), the last run first next
//! time, a command of a closed tab not run. The dialogs and the commands
//! are the real ones (the editor tab is a fake one). Needs a display:
//! skipped without one.

use crate::support::app::{app_new, notice, spin};
use crate::support::display::no_display;
use crate::support::editor::tab_new;
use crate::support::gui::{all_of, capture_key, children, find, first, is, label_text, last, to, visible};
use crate::support::{poll, setenv, tmp_dir, Suite};
use gtk4::gdk::ffi as gdk;
use gtk4::prelude::*;
use gtk4::{glib, Label, ListView, SearchEntry, SingleSelection, StringObject, Window};
use lookin::chrome::command_palette::command_palette_show;
use lookin::chrome::preferences::preferences_show;
use lookin::core::app_events::{app_events_subscribe, APP_EVENT_QUIT};
use lookin::core::app_types::{App, EditorMode, Tab};
use lookin::core::settings_store::Settings;
use lookin::editor::editor_defs::{EDITOR_MODE_NOTEPAD, EDITOR_MODE_VIM};
use lookin::widgets::dialog::{window_overlay_new, AppDialog, APP_RESPONSE_CANCEL, APP_RESPONSE_CLOSE};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::time::Duration;

pub const SUITE: Suite = Suite {
    name: "command_palette",
    display: true,
    cases: &[("not_shown", not_shown), ("listed", listed_case), ("query", query_case), ("keys", keys), ("run", run)],
    init: Some(init),
    fini: Some(fini),
    ..Suite::BASE
};

thread_local! {
    static WORLD: RefCell<Option<World>> = const { RefCell::new(None) };
    static QUITS: Cell<i32> = const { Cell::new(0) };
    static PREFS_SECTION: RefCell<Option<String>> = const { RefCell::new(None) };
    static ROOT: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

/// The application of the suite, made once
#[derive(Clone)]
struct World {
    app: App,
    win: Window,
    tab: Tab,
}

fn init() {
    setenv("LANGUAGE", "C");
    let root = tmp_dir("palette-XXXXXX");
    setenv("HOME", root.to_str().unwrap());
    setenv("XDG_CONFIG_HOME", root.to_str().unwrap());
    setenv("XDG_DATA_HOME", root.to_str().unwrap());
    ROOT.set(Some(root));
}

fn fini() {
    if let Some(root) = ROOT.take() {
        let _ = std::fs::remove_dir_all(root);
    }
}

fn world() -> World {
    WORLD.with_borrow(Clone::clone).expect("the application")
}

fn on_quit(_a: App) {
    QUITS.set(QUITS.get() + 1);
}

/// The dialogs shown on the window
fn dialogs() -> Vec<AppDialog> {
    all_of::<AppDialog>(world().win).into_iter().filter(|d| visible(d)).collect()
}

/// The palette shown on the window
fn palette() -> Option<AppDialog> {
    dialogs().into_iter().rfind(|d| find::<SearchEntry>(d).is_some())
}

/// A Preferences dialog: its section noted, cancelled
fn drive() {
    for d in dialogs() {
        if let Some(stack) = find::<gtk4::Stack>(&d) {
            PREFS_SECTION.set(stack.visible_child_name().map(Into::into));
            return d.response(APP_RESPONSE_CANCEL);
        }
    }
}

fn entry() -> SearchEntry {
    find(palette().expect("the palette")).unwrap()
}

fn list() -> ListView {
    find(palette().expect("the palette")).unwrap()
}

fn selection() -> SingleSelection {
    list().model().and_downcast().unwrap()
}

fn n_listed() -> u32 {
    selection().n_items()
}

fn selected() -> u32 {
    selection().selected()
}

fn listed(pos: u32) -> String {
    selection().item(pos).and_downcast::<StringObject>().unwrap().string().into()
}

/// q typed, once the entry reports it (after its search delay; replacing
/// the text reports the empty text at once on the way)
fn query(q: &'static str) {
    let entry = entry();
    assert_ne!(entry.text(), q);
    let reported = std::rc::Rc::new(Cell::new(false));
    let seen = reported.clone();
    let id = entry.connect_search_changed(move |e| seen.set(e.text() == q));
    entry.set_text(q);
    assert!(poll(|| reported.get()));
    entry.disconnect(id);
}

fn key(keyval: i32, state: u32) -> bool {
    capture_key(entry(), keyval, state)
}

/// The markup and the keys of the row drawn for the command listed first
/// (the list view's rows are recycled: found by their text)
fn first_row() -> (String, String) {
    let want = listed(0);
    for row in children(list()).into_iter().filter(|r| visible(r)) {
        let Some(bx) = row.first_child() else { continue };
        let label = first(&bx);
        if is::<Label>(&label) && label_text(&label) == want {
            return (to::<Label>(label).label().into(), label_text(last(&bx)));
        }
    }
    panic!("no row for {want}");
}

fn setup() {
    if WORLD.with_borrow(Option::is_some) {
        return;
    }
    let app = app_new();
    app.num_workspaces.set(1);
    app.settings.set(Settings::default());
    let tab = tab_new(None, None);
    let view = gtk4::TextView::new();
    tab.view.set(Some(view.upcast_ref()));
    tab.name.set(Some(b"tab.txt"));
    let bx = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    bx.append(&view);
    let win = Window::builder().default_width(820).default_height(610).build();
    win.set_child(Some(&window_overlay_new(Some(bx.upcast_ref()))));
    win.present();
    app.window.set(Some(&win));
    app_events_subscribe(app, APP_EVENT_QUIT, Some(on_quit));
    WORLD.set(Some(World { app, win, tab }));
    glib::timeout_add_local(Duration::from_millis(10), || {
        drive();
        glib::ControlFlow::Continue
    });
}

fn set_tab(present: bool, mode: EditorMode) {
    let World { app, tab, .. } = world();
    app.set_last_focused(present.then_some(&tab));
    *app.editors.borrow_mut() = if present { vec![tab.clone()] } else { Vec::new() };
    tab.mode.set(mode);
}

fn close_palette() {
    if let Some(p) = palette() {
        p.response(APP_RESPONSE_CANCEL);
    }
    spin(20);
    assert!(palette().is_none());
}

fn show() {
    command_palette_show(world().app);
}

fn not_shown() {
    if no_display() {
        return;
    }
    setup();
    command_palette_show(app_new());
    assert!(palette().is_none());
    let other = AppDialog::new(Some("Other"), Some(&world().win));
    other.add_button("_Close", APP_RESPONSE_CLOSE);
    other.present();
    show();
    assert!(palette().is_none());
    other.destroy();
}

fn listed_case() {
    if no_display() {
        return;
    }
    setup();
    // No tab: the commands that need none, in the table's order
    set_tab(false, EDITOR_MODE_NOTEPAD);
    show();
    assert!(palette().is_some());
    assert_eq!(entry().placeholder_text().as_deref(), Some("Type part of a command"));
    assert_eq!(n_listed(), 12);
    assert_eq!(listed(0), "Stop Debugging");
    assert_eq!(listed(11), "Quit");
    assert_eq!(selected(), 0);
    let (markup, keys) = first_row();
    assert_eq!(markup, "Stop Debugging");
    assert_eq!(keys, "Shift+F5");
    close_palette();
    // A tab in Notepad mode: all of them, with their keys
    set_tab(true, EDITOR_MODE_NOTEPAD);
    show();
    assert_eq!(n_listed(), 55);
    assert_eq!(listed(0), "Format Document");
    let (_markup, keys) = first_row();
    assert_eq!(keys, "Shift+Alt+F");
    close_palette();
    // In Vim mode the tab's commands have keys of their own
    set_tab(true, EDITOR_MODE_VIM);
    show();
    let (_markup, keys) = first_row();
    assert_eq!(keys, "");
    query("quit");
    let (_markup, keys) = first_row();
    assert_eq!(keys, "Ctrl+Q");
    close_palette();
}

fn query_case() {
    if no_display() {
        return;
    }
    setup();
    set_tab(true, EDITOR_MODE_NOTEPAD);
    show();
    query("fold all");
    assert!(n_listed() >= 2);
    assert_eq!(listed(0), "Fold All");
    assert_eq!(listed(1), "Unfold All");
    assert_eq!(selected(), 0);
    let (markup, _keys) = first_row();
    assert!(markup.contains("<b>F</b></span>"));
    assert!(markup.contains("<span foreground=\"#"));
    query("zzzz");
    assert_eq!(n_listed(), 0);
    // Nothing to move or run
    assert!(key(gdk::GDK_KEY_Down, 0));
    assert!(key(gdk::GDK_KEY_Return, 0));
    assert!(palette().is_some());
    query("");
    assert_eq!(n_listed(), 55);
    close_palette();
}

fn keys() {
    if no_display() {
        return;
    }
    setup();
    set_tab(true, EDITOR_MODE_NOTEPAD);
    show();
    assert!(key(gdk::GDK_KEY_Down, 0));
    assert_eq!(selected(), 1);
    assert!(key(gdk::GDK_KEY_n, gdk::GDK_CONTROL_MASK));
    assert!(key(gdk::GDK_KEY_J, gdk::GDK_CONTROL_MASK));
    assert_eq!(selected(), 3);
    assert!(key(gdk::GDK_KEY_p, gdk::GDK_CONTROL_MASK));
    assert!(key(gdk::GDK_KEY_k, gdk::GDK_CONTROL_MASK));
    assert_eq!(selected(), 1);
    assert!(key(gdk::GDK_KEY_Page_Down, 0));
    assert_eq!(selected(), 11);
    assert!(key(gdk::GDK_KEY_Page_Up, 0));
    assert!(key(gdk::GDK_KEY_Up, 0));
    assert_eq!(selected(), 0);
    for _ in 0..7 {
        key(gdk::GDK_KEY_KP_Page_Down, 0);
    }
    assert_eq!(selected(), 54);
    // Letters go to the entry; Ctrl+Q is left to the window
    assert!(!key(gdk::GDK_KEY_a, 0));
    assert!(!key(gdk::GDK_KEY_q, gdk::GDK_CONTROL_MASK));
    assert!(key(gdk::GDK_KEY_Escape, 0));
    spin(20);
    assert!(palette().is_none());
}

fn respond_run() {
    palette().expect("the palette").response(1);
}

fn run() {
    if no_display() {
        return;
    }
    setup();
    set_tab(false, EDITOR_MODE_NOTEPAD);
    // Enter runs the selection
    show();
    query("quit");
    QUITS.set(0);
    assert!(key(gdk::GDK_KEY_Return, 0));
    assert_eq!(QUITS.get(), 1);
    assert!(palette().is_none());
    // Run: Stop Task, none running
    show();
    query("stop task");
    respond_run();
    assert!(palette().is_none());
    assert_eq!(notice(world().app).as_deref(), Some("No task is running"));
    // The last run first, then the one before, then the table
    show();
    assert_eq!(listed(0), "Stop Task");
    assert_eq!(listed(1), "Quit");
    assert_eq!(listed(2), "Stop Debugging");
    close_palette();
    // A row activated: Themes, the Appearance page (another section shown last)
    preferences_show(world().app, Some("clock"));
    assert_eq!(PREFS_SECTION.with_borrow(Clone::clone).as_deref(), Some("clock"));
    show();
    query("themes");
    list().emit_by_name::<()>("activate", &[&0u32]);
    assert_eq!(PREFS_SECTION.with_borrow(Clone::clone).as_deref(), Some("appearance"));
    assert!(palette().is_none());
    // A command of a tab closed meanwhile: not run, not remembered
    set_tab(true, EDITOR_MODE_NOTEPAD);
    show();
    query("toggle word wrap");
    assert_eq!(listed(0), "Toggle Word Wrap");
    set_tab(false, EDITOR_MODE_NOTEPAD);
    respond_run();
    assert!(palette().is_none());
    set_tab(true, EDITOR_MODE_NOTEPAD);
    show();
    assert_eq!(listed(0), "Themes and Fonts…");
    close_palette();
    set_tab(false, EDITOR_MODE_NOTEPAD);
}
