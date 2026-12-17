//! Games mode (src/games/games.h): the secret sequence that unlocks it, the
//! games listed in the explorer's Games view with their preview summaries,
//! and the game tabs of the notebook (launched, closed, kept with their
//! workspace while another one is shown).
//!
//! Written on the C API of GTK, as the C was.

use crate::explorer::explorer_tree::{explorer_tree_clear, explorer_tree_get_root, explorer_tree_toggle_expanded};
use crate::explorer::tree_nav::{explorer_set_view, reveal_row, select_first_row, tree_nav_block_selection_handler,
                                tree_nav_selected, tree_nav_unblock_selection_handler};
use crate::core::app_events::{app_emit, app_notice};
use crate::core::app_types::{AppData, VirtualLayout};
use crate::explorer::explorer_row::{explorer_row_append, explorer_row_append_container, explorer_row_find_by_path,
                                    explorer_row_is, ExplorerRow};
use crate::games::game_cards::game_cards_create_tab;
use crate::games::game_chess::game_chess_create_tab;
use crate::games::game_fighter::game_fighter_create_tab;
use crate::games::game_pacman::game_pacman_create_tab;
use crate::games::game_space::game_space_create_tab;
use crate::games::game_tetris::game_tetris_create_tab;
use crate::games::game_zork::game_zork_create_tab;
use crate::gettext::{ctr_static, tr};
use crate::theme::icons::glyph_image_new;
use crate::theme::palette::{palette_color, PAL_ACCENT_FG};
use crate::widgets::focus_route::focus_route_mark_focus;
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use std::cell::RefCell;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::ptr::null_mut;

type Widget = gtk::GtkWidget;
type Gboolean = glib::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

const APP_EVENT_CHROME_CHANGED: c_int = 0; // app_events.h
const APP_EVENT_LAYOUT_REBUILT: c_int = 4;
const SIDEBAR_VIEW_GAMES: c_int = 4; // app_types.h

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

/// # Safety
/// `app` is NULL or the application's data.
#[no_mangle]
pub unsafe extern "C" fn games_init(app: *mut AppData) {
    if app.is_null() {
        return;
    }
    (*app).game_mode_unlocked = FALSE;
    (*app).game_mode_just_unlocked = FALSE;
}

const fn key(k: c_int) -> c_uint {
    k as c_uint
}

/// The token of a key of the sequence: U, D, L, R, A, B, E (Enter), X (other)
fn token_of(keyval: c_uint) -> u8 {
    let is = |keys: &[c_int]| keys.iter().any(|&k| keyval == key(k));
    if is(&[gdk::GDK_KEY_Up, gdk::GDK_KEY_KP_Up, gdk::GDK_KEY_k, gdk::GDK_KEY_K]) {
        b'U'
    } else if is(&[gdk::GDK_KEY_Down, gdk::GDK_KEY_KP_Down, gdk::GDK_KEY_j, gdk::GDK_KEY_J]) {
        b'D'
    } else if is(&[gdk::GDK_KEY_Left, gdk::GDK_KEY_KP_Left, gdk::GDK_KEY_h, gdk::GDK_KEY_H]) {
        b'L'
    } else if is(&[gdk::GDK_KEY_Right, gdk::GDK_KEY_KP_Right, gdk::GDK_KEY_l, gdk::GDK_KEY_L]) {
        b'R'
    } else if is(&[gdk::GDK_KEY_a, gdk::GDK_KEY_A]) {
        b'A'
    } else if is(&[gdk::GDK_KEY_b, gdk::GDK_KEY_B]) {
        b'B'
    } else if is(&[gdk::GDK_KEY_Return, gdk::GDK_KEY_KP_Enter, gdk::GDK_KEY_ISO_Enter, gdk::GDK_KEY_space]) {
        b'E'
    } else {
        b'X'
    }
}

