//! Street Fighter 2D arcade fighting game for LookinFiles
//! (games/game_fighter.rs): Ryu (the player) against Ken (the CPU),
//! punches, kicks, Hadoken fireballs and Shoryuken, rounds won to two, on a
//! 700 × 400 stage scaled into a drawing area; a 33 ms tick while the tab
//! is shown.
//!
//! Positions in f32, the CPU's random choices from the
//! sequence of rand() (game_rand).

#![forbid(unsafe_code)]

use crate::core::app_events::app_emit;
use crate::core::app_events::AppEvent;
use crate::core::app_types::App;
use crate::games::game_rand::game_rand;
use crate::gtk_glue::set_rust_data;
use crate::theme::palette::{palette_rgb, PAL_ANSI_BLACK, PAL_FG_BRIGHT, PAL_ICON_RED, PAL_ICON_YELLOW, PAL_LINK};
use gtk4 as gtk;
use gtk4::cairo;
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::RefCell;
use std::f64::consts::PI;
use std::rc::{Rc, Weak};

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
    paused: bool,
    match_over: bool,
    round_num: i32,
    match_timer: i32, // 99 seconds
    round_state_timer: i32,
    announcement: &'static str,

    p1: Fighter,
    cpu: Fighter,
    fireballs: [Fireball; 2],

    // Input state for P1
    in_left: bool,
    in_right: bool,
    in_down: bool,
}

/// rand() of the C library (its sequence)
fn crand() -> i32 {
    game_rand()
}

impl Fighter {
    fn do_attack(&mut self, def: &mut Fighter, dmg: i32, reach: f32, act: Action, duration: i32) {
        self.action = act;
        self.action_timer = duration;

        let dist = (self.x - def.x).abs();
        let in_front = (self.facing > 0 && def.x > self.x) || (self.facing < 0 && def.x < self.x);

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
                def.x += self.facing as f32 * 18.0; // pushback
            }
        }
    }

    fn update_physics(&mut self) {
        // Gravity and jumping
        if self.action == Action::Jump || self.y < FLOOR_Y {
            self.y += self.vy;
            self.vy += 1.2;
            if self.y >= FLOOR_Y {
                self.y = FLOOR_Y;
                self.vy = 0.0;
                if self.action == Action::Jump {
                    self.action = Action::Idle;
                }
            }
        }

        if self.action_timer > 0 {
            self.action_timer -= 1;
            if self.action_timer == 0 && self.action != Action::Ko && self.action != Action::Win {
                self.action = Action::Idle;
            }
        }

        // Screen bounds
        if self.x < 50.0 {
            self.x = 50.0;
        }
        if self.x > STAGE_W - 50.0 {
            self.x = STAGE_W - 50.0;
        }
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
        self.announcement = "FIGHT!";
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
                cpu.do_attack(p1, 14, 90.0, Action::Kick, 18);
            } else {
                cpu.action = Action::WalkFwd;
                cpu.x += cpu.facing as f32 * 3.0;
            }
        } else {
            // Close combat
            let r = crand() % 25;
            if r == 0 {
                cpu.do_attack(p1, 8, 70.0, Action::Punch, 14);
            } else if r == 1 {
                cpu.do_attack(p1, 14, 85.0, Action::Kick, 18);
            } else if r == 2 {
                // Shoryuken
                cpu.action = Action::Shoryuken;
                cpu.action_timer = 25;
                cpu.vy = -14.0;
                cpu.y -= 10.0;
                cpu.do_attack(p1, 24, 75.0, Action::Shoryuken, 25);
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
                self.announcement = "";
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

        self.p1.update_physics();
        self.update_cpu_ai();
        self.cpu.update_physics();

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
            if (fb.x - target.x).abs() < 30.0 && (fb.y - (target.y - 40.0)).abs() < 35.0 && target.action != Action::Ko
            {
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
                    self.announcement = "K.O.! RYU WINS!";
                    self.p1.action = Action::Win;
                } else {
                    self.cpu.rounds_won += 1;
                    self.announcement = "K.O.! KEN WINS!";
                    self.cpu.action = Action::Win;
                }
                self.round_state_timer = 90; // 3 seconds celebration
            } else if self.round_state_timer == 1 {
                if self.p1.rounds_won >= 2 {
                    self.match_over = true;
                    self.announcement = "★ YOU WIN THE TOURNAMENT! ★";
                } else if self.cpu.rounds_won >= 2 {
                    self.match_over = true;
                    self.announcement = "YOU LOSE! PRESS R TO RETRY";
                } else {
                    self.round_num += 1;
                    self.reset_round();
                }
            }
        }
    }
}

