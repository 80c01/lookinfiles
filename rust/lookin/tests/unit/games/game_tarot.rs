//! game_tarot: the tab built with the players of the settings, whole deals
//! played by keys and clicks at 3, 4 and 5, the number of players kept, the
//! keys left to others and Ctrl+W. Needs a display: skipped without one.

use crate::support::display::no_display;
use crate::support::game_tab::{closed, key_press, on_close, render, set_closed, spin};
use crate::support::{setenv, tmp_dir, wait_for, Suite};
use gtk4::gdk::ffi as gdk;
use gtk4::glib::translate::ToGlibPtr;
use gtk4::prelude::*;
use lookin::core::app_events::{app_events_free, app_events_subscribe, APP_EVENT_CLOSE_TAB};
use lookin::core::app_types::App;
use lookin::core::settings_store::{settings_store_load, settings_store_path};
use lookin::games::game_rand::game_srand;
use lookin::games::game_tarot::game_tarot_create_tab;
use std::ffi::c_int;
use std::time::Duration;

pub const SUITE: Suite = Suite {
    name: "game_tarot",
    display: true,
    cases: &[("built", built), ("deals", deals), ("clicks", clicks), ("players_kept", players_kept), ("keys", keys)],
    init: Some(init),
    fini: Some(fini),
    ..Suite::BASE
};

thread_local! {
    static CONFIG: std::cell::RefCell<std::path::PathBuf> = std::cell::RefCell::default();
}

fn init() {
    setenv("LANGUAGE", "C");
    let dir = tmp_dir("test_game_tarot-XXXXXX");
    setenv("XDG_CONFIG_HOME", dir.to_str().expect("UTF-8"));
    CONFIG.set(dir);
}

fn fini() {
    let _ = std::fs::remove_dir_all(CONFIG.take());
}

struct World {
    app: App,
    win: gtk4::Window,
    area: gtk4::Widget,
    status: gtk4::Label,
    choice: gtk4::DropDown,
    bar: gtk4::Widget,
    keys: gtk4::EventControllerKey,
    click: gtk4::GestureClick,
}

fn world_init(players: c_int) -> World {
    let app = crate::support::app::app_new();
    app_events_subscribe(app, APP_EVENT_CLOSE_TAB, Some(on_close));
    app.settings_update(|s| s.tarot_players = players);
    game_srand(11);
    let page = game_tarot_create_tab(app);
    page.set_size_request(800, 600);
    let win = gtk4::Window::new();
    win.set_child(Some(&page));
    win.present();
    assert!(wait_for(Duration::from_secs(2), || page.is_mapped()));
    let header = page.first_child().expect("the header");
    let area = header.next_sibling().expect("the table");
    let status = header.first_child().and_then(|t| t.next_sibling()).and_downcast::<gtk4::Label>().expect("the status");
    let choice = status.next_sibling().and_downcast::<gtk4::DropDown>().expect("the players");
    let bar = area.next_sibling().expect("the buttons");
    let controllers: Vec<_> = area.observe_controllers().iter::<gtk4::glib::Object>().flatten().collect();
    let keys = controllers.iter().find_map(|c| c.clone().downcast().ok()).expect("the keys");
    let click = controllers.iter().find_map(|c| c.clone().downcast().ok()).expect("the clicks");
    World { app, win, area, status, choice, bar, keys, click }
}

fn world_free(w: World) {
    w.win.destroy();
    spin(30);
    app_events_free(w.app);
}

fn press(w: &World, key: c_int, state: u32) -> bool {
    key_press(w.keys.upcast_ref::<gtk4::EventController>().to_glib_none().0, key, state)
}

fn click(w: &World, x: f64, y: f64) {
    w.click.emit_by_name::<()>("pressed", &[&1i32, &x, &y]);
}

fn buttons(w: &World) -> Vec<String> {
    let mut labels = Vec::new();
    let mut child = w.bar.first_child();
    while let Some(b) = child {
        labels.push(b.downcast_ref::<gtk4::Button>().and_then(|b| b.label()).expect("a button").to_string());
        child = b.next_sibling();
    }
    labels
}

fn shown(w: &World) -> String {
    spin(20);
    render(w.area.to_glib_none().0)
}

/// Enter until the user is asked something with buttons
fn until_buttons(w: &World) {
    for _ in 0..200 {
        if !buttons(w).is_empty() {
            return;
        }
        press(w, gdk::GDK_KEY_Return, 0);
    }
    panic!("no button: {}", w.status.text());
}

