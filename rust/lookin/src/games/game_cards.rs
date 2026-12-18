//! Card games suite for LookinFiles (games/game_cards.rs): Blackjack,
//! Klondike Solitaire and Memory Match on a green felt table, drawn in a
//! drawing area, played with clicks and a few keys.
//!
//! Written on the C API of GTK, as the C was. The decks are shuffled with
//! rand(), as in C. One change: Solitaire deals from its own deck. In C it
//! dealt from the Blackjack deck, so a Blackjack round left open while a
//! Solitaire game was dealt drew its next cards past the end of that deck
//! (reading the fields after it).

use crate::core::app_events::{app_emit, APP_EVENT_CLOSE_TAB};
use crate::core::app_types::AppData;
use crate::theme::fonts::fonts_family;
use crate::theme::palette::{palette_rgb, PAL_ANSI_BLACK, PAL_ICON_RED};
use gtk4::cairo::ffi as cairo;
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use gtk4::pango::ffi as pango;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};

type Widget = gtk::GtkWidget;
type Gboolean = glib::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;
use crate::theme::fonts::FONT_UI;

// (untyped, as the other modules declare them)
extern "C" {
    fn pango_cairo_create_layout(cr: *mut c_void) -> *mut c_void;
    fn pango_cairo_show_layout(cr: *mut c_void, layout: *mut c_void);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Subgame {
    Blackjack,
    Solitaire,
    Memory,
}

#[derive(Clone, Copy, Default)]
struct Card {
    suit: i32, // 0: Spades, 1: Hearts, 2: Diamonds, 3: Clubs
    rank: i32, // 1 (Ace) .. 13 (King)
    face_up: bool,
}

/// Solitaire pile
#[derive(Clone, Copy)]
struct CardPile {
    cards: [Card; 24],
    count: usize,
}

impl CardPile {
    const EMPTY: CardPile = CardPile { cards: [Card { suit: 0, rank: 0, face_up: false }; 24], count: 0 };

    fn top(&self) -> &Card {
        &self.cards[self.count - 1]
    }

    fn push(&mut self, c: Card) {
        self.cards[self.count] = c;
        self.count += 1;
    }
}

struct CardsGame {
    app: *mut AppData,
    drawing_area: *mut Widget,
    subgame_label: *mut Widget,
    kind: Subgame,

    // Blackjack
    deck: [Card; 52],
    deck_pos: usize,
    bj_player: [Card; 10],
    bj_player_count: usize,
    bj_dealer: [Card; 10],
    bj_dealer_count: usize,
    bj_dealer_revealed: bool,
    bj_chips: i32,
    bj_bet: i32,
    bj_round_active: bool,
    bj_status: &'static CStr,

    // Solitaire
    sol_tableau: [CardPile; 7],
    sol_foundations: [CardPile; 4], // Spades, Hearts, Diamonds, Clubs
    sol_stock: CardPile,
    sol_waste: CardPile,
    sol_sel_pile: i32, // 0..6 tableau, 7 waste
    sol_sel_idx: i32,

    // Memory Match
    mem_cards: [Card; 16],
    mem_matched: [bool; 16],
    mem_first_flipped: i32,
    mem_second_flipped: i32,
    mem_flips: i32,
    mem_matches: i32,
}

fn crand() -> i32 {
    // SAFETY: rand() of the C library, as the C called it
    unsafe { libc::rand() }
}

fn shuffle_deck(d: &mut [Card]) {
    for i in (1..d.len()).rev() {
        let j = (crand() % (i as i32 + 1)) as usize;
        d.swap(i, j);
    }
}

fn init_deck_52(d: &mut [Card; 52]) {
    let mut idx = 0;
    for s in 0..4 {
        for r in 1..=13 {
            d[idx] = Card { suit: s, rank: r, face_up: false };
            idx += 1;
        }
    }
    shuffle_deck(d);
}

// Blackjack

fn bj_calc_hand(hand: &[Card]) -> i32 {
    let mut sum = 0;
    let mut aces = 0;
    for c in hand.iter().filter(|c| c.face_up) {
        if c.rank == 1 {
            aces += 1;
            sum += 11;
        } else if c.rank >= 10 {
            sum += 10;
        } else {
            sum += c.rank;
        }
    }
    while sum > 21 && aces > 0 {
        sum -= 10;
        aces -= 1;
    }
    sum
}

fn is_red(c: &Card) -> bool {
    c.suit == 1 || c.suit == 2
}

impl CardsGame {
    fn draw_card(&mut self) -> Card {
        let c = self.deck[self.deck_pos];
        self.deck_pos += 1;
        c
    }

    fn bj_deal(&mut self) {
        if self.bj_chips < self.bj_bet {
            self.bj_status = c"Not enough chips to bet!";
            return;
        }
        init_deck_52(&mut self.deck);
        self.deck_pos = 0;

        // Deal initial cards
        self.bj_player[0] = Card { face_up: true, ..self.draw_card() };
        self.bj_dealer[0] = Card { face_up: true, ..self.draw_card() };
        self.bj_player[1] = Card { face_up: true, ..self.draw_card() };
        self.bj_dealer[1] = Card { face_up: false, ..self.draw_card() }; // Hole card

        self.bj_player_count = 2;
        self.bj_dealer_count = 2;
        self.bj_dealer_revealed = false;
        self.bj_round_active = true;

        if bj_calc_hand(&self.bj_player[..self.bj_player_count]) == 21 {
            // Natural Blackjack!
            self.bj_dealer[1].face_up = true;
            self.bj_dealer_revealed = true;
            self.bj_round_active = false;
            if bj_calc_hand(&self.bj_dealer[..self.bj_dealer_count]) == 21 {
                self.bj_status = c"Push! Both have Blackjack!";
            } else {
                self.bj_chips += (self.bj_bet as f32 * 1.5f32) as i32;
                self.bj_status = c"Blackjack! You win 3:2 payout!";
            }
        } else {
            self.bj_status = c"Hit or Stand?";
        }
    }

    fn bj_hit(&mut self) {
        if !self.bj_round_active || self.bj_player_count >= 10 {
            return;
        }
        self.bj_player[self.bj_player_count] = Card { face_up: true, ..self.draw_card() };
        self.bj_player_count += 1;

        let psum = bj_calc_hand(&self.bj_player[..self.bj_player_count]);
        if psum > 21 {
            self.bj_dealer[1].face_up = true;
            self.bj_dealer_revealed = true;
            self.bj_round_active = false;
            self.bj_chips -= self.bj_bet;
            self.bj_status = c"Bust! You went over 21!";
        } else if psum == 21 {
            self.bj_status = c"21! Click Stand to hold.";
        }
    }

    fn bj_stand(&mut self) {
        if !self.bj_round_active {
            return;
        }
        self.bj_dealer[1].face_up = true;
        self.bj_dealer_revealed = true;
        self.bj_round_active = false;

        let psum = bj_calc_hand(&self.bj_player[..self.bj_player_count]);
        let mut dsum = bj_calc_hand(&self.bj_dealer[..self.bj_dealer_count]);

        // Dealer hits until 17+
        while dsum < 17 && self.bj_dealer_count < 10 {
            self.bj_dealer[self.bj_dealer_count] = Card { face_up: true, ..self.draw_card() };
            self.bj_dealer_count += 1;
            dsum = bj_calc_hand(&self.bj_dealer[..self.bj_dealer_count]);
        }

        if dsum > 21 {
            self.bj_chips += self.bj_bet;
            self.bj_status = c"Dealer busts! You win!";
        } else if psum > dsum {
            self.bj_chips += self.bj_bet;
            self.bj_status = c"You win!";
        } else if dsum > psum {
            self.bj_chips -= self.bj_bet;
            self.bj_status = c"Dealer wins!";
        } else {
            self.bj_status = c"Push (Tie)! Bet returned.";
        }
    }

    // Solitaire

    fn sol_init(&mut self) {
        // Its own deck (the C dealt from the Blackjack one)
        let mut deck = [Card::default(); 52];
        init_deck_52(&mut deck);
        let mut pos = 0;

        for f in self.sol_foundations.iter_mut() {
            f.count = 0;
        }
        self.sol_waste.count = 0;
        self.sol_sel_pile = -1;
        self.sol_sel_idx = -1;

        // Deal 7 tableau columns
        for col in 0..7 {
            self.sol_tableau[col].count = col + 1;
            for r in 0..=col {
                self.sol_tableau[col].cards[r] = Card { face_up: r == col, ..deck[pos] };
                pos += 1;
            }
        }

        // Rest to stock
        self.sol_stock.count = 0;
        while pos < 52 {
            self.sol_stock.push(Card { face_up: false, ..deck[pos] });
            pos += 1;
        }
    }

    /// The selected card (the waste's top or a tableau card)
    fn sol_selected(&self) -> Card {
        if self.sol_sel_pile == 7 {
            *self.sol_waste.top()
        } else {
            self.sol_tableau[self.sol_sel_pile as usize].cards[self.sol_sel_idx as usize]
        }
    }

    fn sol_try_move_to_foundation(&mut self, pref: i32) -> bool {
        if self.sol_sel_pile < 0 {
            return false;
        }
        if self.sol_sel_pile != 7 && self.sol_sel_idx != self.sol_tableau[self.sol_sel_pile as usize].count as i32 - 1 {
            return false;
        }

        let src = self.sol_selected();
        let mut target: i32 = -1;
        let mut pass = 0;
        while pass < 2 && target < 0 {
            for i in 0..4 {
                if pass == 0 && i != pref {
                    continue;
                }
                if pass == 1 && i == pref {
                    continue;
                }
                let f = &self.sol_foundations[i as usize];
                if f.count == 0 {
                    if src.rank == 1 {
                        target = i;
                        break;
                    }
                } else {
                    let top = f.top();
                    if top.suit == src.suit && src.rank == top.rank + 1 {
                        target = i;
                        break;
                    }
                }
            }
            pass += 1;
        }

        if target < 0 {
            return false;
        }

        self.sol_foundations[target as usize].push(src);
        if self.sol_sel_pile == 7 {
            self.sol_waste.count -= 1;
        } else {
            let pile = &mut self.sol_tableau[self.sol_sel_pile as usize];
            pile.count -= 1;
            if pile.count > 0 {
                pile.cards[pile.count - 1].face_up = true;
            }
        }
        self.sol_sel_pile = -1;
        true
    }

    // Memory Match

    fn mem_init(&mut self) {
        self.mem_flips = 0;
        self.mem_matches = 0;
        self.mem_first_flipped = -1;
        self.mem_second_flipped = -1;

        let mut deck16 = [Card::default(); 16];
        let mut idx = 0;
        for r in 1..=8 {
            deck16[idx] = Card { suit: 0, rank: r, face_up: false };
            deck16[idx + 1] = Card { suit: 1, rank: r, face_up: false };
            idx += 2;
        }
        shuffle_deck(&mut deck16);
        self.mem_cards = deck16;
        self.mem_matched = [false; 16];
    }
}

// Drawing helpers

fn rank_to_str(rank: i32) -> String {
    match rank {
        1 => "A".into(),
        11 => "J".into(),
        12 => "Q".into(),
        13 => "K".into(),
        _ => {
            // As g_snprintf() into 4 bytes
            let mut s = rank.to_string();
            s.truncate(3);
            s
        }
    }
}

fn suit_to_str(suit: i32) -> &'static str {
    match suit {
        0 => "♠",
        1 => "♥",
        2 => "♦",
        3 => "♣",
        _ => "",
    }
}

