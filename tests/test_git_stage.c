/* Unit tests for src/git/git_stage.c. Each test works in a fresh temporary
 * repository made with libgit2 (no git program needed); the changes are
 * checked with git_worktree. */
#include "git/git_stage.h"
#include "git/git_worktree.h"

#include <git2.h>
#include <glib/gstdio.h>
#include <string.h>

typedef struct {
    gchar* dir;
    git_repository* repo;
} Fixture;

static void put(Fixture* fx, const gchar* rel, const gchar* text) {
    gchar* full = g_build_filename(fx->dir, rel, NULL);
    gchar* parent = g_path_get_dirname(full);
    g_assert_cmpint(g_mkdir_with_parents(parent, 0700), ==, 0);
    g_assert_true(g_file_set_contents(full, text, -1, NULL));
    g_free(parent);
    g_free(full);
}

static gchar* get(Fixture* fx, const gchar* rel) {
    gchar* full = g_build_filename(fx->dir, rel, NULL);
    gchar* text = NULL;
    if (!g_file_get_contents(full, &text, NULL, NULL)) text = NULL;
    g_free(full);
    return text;
}

static void drop(Fixture* fx, const gchar* rel) {
    gchar* full = g_build_filename(fx->dir, rel, NULL);
    g_assert_cmpint(g_remove(full), ==, 0);
    g_free(full);
}

static gboolean remove_tree(const gchar* path) {
    if (g_file_test(path, G_FILE_TEST_IS_DIR) && !g_file_test(path, G_FILE_TEST_IS_SYMLINK)) {
        GDir* d = g_dir_open(path, 0, NULL);
        const gchar* name;
        while (d != NULL && (name = g_dir_read_name(d)) != NULL) {
            gchar* child = g_build_filename(path, name, NULL);
            remove_tree(child);
            g_free(child);
        }
        if (d != NULL) g_dir_close(d);
    }
    return g_remove(path) == 0;
}

static void fixture_setup(Fixture* fx, gconstpointer data) {
    git_libgit2_init();
    gchar* tmp = g_dir_make_tmp("git_stage_test_XXXXXX", NULL);
    g_assert_nonnull(tmp);
    fx->dir = g_canonicalize_filename(tmp, NULL);
    g_free(tmp);
    g_assert_cmpint(git_repository_init(&fx->repo, fx->dir, 0), ==, 0);
    if (data == NULL) {
        git_config* cfg = NULL;
        g_assert_cmpint(git_repository_config(&cfg, fx->repo), ==, 0);
        git_config* local = NULL;
        g_assert_cmpint(git_config_open_level(&local, cfg, GIT_CONFIG_LEVEL_LOCAL), ==, 0);
        g_assert_cmpint(git_config_set_string(local, "user.name", "Tester"), ==, 0);
        g_assert_cmpint(git_config_set_string(local, "user.email", "tester@example.com"), ==, 0);
        git_config_free(local);
        git_config_free(cfg);
    }
}

static void fixture_teardown(Fixture* fx, gconstpointer data) {
    (void)data;
    git_repository_free(fx->repo);
    remove_tree(fx->dir);
    g_free(fx->dir);
    git_libgit2_shutdown();
}

/* How many changes of group path has (0 or 1) */
static gint in_group(Fixture* fx, const gchar* path, GitChangeGroup group) {
    GPtrArray* changes = git_read_changes(fx->dir, 0, NULL, NULL);
    g_assert_nonnull(changes);
    gint n = 0;
    for (guint i = 0; i < changes->len; i++) {
        const GitChange* c = g_ptr_array_index(changes, i);
        if (c->group == group && g_strcmp0(c->path, path) == 0) n++;
    }
    g_ptr_array_unref(changes);
    return n;
}

static gint n_changes(Fixture* fx) {
    return git_count_changes(fx->dir, NULL);
}

static void commit_all(Fixture* fx, const gchar* const* paths, const gchar* msg) {
    GError* error = NULL;
    g_assert_true(git_stage_paths(fx->dir, paths, &error));
    g_assert_no_error(error);
    gchar* id = git_commit_staged(fx->dir, msg, FALSE, &error);
    g_assert_no_error(error);
    g_assert_nonnull(id);
    g_assert_cmpuint(strlen(id), >=, 7);
    g_free(id);
}

