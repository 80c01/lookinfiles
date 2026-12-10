/* Unit tests of tree_nav (rust/lookin/src/explorer/tree_nav.rs): moves
 * through the visible rows (first, last, next, previous, pages, clamped at
 * the ends, from the first row when none is selected), lookup by name (top
 * level, bookmarks skipped) and by path (rows before bookmarks, folders
 * expanded, a row rebuilt while expanding looked up again), reveal_row and
 * its quiet form, the handler blocked, explorer_set_view. Needs a display:
 * skipped without one. */
#include "explorer/tree_nav.h"
#include "explorer/explorer_tree.h"
#include "display_test.h"

static gint handled;
static gboolean rebuild;

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

static void on_selection(ExplorerTree* tree, gpointer data) {
    (void)tree;
    (void)data;
    handled++;
}

/* As the bookmarks view: the children of an expanded folder made again */
static void on_toggled(ExplorerTree* tree, ExplorerRow* row, gboolean expanded, gpointer data) {
    (void)tree;
    (void)data;
    if (!expanded || !rebuild) return;
    GPtrArray* old = g_ptr_array_new_with_free_func(g_object_unref);
    for (guint i = 0; i < explorer_row_n_children(row); i++) g_ptr_array_add(old, g_object_ref(explorer_row_child(row, i)));
    explorer_row_remove_children(row);
    for (guint i = 0; i < old->len; i++) {
        ExplorerRow* k = g_ptr_array_index(old, i);
        explorer_row_append(row, k->type, k->name, k->label, k->path);
    }
    g_ptr_array_free(old, TRUE);
}

typedef struct {
    AppData* app;
    GtkWidget* win;
    ExplorerRow *d1, *d2, *f, *in, *bm;
} Fixture;

/* d1 (in), f, d2 (x), bm -> /d1/in; 40 files after */
static void setup(Fixture* fx) {
    fx->app = g_new0(AppData, 1);
    fx->app->tree = explorer_tree_new();
    ExplorerRow* root = explorer_tree_get_root(fx->app->tree);
    fx->bm = explorer_row_append(root, "bookmark", "in", "mark", "/d1/in");
    fx->d1 = explorer_row_append_container(root, "dir", "d1", "d1", "/d1");
    fx->in = explorer_row_append(fx->d1, "file", "in", "in", "/d1/in");
    fx->f = explorer_row_append(root, "file", "f", "f", "/f");
    fx->d2 = explorer_row_append_container(root, "dir", "d2", "d2", "/d2");
    explorer_row_append(fx->d2, "file", "x", "x", "/d2/x");
    for (gint i = 0; i < 40; i++) {
        gchar* n = g_strdup_printf("n%d", i);
        explorer_row_append(root, "file", n, n, n);
        g_free(n);
    }
    handled = 0;
    rebuild = FALSE;
    fx->app->selection_changed_id = g_signal_connect(fx->app->tree, "selection-changed", G_CALLBACK(on_selection), NULL);
    g_signal_connect(fx->app->tree, "row-toggled", G_CALLBACK(on_toggled), NULL);
    GtkWidget* scroll = gtk_scrolled_window_new();
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), explorer_tree_get_widget(fx->app->tree));
    gtk_widget_set_size_request(scroll, 200, 150);
    fx->win = display_test_window(scroll);
    spin(100);
}

static void teardown(Fixture* fx) {
    gtk_window_destroy(GTK_WINDOW(fx->win));
    spin(20);
    g_object_unref(fx->app->tree);
    g_free(fx->app);
}

static const gchar* selected(Fixture* fx) {
    ExplorerRow* row = tree_nav_selected(fx->app);
    return row != NULL ? row->label : NULL;
}

static void test_moves(void) {
    if (no_display()) return;
    Fixture fx;
    setup(&fx);
    g_assert_null(tree_nav_selected(fx.app));
    select_prev_row(fx.app); /* none selected: the first */
    g_assert_cmpstr(selected(&fx), ==, "mark");
    select_prev_row(fx.app);
    g_assert_cmpstr(selected(&fx), ==, "mark");
    select_next_row(fx.app);
    g_assert_cmpstr(selected(&fx), ==, "d1");
    select_last_row(fx.app);
    g_assert_cmpstr(selected(&fx), ==, "n39");
    select_next_row(fx.app);
    g_assert_cmpstr(selected(&fx), ==, "n39");
    select_first_row(fx.app);
    gint page = explorer_tree_page_rows(fx.app->tree);
    g_assert_cmpint(page, >, 1);
    page_down_rows(fx.app);
    g_assert_cmpint(explorer_tree_position(fx.app->tree, tree_nav_selected(fx.app)), ==, page);
    page_up_rows(fx.app);
    g_assert_cmpstr(selected(&fx), ==, "mark");
    page_up_rows(fx.app);
    g_assert_cmpstr(selected(&fx), ==, "mark");
    /* Less than a page above: clamped to the first row */
    select_row(fx.app, explorer_tree_visible_row(fx.app->tree, 2));
    page_up_rows(fx.app);
    g_assert_cmpstr(selected(&fx), ==, "mark");
    /* Scrolling the selected row */
    select_row(fx.app, explorer_tree_visible_row(fx.app->tree, 20));
    GtkAdjustment* vadj = gtk_scrollable_get_vadjustment(GTK_SCROLLABLE(explorer_tree_get_widget(fx.app->tree)));
    gdouble h = gtk_adjustment_get_upper(vadj) / explorer_tree_n_visible(fx.app->tree);
    top_selected_row(fx.app);
    g_assert_cmpfloat_with_epsilon(gtk_adjustment_get_value(vadj), 20 * h, 0.01);
    bottom_selected_row(fx.app);
    g_assert_cmpfloat_with_epsilon(gtk_adjustment_get_value(vadj), 21 * h - gtk_adjustment_get_page_size(vadj), 0.01);
    center_selected_row(fx.app);
    g_assert_cmpfloat_with_epsilon(gtk_adjustment_get_value(vadj), 20 * h - 0.5 * (gtk_adjustment_get_page_size(vadj) - h), 0.01);
    /* select_row(NULL): nothing; the same row again: the handler again */
    gint before = handled;
    select_row(fx.app, NULL);
    g_assert_cmpint(handled, ==, before);
    select_row(fx.app, tree_nav_selected(fx.app));
    g_assert_cmpint(handled, ==, before + 1);
    teardown(&fx);
}

