//! Zork: The Great Underground Empire interactive text adventure for
//! LookinFiles (games/game_zork.rs): a transcript, a command entry with
//! its history (Up / Down), the score and moves.
//!
//! The item table has 20 entries of which 13 are set: the 7 others have no name and lie in the
//! first room (location 0), so its description lists "There is a (null)
//! here." seven times. An item without a name matches nothing.

#![forbid(unsafe_code)]

use crate::core::app_types::App;
use crate::gtk_glue::set_rust_data;
use gtk4 as gtk;
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::RefCell;
use std::rc::{Rc, Weak};

const MAX_ITEMS: usize = 20;
const MAX_HISTORY: usize = 30;

const ROOM_WEST_OF_HOUSE: i32 = 0;
const ROOM_NORTH_OF_HOUSE: i32 = 1;
const ROOM_SOUTH_OF_HOUSE: i32 = 2;
const ROOM_BEHIND_HOUSE: i32 = 3;
const ROOM_KITCHEN: i32 = 4;
const ROOM_LIVING_ROOM: i32 = 5;
const ROOM_CELLAR: i32 = 6;
const ROOM_TROLL_ROOM: i32 = 7;
const ROOM_MAZE: i32 = 8;
const ROOM_FOREST: i32 = 9;
const ROOM_CLEARING: i32 = 10;
const ROOM_CANYON_VIEW: i32 = 11;

#[derive(Clone, Copy, Default)]
struct Item {
    name: Option<&'static str>,
    desc: &'static str,
    location: i32, // RoomId or -1 (inventory) or -2 (destroyed) or -3 (inside container)
    takeable: bool,
}

struct ZorkGame {
    #[allow(dead_code)]
    app: App,
    text_view: gtk::TextView,
    text_buf: gtk::TextBuffer,
    entry: gtk::Entry,
    score_label: gtk::Label,

    current_room: i32,
    score: i32,
    moves: i32,
    lantern_lit: bool,
    rug_moved: bool,
    trapdoor_open: bool,
    mailbox_open: bool,
    window_open: bool,
    troll_alive: bool,
    game_over: bool,

    items: [Item; MAX_ITEMS],

    // History
    history: Vec<String>,
    history_pos: i32,
}

impl ZorkGame {
    fn print(&self, text: &str) {
        // A text with a NUL inside is printed as an empty line
        let text = if text.contains('\0') { "" } else { text };
        let mut end = self.text_buf.end_iter();
        self.text_buf.insert(&mut end, text);
        self.text_buf.insert(&mut end, "\n");

        // Auto scroll to bottom
        self.text_view.scroll_to_mark(&self.text_buf.get_insert(), 0.0, true, 0.0, 1.0);
    }

    fn init_items(&mut self) {
        let item = |name, desc, location, takeable| Item { name: Some(name), desc, location, takeable };
        self.items[0] = item("mailbox", "A small mailbox.", ROOM_WEST_OF_HOUSE, false);
        self.items[1] = item("leaflet", "'WELCOME TO ZORK!\nZORK is a game of adventure, danger, and low cunning. In it you will explore some of the most amazing territory ever seen by mortals.'", -3, true);
        self.items[2] = item("brass lantern", "A battery-powered brass lantern.", ROOM_LIVING_ROOM, true);
        self.items[3] = item(
            "elvish sword",
            "An ancient elvish sword of great antiquity. It faintly glows with blue light when dangers lurk nearby.",
            ROOM_LIVING_ROOM,
            true,
        );
        self.items[4] = item(
            "persian rug",
            "An ornate oriental rug lying in the center of the living room.",
            ROOM_LIVING_ROOM,
            false,
        );
        self.items[5] = item("trap door", "A closed wooden trap door beneath the rug.", ROOM_LIVING_ROOM, false);
        self.items[6] = item("bottle of water", "A clear glass bottle filled with cool water.", ROOM_KITCHEN, true);
        self.items[7] = item("sack of garlic", "A smelly clove sack of fresh garlic.", ROOM_KITCHEN, true);
        self.items[8] =
            item("trophy case", "A glass trophy case for displaying precious treasures.", ROOM_LIVING_ROOM, false);
        self.items[9] =
            item("nasty troll", "A ferocious armed troll brandishing a bloody axe!", ROOM_TROLL_ROOM, false);
        self.items[10] = item("bloody axe", "A heavy battle axe stained with dried blood.", ROOM_TROLL_ROOM, false);
        self.items[11] = item("platinum bar", "A heavy bar of pure glittering platinum!", ROOM_MAZE, true);
        self.items[12] =
            item("gold coins", "A leather pouch filled with rare ancient gold coins!", ROOM_CANYON_VIEW, true);
    }

