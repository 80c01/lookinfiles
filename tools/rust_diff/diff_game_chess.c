/* Differential test of game_chess (tools/rust_difftest.sh
 * src/games/game_chess.c), on the frame of gtk_side.h.
 *
 * The game has no timer and no randomness: every step is a key or a click.
 * Each round: an AppData (its close-tab events counted), the tab in a
 * window of random size. Random steps: key presses with random modifiers
 * (cursor keys and h/j/k/l, Return, Space, R, Ctrl+W, Ctrl+Q, others),
 * clicks anywhere or on a square, the Mode and New Game buttons, the
 * window resized, and games (from a restart, played by clicks or by the
 * cursor keys and Return, with a model of the game in the harness (the C's
 * rules copied below, its click and Return handlers): legal moves picked
 * (a mate in one when there is one, else en passant, castling or a
 * promotion when there is one, else a capture or any move), tries
 * (castling, in check or not; a random piece to a random square: moved,
 * picked or dropped as the game takes it), pieces picked and dropped or
 * picked over; at times, with two players, from an opening to White in
 * check with castling open or to Black taking en passant; against the AI
 * or two players, up to checkmate or stalemate: castling, en passant,
 * promotion, checks). Compared after each step: the handlers' return
 * values, the status after each move, the tab's widget tree (status label,
 * mode button), the drawing area's render, whether it has the focus, the
 * close-tab events; every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "games/game_chess.h"
#include "core/app_events.h"
#include "gtk_side.h"

#include <stdlib.h>

GtkWidget* c_game_chess_create_tab(AppData* app);

/* The model: the rules of src/games/game_chess.c as they were (C, before
 * the port), its widgets unused */

#define PIECE_EMPTY  0
#define PIECE_PAWN   1
#define PIECE_KNIGHT 2
#define PIECE_BISHOP 3
#define PIECE_ROOK   4
#define PIECE_QUEEN  5
#define PIECE_KING   6

typedef struct {
    gint from_r, from_c;
    gint to_r, to_c;
} ChessMove;

typedef struct {
    AppData* app;
    GtkWidget* drawing_area;
    GtkWidget* status_label;
    GtkWidget* mode_btn;

    /* Board: positive = White, negative = Black */
    gint board[8][8];
    gint turn; /* +1 White, -1 Black */
    gboolean vs_ai;
    gboolean game_over;

    /* Castling rights */
    gboolean w_castle_k, w_castle_q;
    gboolean b_castle_k, b_castle_q;
    gint ep_c; /* en passant target column (-1 if none) */

    /* Selection & cursor */
    gint sel_r, sel_c;
    gint cur_r, cur_c;
    gboolean in_check;
    const gchar* message;
} ChessGame;

static const gint INITIAL_BOARD[8][8] = {
    {-4, -2, -3, -5, -6, -3, -2, -4},
    {-1, -1, -1, -1, -1, -1, -1, -1},
    { 0,  0,  0,  0,  0,  0,  0,  0},
    { 0,  0,  0,  0,  0,  0,  0,  0},
    { 0,  0,  0,  0,  0,  0,  0,  0},
    { 0,  0,  0,  0,  0,  0,  0,  0},
    { 1,  1,  1,  1,  1,  1,  1,  1},
    { 4,  2,  3,  5,  6,  3,  2,  4}
};

static void chess_init_board(ChessGame* g) {
    for (gint r = 0; r < 8; r++) {
        for (gint c = 0; c < 8; c++) {
            g->board[r][c] = INITIAL_BOARD[r][c];
        }
    }
    g->turn = 1; /* White starts */
    g->w_castle_k = TRUE;
    g->w_castle_q = TRUE;
    g->b_castle_k = TRUE;
    g->b_castle_q = TRUE;
    g->ep_c = -1;
    g->sel_r = -1;
    g->sel_c = -1;
    g->cur_r = 6;
    g->cur_c = 4;
    g->in_check = FALSE;
    g->game_over = FALSE;
    g->message = "White to move";
}

