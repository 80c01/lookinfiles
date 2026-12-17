/* Unit tests of editor_info (rust/lookin/src/editor/editor_info.rs): the
 * branch and path relative to the repository, the base folder or home
 * (read once until forgotten), the language from the name, the Dungeon
 * buffer, the backend without a server, the line diagnostic in each mode's
 * style and its clearing. Needs a display: skipped without one. */
#include "editor/editor_info.h"
#include "code/code_diag.h"
#include "code/lsp_protocol.h"
#include "display_test.h"

#include <glib/gstdio.h>

static gchar* tmp;

static void write_file(const gchar* path, const gchar* text) {
    gchar* dir = g_path_get_dirname(path);
    g_mkdir_with_parents(dir, 0755);
    g_free(dir);
    g_file_set_contents(path, text, -1, NULL);
}

static EditorTab* tab_new(AppData* app, const gchar* path, const gchar* name) {
    EditorTab* t = g_new0(EditorTab, 1);
    t->app = app;
    t->path = g_strdup(path);
    t->name = g_strdup(name);
    t->buffer = gtk_text_buffer_new(NULL);
    gtk_text_buffer_set_text(t->buffer, "one\ntwo\nthree\n", -1);
    t->view = gtk_text_view_new_with_buffer(t->buffer);
    g_object_ref_sink(t->view);
    return t;
}

static void tab_free(EditorTab* t) {
    g_object_unref(t->view);
    g_object_unref(t->buffer);
    g_free(t->path);
    g_free(t->name);
    g_free(t);
}

static void test_place(void) {
    if (no_display()) return;
    AppData* app = g_new0(AppData, 1);
    gchar* repo_file = g_build_filename(tmp, "repo", "src", "main.c", NULL);
    gchar* head = g_build_filename(tmp, "repo", ".git", "HEAD", NULL);
    write_file(repo_file, "int x;\n");
    write_file(head, "ref: refs/heads/topic\n");
    EditorTab* t = tab_new(app, repo_file, "main.c");
    EditorInfo info;
    editor_info_get(app, t, &info);
    g_assert_cmpstr(info.branch, ==, "topic");
    g_assert_cmpstr(info.relpath, ==, "src/main.c");
    g_assert_cmpstr(info.language, ==, "C");
    g_assert_cmpstr(info.language_id, ==, "c");
    g_assert_false(info.server);
    g_assert_nonnull(info.backend);
    editor_info_clear(&info);
    g_assert_null(info.branch);
    g_assert_null(info.backend);
    /* Read once: a new branch shows after editor_info_forget() */
    write_file(head, "ref: refs/heads/other\n");
    editor_info_get(app, t, &info);
    g_assert_cmpstr(info.branch, ==, "topic");
    editor_info_clear(&info);
    editor_info_forget(t);
    editor_info_get(app, t, &info);
    g_assert_cmpstr(info.branch, ==, "other");
    editor_info_clear(&info);
    /* Outside a repository: from the base folder (trailing slashes too), else
     * home, else the full path */
    gchar* base = g_build_filename(tmp, "base", NULL);
    gchar* tool = g_build_filename(base, "lib", "tool.PY", NULL);
    write_file(tool, "x = 1\n");
    app->base_dir = g_strconcat(base, "//", NULL);
    g_free(t->path);
    t->path = g_strdup(tool);
    g_free(t->name);
    t->name = g_strdup("tool.PY");
    editor_info_get(app, t, &info); /* another path: read again */
    g_assert_null(info.branch);
    g_assert_cmpstr(info.relpath, ==, "lib/tool.PY");
    g_assert_cmpstr(info.language, ==, "PY");
    g_assert_cmpstr(info.language_id, ==, "py");
    editor_info_clear(&info);
    g_free(app->base_dir);
    app->base_dir = g_strdup("/nowhere");
    gchar* home_file = g_build_filename(g_get_home_dir(), "editor_info_test_file", NULL);
    g_free(t->path);
    t->path = g_strdup(home_file);
    g_free(t->name);
    t->name = g_strdup("Makefile");
    editor_info_get(app, t, &info);
    g_assert_cmpstr(info.relpath, ==, "~/editor_info_test_file");
    g_assert_cmpstr(info.language, ==, "Text");
    g_assert_cmpstr(info.language_id, ==, "text");
    editor_info_clear(&info);
    g_free(t->path);
    t->path = g_strdup("/etc/hostname.d/x");
    editor_info_get(app, t, &info);
    g_assert_cmpstr(info.relpath, ==, "/etc/hostname.d/x");
    editor_info_clear(&info);
    /* Not below a folder only sharing its start: from home or in full */
    g_free(app->base_dir);
    app->base_dir = g_strconcat(base, "/li", NULL);
    g_free(t->path);
    t->path = g_strdup(tool);
    editor_info_get(app, t, &info);
    g_assert_cmpstr(info.relpath, ==, tool);
    editor_info_clear(&info);
    /* Buffers: their name (also with a path); the Dungeon */
    t->is_buffer = TRUE;
    g_free(t->name);
    t->name = g_strdup("*scratch*");
    editor_info_forget(t);
    editor_info_get(app, t, &info);
    g_assert_cmpstr(info.relpath, ==, "*scratch*");
    g_assert_null(info.branch);
    editor_info_clear(&info);
    g_free(t->path);
    t->path = NULL;
    g_free(t->name);
    t->name = g_strdup("*dungeon*");
    editor_info_get(app, t, &info);
    g_assert_cmpstr(info.relpath, ==, "*dungeon*");
    g_assert_cmpstr(info.language, ==, "Dungeon");
    g_assert_cmpstr(info.language_id, ==, "dungeon");
    editor_info_clear(&info);
    /* Nothing without a view, a tab or an app */
    editor_info_get(NULL, t, &info);
    g_assert_null(info.relpath);
    GtkWidget* view = t->view;
    t->view = NULL;
    editor_info_get(app, t, &info);
    g_assert_null(info.language);
    editor_info_forget(t);
    t->view = view;
    editor_info_forget(NULL);
    tab_free(t);
    g_free(home_file);
    g_free(tool);
    g_free(base);
    g_free(head);
    g_free(repo_file);
    g_free(app->base_dir);
    g_free(app);
}

