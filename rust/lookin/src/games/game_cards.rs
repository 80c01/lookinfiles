//! Card games suite for LookinFiles (games/game_cards.rs): Blackjack,
//! Klondike Solitaire and Memory Match on a green felt table, drawn in a
//! drawing area, played with clicks and a few keys.
//!
//! The decks are shuffled with the sequence of rand() (game_rand), as in
//! C. One change: Solitaire deals from its own deck. In C it dealt from the
//! Blackjack deck, so a Blackjack round left open while a Solitaire game was
//! dealt drew its next cards past the end of that deck (reading the fields
//! after it).

#![forbid(unsafe_code)]

use crate::core::app_events::app_emit;
use crate::core::app_events::AppEvent;
use crate::core::app_types::App;
use crate::core::settings_store::{settings_store_load, settings_store_path, settings_store_save};
use crate::games::game_rand::game_rand;
use crate::games::solitaire_deal::Level;
use crate::games::solitaire_win::{Place, WinShow};
use crate::gtk_glue::set_rust_data;
use crate::theme::fonts::FontRole;
use crate::theme::palette::{palette_rgb, PAL_ANSI_BLACK, PAL_ICON_RED};
use gtk4 as gtk;
use gtk4::cairo;
use gtk4::gdk;
use gtk4::glib;
use gtk4::pango;
use gtk4::prelude::*;
use std::cell::RefCell;
use std::rc::{Rc, Weak};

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

/// The cards of a Solitaire game, as kept to undo a move
#[derive(Clone, Copy)]
struct SolTable {
    tableau: [CardPile; 7],
    foundations: [CardPile; 4],
    stock: CardPile,
    waste: CardPile,
}

impl SolTable {
    /// Any move changes them
    fn counts(&self) -> ([usize; 7], [usize; 4], usize) {
        (self.tableau.map(|p| p.count), self.foundations.map(|p| p.count), self.stock.count)
    }
}

struct CardsGame {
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
    bj_status: &'static str,

    // Solitaire
    sol_deck: [Card; 52], // as dealt, to restart the game
    sol_tableau: [CardPile; 7],
    sol_foundations: [CardPile; 4], // Spades, Hearts, Diamonds, Clubs
    sol_stock: CardPile,
    sol_waste: CardPile,
    sol_sel_pile: i32, // 0..6 tableau, 7 waste
    sol_sel_idx: i32,
    sol_level: Option<Level>,   // None: any deal, that may not be winnable
    sol_history: Vec<SolTable>, // before each move, to undo it
    sol_win: Option<WinShow>,   // the game is won

    // Memory Match
    mem_cards: [Card; 16],
    mem_matched: [bool; 16],
    mem_first_flipped: i32,
    mem_second_flipped: i32,
    mem_flips: i32,
    mem_matches: i32,
}