/* Returns TRUE if side's king is attacked at square (kr, kc) */
static gboolean is_square_attacked(const gint b[8][8], gint target_r, gint target_c, gint attacker_side) {
    for (gint r = 0; r < 8; r++) {
        for (gint c = 0; c < 8; c++) {
            gint p = b[r][c];
            if (p * attacker_side <= 0) continue;
            gint type = abs(p);
            gint dr = target_r - r;
            gint dc = target_c - c;

            if (type == PIECE_PAWN) {
                gint forward = (attacker_side > 0) ? -1 : 1;
                if (dr == forward && abs(dc) == 1) return TRUE;
            } else if (type == PIECE_KNIGHT) {
                if ((abs(dr) == 1 && abs(dc) == 2) || (abs(dr) == 2 && abs(dc) == 1)) return TRUE;
            } else if (type == PIECE_KING) {
                if (abs(dr) <= 1 && abs(dc) <= 1) return TRUE;
            } else if (type == PIECE_BISHOP || type == PIECE_ROOK || type == PIECE_QUEEN) {
                gboolean is_diag = (abs(dr) == abs(dc) && dr != 0);
                gboolean is_orth = (dr == 0 || dc == 0) && (dr != 0 || dc != 0);
                if ((type == PIECE_BISHOP && !is_diag) ||
                    (type == PIECE_ROOK && !is_orth) ||
                    (type == PIECE_QUEEN && !is_diag && !is_orth)) continue;

                gint step_r = (dr == 0) ? 0 : (dr > 0 ? 1 : -1);
                gint step_c = (dc == 0) ? 0 : (dc > 0 ? 1 : -1);
                gint curr_r = r + step_r;
                gint curr_c = c + step_c;
                gboolean clear = TRUE;
                while (curr_r != target_r || curr_c != target_c) {
                    if (b[curr_r][curr_c] != 0) { clear = FALSE; break; }
                    curr_r += step_r;
                    curr_c += step_c;
                }
                if (clear) return TRUE;
            }
        }
    }
    return FALSE;
}

static gboolean is_in_check(const gint b[8][8], gint side) {
    gint kr = -1, kc = -1;
    for (gint r = 0; r < 8; r++) {
        for (gint c = 0; c < 8; c++) {
            if (b[r][c] == side * PIECE_KING) {
                kr = r; kc = c; break;
            }
        }
    }
    if (kr < 0) return FALSE;
    return is_square_attacked(b, kr, kc, -side);
}

