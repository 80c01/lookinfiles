//! Space Commander (Space Invaders) arcade game for LookinFiles
//! (src/games/game_space.h): the ship, its lasers, the alien fleet and its
//! bombs, the UFO, the bunkers and a starfield on a 640 × 480 field scaled
//! into a drawing area; a 33 ms tick while the tab is shown.
//!
//! Written on the C API of GTK, as the C was; the field in f32 as the C's
//! gfloat, the random draws from rand() as in C.

use crate::core::app_events::{app_emit, APP_EVENT_CLOSE_TAB};
use crate::core::app_types::AppData;
use crate::theme::palette::{palette_rgb, PAL_BG_VIEW, PAL_ICON_GREEN, PAL_ICON_ORANGE, PAL_ICON_PURPLE, PAL_ICON_RED,
                            PAL_ICON_YELLOW, PAL_LINK, PAL_SUCCESS};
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
    app: usize, // *mut AppData
    drawing_area: usize,
    score_label: usize,
    status_label: usize,
    timer_id: c_uint,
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
        // SAFETY: numbers, booleans and addresses only: all zero is valid
        // (the g_new0() of the C)
        unsafe { std::mem::zeroed() }
    }
}

fn crand() -> i32 {
    // SAFETY: rand() of the C library, as the C called it
    unsafe { libc::rand() }
}

/// The row of a bunker block hit at (x, y), when it has health left
fn bunker_cell(b: &Bunker, x: f32, y: f32) -> Option<(usize, usize)> {
    let bc = ((x - b.x) / 12.0) as i32;
    let br = ((y - 380.0) / 10.0) as i32;
    if (0..4).contains(&bc) && (0..3).contains(&br) && b.health[br as usize][bc as usize] > 0 {
        Some((br as usize, bc as usize))
    } else {
        None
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

        // Move Lasers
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
                        if let Some((br, bc)) = bunker_cell(&self.bunkers[b], laser.x, laser.y) {
                            self.bunkers[b].health[br][bc] -= 1;
                            self.player_lasers[i].active = false;
                            break;
                        }
                    }
                }
            }
        }

        // Move Fleet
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

        // Alien Bombs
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
                    if let Some((br, bc)) = bunker_cell(&self.bunkers[b], bomb.x, bomb.y) {
                        self.bunkers[b].health[br][bc] -= 1;
                        self.alien_bombs[i].active = false;
                        break;
                    }
                }
            }
        }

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

    fn area(&self) -> *mut Widget {
        self.drawing_area as *mut Widget
    }
}

unsafe fn set_label(label: usize, text: &str) {
    let text = CString::new(text).unwrap_or_default();
    gtk::gtk_label_set_text(label as *mut gtk::GtkLabel, text.as_ptr());
}

unsafe extern "C" fn space_tick(user_data: *mut c_void) -> Gboolean {
    if user_data.is_null() {
        return glib::G_SOURCE_CONTINUE;
    }
    let g = &mut *(user_data as *mut SpaceGame);
    if g.paused || g.game_over {
        return glib::G_SOURCE_CONTINUE;
    }
    // Wait while the tab is not shown (another tab or workspace)
    if gtk::gtk_widget_get_mapped(g.area()) == FALSE {
        return glib::G_SOURCE_CONTINUE;
    }

    g.step();

    // Update labels
    set_label(g.score_label,
              &format!("Score: {}   High: {}   Lives: {}   Wave: {}", g.score, g.high_score, g.lives, g.wave));

    if g.game_over {
        set_label(g.status_label, "GAME OVER - Press R to Restart");
    } else if g.paused {
        set_label(g.status_label, "PAUSED");
    } else {
        set_label(g.status_label, "");
    }

    gtk::gtk_widget_queue_draw(g.area());
    glib::G_SOURCE_CONTINUE
}

unsafe fn rgb_of(role: usize) -> (f64, f64, f64) {
    let (mut r, mut g, mut b) = (0.0, 0.0, 0.0);
    palette_rgb(role as c_int, &mut r, &mut g, &mut b);
    (r, g, b)
}

