/* Unit tests of game_pacman (rust/lookin/src/games/game_pacman.rs): the tab
 * built (title, labels, buttons, footer, the drawing area to focus), the
 * 33 ms tick (fired by the test: nothing while paused or unmapped),
 * Pac-Man steered into the pellets (scores of 10), the ghosts catching him
 * (lives lost, the game over), restart by key and button, the keys left
 * to others (Ctrl+Q, unknown keys) and Ctrl+W closing the tab. Needs a
 * display: skipped without one. */
#include "games/game_pacman.h"
#include "core/app_events.h"
#include "display_test.h"

#include <stdlib.h>
#include <string.h>

static gint closed;
static void on_close(AppData* app) {
    (void)app;
    closed++;
}

typedef struct {
    AppData* app;
    GtkWidget* win;
    GtkWidget* tab;
    GtkWidget* area;
    GtkWidget* score;
    GtkWidget* status;
    GtkEventController* keys;
    GSource* timer;
} World;

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

static void world_init(World* w) {
    w->app = g_new0(AppData, 1);
    app_events_subscribe(w->app, APP_EVENT_CLOSE_TAB, on_close);
    srand(7);
    w->tab = game_pacman_create_tab(w->app);
    w->area = g_object_get_data(G_OBJECT(w->tab), "game-focus-widget");
    GtkWidget* header = gtk_widget_get_first_child(w->tab);
    w->score = gtk_widget_get_next_sibling(gtk_widget_get_first_child(header));
    w->status = gtk_widget_get_next_sibling(w->score);
    GListModel* list = gtk_widget_observe_controllers(w->area);
    for (guint i = 0; i < g_list_model_get_n_items(list); i++) {
        GtkEventController* c = g_list_model_get_item(list, i);
        if (GTK_IS_EVENT_CONTROLLER_KEY(c)) w->keys = c;
        g_object_unref(c);
    }
    g_object_unref(list);
    /* The game's timer, held: fired by fire() */
    w->timer = g_main_context_find_source_by_user_data(NULL, g_object_get_data(G_OBJECT(w->tab), "pac-data"));
    g_assert_nonnull(w->timer);
    g_source_set_ready_time(w->timer, -1);
    gtk_widget_set_size_request(w->tab, 600, 500);
    w->win = display_test_window(w->tab);
}

static void world_free(World* w) {
    gtk_window_destroy(GTK_WINDOW(w->win));
    spin(30);
    app_events_free(w->app);
    g_free(w->app);
}

static void fire(World* w, gint n) {
    for (gint i = 0; i < n; i++) {
        g_source_set_ready_time(w->timer, 0);
        gint64 end = g_get_monotonic_time() + 2 * G_USEC_PER_SEC;
        while (g_source_get_ready_time(w->timer) == 0 && g_get_monotonic_time() < end) g_main_context_iteration(NULL, FALSE);
        g_source_set_ready_time(w->timer, -1);
    }
}

static gboolean press(World* w, guint keyval, GdkModifierType state) {
    gboolean done = FALSE;
    g_signal_emit_by_name(w->keys, "key-pressed", keyval, 0, state, &done);
    return done;
}

/* What the drawing area draws, as a checksum */
static gchar* render(GtkWidget* area) {
    gint64 end = g_get_monotonic_time() + 2 * G_USEC_PER_SEC;
    while (gtk_widget_get_width(area) <= 0 && g_get_monotonic_time() < end) g_main_context_iteration(NULL, FALSE);
    gint width = gtk_widget_get_width(area), height = gtk_widget_get_height(area);
    cairo_surface_t* surface = cairo_image_surface_create(CAIRO_FORMAT_ARGB32, width, height);
    GtkSnapshot* snapshot = gtk_snapshot_new();
    GdkPaintable* paintable = gtk_widget_paintable_new(area);
    gdk_paintable_snapshot(paintable, GDK_SNAPSHOT(snapshot), width, height);
    GskRenderNode* node = gtk_snapshot_free_to_node(snapshot);
    if (node != NULL) {
        cairo_t* cr = cairo_create(surface);
        gsk_render_node_draw(node, cr);
        cairo_destroy(cr);
        gsk_render_node_unref(node);
    }
    cairo_surface_flush(surface);
    gchar* sum = g_compute_checksum_for_data(G_CHECKSUM_MD5, cairo_image_surface_get_data(surface),
                                             (gsize)cairo_image_surface_get_stride(surface) * height);
    cairo_surface_destroy(surface);
    g_object_unref(paintable);
    return sum;
}

static gint lives_of(World* w) {
    const gchar* at = strstr(gtk_label_get_text(GTK_LABEL(w->score)), "Lives: ");
    g_assert_nonnull(at);
    return atoi(at + 7);
}

