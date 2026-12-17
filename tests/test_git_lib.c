/* Unit tests for src/git/git_lib.c: work trees opened, patch lines printed
 * as git prints them, git's default date format. */
#include "git/git_lib.h"

#include <glib/gstdio.h>
#include <string.h>

static void print(GString* out, const git_diff_delta* delta, char origin, const gchar* content) {
    git_diff_line line;
    memset(&line, 0, sizeof line);
    line.origin = origin;
    line.content = content;
    line.content_len = strlen(content);
    g_assert_cmpint(git_lib_patch_line(delta, NULL, &line, out), ==, 0);
}

static void test_patch_line(void) {
    git_diff_delta delta;
    memset(&delta, 0, sizeof delta);
    GString* out = g_string_new(NULL);
    /* Empty on both sides: no "---" / "+++", up to the first empty row */
    print(out, &delta, GIT_DIFF_LINE_FILE_HDR, "diff --git a/e b/e\nnew file mode 100644\n--- /dev/null\n+++ b/e\n+++x\n\nafter\n");
    delta.new_file.size = 3;
    print(out, &delta, GIT_DIFF_LINE_FILE_HDR, "--- a/f\n+++ b/f\n");
    print(out, &delta, GIT_DIFF_LINE_HUNK_HDR, "@@ -1 +1 @@ \t\r\n");
    print(out, &delta, GIT_DIFF_LINE_DELETION, "old\n");
    print(out, &delta, GIT_DIFF_LINE_ADDITION, "new\n");
    print(out, &delta, GIT_DIFF_LINE_DEL_EOFNL, "\n\\ No newline at end of file\n");
    g_assert_cmpstr(out->str, ==,
                    "diff --git a/e b/e\nnew file mode 100644\n+++x\n"
                    "--- a/f\n+++ b/f\n"
                    "@@ -1 +1 @@\n"
                    "-old\n+new\n"
                    "\n\\ No newline at end of file\n");
    g_string_free(out, TRUE);
}

static gchar* date(gint64 time, gint offset) {
    git_time when = { .time = time, .offset = offset, .sign = offset < 0 ? '-' : '+' };
    return git_lib_signature_date(&when);
}

static void test_signature_date(void) {
    g_autofree gchar* a = date(1793883792, 60);
    g_assert_cmpstr(a, ==, "Thu Nov 5 14:03:12 2026 +0100");
    g_autofree gchar* b = date(0, -330);
    g_assert_cmpstr(b, ==, "Wed Dec 31 18:30:00 1969 -0530");
    g_autofree gchar* z = date(0, 0);
    g_assert_cmpstr(z, ==, "Thu Jan 1 00:00:00 1970 +0000");
    g_autofree gchar* c = date(G_MAXINT64, 0);
    g_assert_cmpstr(c, ==, "");
}

static void test_open(void) {
    g_autofree gchar* dir = g_dir_make_tmp("git_lib_test_XXXXXX", NULL);
    g_autofree gchar* work = g_build_filename(dir, "work", NULL);
    g_autofree gchar* bare = g_build_filename(dir, "bare.git", NULL);
    g_autofree gchar* sub = g_build_filename(work, "sub", NULL);
    git_lib_ready();
    git_repository* r = NULL;
    g_assert_cmpint(git_repository_init(&r, work, 0), ==, 0);
    git_repository_free(r);
    g_assert_cmpint(git_repository_init(&r, bare, 1), ==, 0);
    git_repository_free(r);
    g_mkdir(sub, 0700);
    r = git_lib_open(work);
    g_assert_nonnull(r);
    git_repository_free(r);
    g_assert_null(git_lib_open(sub)); /* no search upwards */
    g_assert_null(git_lib_open(bare));
    g_assert_null(git_lib_open(NULL));
    const gchar* rm_argv[] = { "rm", "-rf", dir, NULL };
    g_spawn_sync(NULL, (gchar**)rm_argv, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL, NULL, NULL, NULL, NULL);
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/git_lib/patch_line", test_patch_line);
    g_test_add_func("/git_lib/signature_date", test_signature_date);
    g_test_add_func("/git_lib/open", test_open);
    return g_test_run();
}
