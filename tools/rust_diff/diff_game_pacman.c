/* Differential test of game_pacman (tools/rust_difftest.sh
 * src/games/game_pacman.c), on the frame of gtk_side.h.
 *
 * The game's 33 ms timer is the harness's to fire: held (its ready time
 * never), then fired at will (ready at once, run, held again), so that both
 * sides tick the same number of times. Each round: an AppData (its
 * close-tab events counted), the tab in a window of random size. Random
 * steps: keys with random modifiers (directions, pause, restart, Ctrl+W,
 * Ctrl+Q, others), ticks (1 to 60), play (random turns between ticks),
 * planned play (from a restart, Pac-Man steered by a model of the game in
 * the harness, each move tried 40 ticks ahead: up to all the pellets he
 * can reach eaten, energizers, ghosts frightened and eaten, lives lost,
 * games over; no level is cleared: 4 pellets of the maze, (15,16),
 * (15,17), (16,17), (17,17), are walled in), the Pause and Restart
 * buttons, the window resized, the tab hidden and shown (no tick while
 * unmapped). Compared after each step: the key handler's return value, the
 * tab's widget tree (score and status labels), the drawing area's render,
 * whether it has the focus, the close-tab events; every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "games/game_pacman.h"
#include "core/app_events.h"
#include "gtk_side.h"

#include <math.h>
#include <stdlib.h>

GtkWidget* c_game_pacman_create_tab(AppData* app);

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

/* A model of the game: the same steps in gfloat as the game (Pac-Man,
 * the pellets, the ghosts chasing, frightened and eaten); the planner
 * steers to the nearest pellet away from the ghosts chasing. Deaths are
 * also read from the lives label, so that the model follows the game. */
#define COLS 19
#define ROWS 21
static const gchar* MAP[ROWS] = {
    "###################", "#*.......#.......*#", "#.##.###.#.###.##.#", "#.................#",
    "#.##.#.#####.#.##.#", "#....#...#...#....#", "####.### # ###.####", "   #.#       #.#   ",
    "####.# ##=## #.####", "    .  #   #  .    ", "####.# ##### #.####", "   #.#       #.#   ",
    "####.# ##### #.####", "#........#........#", "#.##.###.#.###.##.#", "#*..#.... .....#.*#",
    "###.#.#.#####.#.###", "#.....#...#...#...#", "#.#######.#.#######", "#.................#",
    "###################",
};
enum { NONE, UP, DOWN, LEFT, RIGHT };
enum { CHASE, FRIGHT, EATEN };
typedef struct {
    gfloat x, y, hx, hy;
    gint dir, state;
} Ghost;
typedef struct {
    gchar map[ROWS][COLS];
    gint dots;
    gfloat x, y;
    gint dir, next;
    Ghost ghosts[4];
    gint fright;
    gboolean dead;
} Model;

static void model_level(Model* m) {
    m->dots = 0;
    for (gint r = 0; r < ROWS; r++) {
        for (gint c = 0; c < COLS; c++) {
            m->map[r][c] = MAP[r][c];
            if (MAP[r][c] == '.' || MAP[r][c] == '*') m->dots++;
        }
    }
    m->x = 9.0f;
    m->y = 15.0f;
    m->dir = m->next = NONE;
    static const gfloat SX[4] = {9.0f, 8.0f, 9.0f, 10.0f}, SY[4] = {7.0f, 9.0f, 9.0f, 9.0f};
    for (gint i = 0; i < 4; i++) {
        m->ghosts[i] = (Ghost){SX[i], SY[i], SX[i], SY[i], i == 0 ? LEFT : UP, CHASE};
    }
    m->fright = 0;
}

static gboolean model_wall(const Model* m, gint x, gint y) {
    if (x < 0 || x >= COLS || y < 0 || y >= ROWS) return FALSE;
    return m->map[y][x] == '#' || m->map[y][x] == '=';
}

