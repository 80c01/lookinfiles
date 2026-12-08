//! Street Fighter 2D arcade fighting game for LookinFiles
//! (src/games/game_fighter.h): Ryu (the player) against Ken (the CPU),
//! punches, kicks, Hadoken fireballs and Shoryuken, rounds won to two, on a
//! 700 × 400 stage scaled into a drawing area; a 33 ms tick while the tab
//! is shown.
//!
//! Written on the C API of GTK, as the C was; positions in f32 as the C's
//! gfloat, the CPU's random choices from rand() as in C.

use crate::core::app_events::{app_emit, APP_EVENT_CLOSE_TAB};
use crate::core::app_types::AppData;
use crate::theme::palette::{palette_rgb, PAL_ANSI_BLACK, PAL_FG_BRIGHT, PAL_ICON_RED, PAL_ICON_YELLOW, PAL_LINK};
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

const STAGE_W: f32 = 700.0;
const STAGE_H: f32 = 400.0;
const FLOOR_Y: f32 = 320.0;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Action {
    #[default]
    Idle,
    WalkFwd,
    WalkBack,
    Crouch,
    Jump,
    Punch,
    Kick,
    Hadoken,
    Shoryuken,
    Hit,
    Ko,
    Win,
}

#[derive(Clone, Copy, Default)]
struct Fighter {
    x: f32,
    y: f32,
    vy: f32,
    facing: i32, // +1 right, -1 left
    hp: i32,     // 0..100
    rounds_won: i32,
    action: Action,
    action_timer: i32,
    is_cpu: bool,
    gi_color: usize,
    hair_color: usize,
}

#[derive(Clone, Copy, Default)]
struct Fireball {
    x: f32,
    y: f32,
    dir: i32,
    active: bool,
    owner: i32, // 0: P1, 1: CPU
}

struct FighterGame {
    app: *mut AppData,
    drawing_area: *mut Widget,
    info_label: *mut Widget,
    round_label: *mut Widget,
    timer_id: c_uint,
    paused: bool,
    match_over: bool,
    round_num: i32,
    match_timer: i32, // 99 seconds
    round_state_timer: i32,
    announcement: &'static CStr,

    p1: Fighter,
    cpu: Fighter,
    fireballs: [Fireball; 2],

    // Input state for P1
    in_left: bool,
    in_right: bool,
    in_down: bool,
}

fn crand() -> i32 {
    // SAFETY: rand() of the C library, as the C called it
    unsafe { libc::rand() }
}

fn do_attack(att: &mut Fighter, def: &mut Fighter, dmg: i32, reach: f32, act: Action, duration: i32) {
    att.action = act;
    att.action_timer = duration;

    let dist = (att.x - def.x).abs();
    let in_front = (att.facing > 0 && def.x > att.x) || (att.facing < 0 && def.x < att.x);

    if in_front && dist < reach && def.action != Action::Ko {
        let is_blocking = def.action == Action::WalkBack;
        let actual_dmg = if is_blocking { dmg / 5 } else { dmg };
        def.hp -= actual_dmg;
        if def.hp <= 0 {
            def.hp = 0;
            def.action = Action::Ko;
            def.action_timer = 90;
        } else {
            def.action = Action::Hit;
            def.action_timer = 12;
            def.x += att.facing as f32 * 18.0; // pushback
        }
    }
}

fn update_physics(f: &mut Fighter) {
    // Gravity and jumping
    if f.action == Action::Jump || f.y < FLOOR_Y {
        f.y += f.vy;
        f.vy += 1.2;
        if f.y >= FLOOR_Y {
            f.y = FLOOR_Y;
            f.vy = 0.0;
            if f.action == Action::Jump {
                f.action = Action::Idle;
            }
        }
    }

    if f.action_timer > 0 {
        f.action_timer -= 1;
        if f.action_timer == 0 && f.action != Action::Ko && f.action != Action::Win {
            f.action = Action::Idle;
        }
    }

    // Screen bounds
    if f.x < 50.0 {
        f.x = 50.0;
    }
    if f.x > STAGE_W - 50.0 {
        f.x = STAGE_W - 50.0;
    }
}

