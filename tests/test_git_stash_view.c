/* Unit tests of git_stash_view (rust/lookin/src/git/git_stash_view.rs): the
 * stashes and tags read on a worker thread when the view is on screen (two
 * groups, their counts, annotated and lightweight tags), the content of the
 * entry selected, folding (Enter, Left, Right; a read folds the groups again,
 * as the C does), Ctrl+C copying the name with a notice, no stash and no tag,
 * a folder that is no repository, NULL calls. Needs a display and git:
 * skipped without. */
#include "git/git_stash_view.h"
#include "core/app_events.h"
#include "git_view_test.h"

static gboolean key(GtkWidget* list, guint keyval, GdkModifierType mods) {
    GListModel* ctrls = gtk_widget_observe_controllers(list);
    gboolean handled = FALSE;
    gint k = 0;
    for (guint i = 0; i < g_list_model_get_n_items(ctrls); i++) {
        GtkEventController* c = g_list_model_get_item(ctrls, i);
        if (GTK_IS_EVENT_CONTROLLER_KEY(c) && k++ == 1) { /* after focus_route's */
            g_signal_emit_by_name(c, "key-pressed", keyval, 0, mods, &handled);
        }
        g_object_unref(c);
    }
    g_object_unref(ctrls);
    return handled;
}

static void test_view(void) {
    if (no_display() || gv_no_git()) return;
    gchar* root = gv_repo("repo");
    gv_commit(root, "a.txt", "one\n", "First");
    GV_GIT(root, "tag", "v1");
    GV_GIT(root, "tag", "-a", "v2", "-m", "Release two");
    gv_write(root, "a.txt", "two\n");
    GV_GIT(root, "stash", "push", "-q", "-m", "Work kept");
    gchar* bare = gv_repo("bare");
    gv_commit(bare, "b.txt", "b\n", "Only");
    gchar* none = g_build_filename(gv_tmp, "none", NULL);
    g_mkdir_with_parents(none, 0755);

    AppData app = {0};
    GitStashView* v = git_stash_view_new(&app);
    GtkWidget* w = git_stash_view_widget(v);
    gtk_widget_set_size_request(w, 700, 600);
    GtkWidget* win = display_test_window(w);
    app.window = GTK_WINDOW(win);
    GtkWidget* list = gv_nth(w, GTK_TYPE_LIST_VIEW, 0);
    GtkSingleSelection* sel = GTK_SINGLE_SELECTION(gtk_list_view_get_model(GTK_LIST_VIEW(list)));

    git_stash_view_set_root(v, root);
    g_assert_true(gv_wait_label(w, "|Stashes (1)|"));
    g_assert_true(gv_has_label(w, "|Tags (2)|"));
    g_assert_true(gv_has_label(w, "|stash@{0}|On main: Work kept|"));
    g_assert_cmpuint(g_list_model_get_n_items(G_LIST_MODEL(sel)), ==, 5);
    /* The first entry selected, its content shown */
    g_assert_cmpuint(gtk_single_selection_get_selected(sel), ==, 1);
    g_assert_true(gv_wait_label(w, "stash@{0}  •  On main: Work kept  ("));
    GtkTextBuffer* buf = gtk_text_view_get_buffer(GTK_TEXT_VIEW(gv_nth(w, GTK_TYPE_TEXT_VIEW, 0)));
    gint64 end = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    while (gtk_text_buffer_get_char_count(buf) == 0 && g_get_monotonic_time() < end) gv_spin(5);
    g_assert_cmpint(gtk_text_buffer_get_char_count(buf), >, 0);

    /* Ctrl+C copies the name */
    g_assert_true(key(list, GDK_KEY_c, GDK_CONTROL_MASK));
    gboolean undo = FALSE;
    g_assert_cmpstr(app_notice_get(&app, &undo, NULL), ==, "Copied “stash@{0}”");
    g_assert_false(key(list, GDK_KEY_x, 0));

    /* Left on an entry: its group; Left again folds it, Right unfolds */
    g_assert_true(key(list, GDK_KEY_Left, 0));
    g_assert_cmpuint(gtk_single_selection_get_selected(sel), ==, 0);
    {
        GtkTextIter a, b;
        gtk_text_buffer_get_bounds(buf, &a, &b);
        gchar* text = gtk_text_buffer_get_text(buf, &a, &b, FALSE);
        g_assert_cmpstr(text, ==, "Enter or a click folds or unfolds the group.");
        g_free(text);
    }
    g_assert_true(key(list, GDK_KEY_Left, 0));
    g_assert_cmpuint(g_list_model_get_n_items(G_LIST_MODEL(sel)), ==, 4);
    g_assert_true(key(list, GDK_KEY_Right, 0));
    g_assert_cmpuint(g_list_model_get_n_items(G_LIST_MODEL(sel)), ==, 5);
    g_signal_emit_by_name(list, "activate", 0u); /* Enter folds */
    g_assert_cmpuint(g_list_model_get_n_items(G_LIST_MODEL(sel)), ==, 4);

    /* Read again: the groups' rows replaced, whose removal GTK notifies as
     * folding: the unfolded Tags group comes back folded (as in the C) */
    gtk_single_selection_set_selected(sel, 3);
    git_stash_view_set_root(v, root);
    gv_spin(300);
    g_assert_cmpuint(g_list_model_get_n_items(G_LIST_MODEL(sel)), ==, 2);
    g_assert_cmpuint(gtk_single_selection_get_selected(sel), ==, 0);

    git_stash_view_set_root(v, bare);
    g_assert_true(gv_wait_label(w, "No stash and no tag in this repository"));
    git_stash_view_set_root(v, none);
    g_assert_true(gv_wait_label(w, "The stashes and tags of this repository cannot be read."));

    git_stash_view_cancel(v);
    git_stash_view_set_root(NULL, root);
    git_stash_view_cancel(NULL);
    g_assert_null(git_stash_view_widget(NULL));
    gtk_window_destroy(GTK_WINDOW(win));
    gv_spin(50);
    app_events_free(&app);
    g_free(none);
    g_free(bare);
    g_free(root);
    gv_done();
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/git_stash_view/view", test_view);
    return g_test_run();
}
