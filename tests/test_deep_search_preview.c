/* Unit tests of deep_search_preview (rust/lookin/src/search/deep_search_preview.rs),
 * with the results list of deep_search_list: deep_search_page_notebook();
 * the preview panel shown; Space (asked) previews at once through
 * APP_EVENT_PREVIEW_PATH and, in the preview notebook, brings the Preview
 * page in front; a result moved to is previewed after a frame only beside
 * the preview with the focus in the results, the latest of several;
 * cancel; the page moved beside the preview previews the result selected.
 * Needs a display: skipped without one. */
#include "search/deep_search_preview.h"
#include "core/app_events.h"
#include "search/deep_search_list.h"
#include "display_test.h"

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

static GString* seen;

static void on_preview_path(AppData* app) {
    g_string_append_printf(seen, "[%s %d]", app->preview_request_path, app->preview_request_line);
}

static void on_chrome(AppData* app) {
    (void)app;
    g_string_append(seen, "[chrome]");
}

typedef struct {
    AppData* app;
    GtkWidget* win;
    GtkWidget* editor; /* a notebook beside the preview */
    GtkWidget* page;
    GtkWidget* list;
    DeepSearchPreview* dp;
} World;

static void on_list_preview(gpointer data, const gchar* path, gint line, gboolean asked) {
    World* w = data;
    deep_search_preview_result(w->dp, path, line, asked);
}

static DeepHit* hit(const gchar* path) {
    DeepHit* h = g_new0(DeepHit, 1);
    h->path = g_strdup(path);
    h->size = 10;
    h->mtime = 1700000000;
    return h;
}

static void world_init(World* w) {
    seen = g_string_new(NULL);
    AppData* app = w->app = g_new0(AppData, 1);
    GtkWidget* hbox = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    w->editor = gtk_notebook_new();
    gtk_widget_set_hexpand(w->editor, TRUE);
    gtk_notebook_append_page(GTK_NOTEBOOK(w->editor), gtk_label_new("editor"), gtk_label_new("Editor"));
    app->viewer_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_widget_set_hexpand(app->viewer_box, TRUE);
    app->notebook = gtk_notebook_new();
    gtk_widget_set_vexpand(app->notebook, TRUE);
    gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), gtk_button_new_with_label("preview"), gtk_label_new("Preview"));
    gtk_box_append(GTK_BOX(app->viewer_box), app->notebook);
    gtk_box_append(GTK_BOX(hbox), w->editor);
    gtk_box_append(GTK_BOX(hbox), app->viewer_box);
    w->win = display_test_window(hbox);
    gtk_window_set_default_size(GTK_WINDOW(w->win), 1000, 600);
    app->window = GTK_WINDOW(w->win);
    app_events_subscribe(app, APP_EVENT_PREVIEW_PATH, on_preview_path);
    app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, on_chrome);
    DeepSearchListHandlers handlers = {NULL, NULL, on_list_preview, w};
    w->page = g_object_ref_sink(gtk_box_new(GTK_ORIENTATION_VERTICAL, 0));
    w->list = deep_search_list_new(app, &handlers);
    gtk_widget_set_vexpand(w->list, TRUE);
    gtk_box_append(GTK_BOX(w->page), w->list);
    w->dp = deep_search_preview_new(app, w->page, w->list);
}

static void world_free(World* w) {
    deep_search_preview_free(w->dp);
    gtk_window_destroy(GTK_WINDOW(w->win));
    g_object_unref(w->page);
    spin(30);
    app_events_free(w->app);
    g_string_free(seen, TRUE);
}

static void add_hits(World* w) {
    deep_search_list_reset(w->list, "/r", FALSE);
    GPtrArray* hits = g_ptr_array_new();
    g_ptr_array_add(hits, hit("/r/a.txt"));
    g_ptr_array_add(hits, hit("/r/b.txt"));
    g_ptr_array_add(hits, hit("/r/c.txt"));
    deep_search_list_add(w->list, hits);
}

static void put_in(World* w, GtkWidget* nb) {
    GtkNotebook* was = deep_search_page_notebook(w->page);
    if (was != NULL) gtk_notebook_remove_page(was, gtk_notebook_page_num(was, w->page));
    gint at = gtk_notebook_append_page(GTK_NOTEBOOK(nb), w->page, gtk_label_new("Deep Search"));
    gtk_notebook_set_current_page(GTK_NOTEBOOK(nb), at);
    spin(30);
}

static void test_notebook(void) {
    if (no_display()) return;
    World w;
    world_init(&w);
    g_assert_null(deep_search_page_notebook(NULL));
    g_assert_null(deep_search_page_notebook(w.page));
    put_in(&w, w.app->notebook);
    g_assert_true(deep_search_page_notebook(w.page) == GTK_NOTEBOOK(w.app->notebook));
    put_in(&w, w.editor);
    g_assert_true(deep_search_page_notebook(w.page) == GTK_NOTEBOOK(w.editor));
    /* In a box that is a page: not a page of the notebook */
    gtk_notebook_remove_page(GTK_NOTEBOOK(w.editor), gtk_notebook_page_num(GTK_NOTEBOOK(w.editor), w.page));
    GtkWidget* holder = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_box_append(GTK_BOX(holder), w.page);
    gtk_notebook_append_page(GTK_NOTEBOOK(w.editor), holder, gtk_label_new("Split"));
    g_assert_null(deep_search_page_notebook(w.page));
    gtk_box_remove(GTK_BOX(holder), w.page);
    /* show_preview_panel */
    gtk_widget_set_visible(w.app->viewer_box, FALSE);
    deep_search_show_preview_panel(w.app);
    g_assert_true(gtk_widget_get_visible(w.app->viewer_box));
    g_assert_cmpstr(seen->str, ==, "[chrome]");
    deep_search_show_preview_panel(w.app); /* already shown: nothing */
    g_assert_cmpstr(seen->str, ==, "[chrome]");
    world_free(&w);
}

