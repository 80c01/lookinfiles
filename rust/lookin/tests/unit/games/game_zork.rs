//! game_zork: the tab built (title, score label, transcript view, the
//! entry to focus) with the opening; commands run by the entry (replies,
//! moves counted, the entry emptied, blank lines ignored, a "take" of
//! nothing there answered), the walkthrough to the treasures in the case
//! (score), death by the grue and restart; the history on Up / Down (kept
//! to 30 commands). Needs a display: skipped without one.

use crate::support::display::no_display;
use crate::support::gui::{buffer_text, controller, emit, first, key_to, label_text, last, nth, parent, to, window};
use crate::support::{setenv, Suite};
use gtk4::gdk::ffi as gdk;
use gtk4::prelude::*;
use gtk4::Widget;
use lookin::games::game_zork::game_zork_create_tab;
use std::ffi::c_int;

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
    win: gtk4::Window,
    tab: Widget,
    entry: gtk4::Entry,
    view: gtk4::TextView,
    score: Widget,
    keys: gtk4::EventControllerKey,
}

fn world_init() -> World {
    let app = crate::support::app::app_new();
    let tab = game_zork_create_tab(app);
    let entry = crate::support::game_tab::focus_of(&tab);
    let entry: gtk4::Entry = to(entry);
    let view = nth::<gtk4::TextView>(&tab, 0);
    let score = last(first(&tab));
    let keys = controller(&entry);
    let win = window(&tab);
    World { win, tab, entry, view, score, keys }
}

fn world_free(w: &World) {
    w.win.destroy();
    while crate::support::iterate(false) {}
}

fn transcript(w: &World) -> String {
    buffer_text(&w.view.buffer(), true)
}

fn entry_text(w: &World) -> String {
    w.entry.text().into()
}

fn score_text(w: &World) -> String {
    label_text(&w.score)
}

/// The command run; what it printed
fn run(w: &World, cmd: &str) -> String {
    let before = transcript(w);
    w.entry.set_text(cmd);
    emit(&w.entry, "activate");
    let after = transcript(w);
    assert!(after.starts_with(&before));
    after[before.len()..].to_string()
}

fn check(w: &World, cmd: &str, expected: &str) {
    let out = run(w, cmd);
    assert!(out.contains(expected), "{cmd}: {expected} not in [{out}]");
}

fn press(w: &World, keyval: c_int) -> bool {
    key_to(&w.keys, keyval, 0)
}

fn built() {
    if no_display() {
        return;
    }
    let w = world_init();
    let title = &first(first(&w.tab));
    assert_eq!(to::<gtk4::Label>(&title).label(), "<b>ZORK: THE GREAT UNDERGROUND EMPIRE</b>");
    assert_eq!(score_text(&w), "Score: 0   Moves: 0");
    assert_eq!(
        w.entry.placeholder_text().as_deref(),
        Some("Type a command (e.g. look, n, s, take lamp, open mailbox, help)...")
    );
    assert!(!w.view.is_editable());
    assert!(w.view.is_monospace());
    assert_eq!(w.view.wrap_mode(), gtk4::WrapMode::WordChar);
    assert!(parent(&w.view).is::<gtk4::ScrolledWindow>());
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
        "n",
        "e",
        "e",
        "open window",
        "e",
        "w",
        "take lantern",
        "take sword",
        "move rug",
        "open trap door",
        "turn on lamp",
        "d",
        "n",
        "e",
        "kill troll with sword",
        "e",
        "take platinum bar",
        "e",
        "take gold coins",
        "w",
        "w",
        "s",
        "u",
        "put bar in case",
        "put coins in case",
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
    assert_eq!(w.entry.position(), 7);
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