static gboolean is_pseudo_legal_move(ChessGame* g, gint fr, gint fc, gint tr, gint tc) {
    if (fr == tr && fc == tc) return FALSE;
    if (fr < 0 || fr >= 8 || fc < 0 || fc >= 8) return FALSE;
    if (tr < 0 || tr >= 8 || tc < 0 || tc >= 8) return FALSE;

    gint p = g->board[fr][fc];
    if (p * g->turn <= 0) return FALSE; /* Not moving own piece */

    gint dest = g->board[tr][tc];
    if (dest * g->turn > 0) return FALSE; /* Cannot capture own piece */

    gint type = abs(p);
    gint dr = tr - fr;
    gint dc = tc - fc;

    if (type == PIECE_PAWN) {
        gint dir = (g->turn > 0) ? -1 : 1;
        gint start_r = (g->turn > 0) ? 6 : 1;

        /* Forward 1 */
        if (dc == 0 && dr == dir && dest == 0) return TRUE;
        /* Forward 2 from start */
        if (dc == 0 && fr == start_r && dr == 2 * dir && dest == 0 && g->board[fr + dir][fc] == 0) return TRUE;
        /* Diagonal Capture */
        if (abs(dc) == 1 && dr == dir) {
            if (dest * g->turn < 0) return TRUE;
            /* En passant */
            if (dest == 0 && tc == g->ep_c && fr == (g->turn > 0 ? 3 : 4)) return TRUE;
        }
        return FALSE;
    }

    if (type == PIECE_KNIGHT) {
        return (abs(dr) == 1 && abs(dc) == 2) || (abs(dr) == 2 && abs(dc) == 1);
    }

    if (type == PIECE_BISHOP || type == PIECE_ROOK || type == PIECE_QUEEN) {
        gboolean is_diag = (abs(dr) == abs(dc) && dr != 0);
        gboolean is_orth = (dr == 0 || dc == 0) && (dr != 0 || dc != 0);
        if ((type == PIECE_BISHOP && !is_diag) ||
            (type == PIECE_ROOK && !is_orth) ||
            (type == PIECE_QUEEN && !is_diag && !is_orth)) return FALSE;

        gint step_r = (dr == 0) ? 0 : (dr > 0 ? 1 : -1);
        gint step_c = (dc == 0) ? 0 : (dc > 0 ? 1 : -1);
        gint curr_r = fr + step_r;
        gint curr_c = fc + step_c;
        while (curr_r != tr || curr_c != tc) {
            if (g->board[curr_r][curr_c] != 0) return FALSE;
            curr_r += step_r;
            curr_c += step_c;
        }
        return TRUE;
    }

    if (type == PIECE_KING) {
        if (abs(dr) <= 1 && abs(dc) <= 1) return TRUE;

        /* Castling */
        if (dr == 0 && abs(dc) == 2 && !g->in_check) {
            if (g->turn > 0 && fr == 7 && fc == 4) {
                if (dc == 2 && g->w_castle_k && g->board[7][5] == 0 && g->board[7][6] == 0 &&
                    !is_square_attacked(g->board, 7, 5, -1)) return TRUE;
                if (dc == -2 && g->w_castle_q && g->board[7][3] == 0 && g->board[7][2] == 0 && g->board[7][1] == 0 &&
                    !is_square_attacked(g->board, 7, 3, -1)) return TRUE;
            } else if (g->turn < 0 && fr == 0 && fc == 4) {
                if (dc == 2 && g->b_castle_k && g->board[0][5] == 0 && g->board[0][6] == 0 &&
                    !is_square_attacked(g->board, 0, 5, 1)) return TRUE;
                if (dc == -2 && g->b_castle_q && g->board[0][3] == 0 && g->board[0][2] == 0 && g->board[0][1] == 0 &&
                    !is_square_attacked(g->board, 0, 3, 1)) return TRUE;
            }
        }
    }
    return FALSE;
}

static gboolean is_legal_move(ChessGame* g, gint fr, gint fc, gint tr, gint tc) {
    if (!is_pseudo_legal_move(g, fr, fc, tr, tc)) return FALSE;

    /* Verify own King does not end in check */
    gint temp[8][8];
    for (gint r = 0; r < 8; r++) {
        for (gint c = 0; c < 8; c++) temp[r][c] = g->board[r][c];
    }
    temp[tr][tc] = temp[fr][fc];
    temp[fr][fc] = 0;

    /* En passant capture removal */
    if (abs(g->board[fr][fc]) == PIECE_PAWN && tc == g->ep_c && abs(tr - fr) == 1 && abs(tc - fc) == 1) {
        temp[fr][tc] = 0;
    }

    return !is_in_check(temp, g->turn);
}

static GArray* get_all_legal_moves(ChessGame* g) {
    GArray* moves = g_array_new(FALSE, FALSE, sizeof(ChessMove));
    for (gint fr = 0; fr < 8; fr++) {
        for (gint fc = 0; fc < 8; fc++) {
            if (g->board[fr][fc] * g->turn > 0) {
                for (gint tr = 0; tr < 8; tr++) {
                    for (gint tc = 0; tc < 8; tc++) {
                        if (is_legal_move(g, fr, fc, tr, tc)) {
                            ChessMove m = {fr, fc, tr, tc};
                            g_array_append_val(moves, m);
                        }
                    }
                }
            }
        }
    }
    return moves;
}

