//! game_space: the tab built (title, labels, buttons, footer, the drawing
//! area to focus), the 33 ms tick (fired by the test: nothing while paused
//! or unmapped), the ship steered while a key is held, lasers fired scoring
//! on the fleet, restart, the keys left to others (Ctrl+Q, unknown keys)
//! and Ctrl+W closing the tab. Needs a display: skipped without one.

use crate::support::display::no_display;
use crate::support::game_tab::*;
use crate::support::{setenv, Suite};
use glib::gobject_ffi as gobject;
use gtk4::ffi as g;
use gtk4::gdk::ffi as gdk;
use lookin::games::game_space::game_space_create_tab;
use std::ptr::null_mut;

pub const SUITE: Suite = Suite {
    name: "game_space",
    display: true,
    cases: &[("built", built), ("tick", tick), ("steer", steer), ("fire", fire_case), ("keys", keys)],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

fn new_world() -> World {
    world_init_safe(game_space_create_tab, c"space-data")
}

fn srand(seed: u32) {
    // SAFETY: srand() of the C library, which the game's rand() follows
    unsafe { libc::srand(seed) };
}

/// atoi()
fn atoi(s: &str) -> i32 {
    let n: String = s.chars().take_while(|c| c.is_ascii_digit()).collect();
    n.parse().unwrap_or(0)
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
        assert_eq!(markup(title), "<b>SPACE COMMANDER</b>");
        assert!(g::gtk_label_get_use_markup(title.cast()) != 0);
        assert_eq!(label(w.score), "Score: 0   High: 3000   Lives: 3   Wave: 1");
        assert_eq!(label(w.status), "");
        let pause = g::gtk_widget_get_next_sibling(w.status);
        let restart = g::gtk_widget_get_next_sibling(pause);
        assert_eq!(button_label(pause), "Pause (P)");
        assert_eq!(button_label(restart), "Restart (R)");
        assert!(g::gtk_widget_get_focusable(restart) == 0);
        assert!(gobject::g_type_check_instance_is_a(w.area.cast(), g::gtk_drawing_area_get_type()) != 0);
        assert!(g::gtk_widget_get_focusable(w.area) != 0);
        let footer = g::gtk_widget_get_last_child(w.tab);
        assert_eq!(label(footer), "← / →: Steer Ship  |  Space: Fire Lasers  |  P: Pause  |  R: Restart  |  Ctrl+W: Close Tab");
        assert_eq!(g::gtk_widget_get_margin_bottom(footer), 6);
    }
    world_free(&w);
}

fn set_visible(w: &World, shown: bool) {
    // SAFETY: the tab
    unsafe { g::gtk_widget_set_visible(w.tab, shown as i32) };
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
    assert_ne!(before, after); // the fleet and the stars moved
    // Paused: no change, the status says so at no tick
    assert!(press(&w, gdk::GDK_KEY_P, 0));
    fire(&w, 3);
    spin(20);
    let paused = render(w.area);
    assert_eq!(paused, after);
    assert!(press(&w, gdk::GDK_KEY_p, 0));
    // Unmapped: no tick
    set_visible(&w, false);
    spin(20);
    fire(&w, 3);
    set_visible(&w, true);
    spin(50);
    let shown = render(w.area);
    assert_eq!(shown, paused);
    world_free(&w);
}

fn steer() {
    if no_display() {
        return;
    }
    let w = new_world();
    // Two runs from the same seed: one held to the left, one not
    assert!(press(&w, gdk::GDK_KEY_a, 0));
    srand(3);
    press(&w, gdk::GDK_KEY_r, 0); // restart: the keys released
    srand(3);
    press(&w, gdk::GDK_KEY_R, 0);
    fire(&w, 10);
    spin(20);
    let still = render(w.area);
    srand(3);
    press(&w, gdk::GDK_KEY_R, 0);
    assert!(press(&w, gdk::GDK_KEY_Left, 0));
    fire(&w, 10);
    spin(20);
    let steered = render(w.area);
    assert_ne!(still, steered);
    // Right held for 10 ticks, then released: no more moves
    release(&w, gdk::GDK_KEY_h, 0);
    release(&w, gdk::GDK_KEY_space, 0);
    srand(3);
    press(&w, gdk::GDK_KEY_R, 0);
    press(&w, gdk::GDK_KEY_D, 0);
    fire(&w, 10);
    release(&w, gdk::GDK_KEY_l, 0);
    fire(&w, 5);
    spin(20);
    let right = render(w.area);
    assert_ne!(right, steered);
    assert_ne!(right, still);
    srand(3);
    press(&w, gdk::GDK_KEY_R, 0);
    press(&w, gdk::GDK_KEY_D, 0);
    fire(&w, 10);
    release(&w, gdk::GDK_KEY_D, 0);
    press(&w, gdk::GDK_KEY_D, gdk::GDK_CONTROL_MASK); // held again, then
    release(&w, gdk::GDK_KEY_d, 0); // released by its other key
    fire(&w, 5);
    spin(20);
    let again = render(w.area);
    assert_eq!(again, right);
    // Held all along: further
    srand(3);
    press(&w, gdk::GDK_KEY_R, 0);
    press(&w, gdk::GDK_KEY_D, 0);
    fire(&w, 15);
    spin(20);
    let held = render(w.area);
    assert_ne!(held, right);
    world_free(&w);
}

fn fire_case() {
    if no_display() {
        return;
    }
    let w = new_world();
    // Firing under the fleet: aliens shot, the score up
    let mut i = 0;
    while i < 300 && score_of(&w) == 0 {
        assert!(press(&w, gdk::GDK_KEY_space, 0));
        fire(&w, 1);
        i += 1;
    }
    let score = score_of(&w);
    assert!(score > 0);
    assert_eq!(score % 10, 0);
    // Restart: back to 0 at the next tick, the board focused by the button
    // SAFETY: the window and the tab's restart button
    unsafe {
        g::gtk_window_set_focus(w.win.cast(), null_mut());
        let restart = g::gtk_widget_get_last_child(g::gtk_widget_get_first_child(w.tab));
        gobject::g_signal_emit_by_name(restart.cast(), c"clicked".as_ptr());
    }
    fire(&w, 1);
    assert_eq!(label(w.score), "Score: 0   High: 3000   Lives: 3   Wave: 1");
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
    assert!(!press(&w, gdk::GDK_KEY_Q, gdk::GDK_CONTROL_MASK));
    assert!(!press(&w, gdk::GDK_KEY_x, 0));
    assert!(!press(&w, gdk::GDK_KEY_Up, 0));
    assert_eq!(closed(), 0);
    assert!(press(&w, gdk::GDK_KEY_W, gdk::GDK_CONTROL_MASK));
    assert_eq!(closed(), 1);
    world_free(&w);
}
