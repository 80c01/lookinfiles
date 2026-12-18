//! game_chess: the tab built (title, status, buttons, footer, the drawing
//! area to focus), moves by the cursor keys and by clicks, a checkmate (the
//! board frozen after it), castling (not out of check), en passant, the
//! AI's reply, the Mode and New Game buttons, the keys left to others
//! (Ctrl+Q, unknown keys) and Ctrl+W closing the tab. Needs a display:
//! skipped without one.

use crate::support::display::{self, no_display};
use crate::support::game_tab::{button_label, closed, key_press, label, markup, on_close, render, set_closed, spin};
use crate::support::{setenv, Suite};
use glib::ffi as gffi;
use glib::gobject_ffi as gobject;
use gtk4::ffi as g;
use gtk4::ffi::{GtkEventController, GtkGesture, GtkWidget};
use gtk4::gdk::ffi as gdk;
use gtk4::gio::ffi as gio;
use lookin::core::app_events::{app_events_free, app_events_subscribe, APP_EVENT_CLOSE_TAB};
use lookin::core::app_types::AppData;
use lookin::games::game_chess::game_chess_create_tab;
use std::ffi::{c_int, c_uint};
use std::ptr::null_mut;

pub const SUITE: Suite = Suite {
    name: "game_chess",
    display: true,
    cases: &[
        ("built", built),
        ("keys_move", keys_move),
        ("mate", mate),
        ("castle_en_passant", castle_en_passant),
        ("castle_in_check", castle_in_check),
        ("ai", ai),
        ("keys", keys),
    ],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

struct World {
    app: *mut AppData,
    win: *mut GtkWidget,
    tab: *mut GtkWidget,
    area: *mut GtkWidget,
    status: *mut GtkWidget,
    mode: *mut GtkWidget,
    restart: *mut GtkWidget,
    keys: *mut GtkEventController,
    click: *mut GtkGesture,
}

fn world_init() -> World {
    // SAFETY: a zeroed AppData (as g_new0); GTK initialized; the tab's
    // widgets and controllers
    unsafe {
        let app = gffi::g_malloc0(std::mem::size_of::<AppData>()) as *mut AppData;
        app_events_subscribe(app, APP_EVENT_CLOSE_TAB, Some(on_close));
        let tab = game_chess_create_tab(app);
        let area = gobject::g_object_get_data(tab.cast(), c"game-focus-widget".as_ptr()) as *mut GtkWidget;
        let header = g::gtk_widget_get_first_child(tab);
        let status = g::gtk_widget_get_next_sibling(g::gtk_widget_get_first_child(header));
        let mode = g::gtk_widget_get_next_sibling(status);
        let restart = g::gtk_widget_get_next_sibling(mode);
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
        g::gtk_widget_set_size_request(tab, 600, 500);
        let win = display::window(tab);
        World { app, win, tab, area, status, mode, restart, keys, click }
    }
}

fn world_free(w: &World) {
    // SAFETY: the world's window
    unsafe { g::gtk_window_destroy(w.win.cast()) };
    spin(30);
    // SAFETY: the world's AppData, not used after
    unsafe {
        app_events_free(w.app);
        gffi::g_free(w.app.cast());
    }
}

fn press(w: &World, keyval: c_int, state: c_uint) -> bool {
    key_press(w.keys, keyval, state)
}

/// A click in the middle of square (r, c): the game's geometry
fn square(w: &World, r: i32, c: i32) {
    // SAFETY: the world's area and its click gesture; pressed takes (gint,
    // gdouble, gdouble)
    unsafe {
        let (width, height) = (g::gtk_widget_get_width(w.area), g::gtk_widget_get_height(w.area));
        let avail: f32 = if width < height { width as f32 * 0.92 } else { height as f32 * 0.88 };
        let mut pad = avail * 0.04;
        if pad < 16.0 {
            pad = 16.0;
        }
        let mut sq = (avail - 2.0 * pad) / 8.0;
        if sq < 8.0 {
            sq = 8.0;
        }
        let (ox, oy) = ((width as f32 - sq * 8.0) * 0.5, (height as f32 - sq * 8.0) * 0.5);
        // (float + double: in double, as in C)
        let x = ox as f64 + (c as f64 + 0.5) * sq as f64;
        let y = oy as f64 + (r as f64 + 0.5) * sq as f64;
        gobject::g_signal_emit_by_name(w.click.cast(), c"pressed".as_ptr(), 1 as c_int, x, y);
    }
}

/// A move by two clicks
fn mv(w: &World, fr: i32, fc: i32, tr: i32, tc: i32) {
    square(w, fr, fc);
    square(w, tr, tc);
}

fn status(w: &World) -> &'static str {
    label(w.status)
}

