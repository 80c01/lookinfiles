/* Differential test: old C git_mirror (c_*, git show <port>~1) vs the Rust
 * port. usage: run <rounds> <seed> <work dir>, linked with
 * EXTRA_LDFLAGS="-Wl,--wrap=vfs_spawn,--wrap=vfs_exec": this test's
 * vfs_spawn() and vfs_exec() run the commands here, in the folder named
 * after "/rmt", so the remote side runs for real. Each round compares:
 * listings (records cut short, without spaces, empty paths, the same path
 * twice) parsed by both; ustar archives made here (GNU long names, the
 * prefix field, "./", "..", absolute paths, folders, links and other
 * types, sizes with odd digits, a file where a folder must go, cut short
 * in a header or in data, no end blocks, a cancelled read) extracted by
 * both into their own folders: the result, the files written, the error
 * and the whole tree written; the mirror roots of random paths; then a
 * real repository (git with fixed dates) brought to the mirror by both,
 * each from an empty cache: a first sync, a file of the copy removed, the
 * repository changed (commits, packed refs, gc, files gone), a second sync,
 * a sync with nothing new; not a repository; a tar that cannot start; the
 * HEAD blob of files of the repository, of a file it does not have, and
 * outside it. Compared after each sync: the result, the files copied, the
 * error and the whole copy (paths, contents and the manifest). */
#include "git/git_mirror.h"

#include "core/ssh_process.h"
#include "git/git_remote.h"

#include <glib/gstdio.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

GHashTable* c_git_mirror_parse_listing(const gchar* data, gsize len);
gboolean c_git_mirror_extract(GInputStream* in, const gchar* dir, GCancellable* cancel, guint* files, GError** error);
gchar* c_git_mirror_root(const gchar* top);
gboolean c_git_mirror_sync(const gchar* top, GCancellable* cancel, guint* copied, GError** error);
gchar* c_git_mirror_head_blob(const gchar* path, gsize* len, GCancellable* cancel);

/* --- A remote machine that is this one: "/rmt" + a local folder --- */

#define REMOTE "/rmt" /* absolute, as remote paths are */

SshProcess* __wrap_vfs_spawn(const gchar* path, const gchar* command, GError** error);
gboolean __wrap_vfs_exec(const gchar* path, const gchar* command, GBytes* input, GCancellable* cancel, gint* status,
                         GBytes** out, GError** error);

static gboolean tar_fails;

static GSubprocess* run_here(const gchar* path, const gchar* command) {
    const gchar* dir = g_str_has_prefix(path, REMOTE) ? path + strlen(REMOTE) : path;
    GSubprocessLauncher* l = g_subprocess_launcher_new(G_SUBPROCESS_FLAGS_STDIN_PIPE | G_SUBPROCESS_FLAGS_STDOUT_PIPE |
                                                       G_SUBPROCESS_FLAGS_STDERR_SILENCE);
    g_subprocess_launcher_set_cwd(l, g_file_test(dir, G_FILE_TEST_IS_DIR) ? dir : "/");
    gchar* cmd = g_file_test(dir, G_FILE_TEST_IS_DIR) ? g_strdup(command) : g_strdup_printf("exit 1; %s", command);
    const gchar* argv[] = {"/bin/sh", "-c", cmd, NULL};
    GSubprocess* p = g_subprocess_launcher_spawnv(l, argv, NULL);
    g_free(cmd);
    g_object_unref(l);
    return p;
}

SshProcess* __wrap_vfs_spawn(const gchar* path, const gchar* command, GError** error) {
    if (tar_fails) {
        g_set_error_literal(error, G_IO_ERROR, G_IO_ERROR_FAILED, "no connection");
        return NULL;
    }
    GSubprocess* p = run_here(path, command);
    SshProcess* sp = ssh_process_new_subprocess(p);
    g_object_unref(p);
    return sp;
}

