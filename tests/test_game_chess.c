/* Unit tests of game_chess (rust/lookin/src/games/game_chess.rs): the tab
 * built (title, status, buttons, footer, the drawing area to focus), moves
 * by the cursor keys and by clicks, a checkmate (the board frozen after
 * it), castling (not out of check), en passant, the AI's reply, the Mode
 * and New Game buttons, the keys left to others (Ctrl+Q, unknown keys) and
 * Ctrl+W closing the tab. Needs a display: skipped without one. */
#include "games/game_chess.h"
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
    GtkWidget* status;
    GtkWidget* mode;
    GtkWidget* restart;
    GtkEventController* keys;
    GtkGesture* click;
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
    w->tab = game_chess_create_tab(w->app);
    w->area = g_object_get_data(G_OBJECT(w->tab), "game-focus-widget");
    GtkWidget* header = gtk_widget_get_first_child(w->tab);
    w->status = gtk_widget_get_next_sibling(gtk_widget_get_first_child(header));
    w->mode = gtk_widget_get_next_sibling(w->status);
    w->restart = gtk_widget_get_next_sibling(w->mode);
    GListModel* list = gtk_widget_observe_controllers(w->area);
    for (guint i = 0; i < g_list_model_get_n_items(list); i++) {
        GtkEventController* c = g_list_model_get_item(list, i);
        if (GTK_IS_EVENT_CONTROLLER_KEY(c)) w->keys = c;
        if (GTK_IS_GESTURE_CLICK(c)) w->click = GTK_GESTURE(c);
        g_object_unref(c);
    }
    g_object_unref(list);
    gtk_widget_set_size_request(w->tab, 600, 500);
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


/* A click in the middle of square (r, c): the game's geometry */
static void square(World* w, gint r, gint c) {
    gint width = gtk_widget_get_width(w->area), height = gtk_widget_get_height(w->area);
    gfloat avail = (width < height) ? (width * 0.92f) : (height * 0.88f);
    gfloat pad = avail * 0.04f;
    if (pad < 16.0f) pad = 16.0f;
    gfloat sq = (avail - 2.0f * pad) / 8.0f;
    if (sq < 8.0f) sq = 8.0f;
    gfloat ox = (width - sq * 8.0f) * 0.5f, oy = (height - sq * 8.0f) * 0.5f;
    g_signal_emit_by_name(w->click, "pressed", 1, ox + (c + 0.5) * sq, oy + (r + 0.5) * sq);
}

/* A move by two clicks */
static void move(World* w, gint fr, gint fc, gint tr, gint tc) {
    square(w, fr, fc);
    square(w, tr, tc);
}

static const gchar* status(World* w) {
    return gtk_label_get_text(GTK_LABEL(w->status));
}

static void two_players(World* w) {
    g_signal_emit_by_name(w->mode, "clicked");
    g_assert_cmpstr(gtk_button_get_label(GTK_BUTTON(w->mode)), ==, "Mode: 2 Player");
}

static void test_built(void) {
    if (no_display()) return;
    World w;
    world_init(&w);
    GtkWidget* header = gtk_widget_get_first_child(w.tab);
    g_assert_cmpstr(gtk_label_get_label(GTK_LABEL(gtk_widget_get_first_child(header))), ==, "<b>CHESS</b>");
    g_assert_cmpstr(status(&w), ==, "White to move");
    g_assert_cmpstr(gtk_button_get_label(GTK_BUTTON(w.mode)), ==, "Mode: vs AI");
    g_assert_cmpstr(gtk_button_get_label(GTK_BUTTON(w.restart)), ==, "New Game (R)");
    g_assert_false(gtk_widget_get_focusable(w.mode));
    g_assert_false(gtk_widget_get_focusable(w.restart));
    g_assert_true(gtk_widget_get_focusable(w.area));
    GtkWidget* footer = gtk_widget_get_last_child(w.tab);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(footer)), ==,
                    "Click or Arrows to select piece and target square  |  Space/Enter: Select/Move  |  R: New Game");
    world_free(&w);
}

