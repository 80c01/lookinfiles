//! Chess game with a one-move AI for LookinFiles (games/game_chess.rs):
//! the board with its coordinates, legal moves (castling, en passant,
//! promotion to a queen), check, checkmate and stalemate, played with the
//! mouse or the keyboard cursor, against the AI (Black) or two players.
//!
//! Written on the C API of GTK, as the C was; the geometry in f32 as the
//! C's gfloat.

use crate::core::app_events::{app_emit, APP_EVENT_CLOSE_TAB};
use crate::core::app_types::AppData;
use crate::theme::fonts::fonts_family;
use crate::theme::palette::{palette_rgb, PAL_ACCENT, PAL_ACCENT_TEXT, PAL_ANSI_BLACK, PAL_ANSI_WHITE, PAL_BADGE_GREEN,
                            PAL_BG_RAISED, PAL_BG_VIEW, PAL_BORDER_STRONG, PAL_ERROR, PAL_FG_MUTED, PAL_FOCUS_RING};
use gtk4::cairo::ffi as cairo;
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use gtk4::pango::ffi as pango;
use std::f64::consts::PI;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};

type Widget = gtk::GtkWidget;
type Gboolean = glib::gboolean;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

use crate::theme::fonts::FONT_UI;

const PIECE_PAWN: i32 = 1;
const PIECE_KNIGHT: i32 = 2;
const PIECE_BISHOP: i32 = 3;
const PIECE_ROOK: i32 = 4;
const PIECE_QUEEN: i32 = 5;
const PIECE_KING: i32 = 6;

type Board = [[i32; 8]; 8];

#[derive(Clone, Copy)]
struct ChessMove {
    from_r: i32,
    from_c: i32,
    to_r: i32,
    to_c: i32,
}

struct ChessGame {
    app: *mut AppData,
    drawing_area: *mut Widget,
    status_label: *mut Widget,
    mode_btn: *mut Widget,

    // Board: positive = White, negative = Black
    board: Board,
    turn: i32, // +1 White, -1 Black
    vs_ai: bool,
    game_over: bool,

    // Castling rights
    w_castle_k: bool,
    w_castle_q: bool,
    b_castle_k: bool,
    b_castle_q: bool,
    ep_c: i32, // en passant target column (-1 if none)

    // Selection & cursor
    sel_r: i32,
    sel_c: i32,
    cur_r: i32,
    cur_c: i32,
    in_check: bool,
    message: &'static CStr,
}

#[rustfmt::skip]
const INITIAL_BOARD: Board = [
    [-4, -2, -3, -5, -6, -3, -2, -4],
    [-1, -1, -1, -1, -1, -1, -1, -1],
    [ 0,  0,  0,  0,  0,  0,  0,  0],
    [ 0,  0,  0,  0,  0,  0,  0,  0],
    [ 0,  0,  0,  0,  0,  0,  0,  0],
    [ 0,  0,  0,  0,  0,  0,  0,  0],
    [ 1,  1,  1,  1,  1,  1,  1,  1],
    [ 4,  2,  3,  5,  6,  3,  2,  4],
];

fn at(b: &Board, r: i32, c: i32) -> i32 {
    b[r as usize][c as usize]
}

/// The diagonal / orthogonal line of a sliding piece, NULL when it cannot
/// move that way
fn slide_step(piece: i32, dr: i32, dc: i32) -> Option<(i32, i32)> {
    let is_diag = dr.abs() == dc.abs() && dr != 0;
    let is_orth = (dr == 0 || dc == 0) && (dr != 0 || dc != 0);
    if (piece == PIECE_BISHOP && !is_diag) || (piece == PIECE_ROOK && !is_orth) || (piece == PIECE_QUEEN && !is_diag && !is_orth)
    {
        return None;
    }
    Some((dr.signum(), dc.signum()))
}

/// TRUE when the squares between (r, c) and the target, both excluded, are empty
fn path_clear(b: &Board, r: i32, c: i32, target_r: i32, target_c: i32, step: (i32, i32)) -> bool {
    let (mut curr_r, mut curr_c) = (r + step.0, c + step.1);
    while curr_r != target_r || curr_c != target_c {
        if at(b, curr_r, curr_c) != 0 {
            return false;
        }
        curr_r += step.0;
        curr_c += step.1;
    }
    true
}