static gboolean model_can_move(const Model* m, gfloat x, gfloat y, gint dir) {
    gfloat nx = x, ny = y;
    switch (dir) {
    case UP: ny -= 0.5f; break;
    case DOWN: ny += 0.5f; break;
    case LEFT: nx -= 0.5f; break;
    case RIGHT: nx += 0.5f; break;
    default: return FALSE;
    }
    gint gx = (gint)floorf(nx + 0.5f), gy = (gint)floorf(ny + 0.5f);
    if (gx < 0 || gx >= COLS) return TRUE;
    if (gy < 0 || gy >= ROWS) return FALSE;
    return !model_wall(m, gx, gy);
}

static void model_ghost_dir(const Model* m, Ghost* gh) {
    gint gx = (gint)floorf(gh->x + 0.5f), gy = (gint)floorf(gh->y + 0.5f);
    if (fabsf(gh->x - gx) > 0.1f || fabsf(gh->y - gy) > 0.1f) return;
    static const gint DIRS[4] = {UP, LEFT, DOWN, RIGHT};
    gint opp = gh->dir == UP ? DOWN : gh->dir == DOWN ? UP : gh->dir == LEFT ? RIGHT : gh->dir == RIGHT ? LEFT : NONE;
    gint best_dir = gh->dir;
    gfloat best = gh->state == FRIGHT ? -1.0f : 1e9f;
    gfloat tx = gh->state == EATEN ? gh->hx : m->x, ty = gh->state == EATEN ? gh->hy : m->y;
    for (gint i = 0; i < 4; i++) {
        gint d = DIRS[i];
        if (d == opp) continue;
        gint nx = gx + (d == LEFT ? -1 : d == RIGHT ? 1 : 0), ny = gy + (d == UP ? -1 : d == DOWN ? 1 : 0);
        if (nx < 0 || nx >= COLS || ny < 0 || ny >= ROWS || model_wall(m, nx, ny)) continue;
        gfloat dist = (nx - tx) * (nx - tx) + (ny - ty) * (ny - ty);
        if (gh->state == FRIGHT ? (dist > best || best < 0) : dist < best) {
            best = dist;
            best_dir = d;
        }
    }
    gh->dir = best_dir;
}

/* A tick (dead set once the game is over) */
static void model_step(Model* m, gint* lives) {
    if (m->next != NONE && model_can_move(m, m->x, m->y, m->next)) {
        m->dir = m->next;
        m->next = NONE;
    }
    if (model_can_move(m, m->x, m->y, m->dir)) {
        if (m->dir == UP) m->y -= 0.16f;
        else if (m->dir == DOWN) m->y += 0.16f;
        else if (m->dir == LEFT) m->x -= 0.16f;
        else if (m->dir == RIGHT) m->x += 0.16f;
    }
    gfloat right_end = COLS - 0.5f;
    if (m->x < -0.5f) m->x = right_end;
    else if (m->x > right_end) m->x = -0.5f;
    gint gx = (gint)floorf(m->x + 0.5f), gy = (gint)floorf(m->y + 0.5f);
    if (gx >= 0 && gx < COLS && gy >= 0 && gy < ROWS) {
        if (m->map[gy][gx] == '.') {
            m->map[gy][gx] = ' ';
            m->dots--;
        } else if (m->map[gy][gx] == '*') {
            m->map[gy][gx] = ' ';
            m->dots--;
            m->fright = 200;
            for (gint i = 0; i < 4; i++) {
                if (m->ghosts[i].state != EATEN) m->ghosts[i].state = FRIGHT;
            }
        }
    }
    if (m->fright > 0 && --m->fright == 0) {
        for (gint i = 0; i < 4; i++) {
            if (m->ghosts[i].state == FRIGHT) m->ghosts[i].state = CHASE;
        }
    }
    for (gint i = 0; i < 4; i++) {
        Ghost* gh = &m->ghosts[i];
        gfloat speed = gh->state == FRIGHT ? 0.08f : gh->state == EATEN ? 0.24f : 0.13f;
        model_ghost_dir(m, gh);
        if (gh->dir == UP) gh->y -= speed;
        else if (gh->dir == DOWN) gh->y += speed;
        else if (gh->dir == LEFT) gh->x -= speed;
        else if (gh->dir == RIGHT) gh->x += speed;
        if (gh->x < -0.5f) gh->x = right_end;
        else if (gh->x > right_end) gh->x = -0.5f;
        if (gh->state == EATEN && fabsf(gh->x - gh->hx) < 0.5f && fabsf(gh->y - gh->hy) < 0.5f) gh->state = CHASE;
        if (fabsf(gh->x - m->x) < 0.6f && fabsf(gh->y - m->y) < 0.6f) {
            if (gh->state == FRIGHT) {
                gh->state = EATEN;
            } else if (gh->state == CHASE) {
                if (--*lives <= 0) {
                    m->dead = TRUE;
                } else {
                    m->x = 9.0f;
                    m->y = 15.0f;
                    m->dir = m->next = NONE;
                }
            }
        }
    }
    if (m->dots <= 0) model_level(m);
}

