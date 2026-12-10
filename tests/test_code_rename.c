/* Unit tests of code_rename (rust/lookin/src/code/code_rename.rs), with
 * the language server faked (code_intel_supports_rename,
 * code_intel_utf8_positions, code_intel_prepare_rename and
 * code_intel_rename wrapped), the edits applied to real files: a file without
 * code navigation, no server, no symbol at the cursor; the dialog offers
 * the word (selected), or the server's placeholder or one-line range;
 * the new name is trimmed and sent, the edits applied and summed up in a
 * message, the notice and the events; an unchanged or empty name sends
 * nothing; a server without edits is said. Needs a display: skipped
 * without one. */
#include "code/code_rename.h"
#include "code/code_edits.h"
#include "code/code_intel.h"
#include "code/lsp_protocol.h"
#include "core/app_events.h"
#include "widgets/dialog.h"
#include "display_test.h"

#include <glib/gstdio.h>
#include <string.h>

static GString* log_;
static gboolean supports;
static gboolean prepare_on;
static CodeIntelPrepareRenameFunc prepare_func;
static gpointer prepare_data;
static CodeIntelWorkspaceEditFunc rename_func;
static gpointer rename_data;

gboolean __wrap_code_intel_supports_rename(AppData* app, EditorTab* tab);
gboolean __wrap_code_intel_supports_rename(AppData* app, EditorTab* tab) {
    (void)app;
    (void)tab;
    return supports;
}

gboolean __wrap_code_intel_utf8_positions(AppData* app, EditorTab* tab);
gboolean __wrap_code_intel_utf8_positions(AppData* app, EditorTab* tab) {
    (void)app;
    (void)tab;
    return TRUE;
}

gboolean __wrap_code_intel_prepare_rename(AppData* app, EditorTab* tab, gint line, gint index,
                                          CodeIntelPrepareRenameFunc func, gpointer data);
gboolean __wrap_code_intel_prepare_rename(AppData* app, EditorTab* tab, gint line, gint index,
                                          CodeIntelPrepareRenameFunc func, gpointer data) {
    (void)app;
    (void)tab;
    g_string_append_printf(log_, "prepare %d:%d;", line, index);
    if (!prepare_on) return FALSE;
    prepare_func = func;
    prepare_data = data;
    return TRUE;
}

gboolean __wrap_code_intel_rename(AppData* app, EditorTab* tab, gint line, gint index, const gchar* new_name,
                                  CodeIntelWorkspaceEditFunc func, gpointer data);
gboolean __wrap_code_intel_rename(AppData* app, EditorTab* tab, gint line, gint index, const gchar* new_name,
                                  CodeIntelWorkspaceEditFunc func, gpointer data) {
    (void)app;
    (void)tab;
    g_string_append_printf(log_, "rename %d:%d to '%s';", line, index, new_name);
    rename_func = func;
    rename_data = data;
    return TRUE;
}

static void on_message(EditorTab* tab, const gchar* message) {
    g_string_append_printf(log_, "message %s: %s;", tab->name, message);
}

static void on_files(AppData* app) {
    (void)app;
    g_string_append(log_, "files changed;");
}

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

static GtkWidget* find_type(GtkWidget* root, GType type) {
    if (root == NULL) return NULL;
    if (G_TYPE_CHECK_INSTANCE_TYPE(root, type)) return root;
    for (GtkWidget* c = gtk_widget_get_first_child(root); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* found = find_type(c, type);
        if (found != NULL) return found;
    }
    return NULL;
}

typedef struct {
    AppData* app;
    EditorTab* tab;
    GtkWidget* win;
} World;

static World world_new(const gchar* name, const gchar* text, gint line, gint offset) {
    World w;
    w.app = g_new0(AppData, 1);
    app_events_subscribe(w.app, APP_EVENT_FILES_CHANGED, on_files);
    w.tab = g_new0(EditorTab, 1);
    w.tab->path = g_strdup_printf("/p/%s", name);
    w.tab->name = g_strdup(name);
    w.tab->buffer = gtk_text_buffer_new(NULL);
    gtk_text_buffer_set_text(w.tab->buffer, text, -1);
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_line_offset(w.tab->buffer, &it, line, offset);
    gtk_text_buffer_place_cursor(w.tab->buffer, &it);
    w.app->editors = g_list_append(NULL, w.tab);
    w.win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(w.win), 800, 600);
    gtk_window_set_child(GTK_WINDOW(w.win), app_dialog_window_overlay_new(gtk_label_new("editor")));
    w.app->window = GTK_WINDOW(w.win);
    gtk_window_present(GTK_WINDOW(w.win));
    g_string_truncate(log_, 0);
    supports = TRUE;
    prepare_on = FALSE;
    prepare_func = NULL;
    rename_func = NULL;
    return w;
}

