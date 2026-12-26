//! games: the rows of the Games view and their preview summaries, the
//! secret sequence of the help panel (both endings, keys that reset it or
//! not, a pause too long), what unlocking does (view, rows, selection,
//! panels, notice, focus), game tabs launched (once each), closed (shown,
//! by page, by a middle click), the card games folder opened by
//! activation, the selection kept by a refresh, the game tabs kept with
//! their workspace. Needs a display: skipped without one.

use crate::support::app::{keep, new_notebook, notebook, notice, spin};
use crate::support::display::no_display;
use crate::support::game_tab::focus_of;
use crate::support::gui::{click_of, controllers, key_of, label_text, last, release, window};
use crate::support::{setenv, Suite};
use gtk4::gdk::ffi as gdk;
use gtk4::prelude::*;
use gtk4::Widget;
use lookin::core::app_events::AppEvent;
use lookin::core::app_events::{app_events_free, app_events_subscribe};
use lookin::core::app_types::App;
use lookin::core::app_types::VirtualLayout;
use lookin::core::view_modes::SidebarView;
use lookin::explorer::explorer_row::RowObj;
use lookin::explorer::tree_nav::tree_nav_tree;
use lookin::games::games::*;
use std::cell::Cell;
use std::time::Duration;

pub const SUITE: Suite = Suite {
    name: "games",
    display: true,
    cases: &[
        ("rows", rows),
        ("summary", summary),
        ("sequence", sequence),
        ("launch", launch),
        ("view", view),
        ("workspaces", workspaces),
    ],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

struct World {
    app: App,
    win: gtk4::Window,
}

thread_local! {
    static CHROME: Cell<i32> = const { Cell::new(0) };
}

fn on_chrome(_app: App) {
    CHROME.set(CHROME.get() + 1);
}

fn world_init() -> World {
    let app = crate::support::app::app_new();
    app_events_subscribe(app, AppEvent::ChromeChanged, Some(on_chrome));
    crate::support::app::with_tree(app);
    let left = keep(gtk4::Box::new(gtk4::Orientation::Vertical, 0));
    app.explorer.panel.set(Some(left.upcast_ref()));
    let scrolled = gtk4::ScrolledWindow::new();
    scrolled.set_size_request(200, 300);
    scrolled.set_child(Some(&app.explorer.tree_view.get().unwrap()));
    left.append(&scrolled);
    let nb = new_notebook(app);
    nb.append_page(&gtk4::Label::new(Some("preview")), Some(&gtk4::Label::new(Some("Preview"))));
    nb.append_page(&gtk4::Label::new(Some("guide")), Some(&gtk4::Label::new(Some("Guide"))));
    notebook(app).set_hexpand(true);
    let help = keep(gtk4::Label::new(Some("help")));
    app.frame.help_window.set(Some(help.upcast_ref()));
    app.workspaces.count.set(2);
    app.workspaces.current.set(0);
    let bx = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    bx.append(&left);
    bx.append(&notebook(app));
    bx.append(&help);
    bx.set_size_request(800, 500);
    let win = window(&bx);
    World { app, win }
}

fn world_free(w: &World) {
    let app = w.app;
    for i in 0..app.workspaces.count.get() as usize {
        let ws = &app.workspaces.layouts[i];
        ws.game_pages.clear();
    }
    w.win.destroy();
    spin(30);
    app_events_free(app);
}

fn nb_of(w: &World) -> gtk4::Notebook {
    notebook(w.app)
}

/// The game id of a tab (a page of the world or kept aside)
fn id_of(page: impl AsRef<Widget>) -> Option<String> {
    games_tab_id(page.as_ref())
}

fn page_id(w: &World, i: u32) -> Option<String> {
    id_of(page(w, i))
}

fn page(w: &World, i: u32) -> Widget {
    nb_of(w).nth_page(Some(i)).expect("a page")
}

fn tab_title(w: &World, i: u32) -> String {
    label_text(last(header_of(w, i)))
}

fn header_of(w: &World, i: u32) -> Widget {
    nb_of(w).tab_label(&page(w, i)).expect("a header")
}

fn help_key(app: App, keyval: i32, state: u32) -> bool {
    let keyval = key_of(keyval);
    games_check_help_key(app, keyval, gtk4::gdk::ModifierType::from_bits_truncate(state))
}

fn keys(app: App, list: &[i32]) -> bool {
    let mut done = false;
    for k in list {
        done = help_key(app, *k, 0);
    }
    done
}

fn child(row: &RowObj, i: u32) -> RowObj {
    row.child(i).expect("a child")
}

fn n_children(row: &RowObj) -> u32 {
    row.n_children()
}

fn rows() {
    let root = RowObj::new_root();
    games_append_rows(&root);
    assert_eq!(n_children(&root), 7);
    const PATHS: [&str; 7] = [
        "game:pacman",
        "game:tetris",
        "game:space_commander",
        "game:street_fighter",
        "game:chess",
        "game_folder:cards",
        "game:zork",
    ];
    for (i, p) in PATHS.iter().enumerate() {
        assert_eq!(child(&root, i as u32).path(), *p);
    }
    let pacman = &child(&root, 0);
    assert_eq!(pacman.type_name(), "game");
    assert_eq!(pacman.name(), "pacman");
    assert_eq!(pacman.label(), "Pac-Man");
    assert_eq!(pacman.glyph(), "applications-games");
    assert!(pacman.badge().starts_with("<span foreground=\""));
    assert!(pacman.badge().ends_with("\">Arcade</span>"));
    assert!(child(&root, 3).badge().ends_with(">Fighting</span>"));
    assert_eq!(child(&root, 6).label(), "Zork: The Great Underground Empire");
    let folder = &child(&root, 5);
    assert_eq!(folder.type_name(), "game_folder");
    assert_eq!(folder.label(), "Card Games");
    assert_eq!(folder.glyph(), "folder");
    assert!(folder.badge().ends_with(">5 games</span>"));
    assert!(folder.is_container());
    assert_eq!(n_children(folder), 5);
    assert_eq!(child(folder, 0).label(), "Blackjack (21)");
    assert_eq!(child(folder, 1).path(), "game:cards_solitaire");
    assert_eq!(child(folder, 2).label(), "Memory Match");
    assert_eq!(child(folder, 3).path(), "game:cards_tarot");
    assert_eq!(child(folder, 4).path(), "game:cards_belote");
    assert!(child(folder, 2).badge().ends_with(">Cards</span>"));
}

fn append(root: &RowObj, t: &'static str, name: &str, label: &str, path: &str) -> RowObj {
    root.append(t, name, label, path).expect("a container")
}

fn summary_of(row: &RowObj) -> String {
    games_preview_summary(row)
}

fn summary() {
    let root = RowObj::new_root();
    let r = append(&root, "game", "x", "Pac", "game:pacman");
    let t = summary_of(&r);
    assert!(t.starts_with(
        "============================================================\n                        PAC-MAN\n"
    ));
    assert!(t.ends_with("▶ Press ENTER or Double-Click to PLAY NOW!\n"));
    // By prefix: game:cards_memory2 is the Memory Match's
    let m = append(&root, "game", "x", "M", "game:cards_memory2");
    assert!(summary_of(&m).contains("MEMORY MATCH"));
    let t = append(&root, "game", "x", "T", "game:cards_tarot");
    assert!(summary_of(&t).contains("FRENCH TAROT"));
    let b = append(&root, "game", "x", "B", "game:cards_belote");
    assert!(summary_of(&b).contains("BELOTE"));
    let f = append(&root, "game_folder", "x", "F", "game_folder:cards");
    assert!(summary_of(&f).contains("CARD GAMES COLLECTION"));
    // Another path, or none: the name
    let o = append(&root, "game", "Mystery", "M", "game:other");
    assert_eq!(summary_of(&o), "Game: Mystery\nPress Enter to play!\n");
}

const SEQ_AB: [i32; 11] = [
    gdk::GDK_KEY_Up,
    gdk::GDK_KEY_k,
    gdk::GDK_KEY_Down,
    gdk::GDK_KEY_J,
    gdk::GDK_KEY_Left,
    gdk::GDK_KEY_Right,
    gdk::GDK_KEY_h,
    gdk::GDK_KEY_L,
    gdk::GDK_KEY_a,
    gdk::GDK_KEY_B,
    gdk::GDK_KEY_Return,
];
const SEQ_BA: [i32; 11] = [
    gdk::GDK_KEY_KP_Up,
    gdk::GDK_KEY_Up,
    gdk::GDK_KEY_KP_Down,
    gdk::GDK_KEY_j,
    gdk::GDK_KEY_KP_Left,
    gdk::GDK_KEY_KP_Right,
    gdk::GDK_KEY_H,
    gdk::GDK_KEY_l,
    gdk::GDK_KEY_b,
    gdk::GDK_KEY_A,
    gdk::GDK_KEY_space,
];

fn sequence() {
    if no_display() {
        return;
    }
    let w = world_init();
    let app = w.app;
    games_init(app);
    // Ten keys: nothing yet
    assert!(!keys(app, &SEQ_AB[..10]));
    // A modifier alone keeps the sequence; the last key ends it
    assert!(!help_key(app, gdk::GDK_KEY_Shift_L, 0));
    notebook(app).set_current_page(Some(1));
    app.explorer.panel.get().unwrap().set_visible(false);
    CHROME.set(0);
    assert!(help_key(app, gdk::GDK_KEY_KP_Enter, 0));
    assert!(app.games.unlocked.get());
    assert!(app.games.just_unlocked.get());
    assert!((&app.workspaces.layouts)[0].games_unlocked.get());
    assert!(!(&app.workspaces.layouts)[1].games_unlocked.get());
    assert_eq!(app.explorer.view.get(), SidebarView::Games);
    assert!(!app.frame.help_window.get().unwrap().get_visible());
    assert!(app.explorer.panel.get().unwrap().get_visible());
    assert_eq!(notebook(app).current_page(), Some(0));
    assert_eq!(CHROME.get(), 2); // the view changed, the rows refreshed
    let sel = tree_nav_tree(app).expect("a tree").selected();
    assert_eq!(sel.map(|r| r.path()).as_deref(), Some("game:pacman"));
    assert_eq!(notice(app).as_deref(), Some("★ Game Mode Unlocked! Select a game to play ★"));
    let (focus, view) = (focus(&w).unwrap(), app.explorer.tree_view.get().unwrap());
    assert!(focus == view || focus.is_ancestor(&view));
    // Matched: the history starts again (the last key does not count twice)
    assert!(!help_key(app, gdk::GDK_KEY_Return, 0));
    // B A ending, keys of the keypad and vim
    games_init(app);
    assert!(!app.games.unlocked.get());
    assert!(keys(app, &SEQ_BA));
    assert!(app.games.unlocked.get());
    // Ctrl, Alt, Super or another key reset the sequence
    for reset in [gdk::GDK_CONTROL_MASK, gdk::GDK_ALT_MASK, gdk::GDK_SUPER_MASK] {
        keys(app, &SEQ_AB[..10]);
        assert!(!help_key(app, gdk::GDK_KEY_a, reset));
        assert!(!keys(app, &SEQ_AB[9..11]));
    }
    keys(app, &SEQ_AB[..10]);
    assert!(!help_key(app, gdk::GDK_KEY_x, 0));
    assert!(!help_key(app, gdk::GDK_KEY_Return, 0));
    // Shift does not: B typed with Shift
    keys(app, &SEQ_AB[..9]);
    assert!(!help_key(app, gdk::GDK_KEY_B, gdk::GDK_SHIFT_MASK));
    assert!(help_key(app, gdk::GDK_KEY_Return, gdk::GDK_SHIFT_MASK));
    // Leading keys before it do not matter
    keys(app, &SEQ_AB[..5]);
    assert!(keys(app, &SEQ_AB));
    // A pause longer than a second: started again
    keys(app, &SEQ_AB[..6]);
    std::thread::sleep(Duration::from_millis(1100));
    assert!(!keys(app, &SEQ_AB[6..11]));
    assert!(keys(app, &SEQ_AB));
    world_free(&w);
}

fn launch_game(app: App, id: Option<&str>) {
    if let Some(id) = id {
        games_launch(app, id.as_bytes());
    }
}

fn focus(w: &World) -> Option<Widget> {
    gtk4::prelude::GtkWindowExt::focus(&w.win)
}

fn n_pages(nb: &gtk4::Notebook) -> u32 {
    nb.n_pages()
}

fn launch() {
    if no_display() {
        return;
    }
    let w = world_init();
    let app = w.app;
    let nb = &nb_of(&w);
    launch_game(app, None);
    launch_game(app, Some("game:unknown"));
    launch_game(app, Some("game_folder:cards"));
    assert_eq!(n_pages(nb), 2);
    launch_game(app, Some("game:chess"));
    launch_game(app, Some("game:cards_solitaire"));
    assert_eq!(n_pages(nb), 4);
    assert_eq!(nb.current_page(), Some(3));
    assert_eq!(page_id(&w, 2).as_deref(), Some("game:chess"));
    assert_eq!(tab_title(&w, 2), "Chess");
    assert_eq!(tab_title(&w, 3), "Solitaire");
    let chess = page(&w, 2);
    assert!(games_tab_id(&chess).is_some());
    let of = lookin::gtk_glue::rust_data::<_, lookin::core::app_types::App>(&chess, "app-data");
    assert!(of.is_some_and(|a| std::ptr::eq(*a, app)));
    spin(30);
    let sol_area = focus_of(&page(&w, 3));
    assert!(focus(&w) == Some(sol_area));
    // Again: its tab shown, focused, no new tab
    launch_game(app, Some("game:chess"));
    assert_eq!(n_pages(nb), 4);
    assert_eq!(nb.current_page(), Some(2));
    spin(30);
    assert!(focus(&w) == Some(focus_of(&chess)));
    // Closing the tab shown: only a game's
    assert!(games_tab_close_shown(&app.frame.notebook));
    assert_eq!(n_pages(nb), 3);
    assert_eq!(page_id(&w, 2).as_deref(), Some("game:cards_solitaire"));
    nb.set_current_page(Some(0));
    assert!(!games_tab_close_shown(&app.frame.notebook));
    assert_eq!(n_pages(nb), 3);
    // By page; another widget: nothing
    let other = gtk4::Label::new(Some("other"));
    games_close_tab(&app.frame.notebook, other.upcast_ref());
    assert_eq!(n_pages(nb), 3);
    games_close_tab(&app.frame.notebook, &page(&w, 2));
    assert_eq!(n_pages(nb), 2);
    // A middle click on the tab's header
    launch_game(app, Some("game:zork"));
    assert_eq!(tab_title(&w, 2), "Zork");
    let header = header_of(&w, 2);
    assert_eq!(controllers::<gtk4::EventController>(&header).len(), 1);
    release(&click_of(&header, gdk::GDK_BUTTON_MIDDLE), 1, 5.0, 5.0);
    assert_eq!(n_pages(nb), 2);
    world_free(&w);
}

fn view() {
    if no_display() {
        return;
    }
    let w = world_init();
    let app = w.app;
    let tree = tree_nav_tree(app).expect("a tree");
    // Not in the Games view: nothing
    games_refresh(app);
    assert_eq!(n_children(&tree.root()), 0);
    app.explorer.view.set(SidebarView::Games);
    CHROME.set(0);
    games_refresh(app);
    assert_eq!(CHROME.get(), 1);
    let root = tree.root();
    assert_eq!(n_children(&root), 7);
    assert_eq!(tree.selected().map(|r| r.path()).as_deref(), Some("game:pacman"));
    // The folder opened and closed by activation
    let folder = root.child(5).expect("a child");
    assert!(tree.select(&folder));
    games_activate_selected(app);
    assert!(tree.is_expanded(&folder));
    games_activate_selected(app);
    assert!(!tree.is_expanded(&folder));
    assert_eq!(n_pages(&nb_of(&w)), 2);
    // A game in the folder: selected, kept by a refresh, launched
    games_activate_selected(app);
    assert!(tree.select(&folder.child(2).expect("a child")));
    games_refresh(app);
    let sel = tree.selected();
    assert_eq!(sel.map(|r| r.path()).as_deref(), Some("game:cards_memory"));
    games_activate_selected(app);
    assert_eq!(page_id(&w, 2).as_deref(), Some("game:cards_memory"));
    assert_eq!(tab_title(&w, 2), "Memory Match");
    world_free(&w);
}

fn ws(app: App, i: usize) -> &'static VirtualLayout {
    &app.workspaces.layouts[i]
}