unsafe fn draw_playing_card(cr: *mut cairo::cairo_t, x: f32, y: f32, w: f32, h: f32, c: &Card, selected: bool) {
    // Drop shadow
    cairo::cairo_set_source_rgba(cr, 0.0, 0.0, 0.0, 0.35);
    cairo::cairo_rectangle(cr, (x + 3.0) as f64, (y + 3.0) as f64, w as f64, h as f64);
    cairo::cairo_fill(cr);

    if !c.face_up {
        // Card back (patterned deep blue)
        cairo::cairo_set_source_rgb(cr, 0.15, 0.25, 0.65);
        cairo::cairo_rectangle(cr, x as f64, y as f64, w as f64, h as f64);
        cairo::cairo_fill(cr);

        cairo::cairo_set_source_rgb(cr, 0.9, 0.9, 0.9);
        cairo::cairo_set_line_width(cr, 2.0);
        cairo::cairo_rectangle(cr, (x + 4.0) as f64, (y + 4.0) as f64, (w - 8.0) as f64, (h - 8.0) as f64);
        cairo::cairo_stroke(cr);
        return;
    }

    // Face-up card (white paper)
    cairo::cairo_set_source_rgb(cr, 0.98, 0.98, 0.98);
    cairo::cairo_rectangle(cr, x as f64, y as f64, w as f64, h as f64);
    cairo::cairo_fill(cr);

    cairo::cairo_set_source_rgb(cr, if selected { 0.0 } else { 0.6 }, 0.6, if selected { 1.0 } else { 0.6 });
    cairo::cairo_set_line_width(cr, if selected { 3.0 } else { 1.0 });
    cairo::cairo_rectangle(cr, x as f64, y as f64, w as f64, h as f64);
    cairo::cairo_stroke(cr);

    // Suit and rank colours: hearts and diamonds red, spades and clubs dark
    let (mut tr, mut tg, mut tb) = (0.0, 0.0, 0.0);
    let role = if is_red(c) { PAL_ICON_RED } else { PAL_ANSI_BLACK };
    palette_rgb(role as c_int, &mut tr, &mut tg, &mut tb);
    cairo::cairo_set_source_rgb(cr, tr, tg, tb);

    let layout: *mut pango::PangoLayout = pango_cairo_create_layout(cr.cast()).cast();
    let fd = pango::pango_font_description_from_string(crate::glib::cstring(fonts_family(FONT_UI).as_bytes()).as_ptr());
    pango::pango_font_description_set_size(fd, (w * 0.28 * pango::PANGO_SCALE as f32) as c_int);
    pango::pango_layout_set_font_description(layout, fd);

    let txt = CString::new(format!("{}{}", rank_to_str(c.rank), suit_to_str(c.suit))).unwrap_or_default();
    pango::pango_layout_set_text(layout, txt.as_ptr(), -1);
    cairo::cairo_move_to(cr, (x + 6.0) as f64, (y + 6.0) as f64);
    pango_cairo_show_layout(cr.cast(), layout.cast());

    // Centre suit glyph
    pango::pango_font_description_set_size(fd, (w * 0.45 * pango::PANGO_SCALE as f32) as c_int);
    pango::pango_layout_set_font_description(layout, fd);
    let suit = CString::new(suit_to_str(c.suit)).unwrap_or_default();
    pango::pango_layout_set_text(layout, suit.as_ptr(), -1);
    let (mut sw, mut sh): (c_int, c_int) = (0, 0);
    pango::pango_layout_get_pixel_size(layout, &mut sw, &mut sh);
    cairo::cairo_move_to(cr, (x + (w - sw as f32) * 0.5) as f64, (y + (h - sh as f32) * 0.5) as f64);
    pango_cairo_show_layout(cr.cast(), layout.cast());

    pango::pango_font_description_free(fd);
    gobject::g_object_unref(layout.cast());
}