gboolean __wrap_vfs_exec(const gchar* path, const gchar* command, GBytes* input, GCancellable* cancel, gint* status,
                         GBytes** out, GError** error) {
    GSubprocess* p = run_here(path, command);
    GBytes* none = g_bytes_new_static("", 0); /* stdin is a pipe: some input, maybe empty */
    gboolean ok = g_subprocess_communicate(p, input != NULL ? input : none, cancel, out, NULL, error);
    g_bytes_unref(none);
    if (ok && status != NULL) *status = g_subprocess_get_exit_status(p);
    g_object_unref(p);
    return ok;
}

/* --- Helpers --- */

static gint failures;
static glong compared;

static void same(const gchar* what, const gchar* ctx, gchar* c, gchar* r) {
    compared++;
    if (g_strcmp0(c, r) != 0 && failures++ < 5) {
        gsize i = 0;
        while (c && r && c[i] != '\0' && c[i] == r[i]) i++;
        gsize from = i > 300 ? i - 300 : 0;
        printf("DIFF %s %s at %zu\n  C:    %.1200s\n  Rust: %.1200s\n", what, ctx ? ctx : "-", i, c ? c + from : "(null)",
               r ? r + from : "(null)");
    }
    g_free(c);
    g_free(r);
}

static void sh(const gchar* fmt, ...) G_GNUC_PRINTF(1, 2);
static void sh(const gchar* fmt, ...) {
    va_list ap;
    va_start(ap, fmt);
    gchar* cmd = g_strdup_vprintf(fmt, ap);
    va_end(ap);
    if (system(cmd) != 0 && g_getenv("MIRROR_DIFF_SHOW")) fprintf(stderr, "failed: %s\n", cmd);
    g_free(cmd);
}

static gint compare_strs(gconstpointer a, gconstpointer b) {
    return strcmp(*(const gchar* const*)a, *(const gchar* const*)b);
}

/* Every file and folder below dir with the checksum of each file */
static void list_tree(GString* out, const gchar* dir, const gchar* rel) {
    gchar* path = rel[0] ? g_build_filename(dir, rel, NULL) : g_strdup(dir);
    GDir* d = g_dir_open(path, 0, NULL);
    if (d == NULL) {
        gchar* text = NULL;
        gsize len = 0;
        if (g_file_get_contents(path, &text, &len, NULL)) {
            gchar* sum = g_compute_checksum_for_data(G_CHECKSUM_MD5, (const guchar*)text, len);
            g_string_append_printf(out, "  %s %zu %s\n", rel, len, sum);
            g_free(sum);
            g_free(text);
        } else if (rel[0]) {
            g_string_append_printf(out, "  %s ?\n", rel);
        }
        g_free(path);
        return;
    }
    GPtrArray* names = g_ptr_array_new_with_free_func(g_free);
    const gchar* n;
    while ((n = g_dir_read_name(d)) != NULL) g_ptr_array_add(names, g_strdup(n));
    g_dir_close(d);
    g_ptr_array_sort(names, compare_strs);
    if (rel[0]) g_string_append_printf(out, "  %s/\n", rel);
    for (guint i = 0; i < names->len; i++) {
        gchar* sub = rel[0] ? g_strconcat(rel, "/", names->pdata[i], NULL) : g_strdup(names->pdata[i]);
        list_tree(out, dir, sub);
        g_free(sub);
    }
    g_ptr_array_unref(names);
    g_free(path);
}

static gchar* error_text(const GError* e) {
    return e ? g_strdup_printf("%s %d [%s]", g_quark_to_string(e->domain), e->code, e->message) : g_strdup("-");
}

/* --- Listings --- */

static gchar* dump_table(GHashTable* t) {
    GPtrArray* lines = g_ptr_array_new_with_free_func(g_free);
    GHashTableIter it;
    gpointer k, v;
    g_hash_table_iter_init(&it, t);
    while (g_hash_table_iter_next(&it, &k, &v)) g_ptr_array_add(lines, g_strdup_printf("[%s]=[%s]", (gchar*)k, (gchar*)v));
    g_ptr_array_sort(lines, compare_strs);
    GString* s = g_string_new(NULL);
    for (guint i = 0; i < lines->len; i++) g_string_append_printf(s, "%s\n", (gchar*)lines->pdata[i]);
    g_ptr_array_unref(lines);
    g_hash_table_destroy(t);
    return g_string_free(s, FALSE);
}

