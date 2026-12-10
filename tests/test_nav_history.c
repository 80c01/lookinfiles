/* Unit tests of nav_history (rust/lookin/src/explorer/nav_history.rs):
 * folder history per workspace (back / forward skipping deleted folders,
 * several steps at once, the folders before and after), the entry selected
 * when a folder was left, recent folders and files saved in recent.ini.
 * HOME and the XDG directories point to a temporary directory. */
#include "explorer/nav_history.h"
#include "workspace/session_store.h"

#include <glib/gstdio.h>

static gchar* tmp_home;

static gchar* dir_path(const gchar* name) {
    return g_build_filename(tmp_home, "d", name, NULL);
}

static AppData* new_app(void) {
    AppData* app = g_new0(AppData, 1);
    app->num_workspaces = 2;
    return app;
}

static void free_app(AppData* app) {
    for (gint i = 0; i < MAX_VIRTUAL_LAYOUTS; i++) nav_history_workspace_removed(&app->workspaces[i]);
    g_free(app->base_dir);
    g_free(app);
}

/* The explorer showing dir (as file_list does): base_dir follows */
static void go_to(AppData* app, const gchar* name, const gchar* selected) {
    gchar* dir = dir_path(name);
    nav_history_folder_changed(app, app->base_dir, dir, selected);
    g_free(app->base_dir);
    app->base_dir = dir;
}

static void assert_base(AppData* app, const gchar* name) {
    gchar* want = dir_path(name);
    g_assert_cmpstr(app->base_dir, ==, want);
    g_free(want);
}

/* Show what back / forward / go returned */
static void show(AppData* app, gchar* dir) {
    g_assert_nonnull(dir);
    nav_history_folder_changed(app, app->base_dir, dir, NULL);
    g_free(app->base_dir);
    app->base_dir = dir;
}

static gchar* joined(GPtrArray* list) {
    GString* s = g_string_new(NULL);
    gsize n = strlen(tmp_home) + 3; /* "<tmp>/d/" */
    for (guint i = 0; i < list->len; i++) {
        const gchar* p = g_ptr_array_index(list, i);
        g_string_append_printf(s, "%s%s", i > 0 ? " " : "", strlen(p) > n ? p + n : p);
    }
    g_ptr_array_unref(list);
    return g_string_free(s, FALSE);
}

static void assert_folders(AppData* app, gboolean back, const gchar* want) {
    gchar* got = joined(nav_history_folders(app, back));
    g_assert_cmpstr(got, ==, want);
    g_free(got);
}

