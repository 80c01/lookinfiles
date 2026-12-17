/* Differential test: old C deep_search (c_*, git show <port>~1) vs the
 * Rust port. usage: run <rounds> <seed> <work dir>: each round builds a
 * random tree (nested folders, hidden names, names not UTF-8, empty files,
 * text with matches on several lines, binary files, symbolic links to
 * files, folders, loops and nothing, an unreadable folder and file, fixed
 * modification times) and runs random searches with both: names, patterns,
 * extensions, categories, exclusions, content (case, whole word, regex,
 * fuzzy), kinds, sizes, dates, hidden, one filesystem, depths; roots with
 * trailing separators, "", missing, a file; "/" at depth 1 and 2 (the
 * kernel's folders not entered); a cancelled search; queries refused. Half
 * of the searches are "remote": this test's own vfs_is_remote(),
 * vfs_spawn() and vfs_exec() (in place of src/core/vfs.c) run the find and
 * grep commands of the search here, in the folder, so the remote side runs
 * too (also a folder that cannot be entered and a spawn that fails);
 * run with EXTRA_LDFLAGS="-Wl,--wrap=vfs_is_remote,--wrap=vfs_spawn,--wrap=vfs_exec".
 * Compared: the state, every counter, the root and every hit with all its
 * fields, in order. */
#include "search/deep_search.h"

#include "core/ssh_process.h"
#include "core/vfs.h"

#include <glib/gstdio.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <utime.h>

DeepSearch* c_deep_search_new(const gchar* root, const DeepQuery* q);
void c_deep_search_free(DeepSearch* s);
const gchar* c_deep_search_root(const DeepSearch* s);
void c_deep_search_run(DeepSearch* s, GCancellable* cancel);
GPtrArray* c_deep_search_take(DeepSearch* s, DeepSearchProgress* progress);
void c_deep_hit_free(gpointer hit);
void c_deep_search_progress_clear(DeepSearchProgress* p);

/* --- A remote machine that is this one: "rmt:" + a local folder (linked
 * with EXTRA_LDFLAGS="-Wl,--wrap=vfs_is_remote,--wrap=vfs_spawn,--wrap=vfs_exec") --- */

gboolean __wrap_vfs_is_remote(const gchar* path);
SshProcess* __wrap_vfs_spawn(const gchar* path, const gchar* command, GError** error);
gboolean __wrap_vfs_exec(const gchar* path, const gchar* command, GBytes* input, GCancellable* cancel, gint* status,
                         GBytes** out, GError** error);

#define REMOTE "rmt:"

gboolean __wrap_vfs_is_remote(const gchar* path) {
    return path != NULL && g_str_has_prefix(path, REMOTE);
}

static GSubprocess* run_here(const gchar* path, const gchar* command, GSubprocessFlags flags) {
    if (strstr(path, "spawn-fails") != NULL) return NULL;
    GSubprocessLauncher* l = g_subprocess_launcher_new(flags);
    g_subprocess_launcher_set_cwd(l, path + strlen(REMOTE));
    /* the remote shell's cd failing: the command still runs, elsewhere */
    gchar* cmd = g_strdup_printf("cd \"$1\" 2>/dev/null || cd /no/such/dir 2>/dev/null; %s", command);
    const gchar* argv[] = {"/bin/sh", "-c", cmd, "sh", path + strlen(REMOTE), NULL};
    GSubprocess* p = g_file_test(path + strlen(REMOTE), G_FILE_TEST_IS_DIR) ? g_subprocess_launcher_spawnv(l, argv, NULL) : NULL;
    if (p == NULL) {
        /* a missing folder: the shell runs in / with nothing to list */
        g_subprocess_launcher_set_cwd(l, "/");
        gchar* none = g_strdup_printf("exit 1; %s", command);
        const gchar* argv2[] = {"/bin/sh", "-c", none, NULL};
        p = g_subprocess_launcher_spawnv(l, argv2, NULL);
        g_free(none);
    }
    g_free(cmd);
    g_object_unref(l);
    return p;
}

SshProcess* __wrap_vfs_spawn(const gchar* path, const gchar* command, GError** error) {
    (void)error;
    GSubprocess* p = run_here(path, command, G_SUBPROCESS_FLAGS_STDIN_PIPE | G_SUBPROCESS_FLAGS_STDOUT_PIPE | G_SUBPROCESS_FLAGS_STDERR_SILENCE);
    if (p == NULL) return NULL;
    SshProcess* sp = ssh_process_new_subprocess(p);
    g_object_unref(p);
    return sp;
}

