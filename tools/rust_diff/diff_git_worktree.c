/* Differential test of git_worktree (tools/rust_difftest.sh
 * src/git/git_worktree.c): the old C (c_*) and the Rust read the same real
 * repositories, made here with git (fixed dates and identity).
 *
 * Each round makes a repository: files (text, CRLF, no newline at the end,
 * not UTF-8, binary with a NUL, sometimes one over GIT_CHANGE_MAX_SIZE,
 * names with spaces, UTF-8 and glob characters, in sub-folders), committed or not (an unborn
 * branch), then changed: edited, deleted, renamed (git mv, or by hand and
 * staged), staged, edited again after staging, a file made a symbolic link
 * (type change), untracked files and folders, ignored files, sometimes a
 * merge conflict. Compared: git_read_changes() with a limit of 0 to 5 and
 * more NULL or not, with a cancelled cancellable; git_count_changes()
 * (cancelled too); git_change_patch() of every path in each group, of a
 * path that is not changed, "", NULL; the same on a sub-folder, a missing
 * folder, a bare repository, NULL; git_change_group_title() of every group
 * and of out-of-range ones.
 *
 * usage: run <rounds> <seed> <work dir> */
#include "git/git_worktree.h"

#include <glib/gstdio.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

void c_git_change_free(gpointer change);
GPtrArray* c_git_read_changes(const gchar* root, guint max, GCancellable* cancellable, gboolean* more);
gint c_git_count_changes(const gchar* root, GCancellable* cancellable);
gchar* c_git_change_patch(const gchar* root, const gchar* path, GitChangeGroup group);
const gchar* c_git_change_group_title(GitChangeGroup group);

static GRand* rnd;

static gint pick(gint n) {
    return g_rand_int_range(rnd, 0, n);
}

static void git(const gchar* dir, const gchar* a, const gchar* b, const gchar* c, const gchar* d) {
    const gchar* argv[] = { "git", "-c", "core.autocrlf=false", "-c", "commit.gpgsign=false", a, b, c, d, NULL };
    gint status = 0;
    g_spawn_sync(dir, (gchar**)argv, NULL, G_SPAWN_SEARCH_PATH | G_SPAWN_STDOUT_TO_DEV_NULL | G_SPAWN_STDERR_TO_DEV_NULL,
                 NULL, NULL, NULL, NULL, &status, NULL);
}

static const gchar* const NAMES[] = { "a.txt", "b.c", "dir/c.md", "dir/sub/d.txt", "with space.txt", "été.txt",
                                      "bin.dat", "e", "dir/f.h", "z/y/x.txt", "a[1].txt", "q?.txt", "dir/*.c" };

static void write_random(const gchar* root, const gchar* name) {
    gchar* path = g_build_filename(root, name, NULL);
    gchar* parent = g_path_get_dirname(path);
    g_mkdir_with_parents(parent, 0755);
    g_free(parent);
    g_unlink(path);
    GString* s = g_string_new(NULL);
    gint kind = pick(12);
    if (kind == 0) {
        for (gint i = 0; i < 40; i++) g_string_append_c(s, (gchar)pick(256));
        g_string_append_c(s, '\0');
    } else if (kind == 1 && pick(10) == 0) {
        for (gint i = 0; i < 4 * 1024 * 1024 + 10; i += 64) g_string_append(s, "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcde\n");
    } else {
        gint lines = pick(30);
        for (gint i = 0; i < lines; i++) {
            switch (pick(8)) {
            case 0: g_string_append(s, "line \xff\xfe bad\n"); break;
            case 1: g_string_append_printf(s, "crlf %d\r\n", pick(5)); break;
            case 2: g_string_append(s, "été ☃\n"); break;
            default: g_string_append_printf(s, "line %d\n", pick(8)); break;
            }
        }
        if (pick(4) == 0) g_string_append(s, "no newline");
    }
    g_file_set_contents(path, s->str, (gssize)s->len, NULL);
    g_string_free(s, TRUE);
    g_free(path);
}