unsafe extern "C" fn space_draw_func(_area: *mut gtk::GtkDrawingArea, cr: *mut cairo::cairo_t, width: c_int,
                                     height: c_int, user_data: *mut c_void) {
    if user_data.is_null() {
        return;
    }
    let g = &*(user_data as *const SpaceGame);

    let (bg_r, bg_g, bg_b) = rgb_of(PAL_BG_VIEW);
    cairo::cairo_set_source_rgb(cr, bg_r, bg_g, bg_b);
    cairo::cairo_paint(cr);

    let sx = width as f32 / SPACE_WIDTH;
    let sy = height as f32 / SPACE_HEIGHT;
    let scale = if sx < sy { sx } else { sy };
    let ox = (width as f32 - SPACE_WIDTH * scale) * 0.5;
    let oy = (height as f32 - SPACE_HEIGHT * scale) * 0.5;

    cairo::cairo_save(cr);
    cairo::cairo_translate(cr, ox as f64, oy as f64);
    cairo::cairo_scale(cr, scale as f64, scale as f64);

    // Starfield
    cairo::cairo_set_source_rgba(cr, 1.0, 1.0, 1.0, 0.6);
    for i in 0..40 {
        cairo::cairo_arc(cr, g.stars_x[i] as f64, g.stars_y[i] as f64, 1.2, 0.0, 2.0 * PI);
        cairo::cairo_fill(cr);
    }

    // Player Ship
    let (ship_r, ship_g, ship_b) = rgb_of(PAL_SUCCESS);
    cairo::cairo_set_source_rgb(cr, ship_r, ship_g, ship_b);
    cairo::cairo_move_to(cr, g.ship_x as f64, 430.0);
    cairo::cairo_line_to(cr, (g.ship_x - 16.0) as f64, 448.0);
    cairo::cairo_line_to(cr, (g.ship_x + 16.0) as f64, 448.0);
    cairo::cairo_close_path(cr);
    cairo::cairo_fill(cr);

    // Player Lasers
    let (laser_r, laser_g, laser_b) = rgb_of(PAL_LINK);
    cairo::cairo_set_source_rgb(cr, laser_r, laser_g, laser_b);
    for l in g.player_lasers.iter().filter(|l| l.active) {
        cairo::cairo_rectangle(cr, (l.x - 1.5) as f64, l.y as f64, 3.0, 10.0);
        cairo::cairo_fill(cr);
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
        cairo::cairo_set_source_rgb(cr, ar_r, ar_g, ar_b);

        for a in g.aliens[r].iter().filter(|a| a.alive) {
            cairo::cairo_arc(cr, a.x as f64, a.y as f64, 10.0, 0.0, 2.0 * PI);
            cairo::cairo_fill(cr);
            // Eyes
            cairo::cairo_set_source_rgb(cr, 0.0, 0.0, 0.0);
            cairo::cairo_arc(cr, (a.x - 4.0) as f64, (a.y - 2.0) as f64, 2.0, 0.0, 2.0 * PI);
            cairo::cairo_arc(cr, (a.x + 4.0) as f64, (a.y - 2.0) as f64, 2.0, 0.0, 2.0 * PI);
            cairo::cairo_fill(cr);
            cairo::cairo_set_source_rgb(cr, ar_r, ar_g, ar_b);
        }
    }

    // Alien Bombs
    let (bomb_r, bomb_g, bomb_b) = rgb_of(PAL_ICON_YELLOW);
    cairo::cairo_set_source_rgb(cr, bomb_r, bomb_g, bomb_b);
    for b in g.alien_bombs.iter().filter(|b| b.active) {
        cairo::cairo_rectangle(cr, (b.x - 1.5) as f64, b.y as f64, 3.0, 8.0);
        cairo::cairo_fill(cr);
    }

    // UFO
    if g.ufo_active {
        let (ufo_r, ufo_g, ufo_b) = rgb_of(PAL_ICON_ORANGE);
        cairo::cairo_set_source_rgb(cr, ufo_r, ufo_g, ufo_b);
        cairo::cairo_arc(cr, g.ufo_x as f64, 35.0, 16.0, PI, 2.0 * PI);
        cairo::cairo_rectangle(cr, (g.ufo_x - 22.0) as f64, 35.0, 44.0, 6.0);
        cairo::cairo_fill(cr);
    }

    // Bunkers
    let (bun_r, bun_g, bun_b) = rgb_of(PAL_SUCCESS);
    for bunker in g.bunkers.iter() {
        for r in 0..3 {
            for c in 0..4 {
                let hp = bunker.health[r][c];
                if hp > 0 {
                    cairo::cairo_set_source_rgba(cr, bun_r, bun_g, bun_b, (hp as f32 / 3.0) as f64);
                    cairo::cairo_rectangle(cr, (bunker.x + c as f32 * 12.0) as f64, (380.0 + r as f32 * 10.0) as f64,
                                           11.0, 9.0);
                    cairo::cairo_fill(cr);
                }
            }
        }
    }

    cairo::cairo_restore(cr);
}