static void execute_move(ChessGame* g, gint fr, gint fc, gint tr, gint tc) {
    gint p = g->board[fr][fc];
    gint type = abs(p);

    /* En passant capture */
    if (type == PIECE_PAWN && tc == g->ep_c && abs(tr - fr) == 1 && abs(tc - fc) == 1) {
        g->board[fr][tc] = 0;
    }

    /* Double pawn push sets ep_c */
    if (type == PIECE_PAWN && abs(tr - fr) == 2) {
        g->ep_c = fc;
    } else {
        g->ep_c = -1;
    }

    /* Castling rook move */
    if (type == PIECE_KING && abs(tc - fc) == 2) {
        if (tc == 6) { /* Kingside */
            g->board[tr][5] = g->board[tr][7];
            g->board[tr][7] = 0;
        } else if (tc == 2) { /* Queenside */
            g->board[tr][3] = g->board[tr][0];
            g->board[tr][0] = 0;
        }
    }

    /* Update castling rights */
    if (fr == 7 && fc == 4) { g->w_castle_k = FALSE; g->w_castle_q = FALSE; }
    if (fr == 0 && fc == 4) { g->b_castle_k = FALSE; g->b_castle_q = FALSE; }
    if (fr == 7 && fc == 7) g->w_castle_k = FALSE;
    if (fr == 7 && fc == 0) g->w_castle_q = FALSE;
    if (fr == 0 && fc == 7) g->b_castle_k = FALSE;
    if (fr == 0 && fc == 0) g->b_castle_q = FALSE;

    /* Move piece */
    g->board[tr][tc] = p;
    g->board[fr][fc] = 0;

    /* Promotion to Queen */
    if (type == PIECE_PAWN && (tr == 0 || tr == 7)) {
        g->board[tr][tc] = (g->turn > 0) ? PIECE_QUEEN : -PIECE_QUEEN;
    }

    /* Switch turn */
    g->turn = -g->turn;
    g->sel_r = -1;
    g->sel_c = -1;
    g->in_check = is_in_check(g->board, g->turn);

    GArray* next_moves = get_all_legal_moves(g);
    if (next_moves->len == 0) {
        g->game_over = TRUE;
        if (g->in_check) {
            g->message = (g->turn < 0) ? "Checkmate! White wins!" : "Checkmate! Black wins!";
        } else {
            g->message = "Stalemate! Draw!";
        }
    } else {
        g->message = (g->turn > 0) ? (g->in_check ? "White in Check!" : "White to move")
                                   : (g->in_check ? "Black in Check!" : "Black to move");
    }
    g_array_unref(next_moves);
}

/* AI Minimax evaluation */
static gint evaluate_board(const gint b[8][8]) {
    gint val = 0;
    gint piece_vals[7] = {0, 100, 320, 330, 500, 900, 20000};
    for (gint r = 0; r < 8; r++) {
        for (gint c = 0; c < 8; c++) {
            gint p = b[r][c];
            if (p != 0) {
                gint sign = (p > 0) ? 1 : -1;
                gint type = abs(p);
                val += sign * piece_vals[type];
                /* Slight center control bonus */
                if (r >= 2 && r <= 5 && c >= 2 && c <= 5) {
                    val += sign * 15;
                }
            }
        }
    }
    return val;
}

static void chess_ai_make_move(ChessGame* g) {
    if (g->game_over || g->turn > 0) return;

    GArray* moves = get_all_legal_moves(g);
    if (moves->len == 0) {
        g_array_unref(moves);
        return;
    }

    gint best_score = 999999;
    ChessMove best_move = g_array_index(moves, ChessMove, 0);

    for (guint i = 0; i < moves->len; i++) {
        ChessMove m = g_array_index(moves, ChessMove, i);
        gint temp[8][8];
        for (gint r = 0; r < 8; r++) {
            for (gint c = 0; c < 8; c++) temp[r][c] = g->board[r][c];
        }
        temp[m.to_r][m.to_c] = temp[m.from_r][m.from_c];
        temp[m.from_r][m.from_c] = 0;

        gint score = evaluate_board(temp);
        /* Black wants to minimize score */
        if (score < best_score) {
            best_score = score;
            best_move = m;
        }
    }
    g_array_unref(moves);

    execute_move(g, best_move.from_r, best_move.from_c, best_move.to_r, best_move.to_c);
}

