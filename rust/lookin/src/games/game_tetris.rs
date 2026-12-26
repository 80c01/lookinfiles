//! Tetris game for LookinFiles (games/game_tetris.rs): the board, the
//! falling piece with its ghost, the next and held pieces, drawn in a
//! drawing area; a 500 ms tick while the tab is shown.
//!
//! The pieces come from the sequence of rand() (game_rand).

#![forbid(unsafe_code)]

use crate::core::app_events::app_emit;
use crate::core::app_events::AppEvent;
use crate::core::app_types::App;
use crate::games::game_rand::game_rand;
use crate::gtk_glue::set_rust_data;
use crate::theme::palette::{
    palette_rgb, PAL_ACCENT, PAL_BG_BLOCK, PAL_BG_VIEW, PAL_BORDER_STRONG, PAL_FG_MUTED, PAL_ICON_GREEN,
    PAL_ICON_ORANGE, PAL_ICON_PURPLE, PAL_ICON_RED, PAL_ICON_YELLOW, PAL_LINK, PAL_RULE,
};
use gtk4 as gtk;
use gtk4::cairo;
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::RefCell;
use std::rc::{Rc, Weak};

const TET_COLS: usize = 10;
const TET_ROWS: usize = 20;

struct TetrisGame {
    paused: bool,
    game_over: bool,
    score: i32,
    high_score: i32,
    lines: i32,
    level: i32,

    // Board: 0 = empty, 1..7 = piece color index
    board: [[i32; TET_COLS]; TET_ROWS],

    // Active piece
    piece_type: i32, // 1..7
    piece_rot: i32,  // 0..3
    piece_x: i32,
    piece_y: i32,

    // Next & Hold
    next_piece: i32,
    hold_piece: i32,
    can_hold: bool,
}

/// 7 standard Tetrominoes (4x4 rotation matrices, 1..7)
#[rustfmt::skip]
static TET_SHAPES: [[[[u8; 4]; 4]; 4]; 7] = [
    // 1: I
    [
        [[0,0,0,0],[1,1,1,1],[0,0,0,0],[0,0,0,0]],
        [[0,0,1,0],[0,0,1,0],[0,0,1,0],[0,0,1,0]],
        [[0,0,0,0],[0,0,0,0],[1,1,1,1],[0,0,0,0]],
        [[0,1,0,0],[0,1,0,0],[0,1,0,0],[0,1,0,0]],
    ],
    // 2: J
    [
        [[2,0,0,0],[2,2,2,0],[0,0,0,0],[0,0,0,0]],
        [[0,2,2,0],[0,2,0,0],[0,2,0,0],[0,0,0,0]],
        [[0,0,0,0],[2,2,2,0],[0,0,2,0],[0,0,0,0]],
        [[0,2,0,0],[0,2,0,0],[2,2,0,0],[0,0,0,0]],
    ],
    // 3: L
    [
        [[0,0,3,0],[3,3,3,0],[0,0,0,0],[0,0,0,0]],
        [[0,3,0,0],[0,3,0,0],[0,3,3,0],[0,0,0,0]],
        [[0,0,0,0],[3,3,3,0],[3,0,0,0],[0,0,0,0]],
        [[3,3,0,0],[0,3,0,0],[0,3,0,0],[0,0,0,0]],
    ],
    // 4: O
    [
        [[0,4,4,0],[0,4,4,0],[0,0,0,0],[0,0,0,0]],
        [[0,4,4,0],[0,4,4,0],[0,0,0,0],[0,0,0,0]],
        [[0,4,4,0],[0,4,4,0],[0,0,0,0],[0,0,0,0]],
        [[0,4,4,0],[0,4,4,0],[0,0,0,0],[0,0,0,0]],
    ],
    // 5: S
    [
        [[0,5,5,0],[5,5,0,0],[0,0,0,0],[0,0,0,0]],
        [[0,5,0,0],[0,5,5,0],[0,0,5,0],[0,0,0,0]],
        [[0,0,0,0],[0,5,5,0],[5,5,0,0],[0,0,0,0]],
        [[5,0,0,0],[5,5,0,0],[0,5,0,0],[0,0,0,0]],
    ],
    // 6: T
    [
        [[0,6,0,0],[6,6,6,0],[0,0,0,0],[0,0,0,0]],
        [[0,6,0,0],[0,6,6,0],[0,6,0,0],[0,0,0,0]],
        [[0,0,0,0],[6,6,6,0],[0,6,0,0],[0,0,0,0]],
        [[0,6,0,0],[6,6,0,0],[0,6,0,0],[0,0,0,0]],
    ],
    // 7: Z
    [
        [[7,7,0,0],[0,7,7,0],[0,0,0,0],[0,0,0,0]],
        [[0,0,7,0],[0,7,7,0],[0,7,0,0],[0,0,0,0]],
        [[0,0,0,0],[7,7,0,0],[0,7,7,0],[0,0,0,0]],
        [[0,7,0,0],[7,7,0,0],[7,0,0,0],[0,0,0,0]],
    ],
];

