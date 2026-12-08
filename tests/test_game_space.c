/* Unit tests of game_space (rust/lookin/src/games/game_space.rs): the tab
 * built (title, labels, buttons, footer, the drawing area to focus), the
 * 33 ms tick (fired by the test: nothing while paused or unmapped), the
 * ship steered while a key is held, lasers fired scoring on the fleet,
 * restart, the keys left to others (Ctrl+Q, unknown keys) and Ctrl+W
 * closing the tab. Needs a display: skipped without one. */
#include "games/game_space.h"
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
    w->tab = game_space_create_tab(w->app);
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
    w->timer = g_main_context_find_source_by_user_data(NULL, g_object_get_data(G_OBJECT(w->tab), "space-data"));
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

/* (key-released has no return value) */
static void release(World* w, guint keyval, GdkModifierType state) {
    g_signal_emit_by_name(w->keys, "key-released", keyval, 0, state);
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
    g_assert_cmpstr(gtk_label_get_label(GTK_LABEL(title)), ==, "<b>SPACE COMMANDER</b>");
    g_assert_true(gtk_label_get_use_markup(GTK_LABEL(title)));
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(w.score)), ==, "Score: 0   High: 3000   Lives: 3   Wave: 1");
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(w.status)), ==, "");
    GtkWidget* pause = gtk_widget_get_next_sibling(w.status);
    GtkWidget* restart = gtk_widget_get_next_sibling(pause);
    g_assert_cmpstr(gtk_button_get_label(GTK_BUTTON(pause)), ==, "Pause (P)");
    g_assert_cmpstr(gtk_button_get_label(GTK_BUTTON(restart)), ==, "Restart (R)");
    g_assert_false(gtk_widget_get_focusable(restart));
    g_assert_true(GTK_IS_DRAWING_AREA(w.area));
    g_assert_true(gtk_widget_get_focusable(w.area));
    GtkWidget* footer = gtk_widget_get_last_child(w.tab);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(footer)), ==,
                    "← / →: Steer Ship  |  Space: Fire Lasers  |  P: Pause  |  R: Restart  |  Ctrl+W: Close Tab");
    g_assert_cmpint(gtk_widget_get_margin_bottom(footer), ==, 6);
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
    g_assert_cmpstr(before, !=, after); /* the fleet and the stars moved */
    /* Paused: no change, the status says so at no tick */
    g_assert_true(press(&w, GDK_KEY_P, 0));
    fire(&w, 3);
    spin(20);
    gchar* paused = render(w.area);
    g_assert_cmpstr(paused, ==, after);
    g_assert_true(press(&w, GDK_KEY_p, 0));
    /* Unmapped: no tick */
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

static void test_steer(void) {
    if (no_display()) return;
    World w;
    world_init(&w);
    /* Two runs from the same seed: one held to the left, one not */
    g_assert_true(press(&w, GDK_KEY_a, 0));
    srand(3);
    press(&w, GDK_KEY_r, 0); /* restart: the keys released */
    srand(3);
    press(&w, GDK_KEY_R, 0);
    fire(&w, 10);
    spin(20);
    gchar* still = render(w.area);
    srand(3);
    press(&w, GDK_KEY_R, 0);
    g_assert_true(press(&w, GDK_KEY_Left, 0));
    fire(&w, 10);
    spin(20);
    gchar* steered = render(w.area);
    g_assert_cmpstr(still, !=, steered);
    /* Right held for 10 ticks, then released: no more moves */
    release(&w, GDK_KEY_h, 0);
    release(&w, GDK_KEY_space, 0);
    srand(3);
    press(&w, GDK_KEY_R, 0);
    press(&w, GDK_KEY_D, 0);
    fire(&w, 10);
    release(&w, GDK_KEY_l, 0);
    fire(&w, 5);
    spin(20);
    gchar* right = render(w.area);
    g_assert_cmpstr(right, !=, steered);
    g_assert_cmpstr(right, !=, still);
    srand(3);
    press(&w, GDK_KEY_R, 0);
    press(&w, GDK_KEY_D, 0);
    fire(&w, 10);
    release(&w, GDK_KEY_D, 0);
    press(&w, GDK_KEY_D, GDK_CONTROL_MASK); /* held again, then */
    release(&w, GDK_KEY_d, 0);              /* released by its other key */
    fire(&w, 5);
    spin(20);
    gchar* again = render(w.area);
    g_assert_cmpstr(again, ==, right);
    /* Held all along: further */
    srand(3);
    press(&w, GDK_KEY_R, 0);
    press(&w, GDK_KEY_D, 0);
    fire(&w, 15);
    spin(20);
    gchar* held = render(w.area);
    g_assert_cmpstr(held, !=, right);
    g_free(still);
    g_free(steered);
    g_free(right);
    g_free(again);
    g_free(held);
    world_free(&w);
}

static void test_fire(void) {
    if (no_display()) return;
    World w;
    world_init(&w);
    /* Firing under the fleet: aliens shot, the score up */
    for (gint i = 0; i < 300 && score_of(&w) == 0; i++) {
        g_assert_true(press(&w, GDK_KEY_space, 0));
        fire(&w, 1);
    }
    gint score = score_of(&w);
    g_assert_cmpint(score, >, 0);
    g_assert_cmpint(score % 10, ==, 0);
    /* Restart: back to 0 at the next tick, the board focused by the button */
    gtk_window_set_focus(GTK_WINDOW(w.win), NULL);
    GtkWidget* restart = gtk_widget_get_last_child(gtk_widget_get_first_child(w.tab));
    g_signal_emit_by_name(restart, "clicked");
    fire(&w, 1);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(w.score)), ==, "Score: 0   High: 3000   Lives: 3   Wave: 1");
    g_assert_true(gtk_window_get_focus(GTK_WINDOW(w.win)) == w.area);
    world_free(&w);
}

static void test_keys(void) {
    if (no_display()) return;
    World w;
    world_init(&w);
    closed = 0;
    g_assert_false(press(&w, GDK_KEY_q, GDK_CONTROL_MASK));
    g_assert_false(press(&w, GDK_KEY_Q, GDK_CONTROL_MASK));
    g_assert_false(press(&w, GDK_KEY_x, 0));
    g_assert_false(press(&w, GDK_KEY_Up, 0));
    g_assert_cmpint(closed, ==, 0);
    g_assert_true(press(&w, GDK_KEY_W, GDK_CONTROL_MASK));
    g_assert_cmpint(closed, ==, 1);
    world_free(&w);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/game_space/built", test_built);
    g_test_add_func("/game_space/tick", test_tick);
    g_test_add_func("/game_space/steer", test_steer);
    g_test_add_func("/game_space/fire", test_fire);
    g_test_add_func("/game_space/keys", test_keys);
    return g_test_run();
}
