//! Space Commander (Space Invaders) arcade game for LookinFiles
//! (games/game_space.rs): the ship, its lasers, the alien fleet and its
//! bombs, the UFO, the bunkers and a starfield on a 640 × 480 field scaled
//! into a drawing area; a 33 ms tick while the tab is shown.
//!
//! The field in f32, the random draws from the sequence
//! of rand() (game_rand).

#![forbid(unsafe_code)]

use crate::core::app_events::app_emit;
use crate::core::app_events::AppEvent;
use crate::core::app_types::App;
use crate::games::game_rand::game_rand;
use crate::gtk_glue::set_rust_data;
use crate::theme::palette::{
    palette_rgb, PAL_BG_VIEW, PAL_ICON_GREEN, PAL_ICON_ORANGE, PAL_ICON_PURPLE, PAL_ICON_RED, PAL_ICON_YELLOW,
    PAL_LINK, PAL_SUCCESS,
};
use gtk4 as gtk;
use gtk4::cairo;
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::RefCell;
use std::f64::consts::PI;
use std::rc::{Rc, Weak};

const SPACE_WIDTH: f32 = 640.0;
const SPACE_HEIGHT: f32 = 480.0;
const ALIEN_ROWS: usize = 5;
const ALIEN_COLS: usize = 8;

#[derive(Clone, Copy, Default)]
struct Laser {
    x: f32,
    y: f32,
    active: bool,
}

#[derive(Clone, Copy, Default)]
struct Alien {
    x: f32,
    y: f32,
    alive: bool,
}

#[derive(Clone, Copy, Default)]
struct Bunker {
    x: f32,
    health: [[i32; 4]; 3], // 3x4 block grid per bunker
}

struct SpaceGame {
    paused: bool,
    game_over: bool,
    score: i32,
    high_score: i32,
    lives: i32,
    wave: i32,

    // Player
    ship_x: f32,
    key_left: bool,
    key_right: bool,

    // Lasers & Bombs
    player_lasers: [Laser; 3],
    alien_bombs: [Laser; 6],

    // Aliens
    aliens: [[Alien; ALIEN_COLS]; ALIEN_ROWS],
    fleet_dir: f32, // +1 or -1
    fleet_speed: f32,
    anim_frame: i32,
    aliens_left: i32,

    // UFO
    ufo_x: f32,
    ufo_active: bool,

    // Bunkers
    bunkers: [Bunker; 4],

    // Starfield
    stars_x: [f32; 40],
    stars_y: [f32; 40],
}

impl Default for SpaceGame {
    fn default() -> Self {
        SpaceGame {
            paused: false,
            game_over: false,
            score: 0,
            high_score: 0,
            lives: 0,
            wave: 0,
            ship_x: 0.0,
            key_left: false,
            key_right: false,
            player_lasers: Default::default(),
            alien_bombs: Default::default(),
            aliens: Default::default(),
            fleet_dir: 0.0,
            fleet_speed: 0.0,
            anim_frame: 0,
            aliens_left: 0,
            ufo_x: 0.0,
            ufo_active: false,
            bunkers: Default::default(),
            stars_x: [0.0; 40],
            stars_y: [0.0; 40],
        }
    }
}

/// rand() of the C library (its sequence)
fn crand() -> i32 {
    game_rand()
}

impl Bunker {
    /// The row of a bunker block hit at (x, y), when it has health left
    fn cell(&self, x: f32, y: f32) -> Option<(usize, usize)> {
        let bc = ((x - self.x) / 12.0) as i32;
        let br = ((y - 380.0) / 10.0) as i32;
        if (0..4).contains(&bc) && (0..3).contains(&br) && self.health[br as usize][bc as usize] > 0 {
            Some((br as usize, bc as usize))
        } else {
            None
        }
    }
}

impl SpaceGame {
    fn init_fleet(&mut self) {
        self.aliens_left = (ALIEN_ROWS * ALIEN_COLS) as i32;
        self.fleet_dir = 1.0;
        self.fleet_speed = 1.0 + (self.wave - 1) as f32 * 0.3;
        self.anim_frame = 0;

        for r in 0..ALIEN_ROWS {
            for c in 0..ALIEN_COLS {
                let a = &mut self.aliens[r][c];
                a.x = 100.0 + c as f32 * 50.0;
                a.y = 70.0 + r as f32 * 35.0;
                a.alive = true;
            }
        }

        // Bunkers
        for (b, bunker) in self.bunkers.iter_mut().enumerate() {
            bunker.x = 80.0 + b as f32 * 135.0;
            for r in 0..3 {
                for c in 0..4 {
                    bunker.health[r][c] = if r == 2 && (c == 1 || c == 2) { 0 } else { 3 };
                }
            }
        }

        self.ufo_active = false;
        self.ufo_x = -50.0;
    }