    fn is_dark_room(&self) -> bool {
        matches!(self.current_room, ROOM_CELLAR | ROOM_TROLL_ROOM | ROOM_MAZE) && !self.lantern_lit
    }

    fn describe_room(&self) {
        // Dark room check
        if self.is_dark_room() {
            self.print("\nIt is pitch black. You are likely to be eaten by a grue.");
            return;
        }

        match self.current_room {
            ROOM_WEST_OF_HOUSE => {
                self.print("\nWest of House");
                self.print("You are standing in an open field west of a white house, with a boarded front door.");
                self.print("There is a small mailbox here.");
            }
            ROOM_NORTH_OF_HOUSE => {
                self.print("\nNorth of House");
                self.print("You are facing the north side of a white house. There is no door here, and all the windows are boarded up.");
            }
            ROOM_SOUTH_OF_HOUSE => {
                self.print("\nSouth of House");
                self.print("You are facing the south side of the white house. There is no door here, and the windows are heavily boarded.");
            }
            ROOM_BEHIND_HOUSE => {
                self.print("\nBehind House");
                self.print("You are behind the white house. A path leads into the dense forest to the east.");
                if self.window_open {
                    self.print("The small kitchen window is wide open.");
                } else {
                    self.print("A small window is slightly ajar.");
                }
            }
            ROOM_KITCHEN => {
                self.print("\nKitchen");
                self.print("You are in the kitchen of the white house. A chimney leads up into the dark.");
                self.print("Passages lead west into the living room and east through the window.");
            }
            ROOM_LIVING_ROOM => {
                self.print("\nLiving Room");
                self.print("You are in the living room. There is a doorway to the east, and a large oriental rug in the center.");
                if self.trapdoor_open {
                    self.print("A trap door in the floor is open, with a steep ramp leading down into darkness.");
                } else if self.rug_moved {
                    self.print("With the rug moved aside, a closed trap door is visible in the floorboards.");
                }
            }
            ROOM_CELLAR => {
                self.print("\nCellar");
                self.print("You are in a damp cellar. A ramp leads up to the living room trap door.");
                self.print("A dark corridor leads north.");
            }
            ROOM_TROLL_ROOM => {
                self.print("\nThe Troll Room");
                self.print("This is a small room with rough stone walls. Passages lead south and east.");
                if self.troll_alive {
                    self.print("A menacing troll holding a bloody axe stands in the center, barring the east exit!");
                    self.print("Your sword glows with a bright blue aura!");
                }
            }
            ROOM_MAZE => {
                self.print("\nMaze of Twisty Little Passages");
                self.print("You are in a maze of twisty little passages, all alike.");
            }
            ROOM_FOREST => {
                self.print("\nForest Path");
                self.print("You are in a shadowy forest with towering oak trees. A faint trail leads north and west.");
            }
            ROOM_CLEARING => {
                self.print("\nClearing");
                self.print("You are in a small clearing in the forest. Sunlight filters through the canopy.");
            }
            ROOM_CANYON_VIEW => {
                self.print("\nCanyon View");
                self.print("You are on a high ledge overlooking a breathtaking canyon and raging underground river.");
            }
            _ => {}
        }

        // Print items in room (the unnamed ones as printf printed NULL)
        for item in self.items.iter().filter(|i| i.location == self.current_room) {
            self.print(&format!("There is a {} here.", item.name.unwrap_or("(null)")));
        }
    }