static void test_back_forward(void) {
    AppData* app = new_app();
    g_assert_false(nav_history_can_go(app, TRUE));
    g_assert_null(nav_history_back(app)); /* no base_dir */
    go_to(app, "a", NULL);
    go_to(app, "b", NULL);
    go_to(app, "c", NULL);
    go_to(app, "c", NULL); /* the same folder: nothing */
    assert_folders(app, TRUE, "b a");
    assert_folders(app, FALSE, "");
    g_assert_true(nav_history_can_go(app, TRUE));
    g_assert_false(nav_history_can_go(app, FALSE));

    show(app, nav_history_back(app));
    assert_base(app, "b");
    assert_folders(app, TRUE, "a");
    assert_folders(app, FALSE, "c");
    g_assert_true(nav_history_can_go(app, FALSE));
    show(app, nav_history_forward(app));
    assert_base(app, "c");
    g_assert_false(nav_history_can_go(app, FALSE)); /* on the last one */
    g_assert_null(nav_history_forward(app));

    /* Two steps back at once, then one forward */
    show(app, nav_history_go(app, TRUE, 2));
    assert_base(app, "a");
    assert_folders(app, FALSE, "b c");
    g_assert_false(nav_history_can_go(app, TRUE));
    g_assert_null(nav_history_go(app, TRUE, 1));
    g_assert_null(nav_history_go(app, FALSE, 0));
    g_assert_null(nav_history_go(app, FALSE, 3)); /* past the last one */
    show(app, nav_history_go(app, FALSE, 2)); /* the last one */
    assert_base(app, "c");
    show(app, nav_history_go(app, TRUE, 1));
    assert_base(app, "b");

    /* A new folder drops the ones after */
    go_to(app, "a/x", NULL);
    assert_folders(app, TRUE, "b a");
    assert_folders(app, FALSE, "");

    /* A deleted folder is skipped by back, refused by go */
    gchar* b = dir_path("b");
    g_rmdir(b);
    g_assert_null(nav_history_go(app, TRUE, 1));
    show(app, nav_history_back(app));
    assert_base(app, "a");
    g_assert_true(g_mkdir_with_parents(b, 0700) == 0);
    g_free(b);

    /* Each workspace its own history; one out of range has none */
    app->current_ws = 1;
    assert_folders(app, TRUE, "");
    app->current_ws = 5;
    g_assert_false(nav_history_can_go(app, TRUE));
    g_assert_null(nav_history_go(app, TRUE, 1));
    app->num_workspaces = 1; /* workspace 1 out of range: no history */
    app->current_ws = 1;
    go_to(app, "a", NULL);
    go_to(app, "b", NULL);
    g_assert_false(nav_history_can_go(app, TRUE));
    app->num_workspaces = 2;
    app->current_ws = 0;
    assert_folders(app, FALSE, "b a/x"); /* the folder skipped is kept */
    nav_history_workspace_removed(&app->workspaces[0]);
    g_assert_null(app->workspaces[0].dir_history);
    assert_folders(app, FALSE, "");
    nav_history_workspace_removed(NULL);
    g_assert_false(nav_history_can_go(NULL, TRUE));
    free_app(app);
}

/* The folder shown is no step: back skips it, go refuses it */
static void test_shown(void) {
    AppData* app = new_app();
    static const gchar* const DIRS[] = {"a", "b", "c", "a/x", "b/deep"};
    for (guint i = 0; i < G_N_ELEMENTS(DIRS); i++) go_to(app, DIRS[i], NULL);
    show(app, nav_history_back(app));
    assert_base(app, "a/x");
    show(app, nav_history_back(app));
    assert_base(app, "c");
    g_free(app->base_dir);
    app->base_dir = dir_path("b"); /* shown without telling the history */
    show(app, nav_history_back(app));
    assert_base(app, "a"); /* b skipped */
    g_free(app->base_dir);
    app->base_dir = dir_path("c");
    show(app, nav_history_go(app, FALSE, 1));
    assert_base(app, "b");
    g_free(app->base_dir);
    app->base_dir = dir_path("c");
    g_assert_null(nav_history_go(app, FALSE, 1)); /* c: the one shown */
    free_app(app);
}

