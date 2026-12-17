/* Differential test of disk_remote (tools/rust_difftest.sh src/core/disk_remote.c):
 * the old C (c_disk_remote_*) and the Rust (disk_remote_*) get the same
 * random find records (good ones, then damaged: types, numbers huge,
 * negative, with fractions in every field, blanks, missing fields, paths
 * with slashes, "." and repeats), and their listings are compared: each
 * answer, the rel pointer, the root and every folder's entries (all the
 * GStatBuf fields that find fills).
 *
 * usage: tools/rust_difftest.sh src/core/disk_remote.c <old> tools/rust_diff/diff_disk_remote.c <rounds> <seed> */
#include "core/disk_remote.h"

#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>

gchar* c_disk_remote_command(gboolean one_filesystem);
DiskRemoteListing* c_disk_remote_listing_new(void);
void c_disk_remote_listing_free(DiskRemoteListing* l);
gboolean c_disk_remote_listing_add(DiskRemoteListing* l, const gchar* record, const gchar** rel);
const GStatBuf* c_disk_remote_listing_root(const DiskRemoteListing* l);
GHashTable* c_disk_remote_listing_dir(const DiskRemoteListing* l, const gchar* rel);

typedef struct {
    gchar* (*command)(gboolean);
    DiskRemoteListing* (*listing_new)(void);
    void (*listing_free)(DiskRemoteListing*);
    gboolean (*add)(DiskRemoteListing*, const gchar*, const gchar**);
    const GStatBuf* (*root)(const DiskRemoteListing*);
    GHashTable* (*dir)(const DiskRemoteListing*, const gchar*);
} Api;

static const Api apis[2] = {
    { c_disk_remote_command, c_disk_remote_listing_new, c_disk_remote_listing_free, c_disk_remote_listing_add,
      c_disk_remote_listing_root, c_disk_remote_listing_dir },
    { disk_remote_command, disk_remote_listing_new, disk_remote_listing_free, disk_remote_listing_add,
      disk_remote_listing_root, disk_remote_listing_dir },
};

static GRand* rnd;

static gint pick(gint n) {
    return g_rand_int_range(rnd, 0, n);
}

static const gchar* const TYPES = "fdlpsbcDx ?";
static const gchar* const NUMS[] = { "0", "7", "4096", "1795343863.2176861390", "1795343863.", "18446744073709551615",
                                     "18446744073709551616", "99999999999999999999", "-3", "+5", " 12", "\t9", "x",
                                     "", "1.5", "0x10", "077", "1e3", "4294967297", "65537", "32768" };
static const gchar* const PATHS[] = { ".", "a", "a b.txt", "src", "src/link", "src/mnt", "src/mnt/x", "/abs",
                                      "a/", "a//b", "été/☃", "x y/z w", "..", "a/.", "", " ", "src/" };

static gchar* make_record(void) {
    GString* s = g_string_new(NULL);
    if (pick(20) == 0) {
        static const gchar* const BAD[] = { "", "f", "f ", "fx", "f 14", "ff 1 2 3 4 5 6 a", "f 1 2 3 4 5 6 ",
                                            "f 1 2 3 4 5 6", "f  1 2 3 4 5 6 a", "f 1 2 3.4.5 4 5 6 a",
                                            "f 1.2 2 3 4 5 6 a", "f 1 2 3 4 5 6  a" };
        g_string_append(s, BAD[pick(G_N_ELEMENTS(BAD))]);
        return g_string_free(s, FALSE);
    }
    g_string_append_c(s, TYPES[pick((gint)strlen(TYPES))]);
    g_string_append_c(s, pick(30) ? ' ' : '\t');
    for (int i = 0; i < 6; i++) {
        if (pick(3)) {
            if (i == 2)
                g_string_append_printf(s, "%u.%u", (guint)pick(2000000000), (guint)pick(1000000));
            else
                g_string_append_printf(s, "%u", (guint)pick(i == 4 ? 70000 : 100000));
        } else {
            g_string_append(s, NUMS[pick(G_N_ELEMENTS(NUMS))]);
        }
        g_string_append_c(s, pick(40) ? ' ' : (pick(2) ? '\t' : '.'));
    }
    g_string_append(s, PATHS[pick(G_N_ELEMENTS(PATHS))]);
    return g_string_free(s, FALSE);
}

static void log_stat(GString* s, const GStatBuf* st) {
    if (st == NULL) {
        g_string_append(s, "NULL");
        return;
    }
    g_string_append_printf(s, "[%o %" G_GINT64_FORMAT " %" G_GINT64_FORMAT " %" G_GINT64_FORMAT " %" G_GUINT64_FORMAT
                              " %" G_GUINT64_FORMAT " %" G_GUINT64_FORMAT " uid=%u gid=%u rdev=%" G_GUINT64_FORMAT
                              " at=%" G_GINT64_FORMAT " ct=%" G_GINT64_FORMAT " bs=%" G_GINT64_FORMAT "]",
                           (guint)st->st_mode, (gint64)st->st_size, (gint64)st->st_blocks, (gint64)st->st_mtime,
                           (guint64)st->st_dev, (guint64)st->st_ino, (guint64)st->st_nlink, (guint)st->st_uid,
                           (guint)st->st_gid, (guint64)st->st_rdev, (gint64)st->st_atime, (gint64)st->st_ctime,
                           (gint64)st->st_blksize);
}

