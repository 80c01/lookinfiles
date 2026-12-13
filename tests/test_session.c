/* Unit tests of session (rust/lookin/src/workspace/session.rs) on the real
 * session_store, layout_store, editor and editor_session modules;
 * workspace.c (C) replaced (TEST_WRAP_test_session): workspace_switch()
 * makes the workspace current, workspace_add() adds one,
 * workspace_restore_state() records its arguments and gives the workspace
 * its folder. Saving at quit (workspaces without a folder skipped, the
 * current one, the selection of the files view only, an unknown machine
 * dropped, expanded folders sorted, the panels; a failure printed), a
 * workspace saved on its own (out of range, no folder), opened in a new
 * workspace (missing, garbage, folder gone, all in use, the panels never
 * all hidden), the session restored (folders gone skipped, the current one
 * shown, the explorer focused), NULL calls. Needs a display: skipped
 * without. */
#include "workspace/session.h"
#include "core/app_events.h"
#include "editor/editor.h"
#include "widgets/dialog.h"
#include "workspace/session_store.h"
#include "display_test.h"
#include <glib/gstdio.h>

static AppData* app;
static GtkWidget* win;
static gchar* dir;
static GString* calls;
static gint changed;

static void init_workspace(VirtualLayout* ws) {
    ws->files_vis = TRUE;
    ws->preview_vis = TRUE;
    ws->right_frac = 0.7;
    ws->editor_frac = 0.5;
    ws->expanded_paths = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, NULL);
}

void __wrap_workspace_switch(AppData* a, gint idx);
void __wrap_workspace_switch(AppData* a, gint idx) {
    g_assert_true(a == app);
    g_string_append_printf(calls, "switch %d;", idx);
    app->current_ws = idx;
}

void __wrap_workspace_add(AppData* a);
void __wrap_workspace_add(AppData* a) {
    g_assert_true(a == app);
    g_string_append(calls, "add;");
    init_workspace(&app->workspaces[app->num_workspaces]);
    app->current_ws = app->num_workspaces++;
}

void __wrap_workspace_restore_state(AppData* a, gint idx, const gchar* d, const gchar* const* expanded,
                                    const gchar* selected, gboolean show_hidden, gint sort_mode, gint view);
void __wrap_workspace_restore_state(AppData* a, gint idx, const gchar* d, const gchar* const* expanded,
                                    const gchar* selected, gboolean show_hidden, gint sort_mode, gint view) {
    g_assert_true(a == app);
    gchar* base = g_path_get_basename(d);
    gchar* sel = selected != NULL ? g_path_get_basename(selected) : g_strdup("-");
    g_string_append_printf(calls, "restore %d %s %u %s %d %d %d;", idx, base,
                           expanded != NULL ? g_strv_length((gchar**)expanded) : 0, sel, show_hidden, sort_mode, view);
    g_free(sel);
    g_free(base);
    g_free(app->workspaces[idx].base_dir);
    app->workspaces[idx].base_dir = g_strdup(d);
}

static void on_changed(AppData* a) {
    (void)a;
    changed++;
}

static gchar* path_in(const gchar* rel) {
    return g_build_filename(dir, rel, NULL);
}

static void setup(gint n) {
    app = g_new0(AppData, 1);
    app->num_workspaces = n;
    app->text_view = gtk_text_view_new();
    app->buffer = g_object_ref(gtk_text_view_get_buffer(GTK_TEXT_VIEW(app->text_view)));
    app->notebook = gtk_notebook_new();
    app->left_vbox = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    app->tree_view = gtk_button_new_with_label("tree");
    gtk_box_append(GTK_BOX(app->left_vbox), app->tree_view);
    GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    gtk_box_append(GTK_BOX(box), app->left_vbox);
    gtk_box_append(GTK_BOX(box), app->notebook);
    gtk_box_append(GTK_BOX(box), app->text_view);
    win = display_test_window(app_dialog_window_overlay_new(box));
    app->window = GTK_WINDOW(win);
    for (gint i = 0; i < n; i++) init_workspace(&app->workspaces[i]);
    app_events_subscribe(app, APP_EVENT_LAYOUT_CHANGED, on_changed);
    g_string_truncate(calls, 0);
    changed = 0;
    gchar* p = session_default_path();
    g_unlink(p);
    g_free(p);
}

static void teardown(void) {
    gtk_window_destroy(GTK_WINDOW(win));
    app_events_free(app);
    g_object_unref(app->buffer);
}

static gchar* session_text(void) {
    gchar* p = session_default_path();
    gchar* text = NULL;
    if (!g_file_get_contents(p, &text, NULL, NULL)) text = NULL;
    g_free(p);
    return text;
}

