//! games: the rows of the Games view and their preview summaries, the
//! secret sequence of the help panel (both endings, keys that reset it or
//! not, a pause too long), what unlocking does (view, rows, selection,
//! panels, notice, focus), game tabs launched (once each), closed (shown,
//! by page, by a middle click), the card games folder opened by
//! activation, the selection kept by a refresh, the game tabs kept with
//! their workspace. Needs a display: skipped without one.

use lookin::core::app_types::app_static;
use lookin::core::app_types::App;
use gtk4::glib::object::ObjectType as _;
use crate::support::display::{self, no_display};
use crate::support::{borrowed, cstr, owned, setenv, Suite};
use glib::ffi as gffi;
use glib::gobject_ffi as gobject;
use gtk4::ffi as g;
use gtk4::ffi::{GtkNotebook, GtkWidget};
use gtk4::gdk::ffi as gdk;
use gtk4::gio::ffi as gio;
use lookin::core::app_events::{app_events_free, app_events_subscribe, app_notice_get, APP_EVENT_CHROME_CHANGED};
use lookin::core::app_types::{AppData, VirtualLayout};
use lookin::explorer::explorer_row::*;
use lookin::explorer::explorer_tree::*;
use lookin::games::games::*;
use glib::translate::{from_glib_none, FromGlib};
use std::cell::Cell;
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::ptr::null_mut;
use std::time::{Duration, Instant};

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

/// SIDEBAR_GAMES (the Games view of the sidebar, defined by the C test)
const SIDEBAR_GAMES: c_int = 4;

fn init() {
    setenv("LANGUAGE", "C");
}

struct World {
    app: *mut AppData,
    win: *mut GtkWidget,
}

thread_local! {
    static CHROME: Cell<i32> = const { Cell::new(0) };
}

fn on_chrome(_app: App) {
    CHROME.set(CHROME.get() + 1);
}

fn spin(ms: u64) {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        if !crate::support::iterate(false) {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

fn world_init() -> World {
    // SAFETY: a zeroed AppData (as g_new0), set up as the C test does
    unsafe {
        let app = crate::support::app::app_new();
        app_events_subscribe(app_static(app), APP_EVENT_CHROME_CHANGED, Some(on_chrome));
        crate::support::app::with_tree(app);
        (*app).left_vbox.set_ptr(g::gtk_box_new(g::GTK_ORIENTATION_VERTICAL, 0));
        let scrolled = g::gtk_scrolled_window_new();
        g::gtk_widget_set_size_request(scrolled, 200, 300);
        g::gtk_scrolled_window_set_child(scrolled.cast(), (*app).tree_view.ptr());
        g::gtk_box_append((*app).left_vbox.ptr().cast(), scrolled);
        crate::support::app::with_notebook(app);
        let nb: *mut GtkNotebook = (*app).notebook.ptr().cast();
        g::gtk_notebook_append_page(nb, g::gtk_label_new(c"preview".as_ptr()), g::gtk_label_new(c"Preview".as_ptr()));
        g::gtk_notebook_append_page(nb, g::gtk_label_new(c"guide".as_ptr()), g::gtk_label_new(c"Guide".as_ptr()));
        g::gtk_widget_set_hexpand((*app).notebook.ptr(), 1);
        (*app).help_window.set_ptr(g::gtk_label_new(c"help".as_ptr()));
        (*app).num_workspaces.set(2);
        (*app).current_ws.set(0);
        let bx = g::gtk_box_new(g::GTK_ORIENTATION_HORIZONTAL, 0);
        g::gtk_box_append(bx.cast(), (*app).left_vbox.ptr());
        g::gtk_box_append(bx.cast(), (*app).notebook.ptr());
        g::gtk_box_append(bx.cast(), (*app).help_window.ptr());
        g::gtk_widget_set_size_request(bx, 800, 500);
        let win = display::window(bx);
        World { app, win }
    }
}

fn world_free(w: &World) {
    let app = w.app;
    // SAFETY: the world's AppData and window, not used after
    unsafe {
        for i in 0..(*app).num_workspaces.get() as usize {
            let ws = &mut (&mut (*app).workspaces)[i];
            ws.game_pages.clear();
        }
        g::gtk_window_destroy(w.win.cast());
    }
    spin(30);
    // SAFETY: as above
    unsafe {
        gobject::g_object_unref((*app).tree.ptr().cast());
        app_events_free(app_static(app));
    }
}

fn nb_of(w: &World) -> *mut GtkNotebook {
    // SAFETY: the world's AppData
    unsafe { (*w.app).notebook.ptr().cast() }
}

fn text(p: *const c_char) -> Option<&'static str> {
    // SAFETY: NULL or a C string living while the case checks it
    unsafe { borrowed(p) }
}

fn data(o: *mut c_void, key: &std::ffi::CStr) -> *mut c_void {
    // SAFETY: a live object, a C string
    unsafe { gobject::g_object_get_data(o.cast(), key.as_ptr()) }
}

/// The game id of a tab (a page of the world or kept aside)
fn id_of(page: *mut GtkWidget) -> Option<String> {
    // SAFETY: a live page
    games_tab_id(&unsafe { from_glib_none::<_, gtk4::Widget>(page) })
}

fn page_id(w: &World, i: c_int) -> Option<String> {
    // SAFETY: the world's notebook
    id_of(unsafe { g::gtk_notebook_get_nth_page(nb_of(w), i) })
}

fn tab_title(w: &World, i: c_int) -> Option<&'static str> {
    let nb = nb_of(w);
    // SAFETY: the world's notebook; the header's last child, a label
    unsafe {
        let header = g::gtk_notebook_get_tab_label(nb, g::gtk_notebook_get_nth_page(nb, i));
        text(g::gtk_label_get_text(g::gtk_widget_get_last_child(header).cast()))
    }
}

