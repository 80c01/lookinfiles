/* Differential test of disk_scan (tools/rust_difftest.sh
 * src/core/disk_scan.c): the old C (c_*) and the Rust scan the same trees,
 * made here each round.
 *
 * A round makes a tree under <work dir>/tree: files of sizes on the group
 * bounds (sparse ones up to 10 GiB and more, equal sizes so the largest
 * lists have ties), more than 20 files in some folders, dates on the age
 * bounds and in the future, names with every kind of extension (none,
 * upper case, "tar.gz", a trailing dot, 12 and 13 characters, hidden ones),
 * empty folders, folders that cannot be read, symbolic links to files and
 * folders and broken ones, hard links (inside a folder and across
 * folders), named pipes. A second tree is "remote": mounted with
 * vfs_mount() at /virtual/r, this program being the ssh both run (it runs
 * the find command there with sh), so both read it through
 * disk_remote's listing.
 *
 * Replaced (-Wl,--wrap): g_get_real_time() gives a fixed time for the
 * scan's "now"; g_cancellable_is_cancelled() turns TRUE after a random
 * number of calls on the main thread, so a scan stops anywhere (in the
 * remote listing too).
 *
 * Scans: the tree (trailing separators too), the current folder (NULL and
 * ""), a folder of it, the remote tree and one of its folders, a file, a
 * missing path, a link to the tree, / (filtered down to the tree), /dev/shm (a mount point: fs_used) and
 * /dev (other filesystems below: n_mounts), one filesystem or not; random
 * exclusions (with trailing separators, missing ones), a filter (skip,
 * keep, all, by a hash of the path) that also takes snapshots while the
 * scan runs. Compared: the whole tree (every field of every node, its
 * files and children in order), every statistic (errors, largest files,
 * extensions in their table's order), the snapshot after, disk_scan_find,
 * disk_scan_lstat (every field), disk_scan_is_excluded, disk_node_path,
 * disk_node_entries (max 0 to 8), the other files, then a series of
 * disk_scan_remove (folders, listed and unlisted files, the root, missing
 * and outside paths) with the whole state after each; disk_age_of,
 * disk_size_of, disk_size_bounds (out of range groups too); NULL
 * arguments.
 *
 * usage: run <rounds> <seed> <work dir>, with EXTRA_LDFLAGS=
 * "-Wl,--wrap=g_cancellable_is_cancelled -Wl,--wrap=g_get_real_time" */
#include "core/disk_scan.h"

#include "core/vfs.h"
#include "core/ssh_session.h"

#include <glib/gstdio.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <sys/time.h>
#include <unistd.h>

DiskScan* c_disk_scan_new(const gchar* root, gboolean one_filesystem);
void c_disk_scan_free(DiskScan* scan);
void c_disk_scan_exclude(DiskScan* scan, const gchar* path);
gboolean c_disk_scan_is_excluded(const DiskScan* scan, const gchar* path);
void c_disk_scan_set_filter(DiskScan* scan, DiskScanFilter filter, gpointer data);
void c_disk_scan_run(DiskScan* scan, GCancellable* cancel);
void c_disk_scan_snapshot(DiskScan* scan, DiskScanSnapshot* out);
void c_disk_scan_snapshot_clear(DiskScanSnapshot* snap);
const gchar* c_disk_scan_root_path(const DiskScan* scan);
DiskNode* c_disk_scan_root(DiskScan* scan);
const DiskStats* c_disk_scan_stats(const DiskScan* scan);
gboolean c_disk_scan_cancelled(const DiskScan* scan);
gboolean c_disk_scan_lstat(const DiskScan* scan, const gchar* path, GStatBuf* st);
DiskNode* c_disk_scan_find(DiskScan* scan, const gchar* path);
gboolean c_disk_scan_remove(DiskScan* scan, const gchar* path);
GArray* c_disk_node_entries(DiskNode* node, guint max);
gchar* c_disk_node_path(const DiskNode* node);
guint64 c_disk_node_other_files_size(const DiskNode* node);
guint64 c_disk_node_other_files_count(const DiskNode* node);
DiskAge c_disk_age_of(gint64 mtime, gint64 now);
DiskSize c_disk_size_of(guint64 size);
void c_disk_size_bounds(DiskSize group, gint64* min, gint64* max);