unsafe fn show_text(cr: *mut cairo::cairo_t, layout: *mut pango::PangoLayout, text: &str, x: f64, y: f64) {
    let text = CString::new(text).unwrap_or_default();
    pango::pango_layout_set_text(layout, text.as_ptr(), -1);
    cairo::cairo_move_to(cr, x, y);
    pango_cairo_show_layout(cr.cast(), layout.cast());
}

unsafe extern "C" fn cards_draw_func(_area: *mut gtk::GtkDrawingArea, cr: *mut cairo::cairo_t, width: c_int,
                                     _height: c_int, user_data: *mut c_void) {
    if user_data.is_null() {
        return;
    }
    let g = &*(user_data as *const CardsGame);

    // Green felt table background
    cairo::cairo_set_source_rgb(cr, 0.12, 0.42, 0.22);
    cairo::cairo_paint(cr);

    match g.kind {
        Subgame::Blackjack => {
            let cw = 75.0f32;
            let ch = 105.0f32;

            // Dealer zone
            for (i, c) in g.bj_dealer[..g.bj_dealer_count].iter().enumerate() {
                draw_playing_card(cr, 180.0 + i as f32 * 85.0, 60.0, cw, ch, c, false);
            }

            // Player zone
            for (i, c) in g.bj_player[..g.bj_player_count].iter().enumerate() {
                draw_playing_card(cr, 180.0 + i as f32 * 85.0, 220.0, cw, ch, c, false);
            }

            // Status and chips banner
            let layout: *mut pango::PangoLayout = pango_cairo_create_layout(cr.cast()).cast();
            let fd = pango::pango_font_description_from_string(crate::glib::cstring(fonts_family(FONT_UI).as_bytes()).as_ptr());
            pango::pango_font_description_set_size(fd, 14 * pango::PANGO_SCALE);
            pango::pango_layout_set_font_description(layout, fd);

            cairo::cairo_set_source_rgb(cr, 1.0, 1.0, 1.0);
            let dealer = if g.bj_dealer_revealed {
                bj_calc_hand(&g.bj_dealer[..g.bj_dealer_count]).to_string()
            } else {
                "?".to_string()
            };
            show_text(cr, layout, &format!("Dealer's Hand ({dealer})"), 40.0, 60.0);

            show_text(cr, layout,
                      &format!("Your Hand ({})\nChips: ${}\nBet: ${}", bj_calc_hand(&g.bj_player[..g.bj_player_count]),
                               g.bj_chips, g.bj_bet),
                      40.0, 220.0);

            // Action buttons area at the bottom
            cairo::cairo_set_source_rgba(cr, 0.0, 0.0, 0.0, 0.3);
            cairo::cairo_rectangle(cr, 40.0, 360.0, (width as f32 - 80.0) as f64, 50.0);
            cairo::cairo_fill(cr);

            cairo::cairo_set_source_rgb(cr, 1.0, 0.9, 0.3);
            pango::pango_layout_set_text(layout, g.bj_status.as_ptr(), -1);
            cairo::cairo_move_to(cr, 60.0, 375.0);
            pango_cairo_show_layout(cr.cast(), layout.cast());

            pango::pango_font_description_free(fd);
            gobject::g_object_unref(layout.cast());
        }
        Subgame::Solitaire => {
            let cw = 65.0f32;
            let ch = 90.0f32;

            // Foundations top right
            for (i, f) in g.sol_foundations.iter().enumerate() {
                let fx = width as f32 - 360.0 + i as f32 * 85.0;
                cairo::cairo_set_source_rgba(cr, 0.0, 0.0, 0.0, 0.25);
                cairo::cairo_rectangle(cr, fx as f64, 20.0, cw as f64, ch as f64);
                cairo::cairo_fill(cr);
                if f.count > 0 {
                    draw_playing_card(cr, fx, 20.0, cw, ch, f.top(), false);
                }
            }

            // Stock and waste top left
            cairo::cairo_set_source_rgba(cr, 0.0, 0.0, 0.0, 0.25);
            cairo::cairo_rectangle(cr, 40.0, 20.0, cw as f64, ch as f64);
            cairo::cairo_fill(cr);
            if g.sol_stock.count > 0 {
                draw_playing_card(cr, 40.0, 20.0, cw, ch, g.sol_stock.top(), false);
            }

            // Filled with the source left by the stock (as in C)
            cairo::cairo_rectangle(cr, 125.0, 20.0, cw as f64, ch as f64);
            cairo::cairo_fill(cr);
            if g.sol_waste.count > 0 {
                draw_playing_card(cr, 125.0, 20.0, cw, ch, g.sol_waste.top(), g.sol_sel_pile == 7);
            }

            // Tableau (7 columns)
            for (col, pile) in g.sol_tableau.iter().enumerate() {
                let tx = 40.0f32 + col as f32 * 85.0;
                let ty = 140.0f32;
                cairo::cairo_set_source_rgba(cr, 0.0, 0.0, 0.0, 0.2);
                cairo::cairo_rectangle(cr, tx as f64, ty as f64, cw as f64, ch as f64);
                cairo::cairo_fill(cr);

                for (r, c) in pile.cards[..pile.count].iter().enumerate() {
                    let sel = g.sol_sel_pile == col as i32 && r as i32 >= g.sol_sel_idx;
                    draw_playing_card(cr, tx, ty + r as f32 * 22.0, cw, ch, c, sel);
                }
            }
        }
        Subgame::Memory => {
            // 4x4 grid
            let cw = 75.0f32;
            let ch = 105.0f32;
            let ox = (width as f32 - 4.0 * 90.0) * 0.5;
            let oy = 50.0f32;

            for i in 0..16 {
                let cx = ox + (i % 4) as f32 * 90.0;
                let cy = oy + (i / 4) as f32 * 115.0;
                let mut card = g.mem_cards[i];
                card.face_up =
                    g.mem_matched[i] || i as i32 == g.mem_first_flipped || i as i32 == g.mem_second_flipped;
                draw_playing_card(cr, cx, cy, cw, ch, &card, false);
            }
        }
    }
}

