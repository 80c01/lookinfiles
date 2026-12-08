//! Pac-Man arcade game for LookinFiles (src/games/game_pacman.h): the maze,
//! its pellets and energizers, Pac-Man and four ghosts (chasing, frightened,
//! eaten) drawn in a drawing area; a 33 ms tick while the tab is shown.
//!
//! Written on the C API of GTK, as the C was; positions in f32 as the C's
//! gfloat.

use crate::core::app_events::{app_emit, APP_EVENT_CLOSE_TAB};
use crate::core::app_types::AppData;
use crate::theme::palette::{palette_rgb, PAL_BG_VIEW, PAL_FG_BRIGHT, PAL_ICON_ORANGE, PAL_ICON_PINK, PAL_ICON_RED,
                            PAL_ICON_YELLOW, PAL_LINK};
use gtk4::cairo::ffi as cairo;
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use std::f64::consts::PI;
use std::ffi::{c_int, c_uint, c_void, CStr, CString};

type Widget = gtk::GtkWidget;
type Gboolean = glib::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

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
    app: *mut AppData,
    drawing_area: *mut Widget,
    score_label: *mut Widget,
    status_label: *mut Widget,
    timer_id: c_uint,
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

unsafe fn set_label(label: *mut Widget, text: &str) {
    let text = CString::new(text).unwrap_or_default();
    gtk::gtk_label_set_text(label.cast(), text.as_ptr());
}

unsafe extern "C" fn pac_tick(user_data: *mut c_void) -> Gboolean {
    if user_data.is_null() {
        return glib::G_SOURCE_CONTINUE;
    }
    let g = &mut *(user_data as *mut PacGame);
    if g.paused || g.game_over {
        return glib::G_SOURCE_CONTINUE;
    }
    // Wait while the tab is not shown (another tab or workspace)
    if gtk::gtk_widget_get_mapped(g.drawing_area) == FALSE {
        return glib::G_SOURCE_CONTINUE;
    }

    g.step();

    // Update labels
    set_label(g.score_label, &format!("Score: {}   High: {}   Lives: {}", g.score, g.high_score, g.lives));

    if g.game_over {
        set_label(g.status_label, "GAME OVER - Press R to Restart");
    } else if g.paused {
        set_label(g.status_label, "PAUSED");
    } else {
        set_label(g.status_label, "");
    }

    gtk::gtk_widget_queue_draw(g.drawing_area);
    glib::G_SOURCE_CONTINUE
}

unsafe fn rgb_of(role: usize) -> (f64, f64, f64) {
    let (mut r, mut g, mut b) = (0.0, 0.0, 0.0);
    palette_rgb(role as c_int, &mut r, &mut g, &mut b);
    (r, g, b)
}

unsafe fn circle(cr: *mut cairo::cairo_t, x: f32, y: f32, radius: f32) {
    cairo::cairo_arc(cr, x as f64, y as f64, radius as f64, 0.0, 2.0 * PI);
}