fn clicked(b: *mut GtkWidget) {
    // SAFETY: a live button
    unsafe { gobject::g_signal_emit_by_name(b.cast(), c"clicked".as_ptr()) };
}

fn two_players(w: &World) {
    clicked(w.mode);
    assert_eq!(button_label(w.mode), "Mode: 2 Player");
}

fn built() {
    if no_display() {
        return;
    }
    let w = world_init();
    // SAFETY: the tab's widgets
    unsafe {
        let header = g::gtk_widget_get_first_child(w.tab);
        assert_eq!(markup(g::gtk_widget_get_first_child(header)), "<b>CHESS</b>");
        assert_eq!(status(&w), "White to move");
        assert_eq!(button_label(w.mode), "Mode: vs AI");
        assert_eq!(button_label(w.restart), "New Game (R)");
        assert!(g::gtk_widget_get_focusable(w.mode) == 0);
        assert!(g::gtk_widget_get_focusable(w.restart) == 0);
        assert!(g::gtk_widget_get_focusable(w.area) != 0);
        let footer = g::gtk_widget_get_last_child(w.tab);
        assert_eq!(
            label(footer),
            "Click or Arrows to select piece and target square  |  Space/Enter: Select/Move  |  R: New Game"
        );
    }
    world_free(&w);
}

fn keys_move() {
    if no_display() {
        return;
    }
    let w = world_init();
    two_players(&w);
    spin(20);
    let start = render(w.area);
    // The cursor starts on e2: e2-e4
    assert!(press(&w, gdk::GDK_KEY_Return, 0));
    assert!(press(&w, gdk::GDK_KEY_Up, 0));
    assert!(press(&w, gdk::GDK_KEY_k, 0));
    assert!(press(&w, gdk::GDK_KEY_space, 0));
    assert_eq!(status(&w), "Black to move");
    // e7-e5
    for _ in 0..3 {
        press(&w, gdk::GDK_KEY_Up, 0);
    }
    press(&w, gdk::GDK_KEY_Return, 0);
    press(&w, gdk::GDK_KEY_j, 0);
    press(&w, gdk::GDK_KEY_Down, 0);
    press(&w, gdk::GDK_KEY_Return, 0);
    assert_eq!(status(&w), "White to move");
    // An empty square picked: nothing; a pawn to a square it cannot reach: dropped
    press(&w, gdk::GDK_KEY_Return, 0);
    assert_eq!(status(&w), "White to move");
    // The cursor stays on the board
    for key in [gdk::GDK_KEY_h, gdk::GDK_KEY_Left, gdk::GDK_KEY_Right, gdk::GDK_KEY_l] {
        for _ in 0..10 {
            press(&w, key, 0);
        }
    }
    // R: a new game, the board as it started
    assert!(press(&w, gdk::GDK_KEY_R, 0));
    assert_eq!(status(&w), "White to move");
    spin(20);
    let again = render(w.area);
    assert_eq!(again, start);
    world_free(&w);
}

fn mate() {
    if no_display() {
        return;
    }
    let w = world_init();
    two_players(&w);
    // Fool's mate
    mv(&w, 6, 5, 5, 5);
    assert_eq!(status(&w), "Black to move");
    mv(&w, 1, 4, 3, 4);
    mv(&w, 6, 6, 4, 6);
    mv(&w, 0, 3, 4, 7);
    assert_eq!(status(&w), "Checkmate! Black wins!");
    // Frozen: clicks and Return do nothing
    spin(20);
    let over = render(w.area);
    mv(&w, 6, 0, 5, 0);
    assert_eq!(status(&w), "Checkmate! Black wins!");
    spin(20);
    let after = render(w.area);
    assert_eq!(after, over);
    // A check, not mate: e4, f5, Qh5+
    clicked(w.restart);
    assert_eq!(status(&w), "White to move");
    // SAFETY: the world's window
    assert!(unsafe { g::gtk_window_get_focus(w.win.cast()) } == w.area);
    mv(&w, 6, 4, 4, 4);
    mv(&w, 1, 5, 3, 5);
    mv(&w, 7, 3, 3, 7);
    assert_eq!(status(&w), "Black in Check!");
    // Out of check only: a pawn move leaving the king in check is refused
    mv(&w, 1, 0, 2, 0);
    assert_eq!(status(&w), "Black in Check!");
    mv(&w, 1, 6, 2, 6);
    assert_eq!(status(&w), "White to move");
    world_free(&w);
}

