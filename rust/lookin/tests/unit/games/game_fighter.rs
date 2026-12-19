//! game_fighter: the tab built (title, labels, buttons, footer, the
//! drawing area to focus), the 33 ms tick (fired by the test: the clock and
//! the announcement, nothing while paused or unmapped), Ryu walking while a
//! key is held, a round fought to its end, the rematch button, the keys
//! left to others (Ctrl+Q, unknown keys) and Ctrl+W closing the tab. Needs
//! a display: skipped without one.

use crate::support::display::no_display;
use crate::support::game_tab::*;
use crate::support::{setenv, Suite};
use glib::gobject_ffi as gobject;
use gtk4::ffi as g;
use gtk4::gdk::ffi as gdk;
use lookin::games::game_fighter::game_fighter_create_tab;
use std::ptr::null_mut;

pub const SUITE: Suite = Suite {
    name: "game_fighter",
    display: true,
    cases: &[("built", built), ("tick", tick), ("walk", walk), ("round", round), ("keys", keys)],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

fn new_world() -> World {
    world_init_safe(game_fighter_create_tab, c"fighter-data")
}

fn srand(seed: u32) {
    // SAFETY: srand() of the C library, which the game's rand() follows
    unsafe { libc::srand(seed) };
}

fn built() {
    if no_display() {
        return;
    }
    let w = new_world();
    // SAFETY (the calls of the case): the tab's widgets
    unsafe {
        let header = g::gtk_widget_get_first_child(w.tab);
        assert_eq!(markup(g::gtk_widget_get_first_child(header)), "<b>STREET FIGHTER</b>");
        assert_eq!(label(w.score), "Round 1   Timer: 99   Rounds: 0 - 0");
        assert_eq!(label(w.status), "FIGHT!");
        let pause = g::gtk_widget_get_next_sibling(w.status);
        let rematch = g::gtk_widget_get_next_sibling(pause);
        assert_eq!(button_label(pause), "Pause (P)");
        assert_eq!(button_label(rematch), "Rematch (R)");
        assert!(g::gtk_widget_get_focusable(rematch) == 0);
        assert!(g::gtk_widget_get_focusable(w.area) != 0);
        let footer = g::gtk_widget_get_last_child(w.tab);
        assert!(label(footer).starts_with("← / →: Move/Block  |  ↑: Jump  |  ↓: Crouch"));
    }
    world_free(&w);
}

fn tick() {
    if no_display() {
        return;
    }
    let w = new_world();
    fire(&w, 1);
    assert_eq!(label(w.score), "Round 1   Timer: 98   Rounds: 0 - 0");
    assert_eq!(label(w.status), "FIGHT!");
    fire(&w, 43); // the announcement shown 45 ticks
    assert_eq!(label(w.status), "FIGHT!");
    fire(&w, 1);
    assert_eq!(label(w.status), "");
    assert_eq!(label(w.score), "Round 1   Timer: 97   Rounds: 0 - 0");
    // Paused: nothing
    assert!(press(&w, gdk::GDK_KEY_p, 0));
    spin(20);
    let before = render(w.area);
    fire(&w, 40);
    spin(20);
    let paused = render(w.area);
    assert_eq!(paused, before);
    assert_eq!(label(w.score), "Round 1   Timer: 97   Rounds: 0 - 0");
    assert!(press(&w, gdk::GDK_KEY_P, 0));
    // Unmapped: nothing
    // SAFETY: the tab
    unsafe { g::gtk_widget_set_visible(w.tab, 0) };
    spin(20);
    fire(&w, 40);
    // SAFETY: the tab
    unsafe { g::gtk_widget_set_visible(w.tab, 1) };
    spin(50);
    assert_eq!(label(w.score), "Round 1   Timer: 97   Rounds: 0 - 0");
    world_free(&w);
}

fn walk() {
    if no_display() {
        return;
    }
    let w = new_world();
    // From the same seed: idle, then walking right for 5 ticks
    srand(5);
    press(&w, gdk::GDK_KEY_R, 0);
    fire(&w, 5);
    spin(20);
    let idle = render(w.area);
    srand(5);
    press(&w, gdk::GDK_KEY_r, 0);
    assert!(press(&w, gdk::GDK_KEY_l, 0));
    fire(&w, 5);
    spin(20);
    let walked = render(w.area);
    assert_ne!(idle, walked);
    // Released: the same as walking 5 ticks then standing
    srand(5);
    press(&w, gdk::GDK_KEY_r, 0);
    press(&w, gdk::GDK_KEY_Right, 0);
    fire(&w, 5);
    release(&w, gdk::GDK_KEY_Right, 0);
    fire(&w, 3);
    spin(20);
    let stood = render(w.area);
    srand(5);
    press(&w, gdk::GDK_KEY_r, 0);
    press(&w, gdk::GDK_KEY_Right, 0);
    fire(&w, 8);
    spin(20);
    let held = render(w.area);
    assert_ne!(stood, held);
    world_free(&w);
}

fn round() {
    if no_display() {
        return;
    }
    let w = new_world();
    // Punches and kicks until the round is decided (by K.O. or on time)
    let mut over = false;
    let mut i = 0;
    while i < 3500 && !over {
        if i % 4 == 0 {
            press(&w, if i % 8 == 0 { gdk::GDK_KEY_a } else { gdk::GDK_KEY_s }, 0);
        }
        fire(&w, 1);
        over = label(w.status).ends_with("WINS!");
        i += 1;
    }
    assert!(over);
    let score = label(w.score);
    assert!(score.ends_with("Rounds: 1 - 0") || score.ends_with("Rounds: 0 - 1"));
    // 90 ticks later: round 2
    fire(&w, 95);
    assert!(label(w.score).starts_with("Round 2   Timer: 9"));
    // Rematch: round 1 again, the board focused
    // SAFETY: the window and the tab's rematch button
    unsafe {
        g::gtk_window_set_focus(w.win.cast(), null_mut());
        gobject::g_signal_emit_by_name(g::gtk_widget_get_last_child(g::gtk_widget_get_first_child(w.tab)).cast(), c"clicked".as_ptr());
    }
    fire(&w, 1);
    assert_eq!(label(w.score), "Round 1   Timer: 98   Rounds: 0 - 0");
    // SAFETY: the window
    assert!(unsafe { g::gtk_window_get_focus(w.win.cast()) } == w.area);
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
    assert!(!press(&w, gdk::GDK_KEY_space, 0));
    assert_eq!(closed(), 0);
    assert!(press(&w, gdk::GDK_KEY_w, gdk::GDK_CONTROL_MASK));
    assert_eq!(closed(), 1);
    assert!(press(&w, gdk::GDK_KEY_w, 0)); // W alone: the shoryuken
    assert_eq!(closed(), 1);
    world_free(&w);
}