/// The tab: its widgets, its timer and the game
struct FighterTab {
    app: App,
    area: gtk::DrawingArea,
    info_label: gtk::Label,
    round_label: gtk::Label,
    timer: RefCell<Option<glib::SourceId>>,
    game: RefCell<FighterGame>,
}

impl Drop for FighterTab {
    fn drop(&mut self) {
        if let Some(timer) = self.timer.take() {
            timer.remove();
        }
    }
}

impl FighterTab {
    fn tick(&self) {
        let mut g = self.game.borrow_mut();
        if g.paused {
            return;
        }
        // Wait while the tab is not shown (another tab or workspace)
        if !self.area.is_mapped() {
            return;
        }

        g.step();

        // Update labels
        self.round_label.set_text(&format!(
            "Round {}   Timer: {}   Rounds: {} - {}",
            g.round_num,
            g.match_timer / 30,
            g.p1.rounds_won,
            g.cpu.rounds_won
        ));

        self.info_label.set_text(g.announcement);

        self.area.queue_draw();
    }
}

fn rgb_of(role: usize) -> (f64, f64, f64) {
    let (r, g, b) = palette_rgb(role as i32);
    (r, g, b)
}

fn move_to(cr: &cairo::Context, x: f32, y: f32) {
    cr.move_to(x as f64, y as f64);
}

fn line_to(cr: &cairo::Context, x: f32, y: f32) {
    cr.line_to(x as f64, y as f64);
}