const fn key(k: c_int) -> c_uint {
    k as c_uint
}

fn is_left(keyval: c_uint) -> bool {
    [gdk::GDK_KEY_Left, gdk::GDK_KEY_a, gdk::GDK_KEY_A, gdk::GDK_KEY_h].iter().any(|&k| keyval == key(k))
}

fn is_right(keyval: c_uint) -> bool {
    [gdk::GDK_KEY_Right, gdk::GDK_KEY_d, gdk::GDK_KEY_D, gdk::GDK_KEY_l].iter().any(|&k| keyval == key(k))
}

unsafe extern "C" fn on_space_key_press(_controller: *mut gtk::GtkEventControllerKey, keyval: c_uint, _keycode: c_uint,
                                        state: gdk::GdkModifierType, data: *mut c_void) -> Gboolean {
    if data.is_null() {
        return FALSE;
    }
    let g = &mut *(data as *mut SpaceGame);

    if state & gdk::GDK_CONTROL_MASK != 0 && (keyval == key(gdk::GDK_KEY_q) || keyval == key(gdk::GDK_KEY_Q)) {
        return FALSE;
    }

    if state & gdk::GDK_CONTROL_MASK != 0 && (keyval == key(gdk::GDK_KEY_w) || keyval == key(gdk::GDK_KEY_W)) {
        app_emit(g.app as *mut AppData, APP_EVENT_CLOSE_TAB);
        return TRUE;
    }

    if is_left(keyval) {
        g.key_left = true;
        TRUE
    } else if is_right(keyval) {
        g.key_right = true;
        TRUE
    } else if keyval == key(gdk::GDK_KEY_space) {
        if !g.paused && !g.game_over {
            let ship_x = g.ship_x;
            if let Some(l) = g.player_lasers.iter_mut().find(|l| !l.active) {
                l.x = ship_x;
                l.y = 425.0;
                l.active = true;
            }
        }
        TRUE
    } else if keyval == key(gdk::GDK_KEY_p) || keyval == key(gdk::GDK_KEY_P) {
        g.paused = !g.paused;
        TRUE
    } else if keyval == key(gdk::GDK_KEY_r) || keyval == key(gdk::GDK_KEY_R) {
        g.init_game();
        TRUE
    } else {
        FALSE
    }
}

unsafe extern "C" fn on_space_key_release(_controller: *mut gtk::GtkEventControllerKey, keyval: c_uint,
                                          _keycode: c_uint, _state: gdk::GdkModifierType, data: *mut c_void)
                                          -> Gboolean {
    if data.is_null() {
        return FALSE;
    }
    let g = &mut *(data as *mut SpaceGame);

    if is_left(keyval) {
        g.key_left = false;
        TRUE
    } else if is_right(keyval) {
        g.key_right = false;
        TRUE
    } else {
        FALSE
    }
}

unsafe extern "C" fn on_space_destroy(data: *mut c_void) {
    if data.is_null() {
        return;
    }
    let g = Box::from_raw(data as *mut SpaceGame);
    if g.timer_id > 0 {
        glib::g_source_remove(g.timer_id);
    }
}

unsafe extern "C" fn on_space_restart_clicked(_btn: *mut gtk::GtkButton, data: *mut c_void) {
    if data.is_null() {
        return;
    }
    let g = &mut *(data as *mut SpaceGame);
    g.init_game();
    gtk::gtk_widget_grab_focus(g.area());
}

unsafe extern "C" fn on_space_pause_clicked(_btn: *mut gtk::GtkButton, data: *mut c_void) {
    if data.is_null() {
        return;
    }
    let g = &mut *(data as *mut SpaceGame);
    g.paused = !g.paused;
    gtk::gtk_widget_grab_focus(g.area());
}