static void random_listing(GRand* rnd, GString* out) {
    static const gchar* const RECS[] = {"12 1700000000.5 HEAD", "0 1.0 refs/heads/main", "3 4 a b", "nospace", "one space",
                                        "1 2 ", "5 6 HEAD", "7 8 objects/pack/x.pack", " 1 2", "  ", "9 9 caf\xc3\xa9"};
    gint n = g_rand_int_range(rnd, 0, 8);
    for (gint i = 0; i < n; i++) {
        g_string_append(out, RECS[g_rand_int_range(rnd, 0, G_N_ELEMENTS(RECS))]);
        if (i < n - 1 || g_rand_int_range(rnd, 0, 4)) g_string_append_c(out, '\0');
    }
}

/* --- Archives --- */

static void header(GString* tar, GRand* rnd, const gchar* name, gchar type, guint64 size, gboolean garbage_size) {
    guchar h[512];
    memset(h, 0, sizeof h);
    gsize len = strlen(name);
    if (len > 100 && len < 255 && (g_rand_boolean(rnd) || g_str_has_suffix(name, "/file"))) {
        /* split at a slash into prefix / name when it fits */
        const gchar* slash = strchr(name + (len > 100 ? len - 100 : 0), '/');
        if (slash != NULL && (gsize)(slash - name) <= 155) {
            memcpy(h + 345, name, (gsize)(slash - name));
            strncpy((gchar*)h, slash + 1, 100);
        } else {
            memcpy(h, name, 100);
        }
    } else if (len > 100) {
        /* a GNU long name entry first */
        guchar l[512];
        memset(l, 0, sizeof l);
        strcpy((gchar*)l, "././@LongLink");
        snprintf((gchar*)l + 124, 12, "%011o", (unsigned)len + 1);
        l[156] = 'L';
        g_string_append_len(tar, (const gchar*)l, 512);
        g_string_append_len(tar, name, (gssize)len + 1);
        gsize pad = (512 - (len + 1) % 512) % 512;
        for (gsize i = 0; i < pad; i++) g_string_append_c(tar, '\0');
        memcpy(h, name, 100);
    } else {
        memcpy(h, name, len);
    }
    memcpy(h + 100, "0000644", 7);
    if (garbage_size) {
        static const gchar* const ODD[] = {"00000000012 ", "12 9", "0008", "-1", "000000000", "17777"};
        const gchar* o = ODD[g_rand_int_range(rnd, 0, G_N_ELEMENTS(ODD))];
        memcpy(h + 124, o, strlen(o));
    } else {
        snprintf((gchar*)h + 124, 12, "%011llo", (unsigned long long)size);
    }
    h[156] = (guchar)type;
    memcpy(h + 257, "ustar", 6);
    memcpy(h + 263, "00", 2);
    g_string_append_len(tar, (const gchar*)h, 512);
}

