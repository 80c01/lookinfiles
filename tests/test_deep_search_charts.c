/* Unit tests of deep_search_charts (rust/lookin/src/search/deep_search_charts.rs):
 * the charts built (hint, Show All hidden, two charts); a bar of the sizes
 * chosen with the keyboard gives its bounds to the changed handler, the
 * same bar again none; a bar of the dates its days (days, months, years;
 * the oldest years merged in the first bar, which has no bottom); both
 * together; Show All; a reset (the handler not called); folders not
 * counted. Needs a display: skipped without one. */
#include "search/deep_search_charts.h"
#include "display_test.h"

#include <string.h>

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

typedef struct {
    gint calls;
    gboolean none;
    DeepSearchRange range;
} Seen;

static void on_changed(gpointer data, const DeepSearchRange* range) {
    Seen* s = data;
    s->calls++;
    s->none = range == NULL;
    if (range != NULL) s->range = *range;
}

static void collect(GtkWidget* w, GType type, GPtrArray* out) {
    if (G_TYPE_CHECK_INSTANCE_TYPE(w, type)) g_ptr_array_add(out, w);
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        collect(c, type, out);
    }
}

static gboolean key(GtkWidget* chart, guint keyval) {
    GListModel* list = gtk_widget_observe_controllers(chart);
    gboolean handled = FALSE;
    for (guint i = 0; i < g_list_model_get_n_items(list); i++) {
        GtkEventController* c = g_list_model_get_item(list, i);
        if (GTK_IS_EVENT_CONTROLLER_KEY(c)) g_signal_emit_by_name(c, "key-pressed", keyval, 0, 0, &handled);
        g_object_unref(c);
    }
    g_object_unref(list);
    return handled;
}

/* Bar n of chart activated (Home, Right n times, Enter); FALSE when the chart has no bar */
static gboolean activate(GtkWidget* chart, gint n) {
    if (!key(chart, GDK_KEY_Home)) return FALSE;
    for (gint i = 0; i < n; i++) key(chart, GDK_KEY_Right);
    return key(chart, GDK_KEY_Return);
}

static DeepHit* hit(guint64 size, gint64 mtime, gboolean dir) {
    DeepHit* h = g_new0(DeepHit, 1);
    h->path = g_strdup("/x");
    h->size = size;
    h->mtime = mtime;
    h->is_dir = dir;
    return h;
}

typedef struct {
    GtkWidget* win;
    GtkWidget* charts;
    GtkWidget* sizes;
    GtkWidget* dates;
    GtkWidget* show_all;
    Seen seen;
} World;

static void world_init(World* w) {
    memset(&w->seen, 0, sizeof w->seen);
    w->charts = deep_search_charts_new(on_changed, &w->seen);
    w->win = display_test_window(w->charts);
    gtk_window_set_default_size(GTK_WINDOW(w->win), 900, 400);
    GPtrArray* areas = g_ptr_array_new();
    collect(w->charts, GTK_TYPE_DRAWING_AREA, areas);
    g_assert_cmpuint(areas->len, ==, 2);
    w->sizes = areas->pdata[0];
    w->dates = areas->pdata[1];
    g_ptr_array_free(areas, TRUE);
    GPtrArray* buttons = g_ptr_array_new();
    collect(w->charts, GTK_TYPE_BUTTON, buttons);
    g_assert_cmpuint(buttons->len, ==, 1);
    w->show_all = buttons->pdata[0];
    g_ptr_array_free(buttons, TRUE);
}

static void world_free(World* w) {
    gtk_window_destroy(GTK_WINDOW(w->win));
    spin(20);
}

static void add(World* w, GPtrArray* hits) {
    deep_search_charts_add(w->charts, hits);
    g_ptr_array_unref(hits);
    deep_search_charts_refresh(w->charts);
}

static gint64 local_time(gint y, gint m, gint d) {
    GDateTime* t = g_date_time_new_local(y, m, d, 12, 0, 0);
    gint64 u = g_date_time_to_unix(t);
    g_date_time_unref(t);
    return u;
}

static void test_sizes(void) {
    if (no_display()) return;
    World w;
    world_init(&w);
    g_assert_false(gtk_widget_get_visible(w.show_all));
    g_assert_false(activate(w.sizes, 0)); /* nothing counted: no bar */
    GPtrArray* hits = g_ptr_array_new_with_free_func(deep_hit_free);
    g_ptr_array_add(hits, hit(0, local_time(2024, 3, 1), FALSE));
    g_ptr_array_add(hits, hit(500, local_time(2024, 3, 2), FALSE));
    g_ptr_array_add(hits, hit(5000, local_time(2024, 3, 3), FALSE));
    add(&w, hits);
    /* Bar 2: 1k to under 10k */
    g_assert_true(activate(w.sizes, 2));
    g_assert_cmpint(w.seen.calls, ==, 1);
    g_assert_false(w.seen.none);
    g_assert_cmpint(w.seen.range.min_size, ==, 1024);
    g_assert_cmpint(w.seen.range.max_size, ==, 10 * 1024 - 1);
    g_assert_cmpint(w.seen.range.first_day, ==, 0);
    g_assert_cmpint(w.seen.range.last_day, ==, 0);
    g_assert_true(gtk_widget_get_visible(w.show_all));
    /* The same bar again: none */
    g_assert_true(activate(w.sizes, 2));
    g_assert_cmpint(w.seen.calls, ==, 2);
    g_assert_true(w.seen.none);
    g_assert_false(gtk_widget_get_visible(w.show_all));
    /* Bar 0 (empty files), then Show All */
    g_assert_true(activate(w.sizes, 0));
    g_assert_cmpint(w.seen.range.min_size, ==, 0);
    g_assert_cmpint(w.seen.range.max_size, ==, 0);
    g_signal_emit_by_name(w.show_all, "clicked");
    g_assert_true(w.seen.none);
    g_assert_false(gtk_widget_get_visible(w.show_all));
    /* A reset: the handler not called */
    g_assert_true(activate(w.sizes, 1));
    gint calls = w.seen.calls;
    deep_search_charts_reset(w.charts);
    g_assert_cmpint(w.seen.calls, ==, calls);
    g_assert_false(gtk_widget_get_visible(w.show_all));
    g_assert_false(activate(w.sizes, 0));
    /* Counted again: the bar chosen before the reset is not chosen */
    hits = g_ptr_array_new_with_free_func(deep_hit_free);
    g_ptr_array_add(hits, hit(500, local_time(2024, 3, 2), FALSE));
    add(&w, hits);
    g_assert_true(activate(w.sizes, 1));
    g_assert_false(w.seen.none);
    g_assert_cmpint(w.seen.range.min_size, ==, 1);
    world_free(&w);
}