static gint score_of(World* w) {
    const gchar* text = gtk_label_get_text(GTK_LABEL(w->score));
    g_assert_true(g_str_has_prefix(text, "Score: "));
    return atoi(text + 7);
}

static void test_built(void) {
    if (no_display()) return;
    World w;
    world_init(&w);
    GtkWidget* header = gtk_widget_get_first_child(w.tab);
    GtkWidget* title = gtk_widget_get_first_child(header);
    g_assert_cmpstr(gtk_label_get_label(GTK_LABEL(title)), ==, "<b>PAC-MAN</b>");
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(w.score)), ==, "Score: 0   High: 1000   Lives: 3");
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(w.status)), ==, "");
    GtkWidget* pause = gtk_widget_get_next_sibling(w.status);
    GtkWidget* restart = gtk_widget_get_next_sibling(pause);
    g_assert_cmpstr(gtk_button_get_label(GTK_BUTTON(pause)), ==, "Pause (P)");
    g_assert_cmpstr(gtk_button_get_label(GTK_BUTTON(restart)), ==, "Restart (R)");
    g_assert_false(gtk_widget_get_focusable(pause));
    g_assert_true(gtk_widget_get_focusable(w.area));
    GtkWidget* footer = gtk_widget_get_last_child(w.tab);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(footer)), ==,
                    "Controls: Arrow Keys / WASD to Move  |  P: Pause  |  R: Restart  |  Ctrl+W: Close Tab");
    world_free(&w);
}

static void test_tick(void) {
    if (no_display()) return;
    World w;
    world_init(&w);
    gchar* before = render(w.area);
    fire(&w, 1);
    spin(20);
    gchar* after = render(w.area);
    g_assert_cmpstr(before, !=, after); /* the ghosts and the mouth moved */
    g_assert_true(press(&w, GDK_KEY_space, 0)); /* pause */
    fire(&w, 3);
    spin(20);
    gchar* paused = render(w.area);
    g_assert_cmpstr(paused, ==, after);
    g_assert_true(press(&w, GDK_KEY_P, 0));
    gtk_widget_set_visible(w.tab, FALSE);
    spin(20);
    fire(&w, 3);
    gtk_widget_set_visible(w.tab, TRUE);
    spin(50);
    gchar* shown = render(w.area);
    g_assert_cmpstr(shown, ==, paused);
    g_free(before);
    g_free(after);
    g_free(paused);
    g_free(shown);
    world_free(&w);
}

static void test_eat(void) {
    if (no_display()) return;
    World w;
    world_init(&w);
    /* From (9, 15) to the right: pellets at 10 points each */
    g_assert_true(press(&w, GDK_KEY_d, 0));
    fire(&w, 30);
    /* 4.8 cells in 30 ticks: the pellets of (10, 15) to (14, 15) */
    g_assert_cmpint(score_of(&w), ==, 50);
    g_assert_cmpint(lives_of(&w), ==, 3);
    /* Standing still: the ghosts come, lives go, then the game */
    g_assert_true(press(&w, GDK_KEY_Up, 0));
    for (gint i = 0; i < 5000 && lives_of(&w) > 0; i++) fire(&w, 1);
    g_assert_cmpint(lives_of(&w), ==, 0);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(w.status)), ==, "GAME OVER - Press R to Restart");
    /* R: a new game at the next tick */
    g_assert_true(press(&w, GDK_KEY_r, 0));
    fire(&w, 1);
    g_assert_cmpint(lives_of(&w), ==, 3);
    g_assert_cmpint(score_of(&w), ==, 0);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(w.status)), ==, "");
    /* The button too, focusing the board */
    gtk_window_set_focus(GTK_WINDOW(w.win), NULL);
    g_signal_emit_by_name(gtk_widget_get_last_child(gtk_widget_get_first_child(w.tab)), "clicked");
    g_assert_true(gtk_window_get_focus(GTK_WINDOW(w.win)) == w.area);
    world_free(&w);
}

static void test_keys(void) {
    if (no_display()) return;
    World w;
    world_init(&w);
    closed = 0;
    g_assert_false(press(&w, GDK_KEY_q, GDK_CONTROL_MASK));
    g_assert_false(press(&w, GDK_KEY_x, 0));
    g_assert_false(press(&w, GDK_KEY_Escape, 0));
    g_assert_cmpint(closed, ==, 0);
    g_assert_true(press(&w, GDK_KEY_W, GDK_CONTROL_MASK));
    g_assert_cmpint(closed, ==, 1);
    world_free(&w);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/game_pacman/built", test_built);
    g_test_add_func("/game_pacman/tick", test_tick);
    g_test_add_func("/game_pacman/eat", test_eat);
    g_test_add_func("/game_pacman/keys", test_keys);
    return g_test_run();
}