/// A key typed in the help panel or the user guide: the Konami sequence
/// (Up Up Down Down Left Right Left Right A B Return, or B A Return)
/// unlocks the Games mode. The sequence restarts when a key comes more than
/// SEQUENCE_KEY_TIMEOUT_US after the previous one, and must be typed within
/// SEQUENCE_TOTAL_TIMEOUT_US.
///
/// # Safety
/// `app` is NULL or the application's data.
#[no_mangle]
pub unsafe extern "C" fn games_check_help_key(app: *mut AppData, keyval: c_uint, state: gdk::GdkModifierType)
                                              -> Gboolean {
    if app.is_null() {
        return FALSE;
    }

    // Ignored when Ctrl, Alt or Super are held
    if state & (gdk::GDK_CONTROL_MASK | gdk::GDK_ALT_MASK | gdk::GDK_SUPER_MASK) != 0 {
        history_reset();
        return FALSE;
    }

    // Modifiers pressed alone do not reset the history
    let modifiers = [gdk::GDK_KEY_Shift_L, gdk::GDK_KEY_Shift_R, gdk::GDK_KEY_Control_L, gdk::GDK_KEY_Control_R,
                     gdk::GDK_KEY_Alt_L, gdk::GDK_KEY_Alt_R, gdk::GDK_KEY_Super_L, gdk::GDK_KEY_Super_R,
                     gdk::GDK_KEY_Caps_Lock, gdk::GDK_KEY_Num_Lock];
    if modifiers.iter().any(|&k| keyval == key(k)) {
        return FALSE;
    }

    let token = token_of(keyval);
    if token == b'X' {
        history_reset();
        return FALSE;
    }

    let now = glib::g_get_monotonic_time();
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
        return FALSE;
    }

    let a = &mut *app;
    a.game_mode_unlocked = TRUE;
    a.game_mode_just_unlocked = TRUE;
    if a.current_ws >= 0 && a.current_ws < a.num_workspaces {
        a.workspaces[a.current_ws as usize].games_unlocked = TRUE;
    }

    // The keyboard shortcuts cheat sheet closed if open
    if !a.help_window.is_null() && gtk::gtk_widget_get_visible(a.help_window) != FALSE {
        gtk::gtk_widget_set_visible(a.help_window, FALSE);
        app_emit(app, APP_EVENT_LAYOUT_REBUILT);
    }

    // The explorer panel shown
    if !a.left_vbox.is_null() && gtk::gtk_widget_get_visible(a.left_vbox) == FALSE {
        gtk::gtk_widget_set_visible(a.left_vbox, TRUE);
        app_emit(app, APP_EVENT_LAYOUT_REBUILT);
    }

    // The notebook back from the user guide to page 0 (Preview) for the game details
    if !a.notebook.is_null() {
        gtk::gtk_notebook_set_current_page(a.notebook.cast(), 0);
    }

    // The sidebar on the Games view
    explorer_set_view(app, SIDEBAR_VIEW_GAMES);
    app_emit(app, APP_EVENT_CHROME_CHANGED);
    games_refresh(app);

    if !(*app).tree_view.is_null() {
        gtk::gtk_widget_grab_focus((*app).tree_view);
    }

    app_notice(app, tr("★ Game Mode Unlocked! Select a game to play ★").as_ptr(), FALSE);
    TRUE
}
const SUMMARIES: [(&str, &str); 10] = [
    ("game_folder:cards", concat!(
        "============================================================\n",
        "                   CARD GAMES COLLECTION\n",
        "============================================================\n\n",
        "Classic tabletop card games rendered with casino green felt!\n\n",
        "Included Games:\n",
        "  1. Blackjack (21)      - Beat the dealer without going bust!\n",
        "  2. Klondike Solitaire  - The timeless 7-column card puzzle.\n",
        "  3. Memory Match        - Flip and pair matching cards.\n\n",
        "▶ Expand folder and select a game, then press ENTER to play!\n",
    )),
    ("game:pacman", concat!(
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
    )),
    ("game:tetris", concat!(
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
    )),
    ("game:space_commander", concat!(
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
    )),
    ("game:street_fighter", concat!(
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
    )),
    ("game:chess", concat!(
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
    )),
    ("game:cards_blackjack", concat!(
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
    )),
    ("game:cards_solitaire", concat!(
        "============================================================\n",
        "                 KLONDIKE SOLITAIRE\n",
        "============================================================\n\n",
        "Genre:   Card Patience Puzzle\n\n",
        "Objective:\n",
        "  Build 4 foundation piles from Ace up to King by suit.\n",
        "  Stack tableau columns descending in alternating colors.\n\n",
        "▶ Press ENTER or Double-Click to PLAY SOLITAIRE!\n",
    )),
    ("game:cards_memory", concat!(
        "============================================================\n",
        "                    MEMORY MATCH\n",
        "============================================================\n\n",
        "Genre:   Concentration / Memory Card Game\n\n",
        "Objective:\n",
        "  Turn over two cards at a time to find all matching pairs\n",
        "  in as few attempts as possible!\n\n",
        "▶ Press ENTER or Double-Click to TEST YOUR MEMORY!\n",
    )),
    ("game:zork", concat!(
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
    )),
];

