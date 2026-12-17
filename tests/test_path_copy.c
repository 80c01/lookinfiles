/* Unit tests of path_copy (rust/lookin/src/core/path_copy.rs): whether a
 * path has a git relative form, each form copied to the clipboard with its
 * notice, nothing copied for no app, no path, an empty one or a file
 * outside any repository. Needs a display: skipped without one. */
#include "core/path_copy.h"
#include "core/app_events.h"
#include "display_test.h"

#include <glib/gstdio.h>
#include <stdlib.h>

static gchar* clipboard_text(GtkWidget* win) {
    GdkContentProvider* p = gdk_clipboard_get_content(gtk_widget_get_clipboard(win));
    if (p == NULL) return NULL;
    GValue v = G_VALUE_INIT;
    g_value_init(&v, G_TYPE_STRING);
    gchar* out = gdk_content_provider_get_value(p, &v, NULL) ? g_value_dup_string(&v) : NULL;
    g_value_unset(&v);
    return out;
}

static void check(AppData* app, GtkWidget* win, const gchar* text, guint serial) {
    gchar* clip = clipboard_text(win);
    g_assert_cmpstr(clip, ==, text);
    g_free(clip);
    gboolean undo = TRUE;
    guint s = 0;
    const gchar* notice = app_notice_get(app, &undo, &s);
    gchar* want = text != NULL ? g_strdup_printf("Copied “%s”", text) : NULL;
    g_assert_cmpstr(notice, ==, want);
    g_assert_false(undo);
    g_assert_cmpuint(s, ==, serial);
    g_free(want);
}

static void test_copy(void) {
    if (no_display()) return;
    gchar* dir = g_dir_make_tmp("path-copy-XXXXXX", NULL);
    gchar* git = g_build_filename(dir, "repo", ".git", NULL);
    gchar* sub = g_build_filename(dir, "repo", "src", NULL);
    gchar* file = g_build_filename(sub, "main.c", NULL);
    gchar* out = g_build_filename(dir, "out.txt", NULL);
    g_mkdir_with_parents(git, 0700);
    g_mkdir_with_parents(sub, 0700);
    g_file_set_contents(file, "x", 1, NULL);
    g_file_set_contents(out, "x", 1, NULL);

    g_assert_true(path_copy_has_relative(file));
    g_assert_true(path_copy_has_relative(sub));
    g_assert_false(path_copy_has_relative(out));
    g_assert_false(path_copy_has_relative(NULL));
    g_assert_false(path_copy_has_relative("rel/main.c"));

    AppData* app = g_new0(AppData, 1);
    GtkWidget* win = gtk_window_new();
    app->window = GTK_WINDOW(win);
    check(app, win, NULL, 0);
    path_copy(app, file, PATH_COPY_NAME);
    check(app, win, "main.c", 1);
    path_copy(app, file, PATH_COPY_RELATIVE);
    check(app, win, "src/main.c", 2);
    path_copy(app, file, PATH_COPY_ABSOLUTE);
    check(app, win, file, 3);
    /* Nothing: outside a repository, no path, an empty one, no app */
    path_copy(app, out, PATH_COPY_RELATIVE);
    path_copy(app, NULL, PATH_COPY_NAME);
    path_copy(app, "", PATH_COPY_NAME);
    path_copy(NULL, file, PATH_COPY_NAME);
    check(app, win, file, 3);
    /* The root of the repository: "." */
    gchar* repo = g_build_filename(dir, "repo", NULL);
    path_copy(app, repo, PATH_COPY_RELATIVE);
    check(app, win, ".", 4);
    path_copy(app, repo, PATH_COPY_NAME);
    check(app, win, "repo", 5);

    gtk_window_destroy(GTK_WINDOW(win));
    gchar* cmd = g_strdup_printf("rm -rf '%s'", dir);
    g_assert_cmpint(system(cmd), ==, 0);
    g_free(cmd);
    g_free(repo);
    g_free(dir);
    g_free(git);
    g_free(sub);
    g_free(file);
    g_free(out);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/path_copy/copy", test_copy);
    return g_test_run();
}