    fn init_game(&mut self) {
        self.score = 0;
        self.lives = 3;
        self.wave = 1;
        self.ship_x = SPACE_WIDTH * 0.5;
        self.game_over = false;
        self.paused = false;
        self.key_left = false;
        self.key_right = false;

        for l in self.player_lasers.iter_mut() {
            l.active = false;
        }
        for b in self.alien_bombs.iter_mut() {
            b.active = false;
        }

        for i in 0..40 {
            self.stars_x[i] = (crand() % SPACE_WIDTH as i32) as f32;
            self.stars_y[i] = (crand() % SPACE_HEIGHT as i32) as f32;
        }

        self.init_fleet();
    }

    /// Move the lasers of the player, with what they hit
    fn move_lasers(&mut self) {
        for i in 0..3 {
            if !self.player_lasers[i].active {
                continue;
            }
            self.player_lasers[i].y -= 9.0;
            if self.player_lasers[i].y < 0.0 {
                self.player_lasers[i].active = false;
                continue;
            }

            // Laser vs Aliens
            'rows: for r in 0..ALIEN_ROWS {
                for c in 0..ALIEN_COLS {
                    let laser = self.player_lasers[i];
                    let a = &mut self.aliens[r][c];
                    if a.alive && (laser.x - a.x).abs() < 18.0 && (laser.y - a.y).abs() < 14.0 {
                        a.alive = false;
                        self.player_lasers[i].active = false;
                        self.aliens_left -= 1;
                        let pts = if r == 0 {
                            30
                        } else if r <= 2 {
                            20
                        } else {
                            10
                        };
                        self.score += pts;
                        break 'rows;
                    }
                }
            }

            // Laser vs UFO
            let laser = self.player_lasers[i];
            if laser.active && self.ufo_active && (laser.x - self.ufo_x).abs() < 25.0 && (laser.y - 35.0).abs() < 12.0 {
                self.ufo_active = false;
                self.player_lasers[i].active = false;
                self.score += 100 + (crand() % 4) * 50;
            }

            // Laser vs Bunkers
            if self.player_lasers[i].active {
                let laser = self.player_lasers[i];
                for b in 0..4 {
                    if (laser.x - (self.bunkers[b].x + 24.0)).abs() < 30.0 && laser.y >= 380.0 && laser.y <= 410.0 {
                        if let Some((br, bc)) = self.bunkers[b].cell(laser.x, laser.y) {
                            self.bunkers[b].health[br][bc] -= 1;
                            self.player_lasers[i].active = false;
                            break;
                        }
                    }
                }
            }
        }
    }

    /// Move the aliens, which come down at each edge
    fn move_fleet(&mut self) {
        let speed = self.fleet_speed * (1.0 + (40 - self.aliens_left) as f32 * 0.05);
        let mut hit_edge = false;

        for row in self.aliens.iter_mut() {
            for a in row.iter_mut() {
                if a.alive {
                    a.x += self.fleet_dir * speed;
                    if (a.x > SPACE_WIDTH - 30.0 && self.fleet_dir > 0.0) || (a.x < 30.0 && self.fleet_dir < 0.0) {
                        hit_edge = true;
                    }
                    if a.y >= 430.0 {
                        self.game_over = true;
                    }
                }
            }
        }

        if hit_edge {
            self.fleet_dir = -self.fleet_dir;
            for row in self.aliens.iter_mut() {
                for a in row.iter_mut() {
                    a.y += 12.0;
                }
            }
        }
    }

    /// Drop and move the bombs of the aliens, with what they hit
    fn move_bombs(&mut self) {
        for i in 0..6 {
            if !self.alien_bombs[i].active && (crand() % 120 == 0) && self.aliens_left > 0 {
                let c = (crand() % ALIEN_COLS as i32) as usize;
                for r in (0..ALIEN_ROWS).rev() {
                    if self.aliens[r][c].alive {
                        self.alien_bombs[i].x = self.aliens[r][c].x;
                        self.alien_bombs[i].y = self.aliens[r][c].y + 12.0;
                        self.alien_bombs[i].active = true;
                        break;
                    }
                }
            }

            if !self.alien_bombs[i].active {
                continue;
            }
            self.alien_bombs[i].y += 4.5;
            if self.alien_bombs[i].y > SPACE_HEIGHT {
                self.alien_bombs[i].active = false;
                continue;
            }

            // Bomb vs Player
            let bomb = self.alien_bombs[i];
            if (bomb.x - self.ship_x).abs() < 18.0 && (bomb.y - 440.0).abs() < 12.0 {
                self.alien_bombs[i].active = false;
                self.lives -= 1;
                if self.lives <= 0 {
                    self.game_over = true;
                } else {
                    self.ship_x = SPACE_WIDTH * 0.5;
                }
            }

            // Bomb vs Bunkers
            for b in 0..4 {
                let bomb = self.alien_bombs[i];
                if bomb.active
                    && (bomb.x - (self.bunkers[b].x + 24.0)).abs() < 30.0
                    && bomb.y >= 380.0
                    && bomb.y <= 410.0
                {
                    if let Some((br, bc)) = self.bunkers[b].cell(bomb.x, bomb.y) {
                        self.bunkers[b].health[br][bc] -= 1;
                        self.alien_bombs[i].active = false;
                        break;
                    }
                }
            }
        }
    }

    /// One step of the game (the tick's, without the labels)
    fn step(&mut self) {
        // Move stars
        for i in 0..40 {
            self.stars_y[i] += 0.5;
            if self.stars_y[i] > SPACE_HEIGHT {
                self.stars_y[i] = 0.0;
                self.stars_x[i] = (crand() % SPACE_WIDTH as i32) as f32;
            }
        }

        // Move Player
        if self.key_left && self.ship_x > 30.0 {
            self.ship_x -= 5.0;
        }
        if self.key_right && self.ship_x < SPACE_WIDTH - 30.0 {
            self.ship_x += 5.0;
        }

        self.move_lasers();

        self.move_fleet();

        self.move_bombs();

        // UFO
        if !self.ufo_active && crand() % 500 == 0 {
            self.ufo_active = true;
            self.ufo_x = -40.0;
        }
        if self.ufo_active {
            self.ufo_x += 2.5;
            if self.ufo_x > SPACE_WIDTH + 40.0 {
                self.ufo_active = false;
            }
        }

        // Next Wave
        if self.aliens_left <= 0 {
            self.wave += 1;
            self.score += 500;
            self.init_fleet();
        }

        if self.score > self.high_score {
            self.high_score = self.score;
        }
    }
}

