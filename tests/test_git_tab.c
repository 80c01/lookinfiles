/* Unit tests of git_tab (rust/lookin/src/git/git_tab.rs): the tab added to
 * the notebook, shown in a repository and hidden outside one and in the
 * Bookmarks view, the History in front first, the view buttons and the v
 * key, the Changes count on its button, git_tab_show_history() (a file:
 * the History filtered; outside: a notice), the cleanup. Needs a display
 * and git: skipped without. */
#include "git/git_tab.h"
#include "core/app_events.h"
#include "git_view_test.h"

static gboolean page_key(GtkWidget* page, guint keyval, GdkModifierType mods) {
    GListModel* ctrls = gtk_widget_observe_controllers(page);
    gboolean handled = FALSE;
    for (guint i = 0; i < g_list_model_get_n_items(ctrls); i++) {
        GtkEventController* c = g_list_model_get_item(ctrls, i);
        if (GTK_IS_EVENT_CONTROLLER_KEY(c)) g_signal_emit_by_name(c, "key-pressed", keyval, 0, mods, &handled);
        g_object_unref(c);
    }
    g_object_unref(ctrls);
    return handled;
}

static void test_tab(void) {
    if (no_display() || gv_no_git()) return;
    gchar* root = gv_repo("repo");
    gv_commit(root, "src/a.c", "one\n", "First");
    gv_write(root, "src/a.c", "two\n");
    gchar* none = g_build_filename(gv_tmp, "none", NULL);
    g_mkdir_with_parents(none, 0755);

    AppData app = {0};
    g_assert_null(git_tab_page(&app));
    git_tab_init(&app); /* no notebook: nothing */
    g_assert_null(git_tab_page(&app));
    app.notebook = gtk_notebook_new();
    app.base_dir = g_strdup(root);
    GtkWidget* win = display_test_window(app.notebook);
    app.window = GTK_WINDOW(win);
    git_tab_init(&app);
    GtkWidget* page = git_tab_page(&app);
    g_assert_nonnull(page);
    g_assert_cmpint(gtk_notebook_get_n_pages(GTK_NOTEBOOK(app.notebook)), ==, 1);
    g_assert_true(gtk_widget_get_visible(page));
    GtkWidget* stack = gv_nth(page, GTK_TYPE_STACK, 0);
    g_assert_cmpstr(gtk_stack_get_visible_child_name(GTK_STACK(stack)), ==, "history");
    g_assert_true(gv_has_label(gtk_notebook_get_tab_label(GTK_NOTEBOOK(app.notebook), page), "Git"));

    /* The Changes count, once the view read them */
    GtkWidget* changes = gv_nth(page, GTK_TYPE_TOGGLE_BUTTON, 0);
    gtk_toggle_button_set_active(GTK_TOGGLE_BUTTON(changes), TRUE);
    g_assert_cmpstr(gtk_stack_get_visible_child_name(GTK_STACK(stack)), ==, "changes");
    gint64 end = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    while (g_strcmp0(gtk_button_get_label(GTK_BUTTON(changes)), "Changes (1)") != 0 && g_get_monotonic_time() < end) {
        gv_spin(5);
    }
    g_assert_cmpstr(gtk_button_get_label(GTK_BUTTON(changes)), ==, "Changes (1)");

    /* v: the next view, round the end */
    gtk_widget_grab_focus(changes);
    g_assert_true(page_key(page, GDK_KEY_v, 0));
    g_assert_cmpstr(gtk_stack_get_visible_child_name(GTK_STACK(stack)), ==, "history");
    g_assert_false(page_key(page, GDK_KEY_v, GDK_CONTROL_MASK));
    gtk_toggle_button_set_active(GTK_TOGGLE_BUTTON(gv_nth(page, GTK_TYPE_TOGGLE_BUTTON, 4)), TRUE);
    gtk_widget_grab_focus(changes);
    g_assert_true(page_key(page, GDK_KEY_v, 0));
    g_assert_cmpstr(gtk_stack_get_visible_child_name(GTK_STACK(stack)), ==, "changes");

    /* The History of a file */
    gchar* file = g_build_filename(root, "src", "a.c", NULL);
    git_tab_show_history(&app, file);
    g_assert_cmpstr(gtk_stack_get_visible_child_name(GTK_STACK(stack)), ==, "history");
    g_assert_true(gv_has_label(page, "|History of|src/a.c|"));
    git_tab_show_history(&app, none);
    gboolean undo = FALSE;
    g_assert_cmpstr(app_notice_get(&app, &undo, NULL), ==, "Not in the repository of the current folder");
    git_tab_show_history(&app, NULL);

    /* Outside a repository, in the Bookmarks view: hidden */
    git_tab_update(&app, none);
    g_assert_false(gtk_widget_get_visible(page));
    git_tab_update(&app, root);
    g_assert_true(gtk_widget_get_visible(page));
    app.sidebar_view = SIDEBAR_VIEW_BOOKMARKS;
    git_tab_reload(&app);
    g_assert_false(gtk_widget_get_visible(page));
    app.sidebar_view = SIDEBAR_VIEW_FILES;
    git_tab_reload(&app);
    g_assert_true(gtk_widget_get_visible(page));

    git_tab_update(NULL, root);
    git_tab_reload(NULL);
    git_tab_show_history(NULL, root);
    g_assert_null(git_tab_page(NULL));
    git_tab_cleanup(&app);
    g_assert_null(app.git);
    g_assert_null(git_tab_page(&app));
    git_tab_cleanup(&app);
    git_tab_update(&app, root); /* after the cleanup: nothing */
    gtk_window_destroy(GTK_WINDOW(win));
    gv_spin(50);
    app_events_free(&app);
    g_free(app.base_dir);
    g_free(file);
    g_free(none);
    g_free(root);
    gv_done();
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/git_tab/tab", test_tab);
    return g_test_run();
}
