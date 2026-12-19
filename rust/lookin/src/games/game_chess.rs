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
use crate::gtk_glue::{pango_cairo_show_layout, set_data_ptr, set_rust_data, to_c};
use gtk4 as gtk;
use gtk4::cairo;
use gtk4::gdk;
use gtk4::glib;
use gtk4::pango;
use gtk4::prelude::*;
use std::cell::RefCell;
use std::f64::consts::PI;
use std::ffi::{c_int, CStr};
use std::rc::{Rc, Weak};

type Widget = gtk::ffi::GtkWidget;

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

fn rgb_of(role: usize) -> (f64, f64, f64) {
    let (r, g, b) = palette_rgb(role as c_int);
    (r, g, b)
}

// (untyped, as the other modules declare them)
extern "C" {
    fn pango_cairo_create_layout(cr: *mut std::ffi::c_void) -> *mut std::ffi::c_void;
    fn pango_cairo_layout_path(cr: *mut std::ffi::c_void, layout: *mut std::ffi::c_void);
}

/// pango_cairo_create_layout(): a new layout for drawing on cr (its
/// context set up from cr's transformation and font options)
fn create_layout(cr: &cairo::Context) -> pango::Layout {
    // SAFETY: a live cairo context; the layout is new (one reference, ours)
    unsafe { glib::translate::from_glib_full(pango_cairo_create_layout(cr.to_raw_none().cast()).cast::<pango::ffi::PangoLayout>()) }
}

/// pango_cairo_layout_path(): the layout's outlines added to cr's path
fn layout_path(cr: &cairo::Context, layout: &pango::Layout) {
    // SAFETY: a live cairo context and layout
    unsafe { pango_cairo_layout_path(cr.to_raw_none().cast(), layout.as_ptr().cast()) }
}

fn pixel_size(layout: &pango::Layout, text: &str) -> (c_int, c_int) {
    layout.set_text(text);
    layout.pixel_size()
}