static void test_selection(void) {
    AppData* app = new_app();
    go_to(app, "a", NULL);
    gchar* a = dir_path("a");
    gchar* sel = g_build_filename(a, "x", "y", NULL);
    go_to(app, "b", sel); /* left a with a/x/y selected: its entry "x" */
    g_assert_cmpstr(nav_history_selection(app, a), ==, "x");
    g_free(sel);
    /* Not below the folder, or the folder itself: kept as it was */
    sel = g_strconcat(a, "x/y", NULL); /* "<a>x": a sibling, not below */
    nav_history_folder_changed(app, a, app->base_dir, sel);
    g_assert_cmpstr(nav_history_selection(app, a), ==, "x");
    g_free(sel);
    sel = g_strconcat(a, "q/y", NULL); /* "<a>q": no '/' after the folder */
    nav_history_folder_changed(app, a, app->base_dir, sel);
    g_assert_cmpstr(nav_history_selection(app, a), ==, "x");
    g_free(sel);
    sel = g_strconcat(a, "//z", NULL);
    nav_history_folder_changed(app, a, app->base_dir, sel);
    g_assert_cmpstr(nav_history_selection(app, a), ==, "x");
    g_free(sel);
    /* A folder ending with '/' */
    gchar* with = g_strconcat(a, "/", NULL);
    sel = g_strconcat(a, "/f.txt", NULL);
    nav_history_folder_changed(app, with, app->base_dir, sel);
    g_assert_cmpstr(nav_history_selection(app, with), ==, "f.txt");
    g_free(sel);
    g_free(with);
    g_assert_null(nav_history_selection(app, NULL));
    g_assert_null(nav_history_selection(NULL, a));
    /* At most 200 folders remembered: then forgotten all at once */
    for (gint i = 0; i < 200; i++) {
        gchar* d = g_strdup_printf("/many/%d", i);
        gchar* s = g_strdup_printf("/many/%d/f", i);
        nav_history_folder_changed(app, d, "/elsewhere", s);
        g_free(d);
        g_free(s);
    }
    g_assert_null(nav_history_selection(app, a));
    g_assert_cmpstr(nav_history_selection(app, "/many/199"), ==, "f");
    g_assert_cmpstr(nav_history_selection(app, "/many/198"), ==, "f"); /* forgotten at 200, before it */
    g_free(a);
    free_app(app);
}

static void test_recent(void) {
    AppData* app = new_app();
    go_to(app, "a", NULL);
    go_to(app, "b", NULL);
    gchar* file = g_build_filename(tmp_home, "d", "a", "n.md", NULL);
    nav_history_file_opened(app, file);
    nav_history_file_opened(app, "relative.txt"); /* not absolute: not kept */
    nav_history_file_opened(app, NULL);
    nav_history_file_opened(NULL, file);
    const RecentList* recent = nav_history_recent(app);
    gchar* b = dir_path("b");
    g_assert_cmpstr(g_ptr_array_index(recent->folders, 0), ==, b);
    g_assert_cmpuint(recent->files->len, ==, 1);
    g_assert_cmpstr(g_ptr_array_index(recent->files, 0), ==, file);
    /* Saved at once */
    gchar* path = recent_default_path();
    RecentList* back = recent_list_load(path);
    g_assert_cmpstr(g_ptr_array_index(back->folders, 0), ==, b);
    g_assert_cmpstr(g_ptr_array_index(back->files, 0), ==, file);
    recent_list_free(back);
    g_free(path);
    g_free(b);
    g_free(file);
    free_app(app);
}

static void remove_tree(const gchar* path) {
    if (g_file_test(path, G_FILE_TEST_IS_DIR)) {
        GDir* d = g_dir_open(path, 0, NULL);
        const gchar* name;
        while (d != NULL && (name = g_dir_read_name(d)) != NULL) {
            gchar* child = g_build_filename(path, name, NULL);
            remove_tree(child);
            g_free(child);
        }
        if (d != NULL) g_dir_close(d);
    }
    g_remove(path);
}

int main(int argc, char** argv) {
    /* Before any GLib call caches the user directories */
    tmp_home = g_dir_make_tmp("nav_history_test_XXXXXX", NULL);
    gchar* cfg = g_build_filename(tmp_home, "config", NULL);
    g_setenv("HOME", tmp_home, TRUE);
    g_setenv("XDG_CONFIG_HOME", cfg, TRUE);
    g_free(cfg);
    static const gchar* const DIRS[] = {"a", "a/x", "b", "c"};
    for (guint i = 0; i < G_N_ELEMENTS(DIRS); i++) {
        gchar* d = dir_path(DIRS[i]);
        g_mkdir_with_parents(d, 0700);
        g_free(d);
    }
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/nav_history/back_forward", test_back_forward);
    g_test_add_func("/nav_history/shown", test_shown);
    g_test_add_func("/nav_history/selection", test_selection);
    g_test_add_func("/nav_history/recent", test_recent);
    gint rc = g_test_run();
    remove_tree(tmp_home);
    g_free(tmp_home);
    return rc;
}