fn draw_fighter_character(cr: &cairo::Context, f: &Fighter) {
    let fx = f.x;
    let fy = f.y;
    let d = f.facing as f32;

    let (gi_r, gi_g, gi_b) = rgb_of(f.gi_color);
    let (hair_r, hair_g, hair_b) = rgb_of(f.hair_color);

    let _ = cr.save();
    cr.translate(fx as f64, fy as f64);

    // Shadow
    cr.set_source_rgba(0.0, 0.0, 0.0, 0.4);
    cr.scale(1.0, 0.3);
    cr.arc(0.0, 0.0, 25.0, 0.0, 2.0 * PI);
    let _ = cr.fill();
    let _ = cr.restore();

    let _ = cr.save();
    cr.translate(fx as f64, fy as f64);

    if f.action == Action::Ko {
        // Knocked down
        cr.rotate(f.facing as f64 * PI * 0.45);
    }

    let (head_y, body_y): (f32, f32) = if f.action == Action::Crouch { (-55.0, -35.0) } else { (-85.0, -60.0) };

    // Legs / Stance
    cr.set_source_rgb(gi_r, gi_g, gi_b);
    cr.set_line_width(12.0);
    cr.set_line_cap(cairo::LineCap::Round);

    if f.action == Action::Kick {
        // High roundhouse kick!
        move_to(cr, 0.0, body_y + 20.0);
        line_to(cr, -d * 15.0, -5.0); // standing leg
        let _ = cr.stroke();

        move_to(cr, 0.0, body_y + 15.0);
        line_to(cr, d * 55.0, body_y + 10.0); // extended kick leg!
        let _ = cr.stroke();
    } else if f.action == Action::Jump || f.action == Action::Shoryuken {
        move_to(cr, -d * 5.0, body_y + 20.0);
        line_to(cr, -d * 10.0, body_y + 55.0);
        move_to(cr, d * 5.0, body_y + 20.0);
        line_to(cr, d * 15.0, body_y + 45.0);
        let _ = cr.stroke();
    } else {
        // Normal / walk stance
        move_to(cr, -d * 10.0, body_y + 20.0);
        line_to(cr, -d * 14.0, 0.0);
        move_to(cr, d * 10.0, body_y + 20.0);
        line_to(cr, d * 14.0, 0.0);
        let _ = cr.stroke();
    }

    // Torso / Karate Gi
    cr.set_source_rgb(gi_r, gi_g, gi_b);
    cr.rectangle(-16.0, body_y as f64, 32.0, 35.0);
    let _ = cr.fill();

    // Black Belt
    cr.set_source_rgb(0.1, 0.1, 0.1);
    cr.rectangle(-17.0, (body_y + 26.0) as f64, 34.0, 7.0);
    let _ = cr.fill();

    // Arms & Punches
    cr.set_line_width(10.0);
    cr.set_source_rgb(gi_r, gi_g, gi_b);

    if f.action == Action::Punch {
        // Extended jab
        move_to(cr, 0.0, body_y + 10.0);
        line_to(cr, d * 45.0, body_y + 10.0);
        let _ = cr.stroke();
    } else if f.action == Action::Shoryuken {
        // Skyward Dragon Uppercut!
        move_to(cr, 0.0, body_y + 10.0);
        line_to(cr, d * 10.0, head_y - 25.0);
        let _ = cr.stroke();
    } else if f.action == Action::Hadoken {
        // Thrust palms forward
        move_to(cr, -5.0, body_y + 15.0);
        line_to(cr, d * 35.0, body_y + 15.0);
        let _ = cr.stroke();
    } else {
        // Guard / idle
        move_to(cr, -d * 8.0, body_y + 10.0);
        line_to(cr, d * 15.0, body_y + 8.0);
        let _ = cr.stroke();
    }

    // Head
    cr.set_source_rgb(0.95, 0.78, 0.65); // Skin tone
    cr.arc(0.0, head_y as f64, 13.0, 0.0, 2.0 * PI);
    let _ = cr.fill();

    // Hair
    cr.set_source_rgb(hair_r, hair_g, hair_b);
    cr.arc(0.0, (head_y - 3.0) as f64, 13.0, PI * 0.9, PI * 2.1);
    let _ = cr.fill();

    // Headband (Ryu red, Ken none/brow)
    if !f.is_cpu {
        cr.set_source_rgb(0.9, 0.1, 0.1);
        cr.rectangle(-13.0, (head_y - 4.0) as f64, 26.0, 5.0);
        let _ = cr.fill();
        // Trailing tail
        move_to(cr, -d * 12.0, head_y - 2.0);
        line_to(cr, -d * 28.0, head_y + 6.0);
        cr.set_line_width(4.0);
        let _ = cr.stroke();
    }

    let _ = cr.restore();
}