static void make_repo(const gchar* root) {
    gchar* rm[] = { "rm", "-rf", (gchar*)root, NULL };
    g_spawn_sync(NULL, rm, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL, NULL, NULL, NULL, NULL);
    g_mkdir_with_parents(root, 0755);
    git(root, "init", "-q", "-b", "main");
    git(root, "config", "user.name", "T", NULL);
    git(root, "config", "user.email", "t@e", NULL);
    for (gint n = pick(8); n > 0; n--) write_random(root, NAMES[pick(G_N_ELEMENTS(NAMES))]);
    if (pick(3) == 0) {
        gchar* ign = g_build_filename(root, ".gitignore", NULL);
        g_file_set_contents(ign, "*.log\nign/\n", -1, NULL);
        g_free(ign);
    }
    gboolean committed = pick(5) != 0;
    if (committed) {
        git(root, "add", "-A", NULL, NULL);
        git(root, "commit", "-q", "-m", "one");
    }
    if (committed && pick(6) == 0) { /* a conflict */
        git(root, "checkout", "-q", "-b", "other");
        write_random(root, "a.txt");
        git(root, "add", "-A", NULL, NULL);
        git(root, "commit", "-q", "-m", "other");
        git(root, "checkout", "-q", "main", NULL);
        write_random(root, "a.txt");
        git(root, "add", "-A", NULL, NULL);
        git(root, "commit", "-q", "-m", "main");
        git(root, "merge", "-q", "other", NULL);
    }
    for (gint n = pick(10); n > 0; n--) {
        const gchar* name = NAMES[pick(G_N_ELEMENTS(NAMES))];
        gchar* path = g_build_filename(root, name, NULL);
        switch (pick(9)) {
        case 0: g_unlink(path); break;
        case 1: {
            gchar* to = g_strdup_printf("moved%d.txt", pick(3));
            git(root, "mv", "-k", name, to);
            g_free(to);
            break;
        }
        case 2: git(root, "add", "-A", NULL, NULL); break;
        case 3: git(root, "add", "--", name, NULL); break;
        case 4: {
            g_unlink(path);
            symlink("a.txt", path);
            break;
        }
        case 5: {
            gchar* p = g_strdup_printf("new%d/n%d.txt", pick(2), pick(3));
            write_random(root, p);
            g_free(p);
            break;
        }
        case 6: write_random(root, pick(2) ? "x.log" : "ign/y.txt"); break;
        case 7: git(root, "rm", "-q", "--cached", name); break;
        default: write_random(root, name); break;
        }
        g_free(path);
    }
}

static void dump_changes(GString* out, GPtrArray* a, gboolean more) {
    if (a == NULL) {
        g_string_append(out, " NULL");
        return;
    }
    g_string_append_printf(out, " n=%u more=%d", a->len, more);
    for (guint i = 0; i < a->len; i++) {
        GitChange* c = a->pdata[i];
        g_string_append_printf(out, "\n  [%s|%s|%d|%c|%d|%d]", c->path, c->old_path ? c->old_path : "(null)", c->group,
                               c->status, c->added, c->removed);
    }
}

static void run(int side, const gchar* root, GPtrArray* paths, GString* out) {
    GPtrArray* (*read)(const gchar*, guint, GCancellable*, gboolean*) = side ? git_read_changes : c_git_read_changes;
    gint (*count)(const gchar*, GCancellable*) = side ? git_count_changes : c_git_count_changes;
    gchar* (*patch)(const gchar*, const gchar*, GitChangeGroup) = side ? git_change_patch : c_git_change_patch;
    void (*change_free)(gpointer) = side ? git_change_free : c_git_change_free;
    GCancellable* cancelled = g_cancellable_new();
    g_cancellable_cancel(cancelled);
    for (guint max = 0; max <= 5; max++) {
        gboolean more = 7;
        GPtrArray* a = read(root, max, NULL, max % 2 ? &more : NULL);
        g_string_append_printf(out, "\nread %u:", max);
        dump_changes(out, a, more);
        if (a != NULL) {
            /* free with the side's own free function */
            g_ptr_array_set_free_func(a, change_free);
            g_ptr_array_unref(a);
        }
    }
    gboolean more = 7;
    GPtrArray* a = read(root, 0, cancelled, &more);
    g_string_append_printf(out, "\nread cancelled: %p %d", (void*)a, more);
    g_string_append_printf(out, "\ncount %d %d", count(root, NULL), count(root, cancelled));
    for (guint i = 0; i < paths->len; i++) {
        for (int g = 0; g < 4; g++) {
            gchar* p = patch(root, paths->pdata[i], (GitChangeGroup)g);
            g_string_append_printf(out, "\npatch %s %d: %s", (gchar*)paths->pdata[i], g, p ? p : "(NULL)");
            g_free(p);
        }
    }
    gchar* p = patch(root, NULL, GIT_CHANGE_STAGED);
    gchar* q = patch(root, "", GIT_CHANGE_UNSTAGED);
    g_string_append_printf(out, "\npatch NULL/empty %p %p", (void*)p, (void*)q);
    g_object_unref(cancelled);
}

