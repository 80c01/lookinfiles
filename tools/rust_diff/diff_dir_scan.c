/* Differential test of dir_scan (tools/rust_difftest.sh
 * src/explorer/dir_scan.c): the old C (c_*) and the Rust list the same
 * folders, made here each round.
 *
 * A round makes a tree under <work dir>: files and folders with names
 * hidden or not, UTF-8, upper and lower case, the same name in NFC and NFD
 * (equal collation keys: the sort must be stable; folders of more than 20
 * such names too), extensions or none,
 * random sizes and dates (equal ones too), symbolic links to files and
 * folders and broken ones, folders that cannot be read. A second tree is "remote": mounted with
 * vfs_mount() at /virtual/r, this program being the ssh both run (SFTP
 * served from the disk, tests/sftp_test_server.h), so both sides list it
 * through the same vfs (its listing gives other dates than g_stat()).
 * g_cancellable_is_cancelled() is replaced (-Wl,--wrap): on the main
 * thread it turns TRUE after a random number of calls, so a listing stops
 * anywhere (in the SFTP listing too, which then fails as cancelled).
 *
 * Compared: dir_scan_read() of the top, of a remote folder, of a missing
 * one and of an unreadable one, every sort (and an unknown one), hidden
 * shown or not, random sets of expanded folders (NULL too), cancelled
 * after 0 to 40 checks: the whole tree (dirname, unreadable, every field of
 * every entry and both sort keys, children); dir_scan_add_self() on it
 * (twice); dir_scan_read_async(); dir_scan_collect_expand_all() with
 * max_rows 0 to 60, cancelled or not; dir_scan_compare() of random entries,
 * keys NULL or not; dir_scan_is_self().
 *
 * usage: run <rounds> <seed> <work dir>, with
 * EXTRA_LDFLAGS="-Wl,--wrap=g_cancellable_is_cancelled" */
#include "explorer/dir_scan.h"

#include "core/vfs.h"
#include "core/ssh_process.h"
#include "core/ssh_session.h"
#include "../../tests/sftp_test_server.h"

#include <glib/gstdio.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>
#include <utime.h>

DirScanNode* c_dir_scan_read(const gchar* dirname, gboolean show_hidden, DirScanSort sort, GHashTable* expanded,
                             GCancellable* cancellable);
void c_dir_scan_node_free(DirScanNode* node);
void c_dir_scan_add_self(DirScanNode* node);
gboolean c_dir_scan_is_self(const gchar* name);
void c_dir_scan_read_async(const gchar* dirname, gboolean show_hidden, DirScanSort sort, GHashTable* expanded,
                           GAsyncReadyCallback callback, gpointer user_data);
DirScanNode* c_dir_scan_read_finish(GAsyncResult* result);
void c_dir_scan_collect_expand_all(const gchar* base, gboolean show_hidden, guint max_rows, GHashTable* out,
                                   GCancellable* cancellable);
gint c_dir_scan_compare(const DirScanEntry* a, const DirScanEntry* b, DirScanSort sort);

static GRand* rnd;
#define HOST "dirscan-diff-host"
#define REMOTE "/virtual/r"
static gchar* remote_real; /* the folder served */
static GThread* main_thread;
static gint cancel_after = -1; /* -1: never */
static gint cancel_calls;

static gint pick(gint n) {
    return g_rand_int_range(rnd, 0, n);
}

/* ------------------------------------------------------------------------- */
/* The replaced functions                                                    */
/* ------------------------------------------------------------------------- */

gboolean __real_g_cancellable_is_cancelled(GCancellable* cancellable);
gboolean __wrap_g_cancellable_is_cancelled(GCancellable* cancellable);
gboolean __wrap_g_cancellable_is_cancelled(GCancellable* cancellable) {
    if (cancel_after < 0 || g_thread_self() != main_thread) return __real_g_cancellable_is_cancelled(cancellable);
    return cancel_calls++ >= cancel_after;
}

/* ------------------------------------------------------------------------- */
/* The tree                                                                  */
/* ------------------------------------------------------------------------- */

static const gchar* const NAMES[] = { "a", "B", "b", "a.txt", "A.TXT", "z.c", "Été.md", "e\xcc\x81t\xc3\xa9.md",
                                      "\xc3\xa9t\xc3\xa9.md", ".hidden", ".h.c", "x.tar.gz", "noext", "10", "9",
                                      "dir", "Dir2", "ünï.PY", "a b.txt", "." "dots..", "~tmp" };

