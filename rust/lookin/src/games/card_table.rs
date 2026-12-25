//! The table of the trick-taking card games (games/card_table.rs), shared by
//! `game_tarot` and `game_belote`: the places of the cards and of the players,
//! their drawing on green felt, and the tab with its header, its buttons, the
//! clicks, the keys and the pace of the players the program holds. A game
//! gives the rest (`TableGame`).

#![forbid(unsafe_code)]

use crate::core::app_events::app_emit;
use crate::core::app_events::AppEvent;
use crate::core::app_types::App;
use crate::gtk_glue::set_rust_data;
use crate::theme::fonts::fonts_family;
use crate::theme::fonts::FontRole;
use crate::theme::palette::{palette_rgb, PAL_ANSI_BLACK, PAL_ICON_RED};
use gtk4 as gtk;
use gtk4::cairo;
use gtk4::gdk;
use gtk4::glib;
use gtk4::pango;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::ffi::c_int;
use std::rc::{Rc, Weak};
use std::time::Duration;

/// The user's seat
pub const ME: usize = 0;
/// The suits in the order of the cards
pub const SUITS: [&str; 4] = ["♠", "♥", "♣", "♦"];

const MARGIN: f64 = 16.0;
/// How high a chosen card stands out of the hand
pub const RAISE: f64 = 14.0;

// Geometry

/// Where things are in an area of a size
pub struct Layout {
    pub width: f64,
    pub height: f64,
    pub card_w: f64,
    pub card_h: f64,
}

impl Layout {
    pub fn new(width: c_int, height: c_int) -> Layout {
        let (width, height) = (f64::from(width), f64::from(height));
        let card_h = (height * 0.2).clamp(60.0, 130.0);
        Layout { width, height, card_w: card_h * 0.6, card_h }
    }