fn chess_draw_func(g: &ChessGame, cr: &cairo::Context, width: c_int, height: c_int) {

    let (bg_r, bg_g, bg_b) = rgb_of(PAL_BG_VIEW);
    cr.set_source_rgb(bg_r, bg_g, bg_b);
    let _ = cr.paint();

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
    cr.set_source_rgb(frame_r, frame_g, frame_b);
    cr.rectangle(frame.0, frame.1, frame.2, frame.2);
    let _ = cr.fill();

    cr.set_source_rgb(border_r, border_g, border_b);
    cr.set_line_width(1.5);
    cr.rectangle(frame.0, frame.1, frame.2, frame.2);
    let _ = cr.stroke();

    let layout = create_layout(cr);
    let mut font_desc = pango::FontDescription::from_string(&fonts_family(FONT_UI));

    // Rank & file coordinate labels
    font_desc.set_size((pad * 0.55 * pango::SCALE as f32) as c_int);
    layout.set_font_description(Some(&font_desc));
    cr.set_source_rgb(coord_r, coord_g, coord_b);

    // Ranks 1 to 8
    for r in 0..8 {
        let rank = char::from(b'8' - r as u8).to_string();
        let (pw, ph) = pixel_size(&layout, &rank);

        let cy = oy + (r as f32 + 0.5) * sq - ph as f32 * 0.5;
        cr.move_to((ox - pad * 0.5 - pw as f32 * 0.5) as f64, cy as f64);
        pango_cairo_show_layout(cr, &layout);

        cr.move_to((ox + size + pad * 0.5 - pw as f32 * 0.5) as f64, cy as f64);
        pango_cairo_show_layout(cr, &layout);
    }

    // Files a to h
    for c in 0..8 {
        let file = char::from(b'a' + c as u8).to_string();
        let (pw, ph) = pixel_size(&layout, &file);

        let cx = ox + (c as f32 + 0.5) * sq - pw as f32 * 0.5;
        cr.move_to(cx as f64, (oy - pad * 0.5 - ph as f32 * 0.5) as f64);
        pango_cairo_show_layout(cr, &layout);

        cr.move_to(cx as f64, (oy + size + pad * 0.5 - ph as f32 * 0.5) as f64);
        pango_cairo_show_layout(cr, &layout);
    }

    // Inner border dividing squares from frame
    cr.set_source_rgb(border_r, border_g, border_b);
    cr.set_line_width(1.0);
    cr.rectangle((ox - 0.5) as f64, (oy - 0.5) as f64, (size + 1.0) as f64, (size + 1.0) as f64);
    let _ = cr.stroke();

    // Setup font for pieces
    font_desc.set_size((sq * 0.65 * pango::SCALE as f32) as c_int);
    layout.set_font_description(Some(&font_desc));

    // Draw Board Squares & Pieces
    for r in 0..8 {
        for c in 0..8 {
            let x = ox + c as f32 * sq;
            let y = oy + r as f32 * sq;
            let (xd, yd, sqd) = (x as f64, y as f64, sq as f64);
            let is_light = (r + c) % 2 == 0;

            if is_light {
                cr.set_source_rgb(light_r, light_g, light_b);
            } else {
                cr.set_source_rgb(dark_r, dark_g, dark_b);
            }
            cr.rectangle(xd, yd, sqd, sqd);
            let _ = cr.fill();

            // In check highlight on King
            if g.in_check && at(&g.board, r, c) == g.turn * PIECE_KING {
                cr.set_source_rgba(check_r, check_g, check_b, 0.65);
                cr.rectangle(xd, yd, sqd, sqd);
                let _ = cr.fill();
            }

            // Selected square highlight
            if r == g.sel_r && c == g.sel_c {
                cr.set_source_rgba(sel_r, sel_g, sel_b, 0.40);
                cr.rectangle(xd, yd, sqd, sqd);
                let _ = cr.fill();

                cr.set_source_rgb(sel_r, sel_g, sel_b);
                cr.set_line_width(2.5);
                cr.rectangle((x + 1.25) as f64, (y + 1.25) as f64, (sq - 2.5) as f64, (sq - 2.5) as f64);
                let _ = cr.stroke();
            }

            // Keyboard cursor highlight
            if r == g.cur_r && c == g.cur_c {
                cr.set_source_rgb(focus_r, focus_g, focus_b);
                cr.set_line_width(3.0);
                cr.rectangle((x + 1.5) as f64, (y + 1.5) as f64, (sq - 3.0) as f64, (sq - 3.0) as f64);
                let _ = cr.stroke();
            }

            let center = ((x + sq * 0.5) as f64, (y + sq * 0.5) as f64);
            // Legal destination move dot for empty square
            if g.sel_r >= 0 && g.is_legal_move(g.sel_r, g.sel_c, r, c) && at(&g.board, r, c) == 0 {
                cr.set_source_rgba(sel_r, sel_g, sel_b, 0.60);
                cr.arc(center.0, center.1, (sq * 0.16) as f64, 0.0, 2.0 * PI);
                let _ = cr.fill();
            }

            // Draw piece glyph
            let p = at(&g.board, r, c);
            if p != 0 {
                let (pw, ph) = pixel_size(&layout, chess_piece_glyph(p).to_str().unwrap_or(""));

                cr.move_to((x + (sq - pw as f32) * 0.5) as f64, (y + (sq - ph as f32) * 0.5) as f64);
                layout_path(cr, &layout);

                let (outline, fill) = if p > 0 {
                    // White piece: Dark outline, bright white fill
                    ((piece_black_r, piece_black_g, piece_black_b), (piece_white_r, piece_white_g, piece_white_b))
                } else {
                    // Black piece: Bright outline, deep dark fill
                    ((piece_white_r, piece_white_g, piece_white_b), (piece_black_r, piece_black_g, piece_black_b))
                };
                cr.set_source_rgb(outline.0, outline.1, outline.2);
                cr.set_line_width((sq * 0.055) as f64);
                let _ = cr.stroke_preserve();
                cr.set_source_rgb(fill.0, fill.1, fill.2);
                let _ = cr.fill();

                // Legal capture ring around enemy piece
                if g.sel_r >= 0 && g.is_legal_move(g.sel_r, g.sel_c, r, c) {
                    cr.set_source_rgba(sel_r, sel_g, sel_b, 0.85);
                    cr.set_line_width((sq * 0.075) as f64);
                    cr.arc(center.0, center.1, (sq * 0.42) as f64, 0.0, 2.0 * PI);
                    let _ = cr.stroke();
                }
            }
        }
    }
}

/// The tab: its widgets and the game
struct ChessTab {
    app: *mut AppData,
    area: gtk::DrawingArea,
    status_label: gtk::Label,
    game: RefCell<ChessGame>,
}

fn show_message(tab: &ChessTab, g: &ChessGame) {
    tab.status_label.set_text(&g.message.to_string_lossy());
    tab.area.queue_draw();
}

fn on_chess_click(tab: &ChessTab, x: f64, y: f64) {
    let mut g = tab.game.borrow_mut();
    if g.game_over || (g.vs_ai && g.turn < 0) {
        return;
    }

    let (ox, oy, sq, _pad) = board_geometry(tab.area.width(), tab.area.height());

    let c = ((x - ox as f64) / sq as f64) as i32;
    let r = ((y - oy as f64) / sq as f64) as i32;

    if !(0..8).contains(&r) || !(0..8).contains(&c) {
        return;
    }

    g.cur_r = r;
    g.cur_c = c;
    g.move_or_select(r, c, true);
    show_message(tab, &g);
}

