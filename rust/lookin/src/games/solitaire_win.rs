//! The end of a Solitaire game that is won (games/solitaire_win.rs): the
//! cards leave the foundations one after the other, from the Kings down, and
//! bounce out of the table. Each leaves its trail, kept in a picture of the
//! size of the table. Only where the cards are: game_cards draws them.

#![forbid(unsafe_code)]

use crate::games::game_rand::GameRand;
use gtk4::cairo;

/// Steps a second, whatever the rate of the screen
const STEPS: f64 = 60.0;
/// Steps between two cards
const LAUNCH_EVERY: u32 = 8;
const GRAVITY: f64 = 1500.0 / (STEPS * STEPS);
const BOUNCE: f64 = 0.8;

/// The table: its size and that of a card, where the foundations are
#[derive(Clone, Copy, PartialEq)]
pub struct Place {
    pub width: f64,
    pub height: f64,
    pub card_width: f64,
    pub card_height: f64,
    pub foundations: [(f64, f64); 4],
}

/// A card out of its foundation
#[derive(Clone, Copy)]
pub struct Flying {
    pub foundation: usize,
    pub rank: i32,
    pub x: f64,
    pub y: f64,
    dx: f64,
    dy: f64,
}

pub struct WinShow {
    rand: GameRand,
    flying: Vec<Flying>,
    launched: usize,
    wait: u32,
    last: Option<i64>,                                // time of the last step (us)
    trail: Option<(cairo::ImageSurface, Place, i32)>, // with its table and scale
}

impl WinShow {
    /// animated: false to go straight to the end
    pub fn new(seed: u32, animated: bool) -> WinShow {
        let launched = if animated { 0 } else { 52 };
        WinShow { rand: GameRand::new(seed), flying: Vec::new(), launched, wait: 0, last: None, trail: None }
    }

    /// Every card is out of the table
    pub fn done(&self) -> bool {
        self.launched == 52 && self.flying.is_empty()
    }

    /// Cards still on a foundation (all of them when nothing was animated)
    pub fn left(&self, foundation: usize) -> usize {
        if self.trail.is_none() && self.done() {
            return 13;
        }
        13 - (self.launched + 3 - foundation) / 4
    }

    pub fn step(&mut self, place: &Place) {
        if self.launched < 52 && self.wait == 0 {
            let (foundation, rank) = (self.launched % 4, 13 - (self.launched / 4) as i32);
            let (x, y) = place.foundations[foundation];
            let mut random = |from: i32, to: i32| f64::from(from + self.rand.rand() % (to - from)) / STEPS;
            let speed = random(160, 480);
            let dy = -random(0, 260);
            // More to the left: the foundations are at the right
            let dx = if random(0, 100) * STEPS < 75.0 { -speed } else { speed };
            self.flying.push(Flying { foundation, rank, x, y, dx, dy });
            self.launched += 1;
            self.wait = LAUNCH_EVERY;
        }
        self.wait = self.wait.saturating_sub(1);
        let floor = (place.height - place.card_height).max(0.0);
        for c in &mut self.flying {
            c.x += c.dx;
            c.dy += GRAVITY;
            c.y += c.dy;
            if c.y > floor {
                c.y = floor;
                c.dy = -c.dy * BOUNCE;
            }
        }
        self.flying.retain(|c| c.x > -place.card_width && c.x < place.width);
    }

    /// The steps up to the time now (us), each card drawn on the trail after
    /// each: draw(cairo, card)
    pub fn advance(&mut self, now: i64, place: &Place, scale: i32, draw: impl Fn(&cairo::Context, &Flying)) {
        let step = (1e6 / STEPS) as i64;
        let last = *self.last.get_or_insert(now - step);
        // After a pause (the tab was hidden), on from where it was
        let steps = ((now - last) / step).min(6);
        if steps == 0 {
            return;
        }
        self.last = Some(if steps == 6 { now } else { last + steps * step });
        if !self.trail.as_ref().is_some_and(|(_, p, s)| p == place && *s == scale) {
            let size = |v: f64| (v.ceil() as i32 * scale).max(1);
            let Ok(surface) = cairo::ImageSurface::create(cairo::Format::ARgb32, size(place.width), size(place.height))
            else {
                return;
            };
            surface.set_device_scale(f64::from(scale), f64::from(scale));
            self.trail = Some((surface, *place, scale));
        }
        let cr = self.trail.as_ref().and_then(|(s, ..)| cairo::Context::new(s).ok());
        for _ in 0..steps {
            self.step(place);
            if let Some(cr) = &cr {
                self.flying.iter().for_each(|c| draw(cr, c));
            }
        }
    }

    pub fn paint(&self, cr: &cairo::Context) {
        if let Some((surface, ..)) = &self.trail {
            if cr.set_source_surface(surface, 0.0, 0.0).is_ok() {
                let _ = cr.paint();
            }
        }
    }
}