impl CardsGame {
    /// A click on the Solitaire table
    fn sol_click(&mut self, n_press: c_int, x: f64, y: f64, width: c_int) -> bool {
        let cw = 65.0f32;
        let ch = 90.0f32;
        let inside = |left: f32, top: f32| x >= left as f64 && x <= (left + cw) as f64 && y >= top as f64 && y <= (top + ch) as f64;

        // Click on the stock: draw a card
        if inside(40.0, 20.0) {
            if self.sol_stock.count > 0 {
                self.sol_stock.count -= 1;
                let c = self.sol_stock.cards[self.sol_stock.count];
                self.sol_waste.push(Card { face_up: true, ..c });
            } else {
                // Recycle the waste to the stock
                while self.sol_waste.count > 0 {
                    self.sol_waste.count -= 1;
                    let c = self.sol_waste.cards[self.sol_waste.count];
                    self.sol_stock.push(Card { face_up: false, ..c });
                }
            }
            self.sol_sel_pile = -1;
            return true;
        }

        // Click on the waste
        if inside(125.0, 20.0) && self.sol_waste.count > 0 {
            if self.sol_sel_pile == 7 || n_press >= 2 {
                self.sol_sel_pile = 7;
                self.sol_sel_idx = self.sol_waste.count as i32 - 1;
                if !self.sol_try_move_to_foundation(-1) && n_press == 1 {
                    self.sol_sel_pile = -1;
                }
            } else {
                self.sol_sel_pile = 7;
                self.sol_sel_idx = self.sol_waste.count as i32 - 1;
            }
            return true;
        }

        // Click on the foundations top right
        for i in 0..4 {
            let fx = width as f32 - 360.0 + i as f32 * 85.0;
            if inside(fx, 20.0) {
                if self.sol_sel_pile >= 0 {
                    self.sol_try_move_to_foundation(i);
                    self.sol_sel_pile = -1;
                    return true;
                }
                return false;
            }
        }

        // Click on the tableau columns
        for col in 0..7usize {
            let tx = 40.0f32 + col as f32 * 85.0;
            if !(x >= tx as f64 && x <= (tx + cw) as f64 && y >= 140.0) {
                continue;
            }
            if self.sol_sel_pile == col as i32 && self.sol_tableau[col].count > 0 {
                if !self.sol_try_move_to_foundation(-1) {
                    self.sol_sel_pile = -1;
                }
            } else if self.sol_sel_pile >= 0 {
                // Try to move the selected card(s) to this column
                let src = self.sol_selected();
                let valid = if self.sol_tableau[col].count == 0 {
                    src.rank == 13 // King on an empty space
                } else {
                    let dst = self.sol_tableau[col].top();
                    is_red(&src) != is_red(dst) && dst.rank == src.rank + 1
                };

                if valid {
                    if self.sol_sel_pile == 7 {
                        self.sol_tableau[col].push(src);
                        self.sol_waste.count -= 1;
                    } else {
                        let from = self.sol_sel_pile as usize;
                        let idx = self.sol_sel_idx as usize;
                        for m in idx..self.sol_tableau[from].count {
                            let c = self.sol_tableau[from].cards[m];
                            self.sol_tableau[col].push(c);
                        }
                        let pile = &mut self.sol_tableau[from];
                        pile.count = idx;
                        if pile.count > 0 {
                            pile.cards[pile.count - 1].face_up = true;
                        }
                    }
                }
                self.sol_sel_pile = -1;
            } else if self.sol_tableau[col].count > 0 {
                // Select the top card or a stack
                let mut clicked = ((y - 140.0) / 22.0) as i32;
                if clicked >= self.sol_tableau[col].count as i32 {
                    clicked = self.sol_tableau[col].count as i32 - 1;
                }
                if self.sol_tableau[col].cards[clicked as usize].face_up {
                    self.sol_sel_pile = col as i32;
                    self.sol_sel_idx = clicked;
                }
            }
            return true;
        }
        false
    }