impl FighterGame {
    fn draw(&self, cr: &cairo::Context, width: i32, height: i32) {
        let sx = width as f32 / STAGE_W;
        let sy = height as f32 / STAGE_H;
        let scale = if sx < sy { sx } else { sy };
        let ox = (width as f32 - STAGE_W * scale) * 0.5;
        let oy = (height as f32 - STAGE_H * scale) * 0.5;

        let _ = cr.save();
        cr.translate(ox as f64, oy as f64);
        cr.scale(scale as f64, scale as f64);

        let (stage_w, stage_h, floor_y) = (STAGE_W as f64, STAGE_H as f64, FLOOR_Y as f64);

        // Stage Background: Sunset Sky
        let sky = cairo::LinearGradient::new(0.0, 0.0, 0.0, floor_y);
        sky.add_color_stop_rgb(0.0, 0.3, 0.1, 0.4); // Twilight purple
        sky.add_color_stop_rgb(0.6, 0.7, 0.25, 0.2); // Sunset orange
        sky.add_color_stop_rgb(1.0, 0.85, 0.55, 0.2); // Golden horizon
        let _ = cr.set_source(&sky);
        cr.rectangle(0.0, 0.0, stage_w, floor_y);
        let _ = cr.fill();
        drop(sky);

        // Sun
        cr.set_source_rgba(1.0, 0.9, 0.5, 0.7);
        cr.arc((STAGE_W * 0.5) as f64, (FLOOR_Y * 0.6) as f64, 45.0, 0.0, 2.0 * PI);
        let _ = cr.fill();

        // Distant Dojo Temple Silhouette
        cr.set_source_rgba(0.15, 0.08, 0.2, 0.8);
        cr.move_to(80.0, floor_y);
        cr.line_to(120.0, (FLOOR_Y - 80.0) as f64);
        cr.line_to(220.0, (FLOOR_Y - 80.0) as f64);
        cr.line_to(260.0, floor_y);
        cr.close_path();
        let _ = cr.fill();

        // Floor: Wooden tatami / arena
        let floor_pat = cairo::LinearGradient::new(0.0, floor_y, 0.0, stage_h);
        floor_pat.add_color_stop_rgb(0.0, 0.45, 0.25, 0.15);
        floor_pat.add_color_stop_rgb(1.0, 0.25, 0.12, 0.08);
        let _ = cr.set_source(&floor_pat);
        cr.rectangle(0.0, floor_y, stage_w, (STAGE_H - FLOOR_Y) as f64);
        let _ = cr.fill();
        drop(floor_pat);

        // Health Bars at Top
        let bar_w = 260.0f32;
        let bar_h = 18.0f32;

        // P1 Health
        cr.set_source_rgb(0.4, 0.1, 0.1);
        cr.rectangle(40.0, 25.0, bar_w as f64, bar_h as f64);
        let _ = cr.fill();

        let (hp_r, hp_g, hp_b) = rgb_of(PAL_ICON_YELLOW);
        cr.set_source_rgb(hp_r, hp_g, hp_b);
        let p1_w = bar_w * (self.p1.hp as f32 / 100.0);
        cr.rectangle((40.0 + (bar_w - p1_w)) as f64, 25.0, p1_w as f64, bar_h as f64);
        let _ = cr.fill();

        cr.set_source_rgb(1.0, 1.0, 1.0);
        cr.set_line_width(2.0);
        cr.rectangle(40.0, 25.0, bar_w as f64, bar_h as f64);
        let _ = cr.stroke();

        // CPU Health
        let cpu_x = (STAGE_W - 40.0 - bar_w) as f64;
        cr.set_source_rgb(0.4, 0.1, 0.1);
        cr.rectangle(cpu_x, 25.0, bar_w as f64, bar_h as f64);
        let _ = cr.fill();

        cr.set_source_rgb(hp_r, hp_g, hp_b);
        let cpu_w = bar_w * (self.cpu.hp as f32 / 100.0);
        cr.rectangle(cpu_x, 25.0, cpu_w as f64, bar_h as f64);
        let _ = cr.fill();

        cr.set_source_rgb(1.0, 1.0, 1.0);
        cr.rectangle(cpu_x, 25.0, bar_w as f64, bar_h as f64);
        let _ = cr.stroke();

        // Draw Fighters
        draw_fighter_character(cr, &self.p1);
        draw_fighter_character(cr, &self.cpu);

        // Draw Hadoken Fireballs
        let (fb_r, fb_g, fb_b) = rgb_of(PAL_LINK);
        for fb in self.fireballs.iter().filter(|f| f.active) {
            cr.set_source_rgba(fb_r, fb_g, fb_b, 0.85);
            cr.arc(fb.x as f64, fb.y as f64, 16.0, 0.0, 2.0 * PI);
            let _ = cr.fill();
            // Inner glowing core
            cr.set_source_rgb(1.0, 1.0, 1.0);
            cr.arc(fb.x as f64, fb.y as f64, 8.0, 0.0, 2.0 * PI);
            let _ = cr.fill();
        }

        let _ = cr.restore();
    }
}

impl FighterTab {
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

