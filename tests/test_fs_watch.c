/* Unit tests of fs_watch (rust/lookin/src/explorer/fs_watch.rs) on a tree
 * of the test, with real file monitors and the 150 ms debounce: a folder's
 * entries made, removed or renamed (files changed), a file written (git
 * status changed), lock, temporary, backup and .git names ignored, a
 * pending folder change forgotten; the expanded folders that are gone
 * pruned; the previewed file written (preview stale) unless its editor tab
 * keeps the preview or it is a configuration file open in a tab, no longer
 * watched after monitor_file(NULL); the .git folder and its refs (a new
 * remote's folder watched once it appears); fs_watch_git_changed(), and
 * fs_watch_free() dropping a pending refresh. */
#include "explorer/fs_watch.h"
#include "core/app_events.h"
#include "preview/preview_state.h"

#include <glib/gstdio.h>
#include <stdio.h>
#include <stdlib.h>

static gchar* root;
static GString* events;

static void on_files(AppData* app) {
    (void)app;
    g_string_append(events, "F");
}

static void on_git(AppData* app) {
    (void)app;
    g_string_append(events, "G");
}

static void on_stale(AppData* app) {
    (void)app;
    g_string_append(events, "P");
}

static gchar* at(const gchar* rel) {
    return g_build_filename(root, rel, NULL);
}

static void put(const gchar* rel, const gchar* text) {
    gchar* p = at(rel);
    gchar* dir = g_path_get_dirname(p);
    g_mkdir_with_parents(dir, 0755);
    FILE* f = fopen(p, "w"); /* in place: g_file_set_contents() renames */
    g_assert_nonnull(f);
    fputs(text, f);
    fclose(f);
    g_free(dir);
    g_free(p);
}

static void make_dir(const gchar* rel) {
    gchar* p = at(rel);
    g_mkdir_with_parents(p, 0755);
    g_free(p);
}

static void remove_file(const gchar* rel) {
    gchar* p = at(rel);
    g_unlink(p);
    g_free(p);
}

/* The main loop run 500 ms: the monitors' events and the debounce. The
 * events seen, then forgotten. */
static gchar* settle(void) {
    gint64 end = g_get_monotonic_time() + 500000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(2000);
    }
    gchar* seen = g_strdup(events->str);
    g_string_truncate(events, 0);
    return seen;
}

#define assert_events(want)                    \
    do {                                       \
        gchar* got_ = settle();                \
        g_assert_cmpstr(got_, ==, want);       \
        g_free(got_);                          \
    } while (0)

static AppData* new_app(void) {
    AppData* app = g_new0(AppData, 1);
    app_events_subscribe(app, APP_EVENT_FILES_CHANGED, on_files);
    app_events_subscribe(app, APP_EVENT_GIT_STATUS_CHANGED, on_git);
    app_events_subscribe(app, APP_EVENT_PREVIEW_STALE, on_stale);
    return app;
}

static void free_app(AppData* app) {
    fs_watch_free(app);
    g_assert_null(app->fs_watch);
    fs_watch_free(app); /* twice: nothing */
    fs_watch_free(NULL);
    preview_state_free(app);
    app_events_free(app);
    if (app->expanded_paths != NULL) g_hash_table_destroy(app->expanded_paths);
    g_free(app->base_dir);
    g_free(app);
}

