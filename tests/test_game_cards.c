/* Unit tests of game_cards (rust/lookin/src/games/game_cards.rs): the tab
 * built on each game (title, game label, buttons, footer, the drawing area
 * to focus), the Switch button cycling the games, Blackjack dealt and
 * played by keys, the Solitaire stock drawn and recycled, Memory cards
 * flipped and reset (a card clicked twice not a pair), the keys left to
 * others (Ctrl+Q, unknown keys) and Ctrl+W closing the tab. Needs a
 * display: skipped without one. */
#include "games/game_cards.h"
#include "core/app_events.h"
#include "display_test.h"

#include <stdlib.h>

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
    GtkWidget* label;
    GtkEventController* keys;
    GtkGesture* click;
} World;

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

static void world_init(World* w, const gchar* game) {
    w->app = g_new0(AppData, 1);
    app_events_subscribe(w->app, APP_EVENT_CLOSE_TAB, on_close);
    srand(11);
    w->tab = game_cards_create_tab(w->app, game);
    w->area = g_object_get_data(G_OBJECT(w->tab), "game-focus-widget");
    w->label = gtk_widget_get_next_sibling(gtk_widget_get_first_child(gtk_widget_get_first_child(w->tab)));
    GListModel* list = gtk_widget_observe_controllers(w->area);
    for (guint i = 0; i < g_list_model_get_n_items(list); i++) {
        GtkEventController* c = g_list_model_get_item(list, i);
        if (GTK_IS_EVENT_CONTROLLER_KEY(c)) w->keys = c;
        if (GTK_IS_GESTURE_CLICK(c)) w->click = GTK_GESTURE(c);
        g_object_unref(c);
    }
    g_object_unref(list);
    gtk_widget_set_size_request(w->tab, 800, 600);
    w->win = display_test_window(w->tab);
}

static void world_free(World* w) {
    gtk_window_destroy(GTK_WINDOW(w->win));
    spin(30);
    app_events_free(w->app);
    g_free(w->app);
}

static gboolean press(World* w, guint keyval, GdkModifierType state) {
    gboolean done = FALSE;
    g_signal_emit_by_name(w->keys, "key-pressed", keyval, 0, state, &done);
    return done;
}

static void click(World* w, gint n, gdouble x, gdouble y) {
    g_signal_emit_by_name(w->click, "pressed", n, x, y);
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
    static const struct {
        const gchar* game;
        const gchar* label;
    } CASES[] = {
        {"blackjack", "Game: Blackjack (21)"},
        {"solitaire", "Game: Klondike Solitaire"},
        {"memory", "Game: Memory Match"},
        {"poker", "Game: Blackjack (21)"},
        {NULL, "Game: Blackjack (21)"},
    };
    for (guint i = 0; i < G_N_ELEMENTS(CASES); i++) {
        World w;
        world_init(&w, CASES[i].game);
        GtkWidget* title = gtk_widget_get_first_child(gtk_widget_get_first_child(w.tab));
        g_assert_cmpstr(gtk_label_get_label(GTK_LABEL(title)), ==, "<b>CARD GAMES</b>");
        g_assert_true(gtk_label_get_use_markup(GTK_LABEL(title)));
        g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(w.label)), ==, CASES[i].label);
        g_assert_true(gtk_widget_get_hexpand(w.label));
        GtkWidget* sw = gtk_widget_get_next_sibling(w.label);
        GtkWidget* restart = gtk_widget_get_next_sibling(sw);
        g_assert_cmpstr(gtk_button_get_label(GTK_BUTTON(sw)), ==, "Switch Card Game");
        g_assert_cmpstr(gtk_button_get_label(GTK_BUTTON(restart)), ==, "New Game (R)");
        g_assert_false(gtk_widget_get_focusable(sw));
        g_assert_true(gtk_widget_get_focusable(w.area));
        GtkWidget* footer = gtk_widget_get_last_child(w.tab);
        g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(footer)), ==,
                        "Blackjack: D: Deal, H: Hit, S: Stand  |  Solitaire & Memory: Click cards to play  |  R: Reset");
        world_free(&w);
    }
}

static void test_switch(void) {
    if (no_display()) return;
    World w;
    world_init(&w, "solitaire");
    GtkWidget* sw = gtk_widget_get_next_sibling(w.label);
    gchar* sol = render(w.area);
    gtk_window_set_focus(GTK_WINDOW(w.win), NULL);
    g_signal_emit_by_name(sw, "clicked");
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(w.label)), ==, "Game: Memory Match");
    g_assert_true(gtk_window_get_focus(GTK_WINDOW(w.win)) == w.area);
    g_signal_emit_by_name(sw, "clicked");
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(w.label)), ==, "Game: Blackjack (21)");
    g_signal_emit_by_name(sw, "clicked");
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(w.label)), ==, "Game: Klondike Solitaire");
    spin(20);
    gchar* again = render(w.area);
    g_assert_cmpstr(sol, ==, again); /* the game kept */
    g_free(sol);
    g_free(again);
    world_free(&w);
}

