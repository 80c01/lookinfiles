//! Games mode (games/games.rs): the secret sequence that unlocks it, the
//! games listed in the explorer's Games view with their preview summaries,
//! and the game tabs of the notebook (launched, closed, kept with their
//! workspace while another one is shown).

#![forbid(unsafe_code)]

use crate::core::app_events::{app_emit, notice};
use crate::core::app_events::{APP_EVENT_CHROME_CHANGED, APP_EVENT_LAYOUT_REBUILT};
use crate::core::app_types::{App, VirtualLayout};
use crate::explorer::explorer_row::RowObj;
use crate::explorer::tree_nav::{
    block_selection_handler, tree_nav_reveal, tree_nav_select_first, tree_nav_selected_row, tree_nav_set_view,
    tree_nav_tree,
};
use crate::games::game_belote::game_belote_create_tab;
use crate::games::game_cards::game_cards_create_tab;
use crate::games::game_chess::game_chess_create_tab;
use crate::games::game_fighter::game_fighter_create_tab;
use crate::games::game_pacman::game_pacman_create_tab;
use crate::games::game_space::game_space_create_tab;
use crate::games::game_tarot::game_tarot_create_tab;
use crate::games::game_tetris::game_tetris_create_tab;
use crate::games::game_zork::game_zork_create_tab;
use crate::gettext::{ctr_static_cstr, tr};
use crate::gtk_glue::{rust_data, set_rust_data};
use crate::theme::icons::glyph_image;
use crate::theme::palette::{palette_color, PAL_ACCENT_FG};
use crate::widgets::focus_route::{mark_focus, page_focus};
use gtk4 as gtk;
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::RefCell;
use std::ffi::{c_int, CStr};
use std::rc::Rc;

use crate::core::app_types::SIDEBAR_VIEW_GAMES;

/// Longest pause allowed between two keys of the secret sequence
const SEQUENCE_KEY_TIMEOUT_US: i64 = 1000 * 1000;
/// Longest time allowed to type the whole secret sequence
const SEQUENCE_TOTAL_TIMEOUT_US: i64 = 4000 * 1000;
/// Length of "UUDDLRLRABE"
const SEQUENCE_LEN: usize = 11;
/// The tokens kept (the C's 32-byte buffer and its nul)
const HISTORY_MAX: usize = 31;

thread_local! {
    /// The secret sequence's tokens typed, with when each one was
    static HISTORY: RefCell<Vec<(u8, i64)>> = const { RefCell::new(Vec::new()) };
}

fn history_reset() {
    HISTORY.with(|h| h.borrow_mut().clear());
}

fn emit(app: App, event: c_int) {
    app_emit(app, event);
}

/// The application's preview notebook
fn notebook_of(app: App) -> Option<gtk::Notebook> {
    app.notebook.get().and_then(|w| w.downcast().ok())
}

pub fn games_init(app: App) {
    app.game_mode_unlocked.set(false);
    app.game_mode_just_unlocked.set(false);
}

/// The token of a key of the sequence: U, D, L, R, A, B, E (Enter), X (other)
fn token_of(keyval: gdk::Key) -> u8 {
    use gdk::Key;
    let is = |keys: &[Key]| keys.contains(&keyval);
    if is(&[Key::Up, Key::KP_Up, Key::k, Key::K]) {
        b'U'
    } else if is(&[Key::Down, Key::KP_Down, Key::j, Key::J]) {
        b'D'
    } else if is(&[Key::Left, Key::KP_Left, Key::h, Key::H]) {
        b'L'
    } else if is(&[Key::Right, Key::KP_Right, Key::l, Key::L]) {
        b'R'
    } else if is(&[Key::a, Key::A]) {
        b'A'
    } else if is(&[Key::b, Key::B]) {
        b'B'
    } else if is(&[Key::Return, Key::KP_Enter, Key::ISO_Enter, Key::space]) {
        b'E'
    } else {
        b'X'
    }
}