static void test_first_commit(Fixture* fx, gconstpointer data) {
    (void)data;
    put(fx, "a.txt", "a\n");
    put(fx, "dir/b.txt", "b\n");
    g_assert_null(git_head_message(fx->dir));
    const gchar* paths[] = { "a.txt", "dir", NULL };
    GError* error = NULL;
    g_assert_true(git_stage_paths(fx->dir, paths, &error));
    g_assert_no_error(error);
    g_assert_cmpint(in_group(fx, "a.txt", GIT_CHANGE_STAGED), ==, 1);
    g_assert_cmpint(in_group(fx, "dir/b.txt", GIT_CHANGE_STAGED), ==, 1);

    /* Unstaged before the first commit: out of the index, untracked again */
    const gchar* one[] = { "a.txt", NULL };
    g_assert_true(git_unstage_paths(fx->dir, one, &error));
    g_assert_no_error(error);
    g_assert_cmpint(in_group(fx, "a.txt", GIT_CHANGE_UNTRACKED), ==, 1);
    g_assert_cmpint(in_group(fx, "dir/b.txt", GIT_CHANGE_STAGED), ==, 1);

    gchar* id = git_commit_staged(fx->dir, "  First\n\n# a comment\nbody  \n\n", FALSE, &error);
    g_assert_no_error(error);
    g_assert_nonnull(id);
    g_free(id);
    gchar* msg = git_head_message(fx->dir);
    g_assert_cmpstr(msg, ==, "  First\n\nbody");
    g_free(msg);
    g_assert_cmpint(n_changes(fx), ==, 1); /* a.txt, untracked */
}

static void test_stage_unstage_discard(Fixture* fx, gconstpointer data) {
    (void)data;
    put(fx, "a.txt", "one\n");
    put(fx, "gone.txt", "bye\n");
    const gchar* all[] = { "a.txt", "gone.txt", NULL };
    commit_all(fx, all, "init");
    g_assert_cmpint(n_changes(fx), ==, 0);

    put(fx, "a.txt", "two\n");
    drop(fx, "gone.txt");
    GError* error = NULL;
    g_assert_true(git_stage_paths(fx->dir, all, &error)); /* a deletion is staged too */
    g_assert_cmpint(in_group(fx, "a.txt", GIT_CHANGE_STAGED), ==, 1);
    g_assert_cmpint(in_group(fx, "gone.txt", GIT_CHANGE_STAGED), ==, 1);
    g_assert_cmpint(in_group(fx, "gone.txt", GIT_CHANGE_UNSTAGED), ==, 0);

    g_assert_true(git_unstage_paths(fx->dir, all, &error));
    g_assert_no_error(error);
    g_assert_cmpint(in_group(fx, "a.txt", GIT_CHANGE_UNSTAGED), ==, 1);
    g_assert_cmpint(in_group(fx, "gone.txt", GIT_CHANGE_UNSTAGED), ==, 1);
    g_assert_cmpint(in_group(fx, "a.txt", GIT_CHANGE_STAGED), ==, 0);

    /* Discard: back to the index; an untracked file stays */
    put(fx, "new.txt", "new\n");
    const gchar* with_new[] = { "a.txt", "gone.txt", "new.txt", NULL };
    g_assert_true(git_discard_paths(fx->dir, with_new, &error));
    g_assert_no_error(error);
    gchar* a = get(fx, "a.txt");
    g_assert_cmpstr(a, ==, "one\n");
    g_free(a);
    gchar* gone = get(fx, "gone.txt");
    g_assert_cmpstr(gone, ==, "bye\n");
    g_free(gone);
    g_assert_cmpint(in_group(fx, "new.txt", GIT_CHANGE_UNTRACKED), ==, 1);
    g_assert_cmpint(n_changes(fx), ==, 1);

    /* Discard keeps what is staged */
    put(fx, "a.txt", "staged\n");
    const gchar* one[] = { "a.txt", NULL };
    g_assert_true(git_stage_paths(fx->dir, one, &error));
    put(fx, "a.txt", "again\n");
    g_assert_true(git_discard_paths(fx->dir, one, &error));
    a = get(fx, "a.txt");
    g_assert_cmpstr(a, ==, "staged\n");
    g_free(a);
}