static void test_keys_move(void) {
    if (no_display()) return;
    World w;
    world_init(&w);
    two_players(&w);
    spin(20);
    gchar* start = render(w.area);
    /* The cursor starts on e2: e2-e4 */
    g_assert_true(press(&w, GDK_KEY_Return, 0));
    g_assert_true(press(&w, GDK_KEY_Up, 0));
    g_assert_true(press(&w, GDK_KEY_k, 0));
    g_assert_true(press(&w, GDK_KEY_space, 0));
    g_assert_cmpstr(status(&w), ==, "Black to move");
    /* e7-e5 */
    for (gint i = 0; i < 3; i++) press(&w, GDK_KEY_Up, 0);
    press(&w, GDK_KEY_Return, 0);
    press(&w, GDK_KEY_j, 0);
    press(&w, GDK_KEY_Down, 0);
    press(&w, GDK_KEY_Return, 0);
    g_assert_cmpstr(status(&w), ==, "White to move");
    /* An empty square picked: nothing; a pawn to a square it cannot reach: dropped */
    press(&w, GDK_KEY_Return, 0);
    g_assert_cmpstr(status(&w), ==, "White to move");
    /* The cursor stays on the board */
    for (gint i = 0; i < 10; i++) press(&w, GDK_KEY_h, 0);
    for (gint i = 0; i < 10; i++) press(&w, GDK_KEY_Left, 0);
    for (gint i = 0; i < 10; i++) press(&w, GDK_KEY_Right, 0);
    for (gint i = 0; i < 10; i++) press(&w, GDK_KEY_l, 0);
    /* R: a new game, the board as it started */
    g_assert_true(press(&w, GDK_KEY_R, 0));
    g_assert_cmpstr(status(&w), ==, "White to move");
    spin(20);
    gchar* again = render(w.area);
    g_assert_cmpstr(again, ==, start);
    g_free(start);
    g_free(again);
    world_free(&w);
}

static void test_mate(void) {
    if (no_display()) return;
    World w;
    world_init(&w);
    two_players(&w);
    /* Fool's mate */
    move(&w, 6, 5, 5, 5);
    g_assert_cmpstr(status(&w), ==, "Black to move");
    move(&w, 1, 4, 3, 4);
    move(&w, 6, 6, 4, 6);
    move(&w, 0, 3, 4, 7);
    g_assert_cmpstr(status(&w), ==, "Checkmate! Black wins!");
    /* Frozen: clicks and Return do nothing */
    spin(20);
    gchar* over = render(w.area);
    move(&w, 6, 0, 5, 0);
    g_assert_cmpstr(status(&w), ==, "Checkmate! Black wins!");
    spin(20);
    gchar* after = render(w.area);
    g_assert_cmpstr(after, ==, over);
    g_free(over);
    g_free(after);
    /* A check, not mate: e4, f5, Qh5+ */
    g_signal_emit_by_name(w.restart, "clicked");
    g_assert_cmpstr(status(&w), ==, "White to move");
    g_assert_true(gtk_window_get_focus(GTK_WINDOW(w.win)) == w.area);
    move(&w, 6, 4, 4, 4);
    move(&w, 1, 5, 3, 5);
    move(&w, 7, 3, 3, 7);
    g_assert_cmpstr(status(&w), ==, "Black in Check!");
    /* Out of check only: a pawn move leaving the king in check is refused */
    move(&w, 1, 0, 2, 0);
    g_assert_cmpstr(status(&w), ==, "Black in Check!");
    move(&w, 1, 6, 2, 6);
    g_assert_cmpstr(status(&w), ==, "White to move");
    world_free(&w);
}

static void test_castle_en_passant(void) {
    if (no_display()) return;
    World w;
    world_init(&w);
    two_players(&w);
    move(&w, 6, 4, 4, 4); /* e4 */
    move(&w, 1, 0, 2, 0); /* a6 */
    move(&w, 4, 4, 3, 4); /* e5 */
    move(&w, 1, 3, 3, 3); /* d5 */
    move(&w, 3, 4, 2, 3); /* exd6 e.p. */
    g_assert_cmpstr(status(&w), ==, "Black to move");
    move(&w, 1, 2, 2, 3); /* cxd6: the white pawn is on d6 */
    g_assert_cmpstr(status(&w), ==, "White to move");
    move(&w, 7, 6, 5, 5); /* Nf3 */
    move(&w, 2, 3, 3, 3); /* d5: the black pawn of d5 was taken */
    g_assert_cmpstr(status(&w), ==, "White to move");
    move(&w, 7, 5, 4, 2); /* Bc4 */
    move(&w, 3, 3, 4, 2); /* dxc4 */
    move(&w, 7, 4, 7, 6); /* O-O */
    g_assert_cmpstr(status(&w), ==, "Black to move");
    move(&w, 1, 7, 2, 7); /* h6 */
    move(&w, 7, 5, 7, 4); /* Rf1-e1: the rook went to f1 */
    g_assert_cmpstr(status(&w), ==, "Black to move");
    world_free(&w);
}

