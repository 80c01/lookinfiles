/* Unit tests of bookmark_icons (rust/lookin/src/explorer/bookmark_icons.rs):
 * URL targets; the icon of a link from its target's last known kind (file
 * icon, folder, missing, unknown, URL, saved workspace and search); a
 * check that relabels the links to the target only, and selects the
 * selected link again, only when the kind changed and the bookmarks view
 * is shown. Needs a display: skipped without one. */
#include "explorer/bookmark_icons.h"
#include "core/path_kind.h"
#include "explorer/explorer_tree.h"
#include "explorer/tree_nav.h"
#include "search/deep_search_store.h"
#include "workspace/session_store.h"
#include "display_test.h"

#include <glib/gstdio.h>

static gchar* root;
static guint emitted;

static void on_selection(ExplorerTree* tree, gpointer data) {
    (void)tree;
    (void)data;
    emitted++;
}

/* The main loop run until path's kind is read (at most 2 s) */
static void wait_kind(const gchar* path) {
    gint64 end = g_get_monotonic_time() + 2 * G_USEC_PER_SEC;
    while (path_kind_lookup(path) == PATH_KIND_UNKNOWN && g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
    for (gint i = 0; i < 20; i++) g_main_context_iteration(NULL, FALSE);
}

static void test_is_uri(void) {
    g_assert_true(bookmark_target_is_uri("https://example.org"));
    g_assert_true(bookmark_target_is_uri("sftp://host/path"));
    g_assert_false(bookmark_target_is_uri(NULL));
    g_assert_false(bookmark_target_is_uri("/home/x"));
    g_assert_false(bookmark_target_is_uri("mailto:x")); /* no "://" */
    g_assert_false(bookmark_target_is_uri("://x"));     /* no scheme */
    g_assert_false(bookmark_target_is_uri("1a://b"));   /* a scheme starts with a letter */
}

static void assert_icon(ExplorerRow* row, const gchar* icon, const gchar* glyph) {
    bookmark_icon_apply(row);
    g_assert_cmpstr(row->icon_name, ==, icon);
    g_assert_cmpstr(row->glyph, ==, glyph);
    g_assert_cmpstr(row->label, ==, row->name);
}

static void test_apply(void) {
    if (no_display()) return;
    path_kind_clear();
    ExplorerRow* root_row = explorer_row_new_root();
    gchar* file = g_build_filename(root, "notes.md", NULL);
    gchar* dir = g_build_filename(root, "dir", NULL);
    gchar* missing = g_build_filename(root, "missing", NULL);
    ExplorerRow* r = explorer_row_append(root_row, "bookmark", "n", "old", file);
    assert_icon(r, "", "unknown"); /* never read */
    path_kind_check(file, NULL, NULL);
    wait_kind(file);
    assert_icon(r, "notes.md", "unknown");
    r = explorer_row_append(root_row, "bookmark", "d", "old", dir);
    path_kind_check(dir, NULL, NULL);
    wait_kind(dir);
    assert_icon(r, "", "folder");
    r = explorer_row_append(root_row, "bookmark", "m", "old", missing);
    path_kind_check(missing, NULL, NULL);
    wait_kind(missing);
    assert_icon(r, "", "missing");
    r = explorer_row_append(root_row, "bookmark", "u", "old", "https://example.org");
    assert_icon(r, "", "link");
    gchar* ws = session_target_make("0123abcd");
    r = explorer_row_append(root_row, "bookmark", "w", "old", ws);
    assert_icon(r, "", "view-dual");
    gchar* search = deep_search_target_make("0123abcd");
    r = explorer_row_append(root_row, "bookmark", "s", "old", search);
    assert_icon(r, "", "edit-find");
    g_free(ws);
    g_free(search);
    g_free(file);
    g_free(dir);
    g_free(missing);
    g_object_unref(root_row);
}

static void test_check(void) {
    if (no_display()) return;
    path_kind_clear();
    gchar* target = g_build_filename(root, "dir", NULL);
    gchar* other = g_build_filename(root, "notes.md", NULL);
    AppData* app = g_new0(AppData, 1);
    app->tree = explorer_tree_new();
    app->sidebar_view = SIDEBAR_VIEW_BOOKMARKS;
    GtkWidget* win = display_test_window(explorer_tree_get_widget(app->tree));
    ExplorerRow* top = explorer_tree_get_root(app->tree);
    ExplorerRow* group = explorer_row_append_container(top, "folder", "g", "g", "");
    ExplorerRow* link = explorer_row_append(group, "bookmark", "link", "old", target);
    ExplorerRow* not_link = explorer_row_append(top, "file", "file", "old", target);
    ExplorerRow* to_other = explorer_row_append(top, "bookmark", "other", "old", other);
    explorer_tree_set_expanded(app->tree, group, TRUE);
    explorer_tree_select(app->tree, link);
    g_signal_connect(app->tree, "selection-changed", G_CALLBACK(on_selection), NULL);
    emitted = 0;
    /* No app, a URL: nothing read */
    bookmark_icon_check(NULL, target);
    bookmark_icon_check(app, "https://example.org");
    for (gint i = 0; i < 50; i++) g_main_context_iteration(NULL, FALSE);
    for (gint i = 0; i < 300; i++) { /* a check would end within 300 ms */
        g_main_context_iteration(NULL, FALSE);
        g_usleep(1000);
    }
    g_assert_cmpint(path_kind_lookup(target), ==, PATH_KIND_UNKNOWN);
    g_assert_cmpint(path_kind_lookup("https://example.org"), ==, PATH_KIND_UNKNOWN);
    /* Read: the links to it relabelled (a link inside a group too), the
     * selected one selected again */
    bookmark_icon_check(app, target);
    wait_kind(target);
    g_assert_cmpstr(link->glyph, ==, "folder");
    g_assert_cmpstr(link->label, ==, "link");
    g_assert_cmpstr(not_link->label, ==, "old");
    g_assert_cmpstr(to_other->label, ==, "old");
    g_assert_cmpuint(emitted, ==, 1);
    /* Read again, the same kind: nothing */
    explorer_row_set_label(link, "again");
    bookmark_icon_check(app, target);
    for (gint i = 0; i < 100 && path_kind_check(target, NULL, NULL) == FALSE; i++) {
        g_main_context_iteration(NULL, FALSE);
        g_usleep(1000);
    }
    for (gint i = 0; i < 50; i++) g_main_context_iteration(NULL, FALSE);
    g_assert_cmpstr(link->label, ==, "again");
    g_assert_cmpuint(emitted, ==, 1);
    /* Another view shown: relabelled on the bookmarks view only */
    g_rmdir(target);
    app->sidebar_view = SIDEBAR_VIEW_FILES;
    path_kind_clear();
    bookmark_icon_check(app, target);
    wait_kind(target);
    g_assert_cmpstr(link->label, ==, "again");
    /* Another link selected: relabelled, not selected again */
    app->sidebar_view = SIDEBAR_VIEW_BOOKMARKS;
    explorer_tree_select(app->tree, to_other);
    emitted = 0;
    g_mkdir(target, 0755);
    path_kind_clear();
    bookmark_icon_check(app, target);
    wait_kind(target);
    g_assert_cmpstr(link->label, ==, "link");
    g_assert_cmpstr(link->glyph, ==, "folder");
    g_assert_cmpuint(emitted, ==, 0);
    /* A row not a link selected, to the target: not selected again */
    explorer_tree_select(app->tree, not_link);
    emitted = 0;
    g_rmdir(target);
    path_kind_clear();
    bookmark_icon_check(app, target);
    wait_kind(target);
    g_assert_cmpstr(link->glyph, ==, "missing");
    g_assert_cmpuint(emitted, ==, 0);
    g_mkdir(target, 0755);

    /* No tree: nothing relabelled */
    ExplorerTree* tree = app->tree;
    explorer_row_set_label(link, "kept");
    g_rmdir(target);
    path_kind_clear();
    app->tree = NULL;
    bookmark_icon_check(app, target);
    wait_kind(target);
    g_assert_cmpstr(link->label, ==, "kept");
    app->tree = tree;
    g_mkdir(target, 0755);
    gtk_window_destroy(GTK_WINDOW(win));
    g_object_unref(tree);
    g_free(app);
    g_free(target);
    g_free(other);
}

int main(int argc, char** argv) {
    root = g_dir_make_tmp("test-bookmark-icons-XXXXXX", NULL);
    gchar* dir = g_build_filename(root, "dir", NULL);
    gchar* file = g_build_filename(root, "notes.md", NULL);
    g_mkdir(dir, 0755);
    g_file_set_contents(file, "x", 1, NULL);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/bookmark_icons/is_uri", test_is_uri);
    g_test_add_func("/bookmark_icons/apply", test_apply);
    g_test_add_func("/bookmark_icons/check", test_check);
    gint rc = g_test_run();
    g_rmdir(dir);
    g_unlink(file);
    g_rmdir(root);
    g_free(dir);
    g_free(file);
    return rc;
}