/// The tab: its widgets, its timer and the game
struct SpaceTab {
    app: App,
    area: gtk::DrawingArea,
    score_label: gtk::Label,
    status_label: gtk::Label,
    timer: RefCell<Option<glib::SourceId>>,
    game: RefCell<SpaceGame>,
}

impl Drop for SpaceTab {
    fn drop(&mut self) {
        if let Some(timer) = self.timer.take() {
            timer.remove();
        }
    }
}

impl SpaceTab {
    fn tick(&self) {
        let mut g = self.game.borrow_mut();
        if g.paused || g.game_over {
            return;
        }
        // Wait while the tab is not shown (another tab or workspace)
        if !self.area.is_mapped() {
            return;
        }

        g.step();

        // Update labels
        self.score_label
            .set_text(&format!("Score: {}   High: {}   Lives: {}   Wave: {}", g.score, g.high_score, g.lives, g.wave));

        if g.game_over {
            self.status_label.set_text("GAME OVER - Press R to Restart");
        } else if g.paused {
            self.status_label.set_text("PAUSED");
        } else {
            self.status_label.set_text("");
        }

        self.area.queue_draw();
    }
}

fn rgb_of(role: usize) -> (f64, f64, f64) {
    let (r, g, b) = palette_rgb(role as i32);
    (r, g, b)
}