    fn here_or_carried(&self, i: usize) -> bool {
        self.items[i].location == -1 || self.items[i].location == self.current_room
    }

    fn go(&mut self, to: Option<i32>) {
        match to {
            Some(room) => self.current_room = room,
            None => self.print("You can't go that way."),
        }
        self.describe_room();
    }

    /// Move in a direction: false if the command is not one
    fn navigate(&mut self, lower: &str) -> bool {
        let room = self.current_room;
        if lower == "n" || lower == "north" {
            self.go(match room {
                ROOM_WEST_OF_HOUSE => Some(ROOM_NORTH_OF_HOUSE),
                ROOM_NORTH_OF_HOUSE => Some(ROOM_FOREST),
                ROOM_CELLAR => Some(ROOM_TROLL_ROOM),
                ROOM_FOREST => Some(ROOM_CLEARING),
                _ => None,
            });
        } else if lower == "s" || lower == "south" {
            self.go(match room {
                ROOM_WEST_OF_HOUSE => Some(ROOM_SOUTH_OF_HOUSE),
                ROOM_SOUTH_OF_HOUSE => Some(ROOM_FOREST),
                ROOM_TROLL_ROOM => Some(ROOM_CELLAR),
                ROOM_CLEARING => Some(ROOM_FOREST),
                _ => None,
            });
        } else if lower == "e" || lower == "east" {
            if room == ROOM_NORTH_OF_HOUSE || room == ROOM_SOUTH_OF_HOUSE {
                self.current_room = ROOM_BEHIND_HOUSE;
            } else if room == ROOM_BEHIND_HOUSE {
                if self.window_open {
                    self.current_room = ROOM_KITCHEN;
                } else {
                    self.print("The kitchen window is closed. Maybe you can open it.");
                }
            } else if room == ROOM_LIVING_ROOM {
                self.current_room = ROOM_KITCHEN;
            } else if room == ROOM_TROLL_ROOM {
                if self.troll_alive {
                    self.print("The angry troll blocks your path with his axe!");
                } else {
                    self.current_room = ROOM_MAZE;
                }
            } else if room == ROOM_MAZE {
                self.current_room = ROOM_CANYON_VIEW;
            } else {
                self.print("You can't go that way.");
            }
            self.describe_room();
        } else if lower == "w" || lower == "west" {
            self.go(match room {
                ROOM_NORTH_OF_HOUSE | ROOM_SOUTH_OF_HOUSE => Some(ROOM_WEST_OF_HOUSE),
                ROOM_BEHIND_HOUSE => Some(ROOM_SOUTH_OF_HOUSE),
                ROOM_KITCHEN => Some(ROOM_LIVING_ROOM),
                ROOM_CANYON_VIEW => Some(ROOM_MAZE),
                ROOM_MAZE => Some(ROOM_TROLL_ROOM),
                _ => None,
            });
        } else if lower == "d" || lower == "down" {
            if room == ROOM_LIVING_ROOM {
                if self.trapdoor_open {
                    self.current_room = ROOM_CELLAR;
                    self.describe_room();
                } else {
                    self.print("The trap door is closed.");
                }
            } else {
                self.print("You can't go down here.");
            }
        } else if lower == "u" || lower == "up" {
            if room == ROOM_CELLAR {
                self.current_room = ROOM_LIVING_ROOM;
                self.describe_room();
            } else {
                self.print("You can't go up here.");
            }
        } else {
            return false;
        }
        true
    }

    /// Take the item of this name
    fn take(&mut self, target: &str) {
        let room = self.current_room;
        let mut found = false;
        for i in 0..MAX_ITEMS {
            // An item without a name matches nothing
            let Some(name) = self.items[i].name else { continue };
            if !name.contains(target) {
                continue;
            }
            if self.items[i].location == room {
                if self.items[i].takeable {
                    self.items[i].location = -1;
                    self.print(&format!("Taken: {name}."));
                } else {
                    self.print("That is too heavy or securely attached to move.");
                }
                found = true;
                break;
            } else if self.items[i].location == -1 {
                self.print("You already have that in your inventory.");
                found = true;
                break;
            }
        }
        if !found {
            self.print("You don't see that here.");
        }
    }

