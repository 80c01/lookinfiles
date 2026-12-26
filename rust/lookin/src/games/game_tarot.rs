//! The French tarot table (games/game_tarot.rs): the user against 2 to 4
//! players of the program, on the table of `card_table`. The rules are in
//! `tarot`, the other players in `tarot_ai`; here what is drawn, the buttons
//! of what the user may do, and the pace of the others.

#![forbid(unsafe_code)]

use crate::core::app_types::App;
use crate::core::settings_store::{settings_store_load, settings_store_path, settings_store_save};
use crate::games::card_table::*;
use crate::games::game_rand::game_rand;
use crate::games::tarot::*;
use gtk4 as gtk;
use gtk4::cairo;
use gtk4::prelude::*;
use std::rc::Rc;

const NAMES: [&str; MAX_PLAYERS] = ["You", "Alice", "Bruno", "Clara", "David"];
const PLAYERS: [&str; 3] = ["3 players", "4 players", "5 players"];

/// The pace of the other players, in milliseconds
const BID_MS: u64 = 700;
const PLAY_MS: u64 = 600;
const TRICK_MS: u64 = 1500;
const DOG_MS: u64 = 2800;

/// What a button of the bar does
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Bid(Option<Contract>),
    Call(Card),
    Discard,
    Handful,
    NextDeal,
}

struct Table {
    game: Tarot,
    /// The cards chosen for the discard
    chosen: Vec<Card>,
}

fn card_name(c: Card) -> String {
    let r = rank(c);
    let index = match r {
        11 => "J".into(),
        12 => "N".into(),
        13 => "Q".into(),
        14 => "K".into(),
        _ => r.to_string(),
    };
    match suit(c) {
        FOOL => "Excuse".into(),
        TRUMP => r.to_string(),
        s => format!("{index}{}", SUITS[s as usize]),
    }
}

fn card_names(cards: &[Card]) -> String {
    cards.iter().map(|&c| card_name(c)).collect::<Vec<_>>().join(" ")
}

impl Table {
    fn new(players: usize) -> Table {
        Table { game: Tarot::new(players, game_rand() as u32), chosen: Vec::new() }
    }

    /// What the user may do with the buttons, and whether now
    fn buttons(&self) -> Vec<(String, Action, bool)> {
        let g = &self.game;
        let mine = g.turn == ME;
        match g.phase {
            Phase::Bidding if mine => {
                let mut v = vec![("Pass".to_string(), Action::Bid(None), true)];
                v.extend(
                    Contract::ALL.map(|c| (c.name().to_string(), Action::Bid(Some(c)), Some(c) > g.highest_bid())),
                );
                v
            }
            Phase::Calling if mine => {
                g.callable().into_iter().map(|c| (format!("Call {}", card_name(c)), Action::Call(c), true)).collect()
            }
            Phase::Discarding if mine => {
                let (n, size) = (self.chosen.len(), g.dog_size());
                vec![(format!("Set Aside ({n}/{size})"), Action::Discard, n == size)]
            }
            Phase::Playing if mine => match g.handful(ME) {
                Some(h) => vec![(format!("Show {} Handful", LEVELS[h.level]), Action::Handful, true)],
                None => Vec::new(),
            },
            Phase::Over => vec![("Next Deal".to_string(), Action::NextDeal, true)],
            _ => Vec::new(),
        }
    }

    fn apply(&mut self, action: Action) -> bool {
        let g = &mut self.game;
        match action {
            Action::Bid(b) => g.bid(b),
            Action::Call(c) => g.call(c),
            Action::Discard => g.discard(&std::mem::take(&mut self.chosen)),
            Action::Handful => g.show_handful(ME),
            Action::NextDeal => {
                g.next_deal();
                true
            }
        }
    }

    /// Whether the user chooses a card of the hand now
    fn my_cards_turn(&self) -> bool {
        self.game.turn == ME && matches!(self.game.phase, Phase::Playing | Phase::Discarding)
    }

    /// Whether c may be played, or set aside (or taken back)
    fn usable(&self, c: Card) -> bool {
        match self.game.phase {
            Phase::Playing => self.game.legal().contains(&c),
            _ => {
                self.chosen.contains(&c)
                    || self.chosen.len() == self.game.dog_size()
                    || self.game.can_discard(&self.chosen, c)
            }
        }
    }

    /// A card of the hand played, or chosen for the discard
    fn choose_card(&mut self, index: usize) -> bool {
        let Some(&c) = self.game.hands[ME].get(index).filter(|_| self.my_cards_turn()) else { return false };
        if self.game.phase == Phase::Playing {
            return self.game.play(c);
        }
        if let Some(i) = self.chosen.iter().position(|&x| x == c) {
            self.chosen.remove(i);
            return true;
        }
        let ok = self.game.can_discard(&self.chosen, c);
        if ok {
            self.chosen.push(c);
        }
        ok
    }

