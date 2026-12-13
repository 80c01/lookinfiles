/* Unit tests of workspace_menu (rust/lookin/src/workspace/workspace_menu.rs):
 * the popover built on the map (items, the Alt+- hint on the current
 * workspace only, Close Workspace insensitive with one workspace), nothing
 * for an index out of range, Save as Bookmark… emitting
 * APP_EVENT_SAVE_WORKSPACE_BOOKMARK with session_save_ws set, Close
 * Workspace calling close after the popover is gone (not when the
 * workspace went meanwhile), the popover unparented once closed. Needs a
 * display: skipped without one. */
#include "workspace/workspace_menu.h"
#include "core/app_events.h"
#include "display_test.h"

static gint saves, closes, closed_idx;

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

static void on_save(AppData* app) {
    (void)app;
    saves++;
}

static void on_close(AppData* app, gint idx) {
    (void)app;
    closes++;
    closed_idx = idx;
}

static GtkWidget* popover_of(GtkWidget* map) {
    for (GtkWidget* c = gtk_widget_get_first_child(map); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (GTK_IS_POPOVER(c)) return c;
    }
    return NULL;
}

/* The item buttons of the popover's box, in order */
static GtkWidget* item(GtkWidget* popover, gint n) {
    GtkWidget* box = gtk_popover_get_child(GTK_POPOVER(popover));
    for (GtkWidget* c = gtk_widget_get_first_child(box); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (GTK_IS_BUTTON(c) && n-- == 0) return c;
    }
    return NULL;
}

static const gchar* item_text(GtkWidget* btn) {
    GtkWidget* row = gtk_button_get_child(GTK_BUTTON(btn));
    return gtk_label_get_text(GTK_LABEL(gtk_widget_get_first_child(row)));
}

static const gchar* item_hint(GtkWidget* btn) {
    GtkWidget* row = gtk_button_get_child(GTK_BUTTON(btn));
    GtkWidget* last = gtk_widget_get_last_child(row);
    return last == gtk_widget_get_first_child(row) ? NULL : gtk_label_get_text(GTK_LABEL(last));
}

typedef struct {
    AppData* app;
    GtkWidget* win;
    GtkWidget* map;
} Fixture;

static void setup(Fixture* f, gint workspaces, gint current) {
    saves = closes = 0;
    closed_idx = -1;
    f->app = g_new0(AppData, 1);
    f->app->num_workspaces = workspaces;
    f->app->current_ws = current;
    f->app->session_save_ws = -1;
    app_events_subscribe(f->app, APP_EVENT_SAVE_WORKSPACE_BOOKMARK, on_save);
    f->map = gtk_drawing_area_new();
    gtk_widget_set_size_request(f->map, 200, 30);
    f->win = display_test_window(f->map);
}

static void teardown(Fixture* f) {
    GtkWidget* pop = popover_of(f->map);
    if (pop != NULL) gtk_popover_popdown(GTK_POPOVER(pop));
    spin(50);
    gtk_window_destroy(GTK_WINDOW(f->win));
    spin(20);
    app_events_free(f->app);
    g_free(f->app);
}

static void test_built(void) {
    if (no_display()) return;
    Fixture f;
    setup(&f, 3, 1);
    workspace_menu_popup(f.app, f.map, 40.6, 12.2, 1, on_close);
    GtkWidget* pop = popover_of(f.map);
    g_assert_nonnull(pop);
    g_assert_true(gtk_widget_get_visible(pop));
    g_assert_false(gtk_popover_get_has_arrow(GTK_POPOVER(pop)));
    g_assert_cmpint(gtk_popover_get_position(GTK_POPOVER(pop)), ==, GTK_POS_BOTTOM);
    g_assert_cmpint(gtk_widget_get_halign(pop), ==, GTK_ALIGN_START);
    GdkRectangle r;
    g_assert_true(gtk_popover_get_pointing_to(GTK_POPOVER(pop), &r));
    g_assert_cmpint(r.x, ==, 40);
    g_assert_cmpint(r.y, ==, 12);
    g_assert_cmpint(r.width, ==, 1);
    g_assert_cmpint(r.height, ==, 1);
    GtkWidget* save = item(pop, 0);
    GtkWidget* rm = item(pop, 1);
    g_assert_cmpstr(item_text(save), ==, "Save as Bookmark…");
    g_assert_null(item_hint(save));
    g_assert_true(gtk_widget_get_sensitive(save));
    g_assert_false(gtk_button_get_has_frame(GTK_BUTTON(save)));
    g_assert_cmpstr(item_text(rm), ==, "Close Workspace");
    g_assert_cmpstr(item_hint(rm), ==, "Alt+-");
    GtkWidget* hint = gtk_widget_get_last_child(gtk_button_get_child(GTK_BUTTON(rm)));
    g_assert_true(gtk_widget_has_css_class(hint, "dim-label"));
    g_assert_true(gtk_widget_get_sensitive(rm));
    GtkWidget* sep = gtk_widget_get_next_sibling(save);
    g_assert_true(GTK_IS_SEPARATOR(sep));
    g_assert_cmpint(gtk_widget_get_margin_top(sep), ==, 3);
    g_assert_cmpint(gtk_widget_get_margin_bottom(sep), ==, 3);
    teardown(&f);
}

