//! Pac-Man arcade game for LookinFiles (games/game_pacman.rs): the maze,
//! its pellets and energizers, Pac-Man and four ghosts (chasing, frightened,
//! eaten) drawn in a drawing area; a 33 ms tick while the tab is shown.
//!
//! Positions in f32.

#![forbid(unsafe_code)]

use crate::core::app_events::app_emit;
use crate::core::app_events::AppEvent;
use crate::core::app_types::App;
use crate::gtk_glue::set_rust_data;
use crate::theme::palette::{
    palette_rgb, PAL_BG_VIEW, PAL_FG_BRIGHT, PAL_ICON_ORANGE, PAL_ICON_PINK, PAL_ICON_RED, PAL_ICON_YELLOW, PAL_LINK,
};
use gtk4 as gtk;
use gtk4::cairo;
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::RefCell;
use std::f64::consts::PI;
use std::rc::{Rc, Weak};

const PAC_COLS: usize = 19;
const PAC_ROWS: usize = 21;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum PacDir {
    #[default]
    None,
    Up,
    Down,
    Left,
    Right,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum GhostState {
    #[default]
    Chase,
    Frightened,
    Eaten,
}

#[derive(Clone, Copy, Default)]
struct PacGhost {
    x: f32,
    y: f32,
    dir: PacDir,
    state: GhostState,
    color_role: usize,
    home_x: f32,
    home_y: f32,
}

struct PacGame {
    app: App,
    drawing_area: gtk::DrawingArea,
    score_label: gtk::Label,
    status_label: gtk::Label,
    timer: Option<glib::SourceId>,
    paused: bool,
    game_over: bool,
    score: i32,
    high_score: i32,
    lives: i32,
    dots_remaining: i32,

    // Pacman state
    pac_x: f32,
    pac_y: f32,
    pac_dir: PacDir,
    pac_next_dir: PacDir,
    mouth_angle: f32,
    mouth_opening: bool,

    // Ghosts
    ghosts: [PacGhost; 4],
    frightened_timer: i32,
    ghost_combo: i32,

    // Map: '#' wall, '.' pellet, '*' energizer, ' ' empty, '=' door
    map: [[u8; PAC_COLS]; PAC_ROWS],
}

static DEFAULT_PAC_MAP: [&[u8; PAC_COLS]; PAC_ROWS] = [
    b"###################",
    b"#*.......#.......*#",
    b"#.##.###.#.###.##.#",
    b"#.................#",
    b"#.##.#.#####.#.##.#",
    b"#....#...#...#....#",
    b"####.### # ###.####",
    b"   #.#       #.#   ",
    b"####.# ##=## #.####",
    b"    .  #   #  .    ",
    b"####.# ##### #.####",
    b"   #.#       #.#   ",
    b"####.# ##### #.####",
    b"#........#........#",
    b"#.##.###.#.###.##.#",
    b"#*..#.... .....#.*#",
    b"###.#.#.#####.#.###",
    b"#.....#...#...#...#",
    b"#.#######.#.#######",
    b"#.................#",
    b"###################",
];

/// floorf(v + 0.5f) as an int: the grid cell of a position
fn cell(v: f32) -> i32 {
    (v + 0.5).floor() as i32
}

impl PacGame {
    fn init_level(&mut self) {
        self.dots_remaining = 0;
        for r in 0..PAC_ROWS {
            for c in 0..PAC_COLS {
                self.map[r][c] = DEFAULT_PAC_MAP[r][c];
                if self.map[r][c] == b'.' || self.map[r][c] == b'*' {
                    self.dots_remaining += 1;
                }
            }
        }

        self.pac_x = 9.0;
        self.pac_y = 15.0;
        self.pac_dir = PacDir::None;
        self.pac_next_dir = PacDir::None;
        self.mouth_angle = 0.2;
        self.mouth_opening = true;

        // Blinky (Red), Pinky (Pink), Inky (Cyan), Clyde (Orange)
        let roles = [PAL_ICON_RED, PAL_ICON_PINK, PAL_LINK, PAL_ICON_ORANGE];
        let spawn_x = [9.0f32, 8.0, 9.0, 10.0];
        let spawn_y = [7.0f32, 9.0, 9.0, 9.0];

        for (i, gh) in self.ghosts.iter_mut().enumerate() {
            gh.x = spawn_x[i];
            gh.y = spawn_y[i];
            gh.home_x = spawn_x[i];
            gh.home_y = spawn_y[i];
            gh.dir = if i == 0 { PacDir::Left } else { PacDir::Up };
            gh.state = GhostState::Chase;
            gh.color_role = roles[i];
        }
        self.frightened_timer = 0;
        self.ghost_combo = 0;
    }

    fn is_wall(&self, x: i32, y: i32) -> bool {
        if x < 0 || x >= PAC_COLS as i32 || y < 0 || y >= PAC_ROWS as i32 {
            return false;
        }
        let c = self.map[y as usize][x as usize];
        c == b'#' || c == b'='
    }

    fn can_move(&self, x: f32, y: f32, dir: PacDir) -> bool {
        let mut nx = x;
        let mut ny = y;
        let step = 0.5f32;
        match dir {
            PacDir::Up => ny -= step,
            PacDir::Down => ny += step,
            PacDir::Left => nx -= step,
            PacDir::Right => nx += step,
            PacDir::None => return false,
        }
        let gx = cell(nx);
        let gy = cell(ny);
        if gx < 0 || gx >= PAC_COLS as i32 {
            return true; // tunnel
        }
        if gy < 0 || gy >= PAC_ROWS as i32 {
            return false;
        }
        !self.is_wall(gx, gy)
    }

    fn update_ghost_dir(&self, gh: &mut PacGhost) {
        let gx = cell(gh.x);
        let gy = cell(gh.y);
        if (gh.x - gx as f32).abs() > 0.1 || (gh.y - gy as f32).abs() > 0.1 {
            return;
        }

        let dirs = [PacDir::Up, PacDir::Left, PacDir::Down, PacDir::Right];
        let opp = match gh.dir {
            PacDir::Up => PacDir::Down,
            PacDir::Down => PacDir::Up,
            PacDir::Left => PacDir::Right,
            PacDir::Right => PacDir::Left,
            PacDir::None => PacDir::None,
        };

        let mut best_dir = gh.dir;
        let mut best_dist: f32 = if gh.state == GhostState::Frightened { -1.0 } else { 1e9 };

        let (mut tx, mut ty) = (self.pac_x, self.pac_y);
        if gh.state == GhostState::Eaten {
            tx = gh.home_x;
            ty = gh.home_y;
        }

        for d in dirs {
            if d == opp {
                continue;
            }
            let (mut nx, mut ny) = (gx, gy);
            match d {
                PacDir::Up => ny -= 1,
                PacDir::Down => ny += 1,
                PacDir::Left => nx -= 1,
                PacDir::Right => nx += 1,
                PacDir::None => {}
            }

            if nx < 0 || nx >= PAC_COLS as i32 || ny < 0 || ny >= PAC_ROWS as i32 || self.is_wall(nx, ny) {
                continue;
            }

            let dist = (nx as f32 - tx) * (nx as f32 - tx) + (ny as f32 - ty) * (ny as f32 - ty);
            if gh.state == GhostState::Frightened {
                if dist > best_dist || best_dist < 0.0 {
                    best_dist = dist;
                    best_dir = d;
                }
            } else if dist < best_dist {
                best_dist = dist;
                best_dir = d;
            }
        }
        gh.dir = best_dir;
    }

    /// One step of the game (the tick's, without the labels)
    fn step(&mut self) {
        // Mouth animation
        if self.mouth_opening {
            self.mouth_angle += 0.05;
            if self.mouth_angle >= 0.40 {
                self.mouth_opening = false;
            }
        } else {
            self.mouth_angle -= 0.05;
            if self.mouth_angle <= 0.05 {
                self.mouth_opening = true;
            }
        }

        // Try turning
        if self.pac_next_dir != PacDir::None && self.can_move(self.pac_x, self.pac_y, self.pac_next_dir) {
            self.pac_dir = self.pac_next_dir;
            self.pac_next_dir = PacDir::None;
        }

        // Move Pacman
        let speed = 0.16f32;
        if self.can_move(self.pac_x, self.pac_y, self.pac_dir) {
            match self.pac_dir {
                PacDir::Up => self.pac_y -= speed,
                PacDir::Down => self.pac_y += speed,
                PacDir::Left => self.pac_x -= speed,
                PacDir::Right => self.pac_x += speed,
                PacDir::None => {}
            }
        }

        // Tunnel wrap
        let right_end = PAC_COLS as f32 - 0.5;
        if self.pac_x < -0.5 {
            self.pac_x = right_end;
        } else if self.pac_x > right_end {
            self.pac_x = -0.5;
        }

        // Eat dots
        let gx = cell(self.pac_x);
        let gy = cell(self.pac_y);
        if gx >= 0 && gx < PAC_COLS as i32 && gy >= 0 && gy < PAC_ROWS as i32 {
            let at = &mut self.map[gy as usize][gx as usize];
            if *at == b'.' {
                *at = b' ';
                self.score += 10;
                self.dots_remaining -= 1;
            } else if *at == b'*' {
                *at = b' ';
                self.score += 50;
                self.dots_remaining -= 1;
                self.frightened_timer = 200; // ~6 seconds at 30 FPS
                self.ghost_combo = 0;
                for gh in self.ghosts.iter_mut() {
                    if gh.state != GhostState::Eaten {
                        gh.state = GhostState::Frightened;
                    }
                }
            }
        }

        if self.frightened_timer > 0 {
            self.frightened_timer -= 1;
            if self.frightened_timer == 0 {
                for gh in self.ghosts.iter_mut() {
                    if gh.state == GhostState::Frightened {
                        gh.state = GhostState::Chase;
                    }
                }
            }
        }

        // Move Ghosts
        for i in 0..4 {
            let mut gh = self.ghosts[i];
            let gspeed: f32 = match gh.state {
                GhostState::Frightened => 0.08,
                GhostState::Eaten => 0.24,
                GhostState::Chase => 0.13,
            };
            self.update_ghost_dir(&mut gh);
            match gh.dir {
                PacDir::Up => gh.y -= gspeed,
                PacDir::Down => gh.y += gspeed,
                PacDir::Left => gh.x -= gspeed,
                PacDir::Right => gh.x += gspeed,
                PacDir::None => {}
            }

            if gh.x < -0.5 {
                gh.x = right_end;
            } else if gh.x > right_end {
                gh.x = -0.5;
            }

            if gh.state == GhostState::Eaten && (gh.x - gh.home_x).abs() < 0.5 && (gh.y - gh.home_y).abs() < 0.5 {
                gh.state = GhostState::Chase;
            }

            // Collision with Pacman
            if (gh.x - self.pac_x).abs() < 0.6 && (gh.y - self.pac_y).abs() < 0.6 {
                if gh.state == GhostState::Frightened {
                    gh.state = GhostState::Eaten;
                    self.ghost_combo += 1;
                    self.score += 100 * (1 << self.ghost_combo);
                } else if gh.state == GhostState::Chase {
                    self.lives -= 1;
                    if self.lives <= 0 {
                        self.game_over = true;
                    } else {
                        self.pac_x = 9.0;
                        self.pac_y = 15.0;
                        self.pac_dir = PacDir::None;
                        self.pac_next_dir = PacDir::None;
                    }
                }
            }
            self.ghosts[i] = gh;
        }

        if self.dots_remaining <= 0 {
            self.score += 1000;
            self.init_level();
        }

        if self.score > self.high_score {
            self.high_score = self.score;
        }
    }

    fn restart(&mut self) {
        self.score = 0;
        self.lives = 3;
        self.game_over = false;
        self.paused = false;
        self.init_level();
    }
}

impl Drop for PacGame {
    fn drop(&mut self) {
        if let Some(timer) = self.timer.take() {
            timer.remove();
        }
    }
}

fn pac_tick(game: &RefCell<PacGame>) {
    let mut g = game.borrow_mut();
    if g.paused || g.game_over {
        return;
    }
    // Wait while the tab is not shown (another tab or workspace)
    if !g.drawing_area.is_mapped() {
        return;
    }

    g.step();

    // Update labels
    g.score_label.set_text(&format!("Score: {}   High: {}   Lives: {}", g.score, g.high_score, g.lives));

    if g.game_over {
        g.status_label.set_text("GAME OVER - Press R to Restart");
    } else if g.paused {
        g.status_label.set_text("PAUSED");
    } else {
        g.status_label.set_text("");
    }

    g.drawing_area.queue_draw();
}

fn rgb_of(role: usize) -> (f64, f64, f64) {
    let (r, g, b) = palette_rgb(role as i32);
    (r, g, b)
}

fn circle(cr: &cairo::Context, x: f32, y: f32, radius: f32) {
    cr.arc(x as f64, y as f64, radius as f64, 0.0, 2.0 * PI);
}

impl PacGame {
    fn draw(&self, cr: &cairo::Context, width: i32, height: i32) {
        let (bg_r, bg_g, bg_b) = rgb_of(PAL_BG_VIEW);
        cr.set_source_rgb(bg_r, bg_g, bg_b);
        let _ = cr.paint();

        let tile_w = width as f32 / PAC_COLS as f32;
        let tile_h = height as f32 / PAC_ROWS as f32;
        let tile = if tile_w < tile_h { tile_w } else { tile_h };
        let ox = (width as f32 - tile * PAC_COLS as f32) * 0.5;
        let oy = (height as f32 - tile * PAC_ROWS as f32) * 0.5;

        let (wall_r, wall_g, wall_b) = rgb_of(PAL_LINK);
        let (dot_r, dot_g, dot_b) = rgb_of(PAL_ICON_YELLOW);

        // Draw Maze
        for r in 0..PAC_ROWS {
            for c in 0..PAC_COLS {
                let x = ox + c as f32 * tile;
                let y = oy + r as f32 * tile;
                match self.map[r][c] {
                    b'#' => {
                        cr.set_source_rgb(wall_r * 0.8, wall_g * 0.8, wall_b * 0.8);
                        cr.rectangle((x + 1.0) as f64, (y + 1.0) as f64, (tile - 2.0) as f64, (tile - 2.0) as f64);
                        let _ = cr.fill();
                    }
                    b'=' => {
                        cr.set_source_rgb(dot_r, dot_g, dot_b);
                        cr.rectangle(x as f64, (y + tile * 0.4) as f64, tile as f64, (tile * 0.2) as f64);
                        let _ = cr.fill();
                    }
                    b'.' => {
                        cr.set_source_rgb(dot_r, dot_g, dot_b);
                        circle(cr, x + tile * 0.5, y + tile * 0.5, tile * 0.12);
                        let _ = cr.fill();
                    }
                    b'*' => {
                        cr.set_source_rgb(dot_r, dot_g, dot_b);
                        circle(cr, x + tile * 0.5, y + tile * 0.5, tile * 0.32);
                        let _ = cr.fill();
                    }
                    _ => {}
                }
            }
        }

        // Draw Pac-Man
        let px = ox + self.pac_x * tile + tile * 0.5;
        let py = oy + self.pac_y * tile + tile * 0.5;
        let pr = tile * 0.45;

        let angle_offset: f64 = match self.pac_dir {
            PacDir::Right => 0.0,
            PacDir::Down => PI * 0.5,
            PacDir::Left => PI,
            PacDir::Up => PI * 1.5,
            PacDir::None => 0.0,
        };

        cr.set_source_rgb(dot_r, dot_g, dot_b);
        cr.move_to(px as f64, py as f64);
        cr.arc(
            px as f64,
            py as f64,
            pr as f64,
            angle_offset + self.mouth_angle as f64,
            angle_offset + 2.0 * PI - self.mouth_angle as f64,
        );
        cr.close_path();
        let _ = cr.fill();

        // Draw Ghosts
        for gh in self.ghosts.iter() {
            let gx = ox + gh.x * tile + tile * 0.5;
            let gy = oy + gh.y * tile + tile * 0.5;
            let gr = tile * 0.45;

            if gh.state == GhostState::Eaten {
                // Only eyes
                cr.set_source_rgb(1.0, 1.0, 1.0);
                circle(cr, gx - gr * 0.35, gy - gr * 0.2, gr * 0.3);
                circle(cr, gx + gr * 0.35, gy - gr * 0.2, gr * 0.3);
                let _ = cr.fill();
                cr.set_source_rgb(0.0, 0.2, 0.8);
                circle(cr, gx - gr * 0.35, gy - gr * 0.2, gr * 0.15);
                circle(cr, gx + gr * 0.35, gy - gr * 0.2, gr * 0.15);
                let _ = cr.fill();
                continue;
            }

            let (gr_r, gr_g, gr_b) = if gh.state == GhostState::Frightened {
                if self.frightened_timer < 50 && (self.frightened_timer / 8) % 2 == 0 {
                    rgb_of(PAL_FG_BRIGHT)
                } else {
                    rgb_of(PAL_LINK)
                }
            } else {
                rgb_of(gh.color_role)
            };

            cr.set_source_rgb(gr_r, gr_g, gr_b);
            cr.arc(gx as f64, (gy - gr * 0.1) as f64, gr as f64, PI, 2.0 * PI);
            cr.line_to((gx + gr) as f64, (gy + gr) as f64);
            // Wavy bottom tentacles
            cr.line_to((gx + gr * 0.5) as f64, (gy + gr * 0.7) as f64);
            cr.line_to(gx as f64, (gy + gr) as f64);
            cr.line_to((gx - gr * 0.5) as f64, (gy + gr * 0.7) as f64);
            cr.line_to((gx - gr) as f64, (gy + gr) as f64);
            cr.close_path();
            let _ = cr.fill();

            // Eyes
            cr.set_source_rgb(1.0, 1.0, 1.0);
            circle(cr, gx - gr * 0.35, gy - gr * 0.2, gr * 0.28);
            circle(cr, gx + gr * 0.35, gy - gr * 0.2, gr * 0.28);
            let _ = cr.fill();

            cr.set_source_rgb(0.1, 0.1, 0.8);
            let ex: f32 = match gh.dir {
                PacDir::Left => -0.1,
                PacDir::Right => 0.1,
                _ => 0.0,
            };
            let ey: f32 = match gh.dir {
                PacDir::Up => -0.1,
                PacDir::Down => 0.1,
                _ => 0.0,
            };
            circle(cr, gx - gr * 0.35 + ex * gr, gy - gr * 0.2 + ey * gr, gr * 0.14);
            circle(cr, gx + gr * 0.35 + ex * gr, gy - gr * 0.2 + ey * gr, gr * 0.14);
            let _ = cr.fill();
        }
    }
}

fn on_pac_key_press(game: &RefCell<PacGame>, keyval: gdk::Key, state: gdk::ModifierType) -> glib::Propagation {
    use glib::Propagation::{Proceed, Stop};
    let mut g = game.borrow_mut();
    let ctrl = state.contains(gdk::ModifierType::CONTROL_MASK);

    if ctrl && (keyval == gdk::Key::q || keyval == gdk::Key::Q) {
        return Proceed; // Ctrl+Q quit
    }

    if ctrl && (keyval == gdk::Key::w || keyval == gdk::Key::W) {
        let app = g.app;
        drop(g);
        app_emit(app, AppEvent::CloseTab);
        return Stop;
    }

    let is = |keys: &[gdk::Key]| keys.contains(&keyval);
    use gdk::Key as K;
    if is(&[K::Up, K::w, K::W, K::k]) {
        g.pac_next_dir = PacDir::Up;
    } else if is(&[K::Down, K::s, K::S, K::j]) {
        g.pac_next_dir = PacDir::Down;
    } else if is(&[K::Left, K::a, K::A, K::h]) {
        g.pac_next_dir = PacDir::Left;
    } else if is(&[K::Right, K::d, K::D, K::l]) {
        g.pac_next_dir = PacDir::Right;
    } else if is(&[K::p, K::P, K::space]) {
        g.paused = !g.paused;
    } else if is(&[K::r, K::R]) {
        g.restart();
    } else {
        return Proceed;
    }
    Stop
}

fn header_button(label: &str, game: &Weak<RefCell<PacGame>>, f: fn(&mut PacGame)) -> gtk::Button {
    let btn = gtk::Button::with_label(label);
    btn.set_focusable(false);
    let game = game.clone();
    btn.connect_clicked(move |_| {
        let Some(game) = game.upgrade() else { return };
        let area = {
            let mut g = game.borrow_mut();
            f(&mut g);
            g.drawing_area.clone()
        };
        area.grab_focus();
    });
    btn
}

/// The Pac-Man tab (a floating widget); `app` is the application's data
/// (or NULL), alive as long as the tab
pub fn game_pacman_create_tab(app: App) -> gtk::Widget {
    let bx = gtk::Box::new(gtk::Orientation::Vertical, 0);
    bx.set_vexpand(true);
    bx.set_hexpand(true);

    // Header controls bar
    let header = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    header.set_margin_start(12);
    header.set_margin_end(12);
    header.set_margin_top(8);
    header.set_margin_bottom(8);

    let title = gtk::Label::new(Some("<b>PAC-MAN</b>"));
    title.set_use_markup(true);
    header.append(&title);

    let score_label = gtk::Label::new(Some("Score: 0   High: 1000   Lives: 3"));
    header.append(&score_label);

    let status_label = gtk::Label::new(Some(""));
    status_label.set_hexpand(true);
    header.append(&status_label);

    // Drawing area
    let area = gtk::DrawingArea::new();
    area.set_vexpand(true);
    area.set_hexpand(true);
    area.set_focusable(true);

    let game = Rc::new(RefCell::new(PacGame {
        app,
        drawing_area: area.clone(),
        score_label,
        status_label,
        timer: None,
        paused: false,
        game_over: false,
        score: 0,
        high_score: 1000,
        lives: 3,
        dots_remaining: 0,
        pac_x: 0.0,
        pac_y: 0.0,
        pac_dir: PacDir::None,
        pac_next_dir: PacDir::None,
        mouth_angle: 0.0,
        mouth_opening: false,
        ghosts: [PacGhost::default(); 4],
        frightened_timer: 0,
        ghost_combo: 0,
        map: [[0; PAC_COLS]; PAC_ROWS],
    }));
    game.borrow_mut().init_level();
    let weak = Rc::downgrade(&game);

    header.append(&header_button("Pause (P)", &weak, |g| g.paused = !g.paused));
    header.append(&header_button("Restart (R)", &weak, PacGame::restart));

    bx.append(&header);

    let w = weak.clone();
    area.set_draw_func(move |_, cr, width, height| {
        if let Some(game) = w.upgrade() {
            game.borrow().draw(cr, width, height);
        }
    });

    let key_ctrl = gtk::EventControllerKey::new();
    let w = weak.clone();
    key_ctrl.connect_key_pressed(move |_, keyval, _, state| match w.upgrade() {
        Some(game) => on_pac_key_press(&game, keyval, state),
        None => glib::Propagation::Proceed,
    });
    area.add_controller(key_ctrl);

    bx.append(&area);

    // Bottom instructions
    let footer =
        gtk::Label::new(Some("Controls: Arrow Keys / WASD to Move  |  P: Pause  |  R: Restart  |  Ctrl+W: Close Tab"));
    footer.set_margin_bottom(6);
    bx.append(&footer);

    // Removed with the game (its Drop): the callback never stops it
    let timer = glib::timeout_add_local(std::time::Duration::from_millis(33), move || {
        if let Some(game) = weak.upgrade() {
            pac_tick(&game);
        }
        glib::ControlFlow::Continue
    });
    // For the tests to fire it
    if let Some(source) = glib::MainContext::default().find_source_by_id(&timer) {
        set_rust_data(&bx, "game-timer", std::rc::Rc::new(source));
    }
    game.borrow_mut().timer = Some(timer);
    set_rust_data(&bx, "pac-data", game);
    crate::widgets::focus_route::set_page_focus(&bx, &area);

    bx.upcast()
}
