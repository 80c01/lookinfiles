//! Zork: The Great Underground Empire interactive text adventure for
//! LookinFiles (src/games/game_zork.h): a transcript, a command entry with
//! its history (Up / Down), the score and moves.
//!
//! Written on the C API of GTK, as the C was. The C's item table has 20
//! entries of which 13 are set: the 7 others have no name and lie in the
//! first room (location 0), so its description lists "There is a (null)
//! here." seven times, as the C printed them; a "take" that matched no
//! earlier item called strstr() on their NULL name and crashed the C. Here
//! an item without a name matches nothing.

use crate::core::app_types::AppData;
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_uint, c_void, CStr, CString};

type Widget = gtk::GtkWidget;
type Gboolean = glib::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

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
    app: *mut AppData,
    text_view: *mut Widget,
    text_buf: *mut gtk::GtkTextBuffer,
    entry: *mut Widget,
    score_label: *mut Widget,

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
    history: Vec<CString>,
    history_pos: i32,
}

impl ZorkGame {
    fn print(&self, text: &str) {
        if self.text_buf.is_null() {
            return;
        }
        let text = CString::new(text).unwrap_or_default();
        // SAFETY: the game's buffer and view
        unsafe {
            let mut end = std::mem::zeroed::<gtk::GtkTextIter>();
            gtk::gtk_text_buffer_get_end_iter(self.text_buf, &mut end);
            gtk::gtk_text_buffer_insert(self.text_buf, &mut end, text.as_ptr(), -1);
            gtk::gtk_text_buffer_insert(self.text_buf, &mut end, c"\n".as_ptr(), -1);

            // Auto scroll to bottom
            let mark = gtk::gtk_text_buffer_get_insert(self.text_buf);
            gtk::gtk_text_view_scroll_to_mark(self.text_view.cast(), mark, 0.0, TRUE, 0.0, 1.0);
        }
    }