static void store(AppData* app, const gchar* path, gint line, LspSeverity sev, const gchar* msg) {
    GPtrArray* diags = g_ptr_array_new_with_free_func((GDestroyNotify)lsp_diagnostic_free);
    LspDiagnostic* d = g_new0(LspDiagnostic, 1);
    d->line = d->end_line = line;
    d->end_column = 1;
    d->severity = sev;
    d->message = g_strdup(msg);
    g_ptr_array_add(diags, d);
    code_diag_store(app, path, NULL, diags);
}

static void test_line_diag(void) {
    if (no_display()) return;
    AppData* app = g_new0(AppData, 1);
    gchar* path = g_build_filename(tmp, "diag.c", NULL);
    write_file(path, "a\nb\nc\n");
    gchar* canon = g_canonicalize_filename(path, NULL);
    EditorTab* t = tab_new(app, path, "diag.c");
    GtkWidget* label = gtk_label_new("before");
    g_object_ref_sink(label);
    gboolean shown = FALSE;
    /* Clean line, nothing shown: untouched */
    editor_info_update_line_diag(app, t, label, "clean", 0, &shown);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(label)), ==, "before");
    store(app, canon, 1, LSP_SEVERITY_WARNING, "unused");
    t->mode = EDITOR_MODE_NOTEPAD;
    editor_info_update_line_diag(app, t, label, "clean", 1, &shown);
    g_assert_true(shown);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(label)), ==, "Warning: unused");
    g_assert_cmpstr(gtk_widget_get_tooltip_text(label), ==, "Warning: unused");
    g_assert_true(gtk_widget_has_css_class(label, "editor-diag-warning"));
    t->mode = EDITOR_MODE_VIM;
    gtk_widget_add_css_class(label, "vim-message-error");
    editor_info_update_line_diag(app, t, label, "clean", 1, &shown);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(label)), ==, "W: unused");
    g_assert_false(gtk_widget_has_css_class(label, "vim-message-error"));
    store(app, canon, 1, LSP_SEVERITY_ERROR, "bad");
    editor_info_update_line_diag(app, t, label, "clean", 1, &shown);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(label)), ==, "E: bad");
    g_assert_true(gtk_widget_has_css_class(label, "editor-diag-error"));
    g_assert_false(gtk_widget_has_css_class(label, "editor-diag-warning"));
    t->mode = EDITOR_MODE_EMACS;
    store(app, canon, 1, LSP_SEVERITY_INFO, "note");
    editor_info_update_line_diag(app, t, label, "clean", 1, &shown);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(label)), ==, "Flymake: note");
    g_assert_true(gtk_widget_has_css_class(label, "editor-diag-info"));
    t->mode = EDITOR_MODE_ORGMODE;
    editor_info_update_line_diag(app, t, label, "clean", 1, &shown);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(label)), ==, "Flymake: note");
    t->mode = EDITOR_MODE_NOTEPAD;
    editor_info_update_line_diag(app, t, label, "clean", 1, &shown);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(label)), ==, "Info: note");
    store(app, canon, 1, LSP_SEVERITY_ERROR, "bad");
    editor_info_update_line_diag(app, t, label, "clean", 1, &shown);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(label)), ==, "Error: bad");
    /* A clean line: back to the clear text, classes and tooltip gone */
    editor_info_update_line_diag(app, t, label, "clean", 2, &shown);
    g_assert_false(shown);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(label)), ==, "clean");
    g_assert_false(gtk_widget_has_css_class(label, "editor-diag-error"));
    g_assert_null(gtk_widget_get_tooltip_text(label));
    shown = TRUE;
    editor_info_update_line_diag(app, t, label, NULL, 2, &shown);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(label)), ==, "");
    editor_info_update_line_diag(app, t, NULL, NULL, 1, &shown);
    editor_info_update_line_diag(app, t, label, NULL, 1, NULL);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(label)), ==, "");
    /* Clearing the classes */
    gtk_widget_add_css_class(label, "editor-diag-warning");
    gtk_widget_add_css_class(label, "editor-diag-info");
    gtk_widget_set_tooltip_text(label, "tip");
    editor_info_clear_diag_classes(label);
    g_assert_false(gtk_widget_has_css_class(label, "editor-diag-warning"));
    g_assert_false(gtk_widget_has_css_class(label, "editor-diag-info"));
    g_assert_null(gtk_widget_get_tooltip_text(label));
    editor_info_clear_diag_classes(NULL);
    code_diag_shutdown(app);
    g_object_unref(label);
    tab_free(t);
    g_free(canon);
    g_free(path);
    g_free(app);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    tmp = g_dir_make_tmp("editor_info_XXXXXX", NULL);
    g_test_add_func("/editor_info/place", test_place);
    g_test_add_func("/editor_info/line_diag", test_line_diag);
    int rc = g_test_run();
    gchar* argv_rm[] = {"rm", "-rf", tmp, NULL};
    g_spawn_sync(NULL, argv_rm, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL, NULL, NULL, NULL, NULL);
    return rc;
}
