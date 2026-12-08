/* Unit tests of disk_usage_map (rust/lookin/src/diskuse/disk_usage_map.rs):
 * the area built; the rectangles of a folder laid out by size (a folder
 * and a file side by side, the folder's own file nested in it); a click
 * selecting the entry of the folder shown that holds the point (the
 * folder for a point in its nested file), a double click opening a folder
 * or revealing a file by its full path; the tooltip over a rectangle only;
 * nothing before a folder, nor for an empty one; calls on NULL and on
 * another widget. Needs a display: skipped without one. */
#include "diskuse/disk_usage_map.h"
#include "display_test.h"

static GString* calls;

static void on_selected(gpointer data, const gchar* name) {
    (void)data;
    g_string_append_printf(calls, "[selected %s]", name);
}

static void on_open(gpointer data, DiskNode* folder) {
    (void)data;
    g_string_append_printf(calls, "[open %s]", folder->name);
}

static void on_reveal(gpointer data, const gchar* path) {
    (void)data;
    g_string_append_printf(calls, "[reveal %s]", path);
}

static GtkEventController* click_of(GtkWidget* w) {
    GListModel* list = gtk_widget_observe_controllers(w);
    GtkEventController* found = NULL;
    for (guint i = 0; i < g_list_model_get_n_items(list); i++) {
        GtkEventController* c = g_list_model_get_item(list, i);
        if (GTK_IS_GESTURE_CLICK(c)) found = c;
        g_object_unref(c);
    }
    g_object_unref(list);
    return found;
}

static void press(GtkWidget* map, gint n, gdouble x, gdouble y) {
    g_signal_emit_by_name(click_of(map), "pressed", n, x, y);
}

static gboolean tooltip_at(GtkWidget* map, gint x, gint y) {
    GtkTooltip* tooltip = g_object_new(GTK_TYPE_TOOLTIP, NULL);
    gboolean shown = FALSE;
    g_signal_emit_by_name(map, "query-tooltip", x, y, FALSE, tooltip, &shown);
    g_object_unref(tooltip);
    return shown;
}

static void file_add(DiskNode* n, const gchar* name, guint64 size) {
    if (n->files == NULL) n->files = g_array_new(FALSE, TRUE, sizeof(DiskFile));
    DiskFile f = {g_strdup(name), size, size, 1700000000};
    g_array_append_val(n->files, f);
    n->files_count++;
    n->files_size += size;
    n->n_files++;
}

/* /r: big (600 bytes: in.txt) and f.c (400 bytes) */
static DiskNode* tree_new(void) {
    DiskNode* root = g_new0(DiskNode, 1);
    root->name = g_strdup("/r");
    DiskNode* big = g_new0(DiskNode, 1);
    big->name = g_strdup("big");
    big->parent = root;
    file_add(big, "in.txt", 600);
    big->size = 600;
    root->children = g_ptr_array_new();
    g_ptr_array_add(root->children, big);
    file_add(root, "f.c", 400);
    root->size = 1000;
    root->n_files = 2;
    return root;
}

/* 400 x 200: big takes x < 240 (its file nested below its 16 px header),
 * f.c the rest */
static void test_map(void) {
    if (no_display()) return;
    calls = g_string_new(NULL);
    DiskUsageMapHandlers h = {on_selected, on_open, on_reveal, NULL};
    GtkWidget* map = disk_usage_map_new(&h);
    g_assert_true(GTK_IS_DRAWING_AREA(map));
    g_assert_true(gtk_widget_has_css_class(map, "du-map"));
    g_assert_true(gtk_widget_get_has_tooltip(map));
    gtk_widget_set_size_request(map, 400, 200);
    GtkWidget* win = display_test_window(map);
    cairo_surface_destroy(display_test_render(map));
    /* Nothing shown: no rectangle */
    press(map, 1, 100, 100);
    g_assert_false(tooltip_at(map, 100, 100));
    g_assert_cmpstr(calls->str, ==, "");

    DiskNode* root = tree_new();
    disk_usage_map_show(map, root);
    disk_usage_map_select(map, "f.c");
    cairo_surface_destroy(display_test_render(map));
    g_assert_cmpint(gtk_widget_get_width(map), ==, 400);
    press(map, 1, 300, 100);
    press(map, 1, 100, 5);
    press(map, 1, 100, 100); /* in the nested file: its folder */
    g_assert_cmpstr(calls->str, ==, "[selected f.c][selected big][selected big]");
    g_string_truncate(calls, 0);
    press(map, 2, 300, 100);
    press(map, 2, 100, 5);
    press(map, 2, 100, 100);
    press(map, 3, 100, 100);
    g_assert_cmpstr(calls->str, ==, "[reveal /r/f.c][open big][reveal /r/big/in.txt]");
    g_string_truncate(calls, 0);
    g_assert_true(tooltip_at(map, 300, 100));
    g_assert_true(tooltip_at(map, 100, 100));
    g_assert_false(tooltip_at(map, 500, 100));

    /* An empty folder: no rectangle */
    root->size = 0;
    disk_usage_map_show(map, root);
    cairo_surface_destroy(display_test_render(map));
    press(map, 1, 300, 100);
    g_assert_cmpstr(calls->str, ==, "");
    root->size = 1000;

    /* Back to nothing */
    disk_usage_map_show(map, NULL);
    cairo_surface_destroy(display_test_render(map));
    press(map, 2, 300, 100);
    g_assert_false(tooltip_at(map, 300, 100));
    g_assert_cmpstr(calls->str, ==, "");

    /* Calls on NULL and on another widget */
    disk_usage_map_show(NULL, root);
    disk_usage_map_select(NULL, "x");
    GtkWidget* label = g_object_ref_sink(gtk_label_new("x"));
    disk_usage_map_show(label, root);
    disk_usage_map_select(label, "x");
    g_object_unref(label);
    gtk_window_destroy(GTK_WINDOW(win));
    g_string_free(calls, TRUE);
}

/* No handlers: the clicks do nothing */
static void test_no_handlers(void) {
    if (no_display()) return;
    GtkWidget* map = disk_usage_map_new(NULL);
    gtk_widget_set_size_request(map, 400, 200);
    GtkWidget* win = display_test_window(map);
    DiskNode* root = tree_new();
    disk_usage_map_show(map, root);
    cairo_surface_destroy(display_test_render(map));
    press(map, 1, 300, 100);
    press(map, 2, 300, 100);
    press(map, 2, 100, 5);
    g_assert_true(tooltip_at(map, 300, 100));
    gtk_window_destroy(GTK_WINDOW(win));
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/disk_usage_map/map", test_map);
    g_test_add_func("/disk_usage_map/no_handlers", test_no_handlers);
    return g_test_run();
}