/// A key typed in the help panel or the user guide: the Konami sequence (Up Up
/// Down Down Left Right Left Right A B Return, or B A Return) unlocks the
/// Games mode. The sequence restarts when a key comes more than
/// SEQUENCE_KEY_TIMEOUT_US after the previous one, and must be typed within
/// SEQUENCE_TOTAL_TIMEOUT_US.
pub fn games_check_help_key(app: App, keyval: gdk::Key, state: gdk::ModifierType) -> bool {
    use gdk::Key;

    // Ignored when Ctrl, Alt or Super are held
    if state.intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK | gdk::ModifierType::SUPER_MASK) {
        history_reset();
        return false;
    }

    // Modifiers pressed alone do not reset the history
    let modifiers = [
        Key::Shift_L,
        Key::Shift_R,
        Key::Control_L,
        Key::Control_R,
        Key::Alt_L,
        Key::Alt_R,
        Key::Super_L,
        Key::Super_R,
        Key::Caps_Lock,
        Key::Num_Lock,
    ];
    if modifiers.contains(&keyval) {
        return false;
    }

    let token = token_of(keyval);
    if token == b'X' {
        history_reset();
        return false;
    }

    let now = glib::monotonic_time();
    let matched = HISTORY.with(|h| {
        let mut h = h.borrow_mut();
        if let Some(&(_, last)) = h.last() {
            if now - last > SEQUENCE_KEY_TIMEOUT_US {
                h.clear();
            }
        }
        if h.len() >= HISTORY_MAX {
            h.remove(0);
        }
        h.push((token, now));
        let tokens: Vec<u8> = h.iter().map(|&(t, _)| t).collect();
        let matched = (tokens.ends_with(b"UUDDLRLRABE") || tokens.ends_with(b"UUDDLRLRBAE"))
            && now - h[h.len() - SEQUENCE_LEN].1 <= SEQUENCE_TOTAL_TIMEOUT_US;
        if matched {
            h.clear();
        }
        matched
    });
    if !matched {
        return false;
    }

    let (help_window, left_vbox) = {
        app.game_mode_unlocked.set(true);
        app.game_mode_just_unlocked.set(true);
        if app.current_ws.get() >= 0 && app.current_ws.get() < app.num_workspaces.get() {
            app.workspaces[app.current_ws.get() as usize].games_unlocked.set(true);
        }
        (app.help_window.get(), app.left_vbox.get())
    };

    // The keyboard shortcuts cheat sheet closed if open
    if let Some(help) = help_window.filter(|h| h.get_visible()) {
        help.set_visible(false);
        emit(app, APP_EVENT_LAYOUT_REBUILT);
    }

    // The explorer panel shown
    if let Some(left) = left_vbox.filter(|l| !l.get_visible()) {
        left.set_visible(true);
        emit(app, APP_EVENT_LAYOUT_REBUILT);
    }

    // The notebook back from the user guide to page 0 (Preview) for the game details
    if let Some(nb) = notebook_of(app) {
        nb.set_current_page(Some(0));
    }

    // The sidebar on the Games view
    tree_nav_set_view(app, SIDEBAR_VIEW_GAMES);
    emit(app, APP_EVENT_CHROME_CHANGED);
    games_refresh(app);

    if let Some(tree_view) = app.tree_view.get() {
        tree_view.grab_focus();
    }

    notice(app, Some(tr("★ Game Mode Unlocked! Select a game to play ★").as_bytes()), false);
    true
}
const SUMMARIES: [(&str, &str); 12] = [
    (
        "game_folder:cards",
        concat!(
            "============================================================\n",
            "                   CARD GAMES COLLECTION\n",
            "============================================================\n\n",
            "Classic tabletop card games rendered with casino green felt!\n\n",
            "Included Games:\n",
            "  1. Blackjack (21)      - Beat the dealer without going bust!\n",
            "  2. Klondike Solitaire  - The timeless 7-column card puzzle.\n",
            "  3. Memory Match        - Flip and pair matching cards.\n",
            "  4. French Tarot        - Bid, call and take tricks, 3 to 5 players.\n",
            "  5. Belote              - Two against two, up to 1000 points.\n\n",
            "▶ Expand folder and select a game, then press ENTER to play!\n",
        ),
    ),
    (
        "game:pacman",
        concat!(
            "============================================================\n",
            "                        PAC-MAN\n",
            "============================================================\n\n",
            "Genre:   Arcade / Maze Classic (1980)\n",
            "Author:  Namco / LookinFiles Retro Arcade\n\n",
            "Objective:\n",
            "  Navigate the maze, eat all pellets and power energizers,\n",
            "  and avoid the colorful ghosts (Blinky, Pinky, Inky, Clyde)!\n",
            "  Eat an Energizer to turn the ghosts blue and munch them for\n",
            "  massive bonus points!\n\n",
            "Controls:\n",
            "  Arrow Keys / WASD : Change Pac-Man's direction\n",
            "  P                 : Pause / Resume game\n",
            "  R                 : Restart game\n",
            "  Ctrl+W            : Close game tab\n\n",
            "▶ Press ENTER or Double-Click to PLAY NOW!\n",
        ),
    ),
    (
        "game:tetris",
        concat!(
            "============================================================\n",
            "                        TETRIS\n",
            "============================================================\n\n",
            "Genre:   Falling Block Puzzle (1984)\n",
            "Author:  Alexey Pajitnov / LookinFiles Retro Arcade\n\n",
            "Objective:\n",
            "  Manipulate falling tetrominoes to create complete horizontal\n",
            "  lines. Cleared lines vanish and grant points. The game speeds\n",
            "  up as your level rises!\n\n",
            "Features:\n",
            "  - Ghost piece drop guide\n",
            "  - Hold piece reserve (Shift / C)\n",
            "  - Next piece preview\n",
            "  - Super Rotation System (SRS) wall kicks\n\n",
            "Controls:\n",
            "  Left / Right      : Move piece\n",
            "  Up                : Rotate clockwise\n",
            "  Down              : Soft drop (faster fall)\n",
            "  Space             : Hard drop (instant lock)\n",
            "  C / Shift         : Hold piece\n",
            "  P                 : Pause / Resume\n",
            "  R                 : Restart game\n",
            "  Ctrl+W            : Close game tab\n\n",
            "▶ Press ENTER or Double-Click to PLAY NOW!\n",
        ),
    ),
    (
        "game:space_commander",
        concat!(
            "============================================================\n",
            "                    SPACE COMMANDER\n",
            "============================================================\n\n",
            "Genre:   Arcade Space Shooter (1978 / 1981)\n",
            "Author:  LookinFiles Retro Arcade\n\n",
            "Objective:\n",
            "  Defend Earth against waves of alien invaders marching down!\n",
            "  Take shelter behind defense bunkers, dodge enemy bombs, and\n",
            "  shoot the mystery Command UFO flying across the top!\n\n",
            "Controls:\n",
            "  Left / Right      : Steer defense ship\n",
            "  Space             : Fire laser cannons\n",
            "  P                 : Pause / Resume\n",
            "  R                 : Restart game\n",
            "  Ctrl+W            : Close game tab\n\n",
            "▶ Press ENTER or Double-Click to PLAY NOW!\n",
        ),
    ),
    (
        "game:street_fighter",
        concat!(
            "============================================================\n",
            "                    STREET FIGHTER\n",
            "============================================================\n\n",
            "Genre:   2D Martial Arts Fighting (1991)\n",
            "Author:  LookinFiles Retro Arcade\n\n",
            "Fighters: Ryu vs Ken\n\n",
            "Objective:\n",
            "  Engage in head-to-head martial arts combat! Deplete your\n",
            "  opponent's health bar across best-of-3 intense rounds!\n\n",
            "Attacks & Moves:\n",
            "  Left / Right      : Advance / Retreat (Walk back to block!)\n",
            "  Up                : Jump into the air\n",
            "  Down              : Crouch\n",
            "  A or J            : Fast Punch\n",
            "  S or K            : Power Kick\n",
            "  D or L            : Hadoken (Energy Fireball projectile!)\n",
            "  W or I            : Shoryuken (Dragon Uppercut!)\n",
            "  R                 : Rematch / Restart\n",
            "  Ctrl+W            : Close game tab\n\n",
            "▶ Press ENTER or Double-Click to FIGHT!\n",
        ),
    ),
    (
        "game:chess",
        concat!(
            "============================================================\n",
            "                        CHESS\n",
            "============================================================\n\n",
            "Genre:   Grand Strategy Board Game (Classic)\n",
            "Author:  LookinFiles Intelligent Chess Engine\n\n",
            "Features:\n",
            "  - Play White vs built-in Minimax AI or 2-player local mode\n",
            "  - Full standard chess rules: Castling, En Passant, Promotion\n",
            "  - Check, Checkmate and Stalemate detection\n",
            "  - Legal move highlights\n",
            "  - Move history and captured piece displays\n\n",
            "Controls:\n",
            "  Mouse Click       : Select piece / destination square\n",
            "  Arrow Keys        : Move cursor square\n",
            "  Space / Enter     : Select piece or execute move\n",
            "  R                 : New Game\n",
            "  Ctrl+W            : Close game tab\n\n",
            "▶ Press ENTER or Double-Click to PLAY CHESS!\n",
        ),
    ),
    (
        "game:cards_blackjack",
        concat!(
            "============================================================\n",
            "                   BLACKJACK (21)\n",
            "============================================================\n\n",
            "Genre:   Casino Card Game\n\n",
            "Objective:\n",
            "  Get a card total closer to 21 than the dealer without going\n",
            "  over. Dealer stands on 17. Blackjack pays 3 to 2!\n\n",
            "Actions:\n",
            "  Deal, Hit, Stand, Double Down, Change Bet ($10, $25, $50, $100)\n\n",
            "▶ Press ENTER or Double-Click to DEAL!\n",
        ),
    ),
    (
        "game:cards_solitaire",
        concat!(
            "============================================================\n",
            "                 KLONDIKE SOLITAIRE\n",
            "============================================================\n\n",
            "Genre:   Card Patience Puzzle\n\n",
            "Objective:\n",
            "  Build 4 foundation piles from Ace up to King by suit.\n",
            "  Stack tableau columns descending in alternating colors.\n\n",
            "Deals:\n",
            "  Random            : any deal, some cannot be won\n",
            "  Easy, Medium, Hard: always winnable, by how far obvious moves go\n\n",
            "Controls:\n",
            "  Mouse Click       : Draw, select and move cards\n",
            "  U / Ctrl+Z        : Undo\n",
            "  R                 : New Game\n",
            "  Ctrl+W            : Close game tab\n\n",
            "▶ Press ENTER or Double-Click to PLAY SOLITAIRE!\n",
        ),
    ),
    (
        "game:cards_memory",
        concat!(
            "============================================================\n",
            "                    MEMORY MATCH\n",
            "============================================================\n\n",
            "Genre:   Concentration / Memory Card Game\n\n",
            "Objective:\n",
            "  Turn over two cards at a time to find all matching pairs\n",
            "  in as few attempts as possible!\n\n",
            "▶ Press ENTER or Double-Click to TEST YOUR MEMORY!\n",
        ),
    ),
    (
        "game:cards_tarot",
        concat!(
            "============================================================\n",
            "                    FRENCH TAROT\n",
            "============================================================\n\n",
            "Genre:   Trick-Taking Card Game, 78 cards\n\n",
            "Players: 3, 4 or 5 (you and the computer)\n\n",
            "Objective:\n",
            "  The highest bidder, the taker, plays against all the others and\n",
            "  needs 56, 51, 41 or 36 points of 91, with 0, 1, 2 or 3 oudlers\n",
            "  (trumps 1 and 21, the Excuse). With 5 players, the taker calls\n",
            "  a king: its holder is a secret partner.\n\n",
            "Bids:\n",
            "  Small (x1), Guard (x2) : the taker exchanges cards with the dog\n",
            "  Guard Without (x4)     : the dog, unseen, counts for the taker\n",
            "  Guard Against (x6)     : the dog, unseen, counts for the others\n\n",
            "Rules:\n",
            "  Follow suit, else play a trump; go over the trumps played.\n",
            "  K, Q, N (Knight), J are worth 4.5, 3.5, 2.5 and 1.5 points.\n\n",
            "Controls:\n",
            "  Mouse Click       : Play a card, or do not wait for the others\n",
            "  Left / Right      : Choose a card, Enter plays it\n",
            "  1 to 5            : Buttons (bids, called card...)\n",
            "  R                 : New Game\n",
            "  Ctrl+W            : Close game tab\n\n",
            "▶ Press ENTER or Double-Click to PLAY TAROT!\n",
        ),
    ),
    (
        "game:cards_belote",
        concat!(
            "============================================================\n",
            "                       BELOTE\n",
            "============================================================\n\n",
            "Genre:   Trick-Taking Card Game, 32 cards\n\n",
            "Players: 4, two against two (Bruno plays with you)\n\n",
            "Objective:\n",
            "  Be the first side at 1000 points. Who takes chooses the trump\n",
            "  suit, and their side must win more points than the other one;\n",
            "  else the other side scores all 162 points of the deal.\n\n",
            "Bids:\n",
            "  First round  : take the suit of the card turned up, or pass\n",
            "  Second round : take any other suit, or pass\n\n",
            "Rules:\n",
            "  Follow suit; else play a trump, unless your partner holds the\n",
            "  trick. Always go over the trumps played, when you can.\n",
            "  Trumps : J 20, 9 14, A 11, 10 10, K 4, Q 3, 8 and 7 0\n",
            "  Others : A 11, 10 10, K 4, Q 3, J 2, 9, 8 and 7 0\n",
            "  Last trick 10, King and Queen of trumps (belote) 20,\n",
            "  every trick 90 more.\n\n",
            "Controls:\n",
            "  Mouse Click       : Play a card, or do not wait for the others\n",
            "  Left / Right      : Choose a card, Enter plays it\n",
            "  1 to 4            : Buttons (pass, take)\n",
            "  R                 : New Game\n",
            "  Ctrl+W            : Close game tab\n\n",
            "▶ Press ENTER or Double-Click to PLAY BELOTE!\n",
        ),
    ),
    (
        "game:zork",
        concat!(
            "============================================================\n",
            "         ZORK: THE GREAT UNDERGROUND EMPIRE\n",
            "============================================================\n\n",
            "Genre:   Interactive Fiction / Text Adventure (1977)\n",
            "Author:  Infocom / Tim Anderson, Marc Blank, Bruce Daniels, Dave Lebling\n\n",
            "Description:\n",
            "  You stand in an open field west of a white house, with a boarded\n",
            "  front door. A small mailbox rests nearby.\n\n",
            "  Explore the dark dungeon caverns, solve tricky puzzles, find\n",
            "  precious treasures, wield the glowing elvish sword against the\n",
            "  vicious troll, and beware of the dark -- for you are likely\n",
            "  to be eaten by a Grue!\n\n",
            "Controls:\n",
            "  Type commands in the interactive terminal prompt:\n",
            "  - Navigation: north (n), south (s), east (e), west (w), up, down\n",
            "  - Actions:    look, examine <item>, inventory (i), take <item>\n",
            "  - Mechanics:  open <box>, read <leaflet>, turn on lamp\n",
            "  - Combat:     kill troll with sword\n",
            "  - History:    Up / Down arrow keys cycle command history\n\n",
            "▶ Press ENTER or Double-Click to ENTER THE EMPIRE!\n",
        ),
    ),
];