gboolean __wrap_vfs_exec(const gchar* path, const gchar* command, GBytes* input, GCancellable* cancel, gint* status, GBytes** out,
                  GError** error) {
    (void)error;
    if (strstr(path, "grep-fails") != NULL) return FALSE;
    GSubprocess* p = run_here(path, command, G_SUBPROCESS_FLAGS_STDIN_PIPE | G_SUBPROCESS_FLAGS_STDOUT_PIPE | G_SUBPROCESS_FLAGS_STDERR_SILENCE);
    if (p == NULL) return FALSE;
    gboolean ok = g_subprocess_communicate(p, input, cancel, out, NULL, NULL);
    if (ok && status != NULL) *status = g_subprocess_get_exit_status(p);
    g_object_unref(p);
    return ok;
}

/* --- The tree --- */

static void put(const gchar* path, const gchar* data, gssize len, gint64 mtime) {
    g_file_set_contents(path, data, len, NULL);
    if (mtime > 0) {
        struct utimbuf times = {(time_t)mtime, (time_t)mtime};
        utime(path, &times);
    }
}

static void build_tree(GRand* rnd, const gchar* dir, gint depth) {
    static const gchar* const NAMES[] = {"a.c", "b.h", "README.md", ".hidden", "notes.txt", "x.tar.gz", "photo.png",
                                         "caf\xc3\xa9.c", "bad\xff.txt", "Makefile", "main.rs", "sub", "zz.py", "empty"};
    static const gchar* const TEXTS[] = {"int main(void) { return 0; }\nfoo bar\nFOO\n", "hello world\nfoobar foo\n",
                                         "", "no match here\n", "caf\xc3\xa9 foo\n\xff\xfe bad\n", "x foo y foo z foo\n"};
    gint n = g_rand_int_range(rnd, 0, 9);
    for (gint i = 0; i < n; i++) {
        const gchar* base = NAMES[g_rand_int_range(rnd, 0, G_N_ELEMENTS(NAMES))];
        gchar* name = g_rand_int_range(rnd, 0, 3) ? g_strdup(base) : g_strdup_printf("%d%s", i, base);
        gchar* path = g_build_filename(dir, name, NULL);
        gint64 mtime = 1000000000 + (gint64)g_rand_int_range(rnd, 0, 400) * 86400;
        gint k = g_rand_int_range(rnd, 0, 12);
        if (g_file_test(path, G_FILE_TEST_EXISTS) || g_file_test(path, G_FILE_TEST_IS_SYMLINK)) {
        } else if (k < 3 && depth < 4) {
            g_mkdir(path, 0755);
            build_tree(rnd, path, depth + 1);
            if (g_rand_int_range(rnd, 0, 12) == 0) g_chmod(path, 0); /* unreadable */
        } else if (k == 3) {
            static const gchar* const TARGETS[] = {"a.c", "..", ".", "/no/such", "sub"};
            if (symlink(TARGETS[g_rand_int_range(rnd, 0, 5)], path) != 0) {
            }
        } else if (k == 4) {
            gchar bin[300];
            for (guint b = 0; b < sizeof bin; b++) bin[b] = (gchar)g_rand_int_range(rnd, 0, 256);
            bin[10] = '\0';
            put(path, bin, sizeof bin, mtime);
        } else {
            GString* text = g_string_new(NULL);
            gint lines = g_rand_int_range(rnd, 1, 4);
            for (gint l = 0; l < lines; l++) g_string_append(text, TEXTS[g_rand_int_range(rnd, 0, G_N_ELEMENTS(TEXTS))]);
            put(path, text->str, (gssize)text->len, mtime);
            g_string_free(text, TRUE);
            if (g_rand_int_range(rnd, 0, 20) == 0) g_chmod(path, 0);
        }
        g_free(path);
        g_free(name);
    }
}

static void remove_tree(const gchar* path) {
    gchar* cmd = g_strdup_printf("chmod -R u+rwx '%s' 2>/dev/null; rm -rf '%s'", path, path);
    if (system(cmd) != 0) {
    }
    g_free(cmd);
}

/* --- Searches --- */