/// The deal played to its end by keys, taking when it is possible
fn play_deal(w: &World) -> bool {
    let mut took = false;
    for _ in 0..3000 {
        match buttons(w).first().map(String::as_str) {
            Some("1: Next Deal") => return took,
            Some("1: Pass") => {
                // Small when nobody has bid, else pass
                press(w, gdk::GDK_KEY_2, 0);
                if buttons(w).first().is_some_and(|b| b == "1: Pass") {
                    press(w, gdk::GDK_KEY_1, 0);
                }
            }
            Some(b) if b.starts_with("1: Call") => {
                press(w, gdk::GDK_KEY_1, 0);
            }
            Some(b) if b.starts_with("1: Set Aside") => {
                took = true;
                press(w, gdk::GDK_KEY_1, 0);
                if buttons(w).first().is_some_and(|b| b.starts_with("1: Set Aside")) {
                    press(w, gdk::GDK_KEY_Right, 0);
                    press(w, gdk::GDK_KEY_Return, 0);
                }
            }
            Some(b) if b.starts_with("1: Show") => {
                press(w, gdk::GDK_KEY_1, 0);
            }
            _ => {
                press(w, gdk::GDK_KEY_Return, 0);
                press(w, gdk::GDK_KEY_Right, 0);
            }
        }
    }
    panic!("the deal does not end: {}", w.status.text());
}

fn built() {
    if no_display() {
        return;
    }
    for (players, index) in [(3, 0), (4, 1), (5, 2), (0, 0), (9, 2)] {
        let w = world_init(players);
        assert_eq!(w.choice.selected(), index);
        assert!(w.status.text().ends_with(" dealt"), "{}", w.status.text());
        until_buttons(&w);
        assert_eq!(buttons(&w).len(), 5);
        assert_eq!(buttons(&w)[4], "5: Guard Against");
        world_free(w);
    }
}

fn deals() {
    if no_display() {
        return;
    }
    for players in 3..=5 {
        let w = world_init(players);
        let mut took = 0;
        for _ in 0..8 {
            took += i32::from(play_deal(&w));
            let end = shown(&w);
            assert!(press(&w, gdk::GDK_KEY_Return, 0));
            assert_ne!(shown(&w), end);
        }
        assert!(took > 0, "{players} players");
        world_free(w);
    }
}

fn clicks() {
    if no_display() {
        return;
    }
    let w = world_init(4);
    // The table clicked: the others do not wait
    for _ in 0..4 {
        if buttons(&w).is_empty() {
            click(&w, 400.0, 100.0);
        }
    }
    until_buttons(&w);
    // Take, then set a card aside with a click
    for _ in 0..40 {
        if buttons(&w)[0].starts_with("1: Set Aside") {
            break;
        }
        if buttons(&w)[0] == "1: Pass" {
            press(&w, gdk::GDK_KEY_4, 0);
        }
        if buttons(&w).is_empty() || !buttons(&w)[0].starts_with("1: Set") {
            press(&w, gdk::GDK_KEY_R, 0);
            until_buttons(&w);
            press(&w, gdk::GDK_KEY_3, 0);
            until_buttons(&w);
        }
    }
    assert_eq!(buttons(&w), ["1: Set Aside (0/6)"]);
    let before = shown(&w);
    let y = f64::from(w.area.height()) - 20.0;
    let mut x = 20.0;
    while buttons(&w) == ["1: Set Aside (0/6)"] {
        assert!(x < 800.0, "no card to set aside");
        click(&w, x, y);
        if buttons(&w) == ["1: Set Aside (0/6)"] {
            x += 10.0;
        }
    }
    assert_eq!(buttons(&w), ["1: Set Aside (1/6)"]);
    assert_ne!(shown(&w), before);
    // Clicked again: taken back
    click(&w, x, y);
    assert_eq!(buttons(&w), ["1: Set Aside (0/6)"]);
    world_free(w);
}

fn players_kept() {
    if no_display() {
        return;
    }
    let w = world_init(4);
    let four = shown(&w);
    w.choice.set_selected(2);
    assert_ne!(shown(&w), four);
    assert_eq!(w.app.settings.get().tarot_players, 5);
    assert_eq!(settings_store_load(&settings_store_path()).tarot_players, 5);
    world_free(w);
}

fn keys() {
    if no_display() {
        return;
    }
    let w = world_init(3);
    set_closed(0);
    assert!(!press(&w, gdk::GDK_KEY_q, gdk::GDK_CONTROL_MASK));
    assert!(!press(&w, gdk::GDK_KEY_x, 0));
    assert!(!press(&w, gdk::GDK_KEY_1, gdk::GDK_ALT_MASK));
    assert_eq!(closed(), 0);
    assert!(press(&w, gdk::GDK_KEY_w, gdk::GDK_CONTROL_MASK));
    assert_eq!(closed(), 1);
    // The others play by themselves too
    for _ in 0..60 {
        if !buttons(&w).is_empty() {
            break;
        }
        spin(100);
    }
    assert_eq!(buttons(&w)[0], "1: Pass");
    world_free(w);
}