    /// Start again from the beginning
    fn restart(&mut self) {
        self.current_room = ROOM_WEST_OF_HOUSE;
        self.score = 0;
        self.moves = 0;
        self.lantern_lit = false;
        self.rug_moved = false;
        self.trapdoor_open = false;
        self.mailbox_open = false;
        self.window_open = false;
        self.troll_alive = true;
        self.game_over = false;
        self.init_items();
        self.print("\n=== RESTARTING ZORK ===\n");
        self.describe_room();
    }

    /// Open or move a thing of the house: false if the command is not that
    fn open(&mut self, lower: &str) -> bool {
        let room = self.current_room;
        let has = |w: &str| lower.contains(w);
        if has("open window") {
            if room == ROOM_BEHIND_HOUSE || room == ROOM_KITCHEN {
                self.window_open = true;
                self.print("With great effort, you pry open the small kitchen window.");
            } else {
                self.print("There is no window here to open.");
            }
        } else if has("open mailbox") {
            if room == ROOM_WEST_OF_HOUSE {
                self.mailbox_open = true;
                self.items[1].location = ROOM_WEST_OF_HOUSE; // Reveal leaflet
                self.print("Opening the small mailbox reveals a leaflet.");
            } else {
                self.print("There is no mailbox here.");
            }
        } else if has("open trap") {
            if room == ROOM_LIVING_ROOM && self.rug_moved {
                self.trapdoor_open = true;
                self.print("The wooden trap door swings open, revealing a dark stone ramp leading down.");
            } else {
                self.print("You don't see any trap door you can open.");
            }
        } else if has("move rug") {
            if room == ROOM_LIVING_ROOM {
                self.rug_moved = true;
                self.print("With a heave, you roll aside the Persian rug, exposing a closed wooden trap door!");
            } else {
                self.print("There is no rug here.");
            }
        } else {
            return false;
        }
        true
    }