fn shape(piece: i32, rot: i32, r: usize, c: usize) -> bool {
    TET_SHAPES[(piece - 1) as usize][rot as usize][r][c] != 0
}

fn tet_color_role(piece: i32) -> usize {
    match piece {
        1 => PAL_LINK,        // I: Cyan
        2 => PAL_ACCENT,      // J: Blue
        3 => PAL_ICON_ORANGE, // L: Orange
        4 => PAL_ICON_YELLOW, // O: Yellow
        5 => PAL_ICON_GREEN,  // S: Green
        6 => PAL_ICON_PURPLE, // T: Purple
        7 => PAL_ICON_RED,    // Z: Red
        _ => PAL_FG_MUTED,
    }
}

/// rand() of the C library (its sequence)
fn crand() -> i32 {
    game_rand()
}

impl TetrisGame {
    fn fits(&self, piece: i32, rot: i32, px: i32, py: i32) -> bool {
        if !(1..=7).contains(&piece) {
            return false;
        }
        for r in 0..4 {
            for c in 0..4 {
                if shape(piece, rot, r, c) {
                    let bx = px + c as i32;
                    let by = py + r as i32;
                    if bx < 0 || bx >= TET_COLS as i32 || by >= TET_ROWS as i32 {
                        return false;
                    }
                    if by >= 0 && self.board[by as usize][bx as usize] != 0 {
                        return false;
                    }
                }
            }
        }
        true
    }

    fn spawn_piece(&mut self) {
        self.piece_type = self.next_piece;
        self.next_piece = 1 + (crand() % 7);
        self.piece_rot = 0;
        self.piece_x = (TET_COLS as i32 - 4) / 2;
        self.piece_y = 0;
        self.can_hold = true;

        if !self.fits(self.piece_type, self.piece_rot, self.piece_x, self.piece_y) {
            self.game_over = true;
        }
    }

    fn init_game(&mut self) {
        self.board = [[0; TET_COLS]; TET_ROWS];
        self.score = 0;
        self.lines = 0;
        self.level = 1;
        self.game_over = false;
        self.paused = false;
        self.hold_piece = 0;
        self.can_hold = true;
        self.next_piece = 1 + (crand() % 7);
        self.spawn_piece();
    }

    fn lock_piece(&mut self) {
        for r in 0..4 {
            for c in 0..4 {
                if shape(self.piece_type, self.piece_rot, r, c) {
                    let bx = self.piece_x + c as i32;
                    let by = self.piece_y + r as i32;
                    if bx >= 0 && bx < TET_COLS as i32 && by >= 0 && by < TET_ROWS as i32 {
                        self.board[by as usize][bx as usize] = self.piece_type;
                    }
                }
            }
        }

        // Check cleared lines
        let mut lines_cleared = 0usize;
        let mut r = TET_ROWS as i32 - 1;
        while r >= 0 {
            let full = self.board[r as usize].iter().all(|&v| v != 0);
            if full {
                lines_cleared += 1;
                for kr in (1..=r as usize).rev() {
                    self.board[kr] = self.board[kr - 1];
                }
                self.board[0] = [0; TET_COLS];
                r += 1; // check same row again
            }
            r -= 1;
        }

        if lines_cleared > 0 {
            const BASE_PTS: [i32; 5] = [0, 100, 300, 500, 800];
            self.score += BASE_PTS[lines_cleared] * self.level;
            self.lines += lines_cleared as i32;
            self.level = 1 + (self.lines / 10);
        }

        if self.score > self.high_score {
            self.high_score = self.score;
        }
        self.spawn_piece();
    }

    fn ghost_y(&self) -> i32 {
        let mut gy = self.piece_y;
        while self.fits(self.piece_type, self.piece_rot, self.piece_x, gy + 1) {
            gy += 1;
        }
        gy
    }
}

/// The tab: its widgets, its timer and the game
struct TetrisTab {
    app: App,
    area: gtk::DrawingArea,
    score_label: gtk::Label,
    status_label: gtk::Label,
    timer: RefCell<Option<glib::SourceId>>,
    game: RefCell<TetrisGame>,
}

