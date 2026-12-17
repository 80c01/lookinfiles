/* Unit tests of disk_usage_charts (rust/lookin/src/diskuse/disk_usage_charts.rs):
 * the note before a folder and for a folder without files, the two
 * histograms then; a group chosen (Enter on it) asking for the Deep Search
 * of its files below the folder (sizes or dates of the group, nothing for
 * an empty group), nothing when not searchable or without a handler; the
 * search tip; calls on NULL and on another widget. Needs a display:
 * skipped without one. */
#include "diskuse/disk_usage_charts.h"
#include "core/disk_stats.h"
#include "display_test.h"

static GString* calls;

static void on_search(gpointer data, DeepSearchRequest* r) {
    g_string_append_printf(calls, "[%s %s min %s max %s after %s before %s]", (const gchar*)data, r->folder,
                           r->min_size ? r->min_size : "-", r->max_size ? r->max_size : "-",
                           r->after ? r->after : "-", r->before ? r->before : "-");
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

/* The n-th GtkDrawingArea under w (the histograms: sizes, then ages) */
static GtkWidget* area(GtkWidget* w, gint* n) {
    if (GTK_IS_DRAWING_AREA(w) && (*n)-- == 0) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* found = area(c, n);
        if (found != NULL) return found;
    }
    return NULL;
}

static GtkWidget* histogram(GtkWidget* charts, gint k) {
    return area(charts, &k);
}

/* Enter on group bin of a histogram */
static void choose(GtkWidget* chart, guint bin) {
    gboolean handled = FALSE;
    GtkEventController* keys = controller(chart, GTK_TYPE_EVENT_CONTROLLER_KEY);
    g_signal_emit_by_name(keys, "key-pressed", GDK_KEY_Home, 0, 0, &handled);
    for (guint i = 0; i < bin; i++) g_signal_emit_by_name(keys, "key-pressed", GDK_KEY_Right, 0, 0, &handled);
    g_signal_emit_by_name(keys, "key-pressed", GDK_KEY_Return, 0, 0, &handled);
}

static GtkWidget* note_of(GtkWidget* charts) {
    return gtk_widget_get_first_child(charts);
}

static DiskNode* node_new(void) {
    DiskNode* root = g_new0(DiskNode, 1);
    root->name = g_strdup("/data");
    DiskNode* n = g_new0(DiskNode, 1);
    n->name = g_strdup("photos");
    n->parent = root;
    n->n_files = 5;
    n->size = 9000;
    n->sizes[DISK_SIZE_COUNT - 1] = (DiskTally){8000, 2};
    n->sizes[3] = (DiskTally){1000, 3};
    n->ages[1] = (DiskTally){9000, 5};
    return n;
}

static void node_free(DiskNode* n) {
    g_free(n->parent->name);
    g_free(n->parent);
    g_free(n->name);
    g_free(n);
}

static void expect_size(guint group, const gchar* data) {
    gchar *min = NULL, *max = NULL;
    disk_size_criteria(group, &min, &max);
    gchar* want = g_strdup_printf("[%s /data/photos min %s max %s after - before -]", data, min ? min : "-",
                                  max ? max : "-");
    g_assert_cmpstr(calls->str, ==, want);
    g_string_truncate(calls, 0);
    g_free(want);
    g_free(min);
    g_free(max);
}