impl FighterGame {
    fn reset_round(&mut self) {
        for (f, x, facing) in [(&mut self.p1, 220.0, 1), (&mut self.cpu, 480.0, -1)] {
            f.x = x;
            f.y = FLOOR_Y;
            f.vy = 0.0;
            f.facing = facing;
            f.hp = 100;
            f.action = Action::Idle;
            f.action_timer = 0;
        }

        for fb in self.fireballs.iter_mut() {
            fb.active = false;
        }

        self.match_timer = 99 * 30; // 99 seconds at 30 fps
        self.round_state_timer = 45; // "FIGHT!" duration
        self.announcement = c"FIGHT!";
    }

    fn init_game(&mut self) {
        self.round_num = 1;
        self.match_over = false;
        self.paused = false;
        self.in_left = false;
        self.in_right = false;
        self.in_down = false;

        // P1: Ryu (White Gi, Red Headband)
        self.p1.is_cpu = false;
        self.p1.gi_color = PAL_FG_BRIGHT;
        self.p1.hair_color = PAL_ANSI_BLACK;
        self.p1.rounds_won = 0;

        // CPU: Ken (Red Gi, Blonde Hair)
        self.cpu.is_cpu = true;
        self.cpu.gi_color = PAL_ICON_RED;
        self.cpu.hair_color = PAL_ICON_YELLOW;
        self.cpu.rounds_won = 0;

        self.reset_round();
    }

    fn update_cpu_ai(&mut self) {
        let cpu = &mut self.cpu;
        let p1 = &mut self.p1;
        if cpu.action == Action::Ko || cpu.action == Action::Win || cpu.action_timer > 0 {
            return;
        }

        cpu.facing = if p1.x > cpu.x { 1 } else { -1 };
        let dist = (cpu.x - p1.x).abs();

        // Check for incoming fireball: jump or block
        for fb in self.fireballs.iter() {
            if fb.active && fb.owner == 0 {
                let fb_dist = (cpu.x - fb.x).abs();
                if fb_dist < 120.0 && cpu.y >= FLOOR_Y {
                    if crand() % 2 == 0 {
                        cpu.action = Action::Jump;
                        cpu.vy = -16.0;
                    } else {
                        cpu.action = Action::WalkBack;
                    }
                    return;
                }
            }
        }

        if dist > 220.0 {
            // Advance or shoot Hadoken
            if crand() % 60 == 0 {
                cpu.action = Action::Hadoken;
                cpu.action_timer = 20;
                let fb = &mut self.fireballs[1];
                if !fb.active {
                    fb.active = true;
                    fb.x = cpu.x + cpu.facing as f32 * 35.0;
                    fb.y = FLOOR_Y - 45.0;
                    fb.dir = cpu.facing;
                    fb.owner = 1;
                }
            } else {
                cpu.action = Action::WalkFwd;
                cpu.x += cpu.facing as f32 * 3.5;
            }
        } else if dist > 80.0 {
            if crand() % 30 == 0 {
                do_attack(cpu, p1, 14, 90.0, Action::Kick, 18);
            } else {
                cpu.action = Action::WalkFwd;
                cpu.x += cpu.facing as f32 * 3.0;
            }
        } else {
            // Close combat
            let r = crand() % 25;
            if r == 0 {
                do_attack(cpu, p1, 8, 70.0, Action::Punch, 14);
            } else if r == 1 {
                do_attack(cpu, p1, 14, 85.0, Action::Kick, 18);
            } else if r == 2 {
                // Shoryuken
                cpu.action = Action::Shoryuken;
                cpu.action_timer = 25;
                cpu.vy = -14.0;
                cpu.y -= 10.0;
                do_attack(cpu, p1, 24, 75.0, Action::Shoryuken, 25);
            } else if r < 5 {
                cpu.action = Action::WalkBack;
                cpu.x -= cpu.facing as f32 * 3.0;
            }
        }
    }