static void random_tar(GRand* rnd, GString* tar) {
    static const gchar* const NAMES[] = {"HEAD", "./config", "refs/heads/main", "objects/ab/cdef", "../evil", "/abs",
                                         "a/../b", "x/..", "", "./", "././refs/tags/v1", "caf\xc3\xa9", "HEAD/inner",
                                         "objects/pack/pack-1.pack", "dir"};
    gint n = g_rand_int_range(rnd, 0, 7);
    for (gint i = 0; i < n; i++) {
        gchar* name;
        gint special = g_rand_int_range(rnd, 0, 12);
        if (special == 0) {
            /* a GNU long name with a NUL inside: the name ends there */
            static const gchar LONG[] = "objects/x\0/../../evil";
            guchar l[512];
            memset(l, 0, sizeof l);
            strcpy((gchar*)l, "././@LongLink");
            snprintf((gchar*)l + 124, 12, "%011o", (unsigned)sizeof LONG);
            l[156] = 'L';
            g_string_append_len(tar, (const gchar*)l, 512);
            g_string_append_len(tar, LONG, sizeof LONG);
            for (gsize b = sizeof LONG; b < 512; b++) g_string_append_c(tar, '\0');
            header(tar, rnd, "short", '0', 0, FALSE);
            continue;
        }
        if (special == 1) {
            /* a prefix field filled to its last byte */
            gchar* pre = g_strnfill(155, 'p');
            name = g_strdup_printf("%s/file", pre);
            g_free(pre);
        } else if (g_rand_int_range(rnd, 0, 8) == 0) {
            GString* s = g_string_new("objects/");
            gint parts = g_rand_int_range(rnd, 3, 12);
            for (gint p = 0; p < parts; p++) g_string_append_printf(s, "%s%s", p ? "/" : "", "a-rather-long-folder-name");
            g_string_append(s, "/file");
            name = g_string_free(s, FALSE);
        } else {
            name = g_strdup(NAMES[g_rand_int_range(rnd, 0, G_N_ELEMENTS(NAMES))]);
        }
        static const gchar TYPES[] = {'0', '0', '0', '\0', '5', '2', 'x', 'g'};
        gchar type = TYPES[g_rand_int_range(rnd, 0, G_N_ELEMENTS(TYPES))];
        guint64 size = (guint64)g_rand_int_range(rnd, 0, 1500);
        if (g_rand_int_range(rnd, 0, 6) == 0) size = 512;
        gboolean garbage = g_rand_int_range(rnd, 0, 12) == 0;
        header(tar, rnd, name, type, size, garbage);
        if (!garbage && type != '5') {
            for (guint64 b = 0; b < size; b++) g_string_append_c(tar, (gchar)g_rand_int_range(rnd, 0, 256));
            gsize pad = (gsize)((512 - size % 512) % 512);
            for (gsize b = 0; b < pad; b++) g_string_append_c(tar, '\0');
        }
        g_free(name);
    }
    gint end = g_rand_int_range(rnd, 0, 6);
    if (end < 3) {
        for (gint i = 0; i < 1024; i++) g_string_append_c(tar, '\0');
    } else if (end == 3 && tar->len > 0) {
        g_string_truncate(tar, (gsize)g_rand_int_range(rnd, 0, (gint32)tar->len)); /* cut short */
    }
}

static gchar* extract(gboolean rust, GBytes* tar, const gchar* dir, gboolean cancelled) {
    GInputStream* in = g_memory_input_stream_new_from_bytes(tar);
    GCancellable* cancel = g_cancellable_new();
    if (cancelled) g_cancellable_cancel(cancel);
    guint files = 77;
    GError* error = NULL;
    sh("rm -rf '%s'", dir);
    g_mkdir_with_parents(dir, 0755);
    gboolean ok = rust ? git_mirror_extract(in, dir, cancel, &files, &error) : c_git_mirror_extract(in, dir, cancel, &files, &error);
    gchar* e = error_text(error);
    GString* s = g_string_new(NULL);
    g_string_append_printf(s, "ok %d files %u error %s\n", ok, files, e);
    list_tree(s, dir, "");
    g_free(e);
    g_clear_error(&error);
    g_object_unref(cancel);
    g_object_unref(in);
    return g_string_free(s, FALSE);
}

/* --- Sync --- */

#define GITENV                                                                                                       \
    "GIT_AUTHOR_NAME=a GIT_AUTHOR_EMAIL=a@b GIT_COMMITTER_NAME=a GIT_COMMITTER_EMAIL=a@b "                          \
    "GIT_AUTHOR_DATE='2001-01-01T00:00:00Z' GIT_COMMITTER_DATE='2001-01-01T00:00:00Z' GIT_CONFIG_NOSYSTEM=1 "      \
    "HOME=/nonexistent git -c init.defaultBranch=main -c gc.auto=0 -c core.fsync=none"