static GString* printed;
static void on_print(const gchar* text) {
    g_string_append(printed, text);
}

static void test_save_now(void) {
    if (no_display()) return;
    session_save_now(NULL);
    setup(3);
    /* Nothing to save: no file */
    session_save_now(app);
    g_assert_null(session_text());
    g_assert_cmpint(changed, ==, 1);
    VirtualLayout* a = &app->workspaces[0];
    a->base_dir = path_in("a");
    g_hash_table_add(a->expanded_paths, path_in("a/z"));
    g_hash_table_add(a->expanded_paths, path_in("a/b"));
    a->selected_path = path_in("a/one.txt");
    a->show_hidden = TRUE;
    a->sort_mode = 2;
    a->remote_id = g_strdup("nowhere"); /* no such machine: dropped */
    a->files_vis = FALSE;
    a->right_orient = GTK_ORIENTATION_VERTICAL;
    a->main_frac = 0.25;
    VirtualLayout* b = &app->workspaces[2];
    b->base_dir = path_in("b");
    b->selected_path = path_in("b/two.c");
    b->sidebar_view = 1; /* bookmarks: no selection kept */
    app->current_ws = 2;
    session_save_now(app);
    gchar* text = session_text();
    g_assert_nonnull(text);
    g_assert_nonnull(strstr(text, "workspaces=2\n"));
    g_assert_nonnull(strstr(text, "current=2\n"));
    gchar* expanded = g_strdup_printf("expanded=%s/a/b;%s/a/z;\n", dir, dir);
    g_assert_nonnull(strstr(text, expanded));
    g_free(expanded);
    g_assert_nonnull(strstr(text, "one.txt"));
    g_assert_null(strstr(text, "two.c"));
    g_assert_null(strstr(text, "nowhere"));
    g_assert_nonnull(strstr(text, "hidden=true\n"));
    g_assert_nonnull(strstr(text, "sort=2\n"));
    g_assert_nonnull(strstr(text, "view=1\n"));
    g_assert_nonnull(strstr(text, "Explorer=false\n"));
    /* Stacked in the first workspace's group only */
    const gchar* second = strstr(text, "[Workspace 2]");
    const gchar* below = strstr(text, "TerminalBelow=true\n");
    g_assert_nonnull(second);
    g_assert_true(below != NULL && below < second);
    g_assert_null(strstr(second, "TerminalBelow=true\n"));
    g_assert_nonnull(strstr(text, "ExplorerWidth=0.25"));
    g_free(text);
    /* The current workspace without a folder: the first saved one */
    app->current_ws = 1;
    session_save_now(app);
    text = session_text();
    g_assert_nonnull(strstr(text, "current=1\n"));
    g_free(text);
    /* Not written: said */
    gchar* p = session_default_path();
    g_unlink(p);
    g_mkdir(p, 0700);
    printed = g_string_new(NULL);
    GPrintFunc old = g_set_printerr_handler(on_print);
    session_save_now(app);
    g_set_printerr_handler(old);
    g_assert_true(g_str_has_prefix(printed->str, "[ Could not save the session to "));
    g_assert_true(g_str_has_suffix(printed->str, " ]\n"));
    g_string_free(printed, TRUE);
    g_rmdir(p);
    g_free(p);
    /* No workspace at all */
    app->num_workspaces = 0;
    changed = 0;
    session_save_now(app);
    g_assert_cmpint(changed, ==, 0);
    app->num_workspaces = 3;
    teardown();
}

static void test_save_workspace(void) {
    if (no_display()) return;
    setup(2);
    gchar* out = path_in("saved.ini");
    GError* err = NULL;
    g_assert_false(session_save_workspace(NULL, 0, out, &err));
    g_assert_false(session_save_workspace(app, -1, out, &err));
    g_assert_false(session_save_workspace(app, 2, out, &err));
    g_assert_false(session_save_workspace(app, 0, NULL, &err));
    g_assert_null(err);
    g_assert_cmpint(changed, ==, 0);
    g_assert_false(session_save_workspace(app, 1, out, &err));
    g_assert_error(err, G_IO_ERROR, G_IO_ERROR_NOT_FOUND);
    g_assert_cmpstr(err->message, ==, "This workspace has no folder");
    g_clear_error(&err);
    g_assert_false(session_save_workspace(app, 1, out, NULL));
    app->workspaces[1].base_dir = path_in("b");
    g_assert_true(session_save_workspace(app, 1, out, &err));
    g_assert_null(err);
    g_assert_cmpint(changed, ==, 3);
    gchar* text = NULL;
    g_assert_true(g_file_get_contents(out, &text, NULL, NULL));
    g_assert_nonnull(strstr(text, "workspaces=1\n"));
    g_assert_nonnull(strstr(text, "/b\n"));
    g_free(text);
    g_unlink(out);
    g_free(out);
    teardown();
}

