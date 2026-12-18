//! game_zork: the tab built (title, score label, transcript view, the
//! entry to focus) with the opening; commands run by the entry (replies,
//! moves counted, the entry emptied, blank lines ignored, a "take" of
//! nothing there answered), the walkthrough to the treasures in the case
//! (score), death by the grue and restart; the history on Up / Down (kept
//! to 30 commands). Needs a display: skipped without one.

use crate::support::display::{self, no_display};
use crate::support::{borrowed, cstr, owned, setenv, Suite};
use glib::gobject_ffi as gobject;
use gtk4::ffi as g;
use gtk4::ffi::{GtkEventController, GtkTextIter, GtkWidget};
use gtk4::gdk::ffi as gdk;
use gtk4::gio::ffi as gio;
use lookin::core::app_types::AppData;
use lookin::games::game_zork::game_zork_create_tab;
use std::ffi::{c_int, c_uint};
use std::ptr::null_mut;

pub const SUITE: Suite = Suite {
    name: "game_zork",
    display: true,
    cases: &[("built", built), ("commands", commands), ("walkthrough", walkthrough), ("history", history)],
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
    entry: *mut GtkWidget,
    view: *mut GtkWidget,
    score: *mut GtkWidget,
    keys: *mut GtkEventController,
}

fn is_a(w: *mut GtkWidget, t: glib::ffi::GType) -> bool {
    // SAFETY: a live widget
    unsafe { gobject::g_type_check_instance_is_a(w.cast(), t) != 0 }
}

fn find(w: *mut GtkWidget, t: glib::ffi::GType) -> *mut GtkWidget {
    if is_a(w, t) {
        return w;
    }
    // SAFETY: the children of a live widget
    unsafe {
        let mut c = g::gtk_widget_get_first_child(w);
        while !c.is_null() {
            let found = find(c, t);
            if !found.is_null() {
                return found;
            }
            c = g::gtk_widget_get_next_sibling(c);
        }
    }
    null_mut()
}

fn world_init() -> World {
    // SAFETY: a zeroed AppData (as g_new0); GTK initialized; the tab's widgets
    unsafe {
        let app = glib::ffi::g_malloc0(std::mem::size_of::<AppData>()) as *mut AppData;
        let tab: *mut GtkWidget = game_zork_create_tab(app).cast();
        let entry = gobject::g_object_get_data(tab.cast(), c"game-focus-widget".as_ptr()) as *mut GtkWidget;
        let view = find(tab, g::gtk_text_view_get_type());
        let score = g::gtk_widget_get_last_child(g::gtk_widget_get_first_child(tab));
        let mut keys = null_mut();
        let list = g::gtk_widget_observe_controllers(entry);
        for i in 0..gio::g_list_model_get_n_items(list) {
            let c = gio::g_list_model_get_item(list, i) as *mut GtkEventController;
            if gobject::g_type_check_instance_is_a(c.cast(), g::gtk_event_controller_key_get_type()) != 0 {
                keys = c;
            }
            gobject::g_object_unref(c.cast());
        }
        gobject::g_object_unref(list.cast());
        let win = display::window(tab);
        World { app, win, tab, entry, view, score, keys }
    }
}

fn world_free(w: &World) {
    // SAFETY: the world's window and AppData, not used after
    unsafe {
        g::gtk_window_destroy(w.win.cast());
        while crate::support::iterate(false) {}
        glib::ffi::g_free(w.app.cast());
    }
}

fn transcript(w: &World) -> String {
    // SAFETY: the world's view; the text is handed over
    unsafe {
        let buf = g::gtk_text_view_get_buffer(w.view.cast());
        let (mut start, mut end): (GtkTextIter, GtkTextIter) = (std::mem::zeroed(), std::mem::zeroed());
        g::gtk_text_buffer_get_bounds(buf, &mut start, &mut end);
        owned(g::gtk_text_buffer_get_text(buf, &start, &end, 1)).unwrap()
    }
}