/* The first move towards the nearest pellet (breadth first, the tunnel
 * wrapping; careful: not by the cells near a ghost chasing), NONE when
 * there is none */
static gboolean model_danger(const Model* m, gint x, gint y) {
    for (gint i = 0; i < 4; i++) {
        const Ghost* gh = &m->ghosts[i];
        if (gh->state == CHASE && fabsf(gh->x - x) + fabsf(gh->y - y) < 3.0f) return TRUE;
    }
    return FALSE;
}

static gint model_plan(const Model* m, gboolean careful) {
    gint sx = (gint)floorf(m->x + 0.5f), sy = (gint)floorf(m->y + 0.5f);
    sx = (sx % COLS + COLS) % COLS;
    if (sy < 0 || sy >= ROWS) return NONE;
    gint first[ROWS][COLS];
    gboolean seen[ROWS][COLS] = {{FALSE}};
    gint queue[ROWS * COLS], head = 0, tail = 0;
    seen[sy][sx] = TRUE;
    first[sy][sx] = NONE;
    queue[tail++] = sy * COLS + sx;
    static const gint DX[5] = {0, 0, 0, -1, 1}, DY[5] = {0, -1, 1, 0, 0};
    while (head < tail) {
        gint cy = queue[head] / COLS, cx = queue[head] % COLS;
        head++;
        if ((m->map[cy][cx] == '.' || m->map[cy][cx] == '*') && first[cy][cx] != NONE) return first[cy][cx];
        for (gint d = UP; d <= RIGHT; d++) {
            gint nx = ((cx + DX[d]) % COLS + COLS) % COLS, ny = cy + DY[d];
            if (ny < 0 || ny >= ROWS || seen[ny][nx] || model_wall(m, nx, ny)) continue;
            if (careful && model_danger(m, nx, ny)) continue;
            seen[ny][nx] = TRUE;
            first[ny][nx] = first[cy][cx] != NONE ? first[cy][cx] : d;
            queue[tail++] = ny * COLS + nx;
        }
    }
    return NONE;
}

/* The move to make: each one tried on a copy of the model for 40 ticks
 * (then steered carefully), the one that loses no life and eats most
 * (the careful plan on a tie) */
static gint model_choose(const Model* m, gint lives) {
    gint best = NONE, best_score = G_MININT;
    /* the careful plan first: kept on a tie */
    gint planned = model_plan(m, TRUE);
    gint order[6] = {planned, NONE, UP, DOWN, LEFT, RIGHT};
    for (gint o = 0; o < 6; o++) {
        gint d = order[o];
        if (o > 0 && d == planned) continue;
        Model t = *m;
        gint l = lives, dots = t.dots, score = 0;
        if (d != NONE) t.next = d;
        for (gint k = 0; k < 40; k++) {
            if (k > 0) {
                gint p = model_plan(&t, TRUE);
                if (p != NONE && p != t.dir) t.next = p;
            }
            gint before = t.dots;
            model_step(&t, &l);
            if (t.dots < before) score += 10 * (40 - k);
            if (l < lives) {
                score -= 100000 - k;
                break;
            }
        }
        if (t.dots > dots + 100) score += 100000; /* a level cleared */
        if (score > best_score) {
            best_score = score;
            best = d;
        }
    }
    return best;
}