static void test_dates(void) {
    if (no_display()) return;
    World w;
    world_init(&w);
    /* Days of one month: a bar a day, from the first to the last */
    GPtrArray* hits = g_ptr_array_new_with_free_func(deep_hit_free);
    g_ptr_array_add(hits, hit(10, local_time(2024, 3, 1), FALSE));
    g_ptr_array_add(hits, hit(10, local_time(2024, 3, 5), FALSE));
    g_ptr_array_add(hits, hit(10, local_time(2020, 1, 1), TRUE)); /* a folder: not counted */
    add(&w, hits);
    g_assert_true(activate(w.dates, 4));
    g_assert_cmpint(w.seen.range.first_day, ==, 20240305);
    g_assert_cmpint(w.seen.range.last_day, ==, 20240305);
    g_assert_cmpint(w.seen.range.min_size, ==, -1);
    g_assert_cmpint(w.seen.range.max_size, ==, -1);
    /* A size chosen too: both */
    g_assert_true(activate(w.sizes, 1));
    g_assert_cmpint(w.seen.range.first_day, ==, 20240305);
    g_assert_cmpint(w.seen.range.min_size, ==, 1);
    /* More days: months; the day chosen goes (another unit) */
    hits = g_ptr_array_new_with_free_func(deep_hit_free);
    g_ptr_array_add(hits, hit(10, local_time(2024, 11, 20), FALSE));
    gint calls = w.seen.calls;
    add(&w, hits);
    g_assert_cmpint(w.seen.calls, ==, calls + 1);
    g_assert_cmpint(w.seen.range.first_day, ==, 0);
    g_assert_cmpint(w.seen.range.min_size, ==, 1);
    g_assert_true(activate(w.dates, 0));
    g_assert_cmpint(w.seen.range.first_day, ==, 20240301);
    g_assert_cmpint(w.seen.range.last_day, ==, 20240331);
    /* Only a month chosen, then years: nothing chosen any more */
    g_signal_emit_by_name(w.show_all, "clicked");
    g_assert_true(activate(w.dates, 0));
    g_assert_false(w.seen.none);
    hits = g_ptr_array_new_with_free_func(deep_hit_free);
    g_ptr_array_add(hits, hit(10, local_time(1990, 5, 5), FALSE));
    add(&w, hits);
    g_assert_true(w.seen.none);
    g_assert_false(gtk_widget_get_visible(w.show_all));
    world_free(&w);
}

static void test_merged_years(void) {
    if (no_display()) return;
    World w;
    world_init(&w);
    GPtrArray* hits = g_ptr_array_new_with_free_func(deep_hit_free);
    g_ptr_array_add(hits, hit(10, local_time(1980, 6, 1), FALSE));
    g_ptr_array_add(hits, hit(10, local_time(2024, 6, 1), FALSE));
    add(&w, hits);
    /* 45 years: 24 bars, the first with the years before it */
    g_assert_true(activate(w.dates, 0));
    g_assert_cmpint(w.seen.range.first_day, ==, 0);
    g_assert_cmpint(w.seen.range.last_day, ==, 20011231);
    g_assert_true(activate(w.dates, 30)); /* past the end: the last bar */
    g_assert_cmpint(w.seen.range.first_day, ==, 20240101);
    g_assert_cmpint(w.seen.range.last_day, ==, 20241231);
    world_free(&w);
}

static void test_null(void) {
    if (no_display()) return;
    deep_search_charts_reset(NULL);
    deep_search_charts_add(NULL, NULL);
    deep_search_charts_refresh(NULL);
    deep_search_charts_on_layout(NULL, NULL, NULL);
    GtkWidget* charts = g_object_ref_sink(deep_search_charts_new(NULL, NULL));
    deep_search_charts_add(charts, NULL);
    deep_search_charts_refresh(charts);
    g_object_unref(charts);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/deep_search_charts/sizes", test_sizes);
    g_test_add_func("/deep_search_charts/dates", test_dates);
    g_test_add_func("/deep_search_charts/merged_years", test_merged_years);
    g_test_add_func("/deep_search_charts/null", test_null);
    return g_test_run();
}