/// TRUE if the square (target_r, target_c) is attacked by attacker_side
fn is_square_attacked(b: &Board, target_r: i32, target_c: i32, attacker_side: i32) -> bool {
    for r in 0..8 {
        for c in 0..8 {
            let p = at(b, r, c);
            if p * attacker_side <= 0 {
                continue;
            }
            let piece = p.abs();
            let dr = target_r - r;
            let dc = target_c - c;

            match piece {
                PIECE_PAWN => {
                    let forward = if attacker_side > 0 { -1 } else { 1 };
                    if dr == forward && dc.abs() == 1 {
                        return true;
                    }
                }
                PIECE_KNIGHT => {
                    if (dr.abs() == 1 && dc.abs() == 2) || (dr.abs() == 2 && dc.abs() == 1) {
                        return true;
                    }
                }
                PIECE_KING => {
                    if dr.abs() <= 1 && dc.abs() <= 1 {
                        return true;
                    }
                }
                PIECE_BISHOP | PIECE_ROOK | PIECE_QUEEN => {
                    if let Some(step) = slide_step(piece, dr, dc) {
                        if path_clear(b, r, c, target_r, target_c, step) {
                            return true;
                        }
                    }
                }
                _ => {}
            }
        }
    }
    false
}

fn is_in_check(b: &Board, side: i32) -> bool {
    // The side's king, looked for row by row (the C broke out of the inner
    // loop only: of two kings the last row's would count; there is one)
    let mut king = None;
    for r in 0..8 {
        if let Some(c) = (0..8).find(|&c| at(b, r, c) == side * PIECE_KING) {
            king = Some((r, c));
        }
    }
    match king {
        Some((kr, kc)) => is_square_attacked(b, kr, kc, -side),
        None => false,
    }
}

impl ChessGame {
    fn init_board(&mut self) {
        self.board = INITIAL_BOARD;
        self.turn = 1; // White starts
        self.w_castle_k = true;
        self.w_castle_q = true;
        self.b_castle_k = true;
        self.b_castle_q = true;
        self.ep_c = -1;
        self.sel_r = -1;
        self.sel_c = -1;
        self.cur_r = 6;
        self.cur_c = 4;
        self.in_check = false;
        self.game_over = false;
        self.message = c"White to move";
    }

    fn is_pseudo_legal_move(&self, fr: i32, fc: i32, tr: i32, tc: i32) -> bool {
        if fr == tr && fc == tc {
            return false;
        }
        if !(0..8).contains(&fr) || !(0..8).contains(&fc) || !(0..8).contains(&tr) || !(0..8).contains(&tc) {
            return false;
        }
        let b = &self.board;

        let p = at(b, fr, fc);
        if p * self.turn <= 0 {
            return false; // Not moving own piece
        }

        let dest = at(b, tr, tc);
        if dest * self.turn > 0 {
            return false; // Cannot capture own piece
        }

        let piece = p.abs();
        let dr = tr - fr;
        let dc = tc - fc;

        match piece {
            PIECE_PAWN => {
                let dir = if self.turn > 0 { -1 } else { 1 };
                let start_r = if self.turn > 0 { 6 } else { 1 };

                // Forward 1
                if dc == 0 && dr == dir && dest == 0 {
                    return true;
                }
                // Forward 2 from start
                if dc == 0 && fr == start_r && dr == 2 * dir && dest == 0 && at(b, fr + dir, fc) == 0 {
                    return true;
                }
                // Diagonal Capture
                if dc.abs() == 1 && dr == dir {
                    if dest * self.turn < 0 {
                        return true;
                    }
                    // En passant
                    if dest == 0 && tc == self.ep_c && fr == (if self.turn > 0 { 3 } else { 4 }) {
                        return true;
                    }
                }
                false
            }
            PIECE_KNIGHT => (dr.abs() == 1 && dc.abs() == 2) || (dr.abs() == 2 && dc.abs() == 1),
            PIECE_BISHOP | PIECE_ROOK | PIECE_QUEEN => match slide_step(piece, dr, dc) {
                Some(step) => path_clear(b, fr, fc, tr, tc, step),
                None => false,
            },
            PIECE_KING => {
                if dr.abs() <= 1 && dc.abs() <= 1 {
                    return true;
                }

                // Castling
                if dr == 0 && dc.abs() == 2 && !self.in_check {
                    if self.turn > 0 && fr == 7 && fc == 4 {
                        if dc == 2 && self.w_castle_k && b[7][5] == 0 && b[7][6] == 0 && !is_square_attacked(b, 7, 5, -1) {
                            return true;
                        }
                        if dc == -2
                            && self.w_castle_q
                            && b[7][3] == 0
                            && b[7][2] == 0
                            && b[7][1] == 0
                            && !is_square_attacked(b, 7, 3, -1)
                        {
                            return true;
                        }
                    } else if self.turn < 0 && fr == 0 && fc == 4 {
                        if dc == 2 && self.b_castle_k && b[0][5] == 0 && b[0][6] == 0 && !is_square_attacked(b, 0, 5, 1) {
                            return true;
                        }
                        if dc == -2
                            && self.b_castle_q
                            && b[0][3] == 0
                            && b[0][2] == 0
                            && b[0][1] == 0
                            && !is_square_attacked(b, 0, 3, 1)
                        {
                            return true;
                        }
                    }
                }
                false
            }
            _ => false,
        }
    }