static void test_commit_errors(Fixture* fx, gconstpointer data) {
    (void)data;
    GError* error = NULL;
    g_assert_null(git_commit_staged(fx->dir, "msg", FALSE, &error)); /* nothing at all */
    g_assert_error(error, G_IO_ERROR, G_IO_ERROR_FAILED);
    g_clear_error(&error);
    g_assert_null(git_commit_staged(fx->dir, "msg", TRUE, &error)); /* nothing to amend */
    g_assert_error(error, G_IO_ERROR, G_IO_ERROR_FAILED);
    g_clear_error(&error);

    put(fx, "a.txt", "a\n");
    const gchar* one[] = { "a.txt", NULL };
    commit_all(fx, one, "init");
    g_assert_null(git_commit_staged(fx->dir, "again", FALSE, &error)); /* nothing staged */
    g_assert_error(error, G_IO_ERROR, G_IO_ERROR_FAILED);
    g_clear_error(&error);

    put(fx, "a.txt", "b\n");
    g_assert_true(git_stage_paths(fx->dir, one, &error));
    g_assert_null(git_commit_staged(fx->dir, "# only a comment\n  \n", FALSE, &error));
    g_assert_error(error, G_IO_ERROR, G_IO_ERROR_INVALID_ARGUMENT);
    g_clear_error(&error);
    g_assert_null(git_commit_staged("/nonexistent-lookin-dir", "x", FALSE, &error));
    g_assert_nonnull(error);
    g_clear_error(&error);
}

static void test_no_identity(Fixture* fx, gconstpointer data) {
    (void)data;
    /* The test's own configuration may name someone: hide it */
    git_libgit2_opts(GIT_OPT_SET_SEARCH_PATH, GIT_CONFIG_LEVEL_GLOBAL, fx->dir);
    git_libgit2_opts(GIT_OPT_SET_SEARCH_PATH, GIT_CONFIG_LEVEL_XDG, fx->dir);
    git_libgit2_opts(GIT_OPT_SET_SEARCH_PATH, GIT_CONFIG_LEVEL_SYSTEM, fx->dir);
    put(fx, "a.txt", "a\n");
    const gchar* one[] = { "a.txt", NULL };
    GError* error = NULL;
    g_assert_true(git_stage_paths(fx->dir, one, &error));
    g_assert_null(git_commit_staged(fx->dir, "msg", FALSE, &error));
    g_assert_nonnull(error);
    g_assert_nonnull(strstr(error->message, "user.name"));
    g_clear_error(&error);
}

static void test_amend(Fixture* fx, gconstpointer data) {
    (void)data;
    put(fx, "a.txt", "a\n");
    const gchar* one[] = { "a.txt", NULL };
    commit_all(fx, one, "first");
    put(fx, "b.txt", "b\n");
    const gchar* two[] = { "b.txt", NULL };
    commit_all(fx, two, "second");

    put(fx, "c.txt", "c\n");
    const gchar* three[] = { "c.txt", NULL };
    GError* error = NULL;
    g_assert_true(git_stage_paths(fx->dir, three, &error));
    gchar* id = git_commit_staged(fx->dir, "second, amended", TRUE, &error);
    g_assert_no_error(error);
    g_free(id);
    gchar* msg = git_head_message(fx->dir);
    g_assert_cmpstr(msg, ==, "second, amended");
    g_free(msg);
    g_assert_cmpint(n_changes(fx), ==, 0);

    /* Two commits still: the amended one's parent is the first */
    git_object* head = NULL;
    g_assert_cmpint(git_revparse_single(&head, fx->repo, "HEAD^{commit}"), ==, 0);
    g_assert_cmpuint(git_commit_parentcount((git_commit*)head), ==, 1);
    git_commit* parent = NULL;
    g_assert_cmpint(git_commit_parent(&parent, (git_commit*)head, 0), ==, 0);
    g_assert_cmpstr(git_commit_message(parent), ==, "first\n");
    g_assert_cmpuint(git_commit_parentcount(parent), ==, 0);
    git_commit_free(parent);
    git_object_free(head);
}