    /// A click on the Memory grid
    fn mem_click(&mut self, x: f64, y: f64, width: c_int) -> bool {
        let ox = (width as f32 - 4.0 * 90.0) * 0.5;
        let oy = 50.0f32;
        for i in 0..16 {
            let cx = ox + (i % 4) as f32 * 90.0;
            let cy = oy + (i / 4) as f32 * 115.0;
            if !(x >= cx as f64 && x <= (cx + 75.0) as f64 && y >= cy as f64 && y <= (cy + 105.0) as f64) {
                continue;
            }
            if self.mem_matched[i as usize] || i == self.mem_first_flipped {
                return false;
            }
            if self.mem_first_flipped < 0 {
                self.mem_first_flipped = i;
            } else if self.mem_second_flipped < 0 {
                self.mem_second_flipped = i;
                self.mem_flips += 1;
                let (a, b) = (self.mem_first_flipped as usize, self.mem_second_flipped as usize);
                if self.mem_cards[a].rank == self.mem_cards[b].rank {
                    self.mem_matched[a] = true;
                    self.mem_matched[b] = true;
                    self.mem_first_flipped = -1;
                    self.mem_second_flipped = -1;
                    self.mem_matches += 1;
                }
            } else {
                self.mem_first_flipped = i;
                self.mem_second_flipped = -1;
            }
            return true;
        }
        false
    }