/// The glyph of a game's row and its badge: its genre (or count) in the
/// accent colour (the empty ones the row was made with freed: the C leaked
/// them)
unsafe fn set_badge(row: *mut ExplorerRow, glyph: &CStr, text: *const c_char) {
    glib::g_free((*row).glyph.cast());
    (*row).glyph = glib::g_strdup(glyph.as_ptr());
    glib::g_free((*row).badge.cast());
    (*row).badge = glib::g_markup_printf_escaped(c"<span foreground=\"%s\">%s</span>".as_ptr(),
                                                 palette_color(PAL_ACCENT_FG as c_int), text);
}

unsafe fn game_row(parent: *mut ExplorerRow, name: &CStr, label: *const c_char, path: &CStr, genre: *const c_char)
                   -> *mut ExplorerRow {
    let row = explorer_row_append(parent, c"game".as_ptr(), name.as_ptr(), label, path.as_ptr());
    set_badge(row, c"applications-games", genre);
    row
}

/// The games, appended to the explorer's root
///
/// # Safety
/// `root` is NULL or a row of the explorer.
#[no_mangle]
pub unsafe extern "C" fn games_append_rows(root: *mut ExplorerRow, _app: *mut AppData) {
    if root.is_null() {
        return;
    }
    let chess = tr("Chess");
    let cards = tr("Card Games");
    let count = tr("3 games");
    let solitaire = tr("Klondike Solitaire");
    let memory = tr("Memory Match");

    game_row(root, c"pacman", c"Pac-Man".as_ptr(), c"game:pacman", ctr_static("game genre", "Arcade"));
    game_row(root, c"tetris", c"Tetris".as_ptr(), c"game:tetris", ctr_static("game genre", "Puzzle"));
    game_row(root, c"space_commander", c"Space Commander".as_ptr(), c"game:space_commander",
             ctr_static("game genre", "Arcade"));
    game_row(root, c"street_fighter", c"Street Fighter".as_ptr(), c"game:street_fighter",
             ctr_static("game genre", "Fighting"));
    game_row(root, c"chess", chess.as_ptr(), c"game:chess", ctr_static("game genre", "Board"));

    // Card games: an expandable folder
    let folder = explorer_row_append_container(root, c"game_folder".as_ptr(), c"card_games".as_ptr(), cards.as_ptr(),
                                               c"game_folder:cards".as_ptr());
    set_badge(folder, c"folder", count.as_ptr());
    game_row(folder, c"cards_blackjack", c"Blackjack (21)".as_ptr(), c"game:cards_blackjack",
             ctr_static("game genre", "Cards"));
    game_row(folder, c"cards_solitaire", solitaire.as_ptr(), c"game:cards_solitaire", ctr_static("game genre", "Cards"));
    game_row(folder, c"cards_memory", memory.as_ptr(), c"game:cards_memory", ctr_static("game genre", "Cards"));

    game_row(root, c"zork", c"Zork: The Great Underground Empire".as_ptr(), c"game:zork",
             ctr_static("game genre", "Adventure"));
}