static void world_free(World* w) {
    app_dialog_dismiss_top(GTK_WINDOW(w->win));
    spin(20);
    gtk_window_destroy(GTK_WINDOW(w->win));
    spin(20);
    g_list_free(w->app->editors);
    g_object_unref(w->tab->buffer);
    g_free(w->tab->path);
    g_free(w->tab->name);
    g_free(w->tab);
    app_notice(w->app, NULL, FALSE);
    app_events_free(w->app);
    g_free(w->app);
}

static GtkWidget* dialog_of(World* w) {
    return find_type(gtk_window_get_child(GTK_WINDOW(w->win)), APP_TYPE_DIALOG);
}

static const gchar* entry_text(World* w) {
    return gtk_editable_get_text(GTK_EDITABLE(find_type(dialog_of(w), GTK_TYPE_ENTRY)));
}

/* The new name typed, then Enter */
static void submit(World* w, const gchar* name) {
    GtkWidget* entry = find_type(dialog_of(w), GTK_TYPE_ENTRY);
    gtk_editable_set_text(GTK_EDITABLE(entry), name);
    g_signal_emit_by_name(entry, "activate");
    spin(20);
}

/* An edit of files in a new folder: file i ("count count\n") gets counts[i]
 * edits renaming one "count" to "n"; the last is missing when missing */
static gchar* edit_dir;
static LspWorkspaceEdit* edit_of(const guint* counts, guint files, gboolean missing) {
    edit_dir = g_dir_make_tmp("code-rename-XXXXXX", NULL);
    g_assert_nonnull(edit_dir);
    LspWorkspaceEdit* e = g_new0(LspWorkspaceEdit, 1);
    e->files = g_ptr_array_new_with_free_func((GDestroyNotify)lsp_file_edits_free);
    for (guint i = 0; i < files; i++) {
        LspFileEdits* fe = g_new0(LspFileEdits, 1);
        fe->path = g_strdup_printf("%s/f%u.c", edit_dir, i);
        if (!(missing && i == files - 1)) g_assert_true(g_file_set_contents(fe->path, "count count\n", -1, NULL));
        fe->edits = g_ptr_array_new_with_free_func((GDestroyNotify)lsp_text_edit_free);
        for (guint k = 0; k < counts[i]; k++) {
            LspTextEdit* te = g_new0(LspTextEdit, 1);
            te->start_col = (gint)k * 6;
            te->end_col = (gint)k * 6 + 5;
            te->new_text = g_strdup("n");
            g_ptr_array_add(fe->edits, te);
        }
        g_ptr_array_add(e->files, fe);
    }
    return e;
}

/* File i of the last edit_of() */
static gchar* edited(guint i) {
    gchar* path = g_strdup_printf("%s/f%u.c", edit_dir, i);
    gchar* text = NULL;
    if (!g_file_get_contents(path, &text, NULL, NULL)) text = NULL;
    g_unlink(path);
    g_free(path);
    return text;
}

static void edit_dir_free(void) {
    g_rmdir(edit_dir);
    g_clear_pointer(&edit_dir, g_free);
}

/* Until the edits written on disk are reported */
static void wait_message(void) {
    gint64 end = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    while (strstr(log_->str, "message") == NULL && g_get_monotonic_time() < end) spin(10);
}

static const gchar* C_TEXT = "int count(void);\nint total = count();\n";

static void test_refusals(void) {
    if (no_display()) return;
    World w = world_new("notes.txt", C_TEXT, 0, 5);
    code_rename_start(w.app, w.tab, on_message);
    g_assert_cmpstr(log_->str, ==, "message notes.txt: No code navigation for this file type;");
    world_free(&w);

    w = world_new("main.c", C_TEXT, 0, 5);
    supports = FALSE;
    code_rename_start(w.app, w.tab, on_message);
    g_assert_cmpstr(log_->str, ==, "message main.c: Rename requires a running language server;");
    world_free(&w);

    w = world_new("main.c", "int x;\n\n", 1, 0);
    code_rename_start(w.app, w.tab, on_message);
    g_assert_cmpstr(log_->str, ==, "message main.c: No symbol at the cursor;");
    g_assert_null(dialog_of(&w));
    world_free(&w);
}