    unsafe fn reset(&mut self) {
        match self.kind {
            Subgame::Blackjack => {
                self.bj_chips = 500;
                self.bj_bet = 25;
                self.bj_round_active = false;
                self.bj_status = c"Press Deal (D) to play!";
            }
            Subgame::Solitaire => self.sol_init(),
            Subgame::Memory => self.mem_init(),
        }
        gtk::gtk_widget_queue_draw(self.drawing_area);
    }
}

unsafe extern "C" fn on_cards_click(_gesture: *mut gtk::GtkGestureClick, n_press: c_int, x: f64, y: f64,
                                    data: *mut c_void) {
    if data.is_null() {
        return;
    }
    let g = &mut *(data as *mut CardsGame);
    gtk::gtk_widget_grab_focus(g.drawing_area);

    let redraw = match g.kind {
        Subgame::Blackjack => {
            // The action buttons at the bottom
            if (360.0..=410.0).contains(&y) {
                // Deal / Hit / Stand
                if x < 150.0 {
                    g.bj_deal();
                } else if x < 260.0 {
                    g.bj_hit();
                } else if x < 370.0 {
                    g.bj_stand();
                }
                true
            } else {
                false
            }
        }
        Subgame::Solitaire => g.sol_click(n_press, x, y, gtk::gtk_widget_get_width(g.drawing_area)),
        Subgame::Memory => g.mem_click(x, y, gtk::gtk_widget_get_width(g.drawing_area)),
    };
    if redraw {
        gtk::gtk_widget_queue_draw(g.drawing_area);
    }
}