/// The Games view filled again, the selection kept when it still is there
///
/// # Safety
/// `app` is NULL or the application's data.
#[no_mangle]
pub unsafe extern "C" fn games_refresh(app: *mut AppData) {
    if app.is_null() || (*app).tree.is_null() || (*app).sidebar_view != SIDEBAR_VIEW_GAMES {
        return;
    }

    let selected = tree_nav_selected(app);
    let sel_path = if !selected.is_null() && *(*selected).path != 0 {
        Some(CStr::from_ptr((*selected).path).to_owned())
    } else {
        None
    };

    tree_nav_block_selection_handler(app);
    explorer_tree_clear((*app).tree);
    games_append_rows(explorer_tree_get_root((*app).tree), app);
    tree_nav_unblock_selection_handler(app);

    let row = explorer_row_find_by_path(explorer_tree_get_root((*app).tree),
                                        sel_path.as_ref().map_or(std::ptr::null(), |p| p.as_ptr()));
    if row.is_null() || reveal_row(app, row) == FALSE {
        select_first_row(app);
    }
    app_emit(app, APP_EVENT_CHROME_CHANGED);
}

/// The preview summary card of a game's row (newly allocated)
///
/// # Safety
/// `row` is NULL or a row of the explorer.
#[no_mangle]
pub unsafe extern "C" fn games_get_preview_summary(row: *mut ExplorerRow) -> *mut c_char {
    if row.is_null() {
        return null_mut();
    }
    let path = if (*row).path.is_null() { &[][..] } else { CStr::from_ptr((*row).path).to_bytes() };
    if let Some((_, text)) = SUMMARIES.iter().find(|(prefix, _)| path.starts_with(prefix.as_bytes())) {
        let text = CString::new(*text).unwrap_or_default();
        return glib::g_strdup(text.as_ptr());
    }
    glib::g_strdup_printf(tr("Game: %s\nPress Enter to play!\n").as_ptr(), (*row).name)
}

/// The selected row run: a game launched, the card games folder opened or closed
///
/// # Safety
/// `app` is NULL or the application's data.
#[no_mangle]
pub unsafe extern "C" fn games_activate_selected(app: *mut AppData) {
    if app.is_null() || (*app).tree.is_null() {
        return;
    }
    let row = tree_nav_selected(app);
    if row.is_null() {
        return;
    }
    if explorer_row_is(row, c"game_folder".as_ptr()) != FALSE {
        explorer_tree_toggle_expanded((*app).tree, row);
        return;
    }
    games_launch(app, (*row).path);
}

unsafe extern "C" fn on_game_tab_middle_click(gesture: *mut gtk::GtkGestureClick, _n_press: c_int, _x: f64, _y: f64,
                                              user_data: *mut c_void) {
    gtk::gtk_gesture_set_state(gesture.cast(), gtk::GTK_EVENT_SEQUENCE_CLAIMED);
    let page: *mut Widget = user_data.cast();
    let app: *mut AppData = gobject::g_object_get_data(page.cast(), c"app-data".as_ptr()).cast();
    if !app.is_null() {
        games_close_tab(app, page);
    }
}

/// A game tab closed
///
/// # Safety
/// `app` is NULL or the application's data; `page` NULL or a widget.
#[no_mangle]
pub unsafe extern "C" fn games_close_tab(app: *mut AppData, page: *mut Widget) {
    if app.is_null() || (*app).notebook.is_null() || page.is_null() {
        return;
    }
    let nb: *mut gtk::GtkNotebook = (*app).notebook.cast();
    let num_pages = gtk::gtk_notebook_get_n_pages(nb);
    for i in 0..num_pages {
        if gtk::gtk_notebook_get_nth_page(nb, i) == page {
            gtk::gtk_notebook_remove_page(nb, i);
            break;
        }
    }
}