static void write_file(const gchar* rel, const gchar* fmt) {
    gchar* p = path_in(rel);
    gchar* text = g_strdup_printf(fmt, dir, dir, dir);
    g_file_set_contents(p, text, -1, NULL);
    g_free(text);
    g_free(p);
}

static void test_open_workspace(void) {
    if (no_display()) return;
    setup(1);
    app->workspaces[0].base_dir = path_in("a");
    gchar* missing = path_in("missing.ini");
    GError* err = NULL;
    g_assert_false(session_open_workspace(NULL, missing, &err));
    g_assert_false(session_open_workspace(app, NULL, &err));
    g_assert_null(err);
    g_assert_false(session_open_workspace(app, missing, &err));
    g_assert_error(err, G_IO_ERROR, G_IO_ERROR_NOT_FOUND);
    g_assert_cmpstr(err->message, ==, "The saved workspace is missing or unreadable");
    g_clear_error(&err);
    write_file("garbage.ini", "not a [key file");
    gchar* garbage = path_in("garbage.ini");
    g_assert_false(session_open_workspace(app, garbage, NULL));
    g_free(garbage);
    write_file("gone.ini", "[Session]\nworkspaces=1\n\n[Workspace 1]\ndir=%s/gone\n");
    gchar* gone = path_in("gone.ini");
    g_assert_false(session_open_workspace(app, gone, &err));
    g_assert_error(err, G_IO_ERROR, G_IO_ERROR_NOT_FOUND);
    gchar* want = g_strdup_printf("Folder not found: %s/gone", dir);
    g_assert_cmpstr(err->message, ==, want);
    g_free(want);
    g_clear_error(&err);
    g_free(gone);
    g_assert_cmpstr(calls->str, ==, "");
    /* Everything hidden in the file: the preview shown */
    write_file("ok.ini", "[Session]\nworkspaces=1\n\n[Workspace 1]\ndir=%s/b\nselected=%s/b/two.c\nexpanded=%s/b/x;\n"
                         "hidden=true\nsort=3\nview=2\nExplorer=false\nPreview=false\nTerminal=false\n"
                         "EditorPanel=false\nPreviewShare=0.4\n");
    gchar* ok = path_in("ok.ini");
    g_assert_true(session_open_workspace(app, ok, &err));
    g_assert_null(err);
    g_assert_cmpstr(calls->str, ==, "add;restore 1 b 1 two.c 1 3 2;switch 1;");
    g_assert_cmpint(app->num_workspaces, ==, 2);
    VirtualLayout* ws = &app->workspaces[1];
    g_assert_false(ws->files_vis);
    g_assert_true(ws->preview_vis);
    g_assert_cmpfloat_with_epsilon(ws->right_frac, 0.4, 1e-9);
    g_assert_cmpint(ws->right_orient, ==, GTK_ORIENTATION_HORIZONTAL);
    /* A missing selection is not given */
    write_file("nosel.ini", "[Session]\nworkspaces=1\n\n[Workspace 1]\ndir=%s/a\nselected=%s/a/none\n");
    gchar* nosel = path_in("nosel.ini");
    g_string_truncate(calls, 0);
    g_assert_true(session_open_workspace(app, nosel, NULL));
    g_assert_cmpstr(calls->str, ==, "add;restore 2 a 0 - 0 0 0;");
    /* A machine unknown: added, not restored */
    write_file("remote.ini", "[Session]\nworkspaces=1\n\n[Workspace 1]\ndir=/remote/x\nremote=m1\n");
    gchar* remote = path_in("remote.ini");
    g_string_truncate(calls, 0);
    g_assert_false(session_open_workspace(app, remote, &err));
    g_assert_null(err);
    g_assert_cmpstr(calls->str, ==, "add;");
    g_free(remote);
    /* All in use */
    app->num_workspaces = MAX_VIRTUAL_LAYOUTS;
    g_string_truncate(calls, 0);
    g_assert_false(session_open_workspace(app, ok, &err));
    g_assert_error(err, G_IO_ERROR, G_IO_ERROR_FAILED);
    want = g_strdup_printf("All %d workspaces are in use", MAX_VIRTUAL_LAYOUTS);
    g_assert_cmpstr(err->message, ==, want);
    g_free(want);
    g_clear_error(&err);
    g_assert_cmpstr(calls->str, ==, "");
    g_free(nosel);
    g_free(ok);
    g_free(missing);
    teardown();
}

