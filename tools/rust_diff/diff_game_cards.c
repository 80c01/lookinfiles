/* Differential test of game_cards (tools/rust_difftest.sh
 * src/games/game_cards.c tools/rust_diff/game_cards_old.c: the old C patched
 * as the port, Solitaire dealing from its own deck), on the frame of
 * gtk_side.h.
 *
 * The decks are shuffled with rand(): each round seeds it the same way on
 * both sides. Each round: an AppData (its close-tab events counted), the
 * tab on a random game (blackjack, solitaire, memory, another name, NULL)
 * in a window of random size. Random steps: key presses with random
 * modifiers (deal, hit, stand, reset, Ctrl+W, Ctrl+Q, others), clicks
 * (single or double) anywhere or aimed: the Blackjack actions, the
 * Solitaire stock, waste, foundations and tableau cards, the Memory grid;
 * plays (runs of aimed clicks and keys: hands dealt and played out, cards
 * moved to the foundations and between columns, pairs matched), the Switch
 * and New Game buttons, the window resized. Compared after each step: the
 * handlers' return values, the tab's widget tree (the game's label), the
 * drawing area's render, whether it has the focus, the close-tab events;
 * every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "games/game_cards.h"
#include "core/app_events.h"
#include "gtk_side.h"

#include <stdlib.h>

GtkWidget* c_game_cards_create_tab(AppData* app, const gchar* subgame);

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

/* An aimed click: a place of the game shown (kind 0 blackjack, 1
 * solitaire, 2 memory), at random within it */
static void aimed(World* w, gint kind, GString* s) {
    gint width = gtk_widget_get_width(w->area);
    gdouble jx = gtk_side_pick(60) - 2, jy = gtk_side_pick(80) - 2;
    gint n = gtk_side_pick(4) == 0 ? 2 : 1;
    if (kind == 0) {
        static const gdouble XS[] = {20, 149.5, 150, 200, 259.9, 260, 300, 369.9, 370, 500};
        click(w, n, XS[gtk_side_pick(G_N_ELEMENTS(XS))], 355 + gtk_side_pick(60), s);
    } else if (kind == 1) {
        switch (gtk_side_pick(6)) {
        case 0: click(w, n, 40 + jx, 20 + jy, s); break;          /* stock */
        case 1: click(w, n, 125 + jx, 20 + jy, s); break;         /* waste */
        case 2: click(w, n, width - 360.0 + gtk_side_pick(4) * 85 + jx, 20 + jy, s); break; /* foundations */
        default: click(w, n, 40 + gtk_side_pick(7) * 85 + jx, 140 + gtk_side_pick(400), s); break; /* tableau */
        }
    } else {
        gdouble ox = (width - 4 * 90.0) * 0.5;
        click(w, n, ox + gtk_side_pick(4) * 90 + gtk_side_pick(80) - 2, 50 + gtk_side_pick(4) * 115 + gtk_side_pick(110) - 2, s);
    }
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
    GDK_KEY_d, GDK_KEY_D, GDK_KEY_h, GDK_KEY_H, GDK_KEY_s, GDK_KEY_S, GDK_KEY_r, GDK_KEY_R, GDK_KEY_w, GDK_KEY_W,
    GDK_KEY_q, GDK_KEY_Q, GDK_KEY_space, GDK_KEY_Return, GDK_KEY_x, GDK_KEY_Escape,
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
        static const gchar* GAMES[] = {"blackjack", "solitaire", "memory", "poker", NULL};
        gint game = gtk_side_pick(G_N_ELEMENTS(GAMES));
        /* The game shown: 0 blackjack, 1 solitaire, 2 memory */
        gint kind = game == 1 ? 1 : game == 2 ? 2 : 0;
        w.tab = CALL(game_cards_create_tab)(app, GAMES[game]);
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
            case 8:
            case 9: { /* aimed clicks */
                g_string_append(s, "aimed:");
                for (gint k = 0, n = 1 + gtk_side_pick(4); k < n; k++) aimed(&w, kind, s);
                break;
            }
            case 10: { /* a button of the header */
                GtkWidget* header = gtk_widget_get_first_child(w.tab);
                gint which = gtk_side_pick(2);
                GtkWidget* btn = widget_dump_nth(header, GTK_TYPE_BUTTON, which);
                g_string_append_printf(s, "button %d", which);
                gtk_window_set_focus(GTK_WINDOW(w.win), NULL);
                g_signal_emit_by_name(btn, "clicked");
                if (which == 0) kind = (kind + 1) % 3;
                break;
            }
            case 11: { /* resized */
                gint width = 200 + gtk_side_pick(800), height = 200 + gtk_side_pick(600);
                g_string_append_printf(s, "size %dx%d", width, height);
                gtk_window_set_default_size(GTK_WINDOW(w.win), width, height);
                break;
            }
            default: { /* play: a run of aimed clicks and the game's keys */
                gint n = 5 + gtk_side_pick(60);
                g_string_append_printf(s, "play %d:", n);
                static const guint PLAY[] = {GDK_KEY_d, GDK_KEY_h, GDK_KEY_h, GDK_KEY_s};
                for (gint k = 0; k < n; k++) {
                    if (kind == 0 && gtk_side_pick(2) == 0) {
                        guint keyval = PLAY[gtk_side_pick(G_N_ELEMENTS(PLAY))];
                        g_string_append_printf(s, " %x:%d", keyval, press(&w, keyval, 0));
                    } else {
                        aimed(&w, kind, s);
                    }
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
    return gtk_side_main(argc, argv, "game_cards", run);
}
