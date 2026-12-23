//! The French tarot table (games/game_tarot.rs): the user against 2 to 4
//! players of the program, on green felt. The rules are in `tarot`, the
//! other players in `tarot_ai`; here the drawing, the clicks and keys, the
//! buttons of what the user may do, and the pace of the others.

#![forbid(unsafe_code)]

use crate::core::app_events::{app_emit, APP_EVENT_CLOSE_TAB};
use crate::core::app_types::App;
use crate::core::settings_store::{settings_store_load, settings_store_path, settings_store_save};
use crate::games::game_rand::game_rand;
use crate::games::tarot::*;
use crate::games::tarot_ai;
use crate::gtk_glue::{set_data_ptr, set_rust_data};
use crate::theme::fonts::{fonts_family, FONT_UI};
use crate::theme::palette::{palette_rgb, PAL_ANSI_BLACK, PAL_ICON_RED};
use gtk4 as gtk;
use gtk4::cairo;
use gtk4::gdk;
use gtk4::glib;
use gtk4::pango;
use gtk4::prelude::*;
use std::cell::RefCell;
use std::ffi::c_int;
use std::rc::{Rc, Weak};
use std::time::Duration;

const ME: usize = 0;
const NAMES: [&str; MAX_PLAYERS] = ["You", "Alice", "Bruno", "Clara", "David"];
const PLAYERS: [&str; 3] = ["3 players", "4 players", "5 players"];

/// The pace of the other players, in milliseconds
const BID_MS: u64 = 700;
const PLAY_MS: u64 = 600;
const TRICK_MS: u64 = 1500;
const DOG_MS: u64 = 2800;

const MARGIN: f64 = 16.0;
/// How high a chosen card stands out of the hand
const RAISE: f64 = 14.0;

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
    /// The card of the hand the keys are on
    cursor: Option<usize>,
    /// The cards chosen for the discard
    chosen: Vec<Card>,
    /// The next move of the others, waiting
    timer: Option<glib::SourceId>,
}

/// The tab: its widgets and the game
struct TarotTab {
    app: App,
    area: gtk::DrawingArea,
    status: gtk::Label,
    bar: gtk::Box,
    table: RefCell<Table>,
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
        s => format!("{index}{}", ["♠", "♥", "♣", "♦"][s as usize]),
    }
}

fn card_names(cards: &[Card]) -> String {
    cards.iter().map(|&c| card_name(c)).collect::<Vec<_>>().join(" ")
}