fn help_key(app: *mut AppData, keyval: c_int, state: c_uint) -> bool {
    // SAFETY: a key value and modifier bits of GDK
    let keyval = unsafe { gtk4::gdk::Key::from_glib(keyval as c_uint) };
    games_check_help_key(app_static(app), keyval, gtk4::gdk::ModifierType::from_bits_truncate(state))
}

fn keys(app: *mut AppData, list: &[c_int]) -> bool {
    let mut done = false;
    for k in list {
        done = help_key(app, *k, 0);
    }
    done
}

fn child(row: *mut ExplorerRow, i: c_uint) -> &'static ExplorerRow {
    // SAFETY: a row with more than i children, living while the case checks
    unsafe { &*explorer_row_child(row, i) }
}

fn n_children(row: *mut ExplorerRow) -> c_uint {
    // SAFETY: a live row
    unsafe { explorer_row_n_children(row) }
}

fn rows() {
    // SAFETY (the calls of the case): the root of the case, freed here
    unsafe {
        let root = explorer_row_new_root();
        games_append_rows(&RowObj::from_raw(root).unwrap());
        assert_eq!(n_children(root), 7);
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
            assert_eq!(text(child(root, i as c_uint).path), Some(*p));
        }
        let pacman = child(root, 0);
        assert_eq!(text(pacman.type_), Some("game"));
        assert_eq!(text(pacman.name), Some("pacman"));
        assert_eq!(text(pacman.label), Some("Pac-Man"));
        assert_eq!(text(pacman.glyph), Some("applications-games"));
        assert!(text(pacman.badge).unwrap().starts_with("<span foreground=\""));
        assert!(text(pacman.badge).unwrap().ends_with("\">Arcade</span>"));
        assert!(text(child(root, 3).badge).unwrap().ends_with(">Fighting</span>"));
        assert_eq!(text(child(root, 6).label), Some("Zork: The Great Underground Empire"));
        let folder_p = explorer_row_child(root, 5);
        let folder = &*folder_p;
        assert_eq!(text(folder.type_), Some("game_folder"));
        assert_eq!(text(folder.label), Some("Card Games"));
        assert_eq!(text(folder.glyph), Some("folder"));
        assert!(text(folder.badge).unwrap().ends_with(">3 games</span>"));
        assert!(!folder.children.is_null());
        assert_eq!(n_children(folder_p), 3);
        assert_eq!(text(child(folder_p, 0).label), Some("Blackjack (21)"));
        assert_eq!(text(child(folder_p, 1).path), Some("game:cards_solitaire"));
        assert_eq!(text(child(folder_p, 2).label), Some("Memory Match"));
        assert!(text(child(folder_p, 2).badge).unwrap().ends_with(">Cards</span>"));
        gobject::g_object_unref(root.cast());
    }
}

