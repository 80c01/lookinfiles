/* Unit tests of editor_request (rust/lookin/src/editor/editor_request.rs):
 * the request path taken, a file opened in a real editor tab (no notice),
 * a missing file or a folder giving the "Cannot edit" notice with the base
 * name, nothing without a request or an app. Needs a display: skipped
 * without one. */
#include "editor/editor_request.h"
#include "core/app_events.h"
#include "editor/editor.h"
#include "display_test.h"

#include <glib/gstdio.h>

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

static AppData* app_new(GtkWidget** win) {
    AppData* app = g_new0(AppData, 1);
    app->buffer = gtk_text_buffer_new(NULL);
    app->notebook = gtk_notebook_new();
    gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), gtk_label_new("preview"), gtk_label_new("Preview"));
    *win = display_test_window(app->notebook);
    app->window = GTK_WINDOW(*win);
    return app;
}

static void test_missing(void) {
    if (no_display()) return;
    GtkWidget* win;
    AppData* app = app_new(&win);
    gchar* dir = g_dir_make_tmp("editor_request_XXXXXX", NULL);
    app->edit_request_path = g_build_filename(dir, "gone.txt", NULL);
    editor_edit_requested(app);
    g_assert_null(app->edit_request_path);
    g_assert_cmpstr(app_notice_get(app, NULL, NULL), ==, "Cannot edit “gone.txt”");
    g_assert_null(app->editors);
    /* A folder cannot be edited either */
    app_notice(app, NULL, FALSE);
    app->edit_request_path = g_strdup(dir);
    editor_edit_requested(app);
    g_assert_null(app->edit_request_path);
    gchar* base = g_path_get_basename(dir);
    gchar* want = g_strdup_printf("Cannot edit “%s”", base);
    g_assert_cmpstr(app_notice_get(app, NULL, NULL), ==, want);
    gboolean undo = TRUE;
    app_notice_get(app, &undo, NULL);
    g_assert_false(undo);
    g_free(want);
    g_free(base);
    /* No request, no app: nothing */
    app_notice(app, NULL, FALSE);
    editor_edit_requested(app);
    editor_edit_requested(NULL);
    g_assert_null(app_notice_get(app, NULL, NULL));
    g_rmdir(dir);
    g_free(dir);
    gtk_window_destroy(GTK_WINDOW(win));
    spin(20);
}

static void test_open(void) {
    if (no_display()) return;
    GtkWidget* win;
    AppData* app = app_new(&win);
    gchar* dir = g_dir_make_tmp("editor_request_XXXXXX", NULL);
    gchar* path = g_build_filename(dir, "notes.txt", NULL);
    g_file_set_contents(path, "one\ntwo\n", -1, NULL);
    app->edit_request_path = g_strdup(path);
    editor_edit_requested(app);
    spin(50);
    g_assert_null(app->edit_request_path);
    g_assert_null(app_notice_get(app, NULL, NULL));
    g_assert_cmpuint(g_list_length(app->editors), ==, 1);
    EditorTab* tab = app->editors->data;
    g_assert_cmpstr(tab->path, ==, path);
    /* Asked again: its tab, no second one */
    app->edit_request_path = g_strdup(path);
    editor_edit_requested(app);
    spin(50);
    g_assert_cmpuint(g_list_length(app->editors), ==, 1);
    g_assert_null(app_notice_get(app, NULL, NULL));
    g_remove(path);
    g_rmdir(dir);
    g_free(path);
    g_free(dir);
    gtk_window_destroy(GTK_WINDOW(win));
    spin(20);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/editor_request/missing", test_missing);
    g_test_add_func("/editor_request/open", test_open);
    return g_test_run();
}
