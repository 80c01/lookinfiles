/* Unit tests of git_history (rust/lookin/src/git/git_history.rs): the
 * commits read on a worker thread when the view is on screen (the count,
 * the newest selected with its header and diff), the next page read at
 * the end of the list, the filter, a path filter with its chip, All
 * Branches (the a key), Ctrl+C copying the hash, an empty repository, a
 * folder that is no repository, NULL calls. Needs a display and git:
 * skipped without. */
#include "git/git_history.h"
#include "core/app_events.h"
#include "git_view_test.h"

/* A key to the key controllers of w in their order, until one handles it */
static gboolean key(GtkWidget* w, guint keyval, GdkModifierType mods) {
    GListModel* ctrls = gtk_widget_observe_controllers(w);
    gboolean handled = FALSE;
    for (guint i = 0; i < g_list_model_get_n_items(ctrls) && !handled; i++) {
        GtkEventController* c = g_list_model_get_item(ctrls, i);
        if (GTK_IS_EVENT_CONTROLLER_KEY(c)) g_signal_emit_by_name(c, "key-pressed", keyval, 0, mods, &handled);
        g_object_unref(c);
    }
    g_object_unref(ctrls);
    return handled;
}

static void filter(GtkWidget* w, const gchar* text) {
    GtkWidget* entry = gv_nth(w, GTK_TYPE_SEARCH_ENTRY, 0);
    gtk_editable_set_text(GTK_EDITABLE(entry), text);
    g_signal_emit_by_name(entry, "search-changed");
}

static void test_view(void) {
    if (no_display() || gv_no_git()) return;
    gchar* root = gv_repo("repo");
    gv_commit(root, "a.txt", "one\n", "Add a");
    gv_commit(root, "b.txt", "two\n", "Add b");
    GV_GIT(root, "tag", "v1");
    GV_GIT(root, "checkout", "-q", "-b", "side");
    gv_commit(root, "c.txt", "three\n", "On the side");
    GV_GIT(root, "checkout", "-q", "main");
    for (gint i = 0; i < 120; i++) GV_GIT(root, "commit", "-q", "--allow-empty", "-m", "Filler");
    gchar* empty = gv_repo("empty");
    gchar* none = g_build_filename(gv_tmp, "none", NULL);
    g_mkdir_with_parents(none, 0755);

    AppData app = {0};
    GitHistory* h = git_history_new(&app);
    GtkWidget* w = git_history_widget(h);
    gtk_widget_set_size_request(w, 900, 600);
    GtkWidget* win = display_test_window(w);
    app.window = GTK_WINDOW(win);
    GtkWidget* cv = gv_nth(w, GTK_TYPE_COLUMN_VIEW, 0);
    GtkSingleSelection* sel = GTK_SINGLE_SELECTION(gtk_column_view_get_model(GTK_COLUMN_VIEW(cv)));
    g_assert_true(gv_has_label(w, "Select a commit to view diff"));

    git_history_set_root(h, root, FALSE);
    g_assert_true(gv_wait_label(w, "|The last 100 commits|"));
    g_assert_cmpuint(gtk_single_selection_get_selected(sel), ==, 0);
    g_assert_true(gv_wait_label(w, "] Filler  •  Ann Lee  ("));

    /* The last commit listed selected: the next page */
    gtk_single_selection_set_selected(sel, 99);
    g_assert_true(gv_wait_label(w, "|122 commits|"));
    g_assert_cmpuint(g_list_model_get_n_items(G_LIST_MODEL(sel)), ==, 122);

    /* Ctrl+C copies the hash of the commit selected */
    gtk_single_selection_set_selected(sel, 121);
    g_assert_true(key(cv, GDK_KEY_c, GDK_CONTROL_MASK));
    gboolean undo = FALSE;
    g_assert_true(g_str_has_prefix(app_notice_get(&app, &undo, NULL), "Copied “"));
    g_assert_true(gv_wait_label(w, "] Add a  •  Ann Lee"));

    /* All Branches with a (not in the filter) */
    gtk_widget_grab_focus(cv);
    g_assert_true(key(w, GDK_KEY_a, 0));
    GtkWidget* all = gv_nth(w, GTK_TYPE_TOGGLE_BUTTON, 0);
    g_assert_true(gtk_toggle_button_get_active(GTK_TOGGLE_BUTTON(all)));
    g_assert_true(gv_wait_label(w, "|The last 100 commits|"));
    gtk_single_selection_set_selected(sel, 99); /* read again: the next page, with the side branch */
    g_assert_true(gv_wait_label(w, "|123 commits|"));
    g_assert_false(key(w, GDK_KEY_a, GDK_SHIFT_MASK));

    filter(w, "add");
    g_assert_true(gv_wait_label(w, "|2 matching commits|"));
    filter(w, "nothing-matches-this");
    g_assert_true(gv_wait_label(w, "|No commit matches|"));
    g_assert_true(gv_has_label(w, "No commit matches the filter."));
    filter(w, "");
    g_assert_true(gv_wait_label(w, "|The last 100 commits|"));

    git_history_set_path(h, "b.txt");
    g_assert_true(gv_wait_label(w, "|1 matching commit|"));
    g_assert_true(gv_has_label(w, "|History of|b.txt|"));
    g_signal_emit_by_name(gv_nth(w, GTK_TYPE_BUTTON, 0), "clicked"); /* the chip's cross */
    g_assert_true(gv_wait_label(w, "|The last 100 commits|"));
    g_assert_false(gv_has_label(w, "|History of|"));
    git_history_set_path(h, "missing.txt");
    g_assert_true(gv_wait_label(w, "No commit changed this file."));
    git_history_set_path(h, "");
    g_assert_true(gv_wait_label(w, "|The last 100 commits|"));

    git_history_set_root(h, empty, FALSE);
    g_assert_true(gv_wait_label(w, "No commits in this repository."));
    git_history_set_root(h, none, FALSE);
    g_assert_true(gv_wait_label(w, "The history of this repository cannot be read."));

    /* Hidden: read when shown */
    gtk_widget_set_visible(w, FALSE);
    git_history_set_root(h, root, FALSE);
    gtk_widget_set_visible(w, TRUE);
    g_assert_true(gv_wait_label(w, "|The last 100 commits|"));

    git_history_set_root(h, NULL, FALSE);
    git_history_cancel(h);
    git_history_set_root(NULL, root, TRUE);
    git_history_set_path(NULL, "x");
    git_history_cancel(NULL);
    g_assert_null(git_history_widget(NULL));
    gtk_window_destroy(GTK_WINDOW(win));
    gv_spin(50);
    app_events_free(&app);
    g_free(none);
    g_free(empty);
    g_free(root);
    gv_done();
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/git_history/view", test_view);
    return g_test_run();
}
