/* Unit tests of git_code_view (rust/lookin/src/git/git_code_view.rs): the
 * files of HEAD counted on a worker thread when the section is on screen
 * (summary, table header and rows, the bar and its tooltips), an empty
 * repository, a folder that is no repository, nothing read while hidden,
 * a reload after a commit, NULL calls. Needs a display and git: skipped
 * without. */
#include "git/git_code_view.h"
#include "git_view_test.h"

static gboolean bar_tip(GtkWidget* bar, gint x, gboolean keyboard) {
    GtkTooltip* tooltip = g_object_new(GTK_TYPE_TOOLTIP, NULL);
    gboolean shown = FALSE;
    g_signal_emit_by_name(bar, "query-tooltip", x, 6, keyboard, tooltip, &shown);
    g_object_unref(tooltip);
    return shown;
}

static void test_view(void) {
    if (no_display() || gv_no_git()) return;
    gchar* root = gv_repo("repo");
    gv_commit(root, "a.c", "int a;\n\nint b;\n", "C");
    gv_commit(root, "b.py", "x = 1\ny = 2\n", "Python");
    gchar* empty = gv_repo("empty");
    gchar* none = g_build_filename(gv_tmp, "none", NULL);
    g_mkdir_with_parents(none, 0755);

    GitCodeView* v = git_code_view_new();
    GtkWidget* w = git_code_view_widget(v);
    gtk_widget_set_size_request(w, 500, -1);
    GtkWidget* holder = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_box_append(GTK_BOX(holder), w);
    GtkWidget* win = display_test_window(holder);

    git_code_view_set_root(v, root, FALSE);
    g_assert_true(gv_wait_label(w, " at HEAD"));
    g_assert_true(gv_has_label(w, "2 files, 5 lines, "));
    g_assert_false(gv_has_label(w, "left out"));
    g_assert_true(gv_has_label(w, "|Language|Files|Lines|Non-Blank|Size|Share|"));
    g_assert_true(gv_has_label(w, "|C|1|3|2|"));
    g_assert_true(gv_has_label(w, "|Python|1|2|2|"));
    g_assert_true(gv_has_label(w, "60.0 %"));
    g_assert_true(gv_has_label(w, "40.0 %"));

    GtkWidget* bar = gv_nth(w, GTK_TYPE_DRAWING_AREA, 0);
    gv_spin(50);
    gint width = gtk_widget_get_width(bar);
    g_assert_cmpint(width, >, 100);
    g_assert_true(bar_tip(bar, 1, FALSE));
    g_assert_true(bar_tip(bar, width - 2, FALSE));
    g_assert_false(bar_tip(bar, 1, TRUE));
    g_assert_false(bar_tip(bar, width + 5, FALSE));
    g_assert_false(bar_tip(bar, -3, FALSE));

    /* A commit: read again on a reload only */
    gv_write(root, "app.min.js", "var a;\n");
    GV_GIT(root, "add", "app.min.js");
    gv_commit(root, "c.c", "int c;\n", "More C");
    git_code_view_set_root(v, root, FALSE);
    gv_spin(200);
    g_assert_true(gv_has_label(w, "2 files, 5 lines, "));
    git_code_view_set_root(v, root, TRUE);
    g_assert_true(gv_wait_label(w, "3 files, 6 lines, "));
    g_assert_true(gv_has_label(w, "1 file left out (binary, generated, vendored or too large)"));

    git_code_view_set_root(v, empty, FALSE);
    g_assert_true(gv_wait_label(w, "No commits in this repository."));
    git_code_view_set_root(v, none, FALSE);
    g_assert_true(gv_wait_label(w, "The files of this repository cannot be read."));

    /* Hidden: nothing read until shown */
    gtk_widget_set_visible(w, FALSE);
    git_code_view_set_root(v, root, FALSE);
    gv_spin(300);
    g_assert_false(gv_has_label(w, " at HEAD"));
    gtk_widget_set_visible(w, TRUE);
    g_assert_true(gv_wait_label(w, "3 files, 6 lines, "));

    git_code_view_set_root(v, NULL, FALSE);
    git_code_view_cancel(v);
    git_code_view_set_root(NULL, root, TRUE);
    git_code_view_cancel(NULL);
    g_assert_null(git_code_view_widget(NULL));
    gtk_window_destroy(GTK_WINDOW(win));
    gv_spin(50);
    g_free(none);
    g_free(empty);
    g_free(root);
    gv_done();
}

/* More languages than the bar shows: the rest in one part */
static void test_many(void) {
    if (no_display() || gv_no_git()) return;
    gchar* root = gv_repo("many");
    static const gchar* const EXTS[] = {"c", "py", "rs", "js", "go", "java", "rb", "sh", "css", "html", "lua",
                                        "php", "kt", "swift", "zig", "ts", "toml", "pl"};
    for (guint i = 0; i < G_N_ELEMENTS(EXTS); i++) {
        gchar* f = g_strdup_printf("f%u.%s", i, EXTS[i]);
        gv_write(root, f, "x\n");
        GV_GIT(root, "add", f);
        g_free(f);
    }
    gv_write(root, "notes.zzzunknown", "x\n");
    GV_GIT(root, "add", "notes.zzzunknown");
    GV_GIT(root, "commit", "-q", "-m", "Many");
    GitCodeView* v = git_code_view_new();
    GtkWidget* w = git_code_view_widget(v);
    GtkWidget* win = display_test_window(w);
    git_code_view_set_root(v, root, FALSE);
    g_assert_true(gv_wait_label(w, " at HEAD"));
    g_assert_true(gv_has_label(w, "other language"));
    g_assert_true(gv_has_label(w, "|Other files|"));
    gtk_window_destroy(GTK_WINDOW(win));
    gv_spin(50);
    g_free(root);
    gv_done();
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/git_code_view/view", test_view);
    g_test_add_func("/git_code_view/many", test_many);
    return g_test_run();
}
