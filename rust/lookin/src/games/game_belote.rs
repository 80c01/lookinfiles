//! The belote table (games/game_belote.rs): the user and a partner against
//! two others, the three held by the program, on the table of `card_table`.
//! The rules are in `belote`, the other players in `belote_ai`; here what is
//! drawn, the buttons of what the user may do, and the pace of the others.

#![forbid(unsafe_code)]

use crate::core::app_types::App;
use crate::games::belote::*;
use crate::games::belote_ai;
use crate::games::card_table::*;
use crate::games::game_rand::game_rand;
use gtk4 as gtk;
use gtk4::cairo;

const NAMES: [&str; PLAYERS] = ["You", "Alice", "Bruno", "Clara"];
/// The sides, as the user sees them
const SIDES: [&str; 2] = ["You and Bruno", "Alice and Clara"];

/// The pace of the other players, in milliseconds
const BID_MS: u64 = 800;
const PLAY_MS: u64 = 600;
const TRICK_MS: u64 = 1500;

/// What a button of the bar does
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    /// Take with a suit, or pass
    Bid(Option<u8>),
    NextDeal,
}

struct Table {
    game: Belote,
}

fn suit_name(suit: u8) -> &'static str {
    SUITS[suit as usize]
}

fn face(c: Card, trump: u8) -> Face {
    let index = ["7", "8", "9", "10", "J", "Q", "K", "A"][rank(c) as usize];
    let ink = suit_ink(suit(c));
    Face {
        index: format!("{index}{}", suit_name(suit(c))),
        middle: suit_name(suit(c)).to_string(),
        ink,
        paper: PAPER,
        band: (suit(c) == trump).then_some((0.85, 0.6, 0.1)),
    }
}

impl Table {
    fn new() -> Table {
        Table { game: Belote::new(game_rand() as u32) }
    }

    fn my_turn(&self) -> bool {
        self.game.phase == Phase::Playing && self.game.turn == ME
    }

    /// What is expected now, above the hand
    fn prompt(&self) -> String {
        let g = &self.game;
        let who = NAMES[g.turn];
        match g.phase {
            Phase::Bidding if g.turn != ME => format!("{who} is bidding..."),
            Phase::Bidding if g.passes < PLAYERS => format!("Do you take {}?", suit_name(suit(g.turned))),
            Phase::Bidding => "Second round: do you take another suit?".into(),
            Phase::Playing if g.turn != ME => format!("{who} is playing..."),
            Phase::Playing => "Your turn: play a card".into(),
            Phase::TrickEnd => match g.trick.best(g.trump) {
                Some((ME, _)) => "You win the trick".into(),
                Some((seat, _)) => format!("{} wins the trick", NAMES[seat]),
                None => String::new(),
            },
            Phase::Over => String::new(),
        }
    }

    /// The lines of the score
    fn outcome_lines(&self) -> Vec<String> {
        let g = &self.game;
        let Some(o) = &g.outcome else {
            return vec!["Everybody passed".into(), "A new deal, by the next player".into()];
        };
        let took = format!("{} took {}", NAMES[g.taker], suit_name(g.trump));
        let mut lines = Vec::new();
        if let Some(s) = g.winner() {
            lines.push(format!("{} win the game!", SIDES[s]));
        }
        lines.push(match o.verdict {
            Verdict::Made => format!("{took} and made it"),
            Verdict::Tied => format!("{took}: a tie"),
            Verdict::Failed => format!("{took} and failed"),
        });
        lines.push(format!("Points: {} {}, {} {}", SIDES[0], o.made[0], SIDES[1], o.made[1]));
        let mut more = Vec::new();
        if let Some(seat) = g.belote {
            more.push(format!("Belote: {}", NAMES[seat]));
        }
        if let Some(s) = o.capot {
            more.push(format!("Every trick: {}", SIDES[s]));
        }
        if o.held > 0 {
            more.push(format!("{} points for the winner of the next deal", o.held));
        }
        if !more.is_empty() {
            lines.push(more.join("  |  "));
        }
        lines.push(format!("Score: {} {:+}, {} {:+}", SIDES[0], o.change[0], SIDES[1], o.change[1]));
        lines
    }