fn append(root: *mut ExplorerRow, t: &str, name: &str, label: &str, path: &str) -> *mut ExplorerRow {
    let (t, n, l, p) = (cstr(t), cstr(name), cstr(label), cstr(path));
    // SAFETY: a live row, C strings
    unsafe { explorer_row_append(root, t.as_ptr(), n.as_ptr(), l.as_ptr(), p.as_ptr()) }
}

fn summary_of(row: *mut ExplorerRow) -> Option<String> {
    // SAFETY: NULL or a live row
    let row = unsafe { RowObj::from_raw(row) }?;
    let text = games_preview_summary(&row);
    // The viewer's C entry point says the same
    // SAFETY: a live row; the text owned
    assert_eq!(unsafe { owned(games_get_preview_summary(row.as_raw())) }.as_deref(), Some(text.as_str()));
    Some(text)
}

fn summary() {
    assert!(summary_of(null_mut()).is_none());
    // SAFETY: a new root, freed at the end
    let root = unsafe { explorer_row_new_root() };
    let r = append(root, "game", "x", "Pac", "game:pacman");
    let t = summary_of(r).unwrap();
    assert!(t.starts_with("============================================================\n                        PAC-MAN\n"));
    assert!(t.ends_with("▶ Press ENTER or Double-Click to PLAY NOW!\n"));
    // By prefix: game:cards_memory2 is the Memory Match's
    let m = append(root, "game", "x", "M", "game:cards_memory2");
    assert!(summary_of(m).unwrap().contains("MEMORY MATCH"));
    let f = append(root, "game_folder", "x", "F", "game_folder:cards");
    assert!(summary_of(f).unwrap().contains("CARD GAMES COLLECTION"));
    // Another path, or none: the name
    let o = append(root, "game", "Mystery", "M", "game:other");
    assert_eq!(summary_of(o).as_deref(), Some("Game: Mystery\nPress Enter to play!\n"));
    // SAFETY: the row's path, a GLib string
    unsafe {
        gffi::g_free((*o).path.cast());
        (*o).path = null_mut();
    }
    assert_eq!(summary_of(o).as_deref(), Some("Game: Mystery\nPress Enter to play!\n"));
    // SAFETY: the root, not used after
    unsafe { gobject::g_object_unref(root.cast()) };
}

