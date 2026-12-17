/* Differential test of vfs_cache (tools/rust_difftest.sh src/core/vfs_cache.c):
 * the old C (c_vfs_cache_*) and the Rust (vfs_cache_*), one after the
 * other in each round with the same random choices, each from an empty
 * cache and the same remote files. The "ssh" run is this program again,
 * serving SFTP on its standard input and output (tests/sftp_test_server.h)
 * over a temporary folder, its master socket a plain file (as
 * tests/test_vfs.c). 1 to 20 operations: remote files written (0 to 3
 * bytes, or up to 40 kB, one of three dates), made folders, removed;
 * copies (max_bytes 0 to 5, large, G_MAXUINT64; NULL error too) of those,
 * of a missing file, of a machine without a master connection; the local
 * copy cut short, changed at the same size, made a folder, removed; the
 * stamp removed or changed; the copy folder replaced by a file (cannot be
 * made); stray files and folders in the cache and in a copy folder; trims
 * (0, small, large limits). After each operation every stamp written just
 * now gets a date of its own (so that the order of the trim is the same on
 * both sides), then the results (path, error) and the whole cache tree
 * (names, types, sizes, small contents, stamp dates) must be the same.
 *
 * usage: run <rounds> <seed> */
#include "core/app_paths.h"
#include "core/ssh_session.h"
#include "core/vfs.h"
#include "core/vfs_cache.h"

#include "../../tests/sftp_test_server.h"

#include <glib/gstdio.h>
#include <string.h>
#include <unistd.h>
#include <utime.h>

gchar* c_vfs_cache_copy(const gchar* path, guint64 max_bytes, GCancellable* cancel, GError** error);
guint c_vfs_cache_trim(guint64 max_bytes);
gchar* c_vfs_cache_dir(void);

typedef struct {
    gchar* (*copy)(const gchar*, guint64, GCancellable*, GError**);
    guint (*trim)(guint64);
    gchar* (*dir)(void);
} Api;

static const Api apis[2] = {
    { c_vfs_cache_copy, c_vfs_cache_trim, c_vfs_cache_dir },
    { vfs_cache_copy, vfs_cache_trim, vfs_cache_dir },
};

static GRand* rnd;
static gchar* remote; /* the served folder */
static gchar* cache;  /* vfs_cache_dir() */
static gint stamp_clock;

static gint pick(gint n) {
    return g_rand_int_range(rnd, 0, n);
}

#define N_FILES 5
static const gchar* names[N_FILES] = { "a.png", "b b.pdf", "été.zip", "d", ".hidden" };

static gchar* remote_file(gint i) {
    return g_build_filename(remote, names[i], NULL);
}

static gchar* virtual_file(gint i) {
    if (i == N_FILES) return g_strdup("/virtual/v/missing");
    if (i == N_FILES + 1) return g_strdup("/virtual/dead/f");
    return g_strdup_printf("/virtual/v/%s", names[i]);
}

/* The copy folder of virtual file i, as vfs_cache.c names it */
static gchar* copy_folder(gint i) {
    gchar* v = virtual_file(i);
    gchar* sum = g_compute_checksum_for_string(G_CHECKSUM_SHA1, v, -1);
    sum[16] = '\0';
    gchar* dir = g_build_filename(cache, sum, NULL);
    g_free(sum);
    g_free(v);
    return dir;
}

static gint by_name(gconstpointer a, gconstpointer b) {
    return strcmp(*(const gchar* const*)a, *(const gchar* const*)b);
}

static void remove_tree(const gchar* path) {
    GDir* d = g_dir_open(path, 0, NULL);
    if (d != NULL) {
        const gchar* name;
        while ((name = g_dir_read_name(d)) != NULL) {
            gchar* f = g_build_filename(path, name, NULL);
            remove_tree(f);
            g_free(f);
        }
        g_dir_close(d);
        g_rmdir(path);
    } else {
        g_unlink(path);
    }
}

static void write_remote(gint i) {
    gchar* f = remote_file(i);
    remove_tree(f);
    gsize len = pick(5) == 0 ? (gsize)pick(40000) : (gsize)pick(4);
    gchar* body = g_malloc(len + 1);
    for (gsize k = 0; k < len; k++) body[k] = (gchar)('a' + pick(3));
    g_file_set_contents(f, body, (gssize)len, NULL);
    g_free(body);
    struct utimbuf t = { .actime = 1500000000, .modtime = 1500000000 + pick(3) };
    utime(f, &t);
    g_free(f);
}