static void make_states(GRand* rnd, const gchar* s1, const gchar* s2) {
    sh("rm -rf '%s' '%s'; mkdir -p '%s/sub' && cd '%s' && " GITENV " init -q . && echo one > a.txt && echo caf > 'sub/b c.txt' && "
       GITENV " add -A && " GITENV " commit -q -m one",
       s1, s2, s1, s1);
    gint extra = g_rand_int_range(rnd, 0, 3);
    for (gint i = 0; i < extra; i++) sh("cd '%s' && echo %d >> a.txt && " GITENV " commit -q -am more%d", s1, i, i);
    if (g_rand_boolean(rnd)) sh("cd '%s' && " GITENV " tag v1", s1);
    sh("cp -a '%s' '%s'", s1, s2);
    switch (g_rand_int_range(rnd, 0, 4)) {
    case 0: sh("cd '%s' && echo two > c.txt && " GITENV " add -A && " GITENV " commit -q -m two", s2); break;
    case 1: sh("cd '%s' && " GITENV " pack-refs --all && " GITENV " gc -q", s2); break;
    case 2: sh("cd '%s' && rm -f .git/COMMIT_EDITMSG .git/description && touch -d @1000000000 .git/HEAD", s2); break;
    default: break; /* nothing new */
    }
    if (g_rand_boolean(rnd)) sh("touch '%s/.git/index.lock'", s2); /* left out */
}

static gchar* sync_once(gboolean rust, const gchar* top, const gchar* root) {
    guint copied = 99;
    GError* error = NULL;
    gboolean ok = rust ? git_mirror_sync(top, NULL, &copied, &error) : c_git_mirror_sync(top, NULL, &copied, &error);
    gchar* e = error_text(error);
    GString* s = g_string_new(NULL);
    g_string_append_printf(s, "sync %d copied %u error %s\n", ok, copied, e);
    list_tree(s, root, "");
    g_free(e);
    g_clear_error(&error);
    return g_string_free(s, FALSE);
}

static gchar* blob(gboolean rust, const gchar* path) {
    gchar* dir = g_path_get_dirname(path);
    gchar* top = git_remote_top(dir, NULL);
    if (g_getenv("MIRROR_DIFF_SHOW")) printf("top of %s: %s\n", dir, top ? top : "(null)");
    g_free(top);
    g_free(dir);
    gsize len = 0;
    gchar* b = rust ? git_mirror_head_blob(path, &len, NULL) : c_git_mirror_head_blob(path, &len, NULL);
    gchar* s = b ? g_strdup_printf("blob %zu [%.*s]\n", len, (int)len, b) : g_strdup("blob NULL\n");
    g_free(b);
    return s;
}

