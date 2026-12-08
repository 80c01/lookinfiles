//! Tetris game for LookinFiles (src/games/game_tetris.h): the board, the
//! falling piece with its ghost, the next and held pieces, drawn in a
//! drawing area; a 500 ms tick while the tab is shown.
//!
//! Written on the C API of GTK, as the C was. The pieces come from rand(),
//! as in C.

use crate::core::app_events::{app_emit, APP_EVENT_CLOSE_TAB};
use crate::core::app_types::AppData;
use crate::theme::palette::{palette_rgb, PAL_ACCENT, PAL_BG_BLOCK, PAL_BG_VIEW, PAL_BORDER_STRONG, PAL_FG_MUTED,
                            PAL_ICON_GREEN, PAL_ICON_ORANGE, PAL_ICON_PURPLE, PAL_ICON_RED, PAL_ICON_YELLOW, PAL_LINK,
                            PAL_RULE};
use gtk4::cairo::ffi as cairo;
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_int, c_uint, c_void, CStr, CString};

type Widget = gtk::GtkWidget;
type Gboolean = glib::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

const TET_COLS: usize = 10;
const TET_ROWS: usize = 20;

struct TetrisGame {
    app: *mut AppData,
    drawing_area: *mut Widget,
    score_label: *mut Widget,
    status_label: *mut Widget,
    timer_id: c_uint,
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

fn crand() -> i32 {
    // SAFETY: rand() of the C library, as the C called it
    unsafe { libc::rand() }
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

unsafe fn set_label(label: *mut Widget, text: &str) {
    let text = CString::new(text).unwrap_or_default();
    gtk::gtk_label_set_text(label.cast(), text.as_ptr());
}

unsafe extern "C" fn tet_tick(user_data: *mut c_void) -> Gboolean {
    if user_data.is_null() {
        return glib::G_SOURCE_CONTINUE;
    }
    let g = &mut *(user_data as *mut TetrisGame);
    if g.paused || g.game_over {
        return glib::G_SOURCE_CONTINUE;
    }
    // Wait while the tab is not shown (another tab or workspace)
    if gtk::gtk_widget_get_mapped(g.drawing_area) == FALSE {
        return glib::G_SOURCE_CONTINUE;
    }

    if g.fits(g.piece_type, g.piece_rot, g.piece_x, g.piece_y + 1) {
        g.piece_y += 1;
    } else {
        g.lock_piece();
    }

    // Update labels
    set_label(g.score_label,
              &format!("Score: {}   High: {}   Lines: {}   Level: {}", g.score, g.high_score, g.lines, g.level));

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

unsafe fn tet_draw_block(cr: *mut cairo::cairo_t, x: f32, y: f32, size: f32, role: usize, ghost: bool) {
    let (mut r, mut g, mut b) = (0.0, 0.0, 0.0);
    palette_rgb(role as c_int, &mut r, &mut g, &mut b);
    if ghost {
        cairo::cairo_set_source_rgba(cr, r, g, b, 0.35);
        cairo::cairo_rectangle(cr, (x + 2.0) as f64, (y + 2.0) as f64, (size - 4.0) as f64, (size - 4.0) as f64);
        cairo::cairo_set_line_width(cr, 1.5);
        cairo::cairo_stroke(cr);
    } else {
        // Beveled block
        cairo::cairo_set_source_rgb(cr, r, g, b);
        cairo::cairo_rectangle(cr, (x + 1.0) as f64, (y + 1.0) as f64, (size - 2.0) as f64, (size - 2.0) as f64);
        cairo::cairo_fill(cr);

        // Highlight
        cairo::cairo_set_source_rgba(cr, 1.0, 1.0, 1.0, 0.3);
        cairo::cairo_move_to(cr, (x + 1.0) as f64, (y + size - 1.0) as f64);
        cairo::cairo_line_to(cr, (x + 1.0) as f64, (y + 1.0) as f64);
        cairo::cairo_line_to(cr, (x + size - 1.0) as f64, (y + 1.0) as f64);
        cairo::cairo_line_to(cr, (x + size - 3.0) as f64, (y + 3.0) as f64);
        cairo::cairo_line_to(cr, (x + 3.0) as f64, (y + 3.0) as f64);
        cairo::cairo_line_to(cr, (x + 3.0) as f64, (y + size - 3.0) as f64);
        cairo::cairo_close_path(cr);
        cairo::cairo_fill(cr);
    }
}

unsafe fn rgb_of(role: usize) -> (f64, f64, f64) {
    let (mut r, mut g, mut b) = (0.0, 0.0, 0.0);
    palette_rgb(role as c_int, &mut r, &mut g, &mut b);
    (r, g, b)
}

/// A piece shown in a side box (next, hold), its first rotation at 3/4 size
unsafe fn draw_side_piece(cr: *mut cairo::cairo_t, piece: i32, bx: f32, by: f32, block: f32) {
    for r in 0..4 {
        for c in 0..4 {
            if shape(piece, 0, r, c) {
                tet_draw_block(cr, bx + (c as f32 + 0.5) * block * 0.75, by + (r as f32 + 0.5) * block * 0.75,
                               block * 0.75, tet_color_role(piece), false);
            }
        }
    }
}

unsafe extern "C" fn tet_draw_func(_area: *mut gtk::GtkDrawingArea, cr: *mut cairo::cairo_t, width: c_int, height: c_int,
                                   user_data: *mut c_void) {
    if user_data.is_null() {
        return;
    }
    let g = &*(user_data as *const TetrisGame);

    let (bg_r, bg_g, bg_b) = rgb_of(PAL_BG_VIEW);
    cairo::cairo_set_source_rgb(cr, bg_r, bg_g, bg_b);
    cairo::cairo_paint(cr);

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
    cairo::cairo_set_source_rgb(cr, block_r, block_g, block_b);
    cairo::cairo_rectangle(cr, ox as f64, oy as f64, board_w as f64, board_h as f64);
    cairo::cairo_fill(cr);

    let (border_r, border_g, border_b) = rgb_of(PAL_BORDER_STRONG);
    cairo::cairo_set_source_rgb(cr, border_r, border_g, border_b);
    cairo::cairo_rectangle(cr, ox as f64, oy as f64, board_w as f64, board_h as f64);
    cairo::cairo_set_line_width(cr, 2.0);
    cairo::cairo_stroke(cr);

    // Grid lines
    let (rule_r, rule_g, rule_b) = rgb_of(PAL_RULE);
    cairo::cairo_set_source_rgba(cr, rule_r, rule_g, rule_b, 0.4);
    cairo::cairo_set_line_width(cr, 0.5);
    for c in 1..TET_COLS {
        cairo::cairo_move_to(cr, (ox + c as f32 * block) as f64, oy as f64);
        cairo::cairo_line_to(cr, (ox + c as f32 * block) as f64, (oy + board_h) as f64);
    }
    for r in 1..TET_ROWS {
        cairo::cairo_move_to(cr, ox as f64, (oy + r as f32 * block) as f64);
        cairo::cairo_line_to(cr, (ox + board_w) as f64, (oy + r as f32 * block) as f64);
    }
    cairo::cairo_stroke(cr);

    // Locked blocks
    for r in 0..TET_ROWS {
        for c in 0..TET_COLS {
            let piece = g.board[r][c];
            if piece > 0 {
                tet_draw_block(cr, ox + c as f32 * block, oy + r as f32 * block, block, tet_color_role(piece), false);
            }
        }
    }

    if !g.game_over && g.piece_type > 0 {
        // Ghost piece
        let gy = g.ghost_y();
        for r in 0..4 {
            for c in 0..4 {
                if shape(g.piece_type, g.piece_rot, r, c) {
                    tet_draw_block(cr, ox + (g.piece_x + c as i32) as f32 * block, oy + (gy + r as i32) as f32 * block,
                                   block, tet_color_role(g.piece_type), true);
                }
            }
        }

        // Active falling piece
        for r in 0..4 {
            for c in 0..4 {
                if shape(g.piece_type, g.piece_rot, r, c) {
                    tet_draw_block(cr, ox + (g.piece_x + c as i32) as f32 * block,
                                   oy + (g.piece_y + r as i32) as f32 * block, block, tet_color_role(g.piece_type),
                                   false);
                }
            }
        }
    }

    // Next piece box (Right side)
    let side_box_size = block * 4.0;
    let next_x = ox + board_w + block;
    let next_y = oy + block;
    cairo::cairo_set_source_rgb(cr, block_r, block_g, block_b);
    cairo::cairo_rectangle(cr, next_x as f64, next_y as f64, side_box_size as f64, side_box_size as f64);
    cairo::cairo_fill(cr);
    cairo::cairo_set_source_rgb(cr, border_r, border_g, border_b);
    cairo::cairo_rectangle(cr, next_x as f64, next_y as f64, side_box_size as f64, side_box_size as f64);
    cairo::cairo_stroke(cr);

    if g.next_piece > 0 {
        draw_side_piece(cr, g.next_piece, next_x, next_y, block);
    }

    // Hold piece box (Left side)
    let hold_x = ox - side_box_size - block;
    let hold_y = oy + block;
    if hold_x >= 4.0 {
        cairo::cairo_set_source_rgb(cr, block_r, block_g, block_b);
        cairo::cairo_rectangle(cr, hold_x as f64, hold_y as f64, side_box_size as f64, side_box_size as f64);
        cairo::cairo_fill(cr);
        cairo::cairo_set_source_rgb(cr, border_r, border_g, border_b);
        cairo::cairo_rectangle(cr, hold_x as f64, hold_y as f64, side_box_size as f64, side_box_size as f64);
        cairo::cairo_stroke(cr);

        if g.hold_piece > 0 {
            draw_side_piece(cr, g.hold_piece, hold_x, hold_y, block);
        }
    }
}

const fn key(k: c_int) -> c_uint {
    k as c_uint
}

unsafe extern "C" fn on_tet_key_press(_controller: *mut gtk::GtkEventControllerKey, keyval: c_uint, _keycode: c_uint,
                                      state: gdk::GdkModifierType, data: *mut c_void) -> Gboolean {
    if data.is_null() {
        return FALSE;
    }
    let g = &mut *(data as *mut TetrisGame);

    if state & gdk::GDK_CONTROL_MASK != 0 && (keyval == key(gdk::GDK_KEY_q) || keyval == key(gdk::GDK_KEY_Q)) {
        return FALSE; // Never swallow Ctrl+Q
    }

    if state & gdk::GDK_CONTROL_MASK != 0 && (keyval == key(gdk::GDK_KEY_w) || keyval == key(gdk::GDK_KEY_W)) {
        app_emit(g.app, APP_EVENT_CLOSE_TAB);
        return TRUE;
    }

    let is = |keys: &[c_int]| keys.iter().any(|&k| keyval == key(k));
    let playing = !g.paused && !g.game_over;
    if is(&[gdk::GDK_KEY_Left, gdk::GDK_KEY_h, gdk::GDK_KEY_a, gdk::GDK_KEY_A]) {
        if playing && g.fits(g.piece_type, g.piece_rot, g.piece_x - 1, g.piece_y) {
            g.piece_x -= 1;
            gtk::gtk_widget_queue_draw(g.drawing_area);
        }
        TRUE
    } else if is(&[gdk::GDK_KEY_Right, gdk::GDK_KEY_l, gdk::GDK_KEY_d, gdk::GDK_KEY_D]) {
        if playing && g.fits(g.piece_type, g.piece_rot, g.piece_x + 1, g.piece_y) {
            g.piece_x += 1;
            gtk::gtk_widget_queue_draw(g.drawing_area);
        }
        TRUE
    } else if is(&[gdk::GDK_KEY_Up, gdk::GDK_KEY_k, gdk::GDK_KEY_w, gdk::GDK_KEY_W]) {
        if playing {
            let new_rot = (g.piece_rot + 1) % 4;
            // Try wall kicks: 0, -1, +1, -2, +2
            for kick in [0, -1, 1, -2, 2] {
                if g.fits(g.piece_type, new_rot, g.piece_x + kick, g.piece_y) {
                    g.piece_rot = new_rot;
                    g.piece_x += kick;
                    gtk::gtk_widget_queue_draw(g.drawing_area);
                    break;
                }
            }
        }
        TRUE
    } else if is(&[gdk::GDK_KEY_Down, gdk::GDK_KEY_j, gdk::GDK_KEY_s, gdk::GDK_KEY_S]) {
        if playing && g.fits(g.piece_type, g.piece_rot, g.piece_x, g.piece_y + 1) {
            g.piece_y += 1;
            g.score += 1;
            gtk::gtk_widget_queue_draw(g.drawing_area);
        }
        TRUE
    } else if keyval == key(gdk::GDK_KEY_space) {
        if playing {
            let gy = g.ghost_y();
            g.score += (gy - g.piece_y) * 2;
            g.piece_y = gy;
            g.lock_piece();
            gtk::gtk_widget_queue_draw(g.drawing_area);
        }
        TRUE
    } else if is(&[gdk::GDK_KEY_c, gdk::GDK_KEY_C, gdk::GDK_KEY_Shift_L, gdk::GDK_KEY_Shift_R]) {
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
            gtk::gtk_widget_queue_draw(g.drawing_area);
        }
        TRUE
    } else if is(&[gdk::GDK_KEY_p, gdk::GDK_KEY_P]) {
        g.paused = !g.paused;
        TRUE
    } else if is(&[gdk::GDK_KEY_r, gdk::GDK_KEY_R]) {
        g.init_game();
        TRUE
    } else {
        FALSE
    }
}

unsafe extern "C" fn on_tet_destroy(data: *mut c_void) {
    if data.is_null() {
        return;
    }
    let g = Box::from_raw(data as *mut TetrisGame);
    if g.timer_id > 0 {
        glib::g_source_remove(g.timer_id);
    }
}

unsafe extern "C" fn on_tet_restart_clicked(_btn: *mut gtk::GtkButton, data: *mut c_void) {
    if data.is_null() {
        return;
    }
    let g = &mut *(data as *mut TetrisGame);
    g.init_game();
    gtk::gtk_widget_grab_focus(g.drawing_area);
}

unsafe extern "C" fn on_tet_pause_clicked(_btn: *mut gtk::GtkButton, data: *mut c_void) {
    if data.is_null() {
        return;
    }
    let g = &mut *(data as *mut TetrisGame);
    g.paused = !g.paused;
    gtk::gtk_widget_grab_focus(g.drawing_area);
}

type ClickedHandler = unsafe extern "C" fn(*mut gtk::GtkButton, *mut c_void);
type KeyHandler =
    unsafe extern "C" fn(*mut gtk::GtkEventControllerKey, c_uint, c_uint, gdk::GdkModifierType, *mut c_void) -> Gboolean;

unsafe fn connect(object: *mut c_void, signal: &CStr, handler: unsafe extern "C" fn(), data: *mut c_void) {
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None, 0);
}

unsafe fn header_button(label: &CStr, handler: ClickedHandler, g: *mut TetrisGame) -> *mut Widget {
    let btn = gtk::gtk_button_new_with_label(label.as_ptr());
    gtk::gtk_widget_set_focusable(btn, FALSE);
    connect(btn.cast(), c"clicked", std::mem::transmute::<ClickedHandler, unsafe extern "C" fn()>(handler), g.cast());
    btn
}

/// The Tetris tab
///
/// # Safety
/// `app` is the application's data (or NULL), alive as long as the tab.
#[no_mangle]
pub unsafe extern "C" fn game_tetris_create_tab(app: *mut AppData) -> *mut Widget {
    let g = Box::into_raw(Box::new(TetrisGame { app, drawing_area: std::ptr::null_mut(), score_label: std::ptr::null_mut(),
                                                status_label: std::ptr::null_mut(), timer_id: 0, paused: false,
                                                game_over: false, score: 0, high_score: 5000, lines: 0, level: 0,
                                                board: [[0; TET_COLS]; TET_ROWS], piece_type: 0, piece_rot: 0,
                                                piece_x: 0, piece_y: 0, next_piece: 0, hold_piece: 0, can_hold: false }));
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

    let title = gtk::gtk_label_new(c"<b>TETRIS</b>".as_ptr());
    gtk::gtk_label_set_use_markup(title.cast(), TRUE);
    gtk::gtk_box_append(header.cast(), title);

    (*g).score_label = gtk::gtk_label_new(c"Score: 0   High: 5000   Lines: 0   Level: 1".as_ptr());
    gtk::gtk_box_append(header.cast(), (*g).score_label);

    (*g).status_label = gtk::gtk_label_new(c"".as_ptr());
    gtk::gtk_widget_set_hexpand((*g).status_label, TRUE);
    gtk::gtk_box_append(header.cast(), (*g).status_label);

    gtk::gtk_box_append(header.cast(), header_button(c"Pause (P)", on_tet_pause_clicked, g));
    gtk::gtk_box_append(header.cast(), header_button(c"Restart (R)", on_tet_restart_clicked, g));

    gtk::gtk_box_append(bx.cast(), header);

    // Drawing area
    let area = gtk::gtk_drawing_area_new();
    (*g).drawing_area = area;
    gtk::gtk_widget_set_vexpand(area, TRUE);
    gtk::gtk_widget_set_hexpand(area, TRUE);
    gtk::gtk_widget_set_focusable(area, TRUE);
    gtk::gtk_drawing_area_set_draw_func(area.cast(), Some(tet_draw_func), g.cast(), None);

    let key_ctrl = gtk::gtk_event_controller_key_new();
    connect(key_ctrl.cast(), c"key-pressed",
            std::mem::transmute::<KeyHandler, unsafe extern "C" fn()>(on_tet_key_press), g.cast());
    gtk::gtk_widget_add_controller(area, key_ctrl);

    gtk::gtk_box_append(bx.cast(), area);

    // Footer controls
    let footer = gtk::gtk_label_new(
        c"← / →: Move  |  ↑: Rotate  |  ↓: Soft Drop  |  Space: Hard Drop  |  C/Shift: Hold  |  P: Pause  |  R: Restart"
            .as_ptr(),
    );
    gtk::gtk_widget_set_margin_bottom(footer, 6);
    gtk::gtk_box_append(bx.cast(), footer);

    (*g).timer_id = glib::g_timeout_add(500, Some(tet_tick), g.cast());
    gobject::g_object_set_data_full(bx.cast(), c"tetris-data".as_ptr(), g.cast(), Some(on_tet_destroy));
    gobject::g_object_set_data(bx.cast(), c"game-focus-widget".as_ptr(), area.cast());

    bx
}