/* Every stamp written just now gets the next date of the clock */
static void date_stamps(void) {
    GDir* d = g_dir_open(cache, 0, NULL);
    if (d == NULL) return;
    GPtrArray* stamps = g_ptr_array_new_with_free_func(g_free);
    const gchar* name;
    while ((name = g_dir_read_name(d)) != NULL) g_ptr_array_add(stamps, g_build_filename(cache, name, ".stamp", NULL));
    g_dir_close(d);
    g_ptr_array_sort(stamps, by_name);
    for (guint i = 0; i < stamps->len; i++) {
        GStatBuf st;
        const gchar* s = stamps->pdata[i];
        if (g_stat(s, &st) == 0 && st.st_mtime > 1700000000) {
            gint t = 1600000000 + stamp_clock++;
            struct utimbuf u = { .actime = t, .modtime = t };
            utime(s, &u);
        }
    }
    g_ptr_array_unref(stamps);
}

static void list_tree(GString* out, const gchar* path, const gchar* rel) {
    GDir* d = g_dir_open(path, 0, NULL);
    if (d == NULL) return;
    GPtrArray* entries = g_ptr_array_new_with_free_func(g_free);
    const gchar* name;
    while ((name = g_dir_read_name(d)) != NULL) g_ptr_array_add(entries, g_strdup(name));
    g_dir_close(d);
    g_ptr_array_sort(entries, by_name);
    for (guint i = 0; i < entries->len; i++) {
        const gchar* n = entries->pdata[i];
        gchar* full = g_build_filename(path, n, NULL);
        gchar* r = g_build_filename(rel, n, NULL);
        GStatBuf st;
        if (g_lstat(full, &st) == 0 && S_ISDIR(st.st_mode)) {
            g_string_append_printf(out, " %s/", r);
            list_tree(out, full, r);
        } else if (g_lstat(full, &st) == 0) {
            g_string_append_printf(out, " %s:%" G_GINT64_FORMAT, r, (gint64)st.st_size);
            gchar* text = NULL;
            gsize len = 0;
            if (st.st_size < 16 && g_file_get_contents(full, &text, &len, NULL)) g_string_append_printf(out, "=%s", text);
            g_free(text);
            if (strcmp(n, ".stamp") == 0) g_string_append_printf(out, "@%" G_GINT64_FORMAT, (gint64)st.st_mtime);
        }
        g_free(r);
        g_free(full);
    }
    g_ptr_array_unref(entries);
}

static void run_side(int side, guint32 seed, GString* res) {
    const Api* a = &apis[side];
    rnd = g_rand_new_with_seed(seed);
    stamp_clock = 0;
    remove_tree(cache);
    remove_tree(remote);
    g_mkdir_with_parents(remote, 0700);
    for (gint i = 0; i < N_FILES; i++)
        if (pick(3) > 0) write_remote(i);
    gchar* dir = a->dir();
    g_string_append_printf(res, "dir=%s", g_strcmp0(dir, cache) == 0 ? "ok" : dir);
    g_free(dir);
    for (gint ops = pick(20) + 1; ops > 0; ops--) {
        gint op = pick(14);
        gint i = pick(N_FILES);
        gchar* folder = copy_folder(i);
        gchar* local = g_build_filename(folder, names[i], NULL);
        gchar* stamp = g_build_filename(folder, ".stamp", NULL);
        switch (op) {
        case 0:
            write_remote(i);
            g_string_append_printf(res, " | write%d", i);
            break;
        case 1: {
            gchar* f = remote_file(i);
            remove_tree(f);
            if (pick(2) == 0) g_mkdir(f, 0700);
            g_free(f);
            g_string_append_printf(res, " | gone%d", i);
            break;
        }
        case 2:
        case 3:
        case 4: {
            static const guint64 maxes[] = { 0, 1, 2, 3, 5, 40000, G_MAXUINT64 };
            gint which = pick(12) == 0 ? N_FILES + pick(2) : i;
            gchar* v = virtual_file(which);
            guint64 max = maxes[pick(G_N_ELEMENTS(maxes))];
            GError* err = NULL;
            gchar* got = a->copy(v, max, NULL, pick(6) == 0 ? NULL : &err);
            g_string_append_printf(res, " | copy%d,%" G_GUINT64_FORMAT "=%s", which, max, got != NULL ? got : "NULL");
            if (err != NULL) g_string_append_printf(res, " [%s %d %s]", g_quark_to_string(err->domain), err->code, err->message);
            g_clear_error(&err);
            g_free(got);
            g_free(v);
            break;
        }
        case 5: { /* the copy changed or cut short */
            gchar* text = NULL;
            gsize len = 0;
            if (g_file_get_contents(local, &text, &len, NULL) && len > 0) {
                if (pick(2) == 0) len--;
                else text[0] = 'Z';
                g_file_set_contents(local, text, (gssize)len, NULL);
            }
            g_free(text);
            g_string_append_printf(res, " | tamper%d", i);
            break;
        }
        case 6:
            remove_tree(local);
            if (pick(2) == 0) g_mkdir_with_parents(local, 0700);
            g_string_append_printf(res, " | local%d", i);
            break;
        case 7:
            if (pick(2) == 0) g_unlink(stamp);
            else if (g_file_test(folder, G_FILE_TEST_IS_DIR)) g_file_set_contents(stamp, "1 2", -1, NULL);
            date_stamps();
            g_string_append_printf(res, " | stamp%d", i);
            break;
        case 8:
            remove_tree(folder);
            g_mkdir_with_parents(cache, 0700);
            g_file_set_contents(folder, "x", -1, NULL);
            g_string_append_printf(res, " | blocked%d", i);
            break;
        case 9: {
            g_mkdir_with_parents(cache, 0700);
            gchar* stray = g_build_filename(pick(2) == 0 ? cache : folder, pick(2) == 0 ? "stray" : "sub", NULL);
            gchar* parent = g_path_get_dirname(stray);
            if (g_file_test(parent, G_FILE_TEST_IS_DIR)) {
                if (g_str_has_suffix(stray, "sub")) g_mkdir(stray, 0700);
                else g_file_set_contents(stray, "stray!", -1, NULL);
            }
            g_free(parent);
            g_free(stray);
            g_string_append_printf(res, " | stray%d", i);
            break;
        }
        default: {
            static const guint64 maxes[] = { 0, 1, 10, 100, 5000, 20000, 60000, G_MAXUINT64 };
            guint64 max = maxes[pick(G_N_ELEMENTS(maxes))];
            g_string_append_printf(res, " | trim%" G_GUINT64_FORMAT "=%u", max, a->trim(max));
            break;
        }
        }
        date_stamps();
        list_tree(res, cache, "");
        g_free(stamp);
        g_free(local);
        g_free(folder);
    }
    g_rand_free(rnd);
}