fn castle_en_passant() {
    if no_display() {
        return;
    }
    let w = world_init();
    two_players(&w);
    mv(&w, 6, 4, 4, 4); // e4
    mv(&w, 1, 0, 2, 0); // a6
    mv(&w, 4, 4, 3, 4); // e5
    mv(&w, 1, 3, 3, 3); // d5
    mv(&w, 3, 4, 2, 3); // exd6 e.p.
    assert_eq!(status(&w), "Black to move");
    mv(&w, 1, 2, 2, 3); // cxd6: the white pawn is on d6
    assert_eq!(status(&w), "White to move");
    mv(&w, 7, 6, 5, 5); // Nf3
    mv(&w, 2, 3, 3, 3); // d5: the black pawn of d5 was taken
    assert_eq!(status(&w), "White to move");
    mv(&w, 7, 5, 4, 2); // Bc4
    mv(&w, 3, 3, 4, 2); // dxc4
    mv(&w, 7, 4, 7, 6); // O-O
    assert_eq!(status(&w), "Black to move");
    mv(&w, 1, 7, 2, 7); // h6
    mv(&w, 7, 5, 7, 4); // Rf1-e1: the rook went to f1
    assert_eq!(status(&w), "Black to move");
    world_free(&w);
}

fn castle_in_check() {
    if no_display() {
        return;
    }
    let w = world_init();
    two_players(&w);
    // 1. e3 a6 2. Nf3 a5 3. Be2 e6 4. d4 Bb4+: f1 and g1 empty, in check
    mv(&w, 6, 4, 5, 4);
    mv(&w, 1, 0, 2, 0);
    mv(&w, 7, 6, 5, 5);
    mv(&w, 2, 0, 3, 0);
    mv(&w, 7, 5, 6, 4);
    mv(&w, 1, 4, 2, 4);
    mv(&w, 6, 3, 4, 3);
    mv(&w, 0, 5, 4, 1);
    assert_eq!(status(&w), "White in Check!");
    // No castling out of check
    mv(&w, 7, 4, 7, 6);
    assert_eq!(status(&w), "White in Check!");
    // c3 blocks; then castling is open
    mv(&w, 6, 2, 5, 2);
    assert_eq!(status(&w), "Black to move");
    mv(&w, 1, 7, 2, 7);
    mv(&w, 7, 4, 7, 6);
    assert_eq!(status(&w), "Black to move");
    world_free(&w);
}

fn ai() {
    if no_display() {
        return;
    }
    let w = world_init();
    // vs AI: e4, the AI answers (Nc6, the first move to the centre)
    mv(&w, 6, 4, 4, 4);
    assert_eq!(status(&w), "White to move");
    square(&w, 5, 0);
    spin(20);
    let ai = render(w.area);
    // The same by hand, two players
    clicked(w.restart);
    two_players(&w);
    mv(&w, 6, 4, 4, 4);
    mv(&w, 0, 1, 2, 2);
    square(&w, 5, 0);
    spin(20);
    let hand = render(w.area);
    assert_eq!(ai, hand);
    // Back to the AI on Black's turn: clicks wait
    mv(&w, 6, 3, 4, 3);
    assert_eq!(status(&w), "Black to move");
    clicked(w.mode);
    assert_eq!(button_label(w.mode), "Mode: vs AI");
    mv(&w, 1, 7, 2, 7);
    assert_eq!(status(&w), "Black to move");
    world_free(&w);
}

fn keys() {
    if no_display() {
        return;
    }
    let w = world_init();
    set_closed(0);
    assert!(!press(&w, gdk::GDK_KEY_q, gdk::GDK_CONTROL_MASK));
    assert!(!press(&w, gdk::GDK_KEY_x, 0));
    assert!(!press(&w, gdk::GDK_KEY_w, 0));
    assert_eq!(closed(), 0);
    assert!(press(&w, gdk::GDK_KEY_W, gdk::GDK_CONTROL_MASK));
    assert_eq!(closed(), 1);
    world_free(&w);
}
