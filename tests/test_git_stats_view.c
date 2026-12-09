/* Unit tests of git_stats_view (rust/lookin/src/git/git_stats_view.rs):
 * the history read on a worker thread when the view is on screen (the
 * summary, the sections, the authors with their share and months, the
 * last line of the authors past twenty, the three charts drawing), an
 * empty repository, a folder that is no repository, nothing read while
 * hidden, a reload, NULL calls. Needs a display and git: skipped
 * without. */
#include "git/git_stats_view.h"
#include "git_view_test.h"

static void test_view(void) {
    if (no_display() || gv_no_git()) return;
    gchar* root = gv_repo("repo");
    gv_commit(root, "a.c", "int a;\n", "One");
    gv_commit(root, "a.c", "int b;\n", "Two");
    gchar* empty = gv_repo("empty");
    gchar* none = g_build_filename(gv_tmp, "none", NULL);
    g_mkdir_with_parents(none, 0755);
    AppData app = {0};
    GitStatsView* v = git_stats_view_new(&app);
    GtkWidget* w = git_stats_view_widget(v);
    gtk_widget_set_size_request(w, 700, 500);
    GtkWidget* win = display_test_window(w);
    g_assert_true(gv_has_label(w, "|The Last Twelve Months|"));
    g_assert_true(gv_has_label(w, "|By Day of the Week and Hour (Author's Time)|"));
    g_assert_true(gv_has_label(w, "|By Month|"));
    g_assert_true(gv_has_label(w, "|Authors|"));
    g_assert_true(gv_has_label(w, "|Languages|"));

    git_stats_view_set_root(v, root, FALSE);
    g_assert_true(gv_wait_label(w, "2 commits by 1 author, from "));
    g_assert_true(gv_has_label(w, "|Ann Lee|2|100 %|"));
    g_assert_true(gv_wait_label(w, " at HEAD")); /* the languages too */

    /* Many authors: twenty listed, then a line for the rest */
    for (gint i = 0; i < 22; i++) {
        gchar* who = g_strdup_printf("--author=Author %02d <a%d@example.com>", i, i);
        GV_GIT(root, "commit", "-q", "--allow-empty", who, "-m", "Empty");
        g_free(who);
    }
    git_stats_view_set_root(v, root, FALSE);
    gv_spin(200);
    g_assert_false(gv_has_label(w, "24 commits"));
    git_stats_view_set_root(v, root, TRUE);
    g_assert_true(gv_wait_label(w, "24 commits by 23 authors, from "));
    g_assert_true(gv_has_label(w, "|and 3 more authors|"));
    g_assert_true(gv_has_label(w, "|Ann Lee|2|8 %|"));

    for (gint i = 0; i < 3; i++) {
        GtkWidget* chart = gv_nth(w, GTK_TYPE_DRAWING_AREA, i);
        g_assert_nonnull(chart);
        cairo_surface_t* s = display_test_render(chart);
        g_assert_cmpint(display_test_painted(s), >, 0);
        cairo_surface_destroy(s);
    }

    git_stats_view_set_root(v, empty, FALSE);
    g_assert_true(gv_wait_label(w, "No commits in this repository."));
    gv_spin(100);
    g_assert_false(gv_has_label(w, "0 commits by"));
    g_assert_false(gv_has_label(w, "Ann Lee"));
    git_stats_view_set_root(v, none, FALSE);
    g_assert_true(gv_wait_label(w, "The history of this repository cannot be read."));

    /* Hidden: nothing read until shown */
    gtk_widget_set_visible(w, FALSE);
    git_stats_view_set_root(v, root, FALSE);
    gv_spin(300);
    g_assert_false(gv_has_label(w, "24 commits"));
    gtk_widget_set_visible(w, TRUE);
    g_assert_true(gv_wait_label(w, "24 commits by 23 authors"));

    git_stats_view_cancel(v);
    git_stats_view_set_root(NULL, root, TRUE);
    git_stats_view_cancel(NULL);
    g_assert_null(git_stats_view_widget(NULL));
    gtk_window_destroy(GTK_WINDOW(win));
    gv_spin(50);
    g_free(none);
    g_free(empty);
    g_free(root);
    gv_done();
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/git_stats_view/view", test_view);
    return g_test_run();
}
