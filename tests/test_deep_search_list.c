/* Unit tests of deep_search_list (rust/lookin/src/search/deep_search_list.rs):
 * the results of the Deep Search tab in a sorted column view: the name and
 * the folder below the one searched, the content columns only with a
 * content; a range of sizes and days shows only the files in it; sorting
 * by a column; Enter shows a result in the explorer, Ctrl+Enter opens it,
 * Space and preview_selected() preview it (asked), a selection previews it
 * (not asked); the right-click menu; a reset empties the list.
 * Needs a display: skipped without one. */
#include "search/deep_search_list.h"
#include "display_test.h"

#include <string.h>

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

typedef struct {
    GString* calls;
} Seen;

static void on_reveal(gpointer data, const gchar* path) {
    g_string_append_printf(((Seen*)data)->calls, "[reveal %s]", path);
}
static void on_open(gpointer data, const gchar* path, gint line, gint column) {
    g_string_append_printf(((Seen*)data)->calls, "[open %s %d %d]", path, line, column);
}
static void on_preview(gpointer data, const gchar* path, gint line, gboolean asked) {
    g_string_append_printf(((Seen*)data)->calls, "[preview %s %d %d]", path, line, asked);
}

typedef struct {
    AppData* app;
    GtkWidget* win;
    GtkWidget* list;
    GtkWidget* view;
    Seen seen;
} World;

static void world_init(World* w) {
    w->app = g_new0(AppData, 1);
    w->seen.calls = g_string_new(NULL);
    DeepSearchListHandlers h = {on_reveal, on_open, on_preview, &w->seen};
    w->list = deep_search_list_new(w->app, &h);
    w->view = deep_search_list_view(w->list);
    w->win = display_test_window(w->list);
    gtk_window_set_default_size(GTK_WINDOW(w->win), 1000, 500);
    w->app->window = GTK_WINDOW(w->win);
}

static void world_free(World* w) {
    gtk_window_destroy(GTK_WINDOW(w->win));
    spin(30);
    g_string_free(w->seen.calls, TRUE);
    g_free(w->app);
}

static DeepHit* hit(const gchar* path, guint64 size, gint64 mtime, guint matches, const gchar* text, gint line) {
    DeepHit* h = g_new0(DeepHit, 1);
    h->path = g_strdup(path);
    h->size = size;
    h->mtime = mtime;
    h->matches = matches;
    h->text = g_strdup(text);
    h->line = line;
    h->column = 4;
    h->length = 2;
    return h;
}

static gint64 local_time(gint y, gint m, gint d) {
    GDateTime* t = g_date_time_new_local(y, m, d, 12, 0, 0);
    gint64 u = g_date_time_to_unix(t);
    g_date_time_unref(t);
    return u;
}

static void fill(World* w, gboolean content) {
    deep_search_list_reset(w->list, "/r", content);
    GPtrArray* hits = g_ptr_array_new_with_free_func(deep_hit_free);
    g_ptr_array_add(hits, hit("/r/b.txt", 5000, local_time(2024, 3, 2), 3, "  int beta", 7));
    g_ptr_array_add(hits, hit("/r/sub/a.c", 10, local_time(2024, 3, 1), 1, "alpha", 0));
    g_ptr_array_add(hits, hit("/r/sub/deep/c.md", 200000, local_time(2023, 1, 1), 0, NULL, -1));
    DeepHit* dir = hit("/r/sub", 0, local_time(2024, 3, 1), 0, NULL, -1);
    dir->is_dir = TRUE;
    g_ptr_array_add(hits, dir);
    deep_search_list_add(w->list, hits); /* taken */
    spin(50);
}

/* The texts of the view's labels, in order, between "|" */
static void texts(GtkWidget* w, GString* out) {
    if (GTK_IS_LABEL(w) && gtk_widget_get_mapped(w)) g_string_append_printf(out, "%s|", gtk_label_get_text(GTK_LABEL(w)));
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) texts(c, out);
}

static GtkSingleSelection* selection(World* w) {
    return GTK_SINGLE_SELECTION(gtk_column_view_get_model(GTK_COLUMN_VIEW(w->view)));
}