    fn is_legal_move(&self, fr: i32, fc: i32, tr: i32, tc: i32) -> bool {
        if !self.is_pseudo_legal_move(fr, fc, tr, tc) {
            return false;
        }

        // Verify own King does not end in check
        let mut temp = self.board;
        temp[tr as usize][tc as usize] = temp[fr as usize][fc as usize];
        temp[fr as usize][fc as usize] = 0;

        // En passant capture removal
        if at(&self.board, fr, fc).abs() == PIECE_PAWN && tc == self.ep_c && (tr - fr).abs() == 1 && (tc - fc).abs() == 1 {
            temp[fr as usize][tc as usize] = 0;
        }

        !is_in_check(&temp, self.turn)
    }

    fn all_legal_moves(&self) -> Vec<ChessMove> {
        let mut moves = Vec::new();
        for fr in 0..8 {
            for fc in 0..8 {
                if at(&self.board, fr, fc) * self.turn > 0 {
                    for tr in 0..8 {
                        for tc in 0..8 {
                            if self.is_legal_move(fr, fc, tr, tc) {
                                moves.push(ChessMove { from_r: fr, from_c: fc, to_r: tr, to_c: tc });
                            }
                        }
                    }
                }
            }
        }
        moves
    }

    fn execute_move(&mut self, fr: i32, fc: i32, tr: i32, tc: i32) {
        let p = at(&self.board, fr, fc);
        let piece = p.abs();
        let b = &mut self.board;

        // En passant capture
        if piece == PIECE_PAWN && tc == self.ep_c && (tr - fr).abs() == 1 && (tc - fc).abs() == 1 {
            b[fr as usize][tc as usize] = 0;
        }

        // Double pawn push sets ep_c
        self.ep_c = if piece == PIECE_PAWN && (tr - fr).abs() == 2 { fc } else { -1 };

        // Castling rook move
        if piece == PIECE_KING && (tc - fc).abs() == 2 {
            let row = &mut b[tr as usize];
            if tc == 6 {
                // Kingside
                row[5] = row[7];
                row[7] = 0;
            } else if tc == 2 {
                // Queenside
                row[3] = row[0];
                row[0] = 0;
            }
        }

        // Update castling rights
        if fr == 7 && fc == 4 {
            self.w_castle_k = false;
            self.w_castle_q = false;
        }
        if fr == 0 && fc == 4 {
            self.b_castle_k = false;
            self.b_castle_q = false;
        }
        if fr == 7 && fc == 7 {
            self.w_castle_k = false;
        }
        if fr == 7 && fc == 0 {
            self.w_castle_q = false;
        }
        if fr == 0 && fc == 7 {
            self.b_castle_k = false;
        }
        if fr == 0 && fc == 0 {
            self.b_castle_q = false;
        }

        // Move piece
        b[tr as usize][tc as usize] = p;
        b[fr as usize][fc as usize] = 0;

        // Promotion to Queen
        if piece == PIECE_PAWN && (tr == 0 || tr == 7) {
            b[tr as usize][tc as usize] = if self.turn > 0 { PIECE_QUEEN } else { -PIECE_QUEEN };
        }

        // Switch turn
        self.turn = -self.turn;
        self.sel_r = -1;
        self.sel_c = -1;
        self.in_check = is_in_check(&self.board, self.turn);

        if self.all_legal_moves().is_empty() {
            self.game_over = true;
            self.message = if self.in_check {
                if self.turn < 0 {
                    c"Checkmate! White wins!"
                } else {
                    c"Checkmate! Black wins!"
                }
            } else {
                c"Stalemate! Draw!"
            };
        } else {
            self.message = match (self.turn > 0, self.in_check) {
                (true, true) => c"White in Check!",
                (true, false) => c"White to move",
                (false, true) => c"Black in Check!",
                (false, false) => c"Black to move",
            };
        }
    }