unsafe extern "C" fn pac_draw_func(_area: *mut gtk::GtkDrawingArea, cr: *mut cairo::cairo_t, width: c_int, height: c_int,
                                   user_data: *mut c_void) {
    if user_data.is_null() {
        return;
    }
    let g = &*(user_data as *const PacGame);

    let (bg_r, bg_g, bg_b) = rgb_of(PAL_BG_VIEW);
    cairo::cairo_set_source_rgb(cr, bg_r, bg_g, bg_b);
    cairo::cairo_paint(cr);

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
            match g.map[r][c] {
                b'#' => {
                    cairo::cairo_set_source_rgb(cr, wall_r * 0.8, wall_g * 0.8, wall_b * 0.8);
                    cairo::cairo_rectangle(cr, (x + 1.0) as f64, (y + 1.0) as f64, (tile - 2.0) as f64,
                                           (tile - 2.0) as f64);
                    cairo::cairo_fill(cr);
                }
                b'=' => {
                    cairo::cairo_set_source_rgb(cr, dot_r, dot_g, dot_b);
                    cairo::cairo_rectangle(cr, x as f64, (y + tile * 0.4) as f64, tile as f64, (tile * 0.2) as f64);
                    cairo::cairo_fill(cr);
                }
                b'.' => {
                    cairo::cairo_set_source_rgb(cr, dot_r, dot_g, dot_b);
                    circle(cr, x + tile * 0.5, y + tile * 0.5, tile * 0.12);
                    cairo::cairo_fill(cr);
                }
                b'*' => {
                    cairo::cairo_set_source_rgb(cr, dot_r, dot_g, dot_b);
                    circle(cr, x + tile * 0.5, y + tile * 0.5, tile * 0.32);
                    cairo::cairo_fill(cr);
                }
                _ => {}
            }
        }
    }

    // Draw Pac-Man
    let px = ox + g.pac_x * tile + tile * 0.5;
    let py = oy + g.pac_y * tile + tile * 0.5;
    let pr = tile * 0.45;

    let angle_offset: f64 = match g.pac_dir {
        PacDir::Right => 0.0,
        PacDir::Down => PI * 0.5,
        PacDir::Left => PI,
        PacDir::Up => PI * 1.5,
        PacDir::None => 0.0,
    };

    cairo::cairo_set_source_rgb(cr, dot_r, dot_g, dot_b);
    cairo::cairo_move_to(cr, px as f64, py as f64);
    cairo::cairo_arc(cr, px as f64, py as f64, pr as f64, angle_offset + g.mouth_angle as f64,
                     angle_offset + 2.0 * PI - g.mouth_angle as f64);
    cairo::cairo_close_path(cr);
    cairo::cairo_fill(cr);

    // Draw Ghosts
    for gh in g.ghosts.iter() {
        let gx = ox + gh.x * tile + tile * 0.5;
        let gy = oy + gh.y * tile + tile * 0.5;
        let gr = tile * 0.45;

        if gh.state == GhostState::Eaten {
            // Only eyes
            cairo::cairo_set_source_rgb(cr, 1.0, 1.0, 1.0);
            circle(cr, gx - gr * 0.35, gy - gr * 0.2, gr * 0.3);
            circle(cr, gx + gr * 0.35, gy - gr * 0.2, gr * 0.3);
            cairo::cairo_fill(cr);
            cairo::cairo_set_source_rgb(cr, 0.0, 0.2, 0.8);
            circle(cr, gx - gr * 0.35, gy - gr * 0.2, gr * 0.15);
            circle(cr, gx + gr * 0.35, gy - gr * 0.2, gr * 0.15);
            cairo::cairo_fill(cr);
            continue;
        }

        let (gr_r, gr_g, gr_b) = if gh.state == GhostState::Frightened {
            if g.frightened_timer < 50 && (g.frightened_timer / 8) % 2 == 0 {
                rgb_of(PAL_FG_BRIGHT)
            } else {
                rgb_of(PAL_LINK)
            }
        } else {
            rgb_of(gh.color_role)
        };

        cairo::cairo_set_source_rgb(cr, gr_r, gr_g, gr_b);
        cairo::cairo_arc(cr, gx as f64, (gy - gr * 0.1) as f64, gr as f64, PI, 2.0 * PI);
        cairo::cairo_line_to(cr, (gx + gr) as f64, (gy + gr) as f64);
        // Wavy bottom tentacles
        cairo::cairo_line_to(cr, (gx + gr * 0.5) as f64, (gy + gr * 0.7) as f64);
        cairo::cairo_line_to(cr, gx as f64, (gy + gr) as f64);
        cairo::cairo_line_to(cr, (gx - gr * 0.5) as f64, (gy + gr * 0.7) as f64);
        cairo::cairo_line_to(cr, (gx - gr) as f64, (gy + gr) as f64);
        cairo::cairo_close_path(cr);
        cairo::cairo_fill(cr);

        // Eyes
        cairo::cairo_set_source_rgb(cr, 1.0, 1.0, 1.0);
        circle(cr, gx - gr * 0.35, gy - gr * 0.2, gr * 0.28);
        circle(cr, gx + gr * 0.35, gy - gr * 0.2, gr * 0.28);
        cairo::cairo_fill(cr);

        cairo::cairo_set_source_rgb(cr, 0.1, 0.1, 0.8);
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
        cairo::cairo_fill(cr);
    }
}