    /// One step of the game (the tick's, without the labels)
    fn step(&mut self) {
        if self.round_state_timer > 0 {
            self.round_state_timer -= 1;
            if self.round_state_timer == 0 {
                self.announcement = c"";
            }
        }

        if self.match_timer > 0 && !self.match_over && self.p1.hp > 0 && self.cpu.hp > 0 {
            self.match_timer -= 1;
        }

        // P1 Player Movement
        let p1 = &mut self.p1;
        if p1.action != Action::Ko && p1.action != Action::Win && p1.action_timer == 0 {
            p1.facing = if self.cpu.x > p1.x { 1 } else { -1 };
            if self.in_down {
                p1.action = Action::Crouch;
            } else if self.in_left {
                p1.action = if p1.facing < 0 { Action::WalkFwd } else { Action::WalkBack };
                p1.x -= 4.0;
            } else if self.in_right {
                p1.action = if p1.facing > 0 { Action::WalkFwd } else { Action::WalkBack };
                p1.x += 4.0;
            } else if p1.y >= FLOOR_Y {
                p1.action = Action::Idle;
            }
        }

        update_physics(&mut self.p1);
        self.update_cpu_ai();
        update_physics(&mut self.cpu);

        // Move Fireballs
        for i in 0..2 {
            let fb = &mut self.fireballs[i];
            if !fb.active {
                continue;
            }
            fb.x += fb.dir as f32 * 7.5;
            if fb.x < 0.0 || fb.x > STAGE_W {
                fb.active = false;
                continue;
            }

            let target = if fb.owner == 0 { &mut self.cpu } else { &mut self.p1 };
            if (fb.x - target.x).abs() < 30.0 && (fb.y - (target.y - 40.0)).abs() < 35.0 && target.action != Action::Ko {
                fb.active = false;
                let is_blocking = target.action == Action::WalkBack;
                target.hp -= if is_blocking { 4 } else { 18 };
                if target.hp <= 0 {
                    target.hp = 0;
                    target.action = Action::Ko;
                    target.action_timer = 90;
                } else {
                    target.action = Action::Hit;
                    target.action_timer = 15;
                    target.x += fb.dir as f32 * 25.0;
                }
            }
        }

        // Check Round Over
        if !self.match_over && (self.p1.hp <= 0 || self.cpu.hp <= 0 || self.match_timer <= 0) {
            if self.round_state_timer == 0 {
                if self.p1.hp > self.cpu.hp {
                    self.p1.rounds_won += 1;
                    self.announcement = c"K.O.! RYU WINS!";
                    self.p1.action = Action::Win;
                } else {
                    self.cpu.rounds_won += 1;
                    self.announcement = c"K.O.! KEN WINS!";
                    self.cpu.action = Action::Win;
                }
                self.round_state_timer = 90; // 3 seconds celebration
            } else if self.round_state_timer == 1 {
                if self.p1.rounds_won >= 2 {
                    self.match_over = true;
                    self.announcement = c"★ YOU WIN THE TOURNAMENT! ★";
                } else if self.cpu.rounds_won >= 2 {
                    self.match_over = true;
                    self.announcement = c"YOU LOSE! PRESS R TO RETRY";
                } else {
                    self.round_num += 1;
                    self.reset_round();
                }
            }
        }
    }
}

unsafe extern "C" fn fighter_tick(user_data: *mut c_void) -> Gboolean {
    if user_data.is_null() {
        return glib::G_SOURCE_CONTINUE;
    }
    let g = &mut *(user_data as *mut FighterGame);
    if g.paused {
        return glib::G_SOURCE_CONTINUE;
    }
    // Wait while the tab is not shown (another tab or workspace)
    if gtk::gtk_widget_get_mapped(g.drawing_area) == FALSE {
        return glib::G_SOURCE_CONTINUE;
    }

    g.step();

    // Update labels
    let round = CString::new(format!("Round {}   Timer: {}   Rounds: {} - {}", g.round_num, g.match_timer / 30,
                                     g.p1.rounds_won, g.cpu.rounds_won))
    .unwrap_or_default();
    gtk::gtk_label_set_text(g.round_label.cast(), round.as_ptr());

    gtk::gtk_label_set_text(g.info_label.cast(), g.announcement.as_ptr());

    gtk::gtk_widget_queue_draw(g.drawing_area);
    glib::G_SOURCE_CONTINUE
}

unsafe fn rgb_of(role: usize) -> (f64, f64, f64) {
    let (mut r, mut g, mut b) = (0.0, 0.0, 0.0);
    palette_rgb(role as c_int, &mut r, &mut g, &mut b);
    (r, g, b)
}

unsafe fn move_to(cr: *mut cairo::cairo_t, x: f32, y: f32) {
    cairo::cairo_move_to(cr, x as f64, y as f64);
}

unsafe fn line_to(cr: *mut cairo::cairo_t, x: f32, y: f32) {
    cairo::cairo_line_to(cr, x as f64, y as f64);
}