static void test_folders(void) {
    AppData* app = new_app();
    make_dir("w/a");
    make_dir("w/b");
    put("w/f.txt", "x");
    app->base_dir = at("w");
    app->expanded_paths = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, NULL);
    g_hash_table_add(app->expanded_paths, at("w/a"));
    g_hash_table_add(app->expanded_paths, at("w/gone")); /* missing: pruned */
    sync_directory_monitors(app);
    sync_directory_monitors(NULL);
    g_assert_cmpuint(g_hash_table_size(app->expanded_paths), ==, 1);
    assert_events("");
    /* An entry made: the files changed, once for several */
    put("w/new.txt", "x");
    put("w/a/in.c", "x");
    assert_events("F");
    /* Removed, renamed */
    remove_file("w/new.txt");
    assert_events("F");
    gchar* from = at("w/f.txt");
    gchar* to = at("w/g.txt");
    g_assert_cmpint(g_rename(from, to), ==, 0);
    assert_events("F");
    /* Written: the git status only */
    put("w/g.txt", "more");
    assert_events("G");
    /* A folder not expanded: not watched */
    put("w/b/h", "x");
    assert_events("");
    put("w/b/h", "changed");
    assert_events("");
    /* Locks, temporary and backup files, .git: ignored */
    put("w/x.lock", "x");
    put("w/x.tmp", "x");
    put("w/x~", "x");
    make_dir("w/.git");
    assert_events("");
    /* A pending folder change forgotten (the listing is read anyway) */
    put("w/forgot.txt", "x");
    gint64 end = g_get_monotonic_time() + 50000;
    while (g_get_monotonic_time() < end) g_main_context_iteration(NULL, FALSE);
    fs_watch_forget_dir_changes(app);
    assert_events("G"); /* its writing still told */
    /* Collapsed: no longer watched; expanded again: watched */
    g_hash_table_remove_all(app->expanded_paths);
    monitor_directory(app);
    put("w/a/in2.c", "x");
    assert_events("");
    g_hash_table_add(app->expanded_paths, at("w/a"));
    monitor_directory(app);
    put("w/a/in3.c", "x");
    assert_events("F");
    /* Another folder shown: the old one no longer watched */
    g_free(app->base_dir);
    app->base_dir = at("w/b");
    g_hash_table_remove_all(app->expanded_paths);
    sync_directory_monitors(app);
    put("w/other.txt", "x");
    assert_events("");
    put("w/b/i", "x");
    assert_events("F");
    /* A refresh pending at the end: dropped */
    put("w/b/j", "x");
    end = g_get_monotonic_time() + 50000;
    while (g_get_monotonic_time() < end) g_main_context_iteration(NULL, FALSE);
    fs_watch_free(app);
    assert_events("");
    g_free(from);
    g_free(to);
    free_app(app);
}

static void test_preview(void) {
    AppData* app = new_app();
    put("p/shown.md", "x");
    gchar* shown = at("p/shown.md");
    preview_state_set_file(app, shown, "shown.md");
    monitor_file(app, shown);
    put("p/shown.md", "changed");
    assert_events("GP");
    g_assert_false(app->file_dirty);
    /* Its editor tab keeps the preview (Update Preview unchecked) */
    EditorTab* tab = g_new0(EditorTab, 1);
    tab->path = g_strdup(shown);
    tab->preview_paused = TRUE;
    app->editors = g_list_append(app->editors, NULL);
    app->editors = g_list_append(app->editors, tab);
    put("p/shown.md", "again");
    assert_events("G");
    tab->preview_paused = FALSE;
    put("p/shown.md", "and again");
    assert_events("GP"); /* a tab not paused, outside the configuration */
    /* Removed: stale too */
    remove_file("p/shown.md");
    assert_events("GP");
    /* No preview: not stale */
    put("p/shown.md", "back");
    monitor_file(app, shown);
    preview_state_set_file(app, NULL, NULL);
    put("p/shown.md", "x");
    assert_events("G");
    /* No longer watched */
    preview_state_set_file(app, shown, "shown.md");
    monitor_file(app, NULL);
    put("p/shown.md", "y");
    assert_events("");
    /* A configuration file open in a tab: the tab is the one edited */
    const gchar* config = g_get_user_config_dir();
    gchar* cfg = g_build_filename(config, "lookin-test.ini", NULL);
    g_mkdir_with_parents(config, 0755);
    g_assert_true(g_file_set_contents(cfg, "a", -1, NULL));
    preview_state_set_file(app, cfg, "lookin-test.ini");
    monitor_file(app, cfg);
    put(".config/lookin-test.ini", "b");
    assert_events("GP"); /* no tab on it */
    g_free(tab->path);
    tab->path = g_strdup(cfg);
    put(".config/lookin-test.ini", "c");
    assert_events("G");
    /* Another file of a watched folder written: not the preview */
    monitor_file(app, NULL);
    g_free(app->base_dir);
    app->base_dir = at("p");
    sync_directory_monitors(app);
    preview_state_set_file(app, shown, "shown.md");
    put("p/other.md", "o");
    assert_events("F");
    put("p/other.md", "written");
    assert_events("G");
    g_free(app->base_dir);
    app->base_dir = NULL;
    /* The file previewed in a watched folder: written, stale */
    monitor_file(app, NULL);
    app->base_dir = at("p");
    sync_directory_monitors(app);
    preview_state_set_file(app, shown, "shown.md");
    put("p/shown.md", "z");
    assert_events("GP");
    g_list_free(app->editors);
    app->editors = NULL;
    g_free(tab->path);
    g_free(tab);
    g_free(cfg);
    g_free(shown);
    free_app(app);
}

