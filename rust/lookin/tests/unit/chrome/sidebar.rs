//! sidebar: the explorer panel header over a real explorer tree (file list,
//! bookmarks, notes, machines) of a folder of the test. The header without
//! an application; the title and the action bar of each view; the folder
//! section; the hidden files toggle; the games switch shown after the
//! unlock; the view switches (a click on the shown view focuses its list);
//! the collapse toggle following the rows at idle and after a model swap;
//! an action's dialog; sidebar_free(). Needs a display: skipped without
//! one.

use crate::support::app::{app_new, label_page, notebook, spin, text_view, viewer_box, while_ticking, with_tree};
use crate::support::display::no_display;
use crate::support::gui::{
    all, all_of, child, children, click, controller, first, focus_in, has_class, label_text, last, named, press,
    tooltip, visible,
};
use crate::support::{poll, setenv, tmp_dir, wait_until, Suite};
use gtk4::prelude::*;
use gtk4::ResponseType;
use gtk4::{Button, Entry, Label, Orientation, Widget, Window};
use lookin::chrome::sidebar::*;
use lookin::core::app_events::AppEvent;
use lookin::core::app_events::*;
use lookin::core::app_types::App;
use lookin::core::view_modes::SidebarView;
use lookin::explorer::bookmarks::{bookmarks_init, bookmarks_refresh};
use lookin::explorer::explorer_row::RowObj;
use lookin::explorer::explorer_tree::ExplorerTreeObj;
use lookin::explorer::file_list::on_tree_row_toggled;
use lookin::explorer::file_list_nav::reload_directory;
use lookin::explorer::remote::remote_refresh;
use lookin::explorer::remote_store::remote_init;
use lookin::explorer::tree_nav::{explorer_set_view, tree_nav_tree};
use lookin::notes::notes::{notes_init, notes_refresh};
use lookin::widgets::dialog::{window_overlay_new, AppDialog};
use std::cell::RefCell;
use std::path::PathBuf;

pub const SUITE: Suite = Suite {
    name: "sidebar",
    display: true,
    cases: &[("no_app", no_app), ("views", views), ("clicks", clicks), ("collapse", collapse), ("free", free)],
    init: Some(init),
    fini: Some(fini),
    ..Suite::BASE
};