fn workspaces() {
    if no_display() {
        return;
    }
    let w = world_init();
    let app = w.app;
    let nb = &nb_of(&w);
    launch_game(app, Some("game:chess"));
    launch_game(app, Some("game:zork"));
    let header = header_of(&w, 2);
    // Hidden: the game tabs kept with the workspace, in order
    games_workspace_hidden(&app.frame.notebook, ws(app, 0));
    assert_eq!(n_pages(nb), 2);
    let kept = ws(app, 0).game_pages.snapshot();
    assert_eq!(kept.len(), 2);
    assert_eq!(id_of(&kept[0]).as_deref(), Some("game:chess"));
    assert_eq!(id_of(&kept[1]).as_deref(), Some("game:zork"));
    // Shown: back, with their headers
    games_workspace_shown(&app.frame.notebook, ws(app, 0));
    assert!(ws(app, 0).game_pages.is_empty());
    assert_eq!(n_pages(nb), 4);
    assert_eq!(page_id(&w, 2).as_deref(), Some("game:chess"));
    assert_eq!(page_id(&w, 3).as_deref(), Some("game:zork"));
    assert!(header_of(&w, 2) == header);
    games_workspace_shown(&app.frame.notebook, ws(app, 1));
    assert_eq!(n_pages(nb), 4);
    // Another workspace removed: the tabs shown stay
    games_workspace_removed(app, ws(app, 1));
    assert_eq!(n_pages(nb), 4);
    // The current one removed: its game tabs go
    games_workspace_removed(app, ws(app, 0));
    assert_eq!(n_pages(nb), 2);
    assert!(ws(app, 0).game_pages.is_empty());
    world_free(&w);
}