fn entry_text(w: &World) -> &'static str {
    // SAFETY: the world's entry
    unsafe { borrowed(g::gtk_editable_get_text(w.entry.cast())) }.unwrap()
}

fn score_text(w: &World) -> &'static str {
    // SAFETY: the world's score label
    unsafe { borrowed(g::gtk_label_get_text(w.score.cast())) }.unwrap()
}

/// The command run; what it printed
fn run(w: &World, cmd: &str) -> String {
    let before = transcript(w);
    let c = cstr(cmd);
    // SAFETY: the world's entry, a C string
    unsafe {
        g::gtk_editable_set_text(w.entry.cast(), c.as_ptr());
        gobject::g_signal_emit_by_name(w.entry.cast(), c"activate".as_ptr());
    }
    let after = transcript(w);
    assert!(after.starts_with(&before));
    after[before.len()..].to_string()
}

fn check(w: &World, cmd: &str, expected: &str) {
    let out = run(w, cmd);
    assert!(out.contains(expected), "{cmd}: {expected} not in [{out}]");
}

fn press(w: &World, keyval: c_int) -> bool {
    let mut done: glib::ffi::gboolean = 0;
    // SAFETY: the entry's key controller; key-pressed (guint, guint,
    // GdkModifierType) returns a gboolean
    unsafe {
        gobject::g_signal_emit_by_name(w.keys.cast(), c"key-pressed".as_ptr(), keyval as c_uint, 0 as c_uint, 0 as c_uint, &mut done);
    }
    done != 0
}

fn built() {
    if no_display() {
        return;
    }
    let w = world_init();
    // SAFETY (the calls of the case): the world's widgets
    unsafe {
        let title = g::gtk_widget_get_first_child(g::gtk_widget_get_first_child(w.tab));
        assert_eq!(borrowed(g::gtk_label_get_label(title.cast())), Some("<b>ZORK: THE GREAT UNDERGROUND EMPIRE</b>"));
        assert_eq!(score_text(&w), "Score: 0   Moves: 0");
        assert!(is_a(w.entry, g::gtk_entry_get_type()));
        assert_eq!(
            borrowed(g::gtk_entry_get_placeholder_text(w.entry.cast())),
            Some("Type a command (e.g. look, n, s, take lamp, open mailbox, help)...")
        );
        assert!(g::gtk_text_view_get_editable(w.view.cast()) == 0);
        assert!(g::gtk_text_view_get_monospace(w.view.cast()) != 0);
        assert_eq!(g::gtk_text_view_get_wrap_mode(w.view.cast()), g::GTK_WRAP_WORD_CHAR);
        assert!(is_a(g::gtk_widget_get_parent(w.view), g::gtk_scrolled_window_get_type()));
    }
    let text = transcript(&w);
    assert!(text.starts_with(
        "============================================================\n\
         \x20          ZORK I: The Great Underground Empire\n"
    ));
    assert!(text.contains("\nWest of House\nYou are standing in an open field west of a white house"));
    assert!(text.contains("There is a mailbox here.\n"));
    world_free(&w);
}

fn commands() {
    if no_display() {
        return;
    }
    let w = world_init();
    check(&w, "open mailbox", "> open mailbox\nOpening the small mailbox reveals a leaflet.\n");
    assert_eq!(entry_text(&w), "");
    assert_eq!(score_text(&w), "Score: 0   Moves: 1");
    // Blank: nothing printed, no move
    let out = run(&w, "   ");
    assert_eq!(out, "");
    assert_eq!(score_text(&w), "Score: 0   Moves: 1");
    check(&w, "  TAKE Leaflet ", "> TAKE Leaflet\nTaken: leaflet.\n");
    check(&w, "take leaflet", "You already have that in your inventory.");
    check(&w, "take mailbox", "That is too heavy or securely attached to move.");
    check(&w, "take xyzzy", "You don't see that here.");
    check(&w, "get lantern", "You don't see that here.");
    check(&w, "i", "You are carrying:\n  A leaflet\n");
    check(&w, "read leaflet", "'WELCOME TO ZORK!");
    check(&w, "s", "\nSouth of House\n");
    check(&w, "u", "You can't go up here.");
    check(&w, "w", "\nWest of House\n");
    check(&w, "e", "You can't go that way.");
    check(&w, "dance", "I don't understand that command. Type 'help' for ideas.");
    check(&w, "score", "Your score is 0 (out of 350 total points) in 14 moves.");
    check(&w, "help", "  attack troll     : Slay the vicious troll\n");
    assert_eq!(score_text(&w), "Score: 0   Moves: 15");
    world_free(&w);
}

