/* Differential test of git_lib (tools/rust_difftest.sh src/git/git_lib.c):
 * the old C (c_git_lib_*) and the Rust (git_lib_*) on the same random
 * inputs. git_lib_open() on NULL, missing paths, a plain folder, a file,
 * work trees, their subfolders and .git, a bare repository; patch lines of
 * every origin (and unknown ones) with random content (blanks at the end,
 * NUL bytes, file headers with "---" / "+++" rows and empty rows, sizes 0
 * or not on either side); short ids of blobs, trees and commits of a
 * repository with up to thousands of objects; signature dates of random
 * times and offsets (extremes, out-of-range times; those the old C read a
 * NULL time for are skipped). Every result must be the same.
 *
 * usage: run <rounds> <seed> */
#include "git/git_lib.h"

#include <glib/gstdio.h>
#include <string.h>

void c_git_lib_ready(void);
git_repository* c_git_lib_open(const gchar* root);
int c_git_lib_patch_line(const git_diff_delta* delta, const git_diff_hunk* hunk, const git_diff_line* line, void* data);
gchar* c_git_lib_short_id(const git_object* obj);
gchar* c_git_lib_signature_date(const git_time* when);

static GRand* rnd;
static guint64 checks, differences;

static gint pick(gint n) {
    return g_rand_int_range(rnd, 0, n);
}

static void same(const gchar* what, guint round, const gchar* c, const gchar* r) {
    checks++;
    if (g_strcmp0(c, r) != 0) {
        differences++;
        if (differences < 20) g_print("DIFF %s round %u\n  C:    %s\n  Rust: %s\n", what, round, c, r);
    }
}

static gchar* tmp;
static GPtrArray* paths;   /* candidates for git_lib_open() */
static git_repository* big; /* objects for short ids */
static GArray* oids;

static gchar* describe_repo(git_repository* repo) {
    if (repo == NULL) return g_strdup("NULL");
    gchar* d = g_strdup_printf("repo %s bare=%d", git_repository_workdir(repo) != NULL ? git_repository_workdir(repo) : "-",
                               git_repository_is_bare(repo));
    git_repository_free(repo);
    return d;
}

static void test_open(guint round) {
    const gchar* p = pick(10) == 0 ? NULL : g_ptr_array_index(paths, pick((gint)paths->len));
    gchar* c = describe_repo(c_git_lib_open(p));
    gchar* r = describe_repo(git_lib_open(p));
    same("open", round, c, r);
    g_free(c);
    g_free(r);
}

static const char origins[] = { GIT_DIFF_LINE_CONTEXT, GIT_DIFF_LINE_ADDITION, GIT_DIFF_LINE_DELETION,
                                GIT_DIFF_LINE_CONTEXT_EOFNL, GIT_DIFF_LINE_ADD_EOFNL, GIT_DIFF_LINE_DEL_EOFNL,
                                GIT_DIFF_LINE_FILE_HDR, GIT_DIFF_LINE_HUNK_HDR, GIT_DIFF_LINE_BINARY, 'x', 0 };

static const gchar* rows[] = { "diff --git a/f b/f", "--- a/f", "+++ b/f", "new file mode 100644",
                               "index 0000000..e69de29", "", "---x", "+++", "--- ", "deleted file mode 100644" };

static void content(GString* s, char origin) {
    gint kind = pick(4);
    if (origin == GIT_DIFF_LINE_FILE_HDR && kind < 3) {
        for (gint i = pick(7); i > 0; i--) {
            g_string_append(s, rows[pick(G_N_ELEMENTS(rows))]);
            if (pick(8) > 0) g_string_append_c(s, '\n');
        }
        if (pick(6) == 0) g_string_append_len(s, "a\0b\n", 4);
        return;
    }
    static const char alphabet[] = "ab @-+\t\n\r\v\f \0é";
    for (gint i = pick(kind == 0 ? 200 : 20); i > 0; i--) g_string_append_c(s, alphabet[pick(sizeof alphabet - 1)]);
    if (pick(3) == 0) g_string_append(s, "@@ -1,2 +1,3 @@ fn()");
    for (gint i = pick(4); i > 0; i--) g_string_append_c(s, " \t\n\r\v\f"[pick(6)]);
}