const fn key(k: c_int) -> c_uint {
    k as c_uint
}

unsafe extern "C" fn on_cards_key_press(_controller: *mut gtk::GtkEventControllerKey, keyval: c_uint,
                                        _keycode: c_uint, state: gdk::GdkModifierType, data: *mut c_void)
                                        -> Gboolean {
    if data.is_null() {
        return FALSE;
    }
    let g = &mut *(data as *mut CardsGame);

    if state & gdk::GDK_CONTROL_MASK != 0 && (keyval == key(gdk::GDK_KEY_q) || keyval == key(gdk::GDK_KEY_Q)) {
        return FALSE; // Never swallow Ctrl+Q
    }

    if state & gdk::GDK_CONTROL_MASK != 0 && (keyval == key(gdk::GDK_KEY_w) || keyval == key(gdk::GDK_KEY_W)) {
        app_emit(g.app, APP_EVENT_CLOSE_TAB);
        return TRUE;
    }

    let is = |lower: c_int, upper: c_int| keyval == key(lower) || keyval == key(upper);
    let blackjack = g.kind == Subgame::Blackjack;
    if is(gdk::GDK_KEY_d, gdk::GDK_KEY_D) {
        if blackjack {
            g.bj_deal();
        }
    } else if is(gdk::GDK_KEY_h, gdk::GDK_KEY_H) {
        if blackjack {
            g.bj_hit();
        }
    } else if is(gdk::GDK_KEY_s, gdk::GDK_KEY_S) {
        if blackjack {
            g.bj_stand();
        }
    } else if is(gdk::GDK_KEY_r, gdk::GDK_KEY_R) {
        g.reset();
        return TRUE;
    } else {
        return FALSE;
    }
    gtk::gtk_widget_queue_draw(g.drawing_area);
    TRUE
}

unsafe extern "C" fn on_cards_restart_clicked(_btn: *mut gtk::GtkButton, data: *mut c_void) {
    if data.is_null() {
        return;
    }
    let g = &mut *(data as *mut CardsGame);
    g.reset();
    gtk::gtk_widget_grab_focus(g.drawing_area);
}

fn subgame_title(kind: Subgame) -> &'static CStr {
    match kind {
        Subgame::Blackjack => c"Game: Blackjack (21)",
        Subgame::Solitaire => c"Game: Klondike Solitaire",
        Subgame::Memory => c"Game: Memory Match",
    }
}

unsafe extern "C" fn on_subgame_btn_clicked(_btn: *mut gtk::GtkButton, data: *mut c_void) {
    if data.is_null() {
        return;
    }
    let g = &mut *(data as *mut CardsGame);
    g.kind = match g.kind {
        Subgame::Blackjack => Subgame::Solitaire,
        Subgame::Solitaire => Subgame::Memory,
        Subgame::Memory => Subgame::Blackjack,
    };
    gtk::gtk_label_set_text(g.subgame_label.cast(), subgame_title(g.kind).as_ptr());
    gtk::gtk_widget_queue_draw(g.drawing_area);
    gtk::gtk_widget_grab_focus(g.drawing_area);
}

unsafe extern "C" fn on_cards_destroy(data: *mut c_void) {
    if !data.is_null() {
        drop(Box::from_raw(data as *mut CardsGame));
    }
}

type ClickedHandler = unsafe extern "C" fn(*mut gtk::GtkButton, *mut c_void);
type PressHandler = unsafe extern "C" fn(*mut gtk::GtkGestureClick, c_int, f64, f64, *mut c_void);
type KeyHandler =
    unsafe extern "C" fn(*mut gtk::GtkEventControllerKey, c_uint, c_uint, gdk::GdkModifierType, *mut c_void) -> Gboolean;

unsafe fn connect(object: *mut c_void, signal: &CStr, handler: unsafe extern "C" fn(), data: *mut c_void) {
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None, 0);
}

unsafe fn header_button(label: &CStr, handler: ClickedHandler, g: *mut CardsGame) -> *mut Widget {
    let btn = gtk::gtk_button_new_with_label(label.as_ptr());
    gtk::gtk_widget_set_focusable(btn, FALSE);
    connect(btn.cast(), c"clicked", std::mem::transmute::<ClickedHandler, unsafe extern "C" fn()>(handler), g.cast());
    btn
}

