/* Differential test of game_tetris (tools/rust_difftest.sh
 * src/games/game_tetris.c), on the frame of gtk_side.h.
 *
 * The game's 500 ms timer is the harness's to fire: held (its ready time
 * never), then fired at will (ready at once, run, held again), so that both
 * sides tick the same number of times. The pieces come from rand(): each
 * round seeds it the same way on both sides. Each round: an AppData (its
 * close-tab events counted), the tab in a window of random size (the hold
 * box shown or not). Random steps: keys with random modifiers (moves,
 * rotation with wall kicks, soft and hard drops, hold, pause, restart,
 * Ctrl+W, Ctrl+Q, others), a burst of hard drops (lines cleared, the game
 * lost), planned games (rand() followed by a model of the game: pieces
 * placed where they clear lines, levels up), holds (rotated pieces held
 * and swapped), ticks (1 to 40), the Pause and Restart buttons, the window
 * resized, the tab hidden and shown (no tick while unmapped). Compared
 * after each step: the key handler's return value, the tab's widget tree
 * (score and status labels), the drawing area's render, whether it has
 * the focus, the close-tab events; every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "games/game_tetris.h"
#include "core/app_events.h"
#include "gtk_side.h"

#include <stdlib.h>

GtkWidget* c_game_tetris_create_tab(AppData* app);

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
    GSource* timer;
} World;

/* The game's timer: the source whose data is the game's */
static GSource* find_timer(GtkWidget* tab, const gchar* key) {
    gpointer data = g_object_get_data(G_OBJECT(tab), key);
    return data != NULL ? g_main_context_find_source_by_user_data(NULL, data) : NULL;
}

static void fire(World* w, gint n) {
    for (gint i = 0; i < n && w->timer != NULL; i++) {
        g_source_set_ready_time(w->timer, 0);
        gint64 end = g_get_monotonic_time() + G_USEC_PER_SEC;
        /* Run: its dispatch sets the next expiration */
        while (g_source_get_ready_time(w->timer) == 0 && g_get_monotonic_time() < end) g_main_context_iteration(NULL, FALSE);
        g_source_set_ready_time(w->timer, -1);
    }
}