    fn draw_seat(&self, cr: &cairo::Context, l: &Layout, seat: usize) {
        let g = &self.game;
        let taker = g.trump != NO_TRUMP && g.taker == seat;
        let mut roles = Vec::new();
        if g.passed(seat) || (g.phase == Phase::Over && g.outcome.is_none()) {
            roles.push("Pass".to_string());
        }
        if taker {
            roles.push(format!("Taker {}", suit_name(g.trump)));
        }
        if g.belote == Some(seat) && g.belote_said > 0 {
            roles.push(if g.belote_said == 1 { "Belote" } else { "Rebelote" }.to_string());
        }
        if roles.is_empty() {
            roles.push(if seat == 2 { "Partner" } else { "-" }.to_string());
        }
        let on_turn = g.turn == seat && matches!(g.phase, Phase::Bidding | Phase::Playing);
        let text = format!("{}\n{}", NAMES[seat], roles.join(", "));
        let golden = g.trump != NO_TRUMP && side(seat) == side(g.taker);
        draw_seat_box(cr, l.seat_box(seat, PLAYERS, g.hands[ME].len()), &text, golden, on_turn);
    }
}

impl TableGame for Table {
    type Action = Action;

    fn actions(&self) -> Vec<(String, Action, bool)> {
        let g = &self.game;
        match g.phase {
            Phase::Bidding if g.turn == ME => {
                let mut v = vec![("Pass".to_string(), Action::Bid(None), true)];
                v.extend(
                    g.takeable().into_iter().map(|s| (format!("Take {}", suit_name(s)), Action::Bid(Some(s)), true)),
                );
                v
            }
            Phase::Over => {
                let label = if g.winner().is_some() { "New Game" } else { "Next Deal" };
                vec![(label.to_string(), Action::NextDeal, true)]
            }
            _ => Vec::new(),
        }
    }

    fn act(&mut self, action: Action) {
        match action {
            Action::Bid(suit) => {
                self.game.bid(suit);
            }
            Action::NextDeal => self.game.next_deal(),
        }
    }

    fn use_card(&mut self, index: usize) -> bool {
        let card = self.game.hands[ME].get(index).copied().filter(|_| self.my_turn());
        card.is_some_and(|c| self.game.play(c))
    }

    fn hand_len(&self) -> usize {
        self.game.hands[ME].len()
    }

    fn is_over(&self) -> bool {
        self.game.phase == Phase::Over
    }

    fn delay(&self) -> Option<u64> {
        match self.game.phase {
            Phase::TrickEnd => Some(TRICK_MS),
            Phase::Over => None,
            _ if self.game.turn == ME => None,
            Phase::Playing => Some(PLAY_MS),
            Phase::Bidding => Some(BID_MS),
        }
    }

    fn others_step(&mut self) {
        belote_ai::step(&mut self.game);
    }

    fn new_game(&mut self) {
        *self = Table::new();
    }

    fn summary(&self) -> String {
        let g = &self.game;
        let mut s = format!("{} {}  |  {} {}  |  ", SIDES[0], g.scores[0], SIDES[1], g.scores[1]);
        if g.held > 0 {
            s += &format!("{} points held  |  ", g.held);
        }
        s += &if g.trump == NO_TRUMP {
            format!("{} dealt", NAMES[g.dealer])
        } else {
            format!("{} took {}", NAMES[g.taker], suit_name(g.trump))
        };
        s
    }

    fn draw(&self, cr: &cairo::Context, l: &Layout, cursor: Option<usize>) {
        let g = &self.game;
        if g.phase == Phase::Bidding {
            // The card turned up
            let (cx, cy) = l.centre();
            draw_card(
                cr,
                l,
                (cx - l.card_w / 2.0, cy - l.card_h / 2.0),
                &face(g.turned, NO_TRUMP),
                Frame::Marked,
                g.passes >= PLAYERS,
            );
        }
        let best = g.trick.best(g.trump).map(|(_, c)| c);
        for (seat, c) in g.trick.played() {
            let frame = if best == Some(c) { Frame::Marked } else { Frame::Plain };
            draw_card(cr, l, l.played(seat, PLAYERS), &face(c, g.trump), frame, false);
        }
        for seat in 0..PLAYERS {
            self.draw_seat(cr, l, seat);
        }

        let hand = &g.hands[ME];
        let mine = self.my_turn();
        let legal = if mine { g.legal() } else { u32::MAX };
        for (i, (&c, (x, y))) in hand.iter().zip(l.hand(hand.len())).enumerate() {
            let on = mine && cursor == Some(i);
            let (frame, y) = if on { (Frame::Cursor, y - RAISE) } else { (Frame::Plain, y) };
            draw_card(cr, l, (x, y), &face(c, g.trump), frame, legal & bit(c) == 0);
        }
        draw_prompt(cr, l, hand.len(), &self.prompt());
        if g.phase == Phase::Over {
            draw_panel(cr, l, &self.outcome_lines());
        }
    }
}

/// The belote tab; `app` is the application's data, alive as long as the tab
pub fn game_belote_create_tab(app: App) -> gtk::Widget {
    card_table_new(app, "BELOTE", None, 4, Table::new()).0
}
