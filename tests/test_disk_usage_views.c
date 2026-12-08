/* Unit tests of disk_usage_views (rust/lookin/src/diskuse/disk_usage_views.rs):
 * the three linked buttons (labels, tooltips) over the stack, the treemap
 * first; a button showing its view, v (next) going round; the folder shown
 * in every view (the treemap's and the wheel's clicks, the histograms'
 * search, the hole of the wheel going up) and the entry selected; calls
 * on NULL and on another widget. Needs a display: skipped without one. */
#include "diskuse/disk_usage_views.h"
#include "display_test.h"

static GString* calls;

static void on_selected(gpointer data, const gchar* name) {
    g_string_append_printf(calls, "[%s selected %s]", (const gchar*)data, name);
}

static void on_open(gpointer data, DiskNode* folder) {
    g_string_append_printf(calls, "[%s open %s]", (const gchar*)data, folder->name);
}

static void on_reveal(gpointer data, const gchar* path) {
    g_string_append_printf(calls, "[%s reveal %s]", (const gchar*)data, path);
}

static void on_up(gpointer data) {
    g_string_append_printf(calls, "[%s up]", (const gchar*)data);
}

static void on_search(gpointer data, DeepSearchRequest* r) {
    g_string_append_printf(calls, "[%s search %s]", (const gchar*)data, r->folder);
}

static GtkEventController* controller(GtkWidget* w, GType type) {
    GListModel* list = gtk_widget_observe_controllers(w);
    GtkEventController* found = NULL;
    for (guint i = 0; i < g_list_model_get_n_items(list); i++) {
        GtkEventController* c = g_list_model_get_item(list, i);
        if (G_TYPE_CHECK_INSTANCE_TYPE(c, type)) found = c;
        g_object_unref(c);
    }
    g_object_unref(list);
    return found;
}

/* The first GtkDrawingArea under w (of the histograms: the sizes) */
static GtkWidget* first_area(GtkWidget* w) {
    if (GTK_IS_DRAWING_AREA(w)) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* found = first_area(c);
        if (found != NULL) return found;
    }
    return NULL;
}

static GtkWidget* button(GtkWidget* views, gint k) {
    GtkWidget* b = gtk_widget_get_first_child(gtk_widget_get_first_child(views));
    while (k-- > 0) b = gtk_widget_get_next_sibling(b);
    return b;
}

static GtkStack* stack_of(GtkWidget* views) {
    return GTK_STACK(gtk_widget_get_last_child(views));
}

static const gchar* shown(GtkWidget* views) {
    return gtk_stack_get_visible_child_name(stack_of(views));
}

static gint active(GtkWidget* views) {
    gint n = 0;
    for (gint k = 0; k < 3; k++) n = n * 10 + gtk_toggle_button_get_active(GTK_TOGGLE_BUTTON(button(views, k)));
    return n;
}

static DiskNode* tree_new(void) {
    DiskNode* root = g_new0(DiskNode, 1);
    root->name = g_strdup("/r");
    DiskNode* a = g_new0(DiskNode, 1);
    a->name = g_strdup("a");
    a->parent = root;
    a->files = g_array_new(FALSE, TRUE, sizeof(DiskFile));
    DiskFile f = {g_strdup("f.c"), 1000, 1000, 1700000000};
    g_array_append_val(a->files, f);
    a->files_count = 1;
    a->files_size = 1000;
    a->size = 1000;
    a->n_files = 1;
    a->sizes[4] = (DiskTally){1000, 1};
    return a;
}

static void test_switch(void) {
    if (no_display()) return;
    GtkWidget* views = disk_usage_views_new(NULL);
    GtkWidget* win = display_test_window(views);
    g_assert_true(gtk_widget_has_css_class(views, "du-views"));
    GtkWidget* switcher = gtk_widget_get_first_child(views);
    g_assert_true(gtk_widget_has_css_class(switcher, "linked"));
    g_assert_true(gtk_widget_has_css_class(switcher, "du-switcher"));
    g_assert_cmpstr(gtk_button_get_label(GTK_BUTTON(button(views, 0))), ==, "Treemap");
    g_assert_cmpstr(gtk_button_get_label(GTK_BUTTON(button(views, 1))), ==, "Wheel");
    g_assert_cmpstr(gtk_button_get_label(GTK_BUTTON(button(views, 2))), ==, "Histograms");
    g_assert_cmpstr(gtk_widget_get_tooltip_text(button(views, 0)), ==, "Nested Rectangles (v: Next View)");
    g_assert_cmpstr(gtk_widget_get_tooltip_text(button(views, 1)), ==, "Rings Around the Folder (v: Next View)");
    g_assert_cmpstr(gtk_widget_get_tooltip_text(button(views, 2)), ==, "Files by Size and by Age (v: Next View)");
    g_assert_false(gtk_widget_get_focus_on_click(button(views, 1)));
    g_assert_cmpstr(shown(views), ==, "map");
    g_assert_cmpint(active(views), ==, 100);
    disk_usage_views_next(views);
    g_assert_cmpstr(shown(views), ==, "wheel");
    g_assert_cmpint(active(views), ==, 10);
    disk_usage_views_next(views);
    g_assert_cmpstr(shown(views), ==, "charts");
    g_assert_cmpint(active(views), ==, 1);
    disk_usage_views_next(views);
    g_assert_cmpstr(shown(views), ==, "map");
    gtk_toggle_button_set_active(GTK_TOGGLE_BUTTON(button(views, 2)), TRUE);
    g_assert_cmpstr(shown(views), ==, "charts");
    g_assert_cmpint(active(views), ==, 1);
    gtk_toggle_button_set_active(GTK_TOGGLE_BUTTON(button(views, 1)), TRUE);
    g_assert_cmpstr(shown(views), ==, "wheel");
    /* Calls on NULL and on another widget */
    disk_usage_views_next(NULL);
    disk_usage_views_show(NULL, NULL, TRUE);
    disk_usage_views_select(NULL, "x");
    GtkWidget* label = g_object_ref_sink(gtk_label_new("x"));
    disk_usage_views_next(label);
    disk_usage_views_show(label, NULL, TRUE);
    disk_usage_views_select(label, "x");
    g_object_unref(label);
    gtk_window_destroy(GTK_WINDOW(win));
}

