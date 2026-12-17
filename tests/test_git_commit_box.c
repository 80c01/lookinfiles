/* Unit tests of git_commit_box (rust/lookin/src/git/git_commit_box.rs):
 * the button's label and sensitivity (staged count, empty message, no
 * root, Amend), the placeholder, a commit made with Ctrl+Enter (the
 * callback with the short hash, the message emptied, HEAD's subject),
 * nothing staged said, Amend offering HEAD's message, Esc leaving, an
 * error shown, NULL calls. Needs a display and git: skipped without. */
#include "git/git_commit_box.h"
#include "git_view_test.h"

static gchar* committed_id;
static gint leaves;

static void on_committed(const gchar* short_id, gpointer data) {
    g_assert_cmpint(GPOINTER_TO_INT(data), ==, 5);
    g_free(committed_id);
    committed_id = g_strdup(short_id);
}

static void on_leave(gpointer data) {
    g_assert_cmpint(GPOINTER_TO_INT(data), ==, 5);
    leaves++;
}

static gboolean key(GtkWidget* view, guint keyval, GdkModifierType mods) {
    GListModel* list = gtk_widget_observe_controllers(view);
    gboolean handled = FALSE;
    for (guint i = 0; i < g_list_model_get_n_items(list); i++) {
        GtkEventController* c = g_list_model_get_item(list, i);
        if (GTK_IS_EVENT_CONTROLLER_KEY(c) && gtk_event_controller_get_propagation_phase(c) == GTK_PHASE_CAPTURE) {
            g_signal_emit_by_name(c, "key-pressed", keyval, 0, mods, &handled);
        }
        g_object_unref(c);
    }
    g_object_unref(list);
    return handled;
}

