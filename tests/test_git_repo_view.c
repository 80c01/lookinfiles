/* Unit tests of git_repo_view (rust/lookin/src/git/git_repo_view.rs): the
 * identity, remotes (a push URL, a secret masked), branches (head, no
 * upstream) and configuration read on a worker thread when the view is on
 * screen; the filter (words, none matching); the Edit button asking for
 * .git/config (APP_EVENT_EDIT_PATH); an empty repository; a folder that is
 * no repository; NULL calls. Needs a display and git: skipped without. */
#include "git/git_repo_view.h"
#include "core/app_events.h"
#include "git_view_test.h"

static gchar* asked;

static void on_edit(AppData* app) {
    g_free(asked);
    asked = g_strdup(app->edit_request_path);
}

static void filter(GtkWidget* w, const gchar* text) {
    GtkWidget* entry = gv_nth(w, GTK_TYPE_SEARCH_ENTRY, 0);
    gtk_editable_set_text(GTK_EDITABLE(entry), text);
    g_signal_emit_by_name(entry, "search-changed");
}

static void test_view(void) {
    if (no_display() || gv_no_git()) return;
    gchar* root = gv_repo("repo");
    gv_commit(root, "a.txt", "a\n", "First");
    GV_GIT(root, "remote", "add", "origin", "https://user:secret@example.com/r.git");
    GV_GIT(root, "config", "remote.origin.pushurl", "ssh://example.com/push.git");
    GV_GIT(root, "branch", "topic");
    gchar* empty = gv_repo("empty");
    gchar* none = g_build_filename(gv_tmp, "none", NULL);
    g_mkdir_with_parents(none, 0755);

    AppData app = {0};
    app_events_subscribe(&app, APP_EVENT_EDIT_PATH, on_edit);
    GitRepoView* v = git_repo_view_new(&app);
    GtkWidget* w = git_repo_view_widget(v);
    gtk_widget_set_size_request(w, 700, 600);
    GtkWidget* win = display_test_window(w);
    g_assert_true(gv_has_label(w, "|Identity|"));
    g_assert_true(gv_has_label(w, "|Configuration|"));

    git_repo_view_set_root(v, root, FALSE);
    g_assert_true(gv_wait_label(w, "|Name|Ann Lee|(Repository)|"));
    g_assert_true(gv_has_label(w, "|Email|ann@example.com|(Repository)|"));
    g_assert_true(gv_has_label(w, "|origin|"));
    g_assert_false(gv_has_label(w, "secret"));
    g_assert_true(gv_has_label(w, "|ssh://example.com/push.git|push|"));
    g_assert_true(gv_has_label(w, "|main|no upstream|"));
    g_assert_true(gv_has_label(w, "|topic|no upstream|"));
    g_assert_true(gv_has_label(w, "user.name"));

    filter(w, "USER EMAIL");
    g_assert_true(gv_has_label(w, "user.email"));
    g_assert_false(gv_has_label(w, "|user.name|"));
    filter(w, "nothing-matches-this");
    g_assert_true(gv_has_label(w, "No setting matches the filter."));
    filter(w, "  ");
    g_assert_true(gv_has_label(w, "|user.name|"));

    /* Edit .git/config: asked through the event bus */
    GtkWidget* edit = gv_nth(w, GTK_TYPE_BUTTON, 0);
    g_signal_emit_by_name(edit, "clicked");
    g_assert_nonnull(asked);
    g_assert_true(g_str_has_suffix(asked, ".git/config"));
    g_assert_null(app.edit_request_path);
    GtkWidget* global = gv_nth(w, GTK_TYPE_BUTTON, 1);
    g_assert_false(gtk_widget_get_sensitive(global)); /* no global config */

    /* A setting changed: read again on a reload only */
    GV_GIT(root, "config", "user.name", "Bob");
    git_repo_view_set_root(v, root, FALSE);
    gv_spin(200);
    g_assert_true(gv_has_label(w, "|Ann Lee|"));
    git_repo_view_set_root(v, root, TRUE);
    g_assert_true(gv_wait_label(w, "|Name|Bob|"));

    git_repo_view_set_root(v, empty, FALSE);
    g_assert_true(gv_wait_label(w, "No branch yet: nothing is committed."));
    g_assert_true(gv_has_label(w, "No remote: this repository is not pushed anywhere."));
    git_repo_view_set_root(v, none, FALSE);
    g_assert_true(gv_wait_label(w, "This repository cannot be read."));

    git_repo_view_cancel(v);
    git_repo_view_set_root(NULL, root, TRUE);
    git_repo_view_cancel(NULL);
    g_assert_null(git_repo_view_widget(NULL));
    gtk_window_destroy(GTK_WINDOW(win));
    gv_spin(50);
    app_events_free(&app);
    g_free(asked);
    g_free(none);
    g_free(empty);
    g_free(root);
    gv_done();
}

int main(int argc, char** argv) {
    /* No global config of the machine: an empty HOME, before git starts */
    gchar* home = g_dir_make_tmp("git-repo-view-home-XXXXXX", NULL);
    g_setenv("HOME", home, TRUE);
    g_setenv("XDG_CONFIG_HOME", home, TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/git_repo_view/view", test_view);
    gint rc = g_test_run();
    g_rmdir(home);
    g_free(home);
    return rc;
}