static void test_patch(guint round) {
    git_diff_delta delta;
    memset(&delta, 0, sizeof delta);
    static const git_object_size_t sizes[] = { 0, 0, 1, 12345 };
    delta.old_file.size = sizes[pick(4)];
    delta.new_file.size = sizes[pick(4)];
    GString* text[2] = { g_string_new(NULL), g_string_new(NULL) };
    for (gint n = pick(6) + 1; n > 0; n--) {
        git_diff_line line;
        memset(&line, 0, sizeof line);
        line.origin = origins[pick(G_N_ELEMENTS(origins))];
        GString* s = g_string_new(NULL);
        content(s, line.origin);
        line.content = s->str;
        line.content_len = s->len;
        if (pick(10) == 0 && line.content_len > 0) line.content_len--; /* not the whole text */
        gint rc = c_git_lib_patch_line(&delta, NULL, &line, text[0]);
        gint rr = git_lib_patch_line(&delta, NULL, &line, text[1]);
        g_string_append_printf(text[0], "|%d|", rc);
        g_string_append_printf(text[1], "|%d|", rr);
        g_string_free(s, TRUE);
    }
    gchar* c = g_strescape(text[0]->str, NULL);
    gchar* r = g_strescape(text[1]->str, NULL);
    same("patch_line", round, c, r);
    g_free(c);
    g_free(r);
    g_string_free(text[0], TRUE);
    g_string_free(text[1], TRUE);
}

static void test_short_id(guint round) {
    git_oid* id = &g_array_index(oids, git_oid, pick((gint)oids->len));
    git_object* obj = NULL;
    if (git_object_lookup(&obj, big, id, GIT_OBJECT_ANY) != 0) g_error("lookup");
    gchar* c = c_git_lib_short_id(obj);
    gchar* r = git_lib_short_id(obj);
    same("short_id", round, c, r);
    g_free(c);
    g_free(r);
    git_object_free(obj);
}

static void test_date(guint round) {
    git_time when = { 0 };
    static const gint64 times[] = { 0, -1, 1, 1772353800, 253402300799, 253402300800, -62135596800, -62135596801,
                                    G_MAXINT64, G_MININT64, 951782400, 4102444799 };
    switch (pick(3)) {
    case 0: when.time = times[pick(G_N_ELEMENTS(times))]; break;
    case 1: when.time = (gint64)g_rand_double_range(rnd, -7e10, 2.6e11); break;
    default: when.time = (gint64)g_rand_int(rnd) - G_MAXINT32; break;
    }
    static const gint offsets[] = { 0, 60, -60, 330, -330, 345, 840, -720, 1, -1, 59, -59, 1439, -1439, 1440, 6000, 99999 };
    when.offset = pick(2) ? offsets[pick(G_N_ELEMENTS(offsets))] : pick(3000) - 1500;
    when.sign = when.offset < 0 ? '-' : '+';
    /* The old C read a NULL time when the time does not fit in that zone */
    GDateTime* utc = g_date_time_new_from_unix_utc(when.time);
    if (utc != NULL) {
        GTimeZone* tz = g_time_zone_new_offset(when.offset * 60);
        GDateTime* t = g_date_time_to_timezone(utc, tz);
        g_time_zone_unref(tz);
        g_date_time_unref(utc);
        if (t == NULL) return;
        g_date_time_unref(t);
    }
    gchar* c = c_git_lib_signature_date(&when);
    gchar* r = git_lib_signature_date(&when);
    same("signature_date", round, c, r);
    g_free(c);
    g_free(r);
}

static gchar* in_tmp(const gchar* name) {
    return g_build_filename(tmp, name, NULL);
}