static void test_git(void) {
    AppData* app = new_app();
    make_dir("repo/.git/refs/heads");
    make_dir("repo/.git/refs/tags");
    make_dir("repo/.git/objects");
    put("repo/.git/HEAD", "ref: refs/heads/main\n");
    put("repo/src/main.c", "x");
    app->base_dir = at("repo/src");
    sync_directory_monitors(app);
    sync_directory_monitors(app); /* the same .git: kept */
    /* .git written: the git status, not the files */
    put("repo/.git/index", "x");
    assert_events("G");
    put("repo/.git/index.lock", "x");
    assert_events("");
    /* A branch written in refs/heads */
    put("repo/.git/refs/heads/main", "0123");
    assert_events("G");
    /* A first fetch: refs/remotes/origin made, then watched */
    make_dir("repo/.git/refs/remotes");
    assert_events("G");
    make_dir("repo/.git/refs/remotes/origin");
    assert_events("G");
    put("repo/.git/refs/remotes/origin/main", "4567");
    assert_events("G");
    /* Out of the repository: .git no longer watched */
    g_free(app->base_dir);
    app->base_dir = at("plain"); /* not "w": the first test gave it a .git */
    make_dir("plain");
    sync_directory_monitors(app);
    put("repo/.git/index", "y");
    assert_events("");
    /* Asked (window focused again) */
    fs_watch_git_changed(app);
    fs_watch_git_changed(app);
    assert_events("G");
    /* schedule_refresh() with nothing pending: no event */
    schedule_refresh(app);
    assert_events("");
    /* Asked twice, then freed: nothing runs later */
    app->file_dirty = TRUE;
    gchar* plain = at("plain");
    preview_state_set_file(app, plain, "plain");
    g_free(plain);
    fs_watch_git_changed(app);
    schedule_refresh(app);
    schedule_refresh(app);
    fs_watch_free(app);
    assert_events("");
    g_assert_null(app->fs_watch);
    g_assert_true(app->file_dirty);
    free_app(app);
}

int main(int argc, char** argv) {
    root = g_dir_make_tmp("test-fs-watch-XXXXXX", NULL);
    g_setenv("HOME", root, TRUE);
    gchar* config = g_build_filename(root, ".config", NULL);
    g_setenv("XDG_CONFIG_HOME", config, TRUE);
    g_free(config);
    events = g_string_new(NULL);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/fs_watch/folders", test_folders);
    g_test_add_func("/fs_watch/preview", test_preview);
    g_test_add_func("/fs_watch/git", test_git);
    gint rc = g_test_run();
    gchar* cmd = g_strdup_printf("rm -rf '%s'", root);
    if (system(cmd) != 0) g_printerr("cannot remove %s\n", root);
    g_free(cmd);
    return rc;
}
