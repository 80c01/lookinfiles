//! topbar: the hidden state label and the breadcrumbs of
//! update_path_label() (home, root, a deep folder collapsed, rebuilt only
//! when the folder changes), a breadcrumb clicked (the files view back from
//! bookmarks), the panel pills (shown / hidden, at least one panel kept,
//! their pill-active class), the global mode pill and its menu, the folder
//! history arrows and their menu, the split and swap buttons, the timer and
//! clock setters, topbar_free(). The explorer and the clock are the real
//! ones. Needs a display: skipped without one.

use crate::support::app::{app_new, spin, text_view, viewer_box, with_tree};
use crate::support::display::no_display;
use crate::support::gui::{
    all, all_of, child, children, click, click_of, first, focus, focus_in, has_class, label_text, last, nth, press,
    sensitive, tooltip, visible,
};
use crate::support::{poll, setenv, text, tmp_dir, Suite};
use gtk4::prelude::*;
use gtk4::{Button, Label, Orientation, Popover, Widget, Window};
use lookin::chrome::topbar::*;
use lookin::core::app_events::AppEvent;
use lookin::core::app_events::*;
use lookin::core::app_types::App;
use lookin::core::countdown::TimerExpiry;
use lookin::core::nav_keys::NavPrefix;
use lookin::core::view_modes::EditorMode;
use lookin::core::view_modes::SidebarView;
use lookin::core::view_modes::SortMode;
use lookin::explorer::file_list::on_tree_row_toggled;
use lookin::explorer::file_list_nav::reload_directory;
use lookin::explorer::tree_nav::tree_nav_tree;
use lookin::gtk_glue::rust_data;
use lookin::search::search::search_init;
use lookin::widgets::dialog::window_overlay_new;
use std::cell::RefCell;
use std::path::PathBuf;

pub const SUITE: Suite = Suite {
    name: "topbar",
    display: true,
    cases: &[
        ("label", label),
        ("breadcrumbs", breadcrumbs),
        ("pills", pills),
        ("mode", mode),
        ("history", history),
        ("free", free),
    ],
    init: Some(init),
    fini: Some(fini),
    ..Suite::BASE
};

thread_local! {
    static ROOT: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
    static HOME: RefCell<String> = const { RefCell::new(String::new()) };
    static WORLD: RefCell<Option<World>> = const { RefCell::new(None) };
    static EVENTS: RefCell<String> = const { RefCell::new(String::new()) };
}

/// The application of the suite, made once
#[derive(Clone)]
struct World {
    app: App,
    win: Window,
    bar: Widget,
    split: Widget,
}

fn init() {
    setenv("LANGUAGE", "C");
    let root = tmp_dir("topbar-XXXXXX");
    let home = root.join("home");
    setenv("HOME", home.to_str().unwrap());
    let data = root.join(".data");
    setenv("XDG_DATA_HOME", data.to_str().unwrap());
    setenv("XDG_CONFIG_HOME", data.to_str().unwrap());
    let _ = std::fs::create_dir_all(home.join("a").join("b"));
    let _ = std::fs::create_dir_all(root.join("o1/o2/o3/o4/o5/o6"));
    HOME.set(home.to_str().unwrap().to_owned());
    ROOT.set(Some(root));
}

fn fini() {
    if let Some(root) = ROOT.take() {
        let _ = std::fs::remove_dir_all(root);
    }
}

fn home() -> String {
    HOME.with_borrow(Clone::clone)
}

fn root() -> PathBuf {
    ROOT.with_borrow(Clone::clone).unwrap()
}

fn world() -> World {
    WORLD.with_borrow(Clone::clone).expect("the application")
}

fn app() -> App {
    world().app
}

fn bar() -> Widget {
    world().bar
}

fn events() -> String {
    EVENTS.with_borrow(Clone::clone)
}

fn clear_events() {
    EVENTS.with_borrow_mut(String::clear);
}

fn by_tip(w: Widget, tip: &str) -> Widget {
    all(w).into_iter().find(|w| tooltip(w).as_deref() == Some(tip)).expect(tip)
}

/// The text of the labels of w, joined by spaces
fn texts(w: impl AsRef<Widget>) -> String {
    all_of::<Label>(w).iter().map(|l| l.text().to_string()).collect::<Vec<_>>().join(" ")
}

fn on_status(_a: App) {
    EVENTS.with_borrow_mut(|e| e.push_str("[status]"));
}

fn on_layout(_a: App) {
    EVENTS.with_borrow_mut(|e| e.push_str("[layout]"));
}

fn on_rebuilt(_a: App) {
    EVENTS.with_borrow_mut(|e| e.push_str("[rebuilt]"));
}

fn path_label() -> Widget {
    first(bar())
}

fn crumbs() -> Widget {
    child(bar(), 2)
}

/// The Rust data (a folder) under key of a widget
fn data_str(w: &Widget, key: &str) -> Option<String> {
    rust_data::<_, Vec<u8>>(w, key).map(|d| String::from_utf8_lossy(&d).into_owned())
}