    fn ai_make_move(&mut self) {
        if self.game_over || self.turn > 0 {
            return;
        }

        let moves = self.all_legal_moves();
        let Some(&first) = moves.first() else { return };

        let mut best_score = 999999;
        let mut best_move = first;

        for m in moves {
            let mut temp = self.board;
            temp[m.to_r as usize][m.to_c as usize] = temp[m.from_r as usize][m.from_c as usize];
            temp[m.from_r as usize][m.from_c as usize] = 0;

            let score = evaluate_board(&temp);
            // Black wants to minimize score
            if score < best_score {
                best_score = score;
                best_move = m;
            }
        }

        self.execute_move(best_move.from_r, best_move.from_c, best_move.to_r, best_move.to_c);
    }

    /// A press or Return / Space on (r, c) once a piece may be selected
    fn move_or_select(&mut self, r: i32, c: i32, reselect: bool) {
        if self.sel_r < 0 {
            if at(&self.board, r, c) * self.turn > 0 {
                self.sel_r = r;
                self.sel_c = c;
            }
        } else if self.is_legal_move(self.sel_r, self.sel_c, r, c) {
            self.execute_move(self.sel_r, self.sel_c, r, c);
            if self.vs_ai && !self.game_over && self.turn < 0 {
                self.ai_make_move();
            }
        } else if reselect && at(&self.board, r, c) * self.turn > 0 {
            self.sel_r = r;
            self.sel_c = c;
        } else {
            self.sel_r = -1;
            self.sel_c = -1;
        }
    }

    unsafe fn show_message(&self) {
        gtk::gtk_label_set_text(self.status_label.cast(), self.message.as_ptr());
        gtk::gtk_widget_queue_draw(self.drawing_area);
    }
}

/// AI Minimax evaluation
fn evaluate_board(b: &Board) -> i32 {
    let mut val = 0;
    const PIECE_VALS: [i32; 7] = [0, 100, 320, 330, 500, 900, 20000];
    for (r, row) in b.iter().enumerate() {
        for (c, &p) in row.iter().enumerate() {
            if p != 0 {
                let sign = if p > 0 { 1 } else { -1 };
                val += sign * PIECE_VALS[p.unsigned_abs() as usize];
                // Slight center control bonus
                if (2..=5).contains(&r) && (2..=5).contains(&c) {
                    val += sign * 15;
                }
            }
        }
    }
    val
}

fn chess_piece_glyph(p: i32) -> &'static CStr {
    match p.abs() {
        PIECE_PAWN => c"♟",
        PIECE_KNIGHT => c"♞",
        PIECE_BISHOP => c"♝",
        PIECE_ROOK => c"♜",
        PIECE_QUEEN => c"♛",
        PIECE_KING => c"♚",
        _ => c"",
    }
}

/// (ox, oy, square, pad) of the board in a widget of that size
fn board_geometry(width: c_int, height: c_int) -> (f32, f32, f32, f32) {
    let avail = if width < height { width as f32 * 0.92 } else { height as f32 * 0.88 };
    let mut pad = avail * 0.04;
    if pad < 16.0 {
        pad = 16.0;
    }
    let mut sq = (avail - 2.0 * pad) / 8.0;
    if sq < 8.0 {
        sq = 8.0;
    }
    let ox = (width as f32 - sq * 8.0) * 0.5;
    let oy = (height as f32 - sq * 8.0) * 0.5;
    (ox, oy, sq, pad)
}

unsafe fn rgb_of(role: usize) -> (f64, f64, f64) {
    let (mut r, mut g, mut b) = (0.0, 0.0, 0.0);
    palette_rgb(role as c_int, &mut r, &mut g, &mut b);
    (r, g, b)
}

// (untyped, as the other modules declare them)
extern "C" {
    fn pango_cairo_create_layout(cr: *mut c_void) -> *mut c_void;
    fn pango_cairo_show_layout(cr: *mut c_void, layout: *mut c_void);
    fn pango_cairo_layout_path(cr: *mut c_void, layout: *mut c_void);
}

unsafe fn pixel_size(layout: *mut pango::PangoLayout, text: *const c_char) -> (c_int, c_int) {
    pango::pango_layout_set_text(layout, text, -1);
    let (mut pw, mut ph) = (0, 0);
    pango::pango_layout_get_pixel_size(layout, &mut pw, &mut ph);
    (pw, ph)
}