static void write_session(const gchar* fmt) {
    gchar* p = session_default_path();
    gchar* d = g_path_get_dirname(p);
    g_mkdir_with_parents(d, 0700);
    gchar* text = g_strdup_printf(fmt, dir, dir, dir);
    g_file_set_contents(p, text, -1, NULL);
    g_free(text);
    g_free(d);
    g_free(p);
}

static void test_restore(void) {
    if (no_display()) return;
    g_assert_false(session_restore(NULL));
    setup(1);
    g_assert_false(session_restore(app));
    write_session("[Session]\nworkspaces=1\n\n[Workspace 1]\ndir=%s/gone\n");
    g_assert_false(session_restore(app));
    g_assert_cmpstr(calls->str, ==, "");
    /* The gone one skipped, the third current */
    write_session("[Session]\nworkspaces=3\ncurrent=3\n\n[Workspace 1]\ndir=%s/a\n\n[Workspace 2]\ndir=%s/gone\n\n"
                  "[Workspace 3]\ndir=%s/b\n");
    g_assert_true(session_restore(app));
    g_assert_cmpstr(calls->str, ==, "restore 0 a 0 - 0 0 0;add;restore 1 b 0 - 0 0 0;");
    g_assert_cmpint(app->num_workspaces, ==, 2);
    g_assert_cmpint(app->current_ws, ==, 1);
    g_assert_true(gtk_window_get_focus(GTK_WINDOW(win)) == app->tree_view);
    teardown();
    /* The first current: shown again; the explorer hidden keeps the focus */
    setup(1);
    write_session("[Session]\nworkspaces=2\ncurrent=1\n\n[Workspace 1]\ndir=%s/a\n\n[Workspace 2]\ndir=%s/b\n");
    gtk_widget_set_visible(app->left_vbox, FALSE);
    gtk_widget_grab_focus(app->text_view);
    g_assert_true(session_restore(app));
    g_assert_cmpstr(calls->str, ==, "restore 0 a 0 - 0 0 0;add;restore 1 b 0 - 0 0 0;switch 0;");
    g_assert_cmpint(app->current_ws, ==, 0);
    g_assert_true(gtk_window_get_focus(GTK_WINDOW(win)) == app->text_view);
    teardown();
    /* A machine unknown counts as shown */
    setup(1);
    write_session("[Session]\nworkspaces=2\ncurrent=2\n\n[Workspace 1]\ndir=/remote/x\nremote=m1\n\n[Workspace 2]\n"
                  "dir=%s/b\n");
    gtk_widget_set_visible(app->left_vbox, FALSE); /* the current one shown: the focus stays */
    gtk_widget_grab_focus(app->text_view);
    g_assert_true(session_restore(app));
    g_assert_cmpstr(calls->str, ==, "add;restore 1 b 0 - 0 0 0;");
    g_assert_true(gtk_window_get_focus(GTK_WINDOW(win)) == app->text_view);
    teardown();
    /* At most MAX_VIRTUAL_LAYOUTS */
    setup(1);
    GString* t = g_string_new("[Session]\nworkspaces=10\n");
    for (gint i = 1; i <= 10; i++) g_string_append_printf(t, "\n[Workspace %d]\ndir=%%1$s/a\n", i);
    write_session(t->str);
    g_string_free(t, TRUE);
    g_assert_true(session_restore(app));
    g_assert_cmpint(app->num_workspaces, ==, MAX_VIRTUAL_LAYOUTS);
    teardown();
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    dir = g_dir_make_tmp("test-session-XXXXXX", NULL);
    g_setenv("XDG_CONFIG_HOME", dir, TRUE);
    static const gchar* const MK[] = {"a", "b"};
    for (guint i = 0; i < G_N_ELEMENTS(MK); i++) {
        gchar* p = path_in(MK[i]);
        g_mkdir(p, 0700);
        g_free(p);
    }
    write_file("b/two.c", "text\n");
    calls = g_string_new(NULL);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/session/save_now", test_save_now);
    g_test_add_func("/session/save_workspace", test_save_workspace);
    g_test_add_func("/session/open_workspace", test_open_workspace);
    g_test_add_func("/session/restore", test_restore);
    int rc = g_test_run();
    gchar* cmd = g_strdup_printf("rm -rf '%s'", dir);
    if (system(cmd) != 0) rc = 1;
    g_free(cmd);
    g_free(dir);
    return rc;
}
