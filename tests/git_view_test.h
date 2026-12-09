/* For the unit tests of the views of the Git tab (display tests): small
 * repositories made with the git program in a temporary folder (fixed
 * identity and dates; the test skipped without git), the main loop run
 * until a condition holds, the widgets and labels of a view looked up. */
#ifndef GIT_VIEW_TEST_H
#define GIT_VIEW_TEST_H

#include "display_test.h"

#include <glib/gstdio.h>
#include <string.h>

static gchar* gv_tmp;

/* TRUE (and the test skipped) without git */
static inline gboolean gv_no_git(void) {
    gchar* git = g_find_program_in_path("git");
    gboolean none = git == NULL;
    g_free(git);
    if (none) g_test_skip("no git program");
    return none;
}

/* git with args (NULL-terminated) in dir: its output, or NULL */
static inline gchar* gv_git_out(const gchar* dir, const gchar* const* args) {
    GPtrArray* argv = g_ptr_array_new();
    static const gchar* const PRE[] = {"git", "-c", "commit.gpgsign=false", "-c", "init.defaultBranch=main",
                                       "-c", "core.autocrlf=false"};
    for (gsize i = 0; i < G_N_ELEMENTS(PRE); i++) g_ptr_array_add(argv, (gpointer)PRE[i]);
    for (gsize i = 0; args[i] != NULL; i++) g_ptr_array_add(argv, (gpointer)args[i]);
    g_ptr_array_add(argv, NULL);
    static gint64 clock = 1700000000;
    clock += 86400;
    gchar* date = g_strdup_printf("%" G_GINT64_FORMAT " +0000", clock);
    gchar** env = g_get_environ();
    env = g_environ_setenv(env, "GIT_AUTHOR_NAME", "Ann Lee", TRUE);
    env = g_environ_setenv(env, "GIT_AUTHOR_EMAIL", "ann@example.com", TRUE);
    env = g_environ_setenv(env, "GIT_COMMITTER_NAME", "Ann Lee", TRUE);
    env = g_environ_setenv(env, "GIT_COMMITTER_EMAIL", "ann@example.com", TRUE);
    env = g_environ_setenv(env, "GIT_AUTHOR_DATE", date, TRUE);
    env = g_environ_setenv(env, "GIT_COMMITTER_DATE", date, TRUE);
    env = g_environ_setenv(env, "GIT_CONFIG_NOSYSTEM", "1", TRUE);
    gchar* out = NULL;
    g_spawn_sync(dir, (gchar**)argv->pdata, env, G_SPAWN_SEARCH_PATH | G_SPAWN_STDERR_TO_DEV_NULL, NULL, NULL, &out,
                 NULL, NULL, NULL);
    g_strfreev(env);
    g_free(date);
    g_ptr_array_unref(argv);
    return out;
}

#define GV_GIT(dir, ...) g_free(gv_git_out(dir, (const gchar* const[]){__VA_ARGS__, NULL}))

/* Write text to rel in root (folders made) */
static inline void gv_write(const gchar* root, const gchar* rel, const gchar* text) {
    gchar* path = g_build_filename(root, rel, NULL);
    gchar* parent = g_path_get_dirname(path);
    g_mkdir_with_parents(parent, 0755);
    g_assert_true(g_file_set_contents(path, text, -1, NULL));
    g_free(parent);
    g_free(path);
}

/* A new repository name in the temporary folder, with its identity set;
 * its path */
static inline gchar* gv_repo(const gchar* name) {
    if (gv_tmp == NULL) gv_tmp = g_dir_make_tmp("git-view-XXXXXX", NULL);
    gchar* root = g_build_filename(gv_tmp, name, NULL);
    g_mkdir_with_parents(root, 0755);
    GV_GIT(root, "init", "-q");
    GV_GIT(root, "config", "user.name", "Ann Lee");
    GV_GIT(root, "config", "user.email", "ann@example.com");
    return root;
}

/* Write rel and commit it with message */
static inline void gv_commit(const gchar* root, const gchar* rel, const gchar* text, const gchar* message) {
    gv_write(root, rel, text);
    GV_GIT(root, "add", "--", rel);
    GV_GIT(root, "commit", "-q", "-m", message);
}

static inline void gv_remove_tree(const gchar* path) {
    GStatBuf st;
    if (g_lstat(path, &st) == 0 && S_ISDIR(st.st_mode)) {
        GDir* dir = g_dir_open(path, 0, NULL);
        const gchar* name;
        while (dir != NULL && (name = g_dir_read_name(dir)) != NULL) {
            gchar* full = g_build_filename(path, name, NULL);
            gv_remove_tree(full);
            g_free(full);
        }
        if (dir != NULL) g_dir_close(dir);
    }
    g_remove(path);
}

/* The main loop run for ms */
static inline void gv_spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

/* The n-th widget of type under w (depth first, w included), or NULL */
static inline GtkWidget* gv_find(GtkWidget* w, GType type, gint* n) {
    if (G_TYPE_CHECK_INSTANCE_TYPE(w, type) && (*n)-- == 0) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* found = gv_find(c, type, n);
        if (found != NULL) return found;
    }
    return NULL;
}

static inline GtkWidget* gv_nth(GtkWidget* w, GType type, gint n) {
    return gv_find(w, type, &n);
}

/* The text of every visible label under w, each followed by "|", after
 * a first "|" */
static inline void gv_labels_in(GtkWidget* w, GString* s) {
    if (!gtk_widget_get_visible(w)) return;
    if (GTK_IS_LABEL(w)) g_string_append_printf(s, "%s|", gtk_label_get_text(GTK_LABEL(w)));
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        gv_labels_in(c, s);
    }
}

static inline gchar* gv_labels(GtkWidget* w) {
    GString* s = g_string_new("|");
    gv_labels_in(w, s);
    return g_string_free(s, FALSE);
}

/* The main loop run until the labels under w hold text (5 s at most):
 * whether they do */
static inline gboolean gv_wait_label(GtkWidget* w, const gchar* text) {
    gint64 end = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    for (;;) {
        gchar* all = gv_labels(w);
        gboolean found = strstr(all, text) != NULL;
        if (!found && g_get_monotonic_time() >= end && g_getenv("GV_SHOW") != NULL) g_printerr("labels: %s\n", all);
        g_free(all);
        if (found) return TRUE;
        if (g_get_monotonic_time() >= end) return FALSE;
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(2000);
    }
}

static inline gboolean gv_has_label(GtkWidget* w, const gchar* text) {
    gchar* all = gv_labels(w);
    gboolean found = strstr(all, text) != NULL;
    if (!found && g_getenv("GV_SHOW") != NULL) g_printerr("labels: %s\n", all);
    g_free(all);
    return found;
}

static inline void gv_done(void) {
    if (gv_tmp != NULL) gv_remove_tree(gv_tmp);
    g_free(gv_tmp);
    gv_tmp = NULL;
}

#endif /* GIT_VIEW_TEST_H */