unsafe fn draw_fighter_character(cr: *mut cairo::cairo_t, f: &Fighter) {
    let fx = f.x;
    let fy = f.y;
    let d = f.facing as f32;

    let (gi_r, gi_g, gi_b) = rgb_of(f.gi_color);
    let (hair_r, hair_g, hair_b) = rgb_of(f.hair_color);

    cairo::cairo_save(cr);
    cairo::cairo_translate(cr, fx as f64, fy as f64);

    // Shadow
    cairo::cairo_set_source_rgba(cr, 0.0, 0.0, 0.0, 0.4);
    cairo::cairo_scale(cr, 1.0, 0.3);
    cairo::cairo_arc(cr, 0.0, 0.0, 25.0, 0.0, 2.0 * PI);
    cairo::cairo_fill(cr);
    cairo::cairo_restore(cr);

    cairo::cairo_save(cr);
    cairo::cairo_translate(cr, fx as f64, fy as f64);

    if f.action == Action::Ko {
        // Knocked down
        cairo::cairo_rotate(cr, f.facing as f64 * PI * 0.45);
    }

    let (head_y, body_y): (f32, f32) = if f.action == Action::Crouch { (-55.0, -35.0) } else { (-85.0, -60.0) };

    // Legs / Stance
    cairo::cairo_set_source_rgb(cr, gi_r, gi_g, gi_b);
    cairo::cairo_set_line_width(cr, 12.0);
    cairo::cairo_set_line_cap(cr, cairo::LINE_CAP_ROUND);

    if f.action == Action::Kick {
        // High roundhouse kick!
        move_to(cr, 0.0, body_y + 20.0);
        line_to(cr, -d * 15.0, -5.0); // standing leg
        cairo::cairo_stroke(cr);

        move_to(cr, 0.0, body_y + 15.0);
        line_to(cr, d * 55.0, body_y + 10.0); // extended kick leg!
        cairo::cairo_stroke(cr);
    } else if f.action == Action::Jump || f.action == Action::Shoryuken {
        move_to(cr, -d * 5.0, body_y + 20.0);
        line_to(cr, -d * 10.0, body_y + 55.0);
        move_to(cr, d * 5.0, body_y + 20.0);
        line_to(cr, d * 15.0, body_y + 45.0);
        cairo::cairo_stroke(cr);
    } else {
        // Normal / walk stance
        move_to(cr, -d * 10.0, body_y + 20.0);
        line_to(cr, -d * 14.0, 0.0);
        move_to(cr, d * 10.0, body_y + 20.0);
        line_to(cr, d * 14.0, 0.0);
        cairo::cairo_stroke(cr);
    }

    // Torso / Karate Gi
    cairo::cairo_set_source_rgb(cr, gi_r, gi_g, gi_b);
    cairo::cairo_rectangle(cr, -16.0, body_y as f64, 32.0, 35.0);
    cairo::cairo_fill(cr);

    // Black Belt
    cairo::cairo_set_source_rgb(cr, 0.1, 0.1, 0.1);
    cairo::cairo_rectangle(cr, -17.0, (body_y + 26.0) as f64, 34.0, 7.0);
    cairo::cairo_fill(cr);

    // Arms & Punches
    cairo::cairo_set_line_width(cr, 10.0);
    cairo::cairo_set_source_rgb(cr, gi_r, gi_g, gi_b);

    if f.action == Action::Punch {
        // Extended jab
        move_to(cr, 0.0, body_y + 10.0);
        line_to(cr, d * 45.0, body_y + 10.0);
        cairo::cairo_stroke(cr);
    } else if f.action == Action::Shoryuken {
        // Skyward Dragon Uppercut!
        move_to(cr, 0.0, body_y + 10.0);
        line_to(cr, d * 10.0, head_y - 25.0);
        cairo::cairo_stroke(cr);
    } else if f.action == Action::Hadoken {
        // Thrust palms forward
        move_to(cr, -5.0, body_y + 15.0);
        line_to(cr, d * 35.0, body_y + 15.0);
        cairo::cairo_stroke(cr);
    } else {
        // Guard / idle
        move_to(cr, -d * 8.0, body_y + 10.0);
        line_to(cr, d * 15.0, body_y + 8.0);
        cairo::cairo_stroke(cr);
    }

    // Head
    cairo::cairo_set_source_rgb(cr, 0.95, 0.78, 0.65); // Skin tone
    cairo::cairo_arc(cr, 0.0, head_y as f64, 13.0, 0.0, 2.0 * PI);
    cairo::cairo_fill(cr);

    // Hair
    cairo::cairo_set_source_rgb(cr, hair_r, hair_g, hair_b);
    cairo::cairo_arc(cr, 0.0, (head_y - 3.0) as f64, 13.0, PI * 0.9, PI * 2.1);
    cairo::cairo_fill(cr);

    // Headband (Ryu red, Ken none/brow)
    if !f.is_cpu {
        cairo::cairo_set_source_rgb(cr, 0.9, 0.1, 0.1);
        cairo::cairo_rectangle(cr, -13.0, (head_y - 4.0) as f64, 26.0, 5.0);
        cairo::cairo_fill(cr);
        // Trailing tail
        move_to(cr, -d * 12.0, head_y - 2.0);
        line_to(cr, -d * 28.0, head_y + 6.0);
        cairo::cairo_set_line_width(cr, 4.0);
        cairo::cairo_stroke(cr);
    }

    cairo::cairo_restore(cr);
}