static void chess_get_board_geometry(int width, int height, gfloat* out_ox, gfloat* out_oy, gfloat* out_sq, gfloat* out_pad) {
    gfloat avail = (width < height) ? (width * 0.92f) : (height * 0.88f);
    gfloat pad = avail * 0.04f;
    if (pad < 16.0f) pad = 16.0f;
    gfloat sq = (avail - 2.0f * pad) / 8.0f;
    if (sq < 8.0f) sq = 8.0f;

    *out_sq = sq;
    *out_pad = pad;
    *out_ox = (width - sq * 8.0f) * 0.5f;
    *out_oy = (height - sq * 8.0f) * 0.5f;
}

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static gint closed;
static void on_close(AppData* app) {
    (void)app;
    closed++;
}

typedef struct {
    GtkWidget* win;
    GtkWidget* tab;
    GtkWidget* area;
    GtkEventController* keys;
    GtkGesture* click;
} World;

static GtkEventController* controller(GtkWidget* area, GType type) {
    GListModel* list = gtk_widget_observe_controllers(area);
    GtkEventController* found = NULL;
    for (guint i = 0; i < g_list_model_get_n_items(list); i++) {
        GtkEventController* c = g_list_model_get_item(list, i);
        if (G_TYPE_CHECK_INSTANCE_TYPE(c, type)) found = c;
        g_object_unref(c);
    }
    g_object_unref(list);
    return found;
}

static gboolean press(World* w, guint keyval, GdkModifierType state) {
    gboolean done = FALSE;
    g_signal_emit_by_name(w->keys, "key-pressed", keyval, 0, state, &done);
    return done;
}

static void click(World* w, gint n, gdouble x, gdouble y, GString* s) {
    g_string_append_printf(s, " click %d %.1f,%.1f", n, x, y);
    g_signal_emit_by_name(w->click, "pressed", n, x, y);
}

/* A click on square (r, c), at random within it */
static void square(World* w, gint r, gint c, GString* s) {
    gfloat ox, oy, sq, pad;
    chess_get_board_geometry(gtk_widget_get_width(w->area), gtk_widget_get_height(w->area), &ox, &oy, &sq, &pad);
    gdouble fx = 0.1 + 0.8 * gtk_side_pick(1000) / 1000.0, fy = 0.1 + 0.8 * gtk_side_pick(1000) / 1000.0;
    click(w, 1 + (gtk_side_pick(5) == 0), ox + (c + fx) * sq, oy + (r + fy) * sq, s);
}

/* The cursor moved from the model's to (r, c) by keys, then Return or Space */
static void cursor_to(World* w, ChessGame* m, gint r, gint c, GString* s) {
    while (m->cur_r != r || m->cur_c != c) {
        guint key;
        if (m->cur_r < r) {
            key = gtk_side_pick(2) ? GDK_KEY_Down : GDK_KEY_j;
            m->cur_r++;
        } else if (m->cur_r > r) {
            key = gtk_side_pick(2) ? GDK_KEY_Up : GDK_KEY_k;
            m->cur_r--;
        } else if (m->cur_c < c) {
            key = gtk_side_pick(2) ? GDK_KEY_Right : GDK_KEY_l;
            m->cur_c++;
        } else {
            key = gtk_side_pick(2) ? GDK_KEY_Left : GDK_KEY_h;
            m->cur_c--;
        }
        g_string_append_printf(s, " %x:%d", key, press(w, key, 0));
    }
    guint key = gtk_side_pick(2) ? GDK_KEY_Return : GDK_KEY_space;
    g_string_append_printf(s, " %x:%d", key, press(w, key, 0));
}

/* What the game does on Return (the C's key handler, on the model) */
static void model_enter(ChessGame* m) {
    if (m->sel_r < 0) {
        if (m->board[m->cur_r][m->cur_c] * m->turn > 0) {
            m->sel_r = m->cur_r;
            m->sel_c = m->cur_c;
        }
    } else if (is_legal_move(m, m->sel_r, m->sel_c, m->cur_r, m->cur_c)) {
        execute_move(m, m->sel_r, m->sel_c, m->cur_r, m->cur_c);
        if (m->vs_ai && !m->game_over && m->turn < 0) chess_ai_make_move(m);
    } else {
        m->sel_r = -1;
        m->sel_c = -1;
    }
}