unsafe fn is_game_tab(page: *mut Widget) -> bool {
    !gobject::g_object_get_data(page.cast(), c"is-game-tab".as_ptr()).is_null()
}

/// The tab shown closed when it is a game's: whether it was
///
/// # Safety
/// `app` is NULL or the application's data.
#[no_mangle]
pub unsafe extern "C" fn games_tab_close_shown(app: *mut AppData) -> Gboolean {
    if app.is_null() || (*app).notebook.is_null() {
        return FALSE;
    }
    let nb: *mut gtk::GtkNotebook = (*app).notebook.cast();
    let cur = gtk::gtk_notebook_get_current_page(nb);
    if cur < 0 {
        return FALSE;
    }
    let page = gtk::gtk_notebook_get_nth_page(nb, cur);
    if !page.is_null() && is_game_tab(page) {
        games_close_tab(app, page);
        return TRUE;
    }
    FALSE
}

unsafe extern "C" fn unref_object(object: glib::gpointer) {
    gobject::g_object_unref(object.cast());
}

/// The game tabs of a workspace hidden: kept aside with it
///
/// # Safety
/// `app` is NULL or the application's data; `ws` NULL or one of its workspaces.
#[no_mangle]
pub unsafe extern "C" fn games_workspace_hidden(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() || (*app).notebook.is_null() {
        return;
    }
    let nb: *mut gtk::GtkNotebook = (*app).notebook.cast();
    for i in (0..gtk::gtk_notebook_get_n_pages(nb)).rev() {
        let page = gtk::gtk_notebook_get_nth_page(nb, i);
        if !is_game_tab(page) {
            continue;
        }
        if (*ws).game_pages.is_null() {
            (*ws).game_pages = glib::g_ptr_array_new_with_free_func(Some(unref_object));
        }
        glib::g_ptr_array_insert((*ws).game_pages, 0, gobject::g_object_ref(page.cast()).cast());
        gtk::gtk_notebook_remove_page(nb, i);
    }
}

/// The game tabs of a workspace shown again
///
/// # Safety
/// `app` is NULL or the application's data; `ws` NULL or one of its workspaces.
#[no_mangle]
pub unsafe extern "C" fn games_workspace_shown(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() || (*ws).game_pages.is_null() || (*app).notebook.is_null() {
        return;
    }
    let nb: *mut gtk::GtkNotebook = (*app).notebook.cast();
    let pages = (*ws).game_pages;
    for i in 0..(*pages).len as usize {
        let page: *mut Widget = (*(*pages).pdata.add(i)).cast();
        gtk::gtk_notebook_append_page(nb, page, gobject::g_object_get_data(page.cast(), c"game-tab-label".as_ptr()).cast());
    }
    glib::g_ptr_array_unref(pages);
    (*ws).game_pages = null_mut();
}

/// A workspace removed: its game tabs too
///
/// # Safety
/// `app` is NULL or the application's data; `ws` NULL or one of its workspaces.
#[no_mangle]
pub unsafe extern "C" fn games_workspace_removed(app: *mut AppData, ws: *mut VirtualLayout) {
    if app.is_null() || ws.is_null() {
        return;
    }
    let a = &mut *app;
    if a.current_ws >= 0 && a.current_ws < a.num_workspaces && ws == &mut a.workspaces[a.current_ws as usize] as *mut _ {
        games_workspace_hidden(app, ws);
    }
    if !(*ws).game_pages.is_null() {
        glib::g_ptr_array_unref((*ws).game_pages);
        (*ws).game_pages = null_mut();
    }
}

type PressHandler = unsafe extern "C" fn(*mut gtk::GtkGestureClick, c_int, f64, f64, *mut c_void);