unsafe extern "C" fn fighter_draw_func(_area: *mut gtk::GtkDrawingArea, cr: *mut cairo::cairo_t, width: c_int,
                                       height: c_int, user_data: *mut c_void) {
    if user_data.is_null() {
        return;
    }
    let g = &*(user_data as *const FighterGame);

    let sx = width as f32 / STAGE_W;
    let sy = height as f32 / STAGE_H;
    let scale = if sx < sy { sx } else { sy };
    let ox = (width as f32 - STAGE_W * scale) * 0.5;
    let oy = (height as f32 - STAGE_H * scale) * 0.5;

    cairo::cairo_save(cr);
    cairo::cairo_translate(cr, ox as f64, oy as f64);
    cairo::cairo_scale(cr, scale as f64, scale as f64);

    let (stage_w, stage_h, floor_y) = (STAGE_W as f64, STAGE_H as f64, FLOOR_Y as f64);

    // Stage Background: Sunset Sky
    let sky = cairo::cairo_pattern_create_linear(0.0, 0.0, 0.0, floor_y);
    cairo::cairo_pattern_add_color_stop_rgb(sky, 0.0, 0.3, 0.1, 0.4); // Twilight purple
    cairo::cairo_pattern_add_color_stop_rgb(sky, 0.6, 0.7, 0.25, 0.2); // Sunset orange
    cairo::cairo_pattern_add_color_stop_rgb(sky, 1.0, 0.85, 0.55, 0.2); // Golden horizon
    cairo::cairo_set_source(cr, sky);
    cairo::cairo_rectangle(cr, 0.0, 0.0, stage_w, floor_y);
    cairo::cairo_fill(cr);
    cairo::cairo_pattern_destroy(sky);

    // Sun
    cairo::cairo_set_source_rgba(cr, 1.0, 0.9, 0.5, 0.7);
    cairo::cairo_arc(cr, (STAGE_W * 0.5) as f64, (FLOOR_Y * 0.6) as f64, 45.0, 0.0, 2.0 * PI);
    cairo::cairo_fill(cr);

    // Distant Dojo Temple Silhouette
    cairo::cairo_set_source_rgba(cr, 0.15, 0.08, 0.2, 0.8);
    cairo::cairo_move_to(cr, 80.0, floor_y);
    cairo::cairo_line_to(cr, 120.0, (FLOOR_Y - 80.0) as f64);
    cairo::cairo_line_to(cr, 220.0, (FLOOR_Y - 80.0) as f64);
    cairo::cairo_line_to(cr, 260.0, floor_y);
    cairo::cairo_close_path(cr);
    cairo::cairo_fill(cr);

    // Floor: Wooden tatami / arena
    let floor_pat = cairo::cairo_pattern_create_linear(0.0, floor_y, 0.0, stage_h);
    cairo::cairo_pattern_add_color_stop_rgb(floor_pat, 0.0, 0.45, 0.25, 0.15);
    cairo::cairo_pattern_add_color_stop_rgb(floor_pat, 1.0, 0.25, 0.12, 0.08);
    cairo::cairo_set_source(cr, floor_pat);
    cairo::cairo_rectangle(cr, 0.0, floor_y, stage_w, (STAGE_H - FLOOR_Y) as f64);
    cairo::cairo_fill(cr);
    cairo::cairo_pattern_destroy(floor_pat);

    // Health Bars at Top
    let bar_w = 260.0f32;
    let bar_h = 18.0f32;

    // P1 Health
    cairo::cairo_set_source_rgb(cr, 0.4, 0.1, 0.1);
    cairo::cairo_rectangle(cr, 40.0, 25.0, bar_w as f64, bar_h as f64);
    cairo::cairo_fill(cr);

    let (hp_r, hp_g, hp_b) = rgb_of(PAL_ICON_YELLOW);
    cairo::cairo_set_source_rgb(cr, hp_r, hp_g, hp_b);
    let p1_w = bar_w * (g.p1.hp as f32 / 100.0);
    cairo::cairo_rectangle(cr, (40.0 + (bar_w - p1_w)) as f64, 25.0, p1_w as f64, bar_h as f64);
    cairo::cairo_fill(cr);

    cairo::cairo_set_source_rgb(cr, 1.0, 1.0, 1.0);
    cairo::cairo_set_line_width(cr, 2.0);
    cairo::cairo_rectangle(cr, 40.0, 25.0, bar_w as f64, bar_h as f64);
    cairo::cairo_stroke(cr);

    // CPU Health
    let cpu_x = (STAGE_W - 40.0 - bar_w) as f64;
    cairo::cairo_set_source_rgb(cr, 0.4, 0.1, 0.1);
    cairo::cairo_rectangle(cr, cpu_x, 25.0, bar_w as f64, bar_h as f64);
    cairo::cairo_fill(cr);

    cairo::cairo_set_source_rgb(cr, hp_r, hp_g, hp_b);
    let cpu_w = bar_w * (g.cpu.hp as f32 / 100.0);
    cairo::cairo_rectangle(cr, cpu_x, 25.0, cpu_w as f64, bar_h as f64);
    cairo::cairo_fill(cr);

    cairo::cairo_set_source_rgb(cr, 1.0, 1.0, 1.0);
    cairo::cairo_rectangle(cr, cpu_x, 25.0, bar_w as f64, bar_h as f64);
    cairo::cairo_stroke(cr);

    // Draw Fighters
    draw_fighter_character(cr, &g.p1);
    draw_fighter_character(cr, &g.cpu);

    // Draw Hadoken Fireballs
    let (fb_r, fb_g, fb_b) = rgb_of(PAL_LINK);
    for fb in g.fireballs.iter().filter(|f| f.active) {
        cairo::cairo_set_source_rgba(cr, fb_r, fb_g, fb_b, 0.85);
        cairo::cairo_arc(cr, fb.x as f64, fb.y as f64, 16.0, 0.0, 2.0 * PI);
        cairo::cairo_fill(cr);
        // Inner glowing core
        cairo::cairo_set_source_rgb(cr, 1.0, 1.0, 1.0);
        cairo::cairo_arc(cr, fb.x as f64, fb.y as f64, 8.0, 0.0, 2.0 * PI);
        cairo::cairo_fill(cr);
    }

    cairo::cairo_restore(cr);
}