unsafe extern "C" fn chess_draw_func(_area: *mut gtk::GtkDrawingArea, cr: *mut cairo::cairo_t, width: c_int,
                                     height: c_int, user_data: *mut c_void) {
    if user_data.is_null() {
        return;
    }
    let g = &*(user_data as *const ChessGame);

    let (bg_r, bg_g, bg_b) = rgb_of(PAL_BG_VIEW);
    cairo::cairo_set_source_rgb(cr, bg_r, bg_g, bg_b);
    cairo::cairo_paint(cr);

    let (ox, oy, sq, pad) = board_geometry(width, height);
    let size = sq * 8.0;

    let (frame_r, frame_g, frame_b) = rgb_of(PAL_BG_RAISED);
    let (border_r, border_g, border_b) = rgb_of(PAL_BORDER_STRONG);
    let (coord_r, coord_g, coord_b) = rgb_of(PAL_FG_MUTED);
    let (light_r, light_g, light_b) = rgb_of(PAL_ANSI_WHITE);
    let (dark_r, dark_g, dark_b) = rgb_of(PAL_BADGE_GREEN);
    let (sel_r, sel_g, sel_b) = rgb_of(PAL_ACCENT);
    let (check_r, check_g, check_b) = rgb_of(PAL_ERROR);
    let (focus_r, focus_g, focus_b) = rgb_of(PAL_FOCUS_RING);
    let (piece_white_r, piece_white_g, piece_white_b) = rgb_of(PAL_ACCENT_TEXT);
    let (piece_black_r, piece_black_g, piece_black_b) = rgb_of(PAL_ANSI_BLACK);

    // Draw Board Frame
    let frame = ((ox - pad) as f64, (oy - pad) as f64, (size + 2.0 * pad) as f64);
    cairo::cairo_set_source_rgb(cr, frame_r, frame_g, frame_b);
    cairo::cairo_rectangle(cr, frame.0, frame.1, frame.2, frame.2);
    cairo::cairo_fill(cr);

    cairo::cairo_set_source_rgb(cr, border_r, border_g, border_b);
    cairo::cairo_set_line_width(cr, 1.5);
    cairo::cairo_rectangle(cr, frame.0, frame.1, frame.2, frame.2);
    cairo::cairo_stroke(cr);

    let layout: *mut pango::PangoLayout = pango_cairo_create_layout(cr.cast()).cast();
    let font_desc = pango::pango_font_description_from_string(crate::glib::cstring(fonts_family(FONT_UI).as_bytes()).as_ptr());

    // Rank & file coordinate labels
    pango::pango_font_description_set_size(font_desc, (pad * 0.55 * pango::PANGO_SCALE as f32) as c_int);
    pango::pango_layout_set_font_description(layout, font_desc);
    cairo::cairo_set_source_rgb(cr, coord_r, coord_g, coord_b);

    // Ranks 1 to 8
    for r in 0..8 {
        let rank = [b'8' - r as u8, 0];
        let (pw, ph) = pixel_size(layout, rank.as_ptr().cast());

        let cy = oy + (r as f32 + 0.5) * sq - ph as f32 * 0.5;
        cairo::cairo_move_to(cr, (ox - pad * 0.5 - pw as f32 * 0.5) as f64, cy as f64);
        pango_cairo_show_layout(cr.cast(), layout.cast());

        cairo::cairo_move_to(cr, (ox + size + pad * 0.5 - pw as f32 * 0.5) as f64, cy as f64);
        pango_cairo_show_layout(cr.cast(), layout.cast());
    }

    // Files a to h
    for c in 0..8 {
        let file = [b'a' + c as u8, 0];
        let (pw, ph) = pixel_size(layout, file.as_ptr().cast());

        let cx = ox + (c as f32 + 0.5) * sq - pw as f32 * 0.5;
        cairo::cairo_move_to(cr, cx as f64, (oy - pad * 0.5 - ph as f32 * 0.5) as f64);
        pango_cairo_show_layout(cr.cast(), layout.cast());

        cairo::cairo_move_to(cr, cx as f64, (oy + size + pad * 0.5 - ph as f32 * 0.5) as f64);
        pango_cairo_show_layout(cr.cast(), layout.cast());
    }

    // Inner border dividing squares from frame
    cairo::cairo_set_source_rgb(cr, border_r, border_g, border_b);
    cairo::cairo_set_line_width(cr, 1.0);
    cairo::cairo_rectangle(cr, (ox - 0.5) as f64, (oy - 0.5) as f64, (size + 1.0) as f64, (size + 1.0) as f64);
    cairo::cairo_stroke(cr);

    // Setup font for pieces
    pango::pango_font_description_set_size(font_desc, (sq * 0.65 * pango::PANGO_SCALE as f32) as c_int);
    pango::pango_layout_set_font_description(layout, font_desc);

    // Draw Board Squares & Pieces
    for r in 0..8 {
        for c in 0..8 {
            let x = ox + c as f32 * sq;
            let y = oy + r as f32 * sq;
            let (xd, yd, sqd) = (x as f64, y as f64, sq as f64);
            let is_light = (r + c) % 2 == 0;

            if is_light {
                cairo::cairo_set_source_rgb(cr, light_r, light_g, light_b);
            } else {
                cairo::cairo_set_source_rgb(cr, dark_r, dark_g, dark_b);
            }
            cairo::cairo_rectangle(cr, xd, yd, sqd, sqd);
            cairo::cairo_fill(cr);

            // In check highlight on King
            if g.in_check && at(&g.board, r, c) == g.turn * PIECE_KING {
                cairo::cairo_set_source_rgba(cr, check_r, check_g, check_b, 0.65);
                cairo::cairo_rectangle(cr, xd, yd, sqd, sqd);
                cairo::cairo_fill(cr);
            }

            // Selected square highlight
            if r == g.sel_r && c == g.sel_c {
                cairo::cairo_set_source_rgba(cr, sel_r, sel_g, sel_b, 0.40);
                cairo::cairo_rectangle(cr, xd, yd, sqd, sqd);
                cairo::cairo_fill(cr);

                cairo::cairo_set_source_rgb(cr, sel_r, sel_g, sel_b);
                cairo::cairo_set_line_width(cr, 2.5);
                cairo::cairo_rectangle(cr, (x + 1.25) as f64, (y + 1.25) as f64, (sq - 2.5) as f64, (sq - 2.5) as f64);
                cairo::cairo_stroke(cr);
            }

            // Keyboard cursor highlight
            if r == g.cur_r && c == g.cur_c {
                cairo::cairo_set_source_rgb(cr, focus_r, focus_g, focus_b);
                cairo::cairo_set_line_width(cr, 3.0);
                cairo::cairo_rectangle(cr, (x + 1.5) as f64, (y + 1.5) as f64, (sq - 3.0) as f64, (sq - 3.0) as f64);
                cairo::cairo_stroke(cr);
            }

            let center = ((x + sq * 0.5) as f64, (y + sq * 0.5) as f64);
            // Legal destination move dot for empty square
            if g.sel_r >= 0 && g.is_legal_move(g.sel_r, g.sel_c, r, c) && at(&g.board, r, c) == 0 {
                cairo::cairo_set_source_rgba(cr, sel_r, sel_g, sel_b, 0.60);
                cairo::cairo_arc(cr, center.0, center.1, (sq * 0.16) as f64, 0.0, 2.0 * PI);
                cairo::cairo_fill(cr);
            }

            // Draw piece glyph
            let p = at(&g.board, r, c);
            if p != 0 {
                let (pw, ph) = pixel_size(layout, chess_piece_glyph(p).as_ptr());

                cairo::cairo_move_to(cr, (x + (sq - pw as f32) * 0.5) as f64, (y + (sq - ph as f32) * 0.5) as f64);
                pango_cairo_layout_path(cr.cast(), layout.cast());

                let (outline, fill) = if p > 0 {
                    // White piece: Dark outline, bright white fill
                    ((piece_black_r, piece_black_g, piece_black_b), (piece_white_r, piece_white_g, piece_white_b))
                } else {
                    // Black piece: Bright outline, deep dark fill
                    ((piece_white_r, piece_white_g, piece_white_b), (piece_black_r, piece_black_g, piece_black_b))
                };
                cairo::cairo_set_source_rgb(cr, outline.0, outline.1, outline.2);
                cairo::cairo_set_line_width(cr, (sq * 0.055) as f64);
                cairo::cairo_stroke_preserve(cr);
                cairo::cairo_set_source_rgb(cr, fill.0, fill.1, fill.2);
                cairo::cairo_fill(cr);

                // Legal capture ring around enemy piece
                if g.sel_r >= 0 && g.is_legal_move(g.sel_r, g.sel_c, r, c) {
                    cairo::cairo_set_source_rgba(cr, sel_r, sel_g, sel_b, 0.85);
                    cairo::cairo_set_line_width(cr, (sq * 0.075) as f64);
                    cairo::cairo_arc(cr, center.0, center.1, (sq * 0.42) as f64, 0.0, 2.0 * PI);
                    cairo::cairo_stroke(cr);
                }
            }
        }
    }

    pango::pango_font_description_free(font_desc);
    gobject::g_object_unref(layout.cast());
}