/// rand() of the C library (its sequence)
fn crand() -> i32 {
    game_rand()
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

impl Card {
    fn is_red(&self) -> bool {
        self.suit == 1 || self.suit == 2
    }
}

impl CardsGame {
    fn draw_card(&mut self) -> Card {
        let c = self.deck[self.deck_pos];
        self.deck_pos += 1;
        c
    }

    fn bj_deal(&mut self) {
        if self.bj_chips < self.bj_bet {
            self.bj_status = "Not enough chips to bet!";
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
                self.bj_status = "Push! Both have Blackjack!";
            } else {
                self.bj_chips += (self.bj_bet as f32 * 1.5f32) as i32;
                self.bj_status = "Blackjack! You win 3:2 payout!";
            }
        } else {
            self.bj_status = "Hit or Stand?";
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
            self.bj_status = "Bust! You went over 21!";
        } else if psum == 21 {
            self.bj_status = "21! Click Stand to hold.";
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
            self.bj_status = "Dealer busts! You win!";
        } else if psum > dsum {
            self.bj_chips += self.bj_bet;
            self.bj_status = "You win!";
        } else if dsum > psum {
            self.bj_chips -= self.bj_bet;
            self.bj_status = "Dealer wins!";
        } else {
            self.bj_status = "Push (Tie)! Bet returned.";
        }
    }

    // Solitaire

    /// A new game: its own deck (not the Blackjack one)
    fn sol_init(&mut self) {
        match self.sol_level {
            None => init_deck_52(&mut self.sol_deck),
            Some(level) => {
                let deck = level.find_deal(crand() as u32);
                self.sol_deck =
                    deck.map(|c| Card { suit: i32::from(c / 13), rank: i32::from(c % 13) + 1, face_up: false });
            }
        }
        self.sol_deal();
        self.sol_history.clear();
    }

    fn sol_table(&self) -> SolTable {
        SolTable {
            tableau: self.sol_tableau,
            foundations: self.sol_foundations,
            stock: self.sol_stock,
            waste: self.sol_waste,
        }
    }

    /// Run a move, kept to be undone when it changed something
    fn sol_move<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> R {
        let before = self.sol_table();
        let r = f(self);
        if self.sol_table().counts() != before.counts() {
            self.sol_history.push(before);
        }
        r
    }

    fn sol_undo(&mut self) {
        let Some(t) = self.sol_history.pop() else { return };
        (self.sol_tableau, self.sol_foundations, self.sol_stock, self.sol_waste) =
            (t.tableau, t.foundations, t.stock, t.waste);
        self.sol_sel_pile = -1;
        self.sol_win = None;
    }

    fn sol_won(&self) -> bool {
        self.sol_foundations.iter().all(|f| f.count == 13)
    }

    /// Deal the deck: the start of the game, again when it is restarted
    fn sol_deal(&mut self) {
        let deck = self.sol_deck;
        let mut pos = 0;

        for f in self.sol_foundations.iter_mut() {
            f.count = 0;
        }
        self.sol_waste.count = 0;
        self.sol_win = None;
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

fn draw_playing_card(cr: &cairo::Context, x: f32, y: f32, w: f32, h: f32, c: &Card, selected: bool) {
    // Drop shadow
    cr.set_source_rgba(0.0, 0.0, 0.0, 0.35);
    cr.rectangle((x + 3.0) as f64, (y + 3.0) as f64, w as f64, h as f64);
    let _ = cr.fill();

    if !c.face_up {
        // Card back (patterned deep blue)
        cr.set_source_rgb(0.15, 0.25, 0.65);
        cr.rectangle(x as f64, y as f64, w as f64, h as f64);
        let _ = cr.fill();

        cr.set_source_rgb(0.9, 0.9, 0.9);
        cr.set_line_width(2.0);
        cr.rectangle((x + 4.0) as f64, (y + 4.0) as f64, (w - 8.0) as f64, (h - 8.0) as f64);
        let _ = cr.stroke();
        return;
    }

    // Face-up card (white paper)
    cr.set_source_rgb(0.98, 0.98, 0.98);
    cr.rectangle(x as f64, y as f64, w as f64, h as f64);
    let _ = cr.fill();

    cr.set_source_rgb(if selected { 0.0 } else { 0.6 }, 0.6, if selected { 1.0 } else { 0.6 });
    cr.set_line_width(if selected { 3.0 } else { 1.0 });
    cr.rectangle(x as f64, y as f64, w as f64, h as f64);
    let _ = cr.stroke();

    // Suit and rank colours: hearts and diamonds red, spades and clubs dark
    let role = if c.is_red() { PAL_ICON_RED } else { PAL_ANSI_BLACK };
    let (tr, tg, tb) = palette_rgb(role as i32);
    cr.set_source_rgb(tr, tg, tb);

    let layout = pangocairo::functions::create_layout(cr);
    let mut fd = pango::FontDescription::from_string(&FontRole::Ui.family());
    fd.set_size((w * 0.28 * pango::SCALE as f32) as i32);
    layout.set_font_description(Some(&fd));

    show_text(
        cr,
        &layout,
        &format!("{}{}", rank_to_str(c.rank), suit_to_str(c.suit)),
        (x + 6.0) as f64,
        (y + 6.0) as f64,
    );

    // Centre suit glyph
    fd.set_size((w * 0.45 * pango::SCALE as f32) as i32);
    layout.set_font_description(Some(&fd));
    layout.set_text(suit_to_str(c.suit));
    let (sw, sh) = layout.pixel_size();
    cr.move_to((x + (w - sw as f32) * 0.5) as f64, (y + (h - sh as f32) * 0.5) as f64);
    pangocairo::functions::show_layout(cr, &layout);
}

fn show_text(cr: &cairo::Context, layout: &pango::Layout, text: &str, x: f64, y: f64) {
    layout.set_text(text);
    cr.move_to(x, y);
    pangocairo::functions::show_layout(cr, layout);
}

/// The Solitaire table for the end of a game that is won
fn sol_place(width: i32, height: i32) -> Place {
    let foundations = std::array::from_fn(|i| (f64::from(width) - 360.0 + i as f64 * 85.0, 20.0));
    Place { width: width.into(), height: height.into(), card_width: 65.0, card_height: 90.0, foundations }
}

/// "You win!" in the middle of the table
fn draw_win_banner(cr: &cairo::Context, width: i32, height: i32) {
    let layout = pangocairo::functions::create_layout(cr);
    let mut fd = pango::FontDescription::from_string(&FontRole::Ui.family());
    let (mid_x, mid_y) = (f64::from(width) / 2.0, f64::from(height) / 2.0);
    cr.set_source_rgba(0.0, 0.0, 0.0, 0.75);
    cr.rectangle(mid_x - 170.0, mid_y - 60.0, 340.0, 120.0);
    let _ = cr.fill();
    cr.set_source_rgb(1.0, 0.9, 0.3);
    for (text, size, y) in [("You win!", 30, -46.0), ("R: New Game", 13, 18.0)] {
        fd.set_size(size * pango::SCALE);
        layout.set_font_description(Some(&fd));
        layout.set_text(text);
        show_text(cr, &layout, text, mid_x - f64::from(layout.pixel_size().0) / 2.0, mid_y + y);
    }
}

impl CardsGame {
    fn draw(&self, cr: &cairo::Context, width: i32, height: i32) {
        // Green felt table background
        cr.set_source_rgb(0.12, 0.42, 0.22);
        let _ = cr.paint();

        match self.kind {
            Subgame::Blackjack => {
                let cw = 75.0f32;
                let ch = 105.0f32;

                // Dealer zone
                for (i, c) in self.bj_dealer[..self.bj_dealer_count].iter().enumerate() {
                    draw_playing_card(cr, 180.0 + i as f32 * 85.0, 60.0, cw, ch, c, false);
                }

                // Player zone
                for (i, c) in self.bj_player[..self.bj_player_count].iter().enumerate() {
                    draw_playing_card(cr, 180.0 + i as f32 * 85.0, 220.0, cw, ch, c, false);
                }

                // Status and chips banner
                let layout = pangocairo::functions::create_layout(cr);
                let mut fd = pango::FontDescription::from_string(&FontRole::Ui.family());
                fd.set_size(14 * pango::SCALE);
                layout.set_font_description(Some(&fd));

                cr.set_source_rgb(1.0, 1.0, 1.0);
                let dealer = if self.bj_dealer_revealed {
                    bj_calc_hand(&self.bj_dealer[..self.bj_dealer_count]).to_string()
                } else {
                    "?".to_string()
                };
                show_text(cr, &layout, &format!("Dealer's Hand ({dealer})"), 40.0, 60.0);

                show_text(
                    cr,
                    &layout,
                    &format!(
                        "Your Hand ({})\nChips: ${}\nBet: ${}",
                        bj_calc_hand(&self.bj_player[..self.bj_player_count]),
                        self.bj_chips,
                        self.bj_bet
                    ),
                    40.0,
                    220.0,
                );

                // Action buttons area at the bottom
                cr.set_source_rgba(0.0, 0.0, 0.0, 0.3);
                cr.rectangle(40.0, 360.0, (width as f32 - 80.0) as f64, 50.0);
                let _ = cr.fill();

                cr.set_source_rgb(1.0, 0.9, 0.3);
                show_text(cr, &layout, self.bj_status, 60.0, 375.0);
            }
            Subgame::Solitaire => {
                let cw = 65.0f32;
                let ch = 90.0f32;

                // Foundations top right
                for (i, f) in self.sol_foundations.iter().enumerate() {
                    let fx = width as f32 - 360.0 + i as f32 * 85.0;
                    cr.set_source_rgba(0.0, 0.0, 0.0, 0.25);
                    cr.rectangle(fx as f64, 20.0, cw as f64, ch as f64);
                    let _ = cr.fill();
                    // Those that have left it once the game is won
                    let count = self.sol_win.as_ref().map_or(f.count, |win| win.left(i));
                    if count > 0 {
                        draw_playing_card(cr, fx, 20.0, cw, ch, &f.cards[count - 1], false);
                    }
                }

                // Stock and waste top left
                cr.set_source_rgba(0.0, 0.0, 0.0, 0.25);
                cr.rectangle(40.0, 20.0, cw as f64, ch as f64);
                let _ = cr.fill();
                if self.sol_stock.count > 0 {
                    draw_playing_card(cr, 40.0, 20.0, cw, ch, self.sol_stock.top(), false);
                }

                // Filled with the source left by the stock
                cr.rectangle(125.0, 20.0, cw as f64, ch as f64);
                let _ = cr.fill();
                if self.sol_waste.count > 0 {
                    draw_playing_card(cr, 125.0, 20.0, cw, ch, self.sol_waste.top(), self.sol_sel_pile == 7);
                }

                // Tableau (7 columns)
                for (col, pile) in self.sol_tableau.iter().enumerate() {
                    let tx = 40.0f32 + col as f32 * 85.0;
                    let ty = 140.0f32;
                    cr.set_source_rgba(0.0, 0.0, 0.0, 0.2);
                    cr.rectangle(tx as f64, ty as f64, cw as f64, ch as f64);
                    let _ = cr.fill();

                    for (r, c) in pile.cards[..pile.count].iter().enumerate() {
                        let sel = self.sol_sel_pile == col as i32 && r as i32 >= self.sol_sel_idx;
                        draw_playing_card(cr, tx, ty + r as f32 * 22.0, cw, ch, c, sel);
                    }
                }

                if let Some(win) = &self.sol_win {
                    win.paint(cr);
                    draw_win_banner(cr, width, height);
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
                    let mut card = self.mem_cards[i];
                    card.face_up = self.mem_matched[i]
                        || i as i32 == self.mem_first_flipped
                        || i as i32 == self.mem_second_flipped;
                    draw_playing_card(cr, cx, cy, cw, ch, &card, false);
                }
            }
        }
    }

    /// A click on the Solitaire table
    fn sol_click(&mut self, n_press: i32, x: f64, y: f64, width: i32) -> bool {
        let cw = 65.0f32;
        let ch = 90.0f32;
        let inside = |left: f32, top: f32| {
            x >= left as f64 && x <= (left + cw) as f64 && y >= top as f64 && y <= (top + ch) as f64
        };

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
                    src.is_red() != dst.is_red() && dst.rank == src.rank + 1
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
    fn mem_click(&mut self, x: f64, y: f64, width: i32) -> bool {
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

    fn reset(&mut self) {
        match self.kind {
            Subgame::Blackjack => {
                self.bj_chips = 500;
                self.bj_bet = 25;
                self.bj_round_active = false;
                self.bj_status = "Press Deal (D) to play!";
            }
            Subgame::Solitaire => self.sol_init(),
            Subgame::Memory => self.mem_init(),
        }
    }
}

/// The tab: its widgets and the game
struct CardsTab {
    app: App,
    area: gtk::DrawingArea,
    subgame_label: gtk::Label,
    sol_bar: gtk::Box, // shown on Solitaire only: the level, Undo, Restart
    sol_undo: gtk::Button,
    game: Rc<RefCell<CardsGame>>,
}

impl CardsTab {
    fn on_click(&self, n_press: i32, x: f64, y: f64) {
        self.area.grab_focus();
        let width = self.area.width();
        let mut g = self.game.borrow_mut();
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
            Subgame::Solitaire if g.sol_win.is_some() => false,
            Subgame::Solitaire => g.sol_move(|g| g.sol_click(n_press, x, y, width)),
            Subgame::Memory => g.mem_click(x, y, width),
        };
        drop(g);
        if redraw {
            self.on_changed();
        }
    }

    /// Show the game after a move: the table, its title, Undo, and the end of a
    /// Solitaire game just won
    fn on_changed(&self) {
        let mut g = self.game.borrow_mut();
        if g.sol_won() && g.sol_win.is_none() {
            let animated = self.area.settings().is_gtk_enable_animations();
            g.sol_win = Some(WinShow::new(crand() as u32, animated));
            if animated {
                self.area.add_tick_callback(glib::clone!(
                    #[weak(rename_to = game)]
                    self.game,
                    #[upgrade_or]
                    glib::ControlFlow::Break,
                    move |area, clock| win_tick(&game, area, clock.frame_time())
                ));
            }
        }
        let title = g.kind.title();
        if g.kind == Subgame::Solitaire && g.sol_win.is_some() {
            self.subgame_label.set_text(&format!("{title} - You win!"));
        } else {
            self.subgame_label.set_text(title);
        }
        self.sol_undo.set_sensitive(!g.sol_history.is_empty());
        self.area.queue_draw();
    }
}

/// A frame of the end of a game that is won
fn win_tick(game: &RefCell<CardsGame>, area: &gtk::DrawingArea, now: i64) -> glib::ControlFlow {
    let mut g = game.borrow_mut();
    let solitaire = g.kind == Subgame::Solitaire;
    let foundations = g.sol_foundations;
    let Some(win) = g.sol_win.as_mut().filter(|win| !win.done()) else { return glib::ControlFlow::Break };
    // It waits while another game is shown
    if solitaire {
        win.advance(now, &sol_place(area.width(), area.height()), area.scale_factor(), |cr, c| {
            let card = &foundations[c.foundation].cards[c.rank as usize - 1];
            draw_playing_card(cr, c.x as f32, c.y as f32, 65.0, 90.0, card, false);
        });
        area.queue_draw();
    }
    glib::ControlFlow::Continue
}

impl CardsTab {
    fn on_key_press(&self, keyval: gdk::Key, state: gdk::ModifierType) -> glib::Propagation {
        use glib::Propagation::{Proceed, Stop};
        let ctrl = state.contains(gdk::ModifierType::CONTROL_MASK);
        if ctrl && (keyval == gdk::Key::q || keyval == gdk::Key::Q) {
            return Proceed; // Never swallow Ctrl+Q
        }

        if ctrl && (keyval == gdk::Key::w || keyval == gdk::Key::W) {
            app_emit(self.app, AppEvent::CloseTab);
            return Stop;
        }

        let is = |lower: gdk::Key, upper: gdk::Key| keyval == lower || keyval == upper;
        let mut g = self.game.borrow_mut();
        let blackjack = g.kind == Subgame::Blackjack;
        if is(gdk::Key::d, gdk::Key::D) {
            if blackjack {
                g.bj_deal();
            }
        } else if is(gdk::Key::h, gdk::Key::H) {
            if blackjack {
                g.bj_hit();
            }
        } else if is(gdk::Key::s, gdk::Key::S) {
            if blackjack {
                g.bj_stand();
            }
        } else if is(gdk::Key::r, gdk::Key::R) {
            g.reset();
        } else if g.kind == Subgame::Solitaire
            && (is(gdk::Key::u, gdk::Key::U) || (ctrl && is(gdk::Key::z, gdk::Key::Z)))
        {
            g.sol_undo();
        } else {
            return Proceed;
        }
        drop(g);
        self.on_changed();
        Stop
    }
}

impl Subgame {
    fn title(self) -> &'static str {
        match self {
            Subgame::Blackjack => "Game: Blackjack (21)",
            Subgame::Solitaire => "Game: Klondike Solitaire",
            Subgame::Memory => "Game: Memory Match",
        }
    }
}

fn cards_header_button(label: &str, tab: &Weak<CardsTab>, f: fn(&CardsTab)) -> gtk::Button {
    let btn = gtk::Button::with_label(label);
    btn.set_focusable(false);
    let tab = tab.clone();
    btn.connect_clicked(move |_| {
        if let Some(tab) = tab.upgrade() {
            f(&tab);
        }
    });
    btn
}

impl CardsTab {
    fn on_restart_clicked(&self) {
        self.game.borrow_mut().reset();
        self.on_changed();
        self.area.grab_focus();
    }

    /// The same Solitaire deal from its start (undone like a move)
    fn on_sol_restart_clicked(&self) {
        self.game.borrow_mut().sol_move(CardsGame::sol_deal);
        self.on_changed();
        self.area.grab_focus();
    }

    fn on_sol_undo_clicked(&self) {
        self.game.borrow_mut().sol_undo();
        self.on_changed();
        self.area.grab_focus();
    }
}

/// The Solitaire deals: a new game of the one chosen
const SOL_LEVELS: [(&str, Option<Level>); 4] =
    [("Random", None), ("Easy", Some(Level::Easy)), ("Medium", Some(Level::Medium)), ("Hard", Some(Level::Hard))];

impl CardsTab {
    fn on_sol_level_chosen(&self, index: u32) {
        let Some(&(_, level)) = SOL_LEVELS.get(index as usize) else { return };
        let mut g = self.game.borrow_mut();
        g.sol_level = level;
        g.sol_init();
        drop(g);
        self.on_changed();
        self.area.grab_focus();
        save_sol_level(self.app, index);
    }
}

/// Keep the deals chosen for the next Solitaire, this launch and the others
fn save_sol_level(app: App, index: u32) {
    app.settings_update(|s| s.solitaire_deal = index as i32);
    let path = settings_store_path();
    let mut s = settings_store_load(&path);
    s.solitaire_deal = index as i32;
    if let Err(e) = settings_store_save(&path, &s) {
        eprintln!("[ Solitaire setting not saved: {} ]", e.message());
    }
}

/// The controls of Solitaire in the header, on the deals SOL_LEVELS[chosen]
fn sol_bar_new(tab: &Weak<CardsTab>, chosen: u32) -> (gtk::Box, gtk::Button) {
    let bar = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    let levels = gtk::DropDown::from_strings(&SOL_LEVELS.map(|(name, _)| name));
    levels.set_tooltip_text(Some("New game: any deal, or one that can be won, by level"));
    levels.set_selected(chosen);
    let weak = tab.clone();
    levels.connect_selected_notify(move |levels| {
        if let Some(tab) = weak.upgrade() {
            tab.on_sol_level_chosen(levels.selected());
        }
    });
    let undo = cards_header_button("Undo (U)", tab, CardsTab::on_sol_undo_clicked);
    undo.set_sensitive(false);
    let restart = cards_header_button("Restart", tab, CardsTab::on_sol_restart_clicked);
    restart.set_tooltip_text(Some("Play the same deal again from the start"));
    bar.append(&levels);
    bar.append(&undo);
    bar.append(&restart);
    (bar, undo)
}

impl CardsTab {
    fn on_subgame_btn_clicked(&self) {
        let kind = {
            let mut g = self.game.borrow_mut();
            g.kind = match g.kind {
                Subgame::Blackjack => Subgame::Solitaire,
                Subgame::Solitaire => Subgame::Memory,
                Subgame::Memory => Subgame::Blackjack,
            };
            g.kind
        };
        self.sol_bar.set_visible(kind == Subgame::Solitaire);
        self.on_changed();
        self.area.grab_focus();
    }
}

/// The card games tab (a floating widget), on `subgame` ("blackjack",
/// "solitaire" or "memory"; Blackjack for any other); `app` is the
/// application's data (or NULL), alive as long as the tab
pub fn game_cards_create_tab(app: App, subgame: Option<&str>) -> gtk::Widget {
    let kind = match subgame {
        Some("solitaire") => Subgame::Solitaire,
        Some("memory") => Subgame::Memory,
        _ => Subgame::Blackjack,
    };
    let chosen = app.settings.get().solitaire_deal.clamp(0, SOL_LEVELS.len() as i32 - 1) as u32;
    let mut game = CardsGame {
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
        bj_status: "Click Deal (D) or button to start!",
        sol_deck: [Card::default(); 52],
        sol_tableau: [CardPile::EMPTY; 7],
        sol_foundations: [CardPile::EMPTY; 4],
        sol_stock: CardPile::EMPTY,
        sol_waste: CardPile::EMPTY,
        sol_sel_pile: -1,
        sol_sel_idx: -1,
        sol_level: SOL_LEVELS[chosen as usize].1,
        sol_history: Vec::new(),
        sol_win: None,
        mem_cards: [Card::default(); 16],
        mem_matched: [false; 16],
        mem_first_flipped: -1,
        mem_second_flipped: -1,
        mem_flips: 0,
        mem_matches: 0,
    };
    // All modes ready
    game.sol_init();
    game.mem_init();

    let bx = gtk::Box::new(gtk::Orientation::Vertical, 0);
    bx.set_vexpand(true);
    bx.set_hexpand(true);

    // Header
    let header = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    header.set_margin_start(12);
    header.set_margin_end(12);
    header.set_margin_top(8);
    header.set_margin_bottom(8);

    let title = gtk::Label::new(Some("<b>CARD GAMES</b>"));
    title.set_use_markup(true);
    header.append(&title);

    let subgame_label = gtk::Label::new(Some(kind.title()));
    subgame_label.set_hexpand(true);
    subgame_label.set_ellipsize(pango::EllipsizeMode::End);
    header.append(&subgame_label);

    // Drawing area
    let area = gtk::DrawingArea::new();
    area.set_vexpand(true);
    area.set_hexpand(true);
    area.set_focusable(true);

    let tab = Rc::new_cyclic(|weak| {
        let (sol_bar, sol_undo) = sol_bar_new(weak, chosen);
        sol_bar.set_visible(kind == Subgame::Solitaire);
        CardsTab { app, area: area.clone(), subgame_label, sol_bar, sol_undo, game: Rc::new(RefCell::new(game)) }
    });
    let weak = Rc::downgrade(&tab);

    // Before the others: they stay in place when it hides
    header.append(&tab.sol_bar);
    header.append(&cards_header_button("Switch Card Game", &weak, CardsTab::on_subgame_btn_clicked));
    header.append(&cards_header_button("New Game (R)", &weak, CardsTab::on_restart_clicked));

    bx.append(&header);

    let w = weak.clone();
    area.set_draw_func(move |_, cr, width, height| {
        if let Some(tab) = w.upgrade() {
            tab.game.borrow().draw(cr, width, height);
        }
    });

    let click = gtk::GestureClick::new();
    let w = weak.clone();
    click.connect_pressed(move |_, n_press, x, y| {
        if let Some(tab) = w.upgrade() {
            tab.on_click(n_press, x, y);
        }
    });
    area.add_controller(click);

    let key_ctrl = gtk::EventControllerKey::new();
    key_ctrl.connect_key_pressed(move |_, keyval, _, state| match weak.upgrade() {
        Some(tab) => tab.on_key_press(keyval, state),
        None => glib::Propagation::Proceed,
    });
    area.add_controller(key_ctrl);

    bx.append(&area);

    // Footer
    let footer =
        gtk::Label::new(Some("Blackjack: D: Deal, H: Hit, S: Stand  |  Solitaire & Memory: Click cards to play  |  U: Undo (Solitaire)  |  R: Reset"));
    footer.set_margin_bottom(6);
    bx.append(&footer);

    set_rust_data(&bx, "cards-data", tab);
    crate::widgets::focus_route::set_page_focus(&bx, &area);

    bx.upcast()
}