static void setup(void) {
    git_lib_ready();
    c_git_lib_ready();
    tmp = g_dir_make_tmp("diff-git-lib-XXXXXX", NULL);
    paths = g_ptr_array_new_with_free_func(g_free);
    git_repository* r = NULL;
    gchar* work = in_tmp("work");
    if (git_repository_init(&r, work, 0) != 0) g_error("init");
    git_repository_free(r);
    gchar* bare = in_tmp("bare.git");
    if (git_repository_init(&r, bare, 1) != 0) g_error("init bare");
    git_repository_free(r);
    gchar* sub = g_build_filename(work, "sub", "deeper", NULL);
    g_mkdir_with_parents(sub, 0700);
    gchar* plain = in_tmp("plain");
    g_mkdir_with_parents(plain, 0700);
    gchar* file = in_tmp("file.txt");
    g_file_set_contents(file, "x", -1, NULL);
    g_ptr_array_add(paths, g_strdup(work));
    g_ptr_array_add(paths, g_strconcat(work, "/", NULL));
    g_ptr_array_add(paths, g_build_filename(work, ".git", NULL));
    g_ptr_array_add(paths, g_strdup(sub));
    g_ptr_array_add(paths, g_build_filename(work, "sub", NULL));
    g_ptr_array_add(paths, g_strdup(bare));
    g_ptr_array_add(paths, g_strdup(plain));
    g_ptr_array_add(paths, g_strdup(file));
    g_ptr_array_add(paths, in_tmp("missing"));
    g_ptr_array_add(paths, g_strdup(""));
    g_ptr_array_add(paths, g_strdup("relative/path"));

    /* A repository with many blobs, trees and commits */
    if (git_repository_open(&big, work) != 0) g_error("open");
    oids = g_array_new(FALSE, FALSE, sizeof(git_oid));
    git_signature* sig = NULL;
    git_signature_new(&sig, "T", "t@example.org", 1772353800, 60);
    git_oid parent;
    gboolean has_parent = FALSE;
    for (guint i = 0; i < 3000; i++) {
        gchar* body = g_strdup_printf("blob %u", i);
        git_oid id;
        git_blob_create_from_buffer(&id, big, body, strlen(body));
        g_array_append_val(oids, id);
        g_free(body);
        if (i % 100 == 0) {
            git_treebuilder* tb = NULL;
            git_treebuilder_new(&tb, big, NULL);
            git_treebuilder_insert(NULL, tb, "f", &id, GIT_FILEMODE_BLOB);
            git_oid tree_id;
            git_treebuilder_write(&tree_id, tb);
            git_treebuilder_free(tb);
            g_array_append_val(oids, tree_id);
            git_tree* tree = NULL;
            git_tree_lookup(&tree, big, &tree_id);
            git_commit* p = NULL;
            if (has_parent) git_commit_lookup(&p, big, &parent);
            const git_commit* parents[] = { p };
            git_oid cid;
            git_commit_create(&cid, big, NULL, sig, sig, NULL, "msg", tree, has_parent ? 1 : 0, parents);
            g_array_append_val(oids, cid);
            parent = cid;
            has_parent = TRUE;
            if (p != NULL) git_commit_free(p);
            git_tree_free(tree);
        }
    }
    git_signature_free(sig);
    g_free(work);
    g_free(bare);
    g_free(sub);
    g_free(plain);
    g_free(file);
}

int main(int argc, char** argv) {
    if (argc < 3) {
        g_printerr("usage: run <rounds> <seed>\n");
        return 2;
    }
    guint rounds = (guint)atoi(argv[1]);
    rnd = g_rand_new_with_seed((guint32)atoi(argv[2]));
    setup();
    for (guint round = 0; round < rounds; round++) {
        test_open(round);
        test_patch(round);
        test_short_id(round);
        test_date(round);
    }
    git_repository_free(big);
    const gchar* rm_argv[] = { "rm", "-rf", tmp, NULL };
    g_spawn_sync(NULL, (gchar**)rm_argv, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL, NULL, NULL, NULL, NULL);
    g_print("%u rounds, %" G_GUINT64_FORMAT " checks, %" G_GUINT64_FORMAT " differences\n", rounds, checks, differences);
    return differences == 0 ? 0 : 1;
}