const fn key(k: c_int) -> c_uint {
    k as c_uint
}

unsafe extern "C" fn on_fighter_key_press(_controller: *mut gtk::GtkEventControllerKey, keyval: c_uint,
                                          _keycode: c_uint, state: gdk::GdkModifierType, data: *mut c_void)
                                          -> Gboolean {
    if data.is_null() {
        return FALSE;
    }
    let g = &mut *(data as *mut FighterGame);

    if state & gdk::GDK_CONTROL_MASK != 0 && (keyval == key(gdk::GDK_KEY_q) || keyval == key(gdk::GDK_KEY_Q)) {
        return FALSE;
    }

    if state & gdk::GDK_CONTROL_MASK != 0 && (keyval == key(gdk::GDK_KEY_w) || keyval == key(gdk::GDK_KEY_W)) {
        app_emit(g.app, APP_EVENT_CLOSE_TAB);
        return TRUE;
    }

    let is = |a: c_int, b: c_int| keyval == key(a) || keyval == key(b);
    let p1 = &mut g.p1;
    let cpu = &mut g.cpu;
    if is(gdk::GDK_KEY_Left, gdk::GDK_KEY_h) {
        g.in_left = true;
    } else if is(gdk::GDK_KEY_Right, gdk::GDK_KEY_l) {
        g.in_right = true;
    } else if is(gdk::GDK_KEY_Down, gdk::GDK_KEY_j) {
        g.in_down = true;
    } else if is(gdk::GDK_KEY_Up, gdk::GDK_KEY_k) {
        if p1.y >= FLOOR_Y && p1.action != Action::Ko {
            p1.action = Action::Jump;
            p1.vy = -17.0;
        }
    } else if is(gdk::GDK_KEY_a, gdk::GDK_KEY_A) {
        // Punch
        if p1.action != Action::Ko && p1.action_timer == 0 {
            do_attack(p1, cpu, 8, 70.0, Action::Punch, 12);
        }
    } else if is(gdk::GDK_KEY_s, gdk::GDK_KEY_S) {
        // Kick
        if p1.action != Action::Ko && p1.action_timer == 0 {
            do_attack(p1, cpu, 14, 85.0, Action::Kick, 18);
        }
    } else if is(gdk::GDK_KEY_d, gdk::GDK_KEY_D) {
        // Hadoken!
        if p1.action != Action::Ko && p1.action_timer == 0 && !g.fireballs[0].active {
            p1.action = Action::Hadoken;
            p1.action_timer = 20;
            let fb = &mut g.fireballs[0];
            fb.active = true;
            fb.x = p1.x + p1.facing as f32 * 35.0;
            fb.y = FLOOR_Y - 45.0;
            fb.dir = p1.facing;
            fb.owner = 0;
        }
    } else if is(gdk::GDK_KEY_w, gdk::GDK_KEY_W) {
        // Shoryuken Dragon Uppercut!
        if p1.action != Action::Ko && p1.action_timer == 0 {
            p1.action = Action::Shoryuken;
            p1.action_timer = 25;
            p1.vy = -15.0;
            p1.y -= 10.0;
            do_attack(p1, cpu, 24, 75.0, Action::Shoryuken, 25);
        }
    } else if is(gdk::GDK_KEY_p, gdk::GDK_KEY_P) {
        g.paused = !g.paused;
    } else if is(gdk::GDK_KEY_r, gdk::GDK_KEY_R) {
        g.init_game();
    } else {
        return FALSE;
    }
    TRUE
}

