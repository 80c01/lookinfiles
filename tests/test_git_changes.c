/* Unit tests of git_changes (rust/lookin/src/git/git_changes.rs): the changes
 * read on a worker thread when the view is on screen (groups, status letters,
 * folders, lines added and removed, the count told), the patch of the file
 * selected, s / u staging and unstaging (the written callback and the
 * events), nothing to do said, a group gone and back folded (as the C does),
 * Enter folding a group and asking for a preview, Left going to the group, a
 * clean work tree, the count alone while hidden, NULL calls. Needs a display
 * and git: skipped without. */
#include "git/git_changes.h"
#include "core/app_events.h"
#include "git_view_test.h"

static guint counted = 12345;
static gint written;
static gint status_changed;
static gchar* preview;

static void on_counted(guint n, gpointer data) {
    g_assert_cmpint(GPOINTER_TO_INT(data), ==, 9);
    counted = n;
}

static void on_written(gpointer data) {
    g_assert_cmpint(GPOINTER_TO_INT(data), ==, 8);
    written++;
}

static void on_status(AppData* app) {
    (void)app;
    status_changed++;
}

static void on_preview(AppData* app) {
    g_free(preview);
    preview = g_strdup(app->preview_request_path);
}

static gboolean key(GtkWidget* list, guint keyval, GdkModifierType mods) {
    GListModel* ctrls = gtk_widget_observe_controllers(list);
    gboolean handled = FALSE;
    gint k = 0;
    for (guint i = 0; i < g_list_model_get_n_items(ctrls); i++) {
        GtkEventController* c = g_list_model_get_item(ctrls, i);
        if (GTK_IS_EVENT_CONTROLLER_KEY(c) && k++ == 1) g_signal_emit_by_name(c, "key-pressed", keyval, 0, mods, &handled);
        g_object_unref(c);
    }
    g_object_unref(ctrls);
    return handled;
}

static void wait_written(gint n) {
    gint64 end = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    while (written < n && g_get_monotonic_time() < end) gv_spin(5);
    g_assert_cmpint(written, ==, n);
}

static void test_view(void) {
    if (no_display() || gv_no_git()) return;
    gchar* root = gv_repo("repo");
    gv_commit(root, "src/a.c", "one\ntwo\n", "First");
    gv_write(root, "src/a.c", "one\nTWO\nthree\n");
    gv_write(root, "new.txt", "n\n");
    gchar* clean = gv_repo("clean");
    gv_commit(clean, "x.txt", "x\n", "Only");

    AppData app = {0};
    app_events_subscribe(&app, APP_EVENT_GIT_STATUS_CHANGED, on_status);
    app_events_subscribe(&app, APP_EVENT_PREVIEW_PATH, on_preview);
    GitChanges* c = git_changes_new(&app, on_counted, GINT_TO_POINTER(9));
    git_changes_set_written(c, on_written, GINT_TO_POINTER(8));
    GtkWidget* w = git_changes_widget(c);
    gtk_widget_set_size_request(w, 700, 700);
    GtkWidget* win = display_test_window(w);
    app.window = GTK_WINDOW(win);
    GtkWidget* list = gv_nth(w, GTK_TYPE_LIST_VIEW, 0);
    GtkSingleSelection* sel = GTK_SINGLE_SELECTION(gtk_list_view_get_model(GTK_LIST_VIEW(list)));

    git_changes_set_root(c, root);
    g_assert_true(gv_wait_label(w, "|Changes (1)|"));
    g_assert_true(gv_has_label(w, "|Untracked (1)|"));
    g_assert_true(gv_has_label(w, "|M|a.c|src|+2|−1|"));
    g_assert_cmpuint(counted, ==, 2);
    g_assert_cmpuint(gtk_single_selection_get_selected(sel), ==, 1); /* the first file */
    g_assert_true(gv_wait_label(w, "src/a.c  •  Changes"));

    /* s stages the file */
    g_assert_true(key(list, GDK_KEY_s, 0));
    wait_written(1);
    g_assert_cmpint(status_changed, ==, 1);
    g_assert_true(gv_wait_label(w, "|Staged (1)|"));
    gchar* st = gv_git_out(root, (const gchar* const[]){"status", "--porcelain", NULL});
    g_assert_cmpstr(st, ==, "M  src/a.c\n?? new.txt\n");
    g_free(st);
    /* Staged again: said */
    gtk_single_selection_set_selected(sel, 1);
    g_assert_true(key(list, GDK_KEY_s, 0));
    g_assert_true(gv_has_label(w, "Already staged"));
    /* u unstages it */
    g_assert_true(key(list, GDK_KEY_u, 0));
    wait_written(2);
    g_assert_true(gv_wait_label(w, "|Changes (1)|"));

    /* The Changes group, gone while staged, comes back folded (as the C
     * does: the removed row's fold is kept); Enter on it unfolds it */
    g_assert_cmpuint(g_list_model_get_n_items(G_LIST_MODEL(sel)), ==, 3);
    g_signal_emit_by_name(list, "activate", 0u);
    g_assert_cmpuint(g_list_model_get_n_items(G_LIST_MODEL(sel)), ==, 4);

    /* Enter on a file: its preview asked */
    g_signal_emit_by_name(list, "activate", 3u);
    g_assert_nonnull(preview);
    g_assert_true(g_str_has_suffix(preview, "new.txt"));
    g_assert_null(app.preview_request_path);
    /* Left on a file: its group selected */
    gtk_single_selection_set_selected(sel, 3);
    g_assert_true(key(list, GDK_KEY_Left, 0));
    g_assert_cmpuint(gtk_single_selection_get_selected(sel), ==, 2);
    /* Enter on a group: folded */
    g_signal_emit_by_name(list, "activate", 0u);
    g_assert_cmpuint(g_list_model_get_n_items(G_LIST_MODEL(sel)), ==, 3);
    g_assert_false(key(list, GDK_KEY_x, 0));

    git_changes_set_root(c, clean);
    g_assert_true(gv_wait_label(w, "Nothing to commit: the work tree is clean"));
    g_assert_cmpuint(counted, ==, 0);

    /* Hidden: the count only */
    gtk_widget_set_visible(w, FALSE);
    git_changes_set_root(c, root);
    gint64 end = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    while (counted != 2 && g_get_monotonic_time() < end) gv_spin(5);
    g_assert_cmpuint(counted, ==, 2);
    gtk_widget_set_visible(w, TRUE);
    g_assert_true(gv_wait_label(w, "|Changes (1)|"));

    git_changes_cancel(c);
    git_changes_set_root(NULL, root);
    git_changes_set_written(NULL, on_written, NULL);
    git_changes_cancel(NULL);
    g_assert_null(git_changes_widget(NULL));
    gtk_window_destroy(GTK_WINDOW(win));
    gv_spin(50);
    app_events_free(&app);
    g_free(preview);
    g_free(clean);
    g_free(root);
    gv_done();
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/git_changes/view", test_view);
    return g_test_run();
}
