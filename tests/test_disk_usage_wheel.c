/* Unit tests of disk_usage_wheel (rust/lookin/src/diskuse/disk_usage_wheel.rs):
 * the area built; the arcs of a folder (a folder and a file in the first
 * ring, the folder's own file in the second); a click selecting the entry
 * of the folder shown that holds the point (the folder for a point in its
 * file), a double click opening a folder or revealing a file by its full
 * path, a click in the hole going up (not from the root, not a double
 * click); the tooltips (the hole's only below the root); nothing before a
 * folder, nor for an empty one; calls on NULL and on another widget.
 * Needs a display: skipped without one. */
#include "diskuse/disk_usage_wheel.h"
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

static void on_up(gpointer data) {
    (void)data;
    g_string_append(calls, "[up]");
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

static void press(GtkWidget* wheel, gint n, gdouble x, gdouble y) {
    g_signal_emit_by_name(click_of(wheel), "pressed", n, x, y);
}

static gboolean tooltip_at(GtkWidget* wheel, gint x, gint y) {
    GtkTooltip* tooltip = g_object_new(GTK_TYPE_TOOLTIP, NULL);
    gboolean shown = FALSE;
    g_signal_emit_by_name(wheel, "query-tooltip", x, y, FALSE, tooltip, &shown);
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

static DiskNode* dir_new(DiskNode* parent, const gchar* name) {
    DiskNode* n = g_new0(DiskNode, 1);
    n->name = g_strdup(name);
    n->parent = parent;
    if (parent != NULL) {
        if (parent->children == NULL) parent->children = g_ptr_array_new();
        g_ptr_array_add(parent->children, n);
    }
    return n;
}

/* /r/a: big (600 bytes: in.txt) and f.c (400 bytes) */
static DiskNode* tree_new(void) {
    DiskNode* root = dir_new(NULL, "/r");
    DiskNode* a = dir_new(root, "a");
    DiskNode* big = dir_new(a, "big");
    file_add(big, "in.txt", 600);
    big->size = 600;
    file_add(a, "f.c", 400);
    a->size = 1000;
    a->n_files = 2;
    root->size = 1000;
    root->n_files = 2;
    return a;
}

/* 400 x 400: the hole within 52 px of the centre, the first ring from 53
 * to 88 px, the second to 123; big from 12 o'clock clockwise over 60 %
 * (3 o'clock in it), f.c the rest (9 o'clock) */
static void test_wheel(void) {
    if (no_display()) return;
    calls = g_string_new(NULL);
    DiskUsageWheelHandlers h = {on_selected, on_open, on_reveal, on_up, NULL};
    GtkWidget* wheel = disk_usage_wheel_new(&h);
    g_assert_true(GTK_IS_DRAWING_AREA(wheel));
    g_assert_true(gtk_widget_get_has_tooltip(wheel));
    gtk_widget_set_size_request(wheel, 400, 400);
    GtkWidget* win = display_test_window(wheel);
    cairo_surface_destroy(display_test_render(wheel));
    /* Nothing shown */
    press(wheel, 1, 200, 200);
    press(wheel, 1, 270, 200);
    g_assert_false(tooltip_at(wheel, 270, 200));
    g_assert_cmpstr(calls->str, ==, "");

    DiskNode* a = tree_new();
    disk_usage_wheel_show(wheel, a);
    disk_usage_wheel_select(wheel, "big");
    cairo_surface_destroy(display_test_render(wheel));
    g_assert_cmpint(gtk_widget_get_width(wheel), ==, 400);
    g_assert_cmpint(gtk_widget_get_height(wheel), ==, 400);
    press(wheel, 1, 270, 200);
    press(wheel, 1, 130, 200);
    press(wheel, 1, 305, 200); /* in big's file: big */
    g_assert_cmpstr(calls->str, ==, "[selected big][selected f.c][selected big]");
    g_string_truncate(calls, 0);
    press(wheel, 2, 130, 200);
    press(wheel, 2, 270, 200);
    press(wheel, 2, 305, 200);
    press(wheel, 3, 305, 200);
    g_assert_cmpstr(calls->str, ==, "[reveal /r/a/f.c][open big][reveal /r/a/big/in.txt]");
    g_string_truncate(calls, 0);
    /* The hole: up on a click, not a double one; off the wheel: nothing */
    press(wheel, 1, 200, 200);
    press(wheel, 2, 200, 200);
    press(wheel, 1, 5, 5);
    g_assert_cmpstr(calls->str, ==, "[up]");
    g_string_truncate(calls, 0);
    g_assert_true(tooltip_at(wheel, 200, 200));
    g_assert_true(tooltip_at(wheel, 270, 200));
    g_assert_true(tooltip_at(wheel, 305, 200));
    g_assert_false(tooltip_at(wheel, 5, 5));
    g_assert_false(tooltip_at(wheel, 200, 70)); /* the third ring: empty */

    /* The root: no parent to go up to */
    disk_usage_wheel_show(wheel, a->parent);
    cairo_surface_destroy(display_test_render(wheel));
    press(wheel, 1, 200, 200);
    g_assert_false(tooltip_at(wheel, 200, 200));
    press(wheel, 1, 270, 200);
    g_assert_cmpstr(calls->str, ==, "[selected a]");
    g_string_truncate(calls, 0);

    /* An empty folder: nothing */
    a->size = 0;
    disk_usage_wheel_show(wheel, a);
    cairo_surface_destroy(display_test_render(wheel));
    press(wheel, 1, 200, 200);
    press(wheel, 1, 270, 200);
    g_assert_false(tooltip_at(wheel, 270, 200));
    g_assert_cmpstr(calls->str, ==, "");
    a->size = 1000;

    disk_usage_wheel_show(wheel, NULL);
    cairo_surface_destroy(display_test_render(wheel));
    press(wheel, 2, 270, 200);
    g_assert_cmpstr(calls->str, ==, "");

    disk_usage_wheel_show(NULL, a);
    disk_usage_wheel_select(NULL, "x");
    GtkWidget* label = g_object_ref_sink(gtk_label_new("x"));
    disk_usage_wheel_show(label, a);
    disk_usage_wheel_select(label, "x");
    g_object_unref(label);
    gtk_window_destroy(GTK_WINDOW(win));
    g_string_free(calls, TRUE);
}

/* No handlers: the clicks do nothing */
static void test_no_handlers(void) {
    if (no_display()) return;
    GtkWidget* wheel = disk_usage_wheel_new(NULL);
    gtk_widget_set_size_request(wheel, 400, 400);
    GtkWidget* win = display_test_window(wheel);
    DiskNode* a = tree_new();
    disk_usage_wheel_show(wheel, a);
    cairo_surface_destroy(display_test_render(wheel));
    press(wheel, 1, 200, 200);
    press(wheel, 1, 270, 200);
    press(wheel, 2, 270, 200);
    press(wheel, 2, 130, 200);
    g_assert_true(tooltip_at(wheel, 270, 200));
    gtk_window_destroy(GTK_WINDOW(win));
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/disk_usage_wheel/wheel", test_wheel);
    g_test_add_func("/disk_usage_wheel/no_handlers", test_no_handlers);
    return g_test_run();
}