unsafe extern "C" fn on_fighter_key_release(_controller: *mut gtk::GtkEventControllerKey, keyval: c_uint,
                                            _keycode: c_uint, _state: gdk::GdkModifierType, data: *mut c_void)
                                            -> Gboolean {
    if data.is_null() {
        return FALSE;
    }
    let g = &mut *(data as *mut FighterGame);
    let is = |a: c_int, b: c_int| keyval == key(a) || keyval == key(b);

    if is(gdk::GDK_KEY_Left, gdk::GDK_KEY_h) {
        g.in_left = false;
    } else if is(gdk::GDK_KEY_Right, gdk::GDK_KEY_l) {
        g.in_right = false;
    } else if is(gdk::GDK_KEY_Down, gdk::GDK_KEY_j) {
        g.in_down = false;
    } else {
        return FALSE;
    }
    TRUE
}

unsafe extern "C" fn on_fighter_destroy(data: *mut c_void) {
    if data.is_null() {
        return;
    }
    let g = Box::from_raw(data as *mut FighterGame);
    if g.timer_id > 0 {
        glib::g_source_remove(g.timer_id);
    }
}

unsafe extern "C" fn on_fighter_restart_clicked(_btn: *mut gtk::GtkButton, data: *mut c_void) {
    if data.is_null() {
        return;
    }
    let g = &mut *(data as *mut FighterGame);
    g.init_game();
    gtk::gtk_widget_grab_focus(g.drawing_area);
}

unsafe extern "C" fn on_fighter_pause_clicked(_btn: *mut gtk::GtkButton, data: *mut c_void) {
    if data.is_null() {
        return;
    }
    let g = &mut *(data as *mut FighterGame);
    g.paused = !g.paused;
    gtk::gtk_widget_grab_focus(g.drawing_area);
}

