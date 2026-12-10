/* Unit tests of folder_suggest (rust/lookin/src/explorer/folder_suggest.rs):
 * after the subfolders of a path typed, the recent folders that go on from
 * it ('~' kept, the folder typed itself left out, duplicates dropped);
 * for other texts, the recent folders matching it as in Ctrl+P, best
 * first; for no text, all of them, most recent first. Needs a display:
 * skipped without one. */
#include "explorer/folder_suggest.h"
#include "explorer/nav_history.h"
#include "display_test.h"

#include <glib/gstdio.h>

static gchar* root;

static void remove_tree(const gchar* path) {
    GDir* d = g_dir_open(path, 0, NULL);
    if (d != NULL) {
        const gchar* name;
        while ((name = g_dir_read_name(d)) != NULL) {
            gchar* p = g_build_filename(path, name, NULL);
            if (g_file_test(p, G_FILE_TEST_IS_DIR)) {
                remove_tree(p);
            } else {
                g_unlink(p);
            }
            g_free(p);
        }
        g_dir_close(d);
    }
    g_rmdir(path);
}

/* The main loop run 150 ms: the folder read */
static void run_loop(void) {
    gint64 end = g_get_monotonic_time() + 150000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

/* The suggestions shown, space separated, "<r>" for the tree's folder when
 * not after '~' */
static gchar* shown(GtkWidget* entry) {
    GString* out = g_string_new(NULL);
    for (GtkWidget* c = gtk_widget_get_first_child(entry); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (!GTK_IS_POPOVER(c) || !gtk_widget_get_visible(c)) continue;
        GtkWidget* list = gtk_scrolled_window_get_child(GTK_SCROLLED_WINDOW(gtk_popover_get_child(GTK_POPOVER(c))));
        GListModel* model = G_LIST_MODEL(gtk_list_view_get_model(GTK_LIST_VIEW(list)));
        for (guint i = 0; i < g_list_model_get_n_items(model); i++) {
            GtkStringObject* o = g_list_model_get_item(model, i);
            const gchar* t = gtk_string_object_get_string(o);
            if (out->len) g_string_append_c(out, ' ');
            if (g_str_has_prefix(t, root)) {
                g_string_append_printf(out, "<r>%s", t + strlen(root));
            } else {
                g_string_append(out, t);
            }
            g_object_unref(o);
        }
    }
    return g_string_free(out, FALSE);
}

static void type(GtkWidget* entry, const gchar* text) {
    gtk_editable_set_text(GTK_EDITABLE(entry), text);
    gtk_editable_set_position(GTK_EDITABLE(entry), -1);
    run_loop();
}

#define assert_shown(entry, expected)        \
    do {                                     \
        gchar* got_ = shown(entry);          \
        g_assert_cmpstr(got_, ==, expected); \
        g_free(got_);                        \
    } while (0)

static void recent(AppData* app, const gchar* rel) {
    gchar* p = rel[0] == '/' ? g_strdup(rel) : g_build_filename(root, rel, NULL);
    nav_history_folder_changed(app, "/start", p, NULL);
    g_free(p);
}

static void test_recent(void) {
    if (no_display()) return;
    AppData* app = g_new0(AppData, 1);
    app->num_workspaces = 1;
    /* Most recent last */
    recent(app, "other");
    recent(app, "/srv/proj");
    recent(app, "projects");
    recent(app, "gone/deep");
    recent(app, "gone/deep/er");
    recent(app, "proj/a");
    GtkWidget* box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    GtkWidget* entry = gtk_entry_new();
    gtk_box_append(GTK_BOX(box), entry);
    gtk_box_append(GTK_BOX(box), gtk_button_new_with_label("other"));
    folder_suggest_attach(entry, app);
    GtkWidget* win = display_test_window(box);
    gtk_widget_grab_focus(entry);
    run_loop();
    g_assert_false(folder_suggest_is_open(entry));
    g_assert_false(folder_suggest_is_open(NULL));
    /* No text: every recent folder, most recent first, '~' for HOME */
    type(entry, "x");
    type(entry, "");
    g_assert_true(folder_suggest_is_open(entry));
    assert_shown(entry, "~/proj/a ~/gone/deep/er ~/gone/deep ~/projects /srv/proj ~/other");
    /* A path: its subfolders, then the recent ones going on from it, the
     * one listed already once */
    type(entry, "~/pro");
    assert_shown(entry, "~/proj ~/projects ~/proj/a");
    /* The recent folders going on from a name begun */
    type(entry, "~/gone/dee");
    assert_shown(entry, "~/gone/deep/er ~/gone/deep");
    /* The folder typed is no suggestion, what is below it is */
    type(entry, "~/gone/deep");
    assert_shown(entry, "~/gone/deep/er");
    /* Without '~': the full paths */
    gchar* full = g_build_filename(root, "pro", NULL);
    type(entry, full);
    assert_shown(entry, "<r>/proj <r>/projects <r>/proj/a");
    g_free(full);
    /* Other text: as in Ctrl+P, the best match first, none for no match */
    type(entry, "srv");
    assert_shown(entry, "/srv/proj");
    type(entry, "deep");
    assert_shown(entry, "~/gone/deep ~/gone/deep/er");
    /* The same score: in the collation order, not the recent one */
    recent(app, "tie/b");
    recent(app, "tie/c");
    type(entry, "tie");
    assert_shown(entry, "~/tie/b ~/tie/c");
    type(entry, "qqq");
    assert_shown(entry, "");
    g_assert_false(folder_suggest_is_open(entry));
    gtk_window_destroy(GTK_WINDOW(win));
    g_free(app);
}

int main(int argc, char** argv) {
    root = g_dir_make_tmp("test-folder-suggest-XXXXXX", NULL);
    static const gchar* const DIRS[] = {"proj", "projects", "other", "gone"};
    for (guint i = 0; i < G_N_ELEMENTS(DIRS); i++) {
        gchar* p = g_build_filename(root, DIRS[i], NULL);
        g_mkdir(p, 0755);
        g_free(p);
    }
    g_setenv("HOME", root, TRUE);
    gchar* config = g_build_filename(root, ".config", NULL);
    g_setenv("XDG_CONFIG_HOME", config, TRUE);
    g_free(config);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/folder_suggest/recent", test_recent);
    gint rc = g_test_run();
    remove_tree(root);
    return rc;
}
