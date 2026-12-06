/* Unit tests of the icon picker (icon_picker, rust/lookin/src/widgets/
 * icon_picker.rs): the grid of toggle buttons, the selected icon, the
 * callback on a change, the reference handed over. Needs a display: skipped
 * without one (run it under xvfb-run). */
#include "widgets/icon_picker.h"

static const gchar* const ICONS[] = {"folder", "notebook", "trash", "home", "root", "canvas",
                                     "image",  "note",     "tip",   "author", "link", "remote", "missing", NULL};

static GString* calls;

static void on_changed(const gchar* icon, gpointer data) {
    g_string_append_printf(calls, "%s:%s ", icon, (const gchar*)data);
}

static GtkWidget* nth_button(GtkWidget* grid, gint n) {
    GtkWidget* c = gtk_widget_get_first_child(grid);
    for (; c != NULL && n > 0; n--) c = gtk_widget_get_next_sibling(c);
    return c;
}

/* GTK started once (no accessibility bus: its warning would be fatal) */
static gboolean no_display(void) {
    static gint state = -1;
    if (state < 0) {
        g_setenv("GTK_A11Y", "none", TRUE);
        state = gtk_init_check();
    }
    if (state) return FALSE;
    g_test_skip("no display (run under xvfb-run)");
    return TRUE;
}

static void test_layout(void) {
    if (no_display()) return;
    GtkWidget* grid = icon_picker_new(ICONS, "trash", NULL, NULL);
    g_assert_true(g_object_is_floating(grid));
    g_object_ref_sink(grid);
    g_assert_true(GTK_IS_GRID(grid));
    g_assert_cmpint(gtk_grid_get_row_spacing(GTK_GRID(grid)), ==, 4);
    g_assert_cmpint(gtk_grid_get_column_spacing(GTK_GRID(grid)), ==, 4);
    /* Eleven a row: the 12th icon starts the second row */
    gint col, row;
    gtk_grid_query_child(GTK_GRID(grid), nth_button(grid, 11), &col, &row, NULL, NULL);
    g_assert_cmpint(col, ==, 0);
    g_assert_cmpint(row, ==, 1);
    gtk_grid_query_child(GTK_GRID(grid), nth_button(grid, 10), &col, &row, NULL, NULL);
    g_assert_cmpint(col, ==, 10);
    g_assert_cmpint(row, ==, 0);
    g_assert_null(gtk_widget_get_next_sibling(nth_button(grid, 12)));
    g_assert_true(GTK_IS_IMAGE(gtk_button_get_child(GTK_BUTTON(nth_button(grid, 0)))));
    /* The very string of the array */
    g_assert_true(icon_picker_get_icon(grid) == ICONS[2]);
    g_assert_true(gtk_toggle_button_get_active(GTK_TOGGLE_BUTTON(nth_button(grid, 2))));
    g_assert_false(gtk_toggle_button_get_active(GTK_TOGGLE_BUTTON(nth_button(grid, 0))));
    g_object_unref(grid);
}

static void test_none_selected(void) {
    if (no_display()) return;
    GtkWidget* grid = g_object_ref_sink(icon_picker_new(ICONS, "no-such-icon", NULL, NULL));
    g_assert_null(icon_picker_get_icon(grid));
    g_object_unref(grid);
    grid = g_object_ref_sink(icon_picker_new(ICONS, NULL, NULL, NULL));
    g_assert_null(icon_picker_get_icon(grid));
    g_object_unref(grid);
    static const gchar* const NONE[] = {NULL};
    grid = g_object_ref_sink(icon_picker_new(NONE, "folder", NULL, NULL));
    g_assert_null(gtk_widget_get_first_child(grid));
    g_assert_null(icon_picker_get_icon(grid));
    g_object_unref(grid);
}

static void test_choose(void) {
    if (no_display()) return;
    calls = g_string_new(NULL);
    GtkWidget* grid = g_object_ref_sink(icon_picker_new(ICONS, "folder", on_changed, "d"));
    gtk_toggle_button_set_active(GTK_TOGGLE_BUTTON(nth_button(grid, 7)), TRUE);
    g_assert_true(icon_picker_get_icon(grid) == ICONS[7]);
    /* One group: the previous one goes off */
    g_assert_false(gtk_toggle_button_get_active(GTK_TOGGLE_BUTTON(nth_button(grid, 0))));
    /* Turning the active one off chooses nothing, keeps the icon */
    gtk_toggle_button_set_active(GTK_TOGGLE_BUTTON(nth_button(grid, 7)), FALSE);
    g_assert_true(icon_picker_get_icon(grid) == ICONS[7]);
    gtk_toggle_button_set_active(GTK_TOGGLE_BUTTON(nth_button(grid, 12)), TRUE);
    g_assert_cmpstr(calls->str, ==, "note:d missing:d ");
    g_object_unref(grid);
    /* Without a callback */
    grid = g_object_ref_sink(icon_picker_new(ICONS, NULL, NULL, NULL));
    gtk_toggle_button_set_active(GTK_TOGGLE_BUTTON(nth_button(grid, 1)), TRUE);
    g_assert_true(icon_picker_get_icon(grid) == ICONS[1]);
    g_object_unref(grid);
    g_assert_cmpstr(calls->str, ==, "note:d missing:d ");
    g_string_free(calls, TRUE);
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/icon_picker/layout", test_layout);
    g_test_add_func("/icon_picker/none_selected", test_none_selected);
    g_test_add_func("/icon_picker/choose", test_choose);
    return g_test_run();
}
