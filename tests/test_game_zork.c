/* Unit tests of game_zork (rust/lookin/src/games/game_zork.rs): the tab
 * built (title, score label, transcript view, the entry to focus) with
 * the opening; commands run by the entry (replies, moves counted, the
 * entry emptied, blank lines ignored, a "take" of nothing there answered),
 * the walkthrough to the treasures in the case (score), death by the grue
 * and restart; the history on Up / Down (kept to 30 commands). Needs a
 * display: skipped without one. */
#include "games/game_zork.h"
#include "display_test.h"

typedef struct {
    AppData* app;
    GtkWidget* win;
    GtkWidget* tab;
    GtkWidget* entry;
    GtkWidget* view;
    GtkWidget* score;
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

static void world_init(World* w) {
    w->app = g_new0(AppData, 1);
    w->tab = game_zork_create_tab(w->app);
    w->entry = g_object_get_data(G_OBJECT(w->tab), "game-focus-widget");
    w->view = find(w->tab, GTK_TYPE_TEXT_VIEW);
    w->score = gtk_widget_get_last_child(gtk_widget_get_first_child(w->tab));
    GListModel* list = gtk_widget_observe_controllers(w->entry);
    for (guint i = 0; i < g_list_model_get_n_items(list); i++) {
        GtkEventController* c = g_list_model_get_item(list, i);
        if (GTK_IS_EVENT_CONTROLLER_KEY(c)) w->keys = c;
        g_object_unref(c);
    }
    g_object_unref(list);
    w->win = display_test_window(w->tab);
}

static void world_free(World* w) {
    gtk_window_destroy(GTK_WINDOW(w->win));
    while (g_main_context_iteration(NULL, FALSE)) {
    }
    g_free(w->app);
}

static gchar* transcript(World* w) {
    GtkTextBuffer* buf = gtk_text_view_get_buffer(GTK_TEXT_VIEW(w->view));
    GtkTextIter start, end;
    gtk_text_buffer_get_bounds(buf, &start, &end);
    return gtk_text_buffer_get_text(buf, &start, &end, TRUE);
}

/* The command run; what it printed (caller frees) */
static gchar* run(World* w, const gchar* cmd) {
    gchar* before = transcript(w);
    gtk_editable_set_text(GTK_EDITABLE(w->entry), cmd);
    g_signal_emit_by_name(w->entry, "activate");
    gchar* after = transcript(w);
    g_assert_true(g_str_has_prefix(after, before));
    gchar* added = g_strdup(after + strlen(before));
    g_free(before);
    g_free(after);
    return added;
}

static void check(World* w, const gchar* cmd, const gchar* expected) {
    gchar* out = run(w, cmd);
    if (strstr(out, expected) == NULL) g_error("%s: %s not in [%s]", cmd, expected, out);
    g_free(out);
}

static gboolean press(World* w, guint keyval) {
    gboolean done = FALSE;
    g_signal_emit_by_name(w->keys, "key-pressed", keyval, 0, 0, &done);
    return done;
}

static void test_built(void) {
    if (no_display()) return;
    World w;
    world_init(&w);
    GtkWidget* title = gtk_widget_get_first_child(gtk_widget_get_first_child(w.tab));
    g_assert_cmpstr(gtk_label_get_label(GTK_LABEL(title)), ==, "<b>ZORK: THE GREAT UNDERGROUND EMPIRE</b>");
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(w.score)), ==, "Score: 0   Moves: 0");
    g_assert_true(GTK_IS_ENTRY(w.entry));
    g_assert_cmpstr(gtk_entry_get_placeholder_text(GTK_ENTRY(w.entry)), ==,
                    "Type a command (e.g. look, n, s, take lamp, open mailbox, help)...");
    g_assert_false(gtk_text_view_get_editable(GTK_TEXT_VIEW(w.view)));
    g_assert_true(gtk_text_view_get_monospace(GTK_TEXT_VIEW(w.view)));
    g_assert_cmpint(gtk_text_view_get_wrap_mode(GTK_TEXT_VIEW(w.view)), ==, GTK_WRAP_WORD_CHAR);
    g_assert_true(GTK_IS_SCROLLED_WINDOW(gtk_widget_get_parent(w.view)));
    gchar* text = transcript(&w);
    g_assert_true(g_str_has_prefix(text, "============================================================\n"
                                         "           ZORK I: The Great Underground Empire\n"));
    g_assert_nonnull(strstr(text, "\nWest of House\nYou are standing in an open field west of a white house"));
    g_assert_nonnull(strstr(text, "There is a mailbox here.\n"));
    g_free(text);
    world_free(&w);
}

