/* Differential test of game_zork (tools/rust_difftest.sh
 * src/games/game_zork.c tools/rust_diff/game_zork_old.c: the old C patched
 * as the port, an item without a name matching no "take"), on the frame of
 * gtk_side.h.
 *
 * Each round: the tab in a window of random size. Random steps: commands
 * typed in the entry and run by its "activate" (the game's words and
 * objects, case and blanks varied, words cut or joined, junk, empty and
 * blank lines), the walkthrough (mailbox, window, lantern, rug, trap door,
 * troll, maze, treasures in the case, score) from its start up to a random
 * point, each step at times replaced by a random command, the lantern
 * switched off at a random step (deaths by the grue, restarts), Up / Down
 * / other keys on the entry (the history, over its 30 commands, walked to
 * its oldest and back), text typed in the entry without running it, the
 * window resized. Compared after each step: the key handler's return
 * values, the widget trees of the header and the prompt line (score label,
 * entry text), the text view's, the transcript, its cursor, the entry's
 * position, the scroll position, whether the entry has the focus; every
 * message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "games/game_zork.h"
#include "gtk_side.h"

GtkWidget* c_game_zork_create_tab(AppData* app);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

typedef struct {
    GtkWidget* win;
    GtkWidget* tab;
    GtkWidget* entry;
    GtkWidget* view;
    GtkEventController* keys;
} World;

static GtkWidget* find(GtkWidget* w, GType type) {
    if (G_TYPE_CHECK_INSTANCE_TYPE(w, type)) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* found = find(c, type);
        if (found != NULL) return found;
    }
    return NULL;
}

static GtkEventController* key_controller(GtkWidget* entry) {
    GListModel* list = gtk_widget_observe_controllers(entry);
    GtkEventController* found = NULL;
    for (guint i = 0; i < g_list_model_get_n_items(list); i++) {
        GtkEventController* c = g_list_model_get_item(list, i);
        /* the game's: the last one added */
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

static void run_command(World* w, const gchar* text, GString* s) {
    g_string_append_printf(s, " [%s]", text);
    gtk_editable_set_text(GTK_EDITABLE(w->entry), text);
    g_signal_emit_by_name(w->entry, "activate");
}

static void state(World* w, GString* s) {
    /* The header, the prompt line and the view itself: not the scrolled
     * window's own parts (the phase of its pan gesture and the hover of its
     * scrollbars change with the pointer and the load) */
    gchar* dump = widget_dump(gtk_widget_get_first_child(w->tab));
    g_string_append(s, dump);
    g_free(dump);
    dump = widget_dump(gtk_widget_get_parent(w->entry));
    g_string_append(s, dump);
    g_free(dump);
    dump = widget_dump_one(w->view);
    g_string_append_printf(s, "%s\n", dump);
    g_free(dump);
    GtkTextBuffer* buf = gtk_text_view_get_buffer(GTK_TEXT_VIEW(w->view));
    GtkTextIter start, end, cur;
    gtk_text_buffer_get_bounds(buf, &start, &end);
    gchar* text = gtk_text_buffer_get_text(buf, &start, &end, TRUE);
    gtk_text_buffer_get_iter_at_mark(buf, &cur, gtk_text_buffer_get_insert(buf));
    GtkAdjustment* adj = gtk_scrollable_get_vadjustment(GTK_SCROLLABLE(w->view));
    g_string_append_printf(s, "transcript[%s] cursor %d pos %d scroll %.0f/%.0f focus %d\n", text,
                           gtk_text_iter_get_offset(&cur), gtk_editable_get_position(GTK_EDITABLE(w->entry)),
                           gtk_adjustment_get_value(adj), gtk_adjustment_get_upper(adj),
                           gtk_widget_has_focus(w->entry) || gtk_widget_is_focus(w->entry) ||
                               gtk_window_get_focus(GTK_WINDOW(w->win)) == gtk_widget_get_first_child(w->entry));
    g_free(text);
}

static const gchar* const WALK[] = {
    "open mailbox", "take leaflet", "read leaflet", "n", "e", "open window", "e", "take bottle of water",
    "take garlic", "w", "take lantern", "take sword", "move rug", "open trap door", "turn on lamp", "d", "n",
    "kill troll with sword", "e", "take platinum bar", "e", "take gold coins", "w", "w", "s", "u",
    "put bar in case", "put coins in case", "score", "i", "look",
};

static const gchar* const WORDS[] = {
    "n", "north", "s", "south", "e", "east", "w", "west", "d", "down", "u", "up", "look", "l", "i", "inventory",
    "open window", "open mailbox", "open trap", "move rug", "light lantern", "turn on lamp", "turn on lantern",
    "turn off", "extinguish", "kill troll", "attack troll", "read", "read leaflet", "take", "take ", "get ",
    "take leaflet", "take mailbox", "take lantern", "take brass", "take sword", "take rug", "take trap door",
    "take axe", "take troll", "take bar", "take coins", "take case", "take water", "take garlic", "get lantern",
    "take a", "take xyzzy", "get ", "put bar in case", "put coins in case", "put", "score", "help", "restart",
    "xyzzy", "plugh", "TAKE LEAFLET", "  Look  ", "\tn\t", "", "   ", "Open Mailbox", "LIGHT", "take e",
    "examine mailbox", "go north", "takeleaflet", "get", "é", "take é", "light the lantern please",
};