static void test_clean_message(void) {
    gchar* m = git_stage_clean_message("\n\nsubject  \n\n\n# comment\nbody\n\n");
    g_assert_cmpstr(m, ==, "subject\n\nbody\n");
    g_free(m);
    m = git_stage_clean_message("# all comments\n");
    g_assert_cmpstr(m, ==, "");
    g_free(m);
    m = git_stage_clean_message(NULL);
    g_assert_cmpstr(m, ==, "");
    g_free(m);
}

/* The first libgit2 call of a process (libgit2 not set up yet) */
static void test_clean_message_first(void) {
    if (g_test_subprocess()) {
        gchar* m = git_stage_clean_message("subject\n");
        g_assert_cmpstr(m, ==, "subject\n");
        g_free(m);
        return;
    }
    g_test_trap_subprocess(NULL, 0, G_TEST_SUBPROCESS_DEFAULT);
    g_test_trap_assert_passed();
}

static void test_remote_commands(void) {
    const gchar* paths[] = { "a b.txt", "it's", NULL };
    gchar* s = git_stage_remote_command(paths);
    g_assert_cmpstr(s, ==, "git add -A -- 'a b.txt' 'it'\\''s' 2>&1");
    g_free(s);
    s = git_unstage_remote_command(paths);
    g_assert_cmpstr(s, ==, "git reset -q -- 'a b.txt' 'it'\\''s' 2>&1");
    g_free(s);
    s = git_discard_remote_command(paths);
    g_assert_cmpstr(s, ==, "git checkout -q -- 'a b.txt' 'it'\\''s' 2>&1");
    g_free(s);
    s = git_commit_remote_command(TRUE);
    g_assert_cmpstr(s, ==, "git commit -q --cleanup=strip --amend -F - 2>&1 && git rev-parse --short HEAD");
    g_free(s);
}

static void on_written(GObject* source, GAsyncResult* res, gpointer data) {
    (void)source;
    gchar** out = data;
    GError* error = NULL;
    *out = git_write_finish(res, &error);
    g_assert_no_error(error);
}

/* The same writes on a worker thread */
static void test_async(Fixture* fx, gconstpointer data) {
    (void)data;
    put(fx, "a.txt", "a\n");
    const gchar* one[] = { "a.txt", NULL };
    gchar* out = NULL;
    git_write_async(fx->dir, GIT_WRITE_STAGE, one, NULL, NULL, on_written, &out);
    while (out == NULL) g_main_context_iteration(NULL, TRUE);
    g_assert_cmpstr(out, ==, "");
    g_clear_pointer(&out, g_free);
    git_write_async(fx->dir, GIT_WRITE_COMMIT, NULL, "async", NULL, on_written, &out);
    while (out == NULL) g_main_context_iteration(NULL, TRUE);
    g_assert_cmpuint(strlen(out), >=, 7);
    g_clear_pointer(&out, g_free);
    git_write_async(fx->dir, GIT_WRITE_HEAD_MESSAGE, NULL, NULL, NULL, on_written, &out);
    while (out == NULL) g_main_context_iteration(NULL, TRUE);
    g_assert_cmpstr(out, ==, "async");
    g_free(out);
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add("/git_stage/first_commit", Fixture, NULL, fixture_setup, test_first_commit, fixture_teardown);
    g_test_add("/git_stage/stage_unstage_discard", Fixture, NULL, fixture_setup, test_stage_unstage_discard,
               fixture_teardown);
    g_test_add("/git_stage/commit_errors", Fixture, NULL, fixture_setup, test_commit_errors, fixture_teardown);
    g_test_add("/git_stage/amend", Fixture, NULL, fixture_setup, test_amend, fixture_teardown);
    g_test_add("/git_stage/async", Fixture, NULL, fixture_setup, test_async, fixture_teardown);
    g_test_add("/git_stage/no_identity", Fixture, "anonymous", fixture_setup, test_no_identity, fixture_teardown);
    g_test_add_func("/git_stage/clean_message", test_clean_message);
    g_test_add_func("/git_stage/clean_message_first", test_clean_message_first);
    g_test_add_func("/git_stage/remote_commands", test_remote_commands);
    return g_test_run();
}