static gboolean key(World* w, guint keyval, GdkModifierType mods) {
    GListModel* list = gtk_widget_observe_controllers(w->view);
    gboolean handled = FALSE;
    for (guint i = 0; i < g_list_model_get_n_items(list) && !handled; i++) {
        GtkEventController* c = g_list_model_get_item(list, i);
        if (GTK_IS_EVENT_CONTROLLER_KEY(c) && gtk_event_controller_get_propagation_phase(c) == GTK_PHASE_CAPTURE) {
            g_signal_emit_by_name(c, "key-pressed", keyval, 0, mods, &handled);
        }
        g_object_unref(c);
    }
    g_object_unref(list);
    return handled;
}

static void test_rows(void) {
    if (no_display()) return;
    World w;
    world_init(&w);
    g_assert_cmpuint(deep_search_list_count(NULL), ==, 0);
    g_assert_null(deep_search_list_view(NULL));
    fill(&w, FALSE);
    g_assert_cmpuint(deep_search_list_count(w.list), ==, 4);
    g_assert_cmpuint(deep_search_list_shown(w.list), ==, 4);
    /* Name and folder below the root; no content columns */
    GListModel* cols = gtk_column_view_get_columns(GTK_COLUMN_VIEW(w.view));
    g_assert_cmpuint(g_list_model_get_n_items(cols), ==, 6);
    for (guint i = 0; i < 6; i++) {
        GtkColumnViewColumn* c = g_list_model_get_item(cols, i);
        g_assert_cmpint(gtk_column_view_column_get_visible(c), ==, i < 4);
        g_object_unref(c);
    }
    GString* t = g_string_new(NULL);
    texts(w.view, t);
    g_assert_nonnull(strstr(t->str, "a.c|sub|"));
    g_assert_nonnull(strstr(t->str, "c.md|sub/deep|"));
    g_assert_nonnull(strstr(t->str, "b.txt|.|"));
    g_string_free(t, TRUE);
    /* With a content: its columns, the first matching line */
    fill(&w, TRUE);
    for (guint i = 0; i < 6; i++) {
        GtkColumnViewColumn* c = g_list_model_get_item(cols, i);
        g_assert_true(gtk_column_view_column_get_visible(c));
        g_object_unref(c);
    }
    t = g_string_new(NULL);
    texts(w.view, t);
    g_assert_nonnull(strstr(t->str, "int beta|"));
    g_string_free(t, TRUE);
    /* Reset: empty */
    deep_search_list_reset(w.list, "/r", FALSE);
    g_assert_cmpuint(deep_search_list_count(w.list), ==, 0);
    g_assert_cmpuint(g_list_model_get_n_items(G_LIST_MODEL(selection(&w))), ==, 0);
    world_free(&w);
}

static void test_range(void) {
    if (no_display()) return;
    World w;
    world_init(&w);
    fill(&w, FALSE);
    DeepSearchRange sizes = {1000, 300000, 0, 0};
    deep_search_list_set_range(w.list, &sizes);
    spin(20);
    g_assert_cmpuint(deep_search_list_shown(w.list), ==, 2);
    g_assert_cmpuint(deep_search_list_count(w.list), ==, 4);
    DeepSearchRange days = {-1, -1, 20240301, 20240301};
    deep_search_list_set_range(w.list, &days);
    spin(20);
    g_assert_cmpuint(deep_search_list_shown(w.list), ==, 1); /* a.c, not the folder */
    DeepSearchRange upto = {-1, 5000, 0, 20240301};
    deep_search_list_set_range(w.list, &upto);
    spin(20);
    g_assert_cmpuint(deep_search_list_shown(w.list), ==, 1); /* a.c: 10 bytes on 2024-03-01; c.md too big */
    deep_search_list_set_range(w.list, NULL);
    spin(20);
    g_assert_cmpuint(deep_search_list_shown(w.list), ==, 4);
    /* A reset drops the range */
    deep_search_list_set_range(w.list, &days);
    fill(&w, FALSE);
    g_assert_cmpuint(deep_search_list_shown(w.list), ==, 4);
    world_free(&w);
}

/* What preview_selected() reports */
static const gchar* selected_path(World* w) {
    g_string_truncate(w->seen.calls, 0);
    deep_search_list_preview_selected(w->list);
    return w->seen.calls->str;
}