    fn execute_command(&mut self, input: &[u8]) {
        // Trim whitespace (g_strstrip: the ASCII blanks, not the vertical tab)
        let cmd = crate::glib::strip(input);
        if cmd.is_empty() {
            return;
        }
        let cmd = String::from_utf8_lossy(cmd);

        // Print echo with prompt
        self.print(&format!("> {cmd}"));

        self.moves += 1;

        // Lowercase for parser
        let lower = cmd.to_ascii_lowercase();
        let lower = lower.as_str();
        let has = |w: &str| lower.contains(w);

        // Grue death check
        if self.is_dark_room() && lower != "turn on lamp" && lower != "light lantern" && lower != "turn on lantern" {
            self.print("Oh no! You have walked into the dark without light and have been eaten by a grue!");
            self.print("\n****  You have died  ****\nType 'restart' to try again.");
            self.game_over = true;
            return;
        }

        let room = self.current_room;
        if self.navigate(lower) {
            // moved, or told why not
        }
        // Look
        else if lower == "look" || lower == "l" {
            self.describe_room();
        }
        // Inventory
        else if lower == "i" || lower == "inventory" {
            self.print("You are carrying:");
            let mut any = false;
            for item in self.items.iter().filter(|i| i.location == -1) {
                self.print(&format!("  A {}", item.name.unwrap_or("(null)")));
                any = true;
            }
            if !any {
                self.print("  Nothing (your hands are empty).");
            }
        }
        // Open Window / Mailbox / Trapdoor
        else if self.open(lower) {
            // done, or told why not
        }
        // Light / Lantern
        else if has("light") || has("turn on") {
            if self.here_or_carried(2) {
                self.lantern_lit = true;
                self.print("The brass lantern clicks on, casting a warm beam of golden light.");
                self.describe_room();
            } else {
                self.print("You don't have a lantern to light.");
            }
        } else if has("turn off") || has("extinguish") {
            self.lantern_lit = false;
            self.print("You switch off the brass lantern.");
        }
        // Attack Troll
        else if has("kill troll") || has("attack troll") {
            if room == ROOM_TROLL_ROOM && self.troll_alive {
                if self.items[3].location == -1 {
                    // Has sword
                    self.troll_alive = false;
                    self.score += 25;
                    self.print("You lunge forward with the glowing elvish sword!");
                    self.print("A mighty thrust slays the menacing troll! His axe clatters to the ground, and the east passage is now clear!");
                } else {
                    self.print("Attacking a giant troll with your bare hands is suicidal! The troll swats you aside!");
                }
            } else {
                self.print("There is no troll here to fight.");
            }
        }
        // Read Leaflet
        else if has("read") {
            if has("leaflet") && self.here_or_carried(1) {
                self.print(self.items[1].desc);
            } else {
                self.print("There is nothing readable here.");
            }
        }
        // Take / Get
        else if lower.starts_with("take ") || lower.starts_with("get ") {
            let target = lower.strip_prefix("take ").unwrap_or_else(|| &lower[4..]);
            self.take(target);
        }
        // Put treasure in trophy case
        else if has("put") && has("case") {
            if room == ROOM_LIVING_ROOM {
                if self.items[11].location == -1 {
                    // Platinum bar
                    self.items[11].location = ROOM_LIVING_ROOM;
                    self.score += 50;
                    self.print("You place the platinum bar into the trophy case! (+50 points!)");
                } else if self.items[12].location == -1 {
                    // Gold coins
                    self.items[12].location = ROOM_LIVING_ROOM;
                    self.score += 50;
                    self.print("You place the gold coins into the trophy case! (+50 points!)");
                } else {
                    self.print("You don't have any treasures to place in the case.");
                }
            } else {
                self.print("There is no trophy case here.");
            }
        }
        // Score
        else if lower == "score" {
            self.print(&format!("Your score is {} (out of 350 total points) in {} moves.", self.score, self.moves));
        }
        // Help
        else if lower == "help" {
            self.print("Useful Commands:");
            self.print("  n, s, e, w, u, d : Directions to move");
            self.print("  look (l)         : Look around room");
            self.print("  inventory (i)    : Check your items");
            self.print("  take <item>      : Pick up an item");
            self.print("  open <item>      : Open doors/boxes/windows");
            self.print("  turn on lamp     : Light your lantern in the dark");
            self.print("  attack troll     : Slay the vicious troll");
            self.print("  score            : Check your adventure score");
        }
        // Restart
        else if lower == "restart" {
            self.restart();
        } else {
            self.print("I don't understand that command. Type 'help' for ideas.");
        }

        // Update score header
        self.score_label.set_text(&format!("Score: {}   Moves: {}", self.score, self.moves));
    }
}

fn on_entry_activate(game: &RefCell<ZorkGame>, entry: &gtk::Entry) {
    let text = entry.text();
    if text.is_empty() {
        return;
    }
    let text = text.replace('\0', "");
    {
        let mut g = game.borrow_mut();
        // Add to history
        if g.history.len() >= MAX_HISTORY {
            g.history.remove(0);
        }
        g.history.push(text.clone());
        g.history_pos = g.history.len() as i32;

        g.execute_command(text.as_bytes());
    }
    entry.set_text("");
}

fn on_entry_key_press(game: &RefCell<ZorkGame>, keyval: gdk::Key) -> glib::Propagation {
    let mut g = game.borrow_mut();
    let count = g.history.len() as i32;
    let entry = g.entry.clone();
    let show = |line: &String| {
        entry.set_text(line.as_str());
        entry.set_position(-1);
    };

    if keyval == gdk::Key::Up {
        if count > 0 && g.history_pos > 0 {
            g.history_pos -= 1;
            show(&g.history[g.history_pos as usize]);
            return glib::Propagation::Stop;
        }
    } else if keyval == gdk::Key::Down {
        if g.history_pos < count - 1 {
            g.history_pos += 1;
            show(&g.history[g.history_pos as usize]);
            return glib::Propagation::Stop;
        } else if g.history_pos == count - 1 {
            g.history_pos += 1;
            entry.set_text("");
            return glib::Propagation::Stop;
        }
    }
    glib::Propagation::Proceed
}