/* What the game does on a click on (r, c) (the C's click handler, on the model) */
static void model_click(ChessGame* m, gint r, gint c) {
    if (m->game_over || (m->vs_ai && m->turn < 0)) return;
    m->cur_r = r;
    m->cur_c = c;
    if (m->sel_r < 0) {
        if (m->board[r][c] * m->turn > 0) {
            m->sel_r = r;
            m->sel_c = c;
        }
    } else if (is_legal_move(m, m->sel_r, m->sel_c, r, c)) {
        execute_move(m, m->sel_r, m->sel_c, r, c);
        if (m->vs_ai && !m->game_over && m->turn < 0) chess_ai_make_move(m);
    } else if (m->board[r][c] * m->turn > 0) {
        m->sel_r = r;
        m->sel_c = c;
    } else {
        m->sel_r = -1;
        m->sel_c = -1;
    }
}

/* A square picked, by a click or by the cursor keys and Return */
static void pick(World* w, ChessGame* m, gboolean keys, gint r, gint c, GString* s) {
    if (keys) {
        cursor_to(w, m, r, c, s);
        model_enter(m);
    } else {
        square(w, r, c, s);
        model_click(m, r, c);
    }
}

/* The move a game plays: a mate in one when there is one, else half of
 * the time a special one (en passant, castling, promotion) when there is
 * one, else a capture half of the time, else any */
static ChessMove pick_move(ChessGame* m) {
    GArray* moves = get_all_legal_moves(m);
    ChessMove best = g_array_index(moves, ChessMove, gtk_side_pick(moves->len));
    gboolean capture = gtk_side_pick(2) == 0, special = gtk_side_pick(2) == 0;
    for (guint i = 0; i < moves->len; i++) {
        ChessMove mv = g_array_index(moves, ChessMove, i);
        ChessGame t = *m;
        execute_move(&t, mv.from_r, mv.from_c, mv.to_r, mv.to_c);
        if (t.game_over && t.in_check) {
            best = mv;
            break;
        }
        gint type = abs(m->board[mv.from_r][mv.from_c]);
        if (special && ((type == PIECE_PAWN && mv.from_c != mv.to_c && m->board[mv.to_r][mv.to_c] == 0) ||
                        (type == PIECE_KING && abs(mv.to_c - mv.from_c) == 2) ||
                        (type == PIECE_PAWN && (mv.to_r == 0 || mv.to_r == 7)))) {
            best = mv;
            special = FALSE;
            capture = FALSE;
        }
        if (capture && m->board[mv.to_r][mv.to_c] != 0 && gtk_side_pick(3) == 0) {
            best = mv;
            capture = FALSE;
        }
    }
    g_array_unref(moves);
    return best;
}

/* A game from a restart (the model's mode vs_ai), up to n turns: a move
 * picked, or tries (a random piece to a random square, castling), each
 * as the game takes it (moved, picked, dropped) */