impl SpaceGame {
    fn draw(&self, cr: &cairo::Context, width: i32, height: i32) {
        let (bg_r, bg_g, bg_b) = rgb_of(PAL_BG_VIEW);
        cr.set_source_rgb(bg_r, bg_g, bg_b);
        let _ = cr.paint();

        let sx = width as f32 / SPACE_WIDTH;
        let sy = height as f32 / SPACE_HEIGHT;
        let scale = if sx < sy { sx } else { sy };
        let ox = (width as f32 - SPACE_WIDTH * scale) * 0.5;
        let oy = (height as f32 - SPACE_HEIGHT * scale) * 0.5;

        let _ = cr.save();
        cr.translate(ox as f64, oy as f64);
        cr.scale(scale as f64, scale as f64);

        // Starfield
        cr.set_source_rgba(1.0, 1.0, 1.0, 0.6);
        for i in 0..40 {
            cr.arc(self.stars_x[i] as f64, self.stars_y[i] as f64, 1.2, 0.0, 2.0 * PI);
            let _ = cr.fill();
        }

        // Player Ship
        let (ship_r, ship_g, ship_b) = rgb_of(PAL_SUCCESS);
        cr.set_source_rgb(ship_r, ship_g, ship_b);
        cr.move_to(self.ship_x as f64, 430.0);
        cr.line_to((self.ship_x - 16.0) as f64, 448.0);
        cr.line_to((self.ship_x + 16.0) as f64, 448.0);
        cr.close_path();
        let _ = cr.fill();

        // Player Lasers
        let (laser_r, laser_g, laser_b) = rgb_of(PAL_LINK);
        cr.set_source_rgb(laser_r, laser_g, laser_b);
        for l in self.player_lasers.iter().filter(|l| l.active) {
            cr.rectangle((l.x - 1.5) as f64, l.y as f64, 3.0, 10.0);
            let _ = cr.fill();
        }

        // Aliens
        for r in 0..ALIEN_ROWS {
            let arole = if r == 0 {
                PAL_ICON_RED
            } else if r <= 2 {
                PAL_ICON_PURPLE
            } else {
                PAL_ICON_GREEN
            };
            let (ar_r, ar_g, ar_b) = rgb_of(arole);
            cr.set_source_rgb(ar_r, ar_g, ar_b);

            for a in self.aliens[r].iter().filter(|a| a.alive) {
                cr.arc(a.x as f64, a.y as f64, 10.0, 0.0, 2.0 * PI);
                let _ = cr.fill();
                // Eyes
                cr.set_source_rgb(0.0, 0.0, 0.0);
                cr.arc((a.x - 4.0) as f64, (a.y - 2.0) as f64, 2.0, 0.0, 2.0 * PI);
                cr.arc((a.x + 4.0) as f64, (a.y - 2.0) as f64, 2.0, 0.0, 2.0 * PI);
                let _ = cr.fill();
                cr.set_source_rgb(ar_r, ar_g, ar_b);
            }
        }

        // Alien Bombs
        let (bomb_r, bomb_g, bomb_b) = rgb_of(PAL_ICON_YELLOW);
        cr.set_source_rgb(bomb_r, bomb_g, bomb_b);
        for b in self.alien_bombs.iter().filter(|b| b.active) {
            cr.rectangle((b.x - 1.5) as f64, b.y as f64, 3.0, 8.0);
            let _ = cr.fill();
        }

        // UFO
        if self.ufo_active {
            let (ufo_r, ufo_g, ufo_b) = rgb_of(PAL_ICON_ORANGE);
            cr.set_source_rgb(ufo_r, ufo_g, ufo_b);
            cr.arc(self.ufo_x as f64, 35.0, 16.0, PI, 2.0 * PI);
            cr.rectangle((self.ufo_x - 22.0) as f64, 35.0, 44.0, 6.0);
            let _ = cr.fill();
        }

        // Bunkers
        let (bun_r, bun_g, bun_b) = rgb_of(PAL_SUCCESS);
        for bunker in self.bunkers.iter() {
            for r in 0..3 {
                for c in 0..4 {
                    let hp = bunker.health[r][c];
                    if hp > 0 {
                        cr.set_source_rgba(bun_r, bun_g, bun_b, (hp as f32 / 3.0) as f64);
                        cr.rectangle((bunker.x + c as f32 * 12.0) as f64, (380.0 + r as f32 * 10.0) as f64, 11.0, 9.0);
                        let _ = cr.fill();
                    }
                }
            }
        }

        let _ = cr.restore();
    }
}

fn is_left(keyval: gdk::Key) -> bool {
    [gdk::Key::Left, gdk::Key::a, gdk::Key::A, gdk::Key::h].contains(&keyval)
}

fn is_right(keyval: gdk::Key) -> bool {
    [gdk::Key::Right, gdk::Key::d, gdk::Key::D, gdk::Key::l].contains(&keyval)
}

impl SpaceTab {
    fn on_key_press(&self, keyval: gdk::Key, state: gdk::ModifierType) -> glib::Propagation {
        use glib::Propagation::{Proceed, Stop};
        let ctrl = state.contains(gdk::ModifierType::CONTROL_MASK);
        if ctrl && (keyval == gdk::Key::q || keyval == gdk::Key::Q) {
            return Proceed;
        }

        if ctrl && (keyval == gdk::Key::w || keyval == gdk::Key::W) {
            app_emit(self.app, AppEvent::CloseTab);
            return Stop;
        }

        let mut g = self.game.borrow_mut();
        if is_left(keyval) {
            g.key_left = true;
            Stop
        } else if is_right(keyval) {
            g.key_right = true;
            Stop
        } else if keyval == gdk::Key::space {
            if !g.paused && !g.game_over {
                let ship_x = g.ship_x;
                if let Some(l) = g.player_lasers.iter_mut().find(|l| !l.active) {
                    l.x = ship_x;
                    l.y = 425.0;
                    l.active = true;
                }
            }
            Stop
        } else if keyval == gdk::Key::p || keyval == gdk::Key::P {
            g.paused = !g.paused;
            Stop
        } else if keyval == gdk::Key::r || keyval == gdk::Key::R {
            g.init_game();
            Stop
        } else {
            Proceed
        }
    }