    fn init_items(&mut self) {
        let item = |name, desc, location, takeable| Item { name: Some(name), desc, location, takeable };
        self.items[0] = item("mailbox", "A small mailbox.", ROOM_WEST_OF_HOUSE, false);
        self.items[1] = item("leaflet", "'WELCOME TO ZORK!\nZORK is a game of adventure, danger, and low cunning. In it you will explore some of the most amazing territory ever seen by mortals.'", -3, true);
        self.items[2] = item("brass lantern", "A battery-powered brass lantern.", ROOM_LIVING_ROOM, true);
        self.items[3] = item("elvish sword", "An ancient elvish sword of great antiquity. It faintly glows with blue light when dangers lurk nearby.", ROOM_LIVING_ROOM, true);
        self.items[4] = item("persian rug", "An ornate oriental rug lying in the center of the living room.", ROOM_LIVING_ROOM, false);
        self.items[5] = item("trap door", "A closed wooden trap door beneath the rug.", ROOM_LIVING_ROOM, false);
        self.items[6] = item("bottle of water", "A clear glass bottle filled with cool water.", ROOM_KITCHEN, true);
        self.items[7] = item("sack of garlic", "A smelly clove sack of fresh garlic.", ROOM_KITCHEN, true);
        self.items[8] = item("trophy case", "A glass trophy case for displaying precious treasures.", ROOM_LIVING_ROOM, false);
        self.items[9] = item("nasty troll", "A ferocious armed troll brandishing a bloody axe!", ROOM_TROLL_ROOM, false);
        self.items[10] = item("bloody axe", "A heavy battle axe stained with dried blood.", ROOM_TROLL_ROOM, false);
        self.items[11] = item("platinum bar", "A heavy bar of pure glittering platinum!", ROOM_MAZE, true);
        self.items[12] = item("gold coins", "A leather pouch filled with rare ancient gold coins!", ROOM_CANYON_VIEW, true);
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
        // Navigation Commands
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
        else if has("open window") {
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
            let target = if lower.starts_with("take ") { &lower[5..] } else { &lower[4..] };
            let mut found = false;
            for i in 0..MAX_ITEMS {
                // An item without a name matches nothing (strstr(NULL) in the C)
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
        } else {
            self.print("I don't understand that command. Type 'help' for ideas.");
        }

        // Update score header
        let stat = CString::new(format!("Score: {}   Moves: {}", self.score, self.moves)).unwrap_or_default();
        // SAFETY: the game's label
        unsafe { gtk::gtk_label_set_text(self.score_label.cast(), stat.as_ptr()) };
    }
}

unsafe extern "C" fn on_entry_activate(entry: *mut gtk::GtkEntry, data: *mut c_void) {
    if data.is_null() {
        return;
    }
    let g = &mut *(data as *mut ZorkGame);

    let text = gtk::gtk_editable_get_text(entry.cast());
    if !text.is_null() && *text != 0 {
        let text = CStr::from_ptr(text).to_owned();
        // Add to history
        if g.history.len() >= MAX_HISTORY {
            g.history.remove(0);
        }
        g.history.push(text.clone());
        g.history_pos = g.history.len() as i32;

        g.execute_command(text.to_bytes());
        gtk::gtk_editable_set_text(entry.cast(), c"".as_ptr());
    }
}

unsafe extern "C" fn on_entry_key_press(_controller: *mut gtk::GtkEventControllerKey, keyval: c_uint, _keycode: c_uint,
                                        _state: gdk::GdkModifierType, data: *mut c_void) -> Gboolean {
    if data.is_null() {
        return FALSE;
    }
    let g = &mut *(data as *mut ZorkGame);
    let count = g.history.len() as i32;

    if keyval == gdk::GDK_KEY_Up as c_uint {
        if count > 0 && g.history_pos > 0 {
            g.history_pos -= 1;
            gtk::gtk_editable_set_text(g.entry.cast(), g.history[g.history_pos as usize].as_ptr());
            gtk::gtk_editable_set_position(g.entry.cast(), -1);
            return TRUE;
        }
    } else if keyval == gdk::GDK_KEY_Down as c_uint {
        if g.history_pos < count - 1 {
            g.history_pos += 1;
            gtk::gtk_editable_set_text(g.entry.cast(), g.history[g.history_pos as usize].as_ptr());
            gtk::gtk_editable_set_position(g.entry.cast(), -1);
            return TRUE;
        } else if g.history_pos == count - 1 {
            g.history_pos += 1;
            gtk::gtk_editable_set_text(g.entry.cast(), c"".as_ptr());
            return TRUE;
        }
    }
    FALSE
}

unsafe extern "C" fn on_zork_destroy(data: *mut c_void) {
    if !data.is_null() {
        drop(Box::from_raw(data as *mut ZorkGame));
    }
}

type ActivateHandler = unsafe extern "C" fn(*mut gtk::GtkEntry, *mut c_void);
type KeyHandler =
    unsafe extern "C" fn(*mut gtk::GtkEventControllerKey, c_uint, c_uint, gdk::GdkModifierType, *mut c_void) -> Gboolean;

unsafe fn connect(object: *mut c_void, signal: &CStr, handler: unsafe extern "C" fn(), data: *mut c_void) {
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None, 0);
}

