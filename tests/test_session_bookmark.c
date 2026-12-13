/* Unit tests of session_bookmark (rust/lookin/src/workspace/session_bookmark.rs):
 * saving a workspace as a bookmark (the name asked, stripped, the folder's
 * name when left blank; the workspace file written under sessions/ and the
 * bookmark pointing to it; nothing on Cancel; a message for a workspace
 * without a folder; nothing without the bookmarks loaded) and opening one
 * (the target taken; a message for an invalid target, a missing file, all
 * workspaces in use). Needs a display: skipped without one. */
#include "workspace/session_bookmark.h"
#include "core/app_events.h"
#include "explorer/bookmarks.h"
#include "widgets/dialog.h"
#include "workspace/session_store.h"
#include "display_test.h"
#include <glib/gstdio.h>

static gchar* root;      /* the test's folder: configuration and workspaces */
static GtkWidget* win;
static const gchar* typed; /* text typed in the name entry, NULL: left */
static gint answer;        /* APP_RESPONSE_* given to the dialog */
static gchar* seen;        /* the labels of the last dialog, joined */
static gint dialogs;

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

static GtkWidget* find_type(GtkWidget* w, GType type) {
    if (w == NULL) return NULL;
    if (G_TYPE_CHECK_INSTANCE_TYPE(w, type)) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = find_type(c, type);
        if (f != NULL) return f;
    }
    return NULL;
}

static void labels(GtkWidget* w, GString* out) {
    if (GTK_IS_LABEL(w)) g_string_append_printf(out, "[%s]", gtk_label_get_text(GTK_LABEL(w)));
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) labels(c, out);
}

static gboolean drive(gpointer data) {
    (void)data;
    GtkWidget* dialog = find_type(gtk_window_get_child(GTK_WINDOW(win)), APP_TYPE_DIALOG);
    if (dialog == NULL) return G_SOURCE_CONTINUE;
    dialogs++;
    GString* s = g_string_new(NULL);
    labels(dialog, s);
    g_free(seen);
    seen = g_string_free(s, FALSE);
    GtkWidget* entry = find_type(dialog, GTK_TYPE_ENTRY);
    if (entry != NULL && typed != NULL) gtk_editable_set_text(GTK_EDITABLE(entry), typed);
    app_dialog_response(APP_DIALOG(dialog), answer);
    return G_SOURCE_CONTINUE;
}

static AppData* new_app(const gchar* dir, gboolean load) {
    AppData* app = g_new0(AppData, 1);
    win = display_test_window(app_dialog_window_overlay_new(gtk_label_new("x")));
    app->window = GTK_WINDOW(win);
    app->num_workspaces = 1;
    app->workspaces[0].base_dir = g_strdup(dir);
    app->base_dir = g_strdup(dir);
    if (load) bookmarks_init(app);
    g_free(seen);
    seen = NULL;
    dialogs = 0;
    return app;
}

static void free_app(AppData* app) {
    spin(20);
    gtk_window_destroy(GTK_WINDOW(win));
    spin(20);
    bookmarks_free(app);
    for (gint i = 0; i < MAX_VIRTUAL_LAYOUTS; i++) g_free(app->workspaces[i].base_dir);
    g_free(app->base_dir);
    g_free(app->session_open_target);
    app_events_free(app);
    g_free(app);
}

static void run_save(AppData* app) {
    guint id = g_timeout_add(10, drive, NULL);
    session_bookmark_save(app);
    g_source_remove(id);
}

static void run_open(AppData* app, const gchar* target) {
    app->session_open_target = g_strdup(target);
    guint id = g_timeout_add(10, drive, NULL);
    session_bookmark_open(app);
    g_source_remove(id);
}

static gchar* config_file(const gchar* name) {
    return g_build_filename(root, "config", "lookinfiles", name, NULL);
}

static gchar* read_bookmarks(void) {
    gchar* path = config_file("bookmarks.xml");
    gchar* text = NULL;
    if (!g_file_get_contents(path, &text, NULL, NULL)) text = g_strdup("");
    g_free(path);
    return text;
}

/* The id of the first saved workspace in bookmarks.xml, NULL when none */
static gchar* saved_id(const gchar* xml) {
    const gchar* p = strstr(xml, SESSION_TARGET_PREFIX);
    if (p == NULL) return NULL;
    p += strlen(SESSION_TARGET_PREFIX);
    gsize n = 0;
    while (g_ascii_isxdigit(p[n])) n++;
    return g_strndup(p, n);
}

static void reset_config(void) {
    gchar* bm = config_file("bookmarks.xml");
    g_unlink(bm);
    g_free(bm);
}