static void make_tree(const gchar* dir, gint depth, GPtrArray* dirs) {
    g_mkdir_with_parents(dir, 0755);
    if (g_str_has_prefix(dir, remote_real)) {
        g_ptr_array_add(dirs, g_strconcat(REMOTE, dir + strlen(remote_real), NULL));
    } else {
        g_ptr_array_add(dirs, g_strdup(dir));
    }
    for (gint n = pick(depth == 0 ? 14 : 8); n > 0; n--) {
        gchar* path = g_build_filename(dir, NAMES[pick(G_N_ELEMENTS(NAMES))], NULL);
        if (g_file_test(path, G_FILE_TEST_EXISTS | G_FILE_TEST_IS_SYMLINK)) {
            g_free(path);
            continue;
        }
        gint kind = pick(10);
        if (kind < 3 && depth < 3) {
            make_tree(path, depth + 1, dirs);
        } else if (kind == 3) {
            if (symlink(pick(2) ? ".." : "missing-target", path) != 0) g_printerr("symlink failed\n");
        } else if (kind == 4) {
            if (symlink(pick(2) ? "a" : "z.c", path) != 0) g_printerr("symlink failed\n");
        } else {
            gsize size = pick(3) == 0 ? 0 : (gsize)pick(5000);
            gchar* data = g_malloc0(size + 1);
            g_file_set_contents(path, data, (gssize)size, NULL);
            g_free(data);
        }
        if (!g_file_test(path, G_FILE_TEST_IS_SYMLINK)) {
            struct utimbuf t = { 1700000000, 1700000000 + pick(4) * (pick(2) ? 1 : 86400) };
            utime(path, &t);
        }
        g_free(path);
    }
    if (pick(3) == 0) { /* a big folder of names that collate the same (NFC, NFD) */
        for (gint i = 0; i < 12 + pick(20); i++) {
            gchar* name = g_strdup_printf(i % 2 ? "\xc3\xa9%d" : "e\xcc\x81%d", i / 2);
            gchar* path = g_build_filename(dir, name, NULL);
            g_file_set_contents(path, "x", pick(2), NULL);
            g_free(path);
            g_free(name);
        }
    }
    if (depth > 0 && pick(12) == 0) chmod(dir, 0); /* cannot be read */
}

static void unlock_tree(GPtrArray* dirs) {
    for (guint i = 0; i < dirs->len; i++) {
        const gchar* d = dirs->pdata[i];
        gchar* real = g_str_has_prefix(d, REMOTE) ? g_strconcat(remote_real, d + strlen(REMOTE), NULL) : g_strdup(d);
        chmod(real, 0755);
        g_free(real);
    }
}

static void rm_tree(const gchar* path) {
    gchar* argv[] = { "rm", "-rf", (gchar*)path, NULL };
    g_spawn_sync(NULL, argv, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL, NULL, NULL, NULL, NULL);
}

/* ------------------------------------------------------------------------- */
/* Dumps                                                                     */
/* ------------------------------------------------------------------------- */

static void dump_str(GString* out, const gchar* s) {
    if (s == NULL) {
        g_string_append(out, "(null)");
        return;
    }
    gchar* e = g_strescape(s, NULL);
    g_string_append_printf(out, "\"%s\"", e);
    g_free(e);
}

static void dump_node(GString* out, const DirScanNode* n, gint depth) {
    if (n == NULL) {
        g_string_append(out, " NULL");
        return;
    }
    g_string_append_printf(out, "\n%*s[%s unreadable=%d entries=%s children=%s]", depth * 2, "", n->dirname,
                           n->unreadable, n->entries ? "yes" : "NULL", n->children ? "yes" : "NULL");
    for (guint i = 0; n->entries != NULL && i < n->entries->len; i++) {
        const DirScanEntry* e = &g_array_index(n->entries, DirScanEntry, i);
        g_string_append_printf(out, "\n%*s ", depth * 2, "");
        dump_str(out, e->name);
        g_string_append_printf(out, " dir=%d mtime=%" G_GINT64_FORMAT " size=%" G_GINT64_FORMAT " key=", e->is_dir,
                               e->mtime, e->size);
        dump_str(out, e->name_key);
        g_string_append(out, " ext=");
        dump_str(out, e->ext_key);
    }
    if (n->children != NULL) {
        g_string_append_printf(out, "\n%*s children %u", depth * 2, "", n->children->len);
        for (guint i = 0; i < n->children->len; i++) dump_node(out, n->children->pdata[i], depth + 1);
    }
}

static gint str_cmp(gconstpointer a, gconstpointer b) {
    return strcmp(*(const gchar* const*)a, *(const gchar* const*)b);
}

static void dump_set(GString* out, GHashTable* set) {
    GPtrArray* keys = g_hash_table_get_keys_as_ptr_array(set);
    g_ptr_array_sort(keys, str_cmp);
    g_string_append_printf(out, " %u:", keys->len);
    for (guint i = 0; i < keys->len; i++) g_string_append_printf(out, " %s", (gchar*)keys->pdata[i]);
    g_ptr_array_unref(keys);
}