/// The Zork tab
///
/// # Safety
/// `app` is the application's data (or NULL), alive as long as the tab.
#[no_mangle]
pub unsafe extern "C" fn game_zork_create_tab(app: *mut AppData) -> *mut Widget {
    let g = Box::into_raw(Box::new(ZorkGame { app, text_view: std::ptr::null_mut(), text_buf: std::ptr::null_mut(),
                                              entry: std::ptr::null_mut(), score_label: std::ptr::null_mut(),
                                              current_room: ROOM_WEST_OF_HOUSE, score: 0, moves: 0,
                                              lantern_lit: false, rug_moved: false, trapdoor_open: false,
                                              mailbox_open: false, window_open: false, troll_alive: true,
                                              game_over: false, items: [Item::default(); MAX_ITEMS],
                                              history: Vec::new(), history_pos: 0 }));
    (*g).init_items();

    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    gtk::gtk_widget_set_vexpand(bx, TRUE);
    gtk::gtk_widget_set_hexpand(bx, TRUE);

    // Header
    let header = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 12);
    gtk::gtk_widget_set_margin_start(header, 12);
    gtk::gtk_widget_set_margin_end(header, 12);
    gtk::gtk_widget_set_margin_top(header, 8);
    gtk::gtk_widget_set_margin_bottom(header, 8);

    let title = gtk::gtk_label_new(c"<b>ZORK: THE GREAT UNDERGROUND EMPIRE</b>".as_ptr());
    gtk::gtk_label_set_use_markup(title.cast(), TRUE);
    gtk::gtk_box_append(header.cast(), title);

    (*g).score_label = gtk::gtk_label_new(c"Score: 0   Moves: 0".as_ptr());
    gtk::gtk_widget_set_hexpand((*g).score_label, TRUE);
    gtk::gtk_box_append(header.cast(), (*g).score_label);

    gtk::gtk_box_append(bx.cast(), header);

    // Terminal Scrolled Window
    let scroll = gtk::gtk_scrolled_window_new();
    gtk::gtk_widget_set_vexpand(scroll, TRUE);
    gtk::gtk_widget_set_hexpand(scroll, TRUE);

    let tv = gtk::gtk_text_view_new();
    (*g).text_view = tv;
    gtk::gtk_text_view_set_editable(tv.cast(), FALSE);
    gtk::gtk_text_view_set_cursor_visible(tv.cast(), FALSE);
    gtk::gtk_text_view_set_wrap_mode(tv.cast(), gtk::GTK_WRAP_WORD_CHAR);
    gtk::gtk_text_view_set_left_margin(tv.cast(), 14);
    gtk::gtk_text_view_set_right_margin(tv.cast(), 14);
    gtk::gtk_text_view_set_top_margin(tv.cast(), 12);
    gtk::gtk_text_view_set_bottom_margin(tv.cast(), 12);
    gtk::gtk_text_view_set_monospace(tv.cast(), TRUE);

    (*g).text_buf = gtk::gtk_text_view_get_buffer(tv.cast());
    gtk::gtk_scrolled_window_set_child(scroll.cast(), tv);
    gtk::gtk_box_append(bx.cast(), scroll);

    // Command prompt input box at bottom
    let input_box = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 6);
    gtk::gtk_widget_set_margin_start(input_box, 14);
    gtk::gtk_widget_set_margin_end(input_box, 14);
    gtk::gtk_widget_set_margin_top(input_box, 6);
    gtk::gtk_widget_set_margin_bottom(input_box, 10);

    let prompt_lbl = gtk::gtk_label_new(c">".as_ptr());
    gtk::gtk_box_append(input_box.cast(), prompt_lbl);

    let entry = gtk::gtk_entry_new();
    (*g).entry = entry;
    gtk::gtk_widget_set_hexpand(entry, TRUE);
    gtk::gtk_entry_set_placeholder_text(entry.cast(),
                                        c"Type a command (e.g. look, n, s, take lamp, open mailbox, help)...".as_ptr());
    connect(entry.cast(), c"activate",
            std::mem::transmute::<ActivateHandler, unsafe extern "C" fn()>(on_entry_activate), g.cast());

    let entry_ctrl = gtk::gtk_event_controller_key_new();
    connect(entry_ctrl.cast(), c"key-pressed",
            std::mem::transmute::<KeyHandler, unsafe extern "C" fn()>(on_entry_key_press), g.cast());
    gtk::gtk_widget_add_controller(entry, entry_ctrl);

    gtk::gtk_box_append(input_box.cast(), entry);
    gtk::gtk_box_append(bx.cast(), input_box);

    // Welcome message and room description
    let game = &*g;
    game.print("============================================================");
    game.print("           ZORK I: The Great Underground Empire");
    game.print("    Copyright (c) 1981, 1982, 1983 Infocom, Inc.");
    game.print("============================================================");
    game.describe_room();

    gobject::g_object_set_data_full(bx.cast(), c"zork-data".as_ptr(), g.cast(), Some(on_zork_destroy));
    gobject::g_object_set_data(bx.cast(), c"game-focus-widget".as_ptr(), entry.cast());

    bx
}