fn on_chess_key_press(tab: &ChessTab, keyval: gdk::Key, state: gdk::ModifierType) -> glib::Propagation {
    use glib::Propagation::{Proceed, Stop};
    let ctrl = state.contains(gdk::ModifierType::CONTROL_MASK);
    if ctrl && (keyval == gdk::Key::q || keyval == gdk::Key::Q) {
        return Proceed;
    }

    if ctrl && (keyval == gdk::Key::w || keyval == gdk::Key::W) {
        // SAFETY: the application, alive as long as the tab
        unsafe { app_emit(tab.app, APP_EVENT_CLOSE_TAB) };
        return Stop;
    }

    let mut g = tab.game.borrow_mut();
    let is = |a: gdk::Key, b: gdk::Key| keyval == a || keyval == b;
    if is(gdk::Key::Left, gdk::Key::h) {
        if g.cur_c > 0 {
            g.cur_c -= 1;
        }
        tab.area.queue_draw();
    } else if is(gdk::Key::Right, gdk::Key::l) {
        if g.cur_c < 7 {
            g.cur_c += 1;
        }
        tab.area.queue_draw();
    } else if is(gdk::Key::Up, gdk::Key::k) {
        if g.cur_r > 0 {
            g.cur_r -= 1;
        }
        tab.area.queue_draw();
    } else if is(gdk::Key::Down, gdk::Key::j) {
        if g.cur_r < 7 {
            g.cur_r += 1;
        }
        tab.area.queue_draw();
    } else if is(gdk::Key::Return, gdk::Key::space) {
        let (r, c) = (g.cur_r, g.cur_c);
        g.move_or_select(r, c, false);
        show_message(tab, &g);
    } else if is(gdk::Key::r, gdk::Key::R) {
        g.init_board();
        show_message(tab, &g);
    } else {
        return Proceed;
    }
    Stop
}

fn header_button(label: &str, tab: &Weak<ChessTab>, f: fn(&ChessTab, &gtk::Button)) -> gtk::Button {
    let btn = gtk::Button::with_label(label);
    btn.set_focusable(false);
    let tab = tab.clone();
    btn.connect_clicked(move |btn| {
        let Some(tab) = tab.upgrade() else { return };
        f(&tab, btn);
        tab.area.grab_focus();
    });
    btn
}

fn on_chess_restart_clicked(tab: &ChessTab, _btn: &gtk::Button) {
    let mut g = tab.game.borrow_mut();
    g.init_board();
    show_message(tab, &g);
}

fn on_chess_mode_clicked(tab: &ChessTab, btn: &gtk::Button) {
    let mut g = tab.game.borrow_mut();
    g.vs_ai = !g.vs_ai;
    btn.set_label(if g.vs_ai { "Mode: vs AI" } else { "Mode: 2 Player" });
}

/// The Chess tab (a floating widget); `app` is the application's data (or
/// NULL), alive as long as the tab
pub fn game_chess_create_tab(app: *mut AppData) -> *mut Widget {
    let mut game = ChessGame { board: [[0; 8]; 8], turn: 0, vs_ai: true, game_over: false, w_castle_k: false,
                               w_castle_q: false, b_castle_k: false, b_castle_q: false, ep_c: 0, sel_r: 0, sel_c: 0,
                               cur_r: 0, cur_c: 0, in_check: false, message: c"" };
    game.init_board();

    let bx = gtk::Box::new(gtk::Orientation::Vertical, 0);
    bx.set_vexpand(true);
    bx.set_hexpand(true);

    // Header
    let header = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    header.set_margin_start(12);
    header.set_margin_end(12);
    header.set_margin_top(8);
    header.set_margin_bottom(8);

    let title = gtk::Label::new(Some("<b>CHESS</b>"));
    title.set_use_markup(true);
    header.append(&title);

    let status_label = gtk::Label::new(Some("White to move"));
    status_label.set_hexpand(true);
    header.append(&status_label);

    // Drawing area
    let area = gtk::DrawingArea::new();
    area.set_vexpand(true);
    area.set_hexpand(true);
    area.set_focusable(true);

    let tab = Rc::new(ChessTab { app, area: area.clone(), status_label, game: RefCell::new(game) });
    let weak = Rc::downgrade(&tab);

    header.append(&header_button("Mode: vs AI", &weak, on_chess_mode_clicked));
    header.append(&header_button("New Game (R)", &weak, on_chess_restart_clicked));

    bx.append(&header);

    let w = weak.clone();
    area.set_draw_func(move |_, cr, width, height| {
        if let Some(tab) = w.upgrade() {
            chess_draw_func(&tab.game.borrow(), cr, width, height);
        }
    });

    let click = gtk::GestureClick::new();
    let w = weak.clone();
    click.connect_pressed(move |_, _, x, y| {
        if let Some(tab) = w.upgrade() {
            on_chess_click(&tab, x, y);
        }
    });
    area.add_controller(click);

    let key_ctrl = gtk::EventControllerKey::new();
    key_ctrl.connect_key_pressed(move |_, keyval, _, state| match weak.upgrade() {
        Some(tab) => on_chess_key_press(&tab, keyval, state),
        None => glib::Propagation::Proceed,
    });
    area.add_controller(key_ctrl);

    bx.append(&area);

    // Footer
    let footer = gtk::Label::new(Some("Click or Arrows to select piece and target square  |  Space/Enter: Select/Move  |  R: New Game"));
    footer.set_margin_bottom(6);
    bx.append(&footer);

    set_rust_data(&bx, "chess-data", tab);
    set_data_ptr(&bx, c"game-focus-widget", area.as_ptr().cast());

    to_c(bx)
}
