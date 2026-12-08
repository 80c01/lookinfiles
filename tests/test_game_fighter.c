/* Unit tests of game_fighter (rust/lookin/src/games/game_fighter.rs): the
 * tab built (title, labels, buttons, footer, the drawing area to focus),
 * the 33 ms tick (fired by the test: the clock and the announcement,
 * nothing while paused or unmapped), Ryu walking while a key is held, a
 * round fought to its end, the rematch button, the keys left to others
 * (Ctrl+Q, unknown keys) and Ctrl+W closing the tab. Needs a display:
 * skipped without one. */
#include "games/game_fighter.h"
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
    w->tab = game_fighter_create_tab(w->app);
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
    w->timer = g_main_context_find_source_by_user_data(NULL, g_object_get_data(G_OBJECT(w->tab), "fighter-data"));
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


static void test_built(void) {
    if (no_display()) return;
    World w;
    world_init(&w);
    GtkWidget* header = gtk_widget_get_first_child(w.tab);
    g_assert_cmpstr(gtk_label_get_label(GTK_LABEL(gtk_widget_get_first_child(header))), ==, "<b>STREET FIGHTER</b>");
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(w.score)), ==, "Round 1   Timer: 99   Rounds: 0 - 0");
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(w.status)), ==, "FIGHT!");
    GtkWidget* pause = gtk_widget_get_next_sibling(w.status);
    GtkWidget* rematch = gtk_widget_get_next_sibling(pause);
    g_assert_cmpstr(gtk_button_get_label(GTK_BUTTON(pause)), ==, "Pause (P)");
    g_assert_cmpstr(gtk_button_get_label(GTK_BUTTON(rematch)), ==, "Rematch (R)");
    g_assert_false(gtk_widget_get_focusable(rematch));
    g_assert_true(gtk_widget_get_focusable(w.area));
    GtkWidget* footer = gtk_widget_get_last_child(w.tab);
    g_assert_true(g_str_has_prefix(gtk_label_get_text(GTK_LABEL(footer)), "← / →: Move/Block  |  ↑: Jump  |  ↓: Crouch"));
    world_free(&w);
}

static void test_tick(void) {
    if (no_display()) return;
    World w;
    world_init(&w);
    fire(&w, 1);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(w.score)), ==, "Round 1   Timer: 98   Rounds: 0 - 0");
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(w.status)), ==, "FIGHT!");
    fire(&w, 43); /* the announcement shown 45 ticks */
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(w.status)), ==, "FIGHT!");
    fire(&w, 1);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(w.status)), ==, "");
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(w.score)), ==, "Round 1   Timer: 97   Rounds: 0 - 0");
    /* Paused: nothing */
    g_assert_true(press(&w, GDK_KEY_p, 0));
    spin(20);
    gchar* before = render(w.area);
    fire(&w, 40);
    spin(20);
    gchar* paused = render(w.area);
    g_assert_cmpstr(paused, ==, before);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(w.score)), ==, "Round 1   Timer: 97   Rounds: 0 - 0");
    g_assert_true(press(&w, GDK_KEY_P, 0));
    /* Unmapped: nothing */
    gtk_widget_set_visible(w.tab, FALSE);
    spin(20);
    fire(&w, 40);
    gtk_widget_set_visible(w.tab, TRUE);
    spin(50);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(w.score)), ==, "Round 1   Timer: 97   Rounds: 0 - 0");
    g_free(before);
    g_free(paused);
    world_free(&w);
}

static void test_walk(void) {
    if (no_display()) return;
    World w;
    world_init(&w);
    /* From the same seed: idle, then walking right for 5 ticks */
    srand(5);
    press(&w, GDK_KEY_R, 0);
    fire(&w, 5);
    spin(20);
    gchar* idle = render(w.area);
    srand(5);
    press(&w, GDK_KEY_r, 0);
    g_assert_true(press(&w, GDK_KEY_l, 0));
    fire(&w, 5);
    spin(20);
    gchar* walked = render(w.area);
    g_assert_cmpstr(idle, !=, walked);
    /* Released: the same as walking 5 ticks then standing */
    srand(5);
    press(&w, GDK_KEY_r, 0);
    press(&w, GDK_KEY_Right, 0);
    fire(&w, 5);
    release(&w, GDK_KEY_Right, 0);
    fire(&w, 3);
    spin(20);
    gchar* stood = render(w.area);
    srand(5);
    press(&w, GDK_KEY_r, 0);
    press(&w, GDK_KEY_Right, 0);
    fire(&w, 8);
    spin(20);
    gchar* held = render(w.area);
    g_assert_cmpstr(stood, !=, held);
    g_free(idle);
    g_free(walked);
    g_free(stood);
    g_free(held);
    world_free(&w);
}

static void test_round(void) {
    if (no_display()) return;
    World w;
    world_init(&w);
    /* Punches and kicks until the round is decided (by K.O. or on time) */
    gboolean over = FALSE;
    for (gint i = 0; i < 3500 && !over; i++) {
        if (i % 4 == 0) press(&w, i % 8 == 0 ? GDK_KEY_a : GDK_KEY_s, 0);
        fire(&w, 1);
        over = g_str_has_suffix(gtk_label_get_text(GTK_LABEL(w.status)), "WINS!");
    }
    g_assert_true(over);
    const gchar* score = gtk_label_get_text(GTK_LABEL(w.score));
    g_assert_true(g_str_has_suffix(score, "Rounds: 1 - 0") || g_str_has_suffix(score, "Rounds: 0 - 1"));
    /* 90 ticks later: round 2 */
    fire(&w, 95);
    g_assert_true(g_str_has_prefix(gtk_label_get_text(GTK_LABEL(w.score)), "Round 2   Timer: 9"));
    /* Rematch: round 1 again, the board focused */
    gtk_window_set_focus(GTK_WINDOW(w.win), NULL);
    g_signal_emit_by_name(gtk_widget_get_last_child(gtk_widget_get_first_child(w.tab)), "clicked");
    fire(&w, 1);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(w.score)), ==, "Round 1   Timer: 98   Rounds: 0 - 0");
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
    g_assert_false(press(&w, GDK_KEY_space, 0));
    g_assert_cmpint(closed, ==, 0);
    g_assert_true(press(&w, GDK_KEY_w, GDK_CONTROL_MASK));
    g_assert_cmpint(closed, ==, 1);
    g_assert_true(press(&w, GDK_KEY_w, 0)); /* W alone: the shoryuken */
    g_assert_cmpint(closed, ==, 1);
    world_free(&w);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/game_fighter/built", test_built);
    g_test_add_func("/game_fighter/tick", test_tick);
    g_test_add_func("/game_fighter/walk", test_walk);
    g_test_add_func("/game_fighter/round", test_round);
    g_test_add_func("/game_fighter/keys", test_keys);
    return g_test_run();
}