#define HOST "diskscan-diff-host"
#define REMOTE "/virtual/r"
#define NOW 1800000000LL
#define DAY (24 * 3600LL)

static GRand* rnd;
static gchar* remote_real;
static gchar* top;
static GThread* main_thread;
static gint cancel_after = -1;
static gint cancel_calls;
static gboolean fix_time;

static gint pick(gint n) {
    return g_rand_int_range(rnd, 0, n);
}

gboolean __real_g_cancellable_is_cancelled(GCancellable* cancellable);
gboolean __wrap_g_cancellable_is_cancelled(GCancellable* cancellable);
gboolean __wrap_g_cancellable_is_cancelled(GCancellable* cancellable) {
    if (cancel_after < 0 || g_thread_self() != main_thread) return __real_g_cancellable_is_cancelled(cancellable);
    return cancel_calls++ >= cancel_after;
}

gint64 __real_g_get_real_time(void);
gint64 __wrap_g_get_real_time(void);
gint64 __wrap_g_get_real_time(void) {
    if (fix_time && g_thread_self() == main_thread) {
        fix_time = FALSE;
        return NOW * G_USEC_PER_SEC + 654321;
    }
    return __real_g_get_real_time();
}

/* ------------------------------------------------------------------------- */
/* The tree                                                                  */
/* ------------------------------------------------------------------------- */

static const gchar* const EXTS[] = { "", ".txt", ".TXT", ".tar.gz", ".", ".abcdefghijkl", ".abcdefghijklm", ".c",
                                     ".Md", "..", ".JPG", ".x.y" };
static const gint64 SIZES[] = { 0, 1, 1023, 1024, 10239, 10240, 102400, 1048575, 1048576, 10485760, 104857599,
                                1073741824, 10737418239LL, 10737418240LL, 21474836480LL, 4096, 4096, 777 };
static const gint64 AGES[] = { 0, 1, DAY - 1, DAY, 7 * DAY - 1, 7 * DAY, 30 * DAY, 365 * DAY - 1, 365 * DAY,
                               3 * 365 * DAY, 10 * 365 * DAY, -5000, NOW - 1, NOW };

/* Every path made (local, or remote as /virtual/r/...) */
static GPtrArray* made;

static gchar* shown(const gchar* real) {
    if (g_str_has_prefix(real, remote_real)) return g_strconcat(REMOTE, real + strlen(remote_real), NULL);
    return g_strdup(real);
}

static void set_time(const gchar* path, gint64 t) {
    struct timeval tv[2] = { { (time_t)t, 0 }, { (time_t)t, 0 } };
    lutimes(path, tv);
}

static gchar* last_file;

static void make_file(const gchar* path) {
    gint64 size = SIZES[pick(G_N_ELEMENTS(SIZES))];
    if (size > 0 && size < 20000 && pick(2)) { /* real blocks */
        gchar* data = g_malloc0((gsize)size);
        g_file_set_contents(path, data, (gssize)size, NULL);
        g_free(data);
    } else {
        g_file_set_contents(path, "", 0, NULL);
        if (truncate(path, (off_t)size) != 0) g_printerr("truncate failed\n");
    }
    set_time(path, NOW - AGES[pick(G_N_ELEMENTS(AGES))]);
    g_free(last_file);
    last_file = g_strdup(path);
}

static GPtrArray* locked;