    fn on_key_release(&self, keyval: gdk::Key) {
        let mut g = self.game.borrow_mut();
        if is_left(keyval) {
            g.key_left = false;
        } else if is_right(keyval) {
            g.key_right = false;
        }
    }
}

fn header_button(label: &str, tab: &Weak<SpaceTab>, f: fn(&mut SpaceGame)) -> gtk::Button {
    let btn = gtk::Button::with_label(label);
    btn.set_focusable(false);
    let tab = tab.clone();
    btn.connect_clicked(move |_| {
        let Some(tab) = tab.upgrade() else { return };
        f(&mut tab.game.borrow_mut());
        tab.area.grab_focus();
    });
    btn
}

/// The Space Commander tab (a floating widget); `app` is the application's
/// data (or NULL), alive as long as the tab
pub fn game_space_create_tab(app: App) -> gtk::Widget {
    let mut game = SpaceGame { high_score: 3000, ..Default::default() };
    game.init_game();

    let bx = gtk::Box::new(gtk::Orientation::Vertical, 0);
    bx.set_vexpand(true);
    bx.set_hexpand(true);

    // Header
    let header = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    header.set_margin_start(12);
    header.set_margin_end(12);
    header.set_margin_top(8);
    header.set_margin_bottom(8);

    let title = gtk::Label::new(Some("<b>SPACE COMMANDER</b>"));
    title.set_use_markup(true);
    header.append(&title);

    let score_label = gtk::Label::new(Some("Score: 0   High: 3000   Lives: 3   Wave: 1"));
    header.append(&score_label);

    let status_label = gtk::Label::new(Some(""));
    status_label.set_hexpand(true);
    header.append(&status_label);

    // Drawing area
    let area = gtk::DrawingArea::new();
    area.set_vexpand(true);
    area.set_hexpand(true);
    area.set_focusable(true);

    let tab = Rc::new(SpaceTab {
        app,
        area: area.clone(),
        score_label,
        status_label,
        timer: RefCell::new(None),
        game: RefCell::new(game),
    });
    let weak = Rc::downgrade(&tab);

    header.append(&header_button("Pause (P)", &weak, |g| g.paused = !g.paused));
    header.append(&header_button("Restart (R)", &weak, SpaceGame::init_game));

    bx.append(&header);

    let w = weak.clone();
    area.set_draw_func(move |_, cr, width, height| {
        if let Some(tab) = w.upgrade() {
            tab.game.borrow().draw(cr, width, height);
        }
    });

    let key_ctrl = gtk::EventControllerKey::new();
    let w = weak.clone();
    key_ctrl.connect_key_pressed(move |_, keyval, _, state| match w.upgrade() {
        Some(tab) => tab.on_key_press(keyval, state),
        None => glib::Propagation::Proceed,
    });
    let w = weak.clone();
    key_ctrl.connect_key_released(move |_, keyval, _, _| {
        if let Some(tab) = w.upgrade() {
            tab.on_key_release(keyval);
        }
    });
    area.add_controller(key_ctrl);

    bx.append(&area);

    // Footer
    let footer = gtk::Label::new(Some(
        "← / →: Steer Ship  |  Space: Fire Lasers  |  P: Pause  |  R: Restart  |  Ctrl+W: Close Tab",
    ));
    footer.set_margin_bottom(6);
    bx.append(&footer);

    // Removed with the tab (its Drop): the callback never stops it
    let timer = glib::timeout_add_local(std::time::Duration::from_millis(33), move || {
        if let Some(tab) = weak.upgrade() {
            tab.tick();
        }
        glib::ControlFlow::Continue
    });
    // For the tests to fire it
    if let Some(source) = glib::MainContext::default().find_source_by_id(&timer) {
        set_rust_data(&bx, "game-timer", std::rc::Rc::new(source));
    }
    tab.timer.replace(Some(timer));
    set_rust_data(&bx, "space-data", tab);
    crate::widgets::focus_route::set_page_focus(&bx, &area);

    bx.upcast()
}
