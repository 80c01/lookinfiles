/* Unit tests of git_graph_cell (rust/lookin/src/git/git_graph_cell.rs): the
 * width of the Graph column (clamped lanes, padding), a cell drawing
 * nothing without a row and something with one, the row copied (freed by
 * the caller at once), NULL clearing it. Needs a display: skipped without
 * one. */
#include "git/git_graph_cell.h"
#include "display_test.h"

static void test_column_width(void) {
    g_assert_cmpint(git_graph_cell_column_width(0), ==, 26);
    g_assert_cmpint(git_graph_cell_column_width(1), ==, 26);
    g_assert_cmpint(git_graph_cell_column_width(2), ==, 40);
    g_assert_cmpint(git_graph_cell_column_width(GIT_GRAPH_CELL_MAX_LANES), ==, 14 * 12 + 12);
    g_assert_cmpint(git_graph_cell_column_width(GIT_GRAPH_CELL_MAX_LANES + 1), ==, 14 * 12 + 12);
    g_assert_cmpint(git_graph_cell_column_width(G_MAXUINT), ==, 14 * 12 + 12);
}

static gint painted(GtkWidget* cell) {
    cairo_surface_t* s = display_test_render(cell);
    gint n = display_test_painted(s);
    cairo_surface_destroy(s);
    return n;
}

static void test_draw(void) {
    if (no_display()) return;
    GtkWidget* cell = git_graph_cell_new();
    gtk_widget_set_size_request(cell, 60, 24);
    g_assert_true(gtk_widget_get_hexpand(cell));
    g_assert_true(gtk_widget_get_vexpand(cell));
    GtkWidget* win = display_test_window(cell);
    g_assert_cmpint(painted(cell), ==, 0);

    /* A merge: two parents, the second opening a lane on the right */
    GitGraph* g = git_graph_new();
    const gchar* parents[] = {"bbbb", "cccc", NULL};
    GitGraphRow* row = git_graph_add(g, "aaaa", parents);
    g_assert_cmpuint(row->n_lines, >, 0);
    git_graph_cell_set_row(cell, row);
    g_free(row); /* copied */
    gint dot_and_lines = painted(cell);
    g_assert_cmpint(dot_and_lines, >, 0);

    /* A dot alone draws less */
    GitGraphRow* dot = g_malloc0(sizeof(GitGraphRow));
    git_graph_cell_set_row(cell, dot);
    g_free(dot);
    gint alone = painted(cell);
    g_assert_cmpint(alone, >, 0);
    g_assert_cmpint(alone, <, dot_and_lines);

    git_graph_cell_set_row(cell, NULL);
    g_assert_cmpint(painted(cell), ==, 0);
    git_graph_free(g);
    gtk_window_destroy(GTK_WINDOW(win));
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/git_graph_cell/column_width", test_column_width);
    g_test_add_func("/git_graph_cell/draw", test_draw);
    return g_test_run();
}