/// A game launched in a tab, or its tab shown when it is open
///
/// # Safety
/// `app` is NULL or the application's data; `game_id` NULL or a nul-terminated string.
#[no_mangle]
pub unsafe extern "C" fn games_launch(app: *mut AppData, game_id: *const c_char) {
    if app.is_null() || (*app).notebook.is_null() || game_id.is_null() {
        return;
    }
    let nb: *mut gtk::GtkNotebook = (*app).notebook.cast();
    let id = CStr::from_ptr(game_id);

    // Already open in a tab: shown
    for i in 0..gtk::gtk_notebook_get_n_pages(nb) {
        let page = gtk::gtk_notebook_get_nth_page(nb, i);
        let existing: *const c_char = gobject::g_object_get_data(page.cast(), c"game-id".as_ptr()).cast();
        if !existing.is_null() && CStr::from_ptr(existing) == id {
            gtk::gtk_notebook_set_current_page(nb, i);
            let game_widget: *mut Widget =
                gobject::g_object_get_data(page.cast(), c"game-focus-widget".as_ptr()).cast();
            if !game_widget.is_null() {
                gtk::gtk_widget_grab_focus(game_widget);
            }
            return;
        }
    }

    let (tab_content, tab_title): (*mut Widget, CString) = match id.to_bytes() {
        b"game:pacman" => (game_pacman_create_tab(app), c"Pac-Man".into()),
        b"game:tetris" => (game_tetris_create_tab(app), c"Tetris".into()),
        b"game:space_commander" => (game_space_create_tab(app), c"Space Commander".into()),
        b"game:street_fighter" => (game_fighter_create_tab(app), c"Street Fighter".into()),
        b"game:chess" => (game_chess_create_tab(app), tr("Chess")),
        b"game:cards_blackjack" => (game_cards_create_tab(app, c"blackjack".as_ptr()), c"Blackjack".into()),
        b"game:cards_solitaire" => (game_cards_create_tab(app, c"solitaire".as_ptr()), tr("Solitaire")),
        b"game:cards_memory" => (game_cards_create_tab(app, c"memory".as_ptr()), tr("Memory Match")),
        b"game:zork" => (game_zork_create_tab(app), c"Zork".into()),
        _ => return,
    };
    if tab_content.is_null() {
        return;
    }

    let content: *mut gobject::GObject = tab_content.cast();
    gobject::g_object_set_data(content, c"is-game-tab".as_ptr(), 1usize as *mut c_void);
    gobject::g_object_set_data_full(content, c"game-id".as_ptr(), glib::g_strdup(game_id).cast(), Some(glib::g_free));
    gobject::g_object_set_data(content, c"app-data".as_ptr(), app.cast());

    // Tab header: icon and title; closed with Ctrl+W or a middle click
    let tab_header = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 6);
    let icon = glyph_image_new(c"applications-games".as_ptr());
    let label = gtk::gtk_label_new(tab_title.as_ptr());
    gtk::gtk_box_append(tab_header.cast(), icon);
    gtk::gtk_box_append(tab_header.cast(), label);
    let mclick = gtk::gtk_gesture_click_new();
    gtk::gtk_gesture_single_set_button(mclick.cast(), gdk::GDK_BUTTON_MIDDLE as c_uint);
    gobject::g_signal_connect_data(mclick.cast(), c"released".as_ptr(),
                                   Some(std::mem::transmute::<PressHandler, unsafe extern "C" fn()>(
                                       on_game_tab_middle_click)),
                                   tab_content.cast(), None, 0);
    gtk::gtk_widget_add_controller(tab_header, mclick.cast());

    // Kept with the page while its workspace is hidden
    gobject::g_object_set_data_full(content, c"game-tab-label".as_ptr(), gobject::g_object_ref(tab_header.cast()).cast(),
                                    Some(unref_object));

    let page_idx = gtk::gtk_notebook_append_page(nb, tab_content, tab_header);
    gtk::gtk_notebook_set_current_page(nb, page_idx);

    let game_widget: *mut Widget = gobject::g_object_get_data(content, c"game-focus-widget".as_ptr()).cast();
    if !game_widget.is_null() {
        focus_route_mark_focus(game_widget);
        gtk::gtk_widget_grab_focus(game_widget);
    }
}