static void test_notes(void) {
    if (no_display()) return;
    GtkWidget* charts = disk_usage_charts_new(on_search, "a");
    GtkWidget* win = display_test_window(charts);
    GtkWidget* note = note_of(charts);
    g_assert_true(gtk_widget_has_css_class(charts, "du-charts"));
    g_assert_true(gtk_widget_get_visible(note));
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(note)), ==, "The charts come once the folder is read");
    g_assert_false(gtk_widget_get_visible(gtk_widget_get_next_sibling(note)));
    DiskNode* n = node_new();
    n->n_files = 0;
    disk_usage_charts_show(charts, n, TRUE);
    g_assert_true(gtk_widget_get_visible(note));
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(note)), ==, "(no file)");
    n->n_files = 5;
    disk_usage_charts_show(charts, n, TRUE);
    g_assert_false(gtk_widget_get_visible(note));
    g_assert_true(gtk_widget_get_visible(gtk_widget_get_next_sibling(note)));
    GtkWidget* sizes = histogram(charts, 0);
    GtkWidget* ages = histogram(charts, 1);
    g_assert_nonnull(sizes);
    g_assert_nonnull(ages);
    g_assert_true(gtk_widget_has_css_class(sizes, "du-histogram"));
    g_assert_true(gtk_widget_has_css_class(ages, "du-histogram"));
    disk_usage_charts_show(charts, NULL, TRUE);
    g_assert_true(gtk_widget_get_visible(note));
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(note)), ==, "The charts come once the folder is read");
    /* Calls on NULL and on another widget */
    disk_usage_charts_show(NULL, n, TRUE);
    GtkWidget* label = g_object_ref_sink(gtk_label_new("x"));
    disk_usage_charts_show(label, n, TRUE);
    g_object_unref(label);
    gtk_window_destroy(GTK_WINDOW(win));
    node_free(n);
}

static void test_search(void) {
    if (no_display()) return;
    calls = g_string_new(NULL);
    GtkWidget* charts = disk_usage_charts_new(on_search, "a");
    GtkWidget* win = display_test_window(charts);
    DiskNode* n = node_new();
    disk_usage_charts_show(charts, n, TRUE);
    GtkWidget* sizes = histogram(charts, 0);
    GtkWidget* ages = histogram(charts, 1);
    g_assert_true(gtk_widget_get_focusable(sizes));
    choose(sizes, 3);
    expect_size(3, "a");
    choose(sizes, DISK_SIZE_COUNT - 1);
    expect_size(DISK_SIZE_COUNT - 1, "a");
    /* An empty group: nothing */
    choose(sizes, 0);
    choose(ages, 0);
    g_assert_cmpstr(calls->str, ==, "");
    choose(ages, 1);
    gchar *after = NULL, *before = NULL;
    disk_age_criteria(1, &after, &before);
    gchar* want = g_strdup_printf("[a /data/photos min - max - after %s before %s]", after ? after : "-",
                                  before ? before : "-");
    g_assert_cmpstr(calls->str, ==, want);
    g_string_truncate(calls, 0);
    g_free(want);
    g_free(after);
    g_free(before);
    /* Not searchable: the groups cannot be chosen */
    disk_usage_charts_show(charts, n, FALSE);
    g_assert_false(gtk_widget_get_focusable(sizes));
    g_assert_false(gtk_widget_get_focusable(ages));
    choose(sizes, 3);
    g_assert_cmpstr(calls->str, ==, "");
    disk_usage_charts_show(charts, n, TRUE);
    g_assert_true(gtk_widget_get_focusable(ages));
    gtk_window_destroy(GTK_WINDOW(win));

    /* Without a handler */
    charts = disk_usage_charts_new(NULL, NULL);
    win = display_test_window(charts);
    disk_usage_charts_show(charts, n, TRUE);
    g_assert_false(gtk_widget_get_focusable(histogram(charts, 0)));
    gtk_window_destroy(GTK_WINDOW(win));
    node_free(n);
    g_string_free(calls, TRUE);
}

static void test_tip(void) {
    gchar* tip = disk_usage_charts_search_tip("3 files");
    g_assert_cmpstr(tip, ==, "3 files\nList These Files in Deep Search (Click / Enter)");
    g_free(tip);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/disk_usage_charts/notes", test_notes);
    g_test_add_func("/disk_usage_charts/search", test_search);
    g_test_add_func("/disk_usage_charts/tip", test_tip);
    return g_test_run();
}