fn walkthrough() {
    if no_display() {
        return;
    }
    let w = world_init();
    const WALK: &[&str] = &[
        "n", "e", "e", "open window", "e", "w", "take lantern", "take sword", "move rug", "open trap door",
        "turn on lamp", "d", "n", "e", "kill troll with sword", "e", "take platinum bar", "e", "take gold coins",
        "w", "w", "s", "u", "put bar in case", "put coins in case",
    ];
    for cmd in WALK {
        run(&w, cmd);
    }
    let text = transcript(&w);
    assert!(text.contains("The kitchen window is closed. Maybe you can open it."));
    assert!(text.contains("The angry troll blocks your path with his axe!"));
    assert!(text.contains("A mighty thrust slays the menacing troll!"));
    assert!(text.contains("You place the gold coins into the trophy case! (+50 points!)"));
    assert_eq!(score_text(&w), "Score: 125   Moves: 25");
    check(&w, "put bar in case", "You don't have any treasures to place in the case.");
    // The first item matching answers alone (the lantern held, not the rug here)
    let out = run(&w, "take an");
    assert_eq!(out, "> take an\nYou already have that in your inventory.\n");
    // Dark without the lantern: eaten
    check(&w, "turn off", "You switch off the brass lantern.");
    check(&w, "d", "It is pitch black. You are likely to be eaten by a grue.");
    check(&w, "look", "\n****  You have died  ****\nType 'restart' to try again.\n");
    // Still in the dark: even restart is eaten (as in C), until the lamp is lit
    check(&w, "restart", "You have died");
    check(&w, "turn on lamp", "The brass lantern clicks on");
    check(&w, "restart", "\n=== RESTARTING ZORK ===\n\n\nWest of House\n");
    assert_eq!(score_text(&w), "Score: 0   Moves: 0");
    check(&w, "i", "  Nothing (your hands are empty).");
    world_free(&w);
}

fn history() {
    if no_display() {
        return;
    }
    let w = world_init();
    assert!(!press(&w, gdk::GDK_KEY_Up)); // nothing yet
    assert!(!press(&w, gdk::GDK_KEY_Down));
    for i in 0..35 {
        run(&w, &format!("look {i}"));
    }
    assert!(press(&w, gdk::GDK_KEY_Up));
    assert_eq!(entry_text(&w), "look 34");
    // SAFETY: the world's entry
    assert_eq!(unsafe { g::gtk_editable_get_position(w.entry.cast()) }, 7);
    for _ in 0..28 {
        assert!(press(&w, gdk::GDK_KEY_Up));
    }
    assert_eq!(entry_text(&w), "look 6");
    assert!(press(&w, gdk::GDK_KEY_Up));
    assert_eq!(entry_text(&w), "look 5"); // the oldest kept
    assert!(!press(&w, gdk::GDK_KEY_Up));
    assert_eq!(entry_text(&w), "look 5");
    assert!(press(&w, gdk::GDK_KEY_Down));
    assert_eq!(entry_text(&w), "look 6");
    for _ in 0..28 {
        assert!(press(&w, gdk::GDK_KEY_Down));
    }
    assert_eq!(entry_text(&w), "look 34");
    assert!(press(&w, gdk::GDK_KEY_Down)); // past the newest: emptied
    assert_eq!(entry_text(&w), "");
    assert!(!press(&w, gdk::GDK_KEY_Down));
    assert!(!press(&w, gdk::GDK_KEY_a));
    world_free(&w);
}