static void game(World* w, gboolean vs_ai, gint n, GString* s) {
    ChessGame m = {0};
    m.vs_ai = vs_ai;
    chess_init_board(&m);
    g_string_append_printf(s, " R:%d", press(w, gtk_side_pick(2) ? GDK_KEY_r : GDK_KEY_R, 0));
    gboolean keys = gtk_side_pick(3) == 0;
    if (!vs_ai && gtk_side_pick(3) == 0) {
        /* two players: an opening to White in check with castling open
         * (1. e3 a6 2. Nf3 a5 3. Be2 e6 4. d4 Bb4+), or to Black taking en
         * passant (1. a3 d5 2. h3 d4 3. e4 dxe3) */
        static const gint CHECK[][4] = {{6, 4, 5, 4}, {1, 0, 2, 0}, {7, 6, 5, 5}, {2, 0, 3, 0},
                                        {7, 5, 6, 4}, {1, 4, 2, 4}, {6, 3, 4, 3}, {0, 5, 4, 1}, {-1}};
        static const gint PASSANT[][4] = {{6, 0, 5, 0}, {1, 3, 3, 3}, {6, 7, 5, 7}, {3, 3, 4, 3},
                                          {6, 4, 4, 4}, {4, 3, 5, 4}, {-1}};
        gboolean check = gtk_side_pick(2);
        const gint(*opening)[4] = check ? CHECK : PASSANT;
        g_string_append_printf(s, " opening %s", check ? "check" : "en passant");
        for (gint i = 0; opening[i][0] >= 0; i++) {
            pick(w, &m, keys, opening[i][0], opening[i][1], s);
            pick(w, &m, keys, opening[i][2], opening[i][3], s);
        }
    }
    gint k = 0;
    for (; k < n && !m.game_over; k++) {
        gint home = m.turn > 0 ? 7 : 0;
        gboolean rights = m.turn > 0 ? (m.w_castle_k || m.w_castle_q) : (m.b_castle_k || m.b_castle_q);
        if (m.sel_r < 0 && m.board[home][4] == m.turn * 6 && rights && gtk_side_pick(m.in_check ? 2 : 6) == 0) {
            /* castling tried */
            g_string_append(s, " castle?");
            pick(w, &m, keys, home, 4, s);
            pick(w, &m, keys, home, gtk_side_pick(2) ? 6 : 2, s);
        } else if (gtk_side_pick(5) == 0) {
            /* a random piece of the side to move, to a random square */
            g_string_append(s, " try?");
            for (gint t = 0; t < 1000; t++) {
                gint r = gtk_side_pick(8), c = gtk_side_pick(8);
                if (m.board[r][c] * m.turn > 0) {
                    if (m.sel_r < 0 || !keys) pick(w, &m, keys, r, c, s);
                    break;
                }
            }
            pick(w, &m, keys, gtk_side_pick(8), gtk_side_pick(8), s);
        } else {
            if (m.sel_r >= 0) {
                /* dropped first (Return on an empty square of no move, or
                 * the picked piece itself) */
                pick(w, &m, keys, m.sel_r, m.sel_c, s);
                if (!keys && m.sel_r >= 0) pick(w, &m, TRUE, m.sel_r, m.sel_c, s);
            }
            ChessMove mv = pick_move(&m);
            if (gtk_side_pick(10) == 0) {
                /* another own piece picked first */
                gint r = gtk_side_pick(8), c = gtk_side_pick(8);
                if (m.board[r][c] * m.turn > 0) {
                    pick(w, &m, keys, r, c, s);
                    if (keys) pick(w, &m, keys, r, c, s); /* dropped: Return on itself */
                }
            }
            pick(w, &m, keys, mv.from_r, mv.from_c, s);
            pick(w, &m, keys, mv.to_r, mv.to_c, s);
        }
        const gchar* shown = gtk_label_get_text(GTK_LABEL(widget_dump_nth(gtk_widget_get_first_child(w->tab), GTK_TYPE_LABEL, 1)));
        g_string_append_printf(s, " [%s]", shown);
        if (g_strcmp0(shown, m.message) != 0) {
            g_string_append(s, " (model off)");
            break;
        }
    }
    g_string_append_printf(s, " %d turns%s", k, m.game_over ? ", over" : "");
}

static void state(World* w, GString* s) {
    gchar* dump = widget_dump(w->tab);
    g_string_append(s, dump);
    g_free(dump);
    gchar* render = widget_dump_render(w->area);
    g_string_append_printf(s, "%s focus %d closed %d\n", render, gtk_window_get_focus(GTK_WINDOW(w->win)) == w->area,
                           closed);
    g_free(render);
}

static const guint KEYS[] = {
    GDK_KEY_Left, GDK_KEY_h, GDK_KEY_Right, GDK_KEY_l, GDK_KEY_Up, GDK_KEY_k, GDK_KEY_Down, GDK_KEY_j,
    GDK_KEY_Return, GDK_KEY_space, GDK_KEY_r, GDK_KEY_R, GDK_KEY_w, GDK_KEY_W, GDK_KEY_q, GDK_KEY_Q,
    GDK_KEY_x, GDK_KEY_Escape, GDK_KEY_KP_Enter,
};