static void test_castle_in_check(void) {
    if (no_display()) return;
    World w;
    world_init(&w);
    two_players(&w);
    /* 1. e3 a6 2. Nf3 a5 3. Be2 e6 4. d4 Bb4+: f1 and g1 empty, in check */
    move(&w, 6, 4, 5, 4);
    move(&w, 1, 0, 2, 0);
    move(&w, 7, 6, 5, 5);
    move(&w, 2, 0, 3, 0);
    move(&w, 7, 5, 6, 4);
    move(&w, 1, 4, 2, 4);
    move(&w, 6, 3, 4, 3);
    move(&w, 0, 5, 4, 1);
    g_assert_cmpstr(status(&w), ==, "White in Check!");
    /* No castling out of check */
    move(&w, 7, 4, 7, 6);
    g_assert_cmpstr(status(&w), ==, "White in Check!");
    /* c3 blocks; then castling is open */
    move(&w, 6, 2, 5, 2);
    g_assert_cmpstr(status(&w), ==, "Black to move");
    move(&w, 1, 7, 2, 7);
    move(&w, 7, 4, 7, 6);
    g_assert_cmpstr(status(&w), ==, "Black to move");
    world_free(&w);
}

static void test_ai(void) {
    if (no_display()) return;
    World w;
    world_init(&w);
    /* vs AI: e4, the AI answers (Nc6, the first move to the centre) */
    move(&w, 6, 4, 4, 4);
    g_assert_cmpstr(status(&w), ==, "White to move");
    square(&w, 5, 0);
    spin(20);
    gchar* ai = render(w.area);
    /* The same by hand, two players */
    g_signal_emit_by_name(w.restart, "clicked");
    two_players(&w);
    move(&w, 6, 4, 4, 4);
    move(&w, 0, 1, 2, 2);
    square(&w, 5, 0);
    spin(20);
    gchar* hand = render(w.area);
    g_assert_cmpstr(ai, ==, hand);
    g_free(ai);
    g_free(hand);
    /* Back to the AI on Black's turn: clicks wait */
    move(&w, 6, 3, 4, 3);
    g_assert_cmpstr(status(&w), ==, "Black to move");
    g_signal_emit_by_name(w.mode, "clicked");
    g_assert_cmpstr(gtk_button_get_label(GTK_BUTTON(w.mode)), ==, "Mode: vs AI");
    move(&w, 1, 7, 2, 7);
    g_assert_cmpstr(status(&w), ==, "Black to move");
    world_free(&w);
}

static void test_keys(void) {
    if (no_display()) return;
    World w;
    world_init(&w);
    closed = 0;
    g_assert_false(press(&w, GDK_KEY_q, GDK_CONTROL_MASK));
    g_assert_false(press(&w, GDK_KEY_x, 0));
    g_assert_false(press(&w, GDK_KEY_w, 0));
    g_assert_cmpint(closed, ==, 0);
    g_assert_true(press(&w, GDK_KEY_W, GDK_CONTROL_MASK));
    g_assert_cmpint(closed, ==, 1);
    world_free(&w);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/game_chess/built", test_built);
    g_test_add_func("/game_chess/keys_move", test_keys_move);
    g_test_add_func("/game_chess/mate", test_mate);
    g_test_add_func("/game_chess/castle_en_passant", test_castle_en_passant);
    g_test_add_func("/game_chess/castle_in_check", test_castle_in_check);
    g_test_add_func("/game_chess/ai", test_ai);
    g_test_add_func("/game_chess/keys", test_keys);
    return g_test_run();
}