static void random_query(GRand* rnd, DeepQuery* q) {
    deep_query_init(q);
    static const gchar* const NAMES[] = {"a", "*.c", "?.h", "CAF", "foo", "[ab]*", ""};
    static const gchar* const EXTS[] = {"c, h", ".md", "tar.gz", "txt,py", "C"};
    static const gchar* const EXCL[] = {"sub", "*.txt", "sub/**", "1sub, 2sub", "**/a.c"};
    static const gchar* const CONTENT[] = {"foo", "FOO", "foo|bar", "caf\xc3\xa9", "f.o", "fbr", "(", "hello world", ""};
    if (g_rand_int_range(rnd, 0, 3) == 0) q->name = g_strdup(NAMES[g_rand_int_range(rnd, 0, G_N_ELEMENTS(NAMES))]);
    if (g_rand_int_range(rnd, 0, 5) == 0) q->extensions = g_strdup(EXTS[g_rand_int_range(rnd, 0, G_N_ELEMENTS(EXTS))]);
    if (g_rand_int_range(rnd, 0, 6) == 0) q->family = g_rand_int_range(rnd, 0, 6);
    if (g_rand_int_range(rnd, 0, 5) == 0) q->exclude = g_strdup(EXCL[g_rand_int_range(rnd, 0, G_N_ELEMENTS(EXCL))]);
    if (g_rand_int_range(rnd, 0, 2) == 0) {
        q->content = g_strdup(CONTENT[g_rand_int_range(rnd, 0, G_N_ELEMENTS(CONTENT))]);
        q->content_opts.match_case = g_rand_boolean(rnd);
        q->content_opts.whole_word = g_rand_int_range(rnd, 0, 3) == 0;
        gint mode = g_rand_int_range(rnd, 0, 4);
        q->content_opts.regex = mode == 1;
        q->content_opts.fuzzy = mode == 2;
    }
    q->kind = (DeepKind)g_rand_int_range(rnd, 0, 3);
    if (g_rand_int_range(rnd, 0, 6) == 0) q->min_size = g_rand_int_range(rnd, 0, 60);
    if (g_rand_int_range(rnd, 0, 6) == 0) q->max_size = g_rand_int_range(rnd, 0, 400);
    if (g_rand_int_range(rnd, 0, 6) == 0) q->after = 1000000000 + (gint64)g_rand_int_range(rnd, 0, 400) * 86400;
    if (g_rand_int_range(rnd, 0, 6) == 0) q->before = 1000000000 + (gint64)g_rand_int_range(rnd, 0, 400) * 86400;
    q->hidden = g_rand_int_range(rnd, 0, 3) == 0;
    q->one_filesystem = g_rand_int_range(rnd, 0, 4) == 0;
    q->max_depth = g_rand_int_range(rnd, 0, 3) == 0 ? g_rand_int_range(rnd, 1, 4) : 0;
}

static gchar* run_search(gboolean rust, const gchar* root, const DeepQuery* q, gboolean cancelled) {
    DeepSearch* s = rust ? deep_search_new(root, q) : c_deep_search_new(root, q);
    if (s == NULL) return g_strdup("NULL\n");
    GString* log = g_string_new(NULL);
    g_string_append_printf(log, "root [%s]\n", rust ? deep_search_root(s) : c_deep_search_root(s));
    GCancellable* cancel = g_cancellable_new();
    if (cancelled) g_cancellable_cancel(cancel);
    if (rust) deep_search_run(s, cancel);
    else c_deep_search_run(s, cancel);
    DeepSearchProgress p;
    memset(&p, 0x55, sizeof p);
    GPtrArray* hits = rust ? deep_search_take(s, &p) : c_deep_search_take(s, &p);
    g_string_append_printf(log,
                           "state %d dirs %" G_GUINT64_FORMAT " entries %" G_GUINT64_FORMAT " searched %" G_GUINT64_FORMAT
                           " bytes %" G_GUINT64_FORMAT " found %" G_GUINT64_FORMAT " unreadable %" G_GUINT64_FORMAT
                           " binary %" G_GUINT64_FORMAT " current %s\n",
                           p.state, p.dirs, p.entries, p.searched, p.bytes, p.found, p.unreadable, p.binary,
                           p.current ? p.current : "(null)");
    for (guint i = 0; hits != NULL && i < hits->len; i++) {
        DeepHit* h = hits->pdata[i];
        g_string_append_printf(log, "  %s d%d l%d %" G_GUINT64_FORMAT " %" G_GINT64_FORMAT " m%u+%d %d:%d:%d [%s]\n", h->path,
                               h->is_dir, h->is_link, h->is_dir ? 0 : h->size, h->mtime, h->matches, h->more, h->line,
                               h->column, h->length, h->text ? h->text : "(null)");
    }
    if (hits != NULL) g_ptr_array_unref(hits);
    if (rust) {
        deep_search_progress_clear(&p);
        g_string_append_printf(log, "again %p\n", (void*)deep_search_take(s, NULL));
        deep_search_free(s);
    } else {
        c_deep_search_progress_clear(&p);
        g_string_append_printf(log, "again %p\n", (void*)c_deep_search_take(s, NULL));
        c_deep_search_free(s);
    }
    g_object_unref(cancel);
    return g_string_free(log, FALSE);
}