unsafe extern "C" fn on_chess_click(_gesture: *mut gtk::GtkGestureClick, _n_press: c_int, x: f64, y: f64,
                                    data: *mut c_void) {
    if data.is_null() {
        return;
    }
    let g = &mut *(data as *mut ChessGame);
    if g.game_over || (g.vs_ai && g.turn < 0) {
        return;
    }

    let w = g.drawing_area;
    let (ox, oy, sq, _pad) = board_geometry(gtk::gtk_widget_get_width(w), gtk::gtk_widget_get_height(w));

    let c = ((x - ox as f64) / sq as f64) as i32;
    let r = ((y - oy as f64) / sq as f64) as i32;

    if !(0..8).contains(&r) || !(0..8).contains(&c) {
        return;
    }

    g.cur_r = r;
    g.cur_c = c;
    g.move_or_select(r, c, true);
    g.show_message();
}

const fn key(k: c_int) -> c_uint {
    k as c_uint
}

unsafe extern "C" fn on_chess_key_press(_controller: *mut gtk::GtkEventControllerKey, keyval: c_uint, _keycode: c_uint,
                                        state: gdk::GdkModifierType, data: *mut c_void) -> Gboolean {
    if data.is_null() {
        return FALSE;
    }
    let g = &mut *(data as *mut ChessGame);

    if state & gdk::GDK_CONTROL_MASK != 0 && (keyval == key(gdk::GDK_KEY_q) || keyval == key(gdk::GDK_KEY_Q)) {
        return FALSE;
    }

    if state & gdk::GDK_CONTROL_MASK != 0 && (keyval == key(gdk::GDK_KEY_w) || keyval == key(gdk::GDK_KEY_W)) {
        app_emit(g.app, APP_EVENT_CLOSE_TAB);
        return TRUE;
    }

    let is = |a: c_int, b: c_int| keyval == key(a) || keyval == key(b);
    if is(gdk::GDK_KEY_Left, gdk::GDK_KEY_h) {
        if g.cur_c > 0 {
            g.cur_c -= 1;
        }
        gtk::gtk_widget_queue_draw(g.drawing_area);
    } else if is(gdk::GDK_KEY_Right, gdk::GDK_KEY_l) {
        if g.cur_c < 7 {
            g.cur_c += 1;
        }
        gtk::gtk_widget_queue_draw(g.drawing_area);
    } else if is(gdk::GDK_KEY_Up, gdk::GDK_KEY_k) {
        if g.cur_r > 0 {
            g.cur_r -= 1;
        }
        gtk::gtk_widget_queue_draw(g.drawing_area);
    } else if is(gdk::GDK_KEY_Down, gdk::GDK_KEY_j) {
        if g.cur_r < 7 {
            g.cur_r += 1;
        }
        gtk::gtk_widget_queue_draw(g.drawing_area);
    } else if is(gdk::GDK_KEY_Return, gdk::GDK_KEY_space) {
        g.move_or_select(g.cur_r, g.cur_c, false);
        g.show_message();
    } else if is(gdk::GDK_KEY_r, gdk::GDK_KEY_R) {
        g.init_board();
        g.show_message();
    } else {
        return FALSE;
    }
    TRUE
}