static void test_rename(void) {
    if (no_display()) return;
    World w = world_new("main.c", C_TEXT, 1, 15);
    code_rename_start(w.app, w.tab, on_message);
    spin(20);
    /* No prepare: the word under the cursor, selected */
    GtkWidget* d = dialog_of(&w);
    g_assert_nonnull(d);
    g_assert_cmpstr(entry_text(&w), ==, "count");
    gint a = 0, b = 0;
    g_assert_true(gtk_editable_get_selection_bounds(GTK_EDITABLE(find_type(d, GTK_TYPE_ENTRY)), &a, &b));
    g_assert_cmpint(a, ==, 0);
    g_assert_cmpint(b, ==, 5);
    submit(&w, "  tally ");
    g_assert_null(dialog_of(&w));
    g_assert_cmpstr(log_->str, ==, "prepare 1:15;rename 1:15 to 'tally';");
    g_string_truncate(log_, 0);
    LspWorkspaceEdit* e = edit_of((const guint[]){2, 1}, 2, FALSE);
    rename_func(w.app, w.tab, e, rename_data);
    lsp_workspace_edit_free(e);
    wait_message();
    gchar* f0 = edited(0);
    gchar* f1 = edited(1);
    g_assert_cmpstr(f0, ==, "n n\n");
    g_assert_cmpstr(f1, ==, "n count\n");
    g_free(f0);
    g_free(f1);
    edit_dir_free();
    const gchar* summary = "Renamed “count” to “tally” (3 edits in 2 files)";
    gchar* want = g_strdup_printf("message main.c: %s;files changed;", summary);
    g_assert_cmpstr(log_->str, ==, want);
    g_free(want);
    g_assert_cmpstr(app_notice_get(w.app, NULL, NULL), ==, summary);

    /* Some failed */
    g_string_truncate(log_, 0);
    code_rename_start(w.app, w.tab, NULL);
    spin(20);
    submit(&w, "t");
    e = edit_of((const guint[]){1, 1}, 2, TRUE);
    rename_func(w.app, w.tab, e, rename_data);
    lsp_workspace_edit_free(e);
    gint64 end = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    while (strstr(app_notice_get(w.app, NULL, NULL) != NULL ? app_notice_get(w.app, NULL, NULL) : "", "“t”") == NULL &&
           g_get_monotonic_time() < end) {
        spin(10);
    }
    f0 = edited(0);
    g_assert_cmpstr(f0, ==, "n count\n");
    g_free(f0);
    f1 = edited(1);
    g_assert_null(f1);
    edit_dir_free();
    g_assert_cmpstr(app_notice_get(w.app, NULL, NULL), ==, "Renamed “count” to “t” (1 edit in 1 file; 1 failed)");
    world_free(&w);
}

static void test_prepare(void) {
    if (no_display()) return;
    World w = world_new("main.c", C_TEXT, 1, 15);
    prepare_on = TRUE;
    code_rename_start(w.app, w.tab, on_message);
    g_assert_null(dialog_of(&w));
    /* Not renamable here */
    prepare_func(w.app, w.tab, FALSE, NULL, -1, -1, -1, -1, prepare_data);
    g_assert_null(dialog_of(&w));
    g_assert_cmpstr(log_->str, ==, "prepare 1:15;message main.c: Cannot rename the symbol at the cursor;");
    /* The server's placeholder */
    code_rename_start(w.app, w.tab, on_message);
    prepare_func(w.app, w.tab, TRUE, "Counter", 1, 12, 1, 17, prepare_data);
    spin(20);
    g_assert_cmpstr(entry_text(&w), ==, "Counter");
    app_dialog_dismiss_top(GTK_WINDOW(w.win));
    spin(20);
    /* An empty placeholder: the range on one line */
    code_rename_start(w.app, w.tab, on_message);
    prepare_func(w.app, w.tab, TRUE, "", 1, 4, 1, 9, prepare_data);
    spin(20);
    g_assert_cmpstr(entry_text(&w), ==, "total");
    app_dialog_dismiss_top(GTK_WINDOW(w.win));
    spin(20);
    /* A range over two lines: the word stays */
    code_rename_start(w.app, w.tab, on_message);
    prepare_func(w.app, w.tab, TRUE, NULL, 0, 2, 1, 9, prepare_data);
    spin(20);
    g_assert_cmpstr(entry_text(&w), ==, "count");
    /* The same name, or nothing: closed, no request */
    g_string_truncate(log_, 0);
    submit(&w, " count ");
    g_assert_null(dialog_of(&w));
    code_rename_start(w.app, w.tab, on_message);
    prepare_func(w.app, w.tab, TRUE, NULL, -1, -1, -1, -1, prepare_data);
    spin(20);
    submit(&w, "   ");
    g_assert_null(dialog_of(&w));
    g_assert_cmpstr(log_->str, ==, "prepare 1:15;");
    world_free(&w);
}

static void test_no_edits(void) {
    if (no_display()) return;
    World w = world_new("main.c", C_TEXT, 0, 5);
    code_rename_start(w.app, w.tab, on_message);
    spin(20);
    submit(&w, "number");
    g_string_truncate(log_, 0);
    LspWorkspaceEdit* e = edit_of(NULL, 0, FALSE);
    edit_dir_free();
    rename_func(w.app, w.tab, e, rename_data);
    lsp_workspace_edit_free(e);
    g_assert_cmpstr(log_->str, ==, "message main.c: No rename edits returned by language server;");
    g_assert_null(app_notice_get(w.app, NULL, NULL));
    world_free(&w);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    log_ = g_string_new(NULL);
    g_test_add_func("/code_rename/refusals", test_refusals);
    g_test_add_func("/code_rename/rename", test_rename);
    g_test_add_func("/code_rename/prepare", test_prepare);
    g_test_add_func("/code_rename/no_edits", test_no_edits);
    return g_test_run();
}
