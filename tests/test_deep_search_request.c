/* Unit tests of deep_search_request (rust/lookin/src/search/deep_search_request.rs):
 * a request of the Disk Usage tab fills the Deep Search tab (read back with
 * deep_search_tab_read_saved()) with its folder and criteria, files only,
 * hidden entries included; no request, no folder or no app: nothing opened.
 * Needs a display: skipped without one. */
#include "search/deep_search_request.h"
#include "search/deep_search_tab.h"
#include "display_test.h"

#include <glib/gstdio.h>

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

typedef struct {
    AppData* app;
    GtkWidget* win;
    gchar* dir;
} World;

static World world_new(void) {
    World w;
    AppData* app = w.app = g_new0(AppData, 1);
    app->viewer_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    app->notebook = gtk_notebook_new();
    gtk_widget_set_vexpand(app->notebook, TRUE);
    gtk_box_append(GTK_BOX(app->viewer_box), app->notebook);
    gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), gtk_label_new("preview"), gtk_label_new("Preview"));
    app->num_workspaces = 1;
    w.win = display_test_window(app->viewer_box);
    gtk_window_set_default_size(GTK_WINDOW(w.win), 1000, 700);
    app->window = GTK_WINDOW(w.win);
    w.dir = g_dir_make_tmp("dsreq-XXXXXX", NULL);
    app->base_dir = g_strdup("/");
    return w;
}

static void world_free(World* w) {
    deep_search_tab_close(w->app);
    spin(100);
    gtk_window_destroy(GTK_WINDOW(w->win));
    spin(50);
    g_rmdir(w->dir);
    g_free(w->dir);
    g_free(w->app->base_dir);
}

static void test_run(void) {
    if (no_display()) return;
    World w = world_new();
    AppData* app = w.app;
    gtk_widget_set_visible(app->viewer_box, FALSE);
    DeepSearchRequest r = {w.dir, "c, h", "1024", "10M", "7d", "2030-01-01", "/build"};
    app->deep_search_request = &r;
    deep_search_request_run(app);
    spin(100);
    g_assert_nonnull(app->deep_search_page);
    g_assert_true(gtk_widget_get_visible(app->viewer_box));
    GtkNotebook* nb = GTK_NOTEBOOK(app->notebook);
    g_assert_cmpint(gtk_notebook_get_current_page(nb), ==, gtk_notebook_page_num(nb, app->deep_search_page));
    SavedDeepSearch s;
    g_assert_true(deep_search_tab_read_saved(app, &s));
    g_assert_cmpstr(s.folder, ==, w.dir);
    g_assert_false(s.use_current_folder);
    g_assert_cmpstr(s.extensions, ==, "c, h");
    g_assert_cmpstr(s.min_size, ==, "1024");
    g_assert_cmpstr(s.max_size, ==, "10M");
    g_assert_cmpstr(s.after, ==, "7d");
    g_assert_cmpstr(s.before, ==, "2030-01-01");
    g_assert_cmpstr(s.exclude, ==, "/build");
    g_assert_null(s.name);
    g_assert_null(s.content);
    g_assert_null(s.depth);
    g_assert_cmpint(s.family, ==, -1);
    g_assert_cmpint(s.kind, ==, DEEP_KIND_FILES);
    g_assert_true(s.hidden);
    g_assert_true(s.one_filesystem);
    saved_deep_search_clear(&s);
    /* Only a folder: the other criteria empty */
    DeepSearchRequest bare = {w.dir, NULL, NULL, NULL, NULL, NULL, NULL};
    app->deep_search_request = &bare;
    deep_search_request_run(app);
    spin(100);
    g_assert_true(deep_search_tab_read_saved(app, &s));
    g_assert_cmpstr(s.folder, ==, w.dir);
    g_assert_null(s.extensions);
    g_assert_null(s.min_size);
    g_assert_null(s.max_size);
    g_assert_null(s.after);
    g_assert_null(s.before);
    g_assert_null(s.exclude);
    g_assert_cmpint(s.kind, ==, DEEP_KIND_FILES);
    g_assert_true(s.hidden);
    saved_deep_search_clear(&s);
    /* The request is borrowed: left as it was */
    g_assert_true(app->deep_search_request == &bare);
    g_assert_cmpstr(r.folder, ==, w.dir);
    world_free(&w);
}

static void test_nothing(void) {
    if (no_display()) return;
    World w = world_new();
    AppData* app = w.app;
    deep_search_request_run(NULL);
    deep_search_request_run(app); /* no request */
    g_assert_null(app->deep_search_page);
    DeepSearchRequest r = {NULL, "c", "1", "2", "7d", "1d", "x"};
    app->deep_search_request = &r;
    deep_search_request_run(app); /* no folder */
    spin(30);
    g_assert_null(app->deep_search_page);
    world_free(&w);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/deep_search_request/run", test_run);
    g_test_add_func("/deep_search_request/nothing", test_nothing);
    return g_test_run();
}