/// dir listed, the top bar updated for it once its scan is done (main.c
/// subscribes update_path_label() to AppEvent::ChromeChanged)
fn go(dir: &str) {
    reload_directory(app(), dir.as_bytes());
    poll(|| data_str(&crumbs(), TOPBAR_BUILT_DIR).as_deref() == Some(dir));
}

fn setup() {
    if WORLD.with_borrow(Option::is_some) {
        return;
    }
    clear_events();
    let app = app_new();
    app.workspaces.count.set(1);
    search_init(app);
    with_tree(app);
    tree_nav_tree(app).expect("a tree").connect_row_toggled(move |_, row, open| on_tree_row_toggled(app, row, open));
    let viewer = viewer_box(app);
    viewer.append(&text_view(app));
    let left = gtk4::Box::new(Orientation::Vertical, 0);
    app.explorer.panel.set(Some(left.upcast_ref()));
    let scroll = gtk4::ScrolledWindow::new();
    scroll.set_size_request(200, 200);
    scroll.set_child(app.explorer.tree_view.get().as_ref());
    left.append(&scroll);
    let terminal = Label::new(Some("terminal"));
    terminal.set_visible(false);
    app.frame.terminal.set(Some(terminal.upcast_ref()));
    let panels = gtk4::Box::new(Orientation::Horizontal, 0);
    panels.append(&left);
    panels.append(&viewer);
    panels.append(&terminal);
    let (ws, layouts, prefs) = (Label::new(Some("ws")), Button::with_label("layouts"), Button::with_label("prefs"));
    let bar: Widget = topbar_new(app, ws.upcast_ref(), layouts.upcast_ref(), prefs.upcast_ref()).upcast();
    let split = topbar_split_button_new(app);
    let outer = gtk4::Box::new(Orientation::Vertical, 0);
    outer.append(&bar);
    outer.append(&split);
    outer.append(&panels);
    let win = Window::builder().default_width(1200).default_height(400).build();
    win.set_child(Some(&window_overlay_new(Some(outer.upcast_ref()))));
    win.present();
    app.frame.window.set(Some(&win));
    app_events_subscribe(app, AppEvent::StatusChanged, Some(on_status));
    app_events_subscribe(app, AppEvent::LayoutChanged, Some(on_layout));
    app_events_subscribe(app, AppEvent::LayoutRebuilt, Some(on_rebuilt));
    app_events_subscribe(app, AppEvent::ChromeChanged, Some(update_path_label));
    app.explorer.view.set(SidebarView::Files);
    WORLD.set(Some(World { app, win, bar, split }));
    go(&home());
    spin(50);
}

fn update() {
    update_path_label(app());
}

fn base_dir() -> Option<String> {
    text(&app().explorer.base_dir)
}

fn label() {
    if no_display() {
        return;
    }
    setup();
    go(&home());
    app().explorer.sort_mode.set(SortMode::Size);
    app().explorer.show_hidden.set(true);
    clear_events();
    update();
    let want = format!("Directory: {}   [sort: size] [hidden: on] [view: files]", home());
    assert_eq!(label_text(path_label()), want);
    assert!(!visible(path_label()));
    assert_eq!(events(), "[status][layout]");
    app().explorer.view.set(SidebarView::Bookmarks);
    app().explorer.sort_mode.set(SortMode::Name);
    app().explorer.show_hidden.set(false);
    update();
    assert!(label_text(path_label()).ends_with("[sort: name] [hidden: off] [view: bookmarks]"));
    app().explorer.view.set(SidebarView::Files);
    update();
}

fn breadcrumbs() {
    if no_display() {
        return;
    }
    setup();
    let deep = format!("{}/a/b", home());
    go(&deep);
    assert_eq!(texts(crumbs()), "~ › a › b");
    let here = last(crumbs());
    assert!(has_class(&here, "breadcrumb-current"));
    assert_eq!(tooltip(&here).as_deref(), Some(deep.as_str()));
    assert_eq!(data_str(&here, TOPBAR_TARGET_PATH).as_deref(), Some(deep.as_str()));
    // Same folder: not rebuilt
    update();
    assert!(last(crumbs()) == here);
    // The ~ crumb: home
    let home_crumb = first(crumbs());
    assert!(has_class(&home_crumb, "breadcrumb-item"));
    click(home_crumb);
    assert_eq!(base_dir(), Some(home()));
    // From bookmarks: back to the files view, even on the same folder
    app().explorer.view.set(SidebarView::Bookmarks);
    click(last(crumbs()));
    assert_eq!(app().explorer.view.get(), SidebarView::Files);
    // Outside home: from /, a deep one collapsed
    let outside = root().join("o1/o2/o3/o4/o5/o6");
    go(outside.to_str().unwrap());
    let t = texts(crumbs());
    assert!(t.starts_with("/ › … › "));
    assert!(t.ends_with("o4 › o5 › o6"));
    go(&home());
}