static GtkEventController* key_controller(GtkWidget* area) {
    GListModel* list = gtk_widget_observe_controllers(area);
    GtkEventController* found = NULL;
    for (guint i = 0; i < g_list_model_get_n_items(list); i++) {
        GtkEventController* c = g_list_model_get_item(list, i);
        if (GTK_IS_EVENT_CONTROLLER_KEY(c)) found = c;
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


/* A model of the game for the planned steps: from a restart with rand()
 * seeded by the harness (its sequence followed with random_r()), pieces
 * placed by hard drops only, where they clear lines */
static const gint SHAPES[7][4][4][4] = {
    {{{0,0,0,0},{1,1,1,1},{0,0,0,0},{0,0,0,0}}, {{0,0,1,0},{0,0,1,0},{0,0,1,0},{0,0,1,0}},
     {{0,0,0,0},{0,0,0,0},{1,1,1,1},{0,0,0,0}}, {{0,1,0,0},{0,1,0,0},{0,1,0,0},{0,1,0,0}}},
    {{{2,0,0,0},{2,2,2,0},{0,0,0,0},{0,0,0,0}}, {{0,2,2,0},{0,2,0,0},{0,2,0,0},{0,0,0,0}},
     {{0,0,0,0},{2,2,2,0},{0,0,2,0},{0,0,0,0}}, {{0,2,0,0},{0,2,0,0},{2,2,0,0},{0,0,0,0}}},
    {{{0,0,3,0},{3,3,3,0},{0,0,0,0},{0,0,0,0}}, {{0,3,0,0},{0,3,0,0},{0,3,3,0},{0,0,0,0}},
     {{0,0,0,0},{3,3,3,0},{3,0,0,0},{0,0,0,0}}, {{3,3,0,0},{0,3,0,0},{0,3,0,0},{0,0,0,0}}},
    {{{0,4,4,0},{0,4,4,0},{0,0,0,0},{0,0,0,0}}, {{0,4,4,0},{0,4,4,0},{0,0,0,0},{0,0,0,0}},
     {{0,4,4,0},{0,4,4,0},{0,0,0,0},{0,0,0,0}}, {{0,4,4,0},{0,4,4,0},{0,0,0,0},{0,0,0,0}}},
    {{{0,5,5,0},{5,5,0,0},{0,0,0,0},{0,0,0,0}}, {{0,5,0,0},{0,5,5,0},{0,0,5,0},{0,0,0,0}},
     {{0,0,0,0},{0,5,5,0},{5,5,0,0},{0,0,0,0}}, {{5,0,0,0},{5,5,0,0},{0,5,0,0},{0,0,0,0}}},
    {{{0,6,0,0},{6,6,6,0},{0,0,0,0},{0,0,0,0}}, {{0,6,0,0},{0,6,6,0},{0,6,0,0},{0,0,0,0}},
     {{0,0,0,0},{6,6,6,0},{0,6,0,0},{0,0,0,0}}, {{0,6,0,0},{6,6,0,0},{0,6,0,0},{0,0,0,0}}},
    {{{7,7,0,0},{0,7,7,0},{0,0,0,0},{0,0,0,0}}, {{0,0,7,0},{0,7,7,0},{0,7,0,0},{0,0,0,0}},
     {{0,0,0,0},{7,7,0,0},{0,7,7,0},{0,0,0,0}}, {{0,7,0,0},{7,7,0,0},{7,0,0,0},{0,0,0,0}}},
};

typedef struct {
    gint board[20][10];
    gint piece, next, rot, x, y;
    gboolean over;
    struct random_data rnd;
    gchar state[128];
} Model;

static gint model_rand(Model* m) {
    gint32 v = 0;
    random_r(&m->rnd, &v);
    return v;
}

static gboolean model_fits(const gint b[20][10], gint piece, gint rot, gint px, gint py) {
    for (gint r = 0; r < 4; r++) {
        for (gint c = 0; c < 4; c++) {
            if (SHAPES[piece - 1][rot][r][c] == 0) continue;
            gint bx = px + c, by = py + r;
            if (bx < 0 || bx >= 10 || by >= 20) return FALSE;
            if (by >= 0 && b[by][bx] != 0) return FALSE;
        }
    }
    return TRUE;
}

static void model_spawn(Model* m) {
    m->piece = m->next;
    m->next = 1 + model_rand(m) % 7;
    m->rot = 0;
    m->x = 3;
    m->y = 0;
    if (!model_fits(m->board, m->piece, 0, 3, 0)) m->over = TRUE;
}

/* The piece dropped at (rot, x) on b: the lines it clears, b changed */
static gint model_drop(gint b[20][10], gint piece, gint rot, gint x) {
    gint y = 0;
    while (model_fits(b, piece, rot, x, y + 1)) y++;
    for (gint r = 0; r < 4; r++) {
        for (gint c = 0; c < 4; c++) {
            if (SHAPES[piece - 1][rot][r][c] != 0 && y + r >= 0 && y + r < 20) b[y + r][x + c] = piece;
        }
    }
    gint lines = 0;
    for (gint r = 19; r >= 0; r--) {
        gboolean full = TRUE;
        for (gint c = 0; c < 10; c++) full = full && b[r][c] != 0;
        if (!full) continue;
        lines++;
        for (gint k = r; k > 0; k--) memcpy(b[k], b[k - 1], sizeof b[k]);
        memset(b[0], 0, sizeof b[0]);
        r++;
    }
    return lines;
}

static gint model_score(const gint b[20][10], gint lines) {
    gint holes = 0, height = 0;
    for (gint c = 0; c < 10; c++) {
        gboolean seen = FALSE;
        for (gint r = 0; r < 20; r++) {
            if (b[r][c] != 0) {
                if (!seen) height += 20 - r;
                seen = TRUE;
            } else if (seen) {
                holes++;
            }
        }
    }
    return lines * 100 - holes * 30 - height;
}

/* Rotations then moves as the keys do (rotation with the wall kicks):
 * the keys pressed, FALSE when the target is not reached */
static gboolean model_place(Model* m, gint rot, gint x, GArray* keys) {
    gint r = m->rot, px = m->x;
    for (gint k = 0; k < rot; k++) {
        gint nr = (r + 1) % 4;
        static const gint KICKS[5] = {0, -1, 1, -2, 2};
        gboolean done = FALSE;
        for (gint i = 0; i < 5 && !done; i++) {
            if (model_fits(m->board, m->piece, nr, px + KICKS[i], m->y)) {
                r = nr;
                px += KICKS[i];
                done = TRUE;
            }
        }
        guint up = GDK_KEY_Up;
        g_array_append_val(keys, up);
    }
    while (px != x) {
        gint step = x > px ? 1 : -1;
        if (!model_fits(m->board, m->piece, r, px + step, m->y)) return FALSE;
        px += step;
        guint key = step > 0 ? GDK_KEY_Right : GDK_KEY_Left;
        g_array_append_val(keys, key);
    }
    return r == rot;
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
    GDK_KEY_Left, GDK_KEY_h, GDK_KEY_a, GDK_KEY_A, GDK_KEY_Right, GDK_KEY_l, GDK_KEY_d, GDK_KEY_D, GDK_KEY_Up,
    GDK_KEY_k, GDK_KEY_w, GDK_KEY_W, GDK_KEY_Down, GDK_KEY_j, GDK_KEY_s, GDK_KEY_S, GDK_KEY_space, GDK_KEY_c,
    GDK_KEY_C, GDK_KEY_Shift_L, GDK_KEY_Shift_R, GDK_KEY_p, GDK_KEY_P, GDK_KEY_r, GDK_KEY_R, GDK_KEY_q, GDK_KEY_Q,
    GDK_KEY_x, GDK_KEY_Return, GDK_KEY_Escape,
};

static void run(guint rounds) {
    g_object_set(gtk_settings_get_default(), "gtk-enable-animations", FALSE, "gtk-cursor-blink", FALSE, NULL);
    static const GdkModifierType MODS[] = {0, 0, 0, 0, GDK_CONTROL_MASK, GDK_SHIFT_MASK, GDK_ALT_MASK};
    for (guint round = 0; round < rounds; round++) {
        World w = {0};
        AppData* app = g_new0(AppData, 1);
        app_events_subscribe(app, APP_EVENT_CLOSE_TAB, on_close);
        closed = 0;
        srand((guint)gtk_side_pick(1 << 30));
        w.tab = CALL(game_tetris_create_tab)(app);
        w.area = g_object_get_data(G_OBJECT(w.tab), "game-focus-widget");
        w.keys = key_controller(w.area);
        w.timer = find_timer(w.tab, "tetris-data");
        g_source_set_ready_time(w.timer, -1);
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
            gint what = gtk_side_pick(16);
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
            case 5: { /* hard drops after moves, sweeping the width (lines cleared) or at random */
                gint n = 1 + gtk_side_pick(24);
                gboolean sweep = gtk_side_pick(2);
                g_string_append_printf(s, "drops %d sweep %d:", n, sweep);
                for (gint k = 0; k < n; k++) {
                    gint side = sweep ? (k * 3) % 10 - 4 : gtk_side_pick(9) - 4;
                    for (gint m = 0; m < ABS(side); m++) press(&w, side < 0 ? GDK_KEY_Left : GDK_KEY_Right, 0);
                    if (!sweep && gtk_side_pick(3) == 0) press(&w, GDK_KEY_Up, 0);
                    g_string_append_printf(s, " %d", press(&w, GDK_KEY_space, 0));
                }
                break;
            }
            case 6:
            case 7:
            case 8: { /* ticks */
                gint n = 1 + gtk_side_pick(40);
                g_string_append_printf(s, "ticks %d", n);
                fire(&w, n);
                break;
            }
            case 9: { /* a button of the header */
                GtkWidget* header = gtk_widget_get_first_child(w.tab);
                gint which = gtk_side_pick(2);
                GtkWidget* btn = widget_dump_nth(header, GTK_TYPE_BUTTON, which);
                g_string_append_printf(s, "button %d", which);
                gtk_window_set_focus(GTK_WINDOW(w.win), NULL);
                g_signal_emit_by_name(btn, "clicked");
                break;
            }
            case 10: { /* resized */
                gint width = 200 + gtk_side_pick(800), height = 200 + gtk_side_pick(600);
                g_string_append_printf(s, "size %dx%d", width, height);
                gtk_window_set_default_size(GTK_WINDOW(w.win), width, height);
                break;
            }
            case 11: { /* hidden: ticks do nothing; shown again */
                g_string_append(s, "hidden ticks");
                gtk_widget_set_visible(w.tab, FALSE);
                gtk_side_wait(w.win, 30);
                fire(&w, 1 + gtk_side_pick(5));
                gtk_widget_set_visible(w.tab, TRUE);
                break;
            }
            case 12: { /* planned: restart with rand() seeded, then drops that clear lines */
                guint seed = (guint)gtk_side_pick(1 << 30);
                Model m;
                memset(&m, 0, sizeof m);
                initstate_r(seed, m.state, sizeof m.state, &m.rnd);
                srand(seed);
                press(&w, GDK_KEY_r, 0);
                m.next = 1 + model_rand(&m) % 7;
                model_spawn(&m);
                gint n = 5 + gtk_side_pick(60), cleared = 0;
                for (gint k = 0; k < n && !m.over; k++) {
                    gint best = G_MININT, best_rot = 0, best_x = 3;
                    for (gint rot = 0; rot < 4; rot++) {
                        for (gint x = -3; x < 10; x++) {
                            gint b[20][10];
                            memcpy(b, m.board, sizeof b);
                            GArray* keys = g_array_new(FALSE, FALSE, sizeof(guint));
                            Model probe = m;
                            gboolean ok = model_place(&probe, rot, x, keys) && model_fits(b, m.piece, rot, x, 0);
                            g_array_unref(keys);
                            if (!ok) continue;
                            gint lines = model_drop(b, m.piece, rot, x);
                            gint score = model_score(b, lines);
                            if (score > best) {
                                best = score;
                                best_rot = rot;
                                best_x = x;
                            }
                        }
                    }
                    GArray* keys = g_array_new(FALSE, FALSE, sizeof(guint));
                    model_place(&m, best_rot, best_x, keys);
                    for (guint i = 0; i < keys->len; i++) press(&w, g_array_index(keys, guint, i), 0);
                    g_array_unref(keys);
                    press(&w, GDK_KEY_space, 0);
                    cleared += model_drop(m.board, m.piece, best_rot, best_x);
                    model_spawn(&m);
                }
                g_string_append_printf(s, "planned %d drops, %d lines (model)", n, cleared);
                break;
            }
            case 13: { /* holds: pieces rotated, then held or swapped with the one held */
                gint n = 2 + gtk_side_pick(10);
                g_string_append_printf(s, "holds %d:", n);
                for (gint k = 0; k < n; k++) {
                    for (gint r = gtk_side_pick(4); r > 0; r--) press(&w, GDK_KEY_Up, 0);
                    static const guint HOLD[] = {GDK_KEY_c, GDK_KEY_C, GDK_KEY_Shift_L, GDK_KEY_Shift_R};
                    g_string_append_printf(s, " %d", press(&w, HOLD[gtk_side_pick(4)], 0));
                    if (gtk_side_pick(2) == 0) press(&w, GDK_KEY_space, 0);
                    fire(&w, gtk_side_pick(3));
                }
                break;
            }
            default: { /* a few moves and ticks in a row */
                g_string_append(s, "play:");
                for (gint k = 0, n = 2 + gtk_side_pick(8); k < n; k++) {
                    guint keyval = KEYS[gtk_side_pick(17)];
                    g_string_append_printf(s, " %d", press(&w, keyval, 0));
                    fire(&w, gtk_side_pick(3));
                }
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
    return gtk_side_main(argc, argv, "game_tetris", run);
}
