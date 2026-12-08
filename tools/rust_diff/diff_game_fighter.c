/* Differential test of game_fighter (tools/rust_difftest.sh
 * src/games/game_fighter.c), on the frame of gtk_side.h.
 *
 * The game's 33 ms timer is the harness's to fire: held (its ready time
 * never), then fired at will (ready at once, run, held again), so that both
 * sides tick the same number of times. The CPU fighter draws from rand():
 * each round seeds it the same way on both sides. Each round: an AppData
 * (its close-tab events counted), the tab in a window of random size.
 * Random steps: key presses and releases with random modifiers (moves held
 * down, jump, crouch, punch, kick, hadoken, shoryuken, pause, rematch,
 * Ctrl+W, Ctrl+Q, others), ticks (1 to 60), fights (up to 4,000 ticks:
 * moves held and released, attacks thrown at random rates: hits, blocks,
 * fireballs, K.O.s, rounds won on time or by K.O., matches won and lost),
 * the Pause and Rematch buttons, the window resized, the tab hidden and
 * shown (no tick while unmapped). Compared after each step: the key
 * handler's return value, the tab's widget tree (round and announcement
 * labels), the drawing area's render, whether it has the focus, the
 * close-tab events; every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "games/game_fighter.h"
#include "core/app_events.h"
#include "gtk_side.h"

#include <stdlib.h>

GtkWidget* c_game_fighter_create_tab(AppData* app);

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

/* (key-released has no return value) */
static void release(World* w, guint keyval, GdkModifierType state) {
    g_signal_emit_by_name(w->keys, "key-released", keyval, 0, state);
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
    GDK_KEY_Left, GDK_KEY_h, GDK_KEY_Right, GDK_KEY_l, GDK_KEY_Down, GDK_KEY_j, GDK_KEY_Up, GDK_KEY_k, GDK_KEY_a,
    GDK_KEY_A, GDK_KEY_s, GDK_KEY_S, GDK_KEY_d, GDK_KEY_D, GDK_KEY_w, GDK_KEY_W, GDK_KEY_p, GDK_KEY_P, GDK_KEY_r,
    GDK_KEY_R, GDK_KEY_q, GDK_KEY_Q, GDK_KEY_space, GDK_KEY_x, GDK_KEY_Escape,
};
static const guint MOVES[] = {GDK_KEY_Left, GDK_KEY_h, GDK_KEY_Right, GDK_KEY_l, GDK_KEY_Down, GDK_KEY_j};
static const guint ATTACKS[] = {GDK_KEY_a, GDK_KEY_s, GDK_KEY_d, GDK_KEY_w, GDK_KEY_Up, GDK_KEY_k};

static void run(guint rounds) {
    g_object_set(gtk_settings_get_default(), "gtk-enable-animations", FALSE, "gtk-cursor-blink", FALSE, NULL);
    static const GdkModifierType MODS[] = {0, 0, 0, 0, GDK_CONTROL_MASK, GDK_SHIFT_MASK, GDK_ALT_MASK};
    for (guint round = 0; round < rounds; round++) {
        World w = {0};
        AppData* app = g_new0(AppData, 1);
        app_events_subscribe(app, APP_EVENT_CLOSE_TAB, on_close);
        closed = 0;
        srand((guint)gtk_side_pick(1 << 30));
        w.tab = CALL(game_fighter_create_tab)(app);
        w.area = g_object_get_data(G_OBJECT(w.tab), "game-focus-widget");
        w.keys = key_controller(w.area);
        w.timer = find_timer(w.tab, "fighter-data");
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
            case 5: { /* a key released */
                guint keyval = KEYS[gtk_side_pick(G_N_ELEMENTS(KEYS))];
                GdkModifierType mods = MODS[gtk_side_pick(G_N_ELEMENTS(MODS))];
                g_string_append_printf(s, "release %x mods %x", keyval, mods);
                release(&w, keyval, mods);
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
            default: { /* a fight: moves held and released, attacks at a random rate */
                gint n = gtk_side_pick(3) == 0 ? 1000 + gtk_side_pick(3000) : 20 + gtk_side_pick(400);
                gint rate = 2 + gtk_side_pick(20);
                g_string_append_printf(s, "fight %d rate %d:", n, rate);
                guint held = 0;
                for (gint k = 0; k < n; k++) {
                    if (gtk_side_pick(15) == 0) {
                        if (held != 0) release(&w, held, 0);
                        held = gtk_side_pick(3) == 0 ? 0 : MOVES[gtk_side_pick(G_N_ELEMENTS(MOVES))];
                        if (held != 0) press(&w, held, 0);
                    }
                    if (gtk_side_pick(rate) == 0) press(&w, ATTACKS[gtk_side_pick(G_N_ELEMENTS(ATTACKS))], 0);
                    fire(&w, 1);
                }
                if (held != 0) release(&w, held, 0);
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
    return gtk_side_main(argc, argv, "game_fighter", run);
}