fn pills() {
    if no_display() {
        return;
    }
    setup();
    let app = app();
    let files = by_tip(bar(), "Show / Hide Explorer Panel");
    let preview = by_tip(bar(), "Show / Hide Preview Panel");
    let term = by_tip(bar(), "Show / Hide Terminal Panel (Ctrl+T)");
    update();
    assert!(has_class(&files, "pill-active"));
    assert!(has_class(&preview, "pill-active"));
    assert!(!has_class(&term, "pill-active"));
    // Explorer hidden, the preview focused
    clear_events();
    click(&files);
    assert!(!visible(app.explorer.panel.get().unwrap()));
    assert!(!has_class(&files, "pill-active"));
    assert!(focus(&world().win) == app.preview.text_view.widget());
    assert!(events().contains("[rebuilt]"));
    // The preview is the last panel: kept
    click(&preview);
    assert!(visible(app.preview.panel.get().unwrap()));
    // Explorer back, focused; then the preview hidden
    click(&files);
    assert!(visible(app.explorer.panel.get().unwrap()));
    assert!(focus_in(&world().win, app.explorer.tree_view.get().unwrap()));
    click(&preview);
    assert!(!visible(app.preview.panel.get().unwrap()));
    assert!(!has_class(&preview, "pill-active"));
    // The explorer is the last panel: kept
    click(&files);
    assert!(visible(app.explorer.panel.get().unwrap()));
    click(&preview);
    assert!(visible(app.preview.panel.get().unwrap()));
    // Split and swap: no tab, hidden
    update();
    let split = world().split;
    assert!(!visible(first(&split)));
    assert!(!visible(last(&split)));
    assert_eq!(tooltip(first(&split)).as_deref(), Some("Split Preview Tab from Main Panel"));
}

fn popover_of(w: &Widget) -> Option<Popover> {
    children(w).into_iter().find_map(|c| c.downcast().ok())
}

fn mode() {
    if no_display() {
        return;
    }
    setup();
    let app = app();
    let mode = by_tip(bar(), "Global Mode: Keys of the Explorer and Preview, Mode of New Editor Tabs");
    assert_eq!(texts(&mode), "Notepad");
    click(&mode);
    let pop = popover_of(&mode).expect("the menu");
    assert_eq!(texts(&pop), "Global Mode Notepad Emacs Vim");
    assert!(has_class(nth::<Button>(&pop, 0), "menu-item-current"));
    app.nav.prefix.set(NavPrefix::CtrlW);
    click(nth::<Button>(&pop, 2));
    assert_eq!(app.editors.default_mode.get(), EditorMode::Vim);
    assert_eq!(app.nav.prefix.get(), NavPrefix::None);
    drop(pop);
    spin(100); // unparented at idle once closed
    assert!(popover_of(&mode).is_none());
    assert_eq!(texts(&mode), "Vim");
    // Changed elsewhere: the pill follows
    app.editors.default_mode.set(EditorMode::Emacs);
    update();
    assert_eq!(texts(&mode), "Emacs");
    app.editors.default_mode.set(EditorMode::Notepad);
    update();
}

fn press_right(w: &Widget) {
    press(&click_of(w, 3), 1, 1.0, 1.0);
}

fn history() {
    if no_display() {
        return;
    }
    setup();
    let back = by_tip(bar(), "Back (Shift+H) — Right-Click: Folders Before");
    let fwd = by_tip(bar(), "Forward (Shift+L) — Right-Click: Folders After");
    let a = format!("{}/a", home());
    let b = format!("{}/a/b", home());
    go(&home());
    go(&a);
    go(&b);
    assert!(sensitive(&back));
    assert!(!sensitive(&fwd));
    // Its menu: the folders before, a deleted one not pickable
    press_right(&back);
    let pop = popover_of(&back).expect("the menu");
    let first: Button = nth(&pop, 0);
    assert_eq!(tooltip(&first).as_deref(), Some(a.as_str()));
    assert_eq!(texts(&first), "a ~");
    click(nth::<Button>(&pop, 1));
    assert_eq!(base_dir(), Some(home()));
    assert!(sensitive(&fwd));
    drop((pop, first));
    spin(100);
    assert!(popover_of(&back).is_none());
    // Forward by the arrow
    click(&fwd);
    assert_eq!(base_dir().as_deref(), Some(a.as_str()));
    click(&back);
    assert_eq!(base_dir(), Some(home()));
    // No folder after the last: no menu
    click(&fwd);
    click(&fwd);
    press_right(&fwd);
    assert!(popover_of(&fwd).is_none());
    go(&home());
}

fn free() {
    if no_display() {
        return;
    }
    setup();
    let app = app();
    topbar_set_timer(app, 5);
    topbar_set_timer_expiry(app, TimerExpiry::Stop);
    topbar_set_clock(app, &app.settings.get());
    assert!(topbar_has_state(app));
    topbar_free(app);
    assert!(!topbar_has_state(app));
    // A new bar state: nothing to update but the events
    clear_events();
    update();
    assert_eq!(events(), "[status][layout]");
}