static void test_save(void) {
    if (no_display()) return;
    reset_config();
    gchar* dir = g_build_filename(root, "Projects", NULL);
    g_mkdir_with_parents(dir, 0700);
    AppData* app = new_app(dir, TRUE);
    typed = " \t My work \t ";
    answer = APP_RESPONSE_OK;
    run_save(app);
    g_assert_cmpint(dialogs, ==, 1);
    g_assert_nonnull(strstr(seen, "[Name]"));
    g_assert_nonnull(strstr(seen, "[Save Workspace as Bookmark]"));
    gchar* xml = read_bookmarks();
    g_assert_nonnull(strstr(xml, "name=\"My work\""));
    gchar* id = saved_id(xml);
    g_assert_nonnull(id);
    g_assert_cmpuint(strlen(id), ==, 16);
    gchar* path = session_snapshot_path(id);
    Session* s = session_load(path);
    g_assert_nonnull(s);
    g_assert_cmpstr(((SessionWorkspace*)s->workspaces->pdata[0])->dir, ==, dir);
    session_free(s);
    g_free(path);
    g_free(id);
    g_free(xml);

    /* Left blank: the folder's name */
    typed = "  ";
    run_save(app);
    xml = read_bookmarks();
    g_assert_nonnull(strstr(xml, "name=\"Projects\""));
    g_free(xml);
    free_app(app);
    g_free(dir);
}

static void test_save_cancel_and_no_folder(void) {
    if (no_display()) return;
    reset_config();
    gchar* dir = g_build_filename(root, "Other", NULL);
    g_mkdir_with_parents(dir, 0700);
    AppData* app = new_app(dir, TRUE);
    typed = "Kept";
    answer = APP_RESPONSE_CANCEL;
    run_save(app);
    g_assert_cmpint(dialogs, ==, 1);
    gchar* xml = read_bookmarks();
    g_assert_null(strstr(xml, "Kept"));
    g_free(xml);

    /* Out of range: clamped to the last workspace, which is not the
     * current one (its own folder) */
    gchar* second = g_build_filename(root, "Second", NULL);
    g_mkdir_with_parents(second, 0700);
    app->num_workspaces = 2;
    app->workspaces[1].base_dir = g_strdup(second);
    app->session_save_ws = 5;
    typed = NULL;
    answer = APP_RESPONSE_OK;
    run_save(app);
    g_assert_cmpint(dialogs, ==, 2);
    xml = read_bookmarks();
    g_assert_nonnull(strstr(xml, "name=\"Second\""));
    g_free(xml);
    g_free(second);

    /* A workspace without a folder */
    g_clear_pointer(&app->workspaces[1].base_dir, g_free);
    app->session_save_ws = 1;
    run_save(app);
    g_assert_cmpint(dialogs, ==, 3);
    g_assert_nonnull(strstr(seen, "[This workspace has no folder to save.]"));
    free_app(app);

    /* The bookmarks not loaded: nothing asked */
    app = new_app(dir, FALSE);
    run_save(app);
    g_assert_cmpint(dialogs, ==, 0);
    free_app(app);
    g_free(dir);
}

static void test_open_failures(void) {
    if (no_display()) return;
    AppData* app = new_app(root, TRUE);
    answer = APP_RESPONSE_OK;
    run_open(app, "/not/a/target");
    g_assert_null(app->session_open_target);
    g_assert_cmpint(dialogs, ==, 1);
    g_assert_nonnull(strstr(seen, "[Open Workspace]"));
    g_assert_nonnull(strstr(seen, "[Could not open this workspace:\nunknown error]"));

    run_open(app, SESSION_TARGET_PREFIX "0123456789abcdef");
    g_assert_null(app->session_open_target);
    g_assert_nonnull(strstr(seen, "The saved workspace is missing or unreadable"));

    /* A saved workspace whose folder exists, all workspaces in use */
    gchar* path = session_snapshot_path("00ff");
    gchar* sessions = g_path_get_dirname(path);
    g_mkdir_with_parents(sessions, 0700);
    Session* s = session_new();
    session_add_workspace(s, root, NULL, NULL, FALSE, 0, NULL);
    g_assert_true(session_save(s, path, NULL));
    session_free(s);
    app->num_workspaces = MAX_VIRTUAL_LAYOUTS;
    run_open(app, SESSION_TARGET_PREFIX "00ff");
    g_assert_cmpint(dialogs, ==, 3);
    gchar* want = g_strdup_printf("All %d workspaces are in use", MAX_VIRTUAL_LAYOUTS);
    g_assert_nonnull(strstr(seen, want));
    g_free(want);
    g_free(sessions);
    g_free(path);
    app->num_workspaces = 1;
    free_app(app);

    /* NULL: nothing */
    session_bookmark_open(NULL);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    root = g_dir_make_tmp("test_session_bookmark-XXXXXX", NULL);
    gchar* cfg = g_build_filename(root, "config", NULL);
    gchar* data = g_build_filename(root, "data", NULL);
    g_setenv("XDG_CONFIG_HOME", cfg, TRUE);
    g_setenv("XDG_DATA_HOME", data, TRUE);
    gchar* own = g_build_filename(cfg, "lookinfiles", NULL);
    g_mkdir_with_parents(own, 0700);
    g_free(own);
    g_free(cfg);
    g_free(data);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/session_bookmark/save", test_save);
    g_test_add_func("/session_bookmark/save_cancel_and_no_folder", test_save_cancel_and_no_folder);
    g_test_add_func("/session_bookmark/open_failures", test_open_failures);
    gint rc = g_test_run();
    gchar* argv_rm[] = {"rm", "-rf", root, NULL};
    g_spawn_sync(NULL, argv_rm, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL, NULL, NULL, NULL, NULL);
    g_free(root);
    return rc;
}