impl Table {
    /// What the user may do with the buttons, and whether now
    fn actions(&self) -> Vec<(String, Action, bool)> {
        let g = &self.game;
        let mine = g.turn == ME;
        match g.phase {
            Phase::Bidding if mine => {
                let mut v = vec![("Pass".to_string(), Action::Bid(None), true)];
                v.extend(Contract::ALL.map(|c| (c.name().to_string(), Action::Bid(Some(c)), Some(c) > g.highest_bid())));
                v
            }
            Phase::Calling if mine => g.callable().into_iter().map(|c| (format!("Call {}", card_name(c)), Action::Call(c), true)).collect(),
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

    fn act(&mut self, action: Action) -> bool {
        let g = &mut self.game;
        match action {
            Action::Bid(b) => g.bid(b),
            Action::Call(c) => g.call(c),
            Action::Discard => g.discard(&std::mem::take(&mut self.chosen)),
            Action::Handful => g.show_handful(ME),
            Action::NextDeal => {
                g.next_deal();
                self.cursor = None;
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
            _ => self.chosen.contains(&c) || self.chosen.len() == self.game.dog_size() || self.game.can_discard(&self.chosen, c),
        }
    }

    /// A card of the hand played, or chosen for the discard
    fn use_card(&mut self, index: usize) -> bool {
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
    fn delay(&self) -> Option<u64> {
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
    fn summary(&self) -> String {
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
        let shown: Vec<Card> = g.aside.iter().copied().filter(|&c| g.contract.shows_dog() && suit(c) == TRUMP).collect();
        if !shown.is_empty() {
            s += &format!(", trumps set aside: {}", card_names(&shown));
        }
        for h in &g.handfuls {
            s += &format!("  |  {}: {} handful {}", NAMES[h.seat], LEVELS[h.level].to_lowercase(), card_names(&h.cards));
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

// Geometry

/// Where things are in an area of a size
struct Layout {
    width: f64,
    height: f64,
    card_w: f64,
    card_h: f64,
}

impl Layout {
    fn new(width: c_int, height: c_int) -> Layout {
        let (width, height) = (f64::from(width), f64::from(height));
        let card_h = (height * 0.2).clamp(60.0, 130.0);
        Layout { width, height, card_w: card_h * 0.6, card_h }
    }

    /// The cards of a hand of n, on two rows when they are too tight
    fn hand(&self, n: usize) -> Vec<(f64, f64)> {
        let room = self.width - 2.0 * MARGIN - self.card_w;
        let row = |n: usize, y: f64| {
            let step = (room / n.saturating_sub(1).max(1) as f64).min(self.card_w + 4.0);
            let left = (self.width - step * n.saturating_sub(1) as f64 - self.card_w) / 2.0;
            (0..n).map(move |i| (left + i as f64 * step, y))
        };
        let bottom = self.height - self.card_h - 6.0;
        if n > 1 && room / ((n - 1) as f64) < self.card_w * 0.55 {
            let back = n.div_ceil(2);
            row(back, bottom - self.card_h * 0.5).chain(row(n - back, bottom)).collect()
        } else {
            row(n, bottom).collect()
        }
    }

    /// The card of the hand under a point: the one in front
    fn card_at(&self, n: usize, x: f64, y: f64) -> Option<usize> {
        let inside = |&(cx, cy): &(f64, f64)| x >= cx && x < cx + self.card_w && y >= cy - RAISE / 2.0 && y < cy + self.card_h;
        self.hand(n).iter().rposition(inside)
    }

    /// The middle of the table, above the hand and its line of text
    fn centre(&self) -> (f64, f64) {
        (self.width / 2.0, (self.height - self.card_h * 1.5 - 40.0) / 2.0 + 14.0)
    }

    /// A seat's direction from the middle: the user below, then the others
    /// counterclockwise, as they play
    fn direction(seat: usize, players: usize) -> (f64, f64) {
        let angle = std::f64::consts::PI * (0.5 - 2.0 * seat as f64 / players as f64);
        (angle.cos(), angle.sin())
    }

    /// The card a seat played
    fn played(&self, seat: usize, players: usize) -> (f64, f64) {
        let ((cx, cy), (dx, dy)) = (self.centre(), Layout::direction(seat, players));
        (cx + dx * self.card_w * 1.6 - self.card_w / 2.0, cy + dy * self.card_h * 0.55 - self.card_h / 2.0)
    }

    /// The middle of a seat's name
    fn name(&self, seat: usize, players: usize) -> (f64, f64) {
        let ((cx, cy), (dx, dy)) = (self.centre(), Layout::direction(seat, players));
        ((cx + dx * self.width * 0.42).clamp(80.0, (self.width - 80.0).max(80.0)), (cy + dy * cy).max(30.0))
    }
}

// Drawing

#[derive(Clone, Copy, PartialEq)]
enum Anchor {
    Left,
    Middle,
}

/// Text of a size in pixels at a point; its size
fn draw_text(cr: &cairo::Context, text: &str, px: f64, anchor: Anchor, x: f64, y: f64) -> (f64, f64) {
    let layout = pangocairo::functions::create_layout(cr);
    let mut fd = pango::FontDescription::from_string(&fonts_family(FONT_UI));
    fd.set_absolute_size(px * f64::from(pango::SCALE));
    layout.set_font_description(Some(&fd));
    layout.set_alignment(if anchor == Anchor::Middle { pango::Alignment::Center } else { pango::Alignment::Left });
    layout.set_text(text);
    let (w, h) = layout.pixel_size();
    let (w, h) = (f64::from(w), f64::from(h));
    if anchor == Anchor::Middle {
        cr.move_to(x - w / 2.0, y - h / 2.0);
    } else {
        cr.move_to(x, y);
    }
    pangocairo::functions::show_layout(cr, &layout);
    (w, h)
}

fn fill_rect(cr: &cairo::Context, x: f64, y: f64, w: f64, h: f64) {
    cr.rectangle(x, y, w, h);
    let _ = cr.fill();
}

#[derive(Clone, Copy, PartialEq)]
enum Frame {
    Plain,
    /// The keys are on it
    Cursor,
    /// It came from the dog, or wins the trick
    Marked,
}

fn draw_card(cr: &cairo::Context, l: &Layout, (x, y): (f64, f64), c: Card, frame: Frame, dimmed: bool) {
    let (w, h) = (l.card_w, l.card_h);
    cr.set_source_rgba(0.0, 0.0, 0.0, 0.3);
    fill_rect(cr, x + 2.0, y + 2.0, w, h);
    let trump = suit(c) >= TRUMP;
    if trump {
        cr.set_source_rgb(0.96, 0.92, 0.80);
    } else {
        cr.set_source_rgb(0.98, 0.98, 0.98);
    }
    fill_rect(cr, x, y, w, h);
    let (line, (r, g, b)) = match frame {
        Frame::Plain => (1.0, (0.5, 0.5, 0.5)),
        Frame::Cursor => (3.0, (0.0, 0.6, 1.0)),
        Frame::Marked => (3.0, (0.95, 0.7, 0.1)),
    };
    cr.set_line_width(line);
    cr.set_source_rgb(r, g, b);
    cr.rectangle(x, y, w, h);
    let _ = cr.stroke();

    let (index, middle) = match suit(c) {
        FOOL => ("★".to_string(), "★".to_string()),
        TRUMP => (rank(c).to_string(), rank(c).to_string()),
        s => (card_name(c), ["♠", "♥", "♣", "♦"][s as usize].to_string()),
    };
    if trump {
        cr.set_source_rgb(0.25, 0.15, 0.55);
    } else {
        let (r, g, b) = palette_rgb(if suit(c) % 2 == 1 { PAL_ICON_RED } else { PAL_ANSI_BLACK } as c_int);
        cr.set_source_rgb(r, g, b);
    }
    draw_text(cr, &index, h * 0.17, Anchor::Left, x + 4.0, y + 2.0);
    draw_text(cr, &middle, h * 0.36, Anchor::Middle, x + w / 2.0, y + h * 0.56);
    if trump {
        // The band of a trump, golden for an oudler
        if is_oudler(c) {
            cr.set_source_rgb(0.85, 0.6, 0.1);
        }
        fill_rect(cr, x + 5.0, y + h - 9.0, w - 10.0, 4.0);
    }
    if dimmed {
        cr.set_source_rgba(0.0, 0.0, 0.0, 0.35);
        fill_rect(cr, x, y, w, h);
    }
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
    let side = if role == "Taker" || role == "Partner" { (1.0, 0.8, 0.35) } else { (1.0, 1.0, 1.0) };
    let on_turn = g.turn == seat && !matches!(g.phase, Phase::Over | Phase::TrickEnd);
    let text = format!("{}  {}\n{}", NAMES[seat], g.scores[seat], if role.is_empty() { "-" } else { role });
    let (x, y) = if seat == ME {
        // Beside the line above the hand
        (80.0, l.hand(g.hands[ME].len().max(1))[0].1 - 40.0)
    } else {
        l.name(seat, g.players)
    };
    cr.set_source_rgba(0.0, 0.0, 0.0, if on_turn { 0.55 } else { 0.25 });
    fill_rect(cr, x - 66.0, y - 22.0, 132.0, 44.0);
    if on_turn {
        cr.set_source_rgb(1.0, 0.9, 0.3);
        cr.set_line_width(2.0);
        cr.rectangle(x - 66.0, y - 22.0, 132.0, 44.0);
        let _ = cr.stroke();
    }
    cr.set_source_rgb(side.0, side.1, side.2);
    draw_text(cr, &text, 14.0, Anchor::Middle, x, y);
}

fn half(n: i32) -> String {
    format!("{}{}", n / 2, if n % 2 == 0 { "" } else { ".5" })
}

/// The lines of the score
fn outcome_lines(g: &Tarot) -> Vec<String> {
    let Some(o) = &g.outcome else { return vec!["Everybody passed".into(), "A new deal, by the next player".into()] };
    let mut lines = vec![
        format!("{} {} the {}", NAMES[g.taker], if o.won() { "made" } else { "failed" }, g.contract.name()),
        format!("{} points for {} needed ({} oudler{})", half(o.made), half(o.needed), o.oudlers, if o.oudlers == 1 { "" } else { "s" }),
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
    lines.push((0..g.players).map(|s| format!("{} {:+}", NAMES[s], o.change[s])).collect::<Vec<_>>().join("   "));
    lines
}

fn draw_table(t: &Table, cr: &cairo::Context, width: c_int, height: c_int) {
    cr.set_source_rgb(0.12, 0.42, 0.22);
    let _ = cr.paint();
    let g = &t.game;
    let l = Layout::new(width, height);
    let (cx, cy) = l.centre();

    // The dog: face down during the auction, shown before the taker takes it
    let row = |i: usize| (cx + (i as f64 - g.dog.len() as f64 / 2.0) * (l.card_w + 4.0) + 2.0, cy - l.card_h / 2.0);
    let dog_left = g.phase == Phase::Over && g.outcome.is_some() && !g.contract.shows_dog();
    if matches!(g.phase, Phase::Bidding | Phase::Calling) {
        for i in 0..g.dog.len() {
            let (x, y) = row(i);
            cr.set_source_rgb(0.15, 0.25, 0.65);
            fill_rect(cr, x, y, l.card_w, l.card_h);
            cr.set_source_rgb(0.9, 0.9, 0.9);
            cr.set_line_width(1.5);
            cr.rectangle(x + 4.0, y + 4.0, l.card_w - 8.0, l.card_h - 8.0);
            let _ = cr.stroke();
        }
    } else if g.phase == Phase::Discarding {
        for (i, &c) in g.dog.iter().enumerate() {
            draw_card(cr, &l, row(i), c, Frame::Plain, false);
        }
    }

    // The trick
    let best = g.trick.best(g.players).map(|(_, c)| c);
    for (seat, c) in g.trick.played(g.players) {
        let frame = if best == Some(c) { Frame::Marked } else { Frame::Plain };
        draw_card(cr, &l, l.played(seat, g.players), c, frame, false);
    }

    for seat in 0..g.players {
        draw_seat(cr, &l, t, seat);
    }

    // The hand
    let hand = &g.hands[ME];
    let mine = t.my_cards_turn();
    let places = l.hand(hand.len());
    for (i, (&c, &(x, y))) in hand.iter().zip(&places).enumerate() {
        let chosen = t.chosen.contains(&c);
        let frame = if mine && t.cursor == Some(i) {
            Frame::Cursor
        } else if mine && g.phase == Phase::Discarding && g.dog.contains(&c) {
            Frame::Marked
        } else {
            Frame::Plain
        };
        let y = if chosen || (mine && t.cursor == Some(i)) { y - RAISE } else { y };
        draw_card(cr, &l, (x, y), c, frame, mine && !t.usable(c));
    }
    let top = places.first().map_or(l.height - l.card_h, |p| p.1);
    cr.set_source_rgb(1.0, 0.9, 0.3);
    draw_text(cr, &t.prompt(), 16.0, Anchor::Middle, cx, top - 30.0);

    if g.phase == Phase::Over {
        let mut lines = outcome_lines(g);
        if dog_left {
            lines.push(format!("The dog: {}", card_names(&g.dog)));
        }
        let (w, h) = ((l.width - 2.0 * MARGIN).min(560.0), 40.0 + 24.0 * lines.len() as f64);
        let mid = cy.max(h / 2.0) + 30.0;
        cr.set_source_rgba(0.0, 0.0, 0.0, 0.75);
        fill_rect(cr, cx - w / 2.0, mid - h / 2.0, w, h);
        for (i, line) in lines.iter().enumerate() {
            cr.set_source_rgb(1.0, if i == 0 { 0.9 } else { 1.0 }, if i == 0 { 0.3 } else { 1.0 });
            draw_text(cr, line, if i == 0 { 20.0 } else { 15.0 }, Anchor::Middle, cx, mid - h / 2.0 + 32.0 + 24.0 * i as f64);
        }
    }
}

// The tab

/// Show the game after a move, and wait for the next one of the others
fn table_changed(tab: &Rc<TarotTab>) {
    let mut t = tab.table.borrow_mut();
    let summary = t.summary();
    tab.status.set_text(&summary);
    tab.status.set_tooltip_text(Some(&summary));
    if let Some(timer) = t.timer.take() {
        timer.remove();
    }
    let n = t.game.hands[ME].len();
    t.cursor = t.cursor.filter(|_| n > 0).map(|i| i.min(n.saturating_sub(1)));
    if let Some(ms) = t.delay() {
        let weak = Rc::downgrade(tab);
        t.timer = Some(glib::timeout_add_local_once(Duration::from_millis(ms), move || {
            if let Some(tab) = weak.upgrade() {
                tab.table.borrow_mut().timer = None;
                others_step(&tab);
            }
        }));
    }
    let actions = t.actions();
    drop(t);

    while let Some(child) = tab.bar.first_child() {
        tab.bar.remove(&child);
    }
    for (i, (label, action, enabled)) in actions.into_iter().enumerate() {
        let button = tarot_button(&format!("{}: {label}", i + 1), &Rc::downgrade(tab), move |tab| {
            tab.table.borrow_mut().act(action);
            table_changed(tab);
        });
        button.set_sensitive(enabled);
        tab.bar.append(&button);
    }
    tab.area.queue_draw();
}

/// The game goes on by one move of the others
fn others_step(tab: &Rc<TarotTab>) {
    let mut t = tab.table.borrow_mut();
    if t.delay().is_none() {
        return;
    }
    tarot_ai::step(&mut t.game);
    drop(t);
    table_changed(tab);
}

fn on_tarot_click(tab: &Rc<TarotTab>, x: f64, y: f64) {
    tab.area.grab_focus();
    let mut t = tab.table.borrow_mut();
    if t.delay().is_some() {
        // No need to wait
        drop(t);
        others_step(tab);
        return;
    }
    let at = Layout::new(tab.area.width(), tab.area.height()).card_at(t.game.hands[ME].len(), x, y);
    let used = at.is_some_and(|i| t.use_card(i));
    if used {
        t.cursor = None;
    }
    drop(t);
    if used {
        table_changed(tab);
    }
}

fn on_tarot_key(tab: &Rc<TarotTab>, key: gdk::Key, state: gdk::ModifierType) -> glib::Propagation {
    use gdk::Key;
    use glib::Propagation::{Proceed, Stop};
    if state.contains(gdk::ModifierType::CONTROL_MASK) {
        if key == Key::w || key == Key::W {
            app_emit(tab.app, APP_EVENT_CLOSE_TAB);
            return Stop;
        }
        return Proceed; // Ctrl+Q and the others
    }
    if state.intersects(gdk::ModifierType::ALT_MASK | gdk::ModifierType::SUPER_MASK) {
        return Proceed;
    }

    let mut t = tab.table.borrow_mut();
    let n = t.game.hands[ME].len();
    match key {
        Key::Left | Key::KP_Left if n > 0 => t.cursor = Some(t.cursor.map_or(n - 1, |i| (i + n - 1) % n)),
        Key::Right | Key::KP_Right if n > 0 => t.cursor = Some(t.cursor.map_or(0, |i| (i + 1) % n)),
        Key::Left | Key::KP_Left | Key::Right | Key::KP_Right => {}
        Key::Return | Key::KP_Enter | Key::space => {
            if t.delay().is_some() {
                drop(t);
                others_step(tab);
                return Stop;
            }
            if t.game.phase == Phase::Over {
                t.act(Action::NextDeal);
            } else if let Some(i) = t.cursor {
                t.use_card(i);
            }
        }
        Key::r | Key::R => {
            let players = t.game.players;
            new_game(&mut t, players);
        }
        _ => {
            let digit = key.to_unicode().and_then(|c| c.to_digit(10)).filter(|&d| d > 0);
            let Some(digit) = digit else { return Proceed };
            if let Some(&(_, action, true)) = t.actions().get(digit as usize - 1) {
                t.act(action);
            }
        }
    }
    drop(t);
    table_changed(tab);
    Stop
}

fn new_game(t: &mut Table, players: usize) {
    t.game = Tarot::new(players, game_rand() as u32);
    t.cursor = None;
    t.chosen.clear();
}

/// Another number of players: a new game, the number kept for the next ones
fn on_players_chosen(tab: &Rc<TarotTab>, players: usize) {
    new_game(&mut tab.table.borrow_mut(), players);
    table_changed(tab);
    tab.app.settings_update(|s| s.tarot_players = players as c_int);
    let path = settings_store_path();
    let mut s = settings_store_load(&path);
    s.tarot_players = players as c_int;
    if let Err(e) = settings_store_save(&path, &s) {
        eprintln!("[ Tarot setting not saved: {} ]", e.message());
    }
}

/// A button of the tab, the focus back to the table once clicked
fn tarot_button(label: &str, tab: &Weak<TarotTab>, f: impl Fn(&Rc<TarotTab>) + 'static) -> gtk::Button {
    let button = gtk::Button::with_label(label);
    button.set_focusable(false);
    let tab = tab.clone();
    button.connect_clicked(move |_| {
        if let Some(tab) = tab.upgrade() {
            f(&tab);
            tab.area.grab_focus();
        }
    });
    button
}

/// The tarot tab; `app` is the application's data, alive as long as the tab
pub fn game_tarot_create_tab(app: App) -> gtk::Widget {
    let players = app.settings.get().tarot_players.clamp(3, MAX_PLAYERS as c_int) as usize;

    let page = gtk::Box::new(gtk::Orientation::Vertical, 0);
    page.set_vexpand(true);
    page.set_hexpand(true);

    let header = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    header.set_margin_start(12);
    header.set_margin_end(12);
    header.set_margin_top(8);
    header.set_margin_bottom(8);
    let title = gtk::Label::new(Some("<b>FRENCH TAROT</b>"));
    title.set_use_markup(true);
    header.append(&title);
    let status = gtk::Label::new(None);
    status.set_hexpand(true);
    status.set_ellipsize(pango::EllipsizeMode::End);
    header.append(&status);
    let choice = gtk::DropDown::from_strings(&PLAYERS);
    choice.set_tooltip_text(Some("New game with this number of players"));
    choice.set_selected(players as u32 - 3);
    header.append(&choice);

    let area = gtk::DrawingArea::new();
    area.set_vexpand(true);
    area.set_hexpand(true);
    area.set_focusable(true);

    // Its height kept while it is empty
    let bar = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    bar.set_halign(gtk::Align::Center);
    bar.set_margin_top(6);
    bar.set_margin_bottom(6);
    bar.set_size_request(-1, 36);

    let table = Table { game: Tarot::new(players, game_rand() as u32), cursor: None, chosen: Vec::new(), timer: None };
    let tab = Rc::new(TarotTab { app, area: area.clone(), status, bar: bar.clone(), table: RefCell::new(table) });
    let weak = Rc::downgrade(&tab);

    header.append(&tarot_button("New Game (R)", &weak, |tab| {
        let mut t = tab.table.borrow_mut();
        let players = t.game.players;
        new_game(&mut t, players);
        drop(t);
        table_changed(tab);
    }));

    let w = weak.clone();
    choice.connect_selected_notify(move |choice| {
        if let Some(tab) = w.upgrade() {
            on_players_chosen(&tab, choice.selected() as usize + 3);
            tab.area.grab_focus();
        }
    });

    let w = weak.clone();
    area.set_draw_func(move |_, cr, width, height| {
        if let Some(tab) = w.upgrade() {
            draw_table(&tab.table.borrow(), cr, width, height);
        }
    });

    let click = gtk::GestureClick::new();
    let w = weak.clone();
    click.connect_pressed(move |_, _, x, y| {
        if let Some(tab) = w.upgrade() {
            on_tarot_click(&tab, x, y);
        }
    });
    area.add_controller(click);

    let keys = gtk::EventControllerKey::new();
    keys.connect_key_pressed(move |_, key, _, state| match weak.upgrade() {
        Some(tab) => on_tarot_key(&tab, key, state),
        None => glib::Propagation::Proceed,
    });
    area.add_controller(keys);

    let footer = gtk::Label::new(Some(
        "Click a card, or Left / Right and Enter: Play  |  1-5: Buttons  |  Click the table: Do not wait  |  R: New Game",
    ));
    footer.set_ellipsize(pango::EllipsizeMode::End);
    footer.set_margin_bottom(6);

    page.append(&header);
    page.append(&area);
    page.append(&bar);
    page.append(&footer);

    table_changed(&tab);
    set_rust_data(&page, "tarot-data", tab);
    set_data_ptr(&page, c"game-focus-widget", area.as_ptr().cast());
    page.upcast()
}