static gint cmp_str(gconstpointer a, gconstpointer b) {
    return strcmp(*(const gchar* const*)a, *(const gchar* const*)b);
}

static void log_dir(GString* s, GHashTable* t) {
    if (t == NULL) {
        g_string_append(s, "NULL");
        return;
    }
    GPtrArray* keys = g_hash_table_get_keys_as_ptr_array(t);
    g_ptr_array_sort(keys, cmp_str);
    g_string_append_printf(s, "{%u", keys->len);
    for (guint i = 0; i < keys->len; i++) {
        gchar* e = g_strescape(keys->pdata[i], NULL);
        g_string_append_printf(s, " \"%s\"=", e);
        g_free(e);
        log_stat(s, g_hash_table_lookup(t, keys->pdata[i]));
    }
    g_string_append_c(s, '}');
    g_ptr_array_unref(keys);
}

int main(int argc, char** argv) {
    if (argc < 3) {
        g_printerr("usage: run <rounds> <seed>\n");
        return 2;
    }
    guint rounds = (guint)atoi(argv[1]);
    rnd = g_rand_new_with_seed((guint32)atoi(argv[2]));
    gboolean verbose = g_getenv("DIFF_VERBOSE") != NULL;
    guint64 differences = 0, comparisons = 0;
    for (guint round = 0; round < rounds; round++) {
        gint n = pick(40);
        gchar** records = g_new0(gchar*, n + 1);
        for (gint i = 0; i < n; i++) records[i] = make_record();
        gboolean null_rel = pick(4) == 0, null_record = pick(10) == 0, null_listing = pick(10) == 0;
        GString* res[2];
        for (int side = 0; side < 2; side++) {
            const Api* api = &apis[side];
            GString* s = res[side] = g_string_new(NULL);
            gchar* cmd = api->command(round & 1);
            g_string_append_printf(s, "cmd=%s\n", cmd);
            g_free(cmd);
            DiskRemoteListing* l = api->listing_new();
            g_string_append(s, "root0=");
            log_stat(s, api->root(l));
            for (gint i = 0; i < n; i++) {
                const gchar* rel = (const gchar*)0x1;
                gboolean ok = api->add(l, records[i], null_rel ? NULL : &rel);
                g_string_append_printf(s, " %d:", ok);
                if (!null_rel) {
                    if (rel == (const gchar*)0x1)
                        g_string_append(s, "-");
                    else
                        g_string_append_printf(s, "%td", rel - records[i]);
                }
            }
            if (null_record) g_string_append_printf(s, " null=%d", api->add(l, NULL, NULL));
            g_string_append(s, "\nroot=");
            log_stat(s, api->root(l));
            /* every folder a record named, and some others */
            for (gint i = 0; i <= n; i++) {
                const gchar* path = i < n ? records[i] : NULL;
                gchar* dir = NULL;
                if (path != NULL) {
                    const gchar* sp = strrchr(path, ' ');
                    const gchar* p = sp != NULL ? sp + 1 : path;
                    const gchar* slash = strrchr(p, '/');
                    dir = slash != NULL ? g_strndup(p, (gsize)(slash - p)) : g_strdup("");
                }
                g_string_append_printf(s, "\ndir %s=", dir != NULL ? dir : "(NULL)");
                log_dir(s, api->dir(l, dir));
                g_free(dir);
            }
            g_string_append(s, "\nsrc/mnt=");
            log_dir(s, api->dir(l, "src/mnt"));
            if (null_listing) {
                g_string_append_printf(s, " nullroot=%p", (const void*)api->root(NULL));
                g_string_append_printf(s, " nulldir=%p", (void*)api->dir(NULL, ""));
                api->listing_free(NULL);
            }
            api->listing_free(l);
        }
        comparisons++;
        if (verbose) g_print("%u: %s\n", round, res[0]->str);
        if (strcmp(res[0]->str, res[1]->str) != 0) {
            differences++;
            g_print("DIFF round %u\n  C:    %s\n  Rust: %s\n", round, res[0]->str, res[1]->str);
        }
        g_string_free(res[0], TRUE);
        g_string_free(res[1], TRUE);
        g_strfreev(records);
    }
    g_print("%u rounds, %" G_GUINT64_FORMAT " comparisons, %" G_GUINT64_FORMAT " differences\n", rounds, comparisons,
            differences);
    g_rand_free(rnd);
    return differences == 0 ? 0 : 1;
}