type ClickedHandler = unsafe extern "C" fn(*mut gtk::GtkButton, *mut c_void);
type KeyHandler =
    unsafe extern "C" fn(*mut gtk::GtkEventControllerKey, c_uint, c_uint, gdk::GdkModifierType, *mut c_void) -> Gboolean;

unsafe fn connect(object: *mut c_void, signal: &CStr, handler: unsafe extern "C" fn(), data: *mut c_void) {
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None, 0);
}

unsafe fn header_button(label: &CStr, handler: ClickedHandler, g: *mut FighterGame) -> *mut Widget {
    let btn = gtk::gtk_button_new_with_label(label.as_ptr());
    gtk::gtk_widget_set_focusable(btn, FALSE);
    connect(btn.cast(), c"clicked", std::mem::transmute::<ClickedHandler, unsafe extern "C" fn()>(handler), g.cast());
    btn
}

/// The Street Fighter tab
///
/// # Safety
/// `app` is the application's data (or NULL), alive as long as the tab.
#[no_mangle]
pub unsafe extern "C" fn game_fighter_create_tab(app: *mut AppData) -> *mut Widget {
    let g = Box::into_raw(Box::new(FighterGame { app, drawing_area: std::ptr::null_mut(),
                                                 info_label: std::ptr::null_mut(), round_label: std::ptr::null_mut(),
                                                 timer_id: 0, paused: false, match_over: false, round_num: 0,
                                                 match_timer: 0, round_state_timer: 0, announcement: c"",
                                                 p1: Fighter::default(), cpu: Fighter::default(),
                                                 fireballs: [Fireball::default(); 2], in_left: false, in_right: false,
                                                 in_down: false }));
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

    let title = gtk::gtk_label_new(c"<b>STREET FIGHTER</b>".as_ptr());
    gtk::gtk_label_set_use_markup(title.cast(), TRUE);
    gtk::gtk_box_append(header.cast(), title);

    (*g).round_label = gtk::gtk_label_new(c"Round 1   Timer: 99   Rounds: 0 - 0".as_ptr());
    gtk::gtk_box_append(header.cast(), (*g).round_label);

    (*g).info_label = gtk::gtk_label_new(c"FIGHT!".as_ptr());
    gtk::gtk_widget_set_hexpand((*g).info_label, TRUE);
    gtk::gtk_box_append(header.cast(), (*g).info_label);

    gtk::gtk_box_append(header.cast(), header_button(c"Pause (P)", on_fighter_pause_clicked, g));
    gtk::gtk_box_append(header.cast(), header_button(c"Rematch (R)", on_fighter_restart_clicked, g));

    gtk::gtk_box_append(bx.cast(), header);

    // Drawing area
    let area = gtk::gtk_drawing_area_new();
    (*g).drawing_area = area;
    gtk::gtk_widget_set_vexpand(area, TRUE);
    gtk::gtk_widget_set_hexpand(area, TRUE);
    gtk::gtk_widget_set_focusable(area, TRUE);
    gtk::gtk_drawing_area_set_draw_func(area.cast(), Some(fighter_draw_func), g.cast(), None);

    let key_ctrl = gtk::gtk_event_controller_key_new();
    connect(key_ctrl.cast(), c"key-pressed",
            std::mem::transmute::<KeyHandler, unsafe extern "C" fn()>(on_fighter_key_press), g.cast());
    connect(key_ctrl.cast(), c"key-released",
            std::mem::transmute::<KeyHandler, unsafe extern "C" fn()>(on_fighter_key_release), g.cast());
    gtk::gtk_widget_add_controller(area, key_ctrl);

    gtk::gtk_box_append(bx.cast(), area);

    // Footer
    let footer = gtk::gtk_label_new(
        c"← / →: Move/Block  |  ↑: Jump  |  ↓: Crouch  |  A: Punch  |  S: Kick  |  D: Hadoken  |  W: Shoryuken  |  R: Rematch"
            .as_ptr(),
    );
    gtk::gtk_widget_set_margin_bottom(footer, 6);
    gtk::gtk_box_append(bx.cast(), footer);

    (*g).timer_id = glib::g_timeout_add(33, Some(fighter_tick), g.cast());
    gobject::g_object_set_data_full(bx.cast(), c"fighter-data".as_ptr(), g.cast(), Some(on_fighter_destroy));
    gobject::g_object_set_data(bx.cast(), c"game-focus-widget".as_ptr(), area.cast());

    bx
}