    /// How long before the game goes on by itself (None: the user's turn)
    fn pace(&self) -> Option<u64> {
        match self.game.phase {
            Phase::TrickEnd => Some(TRICK_MS),
            Phase::Over => None,
            _ if self.game.turn == ME => None,
            Phase::Discarding => Some(DOG_MS),
            Phase::Playing => Some(PLAY_MS),
            Phase::Bidding | Phase::Calling => Some(BID_MS),
        }
    }

    /// The line of the header: the contract and who plays with whom
    fn header(&self) -> String {
        let g = &self.game;
        if g.phase == Phase::Bidding || g.bids.iter().flatten().flatten().next().is_none() {
            return format!("{} dealt", NAMES[g.dealer]);
        }
        let mut s = format!("{}: {}", NAMES[g.taker], g.contract.name());
        if let Some(c) = g.called {
            s += &format!(", calls {}", card_name(c));
            if g.sides_known() {
                s += &g.partner.map_or(" (alone)".into(), |p| format!(" ({})", NAMES[p]));
            }
        }
        let shown: Vec<Card> =
            g.aside.iter().copied().filter(|&c| g.contract.shows_dog() && suit(c) == TRUMP).collect();
        if !shown.is_empty() {
            s += &format!(", trumps set aside: {}", card_names(&shown));
        }
        for h in &g.handfuls {
            s +=
                &format!("  |  {}: {} handful {}", NAMES[h.seat], LEVELS[h.level].to_lowercase(), card_names(&h.cards));
        }
        s
    }

    /// What is expected now, above the hand
    fn prompt(&self) -> String {
        let g = &self.game;
        let who = NAMES[g.turn];
        match (g.phase, g.turn == ME) {
            (Phase::Bidding, true) => "Your bid?".into(),
            (Phase::Bidding, false) => format!("{who} is bidding..."),
            (Phase::Calling, true) => "Call a card: its holder plays with you".into(),
            (Phase::Calling, false) => format!("{who} calls a card..."),
            (Phase::Discarding, true) => format!("The dog is in your hand: choose {} cards to set aside", g.dog_size()),
            (Phase::Discarding, false) => format!("The dog goes to {who}"),
            (Phase::Playing, true) => "Your turn: play a card".into(),
            (Phase::Playing, false) => format!("{who} is playing..."),
            (Phase::TrickEnd, _) => g.trick.best(g.players).map_or(String::new(), |(seat, _)| match seat {
                ME => "You win the trick".into(),
                _ => format!("{} wins the trick", NAMES[seat]),
            }),
            (Phase::Over, _) => String::new(),
        }
    }
}

const LEVELS: [&str; 3] = ["Single", "Double", "Triple"];

// Drawing

fn face(c: Card) -> Face {
    let suited = suit(c) < TRUMP;
    let (index, middle) = match suit(c) {
        FOOL => ("★".to_string(), "★".to_string()),
        TRUMP => (rank(c).to_string(), rank(c).to_string()),
        s => (card_name(c), SUITS[s as usize].to_string()),
    };
    let ink = if suited { suit_ink(suit(c)) } else { (0.25, 0.15, 0.55) };
    // The band of a trump, golden for an oudler
    let band = (!suited).then_some(if is_oudler(c) { (0.85, 0.6, 0.1) } else { ink });
    Face { index, middle, ink, paper: if suited { PAPER } else { (0.96, 0.92, 0.80) }, band }
}

fn draw_seat(cr: &cairo::Context, l: &Layout, t: &Table, seat: usize) {
    let g = &t.game;
    let bid = match g.bids[seat] {
        Some(None) => "Pass",
        Some(Some(c)) => c.name(),
        None => "",
    };
    let role = if g.phase == Phase::Bidding {
        bid
    } else if g.outcome.is_none() && g.phase == Phase::Over {
        "Pass"
    } else if seat == g.taker {
        "Taker"
    } else if g.taker_side(seat) && (g.sides_known() || seat == ME) {
        "Partner"
    } else {
        ""
    };
    let text = format!("{}  {}\n{}", NAMES[seat], g.scores[seat], if role.is_empty() { "-" } else { role });
    let on_turn = g.turn == seat && !matches!(g.phase, Phase::Over | Phase::TrickEnd);
    let place = l.seat_box(seat, g.players, g.hands[ME].len());
    draw_seat_box(cr, place, &text, role == "Taker" || role == "Partner", on_turn);
}

fn half(n: i32) -> String {
    format!("{}{}", n / 2, if n % 2 == 0 { "" } else { ".5" })
}

impl Tarot {
    /// The lines of the score
    fn outcome_lines(&self) -> Vec<String> {
        let Some(o) = &self.outcome else {
            return vec!["Everybody passed".into(), "A new deal, by the next player".into()];
        };
        let mut lines = vec![
            format!("{} {} the {}", NAMES[self.taker], if o.won() { "made" } else { "failed" }, self.contract.name()),
            format!(
                "{} points for {} needed ({} oudler{})",
                half(o.made),
                half(o.needed),
                o.oudlers,
                if o.oudlers == 1 { "" } else { "s" }
            ),
        ];
        let side = |taker: bool| if taker { "the taker" } else { "the defenders" };
        let mut more = Vec::new();
        if let Some(s) = o.petit_last {
            more.push(format!("Petit last: {}", side(s)));
        }
        if let Some(s) = o.slam {
            more.push(format!("Slam: {}", side(s)));
        }
        if o.handful_bonus > 0 {
            more.push(format!("Handful: {}", o.handful_bonus));
        }
        if !more.is_empty() {
            lines.push(more.join("  |  "));
        }
        lines
            .push((0..self.players).map(|s| format!("{} {:+}", NAMES[s], o.change[s])).collect::<Vec<_>>().join("   "));
        lines
    }
}