const fn key(k: c_int) -> c_uint {
    k as c_uint
}

unsafe extern "C" fn on_pac_key_press(_controller: *mut gtk::GtkEventControllerKey, keyval: c_uint, _keycode: c_uint,
                                      state: gdk::GdkModifierType, data: *mut c_void) -> Gboolean {
    if data.is_null() {
        return FALSE;
    }
    let g = &mut *(data as *mut PacGame);

    if state & gdk::GDK_CONTROL_MASK != 0 && (keyval == key(gdk::GDK_KEY_q) || keyval == key(gdk::GDK_KEY_Q)) {
        return FALSE; // Ctrl+Q quit
    }

    if state & gdk::GDK_CONTROL_MASK != 0 && (keyval == key(gdk::GDK_KEY_w) || keyval == key(gdk::GDK_KEY_W)) {
        app_emit(g.app, APP_EVENT_CLOSE_TAB);
        return TRUE;
    }

    let is = |keys: &[c_int]| keys.iter().any(|&k| keyval == key(k));
    if is(&[gdk::GDK_KEY_Up, gdk::GDK_KEY_w, gdk::GDK_KEY_W, gdk::GDK_KEY_k]) {
        g.pac_next_dir = PacDir::Up;
    } else if is(&[gdk::GDK_KEY_Down, gdk::GDK_KEY_s, gdk::GDK_KEY_S, gdk::GDK_KEY_j]) {
        g.pac_next_dir = PacDir::Down;
    } else if is(&[gdk::GDK_KEY_Left, gdk::GDK_KEY_a, gdk::GDK_KEY_A, gdk::GDK_KEY_h]) {
        g.pac_next_dir = PacDir::Left;
    } else if is(&[gdk::GDK_KEY_Right, gdk::GDK_KEY_d, gdk::GDK_KEY_D, gdk::GDK_KEY_l]) {
        g.pac_next_dir = PacDir::Right;
    } else if is(&[gdk::GDK_KEY_p, gdk::GDK_KEY_P, gdk::GDK_KEY_space]) {
        g.paused = !g.paused;
    } else if is(&[gdk::GDK_KEY_r, gdk::GDK_KEY_R]) {
        g.restart();
    } else {
        return FALSE;
    }
    TRUE
}

unsafe extern "C" fn on_pac_destroy(data: *mut c_void) {
    if data.is_null() {
        return;
    }
    let g = Box::from_raw(data as *mut PacGame);
    if g.timer_id > 0 {
        glib::g_source_remove(g.timer_id);
    }
}

unsafe extern "C" fn on_pac_restart_clicked(_btn: *mut gtk::GtkButton, data: *mut c_void) {
    if data.is_null() {
        return;
    }
    let g = &mut *(data as *mut PacGame);
    g.restart();
    gtk::gtk_widget_grab_focus(g.drawing_area);
}

unsafe extern "C" fn on_pac_pause_clicked(_btn: *mut gtk::GtkButton, data: *mut c_void) {
    if data.is_null() {
        return;
    }
    let g = &mut *(data as *mut PacGame);
    g.paused = !g.paused;
    gtk::gtk_widget_grab_focus(g.drawing_area);
}

type ClickedHandler = unsafe extern "C" fn(*mut gtk::GtkButton, *mut c_void);
type KeyHandler =
    unsafe extern "C" fn(*mut gtk::GtkEventControllerKey, c_uint, c_uint, gdk::GdkModifierType, *mut c_void) -> Gboolean;

unsafe fn connect(object: *mut c_void, signal: &CStr, handler: unsafe extern "C" fn(), data: *mut c_void) {
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None, 0);
}

unsafe fn header_button(label: &CStr, handler: ClickedHandler, g: *mut PacGame) -> *mut Widget {
    let btn = gtk::gtk_button_new_with_label(label.as_ptr());
    gtk::gtk_widget_set_focusable(btn, FALSE);
    connect(btn.cast(), c"clicked", std::mem::transmute::<ClickedHandler, unsafe extern "C" fn()>(handler), g.cast());
    btn
}

