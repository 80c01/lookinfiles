//! game_tetris: the tab built (title, labels, buttons, footer, the drawing
//! area to focus), the 500 ms tick (fired by the test: the piece falls,
//! nothing while paused or unmapped), hard drops scoring and stacking up to
//! the game over, restart, the keys left to others (Ctrl+Q, unknown keys)
//! and Ctrl+W closing the tab. Needs a display: skipped without one.

use crate::support::gui::{click, first, last, next, parent, to};
use gtk4::prelude::*;
use crate::support::display::no_display;
use crate::support::game_tab::*;
use crate::support::{setenv, Suite};
use gtk4::gdk::ffi as gdk;
use lookin::games::game_tetris::game_tetris_create_tab;

pub const SUITE: Suite = Suite {
    name: "game_tetris",
    display: true,
    cases: &[("built", built), ("tick", tick), ("drops", drops), ("keys", keys)],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

fn new_world() -> World {
    world_init(game_tetris_create_tab)
}

/// atoi()
fn atoi(s: &str) -> i32 {
    let n: String = s.chars().take_while(|c| c.is_ascii_digit()).collect();
    n.parse().unwrap_or(0)
}

fn score_of(w: &World) -> i32 {
    let text = label(&w.score);
    assert!(text.starts_with("Score: "));
    atoi(&text[7..])
}

fn built() {
    if no_display() {
        return;
    }
    let w = new_world();
    let header = &first(&w.tab);
    let title = &first(&header);
    assert_eq!(markup(title), "<b>TETRIS</b>");
    assert!(to::<gtk4::Label>(&title).uses_markup());
    assert_eq!(label(&w.score), "Score: 0   High: 5000   Lines: 0   Level: 1");
    assert_eq!(label(&w.status), "");
    let pause = &next(&w.status);
    let restart = &next(&pause);
    assert_eq!(button_label(pause), "Pause (P)");
    assert_eq!(button_label(restart), "Restart (R)");
    assert!(!pause.is_focusable());
    assert!(w.area.is::<gtk4::DrawingArea>());
    assert!(w.area.is_focusable());
    assert!(parent(&w.area) == w.tab);
    let footer = &last(&w.tab);
    assert!(label(footer).starts_with("← / →: Move  |  ↑: Rotate"));
    assert_eq!(footer.margin_bottom(), 6);
    world_free(&w);
}

fn set_visible(w: &World, shown: bool) {
    w.tab.set_visible(shown);
}

fn tick() {
    if no_display() {
        return;
    }
    let w = new_world();
    let before = render(&w.area);
    fire(&w, 1);
    spin(20);
    let after = render(&w.area);
    assert_ne!(before, after); // the piece fell a row
    assert_eq!(label(&w.score), "Score: 0   High: 5000   Lines: 0   Level: 1");
    // Paused: no change
    assert!(press(&w, gdk::GDK_KEY_p, 0));
    fire(&w, 3);
    spin(20);
    let paused = render(&w.area);
    assert_eq!(paused, after);
    // Keys do nothing while paused
    assert!(press(&w, gdk::GDK_KEY_Left, 0));
    assert!(press(&w, gdk::GDK_KEY_space, 0));
    spin(20);
    let still = render(&w.area);
    assert_eq!(still, paused);
    assert!(press(&w, gdk::GDK_KEY_P, 0));
    // Unmapped: no tick
    set_visible(&w, false);
    spin(20);
    fire(&w, 3);
    set_visible(&w, true);
    spin(50);
    let shown = render(&w.area);
    assert_eq!(shown, paused);
    fire(&w, 1);
    spin(20);
    let moved = render(&w.area);
    assert_ne!(moved, shown);
    world_free(&w);
}

fn drops() {
    if no_display() {
        return;
    }
    let w = new_world();
    // A soft drop scores 1, a hard drop 2 a row
    assert!(press(&w, gdk::GDK_KEY_Down, 0));
    fire(&w, 1);
    assert_eq!(score_of(&w), 1);
    assert!(press(&w, gdk::GDK_KEY_space, 0));
    fire(&w, 1);
    // (the first piece of rand() seeded with 7, a row down: 16 rows to fall)
    assert_eq!(score_of(&w), 1 + 2 * 16);
    // Stacked in one column by the ticks: the game is lost (a game lost by
    // a hard drop shows it at no tick: the tick stops once the game is over)
    fire(&w, 500);
    assert_eq!(label(&w.status), "GAME OVER - Press R to Restart");
    spin(50);
    let over = render(&w.area);
    fire(&w, 2); // over: the tick does nothing
    spin(20);
    let still = render(&w.area);
    assert_eq!(over, still);
    // Restart: a new game
    assert!(press(&w, gdk::GDK_KEY_R, 0));
    fire(&w, 1);
    assert_eq!(label(&w.status), "");
    assert_eq!(score_of(&w), 0);
    // The Restart button too, focusing the board
    press(&w, gdk::GDK_KEY_space, 0);
    gtk4::prelude::GtkWindowExt::set_focus(&w.win, None::<&gtk4::Widget>);
    let restart = &last(first(&w.tab));
    click(&restart);
    fire(&w, 1);
    assert_eq!(score_of(&w), 0);
    assert!(board_focused(&w));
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
    assert!(!press(&w, gdk::GDK_KEY_Escape, 0));
    assert_eq!(closed(), 0);
    assert!(press(&w, gdk::GDK_KEY_w, gdk::GDK_CONTROL_MASK));
    assert_eq!(closed(), 1);
    // Moves and rotation are consumed and change the board
    let before = render(&w.area);
    assert!(press(&w, gdk::GDK_KEY_Left, 0));
    spin(20);
    let left = render(&w.area);
    assert_ne!(before, left);
    assert!(press(&w, gdk::GDK_KEY_d, 0));
    spin(20);
    let back = render(&w.area);
    assert_eq!(back, before);
    assert!(press(&w, gdk::GDK_KEY_c, 0)); // hold
    spin(20);
    let held = render(&w.area);
    assert_ne!(held, back);
    assert!(press(&w, gdk::GDK_KEY_Up, 0));
    spin(20);
    let turned = render(&w.area);
    assert_ne!(turned, held);
    assert!(press(&w, gdk::GDK_KEY_C, 0)); // once a piece: the turned piece stays
    spin(20);
    let again = render(&w.area);
    assert_eq!(again, turned);
    world_free(&w);
}