    /// The cards of a hand of n, on two rows when they are too tight
    pub fn hand(&self, n: usize) -> Vec<(f64, f64)> {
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
    pub fn card_at(&self, n: usize, x: f64, y: f64) -> Option<usize> {
        let inside =
            |&(cx, cy): &(f64, f64)| x >= cx && x < cx + self.card_w && y >= cy - RAISE / 2.0 && y < cy + self.card_h;
        self.hand(n).iter().rposition(inside)
    }

    /// The middle of the table, above the hand and its line of text
    pub fn centre(&self) -> (f64, f64) {
        (self.width / 2.0, (self.height - self.card_h * 1.5 - 40.0) / 2.0 + 14.0)
    }

    /// A seat's direction from the middle: the user below, then the others
    /// counterclockwise, as they play
    fn direction(seat: usize, players: usize) -> (f64, f64) {
        let angle = std::f64::consts::PI * (0.5 - 2.0 * seat as f64 / players as f64);
        (angle.cos(), angle.sin())
    }

    /// The card a seat played
    pub fn played(&self, seat: usize, players: usize) -> (f64, f64) {
        let ((cx, cy), (dx, dy)) = (self.centre(), Layout::direction(seat, players));
        (cx + dx * self.card_w * 1.6 - self.card_w / 2.0, cy + dy * self.card_h * 0.55 - self.card_h / 2.0)
    }

    /// The middle of a seat's name
    fn name(&self, seat: usize, players: usize) -> (f64, f64) {
        let ((cx, cy), (dx, dy)) = (self.centre(), Layout::direction(seat, players));
        ((cx + dx * self.width * 0.42).clamp(80.0, (self.width - 80.0).max(80.0)), (cy + dy * cy).max(30.0))
    }

    /// The middle of a seat's box: the user's beside the line of text above
    /// their hand of n
    pub fn seat_box(&self, seat: usize, players: usize, n: usize) -> (f64, f64) {
        if seat == ME {
            (80.0, self.hand(n.max(1))[0].1 - 40.0)
        } else {
            self.name(seat, players)
        }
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
    let mut fd = pango::FontDescription::from_string(&fonts_family(FontRole::Ui));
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
pub enum Frame {
    Plain,
    /// The keys are on it
    Cursor,
    /// It stands out: wins the trick, came from the dog...
    Marked,
}

pub type Rgb = (f64, f64, f64);

/// The paper of an ordinary card
pub const PAPER: Rgb = (0.98, 0.98, 0.98);

/// What is drawn on a card
pub struct Face {
    /// In the corner
    pub index: String,
    pub middle: String,
    pub ink: Rgb,
    pub paper: Rgb,
    /// A band at the bottom, for a trump
    pub band: Option<Rgb>,
}

/// Black or red
pub fn suit_ink(suit: u8) -> Rgb {
    palette_rgb(if suit % 2 == 1 { PAL_ICON_RED } else { PAL_ANSI_BLACK } as c_int)
}

fn set_colour(cr: &cairo::Context, (r, g, b): Rgb) {
    cr.set_source_rgb(r, g, b);
}

pub fn draw_card(cr: &cairo::Context, l: &Layout, (x, y): (f64, f64), face: &Face, frame: Frame, dimmed: bool) {
    let (w, h) = (l.card_w, l.card_h);
    cr.set_source_rgba(0.0, 0.0, 0.0, 0.3);
    fill_rect(cr, x + 2.0, y + 2.0, w, h);
    set_colour(cr, face.paper);
    fill_rect(cr, x, y, w, h);
    let (line, colour) = match frame {
        Frame::Plain => (1.0, (0.5, 0.5, 0.5)),
        Frame::Cursor => (3.0, (0.0, 0.6, 1.0)),
        Frame::Marked => (3.0, (0.95, 0.7, 0.1)),
    };
    cr.set_line_width(line);
    set_colour(cr, colour);
    cr.rectangle(x, y, w, h);
    let _ = cr.stroke();

    set_colour(cr, face.ink);
    draw_text(cr, &face.index, h * 0.17, Anchor::Left, x + 4.0, y + 2.0);
    draw_text(cr, &face.middle, h * 0.36, Anchor::Middle, x + w / 2.0, y + h * 0.56);
    if let Some(band) = face.band {
        set_colour(cr, band);
        fill_rect(cr, x + 5.0, y + h - 9.0, w - 10.0, 4.0);
    }
    if dimmed {
        cr.set_source_rgba(0.0, 0.0, 0.0, 0.35);
        fill_rect(cr, x, y, w, h);
    }
}

/// A card face down
pub fn draw_back(cr: &cairo::Context, l: &Layout, (x, y): (f64, f64)) {
    cr.set_source_rgb(0.15, 0.25, 0.65);
    fill_rect(cr, x, y, l.card_w, l.card_h);
    cr.set_source_rgb(0.9, 0.9, 0.9);
    cr.set_line_width(1.5);
    cr.rectangle(x + 4.0, y + 4.0, l.card_w - 8.0, l.card_h - 8.0);
    let _ = cr.stroke();
}

/// The box of a player: two lines, golden for the taker's side, framed on
/// their turn
pub fn draw_seat_box(cr: &cairo::Context, (x, y): (f64, f64), text: &str, golden: bool, on_turn: bool) {
    cr.set_source_rgba(0.0, 0.0, 0.0, if on_turn { 0.55 } else { 0.25 });
    fill_rect(cr, x - 66.0, y - 22.0, 132.0, 44.0);
    if on_turn {
        cr.set_source_rgb(1.0, 0.9, 0.3);
        cr.set_line_width(2.0);
        cr.rectangle(x - 66.0, y - 22.0, 132.0, 44.0);
        let _ = cr.stroke();
    }
    set_colour(cr, if golden { (1.0, 0.8, 0.35) } else { (1.0, 1.0, 1.0) });
    draw_text(cr, text, 14.0, Anchor::Middle, x, y);
}

/// What is expected now, above the hand of n
pub fn draw_prompt(cr: &cairo::Context, l: &Layout, n: usize, text: &str) {
    let top = l.hand(n).first().map_or(l.height - l.card_h, |p| p.1);
    cr.set_source_rgb(1.0, 0.9, 0.3);
    draw_text(cr, text, 16.0, Anchor::Middle, l.width / 2.0, top - 30.0);
}

/// The lines of the score, the first one as a title
pub fn draw_panel(cr: &cairo::Context, l: &Layout, lines: &[String]) {
    let (cx, cy) = l.centre();
    let (w, h) = ((l.width - 2.0 * MARGIN).min(560.0), 40.0 + 24.0 * lines.len() as f64);
    let mid = cy.max(h / 2.0) + 30.0;
    cr.set_source_rgba(0.0, 0.0, 0.0, 0.75);
    fill_rect(cr, cx - w / 2.0, mid - h / 2.0, w, h);
    for (i, line) in lines.iter().enumerate() {
        let title = i == 0;
        set_colour(cr, if title { (1.0, 0.9, 0.3) } else { (1.0, 1.0, 1.0) });
        draw_text(
            cr,
            line,
            if title { 20.0 } else { 15.0 },
            Anchor::Middle,
            cx,
            mid - h / 2.0 + 32.0 + 24.0 * i as f64,
        );
    }
}

// The tab

/// A game on the table
pub trait TableGame: 'static {
    /// What a button of the bar does
    type Action: Copy + 'static;

    /// What the user may do with the buttons, and whether now; the only one
    /// once the deal is over starts the next
    fn actions(&self) -> Vec<(String, Self::Action, bool)>;
    fn act(&mut self, action: Self::Action);
    /// A card of the user's hand clicked: whether it did something
    fn use_card(&mut self, index: usize) -> bool;
    fn hand_len(&self) -> usize;
    fn is_over(&self) -> bool;
    /// How long before the game goes on by itself (None: the user's turn)
    fn delay(&self) -> Option<u64>;
    /// The game goes on by one move of the others
    fn others_step(&mut self);
    fn new_game(&mut self);
    /// The line of the header
    fn summary(&self) -> String;
    /// Everything on the felt; the keys are on the card `cursor` of the hand
    fn draw(&self, cr: &cairo::Context, l: &Layout, cursor: Option<usize>);
}

/// The tab: its widgets and the game
pub struct CardTab<G> {
    app: App,
    area: gtk::DrawingArea,
    status: gtk::Label,
    bar: gtk::Box,
    game: RefCell<G>,
    /// The card of the hand the keys are on
    cursor: Cell<Option<usize>>,
    /// The next move of the others, waiting
    timer: Cell<Option<glib::SourceId>>,
}

impl<G: TableGame> CardTab<G> {
    pub fn app(&self) -> App {
        self.app
    }

    /// Another game in the place of this one
    pub fn restart(self: &Rc<Self>, game: G) {
        self.game.replace(game);
        self.cursor.set(None);
        self.changed();
        self.area.grab_focus();
    }

    /// Show the game after a move, and wait for the next one of the others
    fn changed(self: &Rc<Self>) {
        let g = self.game.borrow();
        let summary = g.summary();
        self.status.set_text(&summary);
        self.status.set_tooltip_text(Some(&summary));
        if let Some(timer) = self.timer.take() {
            timer.remove();
        }
        let n = g.hand_len();
        self.cursor.set(self.cursor.get().filter(|_| n > 0).map(|i| i.min(n.saturating_sub(1))));
        if let Some(ms) = g.delay() {
            let weak = Rc::downgrade(self);
            self.timer.set(Some(glib::timeout_add_local_once(Duration::from_millis(ms), move || {
                if let Some(tab) = weak.upgrade() {
                    tab.timer.set(None);
                    tab.others_step();
                }
            })));
        }
        let actions = g.actions();
        drop(g);

        while let Some(child) = self.bar.first_child() {
            self.bar.remove(&child);
        }
        for (i, (label, action, enabled)) in actions.into_iter().enumerate() {
            let button = table_button(&format!("{}: {label}", i + 1), &Rc::downgrade(self), move |tab| tab.act(action));
            button.set_sensitive(enabled);
            self.bar.append(&button);
        }
        self.area.queue_draw();
    }

    fn act(self: &Rc<Self>, action: G::Action) {
        let mut g = self.game.borrow_mut();
        if g.is_over() {
            self.cursor.set(None);
        }
        g.act(action);
        drop(g);
        self.changed();
    }

    fn new_game(self: &Rc<Self>) {
        self.game.borrow_mut().new_game();
        self.cursor.set(None);
        self.changed();
    }

    fn others_step(self: &Rc<Self>) {
        let mut g = self.game.borrow_mut();
        if g.delay().is_none() {
            return;
        }
        g.others_step();
        drop(g);
        self.changed();
    }

    fn on_click(self: &Rc<Self>, x: f64, y: f64) {
        self.area.grab_focus();
        if self.game.borrow().delay().is_some() {
            self.others_step(); // no need to wait
            return;
        }
        let mut g = self.game.borrow_mut();
        let at = Layout::new(self.area.width(), self.area.height()).card_at(g.hand_len(), x, y);
        let used = at.is_some_and(|i| g.use_card(i));
        drop(g);
        if used {
            self.cursor.set(None);
            self.changed();
        }
    }

    fn on_key(self: &Rc<Self>, key: gdk::Key, state: gdk::ModifierType) -> glib::Propagation {
        use gdk::Key;
        use glib::Propagation::{Proceed, Stop};
        if state.contains(gdk::ModifierType::CONTROL_MASK) {
            if key == Key::w || key == Key::W {
                app_emit(self.app, AppEvent::CloseTab);
                return Stop;
            }
            return Proceed; // Ctrl+Q and the others
        }
        if state.intersects(gdk::ModifierType::ALT_MASK | gdk::ModifierType::SUPER_MASK) {
            return Proceed;
        }

        let n = self.game.borrow().hand_len();
        let cursor = self.cursor.get();
        match key {
            Key::Left | Key::KP_Left if n > 0 => self.cursor.set(Some(cursor.map_or(n - 1, |i| (i + n - 1) % n))),
            Key::Right | Key::KP_Right if n > 0 => self.cursor.set(Some(cursor.map_or(0, |i| (i + 1) % n))),
            Key::Left | Key::KP_Left | Key::Right | Key::KP_Right => {}
            Key::Return | Key::KP_Enter | Key::space => {
                if self.game.borrow().delay().is_some() {
                    self.others_step();
                    return Stop;
                }
                if self.game.borrow().is_over() {
                    self.press_button(0);
                    return Stop;
                }
                if let Some(i) = cursor {
                    self.game.borrow_mut().use_card(i);
                }
            }
            Key::r | Key::R => {
                self.new_game();
                return Stop;
            }
            _ => {
                let digit = key.to_unicode().and_then(|c| c.to_digit(10)).filter(|&d| d > 0);
                let Some(digit) = digit else { return Proceed };
                self.press_button(digit as usize - 1);
                return Stop;
            }
        }
        self.changed();
        Stop
    }

    /// The action of a button, when it may be pressed
    fn press_button(self: &Rc<Self>, index: usize) {
        let actions = self.game.borrow().actions();
        if let Some(&(_, action, true)) = actions.get(index) {
            self.act(action);
        }
    }
}

/// A button of the tab, the focus back to the table once clicked
fn table_button<G: TableGame>(
    label: &str,
    tab: &Weak<CardTab<G>>,
    f: impl Fn(&Rc<CardTab<G>>) + 'static,
) -> gtk::Button {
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

/// The tab of a game: its page, and what the page keeps alive. `choice` is a
/// widget of the header, `buttons` the most the bar shows; `app` is the
/// application's data, alive as long as the tab
pub fn card_table_new<G: TableGame>(
    app: App,
    title: &str,
    choice: Option<&gtk::Widget>,
    buttons: u32,
    game: G,
) -> (gtk::Widget, Rc<CardTab<G>>) {
    let page = gtk::Box::new(gtk::Orientation::Vertical, 0);
    page.set_vexpand(true);
    page.set_hexpand(true);

    let header = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    header.set_margin_start(12);
    header.set_margin_end(12);
    header.set_margin_top(8);
    header.set_margin_bottom(8);
    let title_label = gtk::Label::new(None);
    title_label.set_markup(&format!("<b>{}</b>", glib::markup_escape_text(title)));
    header.append(&title_label);
    let status = gtk::Label::new(None);
    status.set_hexpand(true);
    status.set_ellipsize(pango::EllipsizeMode::End);
    header.append(&status);
    if let Some(choice) = choice {
        header.append(choice);
    }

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

    let tab = Rc::new(CardTab {
        app,
        area: area.clone(),
        status,
        bar: bar.clone(),
        game: RefCell::new(game),
        cursor: Cell::new(None),
        timer: Cell::new(None),
    });
    let weak = Rc::downgrade(&tab);
    header.append(&table_button("New Game (R)", &weak, |tab| tab.new_game()));

    let w = weak.clone();
    area.set_draw_func(move |_, cr, width, height| {
        if let Some(tab) = w.upgrade() {
            cr.set_source_rgb(0.12, 0.42, 0.22);
            let _ = cr.paint();
            tab.game.borrow().draw(cr, &Layout::new(width, height), tab.cursor.get());
        }
    });

    let click = gtk::GestureClick::new();
    let w = weak.clone();
    click.connect_pressed(move |_, _, x, y| {
        if let Some(tab) = w.upgrade() {
            tab.on_click(x, y);
        }
    });
    area.add_controller(click);

    let keys = gtk::EventControllerKey::new();
    keys.connect_key_pressed(move |_, key, _, state| match weak.upgrade() {
        Some(tab) => tab.on_key(key, state),
        None => glib::Propagation::Proceed,
    });
    area.add_controller(keys);

    let footer = gtk::Label::new(Some(&format!(
        "Click a card, or Left / Right and Enter: Play  |  1-{buttons}: Buttons  |  Click the table: Do not wait  |  R: New Game"
    )));
    footer.set_ellipsize(pango::EllipsizeMode::End);
    footer.set_margin_bottom(6);

    page.append(&header);
    page.append(&area);
    page.append(&bar);
    page.append(&footer);

    tab.changed();
    set_rust_data(&page, "card-table", tab.clone());
    crate::widgets::focus_route::set_page_focus(&page, &area);
    (page.upcast(), tab)
}
