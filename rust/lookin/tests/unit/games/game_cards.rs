//! game_cards: the tab built on each game (title, game label, buttons,
//! footer, the drawing area to focus), the Switch button cycling the games,
//! Blackjack dealt and played by keys, the Solitaire stock drawn and
//! recycled, Memory cards flipped and reset (a card clicked twice not a
//! pair), the keys left to others (Ctrl+Q, unknown keys) and Ctrl+W
//! closing the tab. Needs a display: skipped without one.

use lookin::core::app_types::App;
use crate::support::display::{self, no_display};
use crate::support::game_tab::{button_label, closed, key_press, label, markup, on_close, render, set_closed, spin};
use crate::support::{setenv, Suite};
use glib::gobject_ffi as gobject;
use gtk4::ffi as g;
use gtk4::ffi::{GtkEventController, GtkGesture, GtkWidget};
use gtk4::gdk::ffi as gdk;
use gtk4::gio::ffi as gio;
use gtk4::prelude::*;
use lookin::core::app_events::{app_events_free, app_events_subscribe, APP_EVENT_CLOSE_TAB};
use lookin::games::game_cards::game_cards_create_tab;
use lookin::games::game_rand::game_srand;
use std::ffi::{c_int, c_uint};
use std::ptr::null_mut;

pub const SUITE: Suite = Suite {
    name: "game_cards",
    display: true,
    cases: &[
        ("built", built),
        ("switch", switch),
        ("blackjack", blackjack),
        ("solitaire", solitaire),
        ("memory", memory),
        ("memory_same_card", memory_same_card),
        ("keys", keys),
    ],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

struct World {
    app: App,
    win: *mut GtkWidget,
    tab: *mut GtkWidget,
    area: *mut GtkWidget,
    label: *mut GtkWidget,
    keys: *mut GtkEventController,
    click: *mut GtkGesture,
}

fn world_init(game: Option<&str>) -> World {
    // SAFETY: a zeroed AppData (as g_new0); GTK initialized; the tab's
    // widgets and controllers
    unsafe {
        let app = crate::support::app::app_new();
        app_events_subscribe(app, APP_EVENT_CLOSE_TAB, Some(on_close));
        game_srand(11);
        let tab = game_cards_create_tab(app, game);
        let area = gobject::g_object_get_data(tab.cast(), c"game-focus-widget".as_ptr()) as *mut GtkWidget;
        let label = g::gtk_widget_get_next_sibling(g::gtk_widget_get_first_child(g::gtk_widget_get_first_child(tab)));
        let (mut keys, mut click) = (null_mut(), null_mut());
        let list = g::gtk_widget_observe_controllers(area);
        for i in 0..gio::g_list_model_get_n_items(list) {
            let c = gio::g_list_model_get_item(list, i);
            if gobject::g_type_check_instance_is_a(c.cast(), g::gtk_event_controller_key_get_type()) != 0 {
                keys = c.cast();
            }
            if gobject::g_type_check_instance_is_a(c.cast(), g::gtk_gesture_click_get_type()) != 0 {
                click = c.cast();
            }
            gobject::g_object_unref(c.cast());
        }
        gobject::g_object_unref(list.cast());
        g::gtk_widget_set_size_request(tab, 800, 600);
        let win = display::window(tab);
        World { app, win, tab, area, label, keys, click }
    }
}

fn world_free(w: &World) {
    // SAFETY: the world's window and AppData, not used after
    unsafe { g::gtk_window_destroy(w.win.cast()) };
    spin(30);
    app_events_free(w.app);
}

fn press(w: &World, keyval: c_int, state: c_uint) -> bool {
    key_press(w.keys, keyval, state)
}

fn click(w: &World, n: c_int, x: f64, y: f64) {
    // SAFETY: the area's click gesture; pressed takes (gint, gdouble, gdouble)
    unsafe { gobject::g_signal_emit_by_name(w.click.cast(), c"pressed".as_ptr(), n, x, y) };
}

fn unfocus(w: &World) {
    // SAFETY: the world's window
    unsafe { g::gtk_window_set_focus(w.win.cast(), null_mut()) };
}

fn focused(w: &World) -> bool {
    // SAFETY: the world's window
    unsafe { g::gtk_window_get_focus(w.win.cast()) == w.area }
}

fn built() {
    if no_display() {
        return;
    }
    let cases: [(Option<&str>, &str); 5] = [
        (Some("blackjack"), "Game: Blackjack (21)"),
        (Some("solitaire"), "Game: Klondike Solitaire"),
        (Some("memory"), "Game: Memory Match"),
        (Some("poker"), "Game: Blackjack (21)"),
        (None, "Game: Blackjack (21)"),
    ];
    for (game, want) in cases {
        let w = world_init(game);
        // SAFETY: the tab's widgets
        unsafe {
            let title = g::gtk_widget_get_first_child(g::gtk_widget_get_first_child(w.tab));
            assert_eq!(markup(title), "<b>CARD GAMES</b>");
            assert!(g::gtk_label_get_use_markup(title.cast()) != 0);
            assert_eq!(label(w.label), want);
            assert!(g::gtk_widget_get_hexpand(w.label) != 0);
            let restart = g::gtk_widget_get_next_sibling(w.label);
            let sw = g::gtk_widget_get_next_sibling(restart);
            let new_game = g::gtk_widget_get_next_sibling(sw);
            assert_eq!(button_label(restart), "Restart");
            assert_eq!(g::gtk_widget_get_visible(restart) != 0, game == Some("solitaire"));
            assert_eq!(button_label(sw), "Switch Card Game");
            assert_eq!(button_label(new_game), "New Game (R)");
            assert!(g::gtk_widget_get_focusable(sw) == 0);
            assert!(g::gtk_widget_get_focusable(w.area) != 0);
            let footer = g::gtk_widget_get_last_child(w.tab);
            assert_eq!(
                label(footer),
                "Blackjack: D: Deal, H: Hit, S: Stand  |  Solitaire & Memory: Click cards to play  |  R: Reset"
            );
        }
        world_free(&w);
    }
}

/// The Restart and Switch buttons
fn buttons(w: &World) -> (gtk4::Button, gtk4::Button) {
    // SAFETY: the label of the tab's header, live
    let label: gtk4::Widget = unsafe { gtk4::glib::translate::from_glib_none(w.label) };
    let next = |w: &gtk4::Widget| w.next_sibling().and_downcast::<gtk4::Button>().expect("a button");
    let restart = next(&label);
    let switch = next(restart.upcast_ref());
    (restart, switch)
}

fn switch() {
    if no_display() {
        return;
    }
    let w = world_init(Some("solitaire"));
    let (restart, sw) = buttons(&w);
    let sol = render(w.area);
    unfocus(&w);
    sw.emit_clicked();
    assert_eq!(label(w.label), "Game: Memory Match");
    assert!(!restart.get_visible());
    assert!(focused(&w));
    sw.emit_clicked();
    assert_eq!(label(w.label), "Game: Blackjack (21)");
    sw.emit_clicked();
    assert_eq!(label(w.label), "Game: Klondike Solitaire");
    assert!(restart.get_visible());
    spin(20);
    let again = render(w.area);
    assert_eq!(sol, again); // the game kept
    world_free(&w);
}

fn blackjack() {
    if no_display() {
        return;
    }
    let w = world_init(Some("blackjack"));
    let start = render(w.area);
    // No round: hit and stand do nothing
    assert!(press(&w, gdk::GDK_KEY_h, 0));
    assert!(press(&w, gdk::GDK_KEY_S, 0));
    spin(20);
    let idle = render(w.area);
    assert_eq!(idle, start);
    // Dealt: cards on the table
    assert!(press(&w, gdk::GDK_KEY_D, 0));
    spin(20);
    let dealt = render(w.area);
    assert_ne!(dealt, start);
    // Played out by the dealer: the round over, hit does nothing
    assert!(press(&w, gdk::GDK_KEY_s, 0));
    spin(20);
    let stood = render(w.area);
    assert_ne!(stood, dealt);
    assert!(press(&w, gdk::GDK_KEY_H, 0));
    spin(20);
    let after = render(w.area);
    assert_eq!(after, stood);
    // The actions bar takes clicks: deal at its left
    click(&w, 1, 20.0, 380.0);
    spin(20);
    let clicked = render(w.area);
    assert_ne!(clicked, after);
    // Reset: the status changes, the cards stay
    assert!(press(&w, gdk::GDK_KEY_r, 0));
    spin(20);
    let reset = render(w.area);
    assert_ne!(reset, clicked);
    world_free(&w);
}

fn solitaire() {
    if no_display() {
        return;
    }
    let w = world_init(Some("solitaire"));
    let start = render(w.area);
    // The keys of Blackjack are consumed and do nothing here
    assert!(press(&w, gdk::GDK_KEY_d, 0));
    spin(20);
    let same = render(w.area);
    assert_eq!(same, start);
    unfocus(&w);
    click(&w, 1, 50.0, 50.0);
    assert!(focused(&w));
    spin(20);
    let drawn = render(w.area);
    assert_ne!(drawn, start);
    // The 24 cards of the stock drawn, then the waste recycled
    for _ in 1..24 {
        click(&w, 1, 50.0, 50.0);
    }
    spin(20);
    let empty = render(w.area);
    assert_ne!(empty, drawn);
    click(&w, 1, 50.0, 50.0);
    spin(20);
    let recycled = render(w.area);
    assert_eq!(recycled, start);
    // Restart: the same deal, from its start; New Game: another one
    let (restart, _) = buttons(&w);
    for _ in 0..5 {
        click(&w, 1, 50.0, 50.0);
    }
    spin(20);
    assert_ne!(render(w.area), start);
    unfocus(&w);
    restart.emit_clicked();
    assert!(focused(&w));
    spin(20);
    assert_eq!(render(w.area), start);
    assert!(press(&w, gdk::GDK_KEY_r, 0));
    spin(20);
    let other = render(w.area);
    assert_ne!(other, start);
    click(&w, 1, 50.0, 50.0);
    restart.emit_clicked();
    spin(20);
    assert_eq!(render(w.area), other);
    world_free(&w);
}

fn width(w: *mut GtkWidget) -> f64 {
    // SAFETY: a live widget
    unsafe { g::gtk_widget_get_width(w) as f64 }
}

fn memory() {
    if no_display() {
        return;
    }
    let w = world_init(Some("memory"));
    let start = render(w.area); // (once the area has its size)
    let ox = (width(w.area) - 4.0 * 90.0) * 0.5;
    click(&w, 1, ox + 10.0, 60.0);
    spin(20);
    let one = render(w.area);
    assert_ne!(one, start);
    click(&w, 1, ox + 10.0, 60.0); // the same card: nothing
    click(&w, 1, ox - 20.0, 60.0); // beside the grid: nothing
    spin(20);
    let same = render(w.area);
    assert_eq!(same, one);
    click(&w, 1, ox + 100.0, 60.0);
    spin(20);
    let two = render(w.area);
    assert_ne!(two, one);
    // Reset: all face down again
    assert!(press(&w, gdk::GDK_KEY_R, 0));
    spin(20);
    let reset = render(w.area);
    assert_eq!(reset, start);
    world_free(&w);
}

/// Cards a, b, c of the grid clicked (the same deal each time), the first
/// one twice when twice is set: its render
fn memory_after(twice: bool, a: i32, b: i32, c: i32) -> String {
    let w = world_init(Some("memory"));
    let _start = render(w.area);
    let ox = (width(w.area) - 4.0 * 90.0) * 0.5;
    let cards = [a, a, b, c];
    for (i, card) in cards.iter().enumerate() {
        if i == 1 && !twice {
            continue;
        }
        click(&w, 1, ox + ((card % 4) * 90 + 30) as f64, (50 + (card / 4) * 115 + 50) as f64);
    }
    spin(20);
    let shown = render(w.area);
    world_free(&w);
    shown
}

fn memory_same_card() {
    if no_display() {
        return;
    }
    // A card clicked twice is not a pair with itself: as clicked once
    for k in 0..3 {
        let once = memory_after(false, k, 5 + k, 10 + k);
        let twice = memory_after(true, k, 5 + k, 10 + k);
        assert_eq!(once, twice);
    }
}

fn keys() {
    if no_display() {
        return;
    }
    let w = world_init(Some("blackjack"));
    set_closed(0);
    assert!(!press(&w, gdk::GDK_KEY_q, gdk::GDK_CONTROL_MASK));
    assert!(!press(&w, gdk::GDK_KEY_Q, gdk::GDK_CONTROL_MASK));
    assert!(!press(&w, gdk::GDK_KEY_x, 0));
    assert!(!press(&w, gdk::GDK_KEY_space, 0));
    assert_eq!(closed(), 0);
    assert!(press(&w, gdk::GDK_KEY_w, gdk::GDK_CONTROL_MASK));
    assert_eq!(closed(), 1);
    world_free(&w);
}
