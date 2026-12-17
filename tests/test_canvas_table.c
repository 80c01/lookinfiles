/* Unit tests of canvas_table (rust/lookin/src/canvas/canvas_table.rs): the
 * grid of entries over the cells (header row, sizes, texts), typing in a
 * cell changing the block and calling back, can / apply at the current
 * cell (the last one before any is focused), a cell being typed in keeping
 * the focus on its new place, no change leaving no row or column. Needs a
 * display: skipped without one. */
#include "canvas/canvas_table.h"
#include "display_test.h"

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

static gint changes;

static void on_change(CanvasBlock* b, gpointer data) {
    (void)b;
    (void)data;
    changes++;
}

static GtkWidget* grid_of(GtkWidget* table) {
    return gtk_widget_get_last_child(table);
}

static GtkWidget* cell(GtkWidget* table, gint row, gint col) {
    return gtk_grid_get_child_at(GTK_GRID(grid_of(table)), col, row);
}

static CanvasBlock* new_table(CanvasDoc* doc, gint rows, gint cols) {
    CanvasBlock* b = canvas_doc_add_table(doc, 0, 0, rows, cols);
    for (gint r = 0; r < rows; r++) {
        for (gint c = 0; c < cols; c++) {
            gchar* t = g_strdup_printf("%d.%d", r, c);
            canvas_table_set_cell(b, r, c, t);
            g_free(t);
        }
    }
    canvas_table_set_col_width(b, 0, 150);
    canvas_table_set_col_width(b, 1, 45); /* under the entries' minimum */
    return b;
}

static void test_build(void) {
    if (no_display()) return;
    CanvasDoc* doc = canvas_doc_new();
    CanvasBlock* b = new_table(doc, 2, 3);
    GtkWidget* t = g_object_ref_sink(canvas_table_widget_new(b, on_change, NULL));
    g_assert_true(gtk_widget_has_css_class(t, "canvas-table-box"));
    GtkWidget* grid = grid_of(t);
    g_assert_true(GTK_IS_GRID(grid));
    g_assert_true(gtk_widget_has_css_class(grid, "canvas-table-grid"));
    for (gint r = 0; r < 2; r++) {
        for (gint c = 0; c < 3; c++) {
            GtkWidget* e = cell(t, r, c);
            g_assert_true(GTK_IS_ENTRY(e));
            gchar* want = g_strdup_printf("%d.%d", r, c);
            g_assert_cmpstr(gtk_editable_get_text(GTK_EDITABLE(e)), ==, want);
            g_free(want);
            g_assert_true(gtk_widget_has_css_class(e, "canvas-table-cell"));
            g_assert_cmpint(gtk_widget_has_css_class(e, "canvas-table-header"), ==, r == 0);
            gint w, h;
            gtk_widget_get_size_request(e, &w, &h);
            g_assert_cmpint(w, ==, MAX(canvas_table_get_col_width(b, c), 60));
            g_assert_cmpint(h, ==, 28);
            g_assert_true(gtk_widget_get_hexpand(e));
        }
    }
    /* Typed in: the block changes, the callback runs (on the delete and on
     * the insert) */
    changes = 0;
    gtk_editable_set_text(GTK_EDITABLE(cell(t, 1, 2)), "new");
    g_assert_cmpstr(canvas_table_get_cell(b, 1, 2), ==, "new");
    g_assert_cmpint(changes, >=, 1);
    g_object_unref(t);
    canvas_doc_free(doc);
}

static void test_actions(void) {
    if (no_display()) return;
    CanvasDoc* doc = canvas_doc_new();
    CanvasBlock* b = new_table(doc, 2, 2);
    GtkWidget* t = canvas_table_widget_new(b, on_change, NULL);
    g_assert_true(canvas_table_widget_can(t, CANVAS_TABLE_ROW_DELETE));
    g_assert_true(canvas_table_widget_can(t, CANVAS_TABLE_COL_DELETE));
    g_assert_true(canvas_table_widget_can(t, CANVAS_TABLE_ROW_ABOVE));
    g_assert_false(canvas_table_widget_can(gtk_label_new("x"), CANVAS_TABLE_ROW_ABOVE));
    changes = 0;
    /* No cell yet (no window, nothing focused): the last row and column */
    canvas_table_widget_apply(t, CANVAS_TABLE_ROW_BELOW);
    g_assert_cmpint(b->table_rows, ==, 3);
    g_assert_cmpstr(canvas_table_get_cell(b, 2, 0), ==, "");
    g_assert_cmpint(changes, ==, 1);
    g_assert_nonnull(cell(t, 2, 1));
    GtkWidget* win = display_test_window(t);
    /* Typing in cell (0, 0): a column left of it, the focus kept on it */
    gtk_widget_grab_focus(cell(t, 0, 0));
    spin(50);
    canvas_table_widget_apply(t, CANVAS_TABLE_COL_LEFT);
    spin(50);
    g_assert_cmpint(b->table_cols, ==, 3);
    g_assert_cmpstr(canvas_table_get_cell(b, 0, 1), ==, "0.0");
    GtkWidget* focus = gtk_root_get_focus(GTK_ROOT(win));
    g_assert_true(focus == cell(t, 0, 0) || gtk_widget_is_ancestor(focus, cell(t, 0, 0)));
    /* Typing in cell (1, 1): a column right of it, the focus on the new one */
    gtk_widget_grab_focus(cell(t, 1, 1));
    spin(50);
    canvas_table_widget_apply(t, CANVAS_TABLE_COL_RIGHT);
    spin(50);
    g_assert_cmpint(b->table_cols, ==, 4);
    focus = gtk_root_get_focus(GTK_ROOT(win));
    g_assert_nonnull(focus);
    g_assert_true(focus == cell(t, 1, 2) || gtk_widget_is_ancestor(focus, cell(t, 1, 2)));
    canvas_table_widget_apply(t, CANVAS_TABLE_ROW_DELETE);
    canvas_table_widget_apply(t, CANVAS_TABLE_ROW_DELETE);
    g_assert_cmpint(b->table_rows, ==, 1);
    g_assert_false(canvas_table_widget_can(t, CANVAS_TABLE_ROW_DELETE));
    gint before = changes;
    canvas_table_widget_apply(t, CANVAS_TABLE_ROW_DELETE);
    g_assert_cmpint(b->table_rows, ==, 1);
    g_assert_cmpint(changes, ==, before);
    for (gint i = 0; i < 3; i++) canvas_table_widget_apply(t, CANVAS_TABLE_COL_DELETE);
    g_assert_cmpint(b->table_cols, ==, 1);
    g_assert_false(canvas_table_widget_can(t, CANVAS_TABLE_COL_DELETE));
    canvas_table_widget_apply(t, CANVAS_TABLE_COL_RIGHT);
    canvas_table_widget_apply(t, CANVAS_TABLE_ROW_ABOVE);
    g_assert_cmpint(b->table_cols, ==, 2);
    g_assert_cmpint(b->table_rows, ==, 2);
    gtk_window_destroy(GTK_WINDOW(win));
    spin(30);
    canvas_doc_free(doc);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/canvas_table/build", test_build);
    g_test_add_func("/canvas_table/actions", test_actions);
    return g_test_run();
}