/// The glyph of a game's row and its badge: its genre (or count) in the
/// accent colour
fn set_game_badge(row: &RowObj, glyph: &str, text: &[u8]) {
    row.set_glyph(glyph);
    let color = palette_color(PAL_ACCENT_FG as c_int);
    let text = String::from_utf8_lossy(text);
    row.set_badge(format!(
        "<span foreground=\"{}\">{}</span>",
        glib::markup_escape_text(color.as_str()),
        glib::markup_escape_text(&text)
    ));
}

fn game_row(parent: &RowObj, name: &str, label: &[u8], path: &str, genre: &CStr) {
    if let Some(row) = parent.append("game", name, label, path) {
        set_game_badge(&row, "applications-games", genre.to_bytes());
    }
}

/// The games, appended to the explorer's root
pub fn games_append_rows(root: &RowObj) {
    let chess = tr("Chess");
    let cards = tr("Card Games");
    let count = tr("5 games");
    let solitaire = tr("Klondike Solitaire");
    let memory = tr("Memory Match");
    let tarot = tr("French Tarot");
    let belote = tr("Belote");

    game_row(root, "pacman", b"Pac-Man", "game:pacman", ctr_static_cstr("game genre", "Arcade"));
    game_row(root, "tetris", b"Tetris", "game:tetris", ctr_static_cstr("game genre", "Puzzle"));
    game_row(
        root,
        "space_commander",
        b"Space Commander",
        "game:space_commander",
        ctr_static_cstr("game genre", "Arcade"),
    );
    game_row(
        root,
        "street_fighter",
        b"Street Fighter",
        "game:street_fighter",
        ctr_static_cstr("game genre", "Fighting"),
    );
    game_row(root, "chess", chess.as_bytes(), "game:chess", ctr_static_cstr("game genre", "Board"));

    // Card games: an expandable folder
    if let Some(folder) = root.append_container("game_folder", "card_games", cards.as_bytes(), "game_folder:cards") {
        set_game_badge(&folder, "folder", count.as_bytes());
        game_row(
            &folder,
            "cards_blackjack",
            b"Blackjack (21)",
            "game:cards_blackjack",
            ctr_static_cstr("game genre", "Cards"),
        );
        game_row(
            &folder,
            "cards_solitaire",
            solitaire.as_bytes(),
            "game:cards_solitaire",
            ctr_static_cstr("game genre", "Cards"),
        );
        game_row(
            &folder,
            "cards_memory",
            memory.as_bytes(),
            "game:cards_memory",
            ctr_static_cstr("game genre", "Cards"),
        );
        game_row(&folder, "cards_tarot", tarot.as_bytes(), "game:cards_tarot", ctr_static_cstr("game genre", "Cards"));
        game_row(
            &folder,
            "cards_belote",
            belote.as_bytes(),
            "game:cards_belote",
            ctr_static_cstr("game genre", "Cards"),
        );
    }

    game_row(
        root,
        "zork",
        b"Zork: The Great Underground Empire",
        "game:zork",
        ctr_static_cstr("game genre", "Adventure"),
    );
}