unsafe extern "C" fn on_chess_restart_clicked(_btn: *mut gtk::GtkButton, data: *mut c_void) {
    if data.is_null() {
        return;
    }
    let g = &mut *(data as *mut ChessGame);
    g.init_board();
    g.show_message();
    gtk::gtk_widget_grab_focus(g.drawing_area);
}

unsafe extern "C" fn on_chess_mode_clicked(btn: *mut gtk::GtkButton, data: *mut c_void) {
    if data.is_null() {
        return;
    }
    let g = &mut *(data as *mut ChessGame);
    g.vs_ai = !g.vs_ai;
    gtk::gtk_button_set_label(btn, if g.vs_ai { c"Mode: vs AI" } else { c"Mode: 2 Player" }.as_ptr());
    gtk::gtk_widget_grab_focus(g.drawing_area);
}

unsafe extern "C" fn on_chess_destroy(data: *mut c_void) {
    if !data.is_null() {
        drop(Box::from_raw(data as *mut ChessGame));
    }
}

type ClickedHandler = unsafe extern "C" fn(*mut gtk::GtkButton, *mut c_void);
type PressHandler = unsafe extern "C" fn(*mut gtk::GtkGestureClick, c_int, f64, f64, *mut c_void);
type KeyHandler =
    unsafe extern "C" fn(*mut gtk::GtkEventControllerKey, c_uint, c_uint, gdk::GdkModifierType, *mut c_void) -> Gboolean;

