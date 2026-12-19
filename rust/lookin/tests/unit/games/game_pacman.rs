//! game_pacman: the tab built (title, labels, buttons, footer, the drawing
//! area to focus), the 33 ms tick (fired by the test: nothing while paused
//! or unmapped), Pac-Man steered into the pellets (scores of 10), the
//! ghosts catching him (lives lost, the game over), restart by key and
//! button, the keys left to others (Ctrl+Q, unknown keys) and Ctrl+W
//! closing the tab. Needs a display: skipped without one.

use crate::support::display::no_display;
use crate::support::game_tab::*;
use crate::support::{setenv, Suite};
use glib::gobject_ffi as gobject;
use gtk4::ffi as g;
use gtk4::gdk::ffi as gdk;
use lookin::games::game_pacman::game_pacman_create_tab;
use std::ptr::null_mut;

pub const SUITE: Suite = Suite {
    name: "game_pacman",
    display: true,
    cases: &[("built", built), ("tick", tick), ("eat", eat), ("keys", keys)],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

fn new_world() -> World {
    world_init_safe(game_pacman_create_tab, c"pac-data")
}

/// atoi()
fn atoi(s: &str) -> i32 {
    let n: String = s.chars().take_while(|c| c.is_ascii_digit()).collect();
    n.parse().unwrap_or(0)
}

fn lives_of(w: &World) -> i32 {
    let text = label(w.score);
    let at = text.find("Lives: ");
    assert!(at.is_some());
    atoi(&text[at.unwrap() + 7..])
}

fn score_of(w: &World) -> i32 {
    let text = label(w.score);
    assert!(text.starts_with("Score: "));
    atoi(&text[7..])
}

fn built() {
    if no_display() {
        return;
    }
    let w = new_world();
    // SAFETY (the calls of the case): the tab's widgets
    unsafe {
        let header = g::gtk_widget_get_first_child(w.tab);
        let title = g::gtk_widget_get_first_child(header);
        assert_eq!(markup(title), "<b>PAC-MAN</b>");
        assert_eq!(label(w.score), "Score: 0   High: 1000   Lives: 3");
        assert_eq!(label(w.status), "");
        let pause = g::gtk_widget_get_next_sibling(w.status);
        let restart = g::gtk_widget_get_next_sibling(pause);
        assert_eq!(button_label(pause), "Pause (P)");
        assert_eq!(button_label(restart), "Restart (R)");
        assert!(g::gtk_widget_get_focusable(pause) == 0);
        assert!(g::gtk_widget_get_focusable(w.area) != 0);
        let footer = g::gtk_widget_get_last_child(w.tab);
        assert_eq!(label(footer), "Controls: Arrow Keys / WASD to Move  |  P: Pause  |  R: Restart  |  Ctrl+W: Close Tab");
    }
    world_free(&w);
}

fn tick() {
    if no_display() {
        return;
    }
    let w = new_world();
    let before = render(w.area);
    fire(&w, 1);
    spin(20);
    let after = render(w.area);
    assert_ne!(before, after); // the ghosts and the mouth moved
    assert!(press(&w, gdk::GDK_KEY_space, 0)); // pause
    fire(&w, 3);
    spin(20);
    let paused = render(w.area);
    assert_eq!(paused, after);
    assert!(press(&w, gdk::GDK_KEY_P, 0));
    // SAFETY: the tab
    unsafe { g::gtk_widget_set_visible(w.tab, 0) };
    spin(20);
    fire(&w, 3);
    // SAFETY: the tab
    unsafe { g::gtk_widget_set_visible(w.tab, 1) };
    spin(50);
    let shown = render(w.area);
    assert_eq!(shown, paused);
    world_free(&w);
}

fn eat() {
    if no_display() {
        return;
    }
    let w = new_world();
    // From (9, 15) to the right: pellets at 10 points each
    assert!(press(&w, gdk::GDK_KEY_d, 0));
    fire(&w, 30);
    // 4.8 cells in 30 ticks: the pellets of (10, 15) to (14, 15)
    assert_eq!(score_of(&w), 50);
    assert_eq!(lives_of(&w), 3);
    // Standing still: the ghosts come, lives go, then the game
    assert!(press(&w, gdk::GDK_KEY_Up, 0));
    let mut i = 0;
    while i < 5000 && lives_of(&w) > 0 {
        fire(&w, 1);
        i += 1;
    }
    assert_eq!(lives_of(&w), 0);
    assert_eq!(label(w.status), "GAME OVER - Press R to Restart");
    // R: a new game at the next tick
    assert!(press(&w, gdk::GDK_KEY_r, 0));
    fire(&w, 1);
    assert_eq!(lives_of(&w), 3);
    assert_eq!(score_of(&w), 0);
    assert_eq!(label(w.status), "");
    // The button too, focusing the board
    // SAFETY: the window and the tab's restart button
    unsafe {
        g::gtk_window_set_focus(w.win.cast(), null_mut());
        gobject::g_signal_emit_by_name(g::gtk_widget_get_last_child(g::gtk_widget_get_first_child(w.tab)).cast(), c"clicked".as_ptr());
        assert!(g::gtk_window_get_focus(w.win.cast()) == w.area);
    }
    world_free(&w);
}

fn keys() {
    if no_display() {
        return;
    }
    let w = new_world();
    set_closed(0);
    assert!(!press(&w, gdk::GDK_KEY_q, gdk::GDK_CONTROL_MASK));
    assert!(!press(&w, gdk::GDK_KEY_x, 0));
    assert!(!press(&w, gdk::GDK_KEY_Escape, 0));
    assert_eq!(closed(), 0);
    assert!(press(&w, gdk::GDK_KEY_W, gdk::GDK_CONTROL_MASK));
    assert_eq!(closed(), 1);
    world_free(&w);
}