static gint lives_of(World* w) {
    GtkWidget* header = gtk_widget_get_first_child(w->tab);
    const gchar* text = gtk_label_get_text(GTK_LABEL(gtk_widget_get_next_sibling(gtk_widget_get_first_child(header))));
    const gchar* at = strstr(text, "Lives: ");
    return at != NULL ? atoi(at + 7) : -1;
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
    GDK_KEY_Up, GDK_KEY_w, GDK_KEY_W, GDK_KEY_k, GDK_KEY_Down, GDK_KEY_s, GDK_KEY_S, GDK_KEY_j, GDK_KEY_Left,
    GDK_KEY_a, GDK_KEY_A, GDK_KEY_h, GDK_KEY_Right, GDK_KEY_d, GDK_KEY_D, GDK_KEY_l, GDK_KEY_p, GDK_KEY_P,
    GDK_KEY_space, GDK_KEY_r, GDK_KEY_R, GDK_KEY_q, GDK_KEY_Q, GDK_KEY_x, GDK_KEY_Escape,
};
static const guint DIR_KEYS[5] = {0, GDK_KEY_Up, GDK_KEY_Down, GDK_KEY_Left, GDK_KEY_Right};

static void run(guint rounds) {
    g_object_set(gtk_settings_get_default(), "gtk-enable-animations", FALSE, "gtk-cursor-blink", FALSE, NULL);
    static const GdkModifierType MODS[] = {0, 0, 0, 0, GDK_CONTROL_MASK, GDK_SHIFT_MASK, GDK_ALT_MASK};
    for (guint round = 0; round < rounds; round++) {
        World w = {0};
        AppData* app = g_new0(AppData, 1);
        app_events_subscribe(app, APP_EVENT_CLOSE_TAB, on_close);
        closed = 0;
        srand((guint)gtk_side_pick(1 << 30));
        w.tab = CALL(game_pacman_create_tab)(app);
        w.area = g_object_get_data(G_OBJECT(w.tab), "game-focus-widget");
        w.keys = key_controller(w.area);
        w.timer = find_timer(w.tab, "pac-data");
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
            gint what = gtk_side_pick(14);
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
            case 5: { /* planned: from a restart, steered to the nearest pellet away from the ghosts */
                gint n = 200 + gtk_side_pick(6000);
                g_string_append_printf(s, "planned %d:", n);
                press(&w, GDK_KEY_R, 0);
                Model m;
                memset(&m, 0, sizeof m);
                model_level(&m);
                gint lives = 3, levels = 0, k = 0;
                for (; k < n && !m.dead; k++) {
                    gint d = model_choose(&m, lives);
                    if (d != NONE && d != m.dir && d != m.next) {
                        press(&w, DIR_KEYS[d], 0);
                        m.next = d;
                    }
                    fire(&w, 1);
                    gint dots = m.dots;
                    model_step(&m, &lives);
                    if (m.dots > dots) levels++;
                    gint now = lives_of(&w);
                    if (now != lives) {
                        /* the model off the game: back to the start */
                        g_string_append_printf(s, " off at %d", k);
                        break;
                    }
                }
                g_string_append_printf(s, " %d ticks, %d levels, %d lives, %d pellets left (model)", k, levels, lives, m.dots);
                break;
            }
            case 6:
            case 7:
            case 8: { /* ticks */
                gint n = 1 + gtk_side_pick(60);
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
            default: { /* play: random turns between ticks */
                gint n = 20 + gtk_side_pick(400);
                g_string_append_printf(s, "play %d:", n);
                for (gint k = 0; k < n; k++) {
                    if (gtk_side_pick(10) == 0) press(&w, DIR_KEYS[1 + gtk_side_pick(4)], 0);
                    fire(&w, 1);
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
    return gtk_side_main(argc, argv, "game_pacman", run);
}