static void make_tree(const gchar* dir, gint depth) {
    g_mkdir_with_parents(dir, 0755);
    g_ptr_array_add(made, shown(dir));
    gint n = pick(3) == 0 ? 18 + pick(10) : pick(depth == 0 ? 10 : 7);
    for (gint i = 0; i < n; i++) {
        gchar* name = g_strdup_printf("%s%s%d%s", pick(8) == 0 ? "." : "", pick(2) ? "f" : "Dir", pick(30),
                                      pick(6) == 0 ? "" : EXTS[pick(G_N_ELEMENTS(EXTS))]);
        gchar* path = g_build_filename(dir, name, NULL);
        g_free(name);
        if (g_file_test(path, G_FILE_TEST_EXISTS | G_FILE_TEST_IS_SYMLINK)) {
            g_free(path);
            continue;
        }
        gint kind = pick(20);
        if (kind < 4 && depth < 4) {
            make_tree(path, depth + 1);
            set_time(path, NOW - AGES[pick(G_N_ELEMENTS(AGES))]);
        } else if (kind == 4) {
            if (symlink(pick(2) ? ".." : "missing-target", path) != 0) g_printerr("symlink failed\n");
        } else if (kind == 5) {
            if (symlink(last_file != NULL ? last_file : "x", path) != 0) g_printerr("symlink failed\n");
        } else if (kind == 6) {
            if (mkfifo(path, 0644) != 0) g_printerr("mkfifo failed\n");
        } else if (kind == 7 && last_file != NULL && g_file_test(last_file, G_FILE_TEST_IS_REGULAR)) {
            if (link(last_file, path) != 0) g_printerr("link failed\n");
        } else if (kind == 8 && depth < 4) {
            make_tree(path, depth + 1);
            g_ptr_array_add(locked, g_strdup(path));
        } else if (kind == 9) {
            g_mkdir(path, 0755); /* empty */
        } else {
            make_file(path);
        }
        if (!g_file_test(path, G_FILE_TEST_IS_DIR)) g_ptr_array_add(made, shown(path));
        g_free(path);
    }
}