const SEQ_AB: [c_int; 11] = [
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
const SEQ_BA: [c_int; 11] = [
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
    // SAFETY (the calls of the case): the world's AppData and widgets
    unsafe {
        games_init(app_static(app));
        // Ten keys: nothing yet
        assert!(!keys(app, &SEQ_AB[..10]));
        // A modifier alone keeps the sequence; the last key ends it
        assert!(!help_key(app, gdk::GDK_KEY_Shift_L, 0));
        g::gtk_notebook_set_current_page((*app).notebook.ptr().cast(), 1);
        g::gtk_widget_set_visible((*app).left_vbox.ptr(), 0);
        CHROME.set(0);
        assert!(help_key(app, gdk::GDK_KEY_KP_Enter, 0));
        assert!((*app).game_mode_unlocked.get());
        assert!((*app).game_mode_just_unlocked.get());
        assert!((&(*app).workspaces)[0].games_unlocked.get());
        assert!(!(&(*app).workspaces)[1].games_unlocked.get());
        assert_eq!((*app).sidebar_view.get(), SIDEBAR_GAMES);
        assert!(g::gtk_widget_get_visible((*app).help_window.ptr()) == 0);
        assert!(g::gtk_widget_get_visible((*app).left_vbox.ptr()) != 0);
        assert_eq!(g::gtk_notebook_get_current_page((*app).notebook.ptr().cast()), 0);
        assert_eq!(CHROME.get(), 2); // the view changed, the rows refreshed
        let sel = explorer_tree_get_selected((*app).tree.ptr().cast());
        assert!(!sel.is_null());
        assert_eq!(text((*sel).path), Some("game:pacman"));
        assert_eq!(text(app_notice_get(app_static(app), null_mut(), null_mut())), Some("★ Game Mode Unlocked! Select a game to play ★"));
        let focus = g::gtk_window_get_focus(w.win.cast());
        assert!(focus == (*app).tree_view.ptr() || g::gtk_widget_is_ancestor(focus, (*app).tree_view.ptr()) != 0);
        // Matched: the history starts again (the last key does not count twice)
        assert!(!help_key(app, gdk::GDK_KEY_Return, 0));
        // B A ending, keys of the keypad and vim
        games_init(app_static(app));
        assert!(!(*app).game_mode_unlocked.get());
        assert!(keys(app, &SEQ_BA));
        assert!((*app).game_mode_unlocked.get());
    }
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

fn launch_game(app: *mut AppData, id: Option<&str>) {
    if let Some(id) = id {
        games_launch(app_static(app), id.as_bytes());
    }
}

fn n_pages(nb: *mut GtkNotebook) -> c_int {
    // SAFETY: a notebook
    unsafe { g::gtk_notebook_get_n_pages(nb) }
}

fn launch() {
    if no_display() {
        return;
    }
    let w = world_init();
    let app = w.app;
    let nb = nb_of(&w);
    launch_game(app, None);
    launch_game(app, Some("game:unknown"));
    launch_game(app, Some("game_folder:cards"));
    assert_eq!(n_pages(nb), 2);
    launch_game(app, Some("game:chess"));
    launch_game(app, Some("game:cards_solitaire"));
    assert_eq!(n_pages(nb), 4);
    // SAFETY (the calls below): the world's AppData and widgets
    unsafe {
        assert_eq!(g::gtk_notebook_get_current_page(nb), 3);
        assert_eq!(page_id(&w, 2).as_deref(), Some("game:chess"));
        assert_eq!(tab_title(&w, 2), Some("Chess"));
        assert_eq!(tab_title(&w, 3), Some("Solitaire"));
        let chess = g::gtk_notebook_get_nth_page(nb, 2);
        assert!(!data(chess.cast(), c"is-game-tab").is_null());
        let page: gtk4::Widget = gtk4::glib::translate::from_glib_none(chess.cast::<g::GtkWidget>());
        let of = lookin::gtk_glue::rust_data::<_, lookin::core::app_types::App>(&page, "app-data");
        assert!(of.is_some_and(|a| std::ptr::eq(*a, app_static(app))));
        spin(30);
        let sol_area = data(g::gtk_notebook_get_nth_page(nb, 3).cast(), c"game-focus-widget");
        assert!(g::gtk_window_get_focus(w.win.cast()).cast() == sol_area);
        // Again: its tab shown, focused, no new tab
        launch_game(app, Some("game:chess"));
        assert_eq!(n_pages(nb), 4);
        assert_eq!(g::gtk_notebook_get_current_page(nb), 2);
        spin(30);
        assert!(g::gtk_window_get_focus(w.win.cast()).cast() == data(chess.cast(), c"game-focus-widget"));
        // Closing the tab shown: only a game's
        assert!(games_tab_close_shown(app_static(app)));
        assert_eq!(n_pages(nb), 3);
        assert_eq!(page_id(&w, 2).as_deref(), Some("game:cards_solitaire"));
        g::gtk_notebook_set_current_page(nb, 0);
        assert!(!games_tab_close_shown(app_static(app)));
        assert_eq!(n_pages(nb), 3);
        // By page; another widget: nothing
        let other = g::gtk_label_new(c"other".as_ptr());
        gobject::g_object_ref_sink(other.cast());
        games_close_tab(app_static(app), &from_glib_none::<_, gtk4::Widget>(other));
        assert_eq!(n_pages(nb), 3);
        gobject::g_object_unref(other.cast());
        games_close_tab(app_static(app), &from_glib_none::<_, gtk4::Widget>(g::gtk_notebook_get_nth_page(nb, 2)));
        assert_eq!(n_pages(nb), 2);
        // A middle click on the tab's header
        launch_game(app, Some("game:zork"));
        assert_eq!(tab_title(&w, 2), Some("Zork"));
        let header = g::gtk_notebook_get_tab_label(nb, g::gtk_notebook_get_nth_page(nb, 2));
        let list = g::gtk_widget_observe_controllers(header);
        assert_eq!(gio::g_list_model_get_n_items(list), 1);
        let click = gio::g_list_model_get_item(list, 0);
        assert_eq!(g::gtk_gesture_single_get_button(click.cast()), gdk::GDK_BUTTON_MIDDLE as c_uint);
        gobject::g_signal_emit_by_name(click.cast(), c"released".as_ptr(), 1 as c_int, 5.0f64, 5.0f64);
        gobject::g_object_unref(click.cast());
        gobject::g_object_unref(list.cast());
        assert_eq!(n_pages(nb), 2);
    }
    world_free(&w);
}

fn view() {
    if no_display() {
        return;
    }
    let w = world_init();
    let app = w.app;
    // SAFETY (the calls of the case): the world's AppData and widgets
    unsafe {
        let tree = (*app).tree.ptr();
        // Not in the Games view: nothing
        games_refresh(app_static(app));
        assert_eq!(n_children(explorer_tree_get_root(tree.cast())), 0);
        (*app).sidebar_view.set(SIDEBAR_GAMES);
        CHROME.set(0);
        games_refresh(app_static(app));
        assert_eq!(CHROME.get(), 1);
        let root = explorer_tree_get_root(tree.cast());
        assert_eq!(n_children(root), 7);
        assert_eq!(text((*explorer_tree_get_selected(tree.cast())).path), Some("game:pacman"));
        // The folder opened and closed by activation
        let folder = explorer_row_child(root, 5);
        assert!(explorer_tree_select(tree.cast(), folder) != 0);
        games_activate_selected(app_static(app));
        assert!(explorer_tree_is_expanded(tree.cast(), folder) != 0);
        games_activate_selected(app_static(app));
        assert!(explorer_tree_is_expanded(tree.cast(), folder) == 0);
        assert_eq!(n_pages(nb_of(&w)), 2);
        // A game in the folder: selected, kept by a refresh, launched
        games_activate_selected(app_static(app));
        assert!(explorer_tree_select(tree.cast(), explorer_row_child(folder, 2)) != 0);
        games_refresh(app_static(app));
        let sel = explorer_tree_get_selected(tree.cast());
        assert_eq!(text((*sel).path), Some("game:cards_memory"));
        games_activate_selected(app_static(app));
        assert_eq!(page_id(&w, 2).as_deref(), Some("game:cards_memory"));
        assert_eq!(tab_title(&w, 2), Some("Memory Match"));
    }
    world_free(&w);
}

fn ws(app: *mut AppData, i: usize) -> &'static VirtualLayout {
    &app_static(app).workspaces[i]
}

fn workspaces() {
    if no_display() {
        return;
    }
    let w = world_init();
    let app = w.app;
    let nb = nb_of(&w);
    launch_game(app, Some("game:chess"));
    launch_game(app, Some("game:zork"));
    // SAFETY (the calls of the case): the world's AppData and widgets
    unsafe {
        let header = g::gtk_notebook_get_tab_label(nb, g::gtk_notebook_get_nth_page(nb, 2));
        // Hidden: the game tabs kept with the workspace, in order
        games_workspace_hidden(app_static(app), ws(app, 0));
        assert_eq!(n_pages(nb), 2);
        let kept = (*ws(app, 0)).game_pages.snapshot();
        assert_eq!(kept.len(), 2);
        assert_eq!(id_of(kept[0].as_ptr().cast()).as_deref(), Some("game:chess"));
        assert_eq!(id_of(kept[1].as_ptr().cast()).as_deref(), Some("game:zork"));
        // Shown: back, with their headers
        games_workspace_shown(app_static(app), ws(app, 0));
        assert!((*ws(app, 0)).game_pages.is_empty());
        assert_eq!(n_pages(nb), 4);
        assert_eq!(page_id(&w, 2).as_deref(), Some("game:chess"));
        assert_eq!(page_id(&w, 3).as_deref(), Some("game:zork"));
        assert!(g::gtk_notebook_get_tab_label(nb, g::gtk_notebook_get_nth_page(nb, 2)) == header);
        games_workspace_shown(app_static(app), ws(app, 1));
        assert_eq!(n_pages(nb), 4);
        // Another workspace removed: the tabs shown stay
        games_workspace_removed(app_static(app), ws(app, 1));
        assert_eq!(n_pages(nb), 4);
        // The current one removed: its game tabs go
        games_workspace_removed(app_static(app), ws(app, 0));
        assert_eq!(n_pages(nb), 2);
        assert!((*ws(app, 0)).game_pages.is_empty());
    }
    world_free(&w);
}