static void test_blackjack(void) {
    if (no_display()) return;
    World w;
    world_init(&w, "blackjack");
    gchar* start = render(w.area);
    /* No round: hit and stand do nothing */
    g_assert_true(press(&w, GDK_KEY_h, 0));
    g_assert_true(press(&w, GDK_KEY_S, 0));
    spin(20);
    gchar* idle = render(w.area);
    g_assert_cmpstr(idle, ==, start);
    /* Dealt: cards on the table */
    g_assert_true(press(&w, GDK_KEY_D, 0));
    spin(20);
    gchar* dealt = render(w.area);
    g_assert_cmpstr(dealt, !=, start);
    /* Played out by the dealer: the round over, hit does nothing */
    g_assert_true(press(&w, GDK_KEY_s, 0));
    spin(20);
    gchar* stood = render(w.area);
    g_assert_cmpstr(stood, !=, dealt);
    g_assert_true(press(&w, GDK_KEY_H, 0));
    spin(20);
    gchar* after = render(w.area);
    g_assert_cmpstr(after, ==, stood);
    /* The actions bar takes clicks: deal at its left */
    click(&w, 1, 20, 380);
    spin(20);
    gchar* clicked = render(w.area);
    g_assert_cmpstr(clicked, !=, after);
    /* Reset: the status changes, the cards stay */
    g_assert_true(press(&w, GDK_KEY_r, 0));
    spin(20);
    gchar* reset = render(w.area);
    g_assert_cmpstr(reset, !=, clicked);
    g_free(start);
    g_free(idle);
    g_free(dealt);
    g_free(stood);
    g_free(after);
    g_free(clicked);
    g_free(reset);
    world_free(&w);
}

static void test_solitaire(void) {
    if (no_display()) return;
    World w;
    world_init(&w, "solitaire");
    gchar* start = render(w.area);
    /* The keys of Blackjack are consumed and do nothing here */
    g_assert_true(press(&w, GDK_KEY_d, 0));
    spin(20);
    gchar* same = render(w.area);
    g_assert_cmpstr(same, ==, start);
    gtk_window_set_focus(GTK_WINDOW(w.win), NULL);
    click(&w, 1, 50, 50);
    g_assert_true(gtk_window_get_focus(GTK_WINDOW(w.win)) == w.area);
    spin(20);
    gchar* drawn = render(w.area);
    g_assert_cmpstr(drawn, !=, start);
    /* The 24 cards of the stock drawn, then the waste recycled */
    for (gint i = 1; i < 24; i++) click(&w, 1, 50, 50);
    spin(20);
    gchar* empty = render(w.area);
    g_assert_cmpstr(empty, !=, drawn);
    click(&w, 1, 50, 50);
    spin(20);
    gchar* recycled = render(w.area);
    g_assert_cmpstr(recycled, ==, start);
    g_free(start);
    g_free(same);
    g_free(drawn);
    g_free(empty);
    g_free(recycled);
    world_free(&w);
}

static void test_memory(void) {
    if (no_display()) return;
    World w;
    world_init(&w, "memory");
    gchar* start = render(w.area); /* (once the area has its size) */
    gint width = gtk_widget_get_width(w.area);
    gdouble ox = (width - 4 * 90.0) * 0.5;
    click(&w, 1, ox + 10, 60);
    spin(20);
    gchar* one = render(w.area);
    g_assert_cmpstr(one, !=, start);
    click(&w, 1, ox + 10, 60); /* the same card: nothing */
    click(&w, 1, ox - 20, 60); /* beside the grid: nothing */
    spin(20);
    gchar* same = render(w.area);
    g_assert_cmpstr(same, ==, one);
    click(&w, 1, ox + 100, 60);
    spin(20);
    gchar* two = render(w.area);
    g_assert_cmpstr(two, !=, one);
    /* Reset: all face down again */
    g_assert_true(press(&w, GDK_KEY_R, 0));
    spin(20);
    gchar* reset = render(w.area);
    g_assert_cmpstr(reset, ==, start);
    g_free(start);
    g_free(one);
    g_free(same);
    g_free(two);
    g_free(reset);
    world_free(&w);
}

/* Cards a, b, c of the grid clicked (the same deal each time), the first
 * one twice when twice is set: its render */
static gchar* memory_after(gboolean twice, gint a, gint b, gint c) {
    World w;
    world_init(&w, "memory");
    gchar* start = render(w.area);
    g_free(start);
    gdouble ox = (gtk_widget_get_width(w.area) - 4 * 90.0) * 0.5;
    gint cards[] = {a, a, b, c};
    for (guint i = 0; i < G_N_ELEMENTS(cards); i++) {
        if (i == 1 && !twice) continue;
        click(&w, 1, ox + (cards[i] % 4) * 90 + 30, 50 + (cards[i] / 4) * 115 + 50);
    }
    spin(20);
    gchar* shown = render(w.area);
    world_free(&w);
    return shown;
}

static void test_memory_same_card(void) {
    if (no_display()) return;
    /* A card clicked twice is not a pair with itself: as clicked once */
    for (gint k = 0; k < 3; k++) {
        gchar* once = memory_after(FALSE, k, 5 + k, 10 + k);
        gchar* twice = memory_after(TRUE, k, 5 + k, 10 + k);
        g_assert_cmpstr(once, ==, twice);
        g_free(once);
        g_free(twice);
    }
}

static void test_keys(void) {
    if (no_display()) return;
    World w;
    world_init(&w, "blackjack");
    closed = 0;
    g_assert_false(press(&w, GDK_KEY_q, GDK_CONTROL_MASK));
    g_assert_false(press(&w, GDK_KEY_Q, GDK_CONTROL_MASK));
    g_assert_false(press(&w, GDK_KEY_x, 0));
    g_assert_false(press(&w, GDK_KEY_space, 0));
    g_assert_cmpint(closed, ==, 0);
    g_assert_true(press(&w, GDK_KEY_w, GDK_CONTROL_MASK));
    g_assert_cmpint(closed, ==, 1);
    world_free(&w);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/game_cards/built", test_built);
    g_test_add_func("/game_cards/switch", test_switch);
    g_test_add_func("/game_cards/blackjack", test_blackjack);
    g_test_add_func("/game_cards/solitaire", test_solitaire);
    g_test_add_func("/game_cards/memory", test_memory);
    g_test_add_func("/game_cards/memory_same_card", test_memory_same_card);
    g_test_add_func("/game_cards/keys", test_keys);
    return g_test_run();
}