/// The Games view filled again, the selection kept when it still is there
pub fn games_refresh(app: App) {
    if app.sidebar_view.get() != SIDEBAR_VIEW_GAMES {
        return;
    }
    let Some(tree) = tree_nav_tree(app) else { return };

    let sel_path = tree_nav_selected_row(app).map(|r| r.path_bytes()).filter(|p| !p.is_empty());

    block_selection_handler(app, true);
    tree.clear();
    games_append_rows(&tree.root());
    block_selection_handler(app, false);

    let row = sel_path.and_then(|p| tree.root().find_by_path(p));
    if !row.is_some_and(|row| tree_nav_reveal(app, &row)) {
        tree_nav_select_first(app);
    }
    emit(app, APP_EVENT_CHROME_CHANGED);
}

/// The preview summary card of a game's row
pub fn games_preview_summary(row: &RowObj) -> String {
    let path = row.path_bytes();
    if let Some((_, text)) = SUMMARIES.iter().find(|(prefix, _)| path.starts_with(prefix.as_bytes())) {
        return text.to_string();
    }
    String::from_utf8_lossy(&crate::glib::printf_s(&tr("Game: %s\nPress Enter to play!\n"), &row.name_bytes()))
        .into_owned()
}

/// The selected row run: a game launched, the card games folder opened or
/// closed
pub fn games_activate_selected(app: App) {
    let Some(tree) = tree_nav_tree(app) else { return };
    let Some(row) = tree.selected() else { return };
    if row.is("game_folder") {
        tree.toggle_expanded(&row);
        return;
    }
    games_launch(app, &row.path_bytes());
}