        let mut game = self.game.borrow_mut();
        let g = &mut *game;
        let is = |a: gdk::Key, b: gdk::Key| keyval == a || keyval == b;
        let p1 = &mut g.p1;
        let cpu = &mut g.cpu;
        if is(gdk::Key::Left, gdk::Key::h) {
            g.in_left = true;
        } else if is(gdk::Key::Right, gdk::Key::l) {
            g.in_right = true;
        } else if is(gdk::Key::Down, gdk::Key::j) {
            g.in_down = true;
        } else if is(gdk::Key::Up, gdk::Key::k) {
            if p1.y >= FLOOR_Y && p1.action != Action::Ko {
                p1.action = Action::Jump;
                p1.vy = -17.0;
            }
        } else if is(gdk::Key::a, gdk::Key::A) {
            // Punch
            if p1.action != Action::Ko && p1.action_timer == 0 {
                p1.do_attack(cpu, 8, 70.0, Action::Punch, 12);
            }
        } else if is(gdk::Key::s, gdk::Key::S) {
            // Kick
            if p1.action != Action::Ko && p1.action_timer == 0 {
                p1.do_attack(cpu, 14, 85.0, Action::Kick, 18);
            }
        } else if is(gdk::Key::d, gdk::Key::D) {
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
        } else if is(gdk::Key::w, gdk::Key::W) {
            // Shoryuken Dragon Uppercut!
            if p1.action != Action::Ko && p1.action_timer == 0 {
                p1.action = Action::Shoryuken;
                p1.action_timer = 25;
                p1.vy = -15.0;
                p1.y -= 10.0;
                p1.do_attack(cpu, 24, 75.0, Action::Shoryuken, 25);
            }
        } else if is(gdk::Key::p, gdk::Key::P) {
            g.paused = !g.paused;
        } else if is(gdk::Key::r, gdk::Key::R) {
            g.init_game();
        } else {
            return Proceed;
        }
        Stop
    }

    fn on_key_release(&self, keyval: gdk::Key) {
        let mut g = self.game.borrow_mut();
        let is = |a: gdk::Key, b: gdk::Key| keyval == a || keyval == b;

        if is(gdk::Key::Left, gdk::Key::h) {
            g.in_left = false;
        } else if is(gdk::Key::Right, gdk::Key::l) {
            g.in_right = false;
        } else if is(gdk::Key::Down, gdk::Key::j) {
            g.in_down = false;
        }
    }
}

fn header_button(label: &str, tab: &Weak<FighterTab>, f: fn(&mut FighterGame)) -> gtk::Button {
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

/// The Street Fighter tab (a floating widget); `app` is the application's
/// data (or NULL), alive as long as the tab
pub fn game_fighter_create_tab(app: App) -> gtk::Widget {
    let mut game = FighterGame {
        paused: false,
        match_over: false,
        round_num: 0,
        match_timer: 0,
        round_state_timer: 0,
        announcement: "",
        p1: Fighter::default(),
        cpu: Fighter::default(),
        fireballs: [Fireball::default(); 2],
        in_left: false,
        in_right: false,
        in_down: false,
    };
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

    let title = gtk::Label::new(Some("<b>STREET FIGHTER</b>"));
    title.set_use_markup(true);
    header.append(&title);

    let round_label = gtk::Label::new(Some("Round 1   Timer: 99   Rounds: 0 - 0"));
    header.append(&round_label);

    let info_label = gtk::Label::new(Some("FIGHT!"));
    info_label.set_hexpand(true);
    header.append(&info_label);

    // Drawing area
    let area = gtk::DrawingArea::new();
    area.set_vexpand(true);
    area.set_hexpand(true);
    area.set_focusable(true);

    let tab = Rc::new(FighterTab {
        app,
        area: area.clone(),
        info_label,
        round_label,
        timer: RefCell::new(None),
        game: RefCell::new(game),
    });
    let weak = Rc::downgrade(&tab);

    header.append(&header_button("Pause (P)", &weak, |g| g.paused = !g.paused));
    header.append(&header_button("Rematch (R)", &weak, FighterGame::init_game));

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
        "← / →: Move/Block  |  ↑: Jump  |  ↓: Crouch  |  A: Punch  |  S: Kick  |  D: Hadoken  |  W: Shoryuken  |  R: Rematch",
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
    set_rust_data(&bx, "fighter-data", tab);
    crate::widgets::focus_route::set_page_focus(&bx, &area);

    bx.upcast()
}