impl Table {
    fn draw_table(&self, cr: &cairo::Context, l: &Layout, cursor: Option<usize>) {
        let g = &self.game;
        let (cx, cy) = l.centre();

        // The dog: face down during the auction, shown before the taker takes it
        let row = |i: usize| (cx + (i as f64 - g.dog.len() as f64 / 2.0) * (l.card_w + 4.0) + 2.0, cy - l.card_h / 2.0);
        let dog_left = g.phase == Phase::Over && g.outcome.is_some() && !g.contract.shows_dog();
        if matches!(g.phase, Phase::Bidding | Phase::Calling) {
            for i in 0..g.dog.len() {
                draw_back(cr, l, row(i));
            }
        } else if g.phase == Phase::Discarding {
            for (i, &c) in g.dog.iter().enumerate() {
                draw_card(cr, l, row(i), &face(c), Frame::Plain, false);
            }
        }

        // The trick
        let best = g.trick.best(g.players).map(|(_, c)| c);
        for (seat, c) in g.trick.played(g.players) {
            let frame = if best == Some(c) { Frame::Marked } else { Frame::Plain };
            draw_card(cr, l, l.played(seat, g.players), &face(c), frame, false);
        }

        for seat in 0..g.players {
            draw_seat(cr, l, self, seat);
        }

        // The hand
        let hand = &g.hands[ME];
        let mine = self.my_cards_turn();
        let places = l.hand(hand.len());
        for (i, (&c, &(x, y))) in hand.iter().zip(&places).enumerate() {
            let chosen = self.chosen.contains(&c);
            let frame = if mine && cursor == Some(i) {
                Frame::Cursor
            } else if mine && g.phase == Phase::Discarding && g.dog.contains(&c) {
                Frame::Marked
            } else {
                Frame::Plain
            };
            let y = if chosen || (mine && cursor == Some(i)) { y - RAISE } else { y };
            draw_card(cr, l, (x, y), &face(c), frame, mine && !self.usable(c));
        }
        draw_prompt(cr, l, hand.len(), &self.prompt());

        if g.phase == Phase::Over {
            let mut lines = g.outcome_lines();
            if dog_left {
                lines.push(format!("The dog: {}", card_names(&g.dog)));
            }
            draw_panel(cr, l, &lines);
        }
    }
}

// The tab

impl TableGame for Table {
    type Action = Action;

    fn actions(&self) -> Vec<(String, Action, bool)> {
        self.buttons()
    }

    fn act(&mut self, action: Action) {
        self.apply(action);
    }

    fn use_card(&mut self, index: usize) -> bool {
        self.choose_card(index)
    }

    fn hand_len(&self) -> usize {
        self.game.hands[ME].len()
    }

    fn is_over(&self) -> bool {
        self.game.phase == Phase::Over
    }

    fn delay(&self) -> Option<u64> {
        self.pace()
    }

    fn others_step(&mut self) {
        self.game.step();
    }

    fn new_game(&mut self) {
        *self = Table::new(self.game.players);
    }

    fn summary(&self) -> String {
        self.header()
    }

    fn draw(&self, cr: &cairo::Context, l: &Layout, cursor: Option<usize>) {
        self.draw_table(cr, l, cursor);
    }
}

impl CardTab<Table> {
    /// Another number of players: a new game, the number kept for the next ones
    fn on_players_chosen(self: &Rc<Self>, players: usize) {
        self.restart(Table::new(players));
        let app = self.app();
        app.settings_update(|s| s.tarot_players = players as i32);
        let path = settings_store_path();
        let mut s = settings_store_load(&path);
        s.tarot_players = players as i32;
        if let Err(e) = settings_store_save(&path, &s) {
            eprintln!("[ Tarot setting not saved: {} ]", e.message());
        }
    }
}

/// The tarot tab; `app` is the application's data, alive as long as the tab
pub fn game_tarot_create_tab(app: App) -> gtk::Widget {
    let players = app.settings.get().tarot_players.clamp(3, MAX_PLAYERS as i32) as usize;
    let choice = gtk::DropDown::from_strings(&PLAYERS);
    choice.set_tooltip_text(Some("New game with this number of players"));
    choice.set_selected(players as u32 - 3);

    let (page, tab) = card_table_new(app, "FRENCH TAROT", Some(choice.upcast_ref()), 5, Table::new(players));
    let weak = Rc::downgrade(&tab);
    choice.connect_selected_notify(move |choice| {
        if let Some(tab) = weak.upgrade() {
            tab.on_players_chosen(choice.selected() as usize + 3);
        }
    });
    page
}