static const guint KEYS[] = {GDK_KEY_Up, GDK_KEY_Up, GDK_KEY_Down, GDK_KEY_Down, GDK_KEY_Return, GDK_KEY_a,
                             GDK_KEY_Escape, GDK_KEY_Page_Up, GDK_KEY_KP_Up};

static void run(guint rounds) {
    g_object_set(gtk_settings_get_default(), "gtk-enable-animations", FALSE, "gtk-cursor-blink", FALSE, NULL);
    for (guint round = 0; round < rounds; round++) {
        World w = {0};
        AppData* app = g_new0(AppData, 1);
        w.tab = CALL(game_zork_create_tab)(app);
        w.entry = g_object_get_data(G_OBJECT(w.tab), "game-focus-widget");
        w.view = find(w.tab, GTK_TYPE_TEXT_VIEW);
        w.keys = key_controller(w.entry);
        w.win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(w.win), 300 + gtk_side_pick(700), 250 + gtk_side_pick(500));
        gtk_window_set_child(GTK_WINDOW(w.win), w.tab);
        gtk_window_present(GTK_WINDOW(w.win));
        if (gtk_side_pick(2)) gtk_widget_grab_focus(w.entry);
        gtk_side_wait(w.win, 100);
        GString* s = g_string_new("build\n");
        state(&w, s);
        gchar* label = g_strdup_printf("round %u build", round);
        gtk_side_record(label, s->str);
        g_free(label);
        g_string_truncate(s, 0);
        gint steps = 10 + gtk_side_pick(30);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(11);
            g_string_append_printf(s, "step %d:", what);
            switch (what) {
            case 0:
            case 1:
            case 2: { /* commands */
                for (gint k = 0, n = 1 + gtk_side_pick(4); k < n; k++) {
                    const gchar* word = WORDS[gtk_side_pick(G_N_ELEMENTS(WORDS))];
                    if (gtk_side_pick(4) == 0) {
                        /* two words joined, or a word cut */
                        const gchar* other = WORDS[gtk_side_pick(G_N_ELEMENTS(WORDS))];
                        gchar* joined = gtk_side_pick(2) ? g_strconcat(word, " ", other, NULL)
                                                         : g_strndup(word, gtk_side_pick((gint)strlen(word) + 1));
                        run_command(&w, joined, s);
                        g_free(joined);
                    } else {
                        run_command(&w, word, s);
                    }
                }
                break;
            }
            case 3:
            case 4: { /* the walkthrough up to a random point, some steps replaced */
                gint upto = 1 + gtk_side_pick(G_N_ELEMENTS(WALK));
                gboolean noisy = gtk_side_pick(3) == 0;
                /* the lantern switched off before a step at times: the dark rooms reached */
                gint dark_at = gtk_side_pick(3) == 0 ? gtk_side_pick(upto) : -1;
                if (gtk_side_pick(2)) run_command(&w, "restart", s);
                for (gint k = 0; k < upto; k++) {
                    if (k == dark_at) run_command(&w, "turn off", s);
                    if (noisy && gtk_side_pick(8) == 0) {
                        run_command(&w, WORDS[gtk_side_pick(G_N_ELEMENTS(WORDS))], s);
                    } else {
                        run_command(&w, WALK[k], s);
                    }
                }
                break;
            }
            case 5:
            case 6: { /* keys on the entry */
                for (gint k = 0, n = 1 + gtk_side_pick(6); k < n; k++) {
                    guint keyval = KEYS[gtk_side_pick(G_N_ELEMENTS(KEYS))];
                    GdkModifierType mods = gtk_side_pick(4) == 0 ? GDK_CONTROL_MASK : 0;
                    g_string_append_printf(s, " key %x %x -> %d", keyval, mods, press(&w, keyval, mods));
                }
                break;
            }
            case 7: { /* a long history: over the 30 kept */
                gint n = 25 + gtk_side_pick(20);
                for (gint k = 0; k < n; k++) {
                    gchar* cmd = g_strdup_printf("%s %d", WORDS[gtk_side_pick(G_N_ELEMENTS(WORDS))], k);
                    run_command(&w, cmd, s);
                    g_free(cmd);
                }
                break;
            }
            case 10: { /* the history walked: Up many times, then Down */
                gint up = 1 + gtk_side_pick(40), down = gtk_side_pick(40);
                g_string_append_printf(s, " up %d:", up);
                for (gint k = 0; k < up; k++) g_string_append_printf(s, "%d", press(&w, GDK_KEY_Up, 0));
                g_string_append_printf(s, " [%s] down %d:", gtk_editable_get_text(GTK_EDITABLE(w.entry)), down);
                for (gint k = 0; k < down; k++) g_string_append_printf(s, "%d", press(&w, GDK_KEY_Down, 0));
                break;
            }
            case 8: { /* text typed, not run */
                const gchar* word = WORDS[gtk_side_pick(G_N_ELEMENTS(WORDS))];
                g_string_append_printf(s, " typed [%s]", word);
                gtk_editable_set_text(GTK_EDITABLE(w.entry), word);
                gtk_editable_set_position(GTK_EDITABLE(w.entry), gtk_side_pick(3));
                break;
            }
            case 9: { /* resized */
                gint width = 200 + gtk_side_pick(800), height = 200 + gtk_side_pick(600);
                g_string_append_printf(s, " size %dx%d", width, height);
                gtk_window_set_default_size(GTK_WINDOW(w.win), width, height);
                break;
            }
            }
            gtk_side_wait(w.win, 30);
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
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "game_zork", run);
}