static void rm_tree(const gchar* path) {
    gchar* chmod_argv[] = { "chmod", "-R", "u+rwx", (gchar*)path, NULL };
    g_spawn_sync(NULL, chmod_argv, NULL, G_SPAWN_SEARCH_PATH | G_SPAWN_STDERR_TO_DEV_NULL, NULL, NULL, NULL, NULL,
                 NULL, NULL);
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

static void dump_tallies(GString* out, const DiskTally* t, guint n) {
    for (guint i = 0; i < n; i++) g_string_append_printf(out, " %" G_GUINT64_FORMAT "/%" G_GUINT64_FORMAT, t[i].size, t[i].count);
}

static void dump_flat(GString* out, const DiskNode* n) {
    g_string_append(out, " ");
    dump_str(out, n->name);
    g_string_append_printf(out,
                           " size=%" G_GUINT64_FORMAT " disk=%" G_GUINT64_FORMAT " fs=%" G_GUINT64_FORMAT
                           " fc=%" G_GUINT64_FORMAT " nf=%" G_GUINT64_FORMAT " nd=%" G_GUINT64_FORMAT
                           " mtime=%" G_GINT64_FORMAT " unreadable=%d sizes",
                           n->size, n->disk, n->files_size, n->files_count, n->n_files, n->n_dirs, n->mtime,
                           n->unreadable);
    dump_tallies(out, n->sizes, DISK_SIZE_COUNT);
    g_string_append(out, " ages");
    dump_tallies(out, n->ages, DISK_AGE_COUNT);
}

static void dump_node(GString* out, const DiskNode* n, gint depth, const DiskNode* parent) {
    g_string_append_printf(out, "\n%*s", depth * 2, "");
    dump_flat(out, n);
    if (n->parent != parent) g_string_append(out, " BAD-PARENT");
    for (guint i = 0; n->files != NULL && i < n->files->len; i++) {
        const DiskFile* f = &g_array_index(n->files, DiskFile, i);
        g_string_append_printf(out, "\n%*s  file ", depth * 2, "");
        dump_str(out, f->name);
        g_string_append_printf(out, " %" G_GUINT64_FORMAT " %" G_GUINT64_FORMAT " %" G_GINT64_FORMAT, f->size, f->disk,
                               f->mtime);
    }
    if (n->files != NULL && n->files->len == 0) g_string_append(out, " EMPTY-FILES");
    if (n->children != NULL && n->children->len == 0) g_string_append(out, " EMPTY-CHILDREN");
    for (guint i = 0; n->children != NULL && i < n->children->len; i++) {
        dump_node(out, g_ptr_array_index(n->children, i), depth + 1, n);
    }
}

static gint compare_keys(gconstpointer a, gconstpointer b) {
    return strcmp(*(const gchar* const*)a, *(const gchar* const*)b);
}

static void dump_stats(GString* out, const DiskStats* st) {
    g_string_append_printf(out,
                           "\nstats size=%" G_GUINT64_FORMAT " disk=%" G_GUINT64_FORMAT " files=%" G_GUINT64_FORMAT
                           " dirs=%" G_GUINT64_FORMAT " links=%" G_GUINT64_FORMAT " special=%" G_GUINT64_FORMAT
                           " hard=%" G_GUINT64_FORMAT " ef=%" G_GUINT64_FORMAT " ed=%" G_GUINT64_FORMAT
                           " mounts=%" G_GUINT64_FORMAT " excl=%" G_GUINT64_FORMAT " errors=%" G_GUINT64_FORMAT
                           " oldest=%" G_GINT64_FORMAT " newest=%" G_GINT64_FORMAT " depth=%u now=%" G_GINT64_FORMAT
                           " deepest=",
                           st->size, st->disk, st->n_files, st->n_dirs, st->n_symlinks, st->n_special, st->n_hardlinks,
                           st->n_empty_files, st->n_empty_dirs, st->n_mounts, st->n_excluded, st->n_errors, st->oldest,
                           st->newest, st->max_depth, st->now);
    dump_str(out, st->deepest);
    g_string_append(out, " ages");
    dump_tallies(out, st->ages, DISK_AGE_COUNT);
    g_string_append(out, " sizes");
    dump_tallies(out, st->sizes, DISK_SIZE_COUNT);
    for (guint i = 0; i < st->errors->len; i++) {
        const DiskError* e = &g_array_index(st->errors, DiskError, i);
        g_string_append(out, "\n error ");
        dump_str(out, e->path);
        g_string_append(out, " ");
        dump_str(out, e->message);
    }
    for (guint i = 0; i < st->largest->len; i++) {
        const DiskBigFile* f = &g_array_index(st->largest, DiskBigFile, i);
        g_string_append(out, "\n big ");
        dump_str(out, f->path);
        g_string_append_printf(out, " %" G_GUINT64_FORMAT " %" G_GINT64_FORMAT, f->size, f->mtime);
    }
    /* The extensions in the table's order, then sorted with their tallies */
    g_string_append(out, "\n ext order:");
    GHashTableIter it;
    gpointer key, value;
    g_hash_table_iter_init(&it, st->extensions);
    GPtrArray* keys = g_ptr_array_new();
    while (g_hash_table_iter_next(&it, &key, &value)) {
        g_string_append_printf(out, " [%s]", (const gchar*)key);
        g_ptr_array_add(keys, key);
    }
    g_ptr_array_sort(keys, compare_keys);
    for (guint i = 0; i < keys->len; i++) {
        const DiskTally* t = g_hash_table_lookup(st->extensions, keys->pdata[i]);
        g_string_append_printf(out, "\n ext [%s] %" G_GUINT64_FORMAT "/%" G_GUINT64_FORMAT, (const gchar*)keys->pdata[i],
                               t->size, t->count);
    }
    g_ptr_array_unref(keys);
}

static void dump_snapshot(GString* out, const DiskScanSnapshot* p, gboolean full) {
    g_string_append_printf(out,
                           "\nsnap files=%" G_GUINT64_FORMAT " dirs=%" G_GUINT64_FORMAT " size=%" G_GUINT64_FORMAT
                           " disk=%" G_GUINT64_FORMAT " top=%u/%u fs_used=%s rfs=%" G_GUINT64_FORMAT
                           " rfc=%" G_GUINT64_FORMAT " done=%d current=",
                           p->files, p->dirs, p->size, p->disk, p->top_done, p->top_total,
                           p->fs_used > 0 ? "yes" : "no", p->root_files_size, p->root_files_count, p->done);
    dump_str(out, p->current);
    g_string_append_printf(out, " n=%u", p->top != NULL ? p->top->len : 0);
    for (guint i = 0; full && p->top != NULL && i < p->top->len; i++) {
        const DiskNode* n = g_ptr_array_index(p->top, i);
        dump_flat(out, n);
        if (n->parent != NULL || n->children != NULL || n->files != NULL) g_string_append(out, " NOT-FLAT");
    }
}

static void dump_stat(GString* out, gboolean ok, const GStatBuf* st) {
    if (!ok) {
        g_string_append(out, " no");
        return;
    }
    g_string_append_printf(out, " mode=%o size=%" G_GINT64_FORMAT " mtime=%" G_GINT64_FORMAT " ino=%" G_GUINT64_FORMAT
                           " nlink=%" G_GUINT64_FORMAT " blocks=%" G_GINT64_FORMAT " dev=%" G_GUINT64_FORMAT,
                           (guint)st->st_mode, (gint64)st->st_size, (gint64)st->st_mtime, (guint64)st->st_ino,
                           (guint64)st->st_nlink, (gint64)st->st_blocks, (guint64)st->st_dev);
}

/* ------------------------------------------------------------------------- */
/* A side                                                                    */
/* ------------------------------------------------------------------------- */

typedef struct {
    int side;
    DiskScan* scan;
    GString* out;
    guint salt;
    guint calls;
    gboolean chain;
} Ctx;

static DiskFilterVerdict filter(const gchar* rel, gboolean dir, gpointer data) {
    Ctx* c = data;
    guint h = g_str_hash(rel) ^ c->salt;
    if (c->chain) { /* a scan of /: only the folders down to the tree, and the tree */
        gchar* full = g_strconcat("/", rel, NULL);
        gsize n = strlen(full);
        gboolean above = strncmp(top, full, n) == 0 && top[n] == '/';
        gboolean below = strncmp(full, top, strlen(top)) == 0 && (full[strlen(top)] == '/' || full[strlen(top)] == '\0');
        g_free(full);
        if (above) return DISK_FILTER_KEEP;
        if (!below) return DISK_FILTER_SKIP;
    }
    g_string_append_printf(c->out, "\nfilter [%s] %d", rel, dir);
    if (c->calls++ % 5 == 0) { /* the progress while it runs */
        DiskScanSnapshot snap;
        (c->side ? disk_scan_snapshot : c_disk_scan_snapshot)(c->scan, &snap);
        dump_snapshot(c->out, &snap, (c->calls & 7) == 1);
        (c->side ? disk_scan_snapshot_clear : c_disk_scan_snapshot_clear)(&snap);
    }
    return h % 9 == 0 ? DISK_FILTER_SKIP : h % 9 == 1 ? DISK_FILTER_ALL : DISK_FILTER_KEEP;
}

typedef struct {
    gchar* root; /* NULL allowed */
    gboolean one_fs;
    gint n_excl;
    gchar* excl[4];
    gboolean filtered;
    guint salt;
    gint cancel;
    gint n_queries;
    gchar* queries[16];
    guint max[16];
    gint n_removes;
    gchar* removes[6];
} Plan;

static gchar* random_path(void) {
    gint w = pick(14);
    const gchar* base = made->len > 0 ? made->pdata[pick((gint)made->len)] : top;
    switch (w) {
    case 0: return g_strconcat(base, "/", NULL);
    case 1: return g_strconcat(base, "//", NULL);
    case 2: return g_build_filename(base, "missing", NULL);
    case 3: return g_strconcat(top, "x", NULL); /* shares the root's prefix */
    case 4: return g_strdup(top);
    case 5: return g_strdup(REMOTE);
    case 6: return g_strdup("/tmp");
    case 7: return g_strdup("");
    case 8: return g_strconcat(base, "/../", NULL);
    default: return g_strdup(base);
    }
}

/* A path made below root (local or remote), else any */
static gchar* random_path_under(const gchar* root) {
    GPtrArray* under = g_ptr_array_new();
    gchar* clean = root != NULL && root[0] != '\0' ? g_strdup(root) : g_strdup(top);
    while (strlen(clean) > 1 && clean[strlen(clean) - 1] == '/') clean[strlen(clean) - 1] = '\0';
    for (guint i = 0; i < made->len; i++) {
        const gchar* m = made->pdata[i];
        if (g_str_has_prefix(m, clean) && (m[strlen(clean)] == '/' || m[strlen(clean)] == '\0')) g_ptr_array_add(under, (gpointer)m);
    }
    gchar* path = under->len > 0 && pick(5) > 0 ? g_strdup(under->pdata[pick((gint)under->len)]) : random_path();
    g_ptr_array_unref(under);
    g_free(clean);
    return path;
}

static gchar* random_root(void) {
    gint w = pick(40);
    if (w < 16) return g_strdup(top);
    if (w < 18) return g_strconcat(top, "/", NULL);
    if (w == 18) return g_strconcat(top, "///", NULL);
    if (w == 19) return NULL;
    if (w == 20) return g_strdup("");
    if (w < 27) return g_strdup(REMOTE);
    if (w == 27) return g_strconcat(REMOTE, "/", NULL);
    if (w == 28) return g_build_filename(REMOTE, "missing", NULL);
    if (w < 31) return g_strdup(made->len > 0 ? made->pdata[pick((gint)made->len)] : top);
    if (w == 31) return g_build_filename(top, "missing", NULL);
    if (w == 32) return g_strconcat(top, "/../link", NULL);
    if (w == 33 && g_file_test("/dev/shm", G_FILE_TEST_IS_DIR)) return g_strdup("/dev/shm");
    if (w == 34 || w == 35) return g_strdup("/dev");
    if (w == 36 || w == 37) return g_strdup(pick(2) ? "/" : "//"); /* filtered down to the tree */
    return g_strdup(top);
}

static void run_side(int side, const Plan* p, GString* out) {
    gboolean chain = g_strcmp0(p->root, "/") == 0;
    Ctx c = { side, NULL, out, p->salt, 0, chain };
    DiskScan* s = (side ? disk_scan_new : c_disk_scan_new)(p->root, p->one_fs);
    c.scan = s;
    for (gint i = 0; i < p->n_excl; i++) (side ? disk_scan_exclude : c_disk_scan_exclude)(s, p->excl[i]);
    if (p->filtered || chain) (side ? disk_scan_set_filter : c_disk_scan_set_filter)(s, filter, &c);
    GCancellable* cancel = g_cancellable_new();
    cancel_after = p->cancel;
    cancel_calls = 0;
    fix_time = TRUE;
    (side ? disk_scan_run : c_disk_scan_run)(s, cancel);
    fix_time = FALSE;
    cancel_after = -1;
    g_object_unref(cancel);
    g_string_append(out, "\nroot ");
    dump_str(out, (side ? disk_scan_root_path : c_disk_scan_root_path)(s));
    g_string_append_printf(out, " cancelled=%d", (side ? disk_scan_cancelled : c_disk_scan_cancelled)(s));
    DiskNode* root = (side ? disk_scan_root : c_disk_scan_root)(s);
    dump_node(out, root, 0, NULL);
    dump_stats(out, (side ? disk_scan_stats : c_disk_scan_stats)(s));
    DiskScanSnapshot snap;
    (side ? disk_scan_snapshot : c_disk_scan_snapshot)(s, &snap);
    dump_snapshot(out, &snap, TRUE);
    (side ? disk_scan_snapshot_clear : c_disk_scan_snapshot_clear)(&snap);

    for (gint i = 0; i < p->n_queries; i++) {
        const gchar* q = p->queries[i];
        g_string_append(out, "\nquery ");
        dump_str(out, q);
        DiskNode* n = (side ? disk_scan_find : c_disk_scan_find)(s, q);
        gchar* path = (side ? disk_node_path : c_disk_node_path)(n);
        g_string_append(out, " find=");
        dump_str(out, path);
        g_free(path);
        g_string_append_printf(out, " excluded=%d", (side ? disk_scan_is_excluded : c_disk_scan_is_excluded)(s, q));
        GStatBuf st;
        memset(&st, 0, sizeof st);
        gboolean ok = (side ? disk_scan_lstat : c_disk_scan_lstat)(s, q, &st);
        dump_stat(out, ok, &st);
        DiskNode* at = n != NULL ? n : root;
        g_string_append_printf(out, " other=%" G_GUINT64_FORMAT "/%" G_GUINT64_FORMAT,
                               (side ? disk_node_other_files_size : c_disk_node_other_files_size)(at),
                               (side ? disk_node_other_files_count : c_disk_node_other_files_count)(at));
        GArray* entries = (side ? disk_node_entries : c_disk_node_entries)(at, p->max[i]);
        for (guint k = 0; k < entries->len; k++) {
            const DiskEntry* e = &g_array_index(entries, DiskEntry, k);
            g_string_append_printf(out, " (%" G_GUINT64_FORMAT " %s %s %" G_GUINT64_FORMAT ")", e->size,
                                   e->dir != NULL ? e->dir->name : "-", e->file != NULL ? e->file : "-", e->count);
            if (e->dir != NULL && e->dir->parent != at) g_string_append(out, " BAD-DIR");
        }
        g_array_unref(entries);
    }
    for (gint i = 0; i < p->n_removes; i++) {
        g_string_append(out, "\nremove ");
        dump_str(out, p->removes[i]);
        g_string_append_printf(out, " = %d", (side ? disk_scan_remove : c_disk_scan_remove)(s, p->removes[i]));
        dump_node(out, root, 0, NULL);
        dump_stats(out, (side ? disk_scan_stats : c_disk_scan_stats)(s));
    }
    (side ? disk_scan_free : c_disk_scan_free)(s);
}

static gint pure_checks(void) {
    gint differences = 0;
    for (gint i = 0; i < 40; i++) {
        gint64 now = pick(3) == 0 ? (gint64)g_rand_int(rnd) : NOW;
        gint64 m = pick(2) ? now - AGES[pick(G_N_ELEMENTS(AGES))] + pick(3) - 1 : (gint64)g_rand_int(rnd) - G_MAXINT32;
        if (pick(20) == 0) m = pick(2) ? G_MININT64 : G_MAXINT64;
        guint64 size = pick(2) ? (guint64)SIZES[pick(G_N_ELEMENTS(SIZES))] + (guint64)pick(3) - 1 : g_rand_int(rnd);
        if (pick(20) == 0) size = G_MAXUINT64;
        if (c_disk_age_of(m, now) != disk_age_of(m, now) || c_disk_size_of(size) != disk_size_of(size)) {
            differences++;
            printf("DIFF age/size %" G_GINT64_FORMAT " %" G_GUINT64_FORMAT "\n", m, size);
        }
    }
    for (gint g = -2; g < DISK_SIZE_COUNT + 2; g++) {
        gint64 a1 = 7, a2 = 7, b1 = 7, b2 = 7;
        c_disk_size_bounds((DiskSize)g, &a1, &a2);
        disk_size_bounds((DiskSize)g, &b1, &b2);
        c_disk_size_bounds((DiskSize)g, NULL, NULL);
        disk_size_bounds((DiskSize)g, NULL, NULL);
        if (a1 != b1 || a2 != b2) {
            differences++;
            printf("DIFF bounds %d\n", g);
        }
    }
    /* NULL arguments */
    DiskScanSnapshot a, b;
    memset(&a, 1, sizeof a);
    memset(&b, 1, sizeof b);
    c_disk_scan_snapshot(NULL, &a);
    disk_scan_snapshot(NULL, &b);
    c_disk_scan_free(NULL);
    disk_scan_free(NULL);
    c_disk_scan_run(NULL, NULL);
    disk_scan_run(NULL, NULL);
    c_disk_scan_exclude(NULL, "x");
    disk_scan_exclude(NULL, "x");
    c_disk_scan_set_filter(NULL, NULL, NULL);
    disk_scan_set_filter(NULL, NULL, NULL);
    c_disk_scan_snapshot_clear(NULL);
    disk_scan_snapshot_clear(NULL);
    GStatBuf st;
    if (memcmp(&a, &b, sizeof a) != 0 || c_disk_scan_root_path(NULL) != disk_scan_root_path(NULL) ||
        c_disk_scan_root(NULL) != disk_scan_root(NULL) || c_disk_scan_stats(NULL) != disk_scan_stats(NULL) ||
        c_disk_scan_cancelled(NULL) != disk_scan_cancelled(NULL) ||
        c_disk_scan_is_excluded(NULL, "x") != disk_scan_is_excluded(NULL, "x") ||
        c_disk_scan_lstat(NULL, "/", &st) != disk_scan_lstat(NULL, "/", &st) ||
        c_disk_scan_find(NULL, "/") != disk_scan_find(NULL, "/") ||
        c_disk_scan_remove(NULL, "/") != disk_scan_remove(NULL, "/") || c_disk_node_path(NULL) != disk_node_path(NULL) ||
        c_disk_node_other_files_size(NULL) != disk_node_other_files_size(NULL) ||
        c_disk_node_other_files_count(NULL) != disk_node_other_files_count(NULL)) {
        differences++;
        printf("DIFF NULL arguments\n");
    }
    GArray* ea = c_disk_node_entries(NULL, 3);
    GArray* eb = disk_node_entries(NULL, 3);
    if (ea->len != eb->len || g_array_get_element_size(ea) != g_array_get_element_size(eb)) {
        differences++;
        printf("DIFF entries NULL\n");
    }
    g_array_unref(ea);
    g_array_unref(eb);
    /* A scan with NULL paths in its calls */
    for (int side = 0; side < 2; side++) {
        DiskScan* s = (side ? disk_scan_new : c_disk_scan_new)(top, FALSE);
        (side ? disk_scan_exclude : c_disk_scan_exclude)(s, NULL);
        (side ? disk_scan_exclude : c_disk_scan_exclude)(s, "");
        gboolean r = (side ? disk_scan_is_excluded : c_disk_scan_is_excluded)(s, NULL) ||
                     (side ? disk_scan_is_excluded : c_disk_scan_is_excluded)(s, "") ||
                     (side ? disk_scan_find : c_disk_scan_find)(s, NULL) != NULL ||
                     (side ? disk_scan_remove : c_disk_scan_remove)(s, NULL) ||
                     (side ? disk_scan_lstat : c_disk_scan_lstat)(s, NULL, &st);
        if (r) {
            differences++;
            printf("DIFF NULL paths side %d\n", side);
        }
        (side ? disk_scan_free : c_disk_scan_free)(s);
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
    top = g_build_filename(work, "tree", NULL);
    remote_real = g_build_filename(work, "rmt", NULL);
    gchar* link = g_build_filename(work, "link", NULL);
    g_unlink(link);
    if (symlink("tree", link) != 0) g_printerr("symlink failed\n");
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
        made = g_ptr_array_new_with_free_func(g_free);
        locked = g_ptr_array_new_with_free_func(g_free);
        g_clear_pointer(&last_file, g_free);
        make_tree(top, 0);
        g_clear_pointer(&last_file, g_free);
        make_tree(remote_real, 0);
        for (guint i = 0; i < locked->len; i++) chmod(locked->pdata[i], pick(2) ? 0 : 0300);
        if (g_chdir(top) != 0) g_printerr("chdir failed\n");
        for (gint scan = 0; scan < 2; scan++) {
            Plan p = { 0 };
            p.root = random_root();
            p.one_fs = pick(2) || g_strcmp0(p.root, "/dev") == 0;
            p.n_excl = pick(3) == 0 ? 1 + pick(4) : 0;
            for (gint i = 0; i < p.n_excl; i++) p.excl[i] = pick(2) ? random_path_under(p.root) : random_path();
            p.filtered = pick(4) == 0;
            if (g_strcmp0(p.root, "//") == 0) {
                g_free(p.root);
                p.root = g_strdup("/");
            }
            p.salt = g_rand_int(rnd);
            p.cancel = pick(5) == 0 ? pick(30) : -1;
            p.n_queries = pick(17);
            for (gint i = 0; i < p.n_queries; i++) {
                p.queries[i] = pick(2) ? random_path_under(p.root) : random_path();
                p.max[i] = (guint)pick(9);
            }
            p.n_removes = pick(7);
            for (gint i = 0; i < p.n_removes; i++) p.removes[i] = random_path_under(p.root);
            GString* outs[2];
            for (int side = 0; side < 2; side++) {
                outs[side] = g_string_new(NULL);
                run_side(side, &p, outs[side]);
            }
            comparisons++;
            if (verbose) printf("round %d scan %d:%s\n", round, scan, outs[0]->str);
            if (strcmp(outs[0]->str, outs[1]->str) != 0) {
                differences++;
                if (differences <= 3) printf("DIFF round %d scan %d\n--- C:%s\n--- Rust:%s\n", round, scan, outs[0]->str, outs[1]->str);
            }
            g_string_free(outs[0], TRUE);
            g_string_free(outs[1], TRUE);
            g_free(p.root);
            for (gint i = 0; i < p.n_excl; i++) g_free(p.excl[i]);
            for (gint i = 0; i < p.n_queries; i++) g_free(p.queries[i]);
            for (gint i = 0; i < p.n_removes; i++) g_free(p.removes[i]);
        }
        comparisons++;
        differences += pure_checks();
        if (g_chdir(work) != 0) g_printerr("chdir failed\n");
        g_ptr_array_unref(made);
        g_ptr_array_unref(locked);
    }
    rm_tree(top);
    rm_tree(remote_real);
    vfs_shutdown();
    printf("%d rounds, %d comparisons, %d differences\n", rounds, comparisons, differences);
    return differences == 0 ? 0 : 1;
}