unsafe fn connect(object: *mut c_void, signal: &CStr, handler: unsafe extern "C" fn(), data: *mut c_void) {
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None, 0);
}

unsafe fn header_button(label: &CStr, handler: ClickedHandler, g: *mut ChessGame) -> *mut Widget {
    let btn = gtk::gtk_button_new_with_label(label.as_ptr());
    gtk::gtk_widget_set_focusable(btn, FALSE);
    connect(btn.cast(), c"clicked", std::mem::transmute::<ClickedHandler, unsafe extern "C" fn()>(handler), g.cast());
    btn
}

/// The Chess tab
///
/// # Safety
/// `app` is the application's data (or NULL), alive as long as the tab.
pub unsafe extern "C" fn game_chess_create_tab(app: *mut AppData) -> *mut Widget {
    let g = Box::into_raw(Box::new(ChessGame { app, drawing_area: std::ptr::null_mut(),
                                               status_label: std::ptr::null_mut(), mode_btn: std::ptr::null_mut(),
                                               board: [[0; 8]; 8], turn: 0, vs_ai: true, game_over: false,
                                               w_castle_k: false, w_castle_q: false, b_castle_k: false,
                                               b_castle_q: false, ep_c: 0, sel_r: 0, sel_c: 0, cur_r: 0, cur_c: 0,
                                               in_check: false, message: c"" }));
    (*g).init_board();

    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_VERTICAL, 0);
    gtk::gtk_widget_set_vexpand(bx, TRUE);
    gtk::gtk_widget_set_hexpand(bx, TRUE);

    // Header
    let header = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 12);
    gtk::gtk_widget_set_margin_start(header, 12);
    gtk::gtk_widget_set_margin_end(header, 12);
    gtk::gtk_widget_set_margin_top(header, 8);
    gtk::gtk_widget_set_margin_bottom(header, 8);

    let title = gtk::gtk_label_new(c"<b>CHESS</b>".as_ptr());
    gtk::gtk_label_set_use_markup(title.cast(), TRUE);
    gtk::gtk_box_append(header.cast(), title);

    (*g).status_label = gtk::gtk_label_new(c"White to move".as_ptr());
    gtk::gtk_widget_set_hexpand((*g).status_label, TRUE);
    gtk::gtk_box_append(header.cast(), (*g).status_label);

    (*g).mode_btn = header_button(c"Mode: vs AI", on_chess_mode_clicked, g);
    gtk::gtk_box_append(header.cast(), (*g).mode_btn);

    gtk::gtk_box_append(header.cast(), header_button(c"New Game (R)", on_chess_restart_clicked, g));

    gtk::gtk_box_append(bx.cast(), header);

    // Drawing area
    let area = gtk::gtk_drawing_area_new();
    (*g).drawing_area = area;
    gtk::gtk_widget_set_vexpand(area, TRUE);
    gtk::gtk_widget_set_hexpand(area, TRUE);
    gtk::gtk_widget_set_focusable(area, TRUE);
    gtk::gtk_drawing_area_set_draw_func(area.cast(), Some(chess_draw_func), g.cast(), None);

    let click = gtk::gtk_gesture_click_new();
    connect(click.cast(), c"pressed", std::mem::transmute::<PressHandler, unsafe extern "C" fn()>(on_chess_click),
            g.cast());
    gtk::gtk_widget_add_controller(area, click.cast());

    let key_ctrl = gtk::gtk_event_controller_key_new();
    connect(key_ctrl.cast(), c"key-pressed",
            std::mem::transmute::<KeyHandler, unsafe extern "C" fn()>(on_chess_key_press), g.cast());
    gtk::gtk_widget_add_controller(area, key_ctrl);

    gtk::gtk_box_append(bx.cast(), area);

    // Footer
    let footer = gtk::gtk_label_new(
        c"Click or Arrows to select piece and target square  |  Space/Enter: Select/Move  |  R: New Game".as_ptr(),
    );
    gtk::gtk_widget_set_margin_bottom(footer, 6);
    gtk::gtk_box_append(bx.cast(), footer);

    gobject::g_object_set_data_full(bx.cast(), c"chess-data".as_ptr(), g.cast(), Some(on_chess_destroy));
    gobject::g_object_set_data(bx.cast(), c"game-focus-widget".as_ptr(), area.cast());

    bx
}