static void test_lookup(void) {
    if (no_display()) return;
    Fixture fx;
    setup(&fx);
    /* By name: top level only, bookmarks skipped */
    g_assert_true(select_by_name(fx.app, "in") == FALSE);
    g_assert_true(select_by_name(fx.app, "f"));
    g_assert_cmpstr(selected(&fx), ==, "f");
    g_assert_false(select_by_name(fx.app, NULL));
    g_assert_false(select_by_name(fx.app, "zz"));
    /* By path: the row before the bookmark, its folder expanded */
    g_assert_true(select_by_path(fx.app, "/d1/in"));
    g_assert_cmpstr(selected(&fx), ==, "in");
    g_assert_true(explorer_tree_is_expanded(fx.app->tree, fx.d1));
    g_assert_false(select_by_path(fx.app, "/none"));
    g_assert_false(select_by_path(fx.app, NULL));
    /* A bookmark's target only a bookmark has: the bookmark */
    explorer_row_append(explorer_tree_get_root(fx.app->tree), "bookmark", "o", "other", "/elsewhere");
    g_assert_true(select_by_path(fx.app, "/elsewhere"));
    g_assert_cmpstr(selected(&fx), ==, "other");
    /* Rebuilt while expanding: the new copy selected */
    rebuild = TRUE;
    g_assert_true(select_by_path(fx.app, "/d2/x"));
    g_assert_cmpstr(selected(&fx), ==, "x");
    g_assert_true(explorer_tree_get_selected(fx.app->tree)->parent == fx.d2);
    teardown(&fx);
}

static void test_reveal(void) {
    if (no_display()) return;
    Fixture fx;
    setup(&fx);
    g_assert_false(reveal_row(fx.app, NULL));
    g_assert_true(reveal_row(fx.app, fx.in));
    g_assert_cmpstr(selected(&fx), ==, "in");
    gint before = handled;
    explorer_tree_collapse_all(fx.app->tree);
    before = handled;
    g_assert_true(reveal_row_quietly(fx.app, fx.in));
    g_assert_cmpstr(selected(&fx), ==, "in");
    g_assert_cmpint(handled, ==, before); /* quietly */
    /* Rebuilt while expanding: the row is gone, nothing selected */
    explorer_tree_collapse_all(fx.app->tree);
    explorer_tree_unselect_all(fx.app->tree);
    rebuild = TRUE;
    ExplorerRow* x = explorer_row_child(fx.d2, 0);
    g_object_ref(x);
    g_assert_false(reveal_row(fx.app, x));
    g_assert_null(tree_nav_selected(fx.app));
    g_object_unref(x);
    /* Blocked: no handler call */
    before = handled;
    tree_nav_block_selection_handler(fx.app);
    select_row(fx.app, fx.f);
    tree_nav_unblock_selection_handler(fx.app);
    g_assert_cmpint(handled, ==, before);
    select_row(fx.app, fx.bm);
    g_assert_cmpint(handled, ==, before + 1);
    teardown(&fx);
}

static void test_view(void) {
    AppData* app = g_new0(AppData, 1);
    g_assert_null(tree_nav_selected(app));
    g_assert_null(tree_nav_selected(NULL));
    /* No tree or no handler: blocking does nothing */
    tree_nav_block_selection_handler(app);
    tree_nav_unblock_selection_handler(app);
    g_assert_false(explorer_set_view(app, 0));
    g_assert_true(explorer_set_view(app, 2));
    g_assert_cmpint(app->sidebar_view, ==, 2);
    g_assert_false(explorer_set_view(app, 2));
    g_assert_false(explorer_set_view(NULL, 1));
    g_free(app);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/tree_nav/moves", test_moves);
    g_test_add_func("/tree_nav/lookup", test_lookup);
    g_test_add_func("/tree_nav/reveal", test_reveal);
    g_test_add_func("/tree_nav/view", test_view);
    return g_test_run();
}