static void test_asked(void) {
    if (no_display()) return;
    World w;
    world_init(&w);
    put_in(&w, w.app->notebook);
    add_hits(&w);
    spin(30);
    gtk_widget_set_visible(w.app->viewer_box, FALSE);
    g_string_truncate(seen, 0);
    deep_search_preview_result(w.dp, "/r/a.txt", 4, TRUE);
    g_assert_cmpstr(seen->str, ==, "[chrome][/r/a.txt 4]");
    g_assert_null(w.app->preview_request_path);
    g_assert_true(gtk_widget_get_visible(w.app->viewer_box));
    /* In the preview notebook: the Preview page in front */
    g_assert_cmpint(gtk_notebook_get_current_page(GTK_NOTEBOOK(w.app->notebook)), ==, 0);
    /* NULL path or preview: nothing */
    g_string_truncate(seen, 0);
    deep_search_preview_result(w.dp, NULL, 1, TRUE);
    deep_search_preview_result(NULL, "/x", 1, TRUE);
    deep_search_preview_cancel(NULL);
    g_assert_cmpstr(seen->str, ==, "");
    world_free(&w);
}

static void test_moved_to(void) {
    if (no_display()) return;
    World w;
    world_init(&w);
    add_hits(&w);
    put_in(&w, w.editor);
    gtk_widget_grab_focus(deep_search_list_view(w.list));
    spin(30);
    g_string_truncate(seen, 0);
    /* Beside the preview, focus in the results: after a frame, the latest one */
    deep_search_preview_result(w.dp, "/r/a.txt", -1, FALSE);
    deep_search_preview_result(w.dp, "/r/b.txt", 2, FALSE);
    g_assert_cmpstr(seen->str, ==, "");
    spin(150);
    g_assert_cmpstr(seen->str, ==, "[/r/b.txt 2]");
    /* Cancelled: nothing */
    g_string_truncate(seen, 0);
    deep_search_preview_result(w.dp, "/r/c.txt", -1, FALSE);
    deep_search_preview_cancel(w.dp);
    spin(150);
    g_assert_cmpstr(seen->str, ==, "");
    /* The focus elsewhere: nothing */
    gtk_widget_grab_focus(gtk_notebook_get_nth_page(GTK_NOTEBOOK(w.app->notebook), 0));
    spin(20);
    deep_search_preview_result(w.dp, "/r/c.txt", -1, FALSE);
    spin(150);
    g_assert_cmpstr(seen->str, ==, "");
    /* The preview panel hidden: nothing */
    gtk_widget_grab_focus(deep_search_list_view(w.list));
    gtk_widget_set_visible(w.app->viewer_box, FALSE);
    spin(20);
    deep_search_preview_result(w.dp, "/r/c.txt", -1, FALSE);
    spin(150);
    g_assert_cmpstr(seen->str, ==, "");
    world_free(&w);
}

static void test_in_preview_notebook(void) {
    if (no_display()) return;
    World w;
    world_init(&w);
    add_hits(&w);
    put_in(&w, w.app->notebook);
    gtk_widget_grab_focus(deep_search_list_view(w.list));
    spin(30);
    g_string_truncate(seen, 0);
    /* In the preview notebook a result moved to is not previewed */
    deep_search_preview_result(w.dp, "/r/a.txt", -1, FALSE);
    spin(150);
    g_assert_cmpstr(seen->str, ==, "");
    world_free(&w);
}

static void test_moved_beside(void) {
    if (no_display()) return;
    World w;
    world_init(&w);
    add_hits(&w);
    put_in(&w, w.app->notebook);
    g_string_truncate(seen, 0);
    /* Moved beside the preview: the result selected (the first) previewed, the focus in the results */
    put_in(&w, w.editor);
    spin(50);
    g_assert_true(g_str_has_prefix(seen->str, "[/r/a.txt -1]"));
    GtkWidget* focus = gtk_root_get_focus(GTK_ROOT(w.win));
    GtkWidget* view = deep_search_list_view(w.list);
    g_assert_true(focus == view || gtk_widget_is_ancestor(focus, view));
    /* Back to the same notebook (shown again): nothing */
    g_string_truncate(seen, 0);
    gtk_notebook_set_current_page(GTK_NOTEBOOK(w.editor), 0);
    spin(20);
    gtk_notebook_set_current_page(GTK_NOTEBOOK(w.editor), 1);
    spin(50);
    g_assert_cmpstr(seen->str, ==, "");
    world_free(&w);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/deep_search_preview/notebook", test_notebook);
    g_test_add_func("/deep_search_preview/asked", test_asked);
    g_test_add_func("/deep_search_preview/moved_to", test_moved_to);
    g_test_add_func("/deep_search_preview/in_preview_notebook", test_in_preview_notebook);
    g_test_add_func("/deep_search_preview/moved_beside", test_moved_beside);
    return g_test_run();
}