thread_local! {
    static ROOT: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
    static WORLD: RefCell<Option<World>> = const { RefCell::new(None) };
    static EVENTS: RefCell<String> = const { RefCell::new(String::new()) };
    static DIALOG_TITLE: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// The application of the suite, made once
#[derive(Clone)]
struct World {
    app: App,
    win: Window,
    left: gtk4::Box,
    header: Widget,
    entry: Entry,
}

fn root() -> String {
    ROOT.with(|r| r.borrow().as_ref().unwrap().to_str().unwrap().to_owned())
}

fn write_file(rel: &str, text: &str) {
    let p = PathBuf::from(root()).join(rel);
    let _ = std::fs::create_dir_all(p.parent().unwrap());
    let _ = std::fs::write(p, text);
}

fn init() {
    setenv("LANGUAGE", "C");
    let root = tmp_dir("sidebar-XXXXXX");
    let home = root.join(".home");
    setenv("HOME", home.to_str().unwrap());
    let data = home.join(".data");
    setenv("XDG_DATA_HOME", data.to_str().unwrap());
    setenv("XDG_CONFIG_HOME", data.to_str().unwrap());
    setenv("PATH", "/usr/bin:/bin");
    ROOT.set(Some(root));
    write_file("a.txt", "text\n");
    write_file("sub/s.txt", "s\n");
    write_file("sub/deep/d.txt", "d\n");
}

fn fini() {
    if let Some(root) = ROOT.take() {
        let _ = std::fs::remove_dir_all(root);
    }
}

fn world() -> World {
    WORLD.with_borrow(Clone::clone).expect("the application")
}

fn app() -> App {
    world().app
}

fn events() -> String {
    EVENTS.with_borrow(Clone::clone)
}

fn on_chrome(_a: App) {
    EVENTS.with_borrow_mut(|e| e.push_str("[chrome]"));
}

fn on_files(_a: App) {
    EVENTS.with_borrow_mut(|e| e.push_str("[files]"));
}

fn update(app: App) -> bool {
    sidebar_header_update(app)
}

fn setup() {
    if WORLD.with_borrow(Option::is_some) {
        return;
    }
    let app = app_new();
    app.workspaces.count.set(1);
    with_tree(app);
    tree_nav_tree(app).expect("a tree").connect_row_toggled(move |_, row, open| on_tree_row_toggled(app, row, open));
    let viewer = viewer_box(app);
    let _text = text_view(app); // nothing reads it once the setup is over
    let entry = Entry::new();
    viewer.prepend(&entry);
    label_page(&notebook(app), "p", "Preview");
    let left = gtk4::Box::new(Orientation::Vertical, 0);
    app.explorer.panel.set(Some(left.upcast_ref()));
    let scroll = gtk4::ScrolledWindow::new();
    scroll.set_size_request(300, 300);
    scroll.set_child(app.explorer.tree_view.get().as_ref());
    left.append(&scroll);
    let bx = gtk4::Box::new(Orientation::Horizontal, 0);
    bx.append(&left);
    bx.append(&viewer);
    let win = Window::builder().default_width(700).default_height(500).build();
    win.set_child(Some(&window_overlay_new(Some(bx.upcast_ref()))));
    win.present();
    app.frame.window.set(Some(&win));
    app_events_subscribe(app, AppEvent::ChromeChanged, Some(on_chrome));
    app_events_subscribe(app, AppEvent::FilesChanged, Some(on_files));
    bookmarks_init(app);
    notes_init(app);
    remote_init(app);
    app.explorer.view.set(SidebarView::Files);
    app.explorer.base_dir.set(Some(root().as_bytes()));
    reload_directory(app, root().as_bytes());
    let header = create_sidebar_header(app);
    left.prepend(&header);
    WORLD.set(Some(World { app, win, left, header, entry }));
    // The title comes with the first update
    assert_eq!(title_text(), "");
    assert!(update(app));
    spin(100);
}

/// The button of the header whose tooltip is tip
fn button(tip: &str) -> Button {
    all_of::<Button>(world().header).into_iter().find(|b| tooltip(b).as_deref() == Some(tip)).expect(tip)
}

/// The widget of the header of that name
fn of(name: &str) -> Widget {
    named(world().header, name).expect(name)
}

fn title_text() -> String {
    label_text(of("sidebar-title"))
}

fn tree_focused() -> bool {
    focus_in(&world().win, app().explorer.tree_view.get().unwrap())
}

fn icon_of(btn: &Widget) -> String {
    let image = btn.downcast_ref::<Button>().and_then(|b| b.child()).and_downcast::<gtk4::Image>();
    image.and_then(|i| i.gicon()).and_then(|i| IconExt::to_string(&i)).map(Into::into).unwrap_or_default()
}

/// A dialog shown on the window: its title kept, cancelled
fn cancel_dialog() {
    for d in all_of::<AppDialog>(world().win).into_iter().filter(|d| visible(d)) {
        DIALOG_TITLE.set(all(&d).iter().find_map(|w| w.downcast_ref::<Label>()).map(|l| l.text().into()));
        d.response(ResponseType::Cancel);
    }
}

fn show_view(view: SidebarView) {
    explorer_set_view(app(), view);
    if view == SidebarView::Bookmarks {
        bookmarks_refresh(app());
    } else if view == SidebarView::Notes {
        notes_refresh(app());
    } else if view == SidebarView::Remote {
        remote_refresh(app());
    }
    assert!(update(app()));
}

fn active(w: impl AsRef<Widget>) -> bool {
    has_class(w, "sidebar-icon-active")
}

fn no_app() {
    if no_display() {
        return;
    }
    let lone = create_sidebar_header(app_new());
    // The files bar shown, the games switch hidden, Explorer active
    assert_eq!(children(&lone).into_iter().filter(|w| visible(w)).count(), 2);
    let row = first(&lone);
    assert!(active(child(&row, 1)));
    assert!(!visible(last(&row)));
}

fn views() {
    if no_display() {
        return;
    }
    setup();
    assert_eq!(title_text(), "EXPLORER");
    let r = root();
    let base = &r[r.rfind('/').unwrap() + 1..];
    let section = format!("▾ {}", base.to_uppercase());
    let sec = of("sidebar-section");
    assert_eq!(label_text(&sec), section);
    assert_eq!(tooltip(&sec), Some(r.clone()));
    assert!(visible(of("sidebar-files-toolbar")));
    assert!(!visible(of("sidebar-bm-toolbar")));

    const VIEWS: [(SidebarView, &str, &str, &str); 5] = [
        (SidebarView::Bookmarks, "BOOKMARKS", "sidebar-bm-toolbar", "Bookmarks (Ctrl+A)"),
        (SidebarView::Notes, "NOTES", "sidebar-buf-toolbar", "Notes (Ctrl+U)"),
        (SidebarView::Remote, "MACHINES", "sidebar-remote-toolbar", "Machines (Ctrl+Shift+R)"),
        (SidebarView::Games, "GAMES", "sidebar-games-toolbar", "Games (Game Mode)"),
        (SidebarView::Files, "EXPLORER", "sidebar-files-toolbar", "Explorer (Ctrl+A)"),
    ];
    const BARS: [&str; 5] = [
        "sidebar-files-toolbar",
        "sidebar-bm-toolbar",
        "sidebar-buf-toolbar",
        "sidebar-remote-toolbar",
        "sidebar-games-toolbar",
    ];
    for (i, (view, title, bar, switch_tip)) in VIEWS.iter().enumerate() {
        show_view(*view);
        assert_eq!(title_text(), *title);
        for b in BARS {
            assert_eq!(visible(of(b)), b == *bar);
        }
        assert!(active(button(switch_tip)));
        assert!(!active(button(if i == 0 { "Notes (Ctrl+U)" } else { "Bookmarks (Ctrl+A)" })));
    }
    // Hidden files, the games switch
    let hidden = button("Toggle Hidden Files (i / I)");
    app().explorer.show_hidden.set(true);
    app().games.unlocked.set(true);
    assert!(update(app()));
    assert!(active(&hidden));
    assert!(visible(button("Games (Game Mode)")));
    app().explorer.show_hidden.set(false);
    app().games.unlocked.set(false);
    assert!(update(app()));
    assert!(!active(&hidden));
    assert!(!visible(button("Games (Game Mode)")));
}

fn grab_entry() {
    world().entry.grab_focus();
}

fn view() -> SidebarView {
    app().explorer.view.get()
}

fn dialog_title() -> Option<String> {
    DIALOG_TITLE.with_borrow(Clone::clone)
}

/// A click whose dialog a timeout cancels
fn click_cancelled(tip: &str) {
    DIALOG_TITLE.set(None);
    while_ticking(20, cancel_dialog, || click(button(tip)));
}

fn clicks() {
    if no_display() {
        return;
    }
    setup();
    show_view(SidebarView::Files);
    // A click on the view shown: its list focused
    grab_entry();
    EVENTS.with_borrow_mut(String::clear);
    click(button("Explorer (Ctrl+A)"));
    assert!(tree_focused());
    assert_eq!(events(), "");
    // Another view: switched to
    click(button("Notes (Ctrl+U)"));
    assert_eq!(view(), SidebarView::Notes);
    grab_entry();
    click(button("Notes (Ctrl+U)"));
    assert_eq!(view(), SidebarView::Notes);
    assert!(tree_focused());
    click(button("Bookmarks (Ctrl+A)"));
    assert_eq!(view(), SidebarView::Bookmarks);
    click(button("Machines (Ctrl+Shift+R)"));
    assert_eq!(view(), SidebarView::Remote);
    // Back to the files: both events
    EVENTS.with_borrow_mut(String::clear);
    click(button("Explorer (Ctrl+A)"));
    assert_eq!(view(), SidebarView::Files);
    assert_eq!(events(), "[chrome][files]");
    // The title pressed: the list focused
    grab_entry();
    press(&controller(of("sidebar-title")), 1, 1.0, 1.0);
    assert!(tree_focused());
    // Hidden files toggled by its button
    let hidden = app().explorer.show_hidden.get();
    click(button("Toggle Hidden Files (i / I)"));
    assert_eq!(app().explorer.show_hidden.get(), !hidden);
    click(button("Toggle Hidden Files (i / I)"));
    assert_eq!(app().explorer.show_hidden.get(), hidden);
    // New Folder: its dialog (run by the click, cancelled from a timeout)
    click_cancelled("New Folder (Shift+A)");
    assert_eq!(dialog_title().as_deref(), Some("New Folder"));
    click_cancelled("New File (a)");
    assert_eq!(dialog_title().as_deref(), Some("New File"));
}

fn tree() -> ExplorerTreeObj {
    tree_nav_tree(app()).expect("a tree")
}

fn row_named(name: &str) -> Option<RowObj> {
    tree().root().children().into_iter().find(|c| c.name() == name)
}

/// The collapse toggle of the files bar until it shows icon (a few seconds)
fn collapse_shows(icon: &str, tip: &str) -> bool {
    poll(|| {
        let btn = last(of("sidebar-files-toolbar"));
        icon_of(&btn).contains(icon) && tooltip(&btn).as_deref() == Some(tip)
    })
}

fn wait_sub() -> RowObj {
    wait_until(|| row_named("sub").is_some());
    row_named("sub").expect("the row of sub")
}

fn reload() {
    reload_directory(app(), root().as_bytes());
}

fn collapse() {
    if no_display() {
        return;
    }
    setup();
    show_view(SidebarView::Files);
    reload();
    assert!(collapse_shows("pan-down", "Expand All Folders"));
    let sub = wait_sub();
    tree().set_expanded(&sub, true);
    assert!(collapse_shows("pan-up", "Collapse All Folders"));
    // Its click collapses them all
    click(last(of("sidebar-files-toolbar")));
    assert!(collapse_shows("pan-down", "Expand All Folders"));
    // A new model (workspace switch): followed
    let saved = tree().swap_state(None);
    reload();
    let sub = wait_sub();
    tree().set_expanded(&sub, true);
    assert!(collapse_shows("pan-up", "Collapse All Folders"));
    drop(tree().swap_state(Some(saved)));
    reload();
    assert!(collapse_shows("pan-down", "Expand All Folders"));
    // The other bars' tooltips
    assert_eq!(tooltip(last(of("sidebar-bm-toolbar"))).as_deref(), Some("Expand All Bookmark Folders"));
    assert_eq!(
        tooltip(last(of("sidebar-buf-toolbar"))).as_deref(),
        Some("Collapse All Notebooks") // the notes' first notebook is open
    );
}

fn free() {
    if no_display() {
        return;
    }
    setup();
    // Made again: the new widgets are updated
    let mut w = world();
    w.left.remove(&w.header);
    w.header = create_sidebar_header(w.app);
    w.left.prepend(&w.header);
    WORLD.set(Some(w));
    show_view(SidebarView::Notes);
    assert_eq!(title_text(), "NOTES");
    show_view(SidebarView::Files);
    sidebar_free(app());
    assert!(!sidebar_has_header(app()));
    assert!(!update(app()));
}