type ClickedHandler = unsafe extern "C" fn(*mut gtk::GtkButton, *mut c_void);
type KeyHandler =
    unsafe extern "C" fn(*mut gtk::GtkEventControllerKey, c_uint, c_uint, gdk::GdkModifierType, *mut c_void) -> Gboolean;

unsafe fn connect(object: *mut c_void, signal: &CStr, handler: unsafe extern "C" fn(), data: *mut c_void) {
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None, 0);
}

unsafe fn header_button(label: &CStr, handler: ClickedHandler, g: *mut SpaceGame) -> *mut Widget {
    let btn = gtk::gtk_button_new_with_label(label.as_ptr());
    gtk::gtk_widget_set_focusable(btn, FALSE);
    connect(btn.cast(), c"clicked", std::mem::transmute::<ClickedHandler, unsafe extern "C" fn()>(handler), g.cast());
    btn
}

/// The Space Commander tab
///
/// # Safety
/// `app` is the application's data (or NULL), alive as long as the tab.
#[no_mangle]
pub unsafe extern "C" fn game_space_create_tab(app: *mut AppData) -> *mut Widget {
    let g = Box::into_raw(Box::new(SpaceGame { app: app as usize, high_score: 3000, ..Default::default() }));
    (*g).init_game();

    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    gtk::gtk_widget_set_vexpand(bx, TRUE);
    gtk::gtk_widget_set_hexpand(bx, TRUE);

    // Header
    let header = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 12);
    gtk::gtk_widget_set_margin_start(header, 12);
    gtk::gtk_widget_set_margin_end(header, 12);
    gtk::gtk_widget_set_margin_top(header, 8);
    gtk::gtk_widget_set_margin_bottom(header, 8);

    let title = gtk::gtk_label_new(c"<b>SPACE COMMANDER</b>".as_ptr());
    gtk::gtk_label_set_use_markup(title.cast(), TRUE);
    gtk::gtk_box_append(header.cast(), title);

    let score_label = gtk::gtk_label_new(c"Score: 0   High: 3000   Lives: 3   Wave: 1".as_ptr());
    (*g).score_label = score_label as usize;
    gtk::gtk_box_append(header.cast(), score_label);

    let status_label = gtk::gtk_label_new(c"".as_ptr());
    (*g).status_label = status_label as usize;
    gtk::gtk_widget_set_hexpand(status_label, TRUE);
    gtk::gtk_box_append(header.cast(), status_label);

    gtk::gtk_box_append(header.cast(), header_button(c"Pause (P)", on_space_pause_clicked, g));
    gtk::gtk_box_append(header.cast(), header_button(c"Restart (R)", on_space_restart_clicked, g));

    gtk::gtk_box_append(bx.cast(), header);

    // Drawing area
    let area = gtk::gtk_drawing_area_new();
    (*g).drawing_area = area as usize;
    gtk::gtk_widget_set_vexpand(area, TRUE);
    gtk::gtk_widget_set_hexpand(area, TRUE);
    gtk::gtk_widget_set_focusable(area, TRUE);
    gtk::gtk_drawing_area_set_draw_func(area.cast(), Some(space_draw_func), g.cast(), None);

    let key_ctrl = gtk::gtk_event_controller_key_new();
    connect(key_ctrl.cast(), c"key-pressed",
            std::mem::transmute::<KeyHandler, unsafe extern "C" fn()>(on_space_key_press), g.cast());
    connect(key_ctrl.cast(), c"key-released",
            std::mem::transmute::<KeyHandler, unsafe extern "C" fn()>(on_space_key_release), g.cast());
    gtk::gtk_widget_add_controller(area, key_ctrl);

    gtk::gtk_box_append(bx.cast(), area);

    // Footer
    let footer = gtk::gtk_label_new(
        c"← / →: Steer Ship  |  Space: Fire Lasers  |  P: Pause  |  R: Restart  |  Ctrl+W: Close Tab".as_ptr(),
    );
    gtk::gtk_widget_set_margin_bottom(footer, 6);
    gtk::gtk_box_append(bx.cast(), footer);

    (*g).timer_id = glib::g_timeout_add(33, Some(space_tick), g.cast());
    gobject::g_object_set_data_full(bx.cast(), c"space-data".as_ptr(), g.cast(), Some(on_space_destroy));
    gobject::g_object_set_data(bx.cast(), c"game-focus-widget".as_ptr(), area.cast());

    bx
}