int main(int argc, char** argv) {
    if (argc < 4) {
        fprintf(stderr, "usage: %s <rounds> <seed> <work dir>\n", argv[0]);
        return 2;
    }
    gint rounds = atoi(argv[1]);
    rnd = g_rand_new_with_seed((guint32)atoi(argv[2]));
    gchar* work = g_canonicalize_filename(argv[3], NULL);
    g_mkdir_with_parents(work, 0755);
    g_setenv("GIT_AUTHOR_DATE", "2026-01-02T03:04:05Z", TRUE);
    g_setenv("GIT_COMMITTER_DATE", "2026-01-02T03:04:05Z", TRUE);
    g_setenv("GIT_CONFIG_NOSYSTEM", "1", TRUE);
    g_setenv("HOME", work, TRUE);
    gchar* root = g_build_filename(work, "repo", NULL);
    gchar* bare = g_build_filename(work, "bare.git", NULL);
    git(work, "init", "-q", "--bare", bare);
    gint differences = 0, comparisons = 0;
    gboolean verbose = g_getenv("DIFF_VERBOSE") != NULL;
    for (gint round = 0; round < rounds; round++) {
        make_repo(root);
        GPtrArray* paths = g_ptr_array_new_with_free_func(g_free);
        GPtrArray* all = c_git_read_changes(root, 0, NULL, NULL);
        for (guint i = 0; all != NULL && i < all->len; i++) {
            GitChange* c = all->pdata[i];
            g_ptr_array_add(paths, g_strdup(c->path));
            if (c->old_path != NULL) g_ptr_array_add(paths, g_strdup(c->old_path));
        }
        if (all != NULL) g_ptr_array_unref(all);
        g_ptr_array_add(paths, g_strdup("not-changed-anywhere.txt"));
        g_ptr_array_add(paths, g_strdup(NAMES[pick(G_N_ELEMENTS(NAMES))]));
        gchar* sub = g_build_filename(root, "dir", NULL);
        gchar* missing = g_build_filename(work, "missing", NULL);
        const gchar* roots[] = { root, sub, missing, bare, NULL };
        for (guint r = 0; r < G_N_ELEMENTS(roots); r++) {
            GString* outs[2];
            for (int side = 0; side < 2; side++) {
                outs[side] = g_string_new(NULL);
                run(side, roots[r], paths, outs[side]);
            }
            comparisons++;
            if (verbose && r == 0) printf("round %d:%s\n", round, outs[0]->str);
            if (strcmp(outs[0]->str, outs[1]->str) != 0) {
                differences++;
                printf("DIFF round %d root %u\n--- C:%s\n--- Rust:%s\n", round, r, outs[0]->str, outs[1]->str);
            }
            g_string_free(outs[0], TRUE);
            g_string_free(outs[1], TRUE);
        }
        g_free(sub);
        g_free(missing);
        g_ptr_array_unref(paths);
    }
    for (int g = -1; g < 5; g++) {
        comparisons++;
        if (g_strcmp0(c_git_change_group_title((GitChangeGroup)g), git_change_group_title((GitChangeGroup)g)) != 0) {
            differences++;
            printf("DIFF title %d\n", g);
        }
    }
    printf("%d rounds, %d comparisons, %d differences\n", rounds, comparisons, differences);
    return differences == 0 ? 0 : 1;
}