/* ------------------------------------------------------------------------- */
/* One side                                                                  */
/* ------------------------------------------------------------------------- */

typedef struct {
    const gchar* top;
    const gchar* rtop;
    GPtrArray* dirs; /* every folder made */
    gint reads;
    gchar* read_dir[6];
    gboolean hidden[6];
    gint sort[6];
    gint cancel[6];
    gint expanded_kind[6];
    guint max_rows[4];
    gint cancel_expand[4];
} Plan;

static GHashTable* expanded_set(const Plan* p, gint kind) {
    if (kind == 0) return NULL;
    GHashTable* set = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, NULL);
    for (guint i = 0; i < p->dirs->len; i++) {
        if (kind == 1 || (g_str_hash(p->dirs->pdata[i]) + (guint)kind) % 3 != 0) {
            g_hash_table_add(set, g_strdup(p->dirs->pdata[i]));
        }
    }
    return set;
}

static DirScanNode* async_result;

static void on_read(GObject* source, GAsyncResult* result, gpointer data) {
    (void)source;
    async_result = (GPOINTER_TO_INT(data) ? dir_scan_read_finish : c_dir_scan_read_finish)(result);
}

static void run_side(int side, const Plan* p, GString* out) {
    DirScanNode* (*read)(const gchar*, gboolean, DirScanSort, GHashTable*, GCancellable*) =
        side ? dir_scan_read : c_dir_scan_read;
    void (*node_free)(DirScanNode*) = side ? dir_scan_node_free : c_dir_scan_node_free;
    void (*add_self)(DirScanNode*) = side ? dir_scan_add_self : c_dir_scan_add_self;
    for (gint i = 0; i < p->reads; i++) {
        GHashTable* exp = expanded_set(p, p->expanded_kind[i]);
        cancel_calls = 0;
        cancel_after = p->cancel[i];
        DirScanNode* n = read(p->read_dir[i], p->hidden[i], (DirScanSort)p->sort[i], exp, NULL);
        cancel_after = -1;
        g_string_append_printf(out, "\nread %d (cancel checks %d):", i, cancel_calls);
        dump_node(out, n, 1);
        add_self(n);
        add_self(n);
        g_string_append(out, "\nwith self:");
        dump_node(out, n, 1);
        node_free(n);
        if (exp != NULL) g_hash_table_destroy(exp);
    }
    /* async, as the explorer reads */
    GHashTable* exp = expanded_set(p, 2);
    async_result = NULL;
    (side ? dir_scan_read_async : c_dir_scan_read_async)(p->top, TRUE, DIR_SCAN_SORT_EXT, exp, on_read,
                                                          GINT_TO_POINTER(side));
    g_hash_table_destroy(exp); /* copied */
    while (async_result == NULL) g_main_context_iteration(NULL, TRUE);
    g_string_append(out, "\nasync:");
    dump_node(out, async_result, 1);
    node_free(async_result);
    for (gint i = 0; i < 4; i++) {
        GHashTable* set = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, NULL);
        cancel_calls = 0;
        cancel_after = p->cancel_expand[i];
        (side ? dir_scan_collect_expand_all : c_dir_scan_collect_expand_all)(i % 2 ? p->rtop : p->top, i < 2,
                                                                              p->max_rows[i], set, NULL);
        cancel_after = -1;
        g_string_append_printf(out, "\nexpand all %u (cancel checks %d):", p->max_rows[i], cancel_calls);
        dump_set(out, set);
        g_hash_table_destroy(set);
    }
}

/* dir_scan_compare() of random entries */
static gint compare_round(void) {
    static const gchar* const KEYS[] = { NULL, "", "a", "b", "\x01", "ab" };
    gint differences = 0;
    for (gint i = 0; i < 200; i++) {
        DirScanEntry e[2];
        for (int k = 0; k < 2; k++) {
            e[k] = (DirScanEntry){ (gchar*)NAMES[pick(G_N_ELEMENTS(NAMES))], pick(2), pick(3), pick(3) * 10,
                                   (gchar*)KEYS[pick(G_N_ELEMENTS(KEYS))], (gchar*)KEYS[pick(G_N_ELEMENTS(KEYS))] };
        }
        DirScanSort sort = (DirScanSort)pick(6);
        gint a = c_dir_scan_compare(&e[0], &e[1], sort), b = dir_scan_compare(&e[0], &e[1], sort);
        if ((a > 0) - (a < 0) != (b > 0) - (b < 0)) {
            differences++;
            printf("DIFF compare %s/%s sort %d: %d %d\n", e[0].name, e[1].name, sort, a, b);
        }
    }
    const gchar* selves[] = { NULL, ".", "..", "", " .", "a" };
    for (guint i = 0; i < G_N_ELEMENTS(selves); i++) {
        if (c_dir_scan_is_self(selves[i]) != dir_scan_is_self(selves[i])) {
            differences++;
            printf("DIFF is_self %s\n", selves[i] ? selves[i] : "NULL");
        }
    }
    return differences;
}