/// The card games tab, on `subgame` ("blackjack", "solitaire" or "memory")
///
/// # Safety
/// `app` is the application's data (or NULL), alive as long as the tab;
/// `subgame` is NULL or a nul-terminated string.
pub unsafe extern "C" fn game_cards_create_tab(app: *mut AppData, subgame: *const c_char) -> *mut Widget {
    let name = if subgame.is_null() { None } else { Some(CStr::from_ptr(subgame).to_bytes()) };
    let kind = match name {
        Some(b"solitaire") => Subgame::Solitaire,
        Some(b"memory") => Subgame::Memory,
        _ => Subgame::Blackjack,
    };
    let g = Box::into_raw(Box::new(CardsGame {
        app,
        drawing_area: std::ptr::null_mut(),
        subgame_label: std::ptr::null_mut(),
        kind,
        deck: [Card::default(); 52],
        deck_pos: 0,
        bj_player: [Card::default(); 10],
        bj_player_count: 0,
        bj_dealer: [Card::default(); 10],
        bj_dealer_count: 0,
        bj_dealer_revealed: false,
        bj_chips: 500,
        bj_bet: 25,
        bj_round_active: false,
        bj_status: c"Click Deal (D) or button to start!",
        sol_tableau: [CardPile::EMPTY; 7],
        sol_foundations: [CardPile::EMPTY; 4],
        sol_stock: CardPile::EMPTY,
        sol_waste: CardPile::EMPTY,
        sol_sel_pile: -1,
        sol_sel_idx: -1,
        mem_cards: [Card::default(); 16],
        mem_matched: [false; 16],
        mem_first_flipped: -1,
        mem_second_flipped: -1,
        mem_flips: 0,
        mem_matches: 0,
    }));
    // All modes ready
    (*g).sol_init();
    (*g).mem_init();

    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    gtk::gtk_widget_set_vexpand(bx, TRUE);
    gtk::gtk_widget_set_hexpand(bx, TRUE);

    // Header
    let header = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 12);
    gtk::gtk_widget_set_margin_start(header, 12);
    gtk::gtk_widget_set_margin_end(header, 12);
    gtk::gtk_widget_set_margin_top(header, 8);
    gtk::gtk_widget_set_margin_bottom(header, 8);

    let title = gtk::gtk_label_new(c"<b>CARD GAMES</b>".as_ptr());
    gtk::gtk_label_set_use_markup(title.cast(), TRUE);
    gtk::gtk_box_append(header.cast(), title);

    (*g).subgame_label = gtk::gtk_label_new(subgame_title(kind).as_ptr());
    gtk::gtk_widget_set_hexpand((*g).subgame_label, TRUE);
    gtk::gtk_box_append(header.cast(), (*g).subgame_label);

    gtk::gtk_box_append(header.cast(), header_button(c"Switch Card Game", on_subgame_btn_clicked, g));
    gtk::gtk_box_append(header.cast(), header_button(c"New Game (R)", on_cards_restart_clicked, g));

    gtk::gtk_box_append(bx.cast(), header);

    // Drawing area
    let area = gtk::gtk_drawing_area_new();
    (*g).drawing_area = area;
    gtk::gtk_widget_set_vexpand(area, TRUE);
    gtk::gtk_widget_set_hexpand(area, TRUE);
    gtk::gtk_widget_set_focusable(area, TRUE);
    gtk::gtk_drawing_area_set_draw_func(area.cast(), Some(cards_draw_func), g.cast(), None);

    let click = gtk::gtk_gesture_click_new();
    connect(click.cast(), c"pressed", std::mem::transmute::<PressHandler, unsafe extern "C" fn()>(on_cards_click),
            g.cast());
    gtk::gtk_widget_add_controller(area, click.cast());

    let key_ctrl = gtk::gtk_event_controller_key_new();
    connect(key_ctrl.cast(), c"key-pressed",
            std::mem::transmute::<KeyHandler, unsafe extern "C" fn()>(on_cards_key_press), g.cast());
    gtk::gtk_widget_add_controller(area, key_ctrl);

    gtk::gtk_box_append(bx.cast(), area);

    // Footer
    let footer = gtk::gtk_label_new(
        c"Blackjack: D: Deal, H: Hit, S: Stand  |  Solitaire & Memory: Click cards to play  |  R: Reset".as_ptr(),
    );
    gtk::gtk_widget_set_margin_bottom(footer, 6);
    gtk::gtk_box_append(bx.cast(), footer);

    gobject::g_object_set_data_full(bx.cast(), c"cards-data".as_ptr(), g.cast(), Some(on_cards_destroy));
    gobject::g_object_set_data(bx.cast(), c"game-focus-widget".as_ptr(), area.cast());

    bx
}