static gchar* run_sync(gboolean rust, GRand* rnd, const gchar* work, const gchar* s1, const gchar* s2) {
    gchar* repo = g_build_filename(work, "repo", NULL);
    gchar* top = g_strconcat(REMOTE, repo, NULL);
    gchar* root = rust ? git_mirror_root(top) : c_git_mirror_root(top);
    GString* log = g_string_new(NULL);
    sh("chmod -R u+rwx '%s' 2>/dev/null; rm -rf '%s' '%s'; cp -a '%s' '%s'", root, root, repo, s1, repo);
    gchar* t = sync_once(rust, top, root);
    g_string_append(log, t);
    g_free(t);
    if (g_rand_boolean(rnd)) sh("rm -f '%s/.git/HEAD'", root); /* the copy damaged: fetched again */
    sh("rm -rf '%s'; cp -a '%s' '%s'", repo, s2, repo);
    gboolean locked = g_rand_int_range(rnd, 0, 5) == 0;
    if (locked) sh("chmod 0 '%s/.git/logs'", repo); /* find fails there: status 1 with a listing */
    t = sync_once(rust, top, root);
    if (locked) sh("chmod 755 '%s/.git/logs'", repo);
    g_string_append(log, t);
    g_free(t);
    t = sync_once(rust, top, root); /* nothing new */
    g_string_append(log, t);
    g_free(t);
    tar_fails = TRUE;
    sh("touch -d @1100000000 '%s/.git/HEAD'", repo);
    t = sync_once(rust, top, root);
    tar_fails = FALSE;
    g_string_append(log, t);
    g_free(t);
    static const gchar* const FILES[] = {"a.txt", "sub/b c.txt", "c.txt", "missing.txt"};
    for (gint i = 0; i < 2; i++) {
        gchar* p = g_strconcat(top, "/", FILES[g_rand_int_range(rnd, 0, G_N_ELEMENTS(FILES))], NULL);
        t = blob(rust, p);
        g_string_append(log, t);
        g_free(t);
        g_free(p);
    }
    gchar* outside = g_strconcat(REMOTE, work, "/not-a-repo/x.txt", NULL);
    t = blob(rust, outside);
    g_string_append(log, t);
    g_free(t);
    g_free(outside);
    gchar* none = g_strconcat(REMOTE, work, "/not-a-repo", NULL);
    gchar* none_root = rust ? git_mirror_root(none) : c_git_mirror_root(none);
    sh("rm -rf '%s'", none_root);
    t = sync_once(rust, none, none_root);
    g_string_append(log, t);
    g_free(t);
    g_free(none_root);
    g_free(none);
    sh("chmod -R u+rwx '%s' 2>/dev/null; rm -rf '%s'", root, root);
    g_free(root);
    g_free(top);
    g_free(repo);
    return g_string_free(log, FALSE);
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
    gchar* cache = g_build_filename(work, "cache", NULL);
    g_setenv("XDG_CACHE_HOME", cache, TRUE); /* before GLib reads it */
    gchar* nr = g_build_filename(work, "not-a-repo", NULL);
    g_mkdir_with_parents(nr, 0755);
    g_free(nr);
    gchar* dir_c = g_build_filename(work, "x-c", NULL);
    gchar* dir_r = g_build_filename(work, "x-r", NULL);
    gchar* s1 = g_build_filename(work, "state1", NULL);
    gchar* s2 = g_build_filename(work, "state2", NULL);
    glong syncs = 0, tars = 0;
    for (gint round = 0; round < rounds; round++) {
        GRand* rnd = g_rand_new_with_seed(seed * 100003u + (guint32)round);
        gchar* ctx = g_strdup_printf("round %d", round);
        for (gint i = 0; i < 4; i++) {
            GString* l = g_string_new(NULL);
            random_listing(rnd, l);
            same("listing", ctx, dump_table(c_git_mirror_parse_listing(l->str, l->len)),
                 dump_table(git_mirror_parse_listing(l->str, l->len)));
            g_string_free(l, TRUE);
        }
        static const gchar* const TOPS[] = {"/rmt/home/u/proj", "", "caf\xc3\xa9", "/a/b/"};
        const gchar* top = TOPS[g_rand_int_range(rnd, 0, G_N_ELEMENTS(TOPS))];
        same("root", ctx, c_git_mirror_root(top), git_mirror_root(top));
        for (gint i = 0; i < 6; i++) {
            GString* t = g_string_new(NULL);
            random_tar(rnd, t);
            GBytes* bytes = g_string_free_to_bytes(t);
            gboolean cancelled = g_rand_int_range(rnd, 0, 20) == 0;
            gchar* a = extract(FALSE, bytes, dir_c, cancelled);
            gchar* b = extract(TRUE, bytes, dir_r, cancelled);
            if (g_getenv("MIRROR_DIFF_SHOW")) printf("%s tar %d\n%s\n", ctx, i, a);
            same("extract", ctx, a, b);
            g_bytes_unref(bytes);
            tars++;
        }
        if (round % 3 == 0) {
            make_states(rnd, s1, s2);
            guint32 sub = g_rand_int(rnd);
            GRand* rc = g_rand_new_with_seed(sub);
            GRand* rr = g_rand_new_with_seed(sub);
            gchar* a = run_sync(FALSE, rc, work, s1, s2);
            gchar* b = run_sync(TRUE, rr, work, s1, s2);
            if (g_getenv("MIRROR_DIFF_SHOW")) printf("%s sync\n%s\n", ctx, a);
            same("sync", ctx, a, b);
            g_rand_free(rc);
            g_rand_free(rr);
            syncs++;
        }
        g_free(ctx);
        g_rand_free(rnd);
    }
    printf("%d rounds, %ld archives, %ld sync sequences, %ld comparisons, %d differences\n", rounds, tars, syncs, compared,
           failures);
    return failures != 0;
}