static void run(guint rounds) {
    g_object_set(gtk_settings_get_default(), "gtk-enable-animations", FALSE, "gtk-cursor-blink", FALSE, NULL);
    static const GdkModifierType MODS[] = {0, 0, 0, 0, GDK_CONTROL_MASK, GDK_SHIFT_MASK, GDK_ALT_MASK};
    for (guint round = 0; round < rounds; round++) {
        World w = {0};
        AppData* app = g_new0(AppData, 1);
        app_events_subscribe(app, APP_EVENT_CLOSE_TAB, on_close);
        closed = 0;
        gboolean vs_ai = TRUE;
        w.tab = CALL(game_chess_create_tab)(app);
        w.area = g_object_get_data(G_OBJECT(w.tab), "game-focus-widget");
        w.keys = controller(w.area, GTK_TYPE_EVENT_CONTROLLER_KEY);
        w.click = GTK_GESTURE(controller(w.area, GTK_TYPE_GESTURE_CLICK));
        w.win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(w.win), 300 + gtk_side_pick(700), 250 + gtk_side_pick(500));
        gtk_window_set_child(GTK_WINDOW(w.win), w.tab);
        gtk_window_present(GTK_WINDOW(w.win));
        gtk_side_wait(w.win, 100);
        GString* s = g_string_new("build\n");
        state(&w, s);
        gchar* label = g_strdup_printf("round %u build", round);
        gtk_side_record(label, s->str);
        g_free(label);
        g_string_truncate(s, 0);
        gint steps = 10 + gtk_side_pick(30);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(15);
            g_string_append_printf(s, "step %d: ", what);
            switch (what) {
            case 0:
            case 1:
            case 2:
            case 3:
            case 4: { /* a key */
                guint keyval = KEYS[gtk_side_pick(G_N_ELEMENTS(KEYS))];
                GdkModifierType mods = MODS[gtk_side_pick(G_N_ELEMENTS(MODS))];
                g_string_append_printf(s, "key %x mods %x -> %d", keyval, mods, press(&w, keyval, mods));
                break;
            }
            case 5:
            case 6: { /* a click anywhere */
                g_string_append(s, "click:");
                click(&w, 1 + gtk_side_pick(2), gtk_side_pick(900) - 10, gtk_side_pick(700) - 10, s);
                break;
            }
            case 7:
            case 8: { /* clicks on squares */
                g_string_append(s, "squares:");
                for (gint k = 0, n = 1 + gtk_side_pick(4); k < n; k++) square(&w, gtk_side_pick(8), gtk_side_pick(8), s);
                break;
            }
            case 9: { /* a button of the header: Mode, New Game */
                GtkWidget* header = gtk_widget_get_first_child(w.tab);
                gint which = gtk_side_pick(2);
                GtkWidget* btn = widget_dump_nth(header, GTK_TYPE_BUTTON, which);
                g_string_append_printf(s, "button %d", which);
                gtk_window_set_focus(GTK_WINDOW(w.win), NULL);
                g_signal_emit_by_name(btn, "clicked");
                if (which == 0) vs_ai = !vs_ai;
                break;
            }
            case 10: { /* resized */
                gint width = 200 + gtk_side_pick(800), height = 200 + gtk_side_pick(600);
                g_string_append_printf(s, "size %dx%d", width, height);
                gtk_window_set_default_size(GTK_WINDOW(w.win), width, height);
                break;
            }
            default: { /* a game */
                gint n = gtk_side_pick(4) == 0 ? 300 : 5 + gtk_side_pick(60);
                g_string_append_printf(s, "game %d%s:", n, vs_ai ? " vs AI" : "");
                game(&w, vs_ai, n, s);
                break;
            }
            }
            gtk_side_wait(w.win, 20);
            g_string_append_c(s, '\n');
            state(&w, s);
            label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_truncate(s, 0);
        }
        g_string_free(s, TRUE);
        gtk_window_destroy(GTK_WINDOW(w.win));
        gtk_side_wait(NULL, 30);
        /* app kept: freed with its events at the end of the process */
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "game_chess", run);
}
