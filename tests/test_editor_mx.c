/* Unit tests of editor_mx (rust/lookin/src/editor/editor_mx.rs): the code
 * command names, and the commands run in real editor tabs (Notepad mode):
 * their messages in the status label, the tagbar toggled, the Problems
 * page opened, names that are not theirs refused. Needs a display:
 * skipped without one. */
#include "editor/editor_mx.h"
#include "editor/editor.h"
#include "editor/editor_modes_private.h"
#include "editor/editor_tagbar.h"
#include "display_test.h"

#include <glib/gstdio.h>

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

static void test_is_code(void) {
    static const gchar* const yes[] = {
        "imenu-list", "imenu-list-smart-toggle", "flymake-show-buffer-diagnostics", "lsp-rename",
        "lsp-format-buffer", "lsp-format-region", "lsp-execute-code-action", "lsp-find-implementation",
        "lsp-find-type-definition",
    };
    for (guint i = 0; i < G_N_ELEMENTS(yes); i++) g_assert_true(editor_mx_is_code(yes[i]));
    static const gchar* const no[] = {"", "imenu", "lsp-find-", "flymake-", "LSP-RENAME", " lsp-rename", "lsp-rename ",
                                      "lsp-find-definition", "save-buffer"};
    for (guint i = 0; i < G_N_ELEMENTS(no); i++) g_assert_false(editor_mx_is_code(no[i]));
    g_assert_false(editor_mx_is_code(NULL));
}

typedef struct {
    AppData* app;
    GtkWidget* win;
    gchar* dir;
} World;

static EditorTab* open_file(World* w, const gchar* name, const gchar* text) {
    gchar* path = g_build_filename(w->dir, name, NULL);
    g_file_set_contents(path, text, -1, NULL);
    editor_open_file(w->app, name, path);
    spin(50);
    EditorTab* tab = editor_find_tab(w->app, path);
    g_assert_nonnull(tab);
    g_free(path);
    return tab;
}

static void world_init(World* w) {
    w->app = g_new0(AppData, 1);
    w->app->buffer = gtk_text_buffer_new(NULL);
    w->app->notebook = gtk_notebook_new();
    gtk_notebook_append_page(GTK_NOTEBOOK(w->app->notebook), gtk_label_new("preview"), gtk_label_new("Preview"));
    gtk_widget_set_size_request(w->app->notebook, 600, 400);
    w->win = display_test_window(w->app->notebook);
    w->app->window = GTK_WINDOW(w->win);
    w->dir = g_dir_make_tmp("editor_mx_XXXXXX", NULL);
    w->app->base_dir = g_strdup(w->dir);
}

static void world_clear(World* w) {
    gtk_window_destroy(GTK_WINDOW(w->win));
    spin(20);
    gchar* argv[] = {"rm", "-rf", w->dir, NULL};
    g_spawn_sync(NULL, argv, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL, NULL, NULL, NULL, NULL);
    g_free(w->dir);
}

static const gchar* status(EditorTab* tab) {
    EditorModeState* st = tab->mode_state;
    return gtk_label_get_text(GTK_LABEL(st->np_status_label));
}

static void test_text_file(void) {
    if (no_display()) return;
    World w;
    world_init(&w);
    EditorTab* tab = open_file(&w, "plain.txt", "just words\n");
    g_assert_cmpint(tab->mode, ==, EDITOR_MODE_NOTEPAD);
    g_assert_true(editor_mx_run_ex(tab, "TypeDefinition"));
    g_assert_cmpstr(status(tab), ==, "No code navigation for this file type");
    gtk_label_set_text(GTK_LABEL(((EditorModeState*)tab->mode_state)->np_status_label), "");
    editor_mx_run_code(tab, "lsp-find-implementation");
    g_assert_cmpstr(status(tab), ==, "No code navigation for this file type");
    gtk_label_set_text(GTK_LABEL(((EditorModeState*)tab->mode_state)->np_status_label), "");
    /* Not theirs: nothing */
    g_assert_false(editor_mx_run_ex(tab, "Symbol"));
    g_assert_false(editor_mx_run_ex(tab, ""));
    g_assert_false(editor_mx_run_ex(tab, NULL));
    g_assert_false(editor_mx_run_ex(NULL, "Symbols"));
    editor_mx_run_code(tab, "save-buffer");
    editor_mx_run_code(tab, NULL);
    editor_mx_run_code(NULL, "lsp-rename");
    g_assert_cmpstr(status(tab), ==, "");
    /* The Problems page */
    g_assert_null(w.app->problems_page);
    g_assert_true(editor_mx_run_ex(tab, "Problems"));
    spin(30);
    g_assert_nonnull(w.app->problems_page);
    world_clear(&w);
}

static void test_tagbar(void) {
    if (no_display()) return;
    World w;
    world_init(&w);
    EditorTab* tab = open_file(&w, "main.c", "static int helper(int x) {\n    return x;\n}\n\nint main(void) {\n    return helper(1);\n}\n");
    gboolean shown = editor_tagbar_shown(tab);
    editor_mx_run_code(tab, "imenu-list-smart-toggle");
    spin(30);
    g_assert_cmpint(editor_tagbar_shown(tab), !=, shown);
    g_assert_true(editor_mx_run_ex(tab, "TagbarToggle"));
    spin(30);
    g_assert_cmpint(editor_tagbar_shown(tab), ==, shown);
    editor_mx_run_code(tab, "imenu-list");
    spin(30);
    g_assert_cmpint(editor_tagbar_shown(tab), !=, shown);
    world_clear(&w);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/editor_mx/is_code", test_is_code);
    g_test_add_func("/editor_mx/text_file", test_text_file);
    g_test_add_func("/editor_mx/tagbar", test_tagbar);
    return g_test_run();
}