/* Called as ssh: the host is in its arguments */
static gboolean is_ssh_call(int argc, char** argv) {
    for (int i = 1; i < argc - 1; i++) {
        if (strstr(argv[i], HOST) != NULL) return TRUE;
    }
    return FALSE;
}

int main(int argc, char** argv) {
    if (is_ssh_call(argc, argv)) {
        if (strcmp(argv[argc - 1], "sftp") == 0 && strcmp(argv[argc - 3], "-s") == 0) {
            Server s = { .fd = 0, .out_fd = 1 };
            server_main(&s);
            return 0;
        }
        execl("/bin/sh", "sh", "-c", argv[argc - 1], (char*)NULL);
        return 127;
    }
    main_thread = g_thread_self();
    if (argc < 4) {
        fprintf(stderr, "usage: %s <rounds> <seed> <work dir>\n", argv[0]);
        return 2;
    }
    gint rounds = atoi(argv[1]);
    rnd = g_rand_new_with_seed((guint32)atoi(argv[2]));
    gchar* work = g_canonicalize_filename(argv[3], NULL);
    g_mkdir_with_parents(work, 0755);
    gchar* top = g_build_filename(work, "tree", NULL);
    remote_real = g_build_filename(work, "rmt", NULL);
    gchar* program = g_canonicalize_filename(argv[0], NULL);
    ssh_session_set_program(program);
    g_setenv("LOOKINFILES_SSH_LIBSSH", "0", TRUE); /* the ssh program */
    gchar* runtime = g_build_filename(work, "run", NULL);
    g_mkdir(runtime, 0700);
    g_setenv("XDG_RUNTIME_DIR", runtime, TRUE);
    g_setenv("XDG_CACHE_HOME", runtime, TRUE);
    const SshTarget target = { .host = HOST };
    gchar* sock = ssh_session_control_path(&target);
    g_file_set_contents(sock, "", 0, NULL); /* the master is "up" */
    vfs_mount(REMOTE, &target, remote_real);
    gboolean verbose = g_getenv("DIFF_VERBOSE") != NULL;
    gint differences = 0, comparisons = 0;
    for (gint round = 0; round < rounds; round++) {
        rm_tree(top);
        rm_tree(remote_real);
        Plan p = { 0 };
        p.top = top;
        p.rtop = REMOTE;
        p.dirs = g_ptr_array_new_with_free_func(g_free);
        make_tree(top, 0, p.dirs);
        make_tree(remote_real, 0, p.dirs);
        chmod(top, 0755);
        chmod(remote_real, 0755);
        p.reads = 6;
        for (gint i = 0; i < p.reads; i++) {
            gint w = pick(10);
            p.read_dir[i] = w < 5   ? g_strdup(top)
                            : w < 8 ? g_strdup(w == 5 ? REMOTE : p.dirs->pdata[pick((gint)p.dirs->len)])
                            : w == 8 ? g_build_filename(pick(2) ? work : REMOTE, "missing", NULL)
                                     : g_strconcat(top, "/./a/..", NULL);
            p.hidden[i] = pick(2);
            p.sort[i] = pick(9) == 0 ? 7 : pick(4);
            p.cancel[i] = pick(3) == 0 ? pick(40) : -1;
            p.expanded_kind[i] = pick(4);
        }
        for (gint i = 0; i < 4; i++) {
            p.max_rows[i] = (guint)pick(61);
            p.cancel_expand[i] = pick(4) == 0 ? pick(10) : -1;
        }
        GString* outs[2];
        for (int side = 0; side < 2; side++) {
            outs[side] = g_string_new(NULL);
            run_side(side, &p, outs[side]);
        }
        comparisons++;
        if (verbose) printf("round %d:%s\n", round, outs[0]->str);
        if (strcmp(outs[0]->str, outs[1]->str) != 0) {
            differences++;
            printf("DIFF round %d\n--- C:%s\n--- Rust:%s\n", round, outs[0]->str, outs[1]->str);
        }
        g_string_free(outs[0], TRUE);
        g_string_free(outs[1], TRUE);
        comparisons++;
        differences += compare_round();
        unlock_tree(p.dirs);
        for (gint i = 0; i < p.reads; i++) g_free(p.read_dir[i]);
        g_ptr_array_unref(p.dirs);
    }
    rm_tree(top);
    rm_tree(remote_real);
    vfs_shutdown();
    printf("%d rounds, %d comparisons, %d differences\n", rounds, comparisons, differences);
    return differences == 0 ? 0 : 1;
}