static gint failures;
static glong compared, hits_seen;

static void same(const gchar* what, const gchar* ctx, gchar* c, gchar* r) {
    compared++;
    for (const gchar* p = c; (p = strstr(p, "\n  ")) != NULL; p++) hits_seen++;
    if (g_strcmp0(c, r) != 0 && failures++ < 5) {
        gsize i = 0;
        while (c && r && c[i] != '\0' && c[i] == r[i]) i++;
        gsize from = i > 300 ? i - 300 : 0;
        printf("DIFF %s %s at %zu\n  C:    %.900s\n  Rust: %.900s\n", what, ctx ? ctx : "-", i, c ? c + from : "(null)",
               r ? r + from : "(null)");
    }
    g_free(c);
    g_free(r);
}

int main(int argc, char** argv) {
    if (argc < 4) {
        fprintf(stderr, "usage: %s <rounds> <seed> <work dir>\n", argv[0]);
        return 2;
    }
    gint rounds = atoi(argv[1]);
    guint32 seed = (guint32)atoi(argv[2]);
    gchar* work = g_canonicalize_filename(argv[3], NULL);
    g_mkdir_with_parents(work, 0755);
    same("NULL", NULL, g_strdup_printf("%p %p", (void*)c_deep_search_new(NULL, NULL), (void*)c_deep_search_root(NULL)),
         g_strdup_printf("%p %p", (void*)deep_search_new(NULL, NULL), (void*)deep_search_root(NULL)));
    c_deep_search_free(NULL);
    deep_search_free(NULL);
    c_deep_search_run(NULL, NULL);
    deep_search_run(NULL, NULL);
    c_deep_hit_free(NULL);
    deep_hit_free(NULL);
    for (gint round = 0; round < rounds; round++) {
        GRand* rnd = g_rand_new_with_seed(seed * 100003u + (guint32)round);
        gchar* tree = g_strdup_printf("%s/t%d", work, round);
        remove_tree(tree);
        g_mkdir(tree, 0755);
        build_tree(rnd, tree, 0);
        for (gint k = 0; k < 6; k++) {
            DeepQuery q;
            random_query(rnd, &q);
            gchar* root;
            gint r = g_rand_int_range(rnd, 0, 30);
            gboolean remote = g_rand_boolean(rnd);
            if (r == 0) root = g_strdup(g_rand_boolean(rnd) ? "n/" : "no-such-relative-folder//");
            else if (r == 1) root = g_strdup_printf("%s///", tree);
            else if (r == 2) root = g_strdup(""); /* "." */
            else if (r == 3) root = g_strdup_printf("%s/no-such", tree);
            else if (r == 4) root = g_strdup_printf("%s/a.c", tree);
            else if (r == 5 && !remote) {
                root = g_strdup("/");
                q.max_depth = g_rand_int_range(rnd, 1, 3);
                g_free(q.content);
                q.content = NULL;
            } else if (r == 6 && remote) root = g_strdup_printf("%s/spawn-fails", tree);
            else if ((r == 7 || r == 8) && remote) {
                if (q.content == NULL || q.content[0] == '\0') {
                    g_free(q.content);
                    q.content = g_strdup("foo");
                }
                q.kind = DEEP_KIND_ANY;
                gchar* d = g_strdup_printf("%s/grep-fails", tree);
                g_mkdir(d, 0755);
                gchar* f = g_build_filename(d, "f.txt", NULL);
                put(f, "foo\n", -1, 0);
                g_free(f);
                root = d;
            } else root = g_strdup(tree);
            if (remote && root[0] != '\0') {
                gchar* rr = g_strconcat(REMOTE, root, NULL);
                g_free(root);
                root = rr;
            }
            gboolean cancelled = g_rand_int_range(rnd, 0, 15) == 0;
            gchar* ctx = g_strdup_printf("round %d search %d root %s", round, k, root);
            gchar* lc = run_search(FALSE, root, &q, cancelled);
            gchar* lr = run_search(TRUE, root, &q, cancelled);
            if (g_getenv("DEEP_DIFF_SHOW")) printf("%s\n%s\n", ctx, lc);
            same("search", ctx, lc, lr);
            g_free(ctx);
            g_free(root);
            deep_query_clear(&q);
        }
        if (!g_getenv("DEEP_DIFF_KEEP")) remove_tree(tree);
        g_free(tree);
        g_rand_free(rnd);
    }
    printf("%d rounds, %ld searches compared, %ld hits, %d differences\n", rounds, compared, hits_seen, failures);
    return failures != 0;
}