/// A game tab closed
pub fn games_close_tab(app: App, page: &gtk::Widget) {
    let Some(nb) = notebook_of(app) else { return };
    if let Some(i) = nb.page_num(page) {
        nb.remove_page(Some(i));
    }
}

fn is_game_tab(page: &gtk::Widget) -> bool {
    games_tab_id(page).is_some()
}

/// The game id of a game tab ("game:chess"...)
pub fn games_tab_id(page: &gtk::Widget) -> Option<String> {
    rust_data::<_, String>(page, "game-id").map(|id| id.as_ref().clone())
}

/// The tab shown closed when it is a game's: whether it was
pub fn games_tab_close_shown(app: App) -> bool {
    let Some(nb) = notebook_of(app) else { return false };
    let Some(page) = nb.current_page().and_then(|cur| nb.nth_page(Some(cur))) else { return false };
    if is_game_tab(&page) {
        games_close_tab(app, &page);
        return true;
    }
    false
}

/// The game tabs of a workspace hidden: kept aside with it
pub fn games_workspace_hidden(app: App, ws: &VirtualLayout) {
    let Some(nb) = notebook_of(app) else { return };
    for i in (0..nb.n_pages()).rev() {
        let Some(page) = nb.nth_page(Some(i)) else { continue };
        if !is_game_tab(&page) {
            continue;
        }
        // The list's reference
        ws.game_pages.insert_held(0, &page);
        nb.remove_page(Some(i));
    }
}