/// The Zork tab (a floating widget); `app` is the application's data (or
/// NULL), alive as long as the tab
pub fn game_zork_create_tab(app: App) -> gtk::Widget {
    let bx = gtk::Box::new(gtk::Orientation::Vertical, 0);
    bx.set_vexpand(true);
    bx.set_hexpand(true);

    // Header
    let header = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    header.set_margin_start(12);
    header.set_margin_end(12);
    header.set_margin_top(8);
    header.set_margin_bottom(8);

    let title = gtk::Label::new(Some("<b>ZORK: THE GREAT UNDERGROUND EMPIRE</b>"));
    title.set_use_markup(true);
    header.append(&title);

    let score_label = gtk::Label::new(Some("Score: 0   Moves: 0"));
    score_label.set_hexpand(true);
    header.append(&score_label);

    bx.append(&header);

    // Terminal Scrolled Window
    let scroll = gtk::ScrolledWindow::new();
    scroll.set_vexpand(true);
    scroll.set_hexpand(true);

    let tv = gtk::TextView::new();
    tv.set_editable(false);
    tv.set_cursor_visible(false);
    tv.set_wrap_mode(gtk::WrapMode::WordChar);
    tv.set_left_margin(14);
    tv.set_right_margin(14);
    tv.set_top_margin(12);
    tv.set_bottom_margin(12);
    tv.set_monospace(true);

    let text_buf = tv.buffer();
    scroll.set_child(Some(&tv));
    bx.append(&scroll);

    // Command prompt input box at bottom
    let input_box = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    input_box.set_margin_start(14);
    input_box.set_margin_end(14);
    input_box.set_margin_top(6);
    input_box.set_margin_bottom(10);

    let prompt_lbl = gtk::Label::new(Some(">"));
    input_box.append(&prompt_lbl);

    let entry = gtk::Entry::new();
    entry.set_hexpand(true);
    entry.set_placeholder_text(Some("Type a command (e.g. look, n, s, take lamp, open mailbox, help)..."));

    let game = Rc::new(RefCell::new(ZorkGame {
        app,
        text_view: tv,
        text_buf,
        entry: entry.clone(),
        score_label,
        current_room: ROOM_WEST_OF_HOUSE,
        score: 0,
        moves: 0,
        lantern_lit: false,
        rug_moved: false,
        trapdoor_open: false,
        mailbox_open: false,
        window_open: false,
        troll_alive: true,
        game_over: false,
        items: [Item::default(); MAX_ITEMS],
        history: Vec::new(),
        history_pos: 0,
    }));
    game.borrow_mut().init_items();
    let weak: Weak<RefCell<ZorkGame>> = Rc::downgrade(&game);
    let w = weak.clone();
    entry.connect_activate(move |entry| {
        if let Some(game) = w.upgrade() {
            on_entry_activate(&game, entry);
        }
    });

    let entry_ctrl = gtk::EventControllerKey::new();
    entry_ctrl.connect_key_pressed(move |_, keyval, _, _| match weak.upgrade() {
        Some(game) => on_entry_key_press(&game, keyval),
        None => glib::Propagation::Proceed,
    });
    entry.add_controller(entry_ctrl);

    input_box.append(&entry);
    bx.append(&input_box);

    // Welcome message and room description
    {
        let g = game.borrow();
        g.print("============================================================");
        g.print("           ZORK I: The Great Underground Empire");
        g.print("    Copyright (c) 1981, 1982, 1983 Infocom, Inc.");
        g.print("============================================================");
        g.describe_room();
    }

    set_rust_data(&bx, "zork-data", game);
    crate::widgets::focus_route::set_page_focus(&bx, &entry);

    bx.upcast()
}