impl Drop for TetrisTab {
    fn drop(&mut self) {
        if let Some(timer) = self.timer.take() {
            timer.remove();
        }
    }
}

impl TetrisTab {
    fn tick(&self) {
        let mut g = self.game.borrow_mut();
        if g.paused || g.game_over {
            return;
        }
        // Wait while the tab is not shown (another tab or workspace)
        if !self.area.is_mapped() {
            return;
        }

        if g.fits(g.piece_type, g.piece_rot, g.piece_x, g.piece_y + 1) {
            g.piece_y += 1;
        } else {
            g.lock_piece();
        }

        // Update labels
        self.score_label.set_text(&format!(
            "Score: {}   High: {}   Lines: {}   Level: {}",
            g.score, g.high_score, g.lines, g.level
        ));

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

fn tet_draw_block(cr: &cairo::Context, x: f32, y: f32, size: f32, role: usize, ghost: bool) {
    let (r, g, b) = palette_rgb(role as i32);
    if ghost {
        cr.set_source_rgba(r, g, b, 0.35);
        cr.rectangle((x + 2.0) as f64, (y + 2.0) as f64, (size - 4.0) as f64, (size - 4.0) as f64);
        cr.set_line_width(1.5);
        let _ = cr.stroke();
    } else {
        // Beveled block
        cr.set_source_rgb(r, g, b);
        cr.rectangle((x + 1.0) as f64, (y + 1.0) as f64, (size - 2.0) as f64, (size - 2.0) as f64);
        let _ = cr.fill();

        // Highlight
        cr.set_source_rgba(1.0, 1.0, 1.0, 0.3);
        cr.move_to((x + 1.0) as f64, (y + size - 1.0) as f64);
        cr.line_to((x + 1.0) as f64, (y + 1.0) as f64);
        cr.line_to((x + size - 1.0) as f64, (y + 1.0) as f64);
        cr.line_to((x + size - 3.0) as f64, (y + 3.0) as f64);
        cr.line_to((x + 3.0) as f64, (y + 3.0) as f64);
        cr.line_to((x + 3.0) as f64, (y + size - 3.0) as f64);
        cr.close_path();
        let _ = cr.fill();
    }
}

fn rgb_of(role: usize) -> (f64, f64, f64) {
    let (r, g, b) = palette_rgb(role as i32);
    (r, g, b)
}

/// A piece shown in a side box (next, hold), its first rotation at 3/4 size
fn draw_side_piece(cr: &cairo::Context, piece: i32, bx: f32, by: f32, block: f32) {
    for r in 0..4 {
        for c in 0..4 {
            if shape(piece, 0, r, c) {
                tet_draw_block(
                    cr,
                    bx + (c as f32 + 0.5) * block * 0.75,
                    by + (r as f32 + 0.5) * block * 0.75,
                    block * 0.75,
                    tet_color_role(piece),
                    false,
                );
            }
        }
    }
}

impl TetrisGame {
    fn draw(&self, cr: &cairo::Context, width: i32, height: i32) {
        let (bg_r, bg_g, bg_b) = rgb_of(PAL_BG_VIEW);
        cr.set_source_rgb(bg_r, bg_g, bg_b);
        let _ = cr.paint();

        let mut block = height as f32 / (TET_ROWS + 2) as f32;
        if block * (TET_COLS + 10) as f32 > width as f32 {
            block = width as f32 / (TET_COLS + 10) as f32;
        }

        let board_w = block * TET_COLS as f32;
        let board_h = block * TET_ROWS as f32;
        let ox = (width as f32 - board_w) * 0.5;
        let oy = (height as f32 - board_h) * 0.5;

        // Draw Board Background & Grid
        let (block_r, block_g, block_b) = rgb_of(PAL_BG_BLOCK);
        cr.set_source_rgb(block_r, block_g, block_b);
        cr.rectangle(ox as f64, oy as f64, board_w as f64, board_h as f64);
        let _ = cr.fill();

        let (border_r, border_g, border_b) = rgb_of(PAL_BORDER_STRONG);
        cr.set_source_rgb(border_r, border_g, border_b);
        cr.rectangle(ox as f64, oy as f64, board_w as f64, board_h as f64);
        cr.set_line_width(2.0);
        let _ = cr.stroke();

        // Grid lines
        let (rule_r, rule_g, rule_b) = rgb_of(PAL_RULE);
        cr.set_source_rgba(rule_r, rule_g, rule_b, 0.4);
        cr.set_line_width(0.5);
        for c in 1..TET_COLS {
            cr.move_to((ox + c as f32 * block) as f64, oy as f64);
            cr.line_to((ox + c as f32 * block) as f64, (oy + board_h) as f64);
        }
        for r in 1..TET_ROWS {
            cr.move_to(ox as f64, (oy + r as f32 * block) as f64);
            cr.line_to((ox + board_w) as f64, (oy + r as f32 * block) as f64);
        }
        let _ = cr.stroke();

        // Locked blocks
        for r in 0..TET_ROWS {
            for c in 0..TET_COLS {
                let piece = self.board[r][c];
                if piece > 0 {
                    tet_draw_block(
                        cr,
                        ox + c as f32 * block,
                        oy + r as f32 * block,
                        block,
                        tet_color_role(piece),
                        false,
                    );
                }
            }
        }

        if !self.game_over && self.piece_type > 0 {
            // Ghost piece
            let gy = self.ghost_y();
            for r in 0..4 {
                for c in 0..4 {
                    if shape(self.piece_type, self.piece_rot, r, c) {
                        tet_draw_block(
                            cr,
                            ox + (self.piece_x + c as i32) as f32 * block,
                            oy + (gy + r as i32) as f32 * block,
                            block,
                            tet_color_role(self.piece_type),
                            true,
                        );
                    }
                }
            }

            // Active falling piece
            for r in 0..4 {
                for c in 0..4 {
                    if shape(self.piece_type, self.piece_rot, r, c) {
                        tet_draw_block(
                            cr,
                            ox + (self.piece_x + c as i32) as f32 * block,
                            oy + (self.piece_y + r as i32) as f32 * block,
                            block,
                            tet_color_role(self.piece_type),
                            false,
                        );
                    }
                }
            }
        }

        // Next piece box (Right side)
        let side_box_size = block * 4.0;
        let next_x = ox + board_w + block;
        let next_y = oy + block;
        cr.set_source_rgb(block_r, block_g, block_b);
        cr.rectangle(next_x as f64, next_y as f64, side_box_size as f64, side_box_size as f64);
        let _ = cr.fill();
        cr.set_source_rgb(border_r, border_g, border_b);
        cr.rectangle(next_x as f64, next_y as f64, side_box_size as f64, side_box_size as f64);
        let _ = cr.stroke();

        if self.next_piece > 0 {
            draw_side_piece(cr, self.next_piece, next_x, next_y, block);
        }

        // Hold piece box (Left side)
        let hold_x = ox - side_box_size - block;
        let hold_y = oy + block;
        if hold_x >= 4.0 {
            cr.set_source_rgb(block_r, block_g, block_b);
            cr.rectangle(hold_x as f64, hold_y as f64, side_box_size as f64, side_box_size as f64);
            let _ = cr.fill();
            cr.set_source_rgb(border_r, border_g, border_b);
            cr.rectangle(hold_x as f64, hold_y as f64, side_box_size as f64, side_box_size as f64);
            let _ = cr.stroke();

            if self.hold_piece > 0 {
                draw_side_piece(cr, self.hold_piece, hold_x, hold_y, block);
            }
        }
    }
}

impl TetrisTab {
    fn on_key_press(&self, keyval: gdk::Key, state: gdk::ModifierType) -> glib::Propagation {
        use glib::Propagation::{Proceed, Stop};
        let ctrl = state.contains(gdk::ModifierType::CONTROL_MASK);
        if ctrl && (keyval == gdk::Key::q || keyval == gdk::Key::Q) {
            return Proceed; // Never swallow Ctrl+Q
        }

        if ctrl && (keyval == gdk::Key::w || keyval == gdk::Key::W) {
            app_emit(self.app, AppEvent::CloseTab);
            return Stop;
        }

        let mut game = self.game.borrow_mut();
        let g = &mut *game;
        let is = |keys: &[gdk::Key]| keys.contains(&keyval);
        let playing = !g.paused && !g.game_over;
        if is(&[gdk::Key::Left, gdk::Key::h, gdk::Key::a, gdk::Key::A]) {
            if playing && g.fits(g.piece_type, g.piece_rot, g.piece_x - 1, g.piece_y) {
                g.piece_x -= 1;
                self.area.queue_draw();
            }
            Stop
        } else if is(&[gdk::Key::Right, gdk::Key::l, gdk::Key::d, gdk::Key::D]) {
            if playing && g.fits(g.piece_type, g.piece_rot, g.piece_x + 1, g.piece_y) {
                g.piece_x += 1;
                self.area.queue_draw();
            }
            Stop
        } else if is(&[gdk::Key::Up, gdk::Key::k, gdk::Key::w, gdk::Key::W]) {
            if playing {
                let new_rot = (g.piece_rot + 1) % 4;
                // Try wall kicks: 0, -1, +1, -2, +2
                for kick in [0, -1, 1, -2, 2] {
                    if g.fits(g.piece_type, new_rot, g.piece_x + kick, g.piece_y) {
                        g.piece_rot = new_rot;
                        g.piece_x += kick;
                        self.area.queue_draw();
                        break;
                    }
                }
            }
            Stop
        } else if is(&[gdk::Key::Down, gdk::Key::j, gdk::Key::s, gdk::Key::S]) {
            if playing && g.fits(g.piece_type, g.piece_rot, g.piece_x, g.piece_y + 1) {
                g.piece_y += 1;
                g.score += 1;
                self.area.queue_draw();
            }
            Stop
        } else if keyval == gdk::Key::space {
            if playing {
                let gy = g.ghost_y();
                g.score += (gy - g.piece_y) * 2;
                g.piece_y = gy;
                g.lock_piece();
                self.area.queue_draw();
            }
            Stop
        } else if is(&[gdk::Key::c, gdk::Key::C, gdk::Key::Shift_L, gdk::Key::Shift_R]) {
            if playing && g.can_hold {
                if g.hold_piece == 0 {
                    g.hold_piece = g.piece_type;
                    g.spawn_piece();
                } else {
                    std::mem::swap(&mut g.piece_type, &mut g.hold_piece);
                    g.piece_rot = 0;
                    g.piece_x = (TET_COLS as i32 - 4) / 2;
                    g.piece_y = 0;
                }
                g.can_hold = false;
                self.area.queue_draw();
            }
            Stop
        } else if is(&[gdk::Key::p, gdk::Key::P]) {
            g.paused = !g.paused;
            Stop
        } else if is(&[gdk::Key::r, gdk::Key::R]) {
            g.init_game();
            Stop
        } else {
            Proceed
        }
    }
}

fn header_button(label: &str, tab: &Weak<TetrisTab>, f: fn(&mut TetrisGame)) -> gtk::Button {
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

/// The Tetris tab (a floating widget); `app` is the application's data (or
/// NULL), alive as long as the tab
pub fn game_tetris_create_tab(app: App) -> gtk::Widget {
    let mut game = TetrisGame {
        paused: false,
        game_over: false,
        score: 0,
        high_score: 5000,
        lines: 0,
        level: 0,
        board: [[0; TET_COLS]; TET_ROWS],
        piece_type: 0,
        piece_rot: 0,
        piece_x: 0,
        piece_y: 0,
        next_piece: 0,
        hold_piece: 0,
        can_hold: false,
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

    let title = gtk::Label::new(Some("<b>TETRIS</b>"));
    title.set_use_markup(true);
    header.append(&title);

    let score_label = gtk::Label::new(Some("Score: 0   High: 5000   Lines: 0   Level: 1"));
    header.append(&score_label);

    let status_label = gtk::Label::new(Some(""));
    status_label.set_hexpand(true);
    header.append(&status_label);

    // Drawing area
    let area = gtk::DrawingArea::new();
    area.set_vexpand(true);
    area.set_hexpand(true);
    area.set_focusable(true);

    let tab = Rc::new(TetrisTab {
        app,
        area: area.clone(),
        score_label,
        status_label,
        timer: RefCell::new(None),
        game: RefCell::new(game),
    });
    let weak = Rc::downgrade(&tab);

    header.append(&header_button("Pause (P)", &weak, |g| g.paused = !g.paused));
    header.append(&header_button("Restart (R)", &weak, TetrisGame::init_game));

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
    area.add_controller(key_ctrl);

    bx.append(&area);

    // Footer controls
    let footer = gtk::Label::new(Some(
        "← / →: Move  |  ↑: Rotate  |  ↓: Soft Drop  |  Space: Hard Drop  |  C/Shift: Hold  |  P: Pause  |  R: Restart",
    ));
    footer.set_margin_bottom(6);
    bx.append(&footer);

    // Removed with the tab (its Drop): the callback never stops it
    let timer = glib::timeout_add_local(std::time::Duration::from_millis(500), move || {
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
    set_rust_data(&bx, "tetris-data", tab);
    crate::widgets::focus_route::set_page_focus(&bx, &area);

    bx.upcast()
}