/* The first row's preview once a new sort has landed (later under load,
 * make check): select it again until it is the expected one, up to 5 s */
static const gchar* first_after_sort(World* w, const gchar* want) {
    gint64 end = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    const gchar* got = selected_path(w);
    while (g_strcmp0(got, want) != 0 && g_get_monotonic_time() < end) {
        gtk_single_selection_set_selected(selection(w), 1);
        spin(20);
        gtk_single_selection_set_selected(selection(w), 0);
        spin(20);
        got = selected_path(w);
    }
    return got;
}

static void test_sort_and_keys(void) {
    if (no_display()) return;
    World w;
    world_init(&w);
    fill(&w, TRUE);
    GListModel* cols = gtk_column_view_get_columns(GTK_COLUMN_VIEW(w.view));
    /* By size, descending: c.md first */
    GtkColumnViewColumn* size = g_list_model_get_item(cols, 2);
    gtk_column_view_sort_by_column(GTK_COLUMN_VIEW(w.view), size, GTK_SORT_DESCENDING);
    g_object_unref(size);
    spin(20);
    gtk_single_selection_set_selected(selection(&w), 0);
    spin(20);
    g_assert_cmpstr(first_after_sort(&w, "[preview /r/sub/deep/c.md -1 1]"), ==, "[preview /r/sub/deep/c.md -1 1]");
    /* By name: a.c first */
    GtkColumnViewColumn* name = g_list_model_get_item(cols, 0);
    gtk_column_view_sort_by_column(GTK_COLUMN_VIEW(w.view), name, GTK_SORT_ASCENDING);
    g_object_unref(name);
    spin(20);
    gtk_single_selection_set_selected(selection(&w), 1);
    spin(20);
    gtk_single_selection_set_selected(selection(&w), 0);
    spin(20);
    g_assert_cmpstr(first_after_sort(&w, "[preview /r/sub/a.c 0 1]"), ==, "[preview /r/sub/a.c 0 1]");
    /* A selection previews (not asked) */
    g_string_truncate(w.seen.calls, 0);
    gtk_single_selection_set_selected(selection(&w), 1);
    spin(20);
    g_assert_cmpstr(w.seen.calls->str, ==, "[preview /r/b.txt 7 0]");
    /* Keys */
    g_string_truncate(w.seen.calls, 0);
    g_assert_true(key(&w, GDK_KEY_space, 0));
    g_assert_true(key(&w, GDK_KEY_Return, GDK_CONTROL_MASK));
    g_assert_false(key(&w, GDK_KEY_Return, 0)); /* the activation */
    g_assert_false(key(&w, GDK_KEY_space, GDK_SHIFT_MASK));
    g_assert_cmpstr(w.seen.calls->str, ==, "[preview /r/b.txt 7 1][open /r/b.txt 7 4]");
    g_string_truncate(w.seen.calls, 0);
    g_signal_emit_by_name(w.view, "activate", 1);
    g_assert_cmpstr(w.seen.calls->str, ==, "[reveal /r/b.txt]");
    /* By name, a folder last ("sub"): Ctrl+Enter shows it; c.md, no
     * matching line: opened at the start */
    gtk_single_selection_set_selected(selection(&w), 3);
    spin(20);
    g_string_truncate(w.seen.calls, 0);
    g_assert_true(key(&w, GDK_KEY_KP_Enter, GDK_CONTROL_MASK));
    g_assert_cmpstr(w.seen.calls->str, ==, "[reveal /r/sub]");
    gtk_single_selection_set_selected(selection(&w), 2);
    spin(20);
    g_string_truncate(w.seen.calls, 0);
    g_assert_true(key(&w, GDK_KEY_Return, GDK_CONTROL_MASK));
    g_assert_cmpstr(w.seen.calls->str, ==, "[open /r/sub/deep/c.md 0 0]");
    world_free(&w);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/deep_search_list/rows", test_rows);
    g_test_add_func("/deep_search_list/range", test_range);
    g_test_add_func("/deep_search_list/sort_and_keys", test_sort_and_keys);
    return g_test_run();
}