static void test_other_and_single(void) {
    if (no_display()) return;
    Fixture f;
    setup(&f, 3, 0);
    workspace_menu_popup(f.app, f.map, 5, 5, 2, on_close);
    GtkWidget* pop = popover_of(f.map);
    g_assert_null(item_hint(item(pop, 1))); /* not the current workspace: no key */
    teardown(&f);
    setup(&f, 1, 0);
    workspace_menu_popup(f.app, f.map, 5, 5, 0, on_close);
    pop = popover_of(f.map);
    g_assert_false(gtk_widget_get_sensitive(item(pop, 1))); /* the last one stays */
    g_assert_true(gtk_widget_get_sensitive(item(pop, 0)));
    teardown(&f);
}

static void test_out_of_range(void) {
    if (no_display()) return;
    Fixture f;
    setup(&f, 2, 0);
    workspace_menu_popup(f.app, f.map, 5, 5, 2, on_close);
    workspace_menu_popup(f.app, f.map, 5, 5, -1, on_close);
    workspace_menu_popup(NULL, f.map, 5, 5, 0, on_close);
    workspace_menu_popup(f.app, NULL, 5, 5, 0, on_close);
    g_assert_null(popover_of(f.map));
    teardown(&f);
}

static void test_save(void) {
    if (no_display()) return;
    Fixture f;
    setup(&f, 3, 0);
    workspace_menu_popup(f.app, f.map, 5, 5, 2, on_close);
    GtkWidget* pop = popover_of(f.map);
    g_signal_emit_by_name(item(pop, 0), "clicked");
    g_assert_false(gtk_widget_get_visible(pop));
    g_assert_cmpint(saves, ==, 0); /* after the popover is gone */
    spin(100);
    g_assert_cmpint(saves, ==, 1);
    g_assert_cmpint(f.app->session_save_ws, ==, 2);
    g_assert_cmpint(closes, ==, 0);
    g_assert_null(popover_of(f.map)); /* unparented once closed */
    teardown(&f);
}

static void test_close(void) {
    if (no_display()) return;
    Fixture f;
    setup(&f, 3, 0);
    workspace_menu_popup(f.app, f.map, 5, 5, 1, on_close);
    g_signal_emit_by_name(item(popover_of(f.map), 1), "clicked");
    g_assert_cmpint(closes, ==, 0);
    spin(100);
    g_assert_cmpint(closes, ==, 1);
    g_assert_cmpint(closed_idx, ==, 1);
    g_assert_cmpint(saves, ==, 0);
    g_assert_cmpint(f.app->session_save_ws, ==, -1);
    /* The workspace went before the action ran: nothing */
    workspace_menu_popup(f.app, f.map, 5, 5, 2, on_close);
    g_signal_emit_by_name(item(popover_of(f.map), 1), "clicked");
    f.app->num_workspaces = 2;
    spin(100);
    g_assert_cmpint(closes, ==, 1);
    workspace_menu_popup(f.app, f.map, 5, 5, 1, on_close);
    g_signal_emit_by_name(item(popover_of(f.map), 0), "clicked");
    f.app->num_workspaces = 1;
    spin(100);
    g_assert_cmpint(saves, ==, 0);
    teardown(&f);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/workspace_menu/built", test_built);
    g_test_add_func("/workspace_menu/other_and_single", test_other_and_single);
    g_test_add_func("/workspace_menu/out_of_range", test_out_of_range);
    g_test_add_func("/workspace_menu/save", test_save);
    g_test_add_func("/workspace_menu/close", test_close);
    return g_test_run();
}