/* Called as ssh: "... -s <destination> sftp" */
static gboolean is_ssh_call(int argc, char** argv) {
    return argc >= 3 && strcmp(argv[argc - 1], "sftp") == 0 && strcmp(argv[argc - 3], "-s") == 0;
}

int main(int argc, char** argv) {
    if (is_ssh_call(argc, argv)) {
        Server srv = { .fd = 0, .out_fd = 1 };
        server_main(&srv);
        return 0;
    }
    if (argc < 3) {
        g_printerr("usage: run <rounds> <seed>\n");
        return 2;
    }
    guint rounds = (guint)atoi(argv[1]);
    GRand* r = g_rand_new_with_seed((guint32)atoi(argv[2]));
    gchar* tmp = g_dir_make_tmp("diff-vfs-cache-XXXXXX", NULL);
    gchar* runtime = g_dir_make_tmp("diff-vfs-cache-run-XXXXXX", NULL);
    g_setenv("XDG_RUNTIME_DIR", runtime, TRUE);
    g_setenv("XDG_CACHE_HOME", runtime, TRUE);
    remote = g_build_filename(tmp, "remote", NULL);
    cache = c_vfs_cache_dir();
    gchar* program = g_canonicalize_filename(argv[0], NULL);
    ssh_session_set_program(program);
    SshTarget host = { .host = "vfs-cache-host" };
    gchar* sock = ssh_session_control_path(&host);
    if (sock == NULL || !g_file_set_contents(sock, "", 0, NULL)) g_error("no master socket");
    vfs_mount("/virtual/v", &host, remote);
    /* A machine without a master connection */
    SshTarget dead = { .host = "dead-host" };
    vfs_mount("/virtual/dead", &dead, "/srv");
    guint differences = 0;
    for (guint round = 0; round < rounds; round++) {
        guint32 seed = g_rand_int(r);
        GString* res[2];
        for (int side = 0; side < 2; side++) {
            res[side] = g_string_new(NULL);
            run_side(side, seed, res[side]);
        }
        if (strcmp(res[0]->str, res[1]->str) != 0) {
            differences++;
            if (differences < 5) {
                gsize k = 0;
                while (res[0]->str[k] == res[1]->str[k]) k++;
                gsize from = k > 300 ? k - 300 : 0;
                g_print("DIFF round %u at %zu\n  C:    %.600s\n  Rust: %.600s\n", round, k, res[0]->str + from, res[1]->str + from);
            }
        }
        g_string_free(res[0], TRUE);
        g_string_free(res[1], TRUE);
    }
    remove_tree(cache);
    remove_tree(tmp);
    remove_tree(runtime);
    g_print("%u rounds, %u checks, %u differences\n", rounds, rounds, differences);
    g_rand_free(r);
    g_free(sock);
    g_free(program);
    return differences == 0 ? 0 : 1;
}
