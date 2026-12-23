//! game_belote: the tab built, whole deals up to the end of a game played by
//! keys, a card played by a click, the keys left to others and Ctrl+W. Needs
//! a display: skipped without one.

use crate::support::display::no_display;
use crate::support::game_tab::{closed, key_press, on_close, render, set_closed, spin};
use crate::support::{setenv, wait_for, Suite};
use gtk4::gdk::ffi as gdk;
use gtk4::glib::translate::ToGlibPtr;
use gtk4::prelude::*;
use lookin::core::app_events::{app_events_free, app_events_subscribe, APP_EVENT_CLOSE_TAB};
use lookin::core::app_types::App;
use lookin::games::game_belote::game_belote_create_tab;
use lookin::games::game_rand::game_srand;
use std::ffi::c_int;
use std::time::Duration;

pub const SUITE: Suite = Suite {
    name: "game_belote",
    display: true,
    cases: &[("built", built), ("game", game), ("clicks", clicks), ("keys", keys)],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

struct World {
    app: App,
    win: gtk4::Window,
    area: gtk4::Widget,
    status: gtk4::Label,
    bar: gtk4::Widget,
    keys: gtk4::EventControllerKey,
    click: gtk4::GestureClick,
}

fn world_init() -> World {
    let app = crate::support::app::app_new();
    app_events_subscribe(app, APP_EVENT_CLOSE_TAB, Some(on_close));
    game_srand(11);
    let page = game_belote_create_tab(app);
    page.set_size_request(800, 600);
    let win = gtk4::Window::new();
    win.set_child(Some(&page));
    win.present();
    assert!(wait_for(Duration::from_secs(2), || page.is_mapped()));
    let header = page.first_child().expect("the header");
    let area = header.next_sibling().expect("the table");
    let status = header.first_child().and_then(|t| t.next_sibling()).and_downcast::<gtk4::Label>().expect("the status");
    let bar = area.next_sibling().expect("the buttons");
    let controllers: Vec<_> = area.observe_controllers().iter::<gtk4::glib::Object>().flatten().collect();
    let keys = controllers.iter().find_map(|c| c.clone().downcast().ok()).expect("the keys");
    let click = controllers.iter().find_map(|c| c.clone().downcast().ok()).expect("the clicks");
    World { app, win, area, status, bar, keys, click }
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
fn play_deal(w: &World) {
    for _ in 0..600 {
        match buttons(w).first().map(String::as_str) {
            Some("1: Pass") => {
                press(w, gdk::GDK_KEY_2, 0);
            }
            Some(_) => return,
            None => {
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
    let w = world_init();
    assert!(w.status.text().starts_with("You and Bruno 0  |  Alice and Clara 0  |  "), "{}", w.status.text());
    assert!(w.status.text().ends_with(" dealt"));
    until_buttons(&w);
    assert_eq!(buttons(&w)[0], "1: Pass");
    assert!(buttons(&w)[1].starts_with("2: Take "));
    world_free(w);
}

fn game() {
    if no_display() {
        return;
    }
    let w = world_init();
    let mut deals = 0;
    loop {
        play_deal(&w);
        deals += 1;
        assert!(deals < 60, "the game does not end");
        let end = shown(&w);
        let over = buttons(&w) == ["1: New Game"];
        assert!(over || buttons(&w) == ["1: Next Deal"]);
        assert!(press(&w, gdk::GDK_KEY_Return, 0));
        assert_ne!(shown(&w), end);
        if over {
            break;
        }
    }
    assert!(deals > 3);
    assert!(w.status.text().starts_with("You and Bruno 0  |  Alice and Clara 0  |  "), "{}", w.status.text());
    world_free(w);
}

fn clicks() {
    if no_display() {
        return;
    }
    let w = world_init();
    until_buttons(&w);
    press(&w, gdk::GDK_KEY_2, 0);
    // The table clicked: the others do not wait, until it is my turn
    for _ in 0..4 {
        let before = shown(&w);
        click(&w, 400.0, 100.0);
        if shown(&w) == before {
            break;
        }
    }
    let before = shown(&w);
    let y = f64::from(w.area.height()) - 20.0;
    let mut x = 20.0;
    while shown(&w) == before {
        assert!(x < 800.0, "no card to play");
        click(&w, x, y);
        x += 20.0;
    }
    world_free(w);
}

fn keys() {
    if no_display() {
        return;
    }
    let w = world_init();
    set_closed(0);
    assert!(!press(&w, gdk::GDK_KEY_q, gdk::GDK_CONTROL_MASK));
    assert!(!press(&w, gdk::GDK_KEY_x, 0));
    assert!(!press(&w, gdk::GDK_KEY_1, gdk::GDK_ALT_MASK));
    assert_eq!(closed(), 0);
    assert!(press(&w, gdk::GDK_KEY_w, gdk::GDK_CONTROL_MASK));
    assert_eq!(closed(), 1);
    // A new game while the others wait to play
    assert!(press(&w, gdk::GDK_KEY_r, 0));
    assert!(w.status.text().ends_with(" dealt"));
    world_free(w);
}