/// The Pac-Man tab
///
/// # Safety
/// `app` is the application's data (or NULL), alive as long as the tab.
#[no_mangle]
pub unsafe extern "C" fn game_pacman_create_tab(app: *mut AppData) -> *mut Widget {
    let g = Box::into_raw(Box::new(PacGame { app, drawing_area: std::ptr::null_mut(), score_label: std::ptr::null_mut(),
                                             status_label: std::ptr::null_mut(), timer_id: 0, paused: false,
                                             game_over: false, score: 0, high_score: 1000, lives: 3,
                                             dots_remaining: 0, pac_x: 0.0, pac_y: 0.0, pac_dir: PacDir::None,
                                             pac_next_dir: PacDir::None, mouth_angle: 0.0, mouth_opening: false,
                                             ghosts: [PacGhost::default(); 4], frightened_timer: 0, ghost_combo: 0,
                                             map: [[0; PAC_COLS]; PAC_ROWS] }));
    (*g).init_level();

    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    gtk::gtk_widget_set_vexpand(bx, TRUE);
    gtk::gtk_widget_set_hexpand(bx, TRUE);

    // Header controls bar
    let header = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 12);
    gtk::gtk_widget_set_margin_start(header, 12);
    gtk::gtk_widget_set_margin_end(header, 12);
    gtk::gtk_widget_set_margin_top(header, 8);
    gtk::gtk_widget_set_margin_bottom(header, 8);

    let title = gtk::gtk_label_new(c"<b>PAC-MAN</b>".as_ptr());
    gtk::gtk_label_set_use_markup(title.cast(), TRUE);
    gtk::gtk_box_append(header.cast(), title);

    (*g).score_label = gtk::gtk_label_new(c"Score: 0   High: 1000   Lives: 3".as_ptr());
    gtk::gtk_box_append(header.cast(), (*g).score_label);

    (*g).status_label = gtk::gtk_label_new(c"".as_ptr());
    gtk::gtk_widget_set_hexpand((*g).status_label, TRUE);
    gtk::gtk_box_append(header.cast(), (*g).status_label);

    gtk::gtk_box_append(header.cast(), header_button(c"Pause (P)", on_pac_pause_clicked, g));
    gtk::gtk_box_append(header.cast(), header_button(c"Restart (R)", on_pac_restart_clicked, g));

    gtk::gtk_box_append(bx.cast(), header);

    // Drawing area
    let area = gtk::gtk_drawing_area_new();
    (*g).drawing_area = area;
    gtk::gtk_widget_set_vexpand(area, TRUE);
    gtk::gtk_widget_set_hexpand(area, TRUE);
    gtk::gtk_widget_set_focusable(area, TRUE);
    gtk::gtk_drawing_area_set_draw_func(area.cast(), Some(pac_draw_func), g.cast(), None);

    let key_ctrl = gtk::gtk_event_controller_key_new();
    connect(key_ctrl.cast(), c"key-pressed",
            std::mem::transmute::<KeyHandler, unsafe extern "C" fn()>(on_pac_key_press), g.cast());
    gtk::gtk_widget_add_controller(area, key_ctrl);

    gtk::gtk_box_append(bx.cast(), area);

    // Bottom instructions
    let footer = gtk::gtk_label_new(
        c"Controls: Arrow Keys / WASD to Move  |  P: Pause  |  R: Restart  |  Ctrl+W: Close Tab".as_ptr(),
    );
    gtk::gtk_widget_set_margin_bottom(footer, 6);
    gtk::gtk_box_append(bx.cast(), footer);

    (*g).timer_id = glib::g_timeout_add(33, Some(pac_tick), g.cast());
    gobject::g_object_set_data_full(bx.cast(), c"pac-data".as_ptr(), g.cast(), Some(on_pac_destroy));
    gobject::g_object_set_data(bx.cast(), c"game-focus-widget".as_ptr(), area.cast());

    bx
}