/// The game tabs of a workspace shown again
pub fn games_workspace_shown(app: App, ws: &VirtualLayout) {
    let Some(nb) = notebook_of(app) else { return };
    for page in ws.game_pages.take() {
        let label = rust_data::<_, gtk::Widget>(&page, "game-tab-label");
        nb.append_page(&page, label.as_deref());
    }
}

/// A workspace removed: its game tabs too
pub fn games_workspace_removed(app: App, ws: &VirtualLayout) {
    if app.current_ws.get() >= 0
        && app.current_ws.get() < app.num_workspaces.get()
        && std::ptr::eq(ws, &app.workspaces[app.current_ws.get() as usize])
    {
        games_workspace_hidden(app, ws);
    }
    ws.game_pages.clear();
}

/// A game launched in a tab, or its tab shown when it is open
pub fn games_launch(app: App, game_id: &[u8]) {
    let Some(nb) = notebook_of(app) else { return };
    let id = String::from_utf8_lossy(game_id).into_owned();

    // Already open in a tab: shown
    for i in 0..nb.n_pages() {
        let Some(page) = nb.nth_page(Some(i)) else { continue };
        if games_tab_id(&page).as_deref() == Some(id.as_str()) {
            nb.set_current_page(Some(i));
            if let Some(w) = page_focus(&page) {
                w.grab_focus();
            }
            return;
        }
    }

    let (content, tab_title): (gtk::Widget, String) = match id.as_str() {
        "game:pacman" => (game_pacman_create_tab(app), "Pac-Man".into()),
        "game:tetris" => (game_tetris_create_tab(app), "Tetris".into()),
        "game:space_commander" => (game_space_create_tab(app), "Space Commander".into()),
        "game:street_fighter" => (game_fighter_create_tab(app), "Street Fighter".into()),
        "game:chess" => (game_chess_create_tab(app), tr("Chess").to_string_lossy().into_owned()),
        "game:cards_blackjack" => (game_cards_create_tab(app, Some("blackjack")), "Blackjack".into()),
        "game:cards_solitaire" => {
            (game_cards_create_tab(app, Some("solitaire")), tr("Solitaire").to_string_lossy().into_owned())
        }
        "game:cards_memory" => {
            (game_cards_create_tab(app, Some("memory")), tr("Memory Match").to_string_lossy().into_owned())
        }
        "game:cards_tarot" => (game_tarot_create_tab(app), tr("French Tarot").to_string_lossy().into_owned()),
        "game:cards_belote" => (game_belote_create_tab(app), tr("Belote").to_string_lossy().into_owned()),
        "game:zork" => (game_zork_create_tab(app), "Zork".into()),
        _ => return,
    };

    set_rust_data(&content, "game-id", Rc::new(id));
    set_rust_data(&content, "app-data", Rc::new(app));

    // Tab header: icon and title; closed with Ctrl+W or a middle click
    let tab_header = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    tab_header.append(&glyph_image(Some(b"applications-games")));
    tab_header.append(&gtk::Label::new(Some(&tab_title)));
    let mclick = gtk::GestureClick::new();
    mclick.set_button(gdk::BUTTON_MIDDLE);
    let page = content.downgrade();
    mclick.connect_released(move |gesture, _, _, _| {
        gesture.set_state(gtk::EventSequenceState::Claimed);
        if let Some(page) = page.upgrade() {
            games_close_tab(app, &page);
        }
    });
    tab_header.add_controller(mclick);

    // Kept with the page while its workspace is hidden
    set_rust_data(&content, "game-tab-label", Rc::new(tab_header.clone().upcast::<gtk::Widget>()));

    let page_idx = nb.append_page(&content, Some(&tab_header));
    nb.set_current_page(Some(page_idx));

    if let Some(w) = page_focus(&content) {
        mark_focus(&w);
        w.grab_focus();
    }
}