static void test_box(void) {
    if (no_display() || gv_no_git()) return;
    gchar* root = gv_repo("repo");
    gv_commit(root, "a.txt", "one\n", "First subject\n\nBody");
    AppData app = {0};
    GitCommitBox* b = git_commit_box_new(&app, on_committed, on_leave, GINT_TO_POINTER(5));
    GtkWidget* w = git_commit_box_widget(b);
    g_assert_cmpstr(gtk_widget_get_name(w), ==, "git-commit-box");
    GtkWidget* win = display_test_window(w);
    GtkWidget* view = gv_nth(w, GTK_TYPE_TEXT_VIEW, 0);
    GtkTextBuffer* buf = gtk_text_view_get_buffer(GTK_TEXT_VIEW(view));
    GtkWidget* button = gv_nth(w, GTK_TYPE_BUTTON, 0);
    GtkWidget* amend = gv_nth(w, GTK_TYPE_CHECK_BUTTON, 0);
    GtkWidget* placeholder = gv_nth(w, GTK_TYPE_LABEL, 0);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(placeholder)), ==, "Message (Ctrl+Enter to commit)");

    /* No root: all insensitive */
    g_assert_false(gtk_widget_get_sensitive(w));
    g_assert_false(gtk_widget_get_sensitive(button));
    g_assert_cmpstr(gtk_button_get_label(GTK_BUTTON(button)), ==, "_Commit");
    g_assert_true(gtk_widget_get_visible(placeholder));

    git_commit_box_set_root(b, root);
    g_assert_true(gtk_widget_get_sensitive(w));
    g_assert_false(gtk_widget_get_sensitive(button)); /* nothing staged, no message */
    git_commit_box_set_staged(b, 1);
    g_assert_cmpstr(gtk_button_get_label(GTK_BUTTON(button)), ==, "_Commit 1 File");
    git_commit_box_set_staged(b, 3);
    g_assert_cmpstr(gtk_button_get_label(GTK_BUTTON(button)), ==, "_Commit 3 Files");
    g_assert_false(gtk_widget_get_sensitive(button)); /* no message */
    gtk_text_buffer_set_text(buf, "  \n", -1);
    g_assert_false(gtk_widget_get_sensitive(button)); /* blank */
    g_assert_false(gtk_widget_get_visible(placeholder));
    gtk_text_buffer_set_text(buf, "Second", -1);
    g_assert_true(gtk_widget_get_sensitive(button));

    /* Nothing staged: Ctrl+Enter says so */
    git_commit_box_set_staged(b, 0);
    g_assert_false(gtk_widget_get_sensitive(button));
    g_assert_true(key(view, GDK_KEY_Return, GDK_CONTROL_MASK));
    g_assert_true(gv_has_label(w, "Nothing is staged to commit: stage files with s"));
    GtkWidget* status = gv_nth(w, GTK_TYPE_LABEL, 1);
    g_assert_true(gtk_widget_has_css_class(status, "git-commit-error"));

    /* A commit */
    gv_write(root, "b.txt", "two\n");
    GV_GIT(root, "add", "b.txt");
    git_commit_box_set_staged(b, 1);
    g_assert_false(key(view, GDK_KEY_a, 0));
    g_assert_false(key(view, GDK_KEY_Return, 0));
    g_assert_true(key(view, GDK_KEY_KP_Enter, GDK_CONTROL_MASK));
    g_assert_true(gv_wait_label(w, "Committed "));
    g_assert_nonnull(committed_id);
    g_assert_cmpuint(strlen(committed_id), >=, 7);
    gchar* subject = gv_git_out(root, (const gchar* const[]){"log", "-1", "--format=%s", NULL});
    g_assert_cmpstr(subject, ==, "Second\n");
    g_free(subject);
    g_assert_true(gtk_widget_has_css_class(status, "git-commit-done"));
    g_assert_false(gtk_widget_has_css_class(status, "git-commit-error"));
    g_assert_cmpint(gtk_text_buffer_get_char_count(buf), ==, 0);

    /* Amend on an empty message: HEAD's message offered */
    git_commit_box_set_staged(b, 0);
    gtk_check_button_set_active(GTK_CHECK_BUTTON(amend), TRUE);
    g_assert_cmpstr(gtk_button_get_label(GTK_BUTTON(button)), ==, "_Amend Last Commit");
    gint64 end = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    while (gtk_text_buffer_get_char_count(buf) == 0 && g_get_monotonic_time() < end) gv_spin(5);
    GtkTextIter s, e;
    gtk_text_buffer_get_bounds(buf, &s, &e);
    gchar* text = gtk_text_buffer_get_text(buf, &s, &e, FALSE);
    g_assert_true(g_str_has_prefix(text, "Second"));
    g_free(text);
    g_assert_true(gtk_widget_get_sensitive(button)); /* amending needs nothing staged */
    gtk_check_button_set_active(GTK_CHECK_BUTTON(amend), FALSE);
    g_assert_false(gtk_widget_get_sensitive(button));

    /* Esc leaves; other modifiers do not */
    g_assert_true(key(view, GDK_KEY_Escape, 0));
    g_assert_cmpint(leaves, ==, 1);
    g_assert_false(key(view, GDK_KEY_Escape, GDK_SHIFT_MASK));
    g_assert_cmpint(leaves, ==, 1);

    /* Errors */
    git_commit_box_show_error(b, "it failed");
    g_assert_true(gtk_widget_get_visible(status));
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(status)), ==, "it failed");
    git_commit_box_show_error(b, NULL);
    g_assert_false(gtk_widget_get_visible(status));
    git_commit_box_show_error(b, "");
    g_assert_false(gtk_widget_get_visible(status));

    /* Another root empties the message and unchecks Amend */
    gtk_text_buffer_set_text(buf, "draft", -1);
    gtk_check_button_set_active(GTK_CHECK_BUTTON(amend), TRUE);
    git_commit_box_set_root(b, NULL);
    g_assert_cmpint(gtk_text_buffer_get_char_count(buf), ==, 0);
    g_assert_false(gtk_check_button_get_active(GTK_CHECK_BUTTON(amend)));
    g_assert_false(gtk_widget_get_sensitive(w));

    git_commit_box_focus(b);
    git_commit_box_set_root(NULL, root);
    git_commit_box_set_staged(NULL, 1);
    git_commit_box_focus(NULL);
    git_commit_box_show_error(NULL, "x");
    g_assert_null(git_commit_box_widget(NULL));
    gtk_window_destroy(GTK_WINDOW(win));
    gv_spin(50);
    g_free(committed_id);
    committed_id = NULL;
    g_free(root);
    gv_done();
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/git_commit_box/box", test_box);
    return g_test_run();
}