static void test_handlers(void) {
    if (no_display()) return;
    calls = g_string_new(NULL);
    DiskUsageViewsHandlers h = {on_selected, on_open, on_reveal, on_up, on_search, "v"};
    GtkWidget* views = disk_usage_views_new(&h);
    gtk_widget_set_size_request(views, 400, 440);
    GtkWidget* win = display_test_window(views);
    DiskNode* a = tree_new();
    disk_usage_views_show(views, a, TRUE);
    disk_usage_views_select(views, "f.c");
    /* The treemap: the file takes it all */
    GtkWidget* map = gtk_stack_get_child_by_name(stack_of(views), "map");
    cairo_surface_destroy(display_test_render(map));
    GtkEventController* click = controller(map, GTK_TYPE_GESTURE_CLICK);
    g_signal_emit_by_name(click, "pressed", 1, 20.0, 20.0);
    g_signal_emit_by_name(click, "pressed", 2, 20.0, 20.0);
    g_assert_cmpstr(calls->str, ==, "[v selected f.c][v reveal /r/a/f.c]");
    g_string_truncate(calls, 0);
    /* The wheel: its hole goes up */
    disk_usage_views_next(views);
    GtkWidget* wheel = gtk_stack_get_child_by_name(stack_of(views), "wheel");
    cairo_surface_destroy(display_test_render(wheel));
    click = controller(wheel, GTK_TYPE_GESTURE_CLICK);
    gdouble cx = gtk_widget_get_width(wheel) / 2.0, cy = gtk_widget_get_height(wheel) / 2.0;
    g_signal_emit_by_name(click, "pressed", 1, cx, cy);
    g_assert_cmpstr(calls->str, ==, "[v up]");
    g_string_truncate(calls, 0);
    /* The histograms: Enter on the group of the file */
    disk_usage_views_next(views);
    GtkWidget* charts = gtk_stack_get_child_by_name(stack_of(views), "charts");
    GtkWidget* sizes = first_area(charts);
    g_assert_nonnull(sizes);
    GtkEventController* keys = controller(sizes, GTK_TYPE_EVENT_CONTROLLER_KEY);
    gboolean handled = FALSE;
    g_signal_emit_by_name(keys, "key-pressed", GDK_KEY_Home, 0, 0, &handled);
    for (gint i = 0; i < 4; i++) g_signal_emit_by_name(keys, "key-pressed", GDK_KEY_Right, 0, 0, &handled);
    g_signal_emit_by_name(keys, "key-pressed", GDK_KEY_Return, 0, 0, &handled);
    g_assert_cmpstr(calls->str, ==, "[v search /r/a]");
    g_string_truncate(calls, 0);
    /* Not searchable */
    disk_usage_views_show(views, a, FALSE);
    g_signal_emit_by_name(keys, "key-pressed", GDK_KEY_Return, 0, 0, &handled);
    g_assert_cmpstr(calls->str, ==, "");
    /* Nothing shown: the treemap does nothing */
    disk_usage_views_show(views, NULL, TRUE);
    cairo_surface_destroy(display_test_render(map));
    g_signal_emit_by_name(controller(map, GTK_TYPE_GESTURE_CLICK), "pressed", 1, 20.0, 20.0);
    g_assert_cmpstr(calls->str, ==, "");
    gtk_window_destroy(GTK_WINDOW(win));
    g_string_free(calls, TRUE);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/disk_usage_views/switch", test_switch);
    g_test_add_func("/disk_usage_views/handlers", test_handlers);
    return g_test_run();
}