static void test_commands(void) {
    if (no_display()) return;
    World w;
    world_init(&w);
    check(&w, "open mailbox", "> open mailbox\nOpening the small mailbox reveals a leaflet.\n");
    g_assert_cmpstr(gtk_editable_get_text(GTK_EDITABLE(w.entry)), ==, "");
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(w.score)), ==, "Score: 0   Moves: 1");
    /* Blank: nothing printed, no move */
    gchar* out = run(&w, "   ");
    g_assert_cmpstr(out, ==, "");
    g_free(out);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(w.score)), ==, "Score: 0   Moves: 1");
    check(&w, "  TAKE Leaflet ", "> TAKE Leaflet\nTaken: leaflet.\n");
    check(&w, "take leaflet", "You already have that in your inventory.");
    check(&w, "take mailbox", "That is too heavy or securely attached to move.");
    check(&w, "take xyzzy", "You don't see that here.");
    check(&w, "get lantern", "You don't see that here.");
    check(&w, "i", "You are carrying:\n  A leaflet\n");
    check(&w, "read leaflet", "'WELCOME TO ZORK!");
    check(&w, "s", "\nSouth of House\n");
    check(&w, "u", "You can't go up here.");
    check(&w, "w", "\nWest of House\n");
    check(&w, "e", "You can't go that way.");
    check(&w, "dance", "I don't understand that command. Type 'help' for ideas.");
    check(&w, "score", "Your score is 0 (out of 350 total points) in 14 moves.");
    check(&w, "help", "  attack troll     : Slay the vicious troll\n");
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(w.score)), ==, "Score: 0   Moves: 15");
    world_free(&w);
}

static void test_walkthrough(void) {
    if (no_display()) return;
    World w;
    world_init(&w);
    static const gchar* const WALK[] = {
        "n", "e", "e", "open window", "e", "w", "take lantern", "take sword", "move rug", "open trap door",
        "turn on lamp", "d", "n", "e", "kill troll with sword", "e", "take platinum bar", "e", "take gold coins",
        "w", "w", "s", "u", "put bar in case", "put coins in case",
    };
    for (guint i = 0; i < G_N_ELEMENTS(WALK); i++) g_free(run(&w, WALK[i]));
    gchar* text = transcript(&w);
    g_assert_nonnull(strstr(text, "The kitchen window is closed. Maybe you can open it."));
    g_assert_nonnull(strstr(text, "The angry troll blocks your path with his axe!"));
    g_assert_nonnull(strstr(text, "A mighty thrust slays the menacing troll!"));
    g_assert_nonnull(strstr(text, "You place the gold coins into the trophy case! (+50 points!)"));
    g_free(text);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(w.score)), ==, "Score: 125   Moves: 25");
    check(&w, "put bar in case", "You don't have any treasures to place in the case.");
    /* The first item matching answers alone (the lantern held, not the rug here) */
    gchar* out = run(&w, "take an");
    g_assert_cmpstr(out, ==, "> take an\nYou already have that in your inventory.\n");
    g_free(out);
    /* Dark without the lantern: eaten */
    check(&w, "turn off", "You switch off the brass lantern.");
    check(&w, "d", "It is pitch black. You are likely to be eaten by a grue.");
    check(&w, "look", "\n****  You have died  ****\nType 'restart' to try again.\n");
    /* Still in the dark: even restart is eaten (as in C), until the lamp is lit */
    check(&w, "restart", "You have died");
    check(&w, "turn on lamp", "The brass lantern clicks on");
    check(&w, "restart", "\n=== RESTARTING ZORK ===\n\n\nWest of House\n");
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(w.score)), ==, "Score: 0   Moves: 0");
    check(&w, "i", "  Nothing (your hands are empty).");
    world_free(&w);
}

static void test_history(void) {
    if (no_display()) return;
    World w;
    world_init(&w);
    g_assert_false(press(&w, GDK_KEY_Up)); /* nothing yet */
    g_assert_false(press(&w, GDK_KEY_Down));
    for (gint i = 0; i < 35; i++) {
        gchar* cmd = g_strdup_printf("look %d", i);
        g_free(run(&w, cmd));
        g_free(cmd);
    }
    g_assert_true(press(&w, GDK_KEY_Up));
    g_assert_cmpstr(gtk_editable_get_text(GTK_EDITABLE(w.entry)), ==, "look 34");
    g_assert_cmpint(gtk_editable_get_position(GTK_EDITABLE(w.entry)), ==, 7);
    for (gint i = 0; i < 28; i++) g_assert_true(press(&w, GDK_KEY_Up));
    g_assert_cmpstr(gtk_editable_get_text(GTK_EDITABLE(w.entry)), ==, "look 6");
    g_assert_true(press(&w, GDK_KEY_Up));
    g_assert_cmpstr(gtk_editable_get_text(GTK_EDITABLE(w.entry)), ==, "look 5"); /* the oldest kept */
    g_assert_false(press(&w, GDK_KEY_Up));
    g_assert_cmpstr(gtk_editable_get_text(GTK_EDITABLE(w.entry)), ==, "look 5");
    g_assert_true(press(&w, GDK_KEY_Down));
    g_assert_cmpstr(gtk_editable_get_text(GTK_EDITABLE(w.entry)), ==, "look 6");
    for (gint i = 0; i < 28; i++) g_assert_true(press(&w, GDK_KEY_Down));
    g_assert_cmpstr(gtk_editable_get_text(GTK_EDITABLE(w.entry)), ==, "look 34");
    g_assert_true(press(&w, GDK_KEY_Down)); /* past the newest: emptied */
    g_assert_cmpstr(gtk_editable_get_text(GTK_EDITABLE(w.entry)), ==, "");
    g_assert_false(press(&w, GDK_KEY_Down));
    g_assert_false(press(&w, GDK_KEY_a));
    world_free(&w);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/game_zork/built", test_built);
    g_test_add_func("/game_zork/commands", test_commands);
    g_test_add_func("/game_zork/walkthrough", test_walkthrough);
    g_test_add_func("/game_zork/history", test_history);
    return g_test_run();
}
