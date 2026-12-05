/* Differential test: old C archive_listing (c_*, tools/rust_diff/
 * archive_listing_old.c: the C of <port>~1 with the fixes of the port) vs
 * the Rust port. usage: run <variants> <seed> <work dir> <dir>...: every
 * file of the dirs (made by tools/rust_diff/gen_listing.py and
 * gen_archives.py; their .names files are skipped) and <variants> copies of
 * each (cut, random bytes, a tar or ar header field or a gzip flag
 * changed), listed by both with random entry limits and cancelled or NULL
 * cancellables: the format, every entry (path, type, size, packed size,
 * mtime, link, encryption), counts and totals, the incomplete and single
 * flags, the inner name, size and head (SHA-1), the manifest, or the error
 * (domain, code, message); the format name and can_list of heads and cut
 * heads; format_label of every format and composed ones. Needs a build with
 * libarchive. */
#include "formats/archive_listing.h"

#include <glib/gstdio.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

const gchar* c_archive_listing_format_name(const guchar* head, gsize len);
gchar* c_archive_listing_format_label(const gchar* format);
gboolean c_archive_listing_can_list(const guchar* head, gsize len);
ArchiveListing* c_archive_list(const gchar* path, guint max_entries, GCancellable* cancellable, GError** error);
void c_archive_listing_free(ArchiveListing* listing);

static gint failures;
static glong compared, listings, entries, errors;

static void same(const gchar* what, const gchar* ctx, gchar* c, gchar* r) {
    compared++;
    if (g_strcmp0(c, r) != 0 && failures++ < 5) {
        gsize i = 0;
        while (c && r && c[i] != '\0' && c[i] == r[i]) i++;
        gsize from = i > 200 ? i - 200 : 0;
        printf("DIFF %s %s at %zu\n  C:    %.700s\n  Rust: %.700s\n", what, ctx, i, c ? c + from : "(null)",
               r ? r + from : "(null)");
    }
    g_free(c);
    g_free(r);
}

static gchar* dump(ArchiveListing* l, GError* error, gboolean rust) {
    GString* s = g_string_new(NULL);
    if (l == NULL) {
        g_string_append_printf(s, "error %s %d %s", error ? g_quark_to_string(error->domain) : "-",
                               error ? error->code : -1, error ? error->message : "-");
        if (rust) errors++;
        g_clear_error(&error);
        return g_string_free(s, FALSE);
    }
    if (rust) listings++;
    g_string_append_printf(s, "%s n%u f%u d%u size %" G_GUINT64_FORMAT " packed %" G_GUINT64_FORMAT
                              " inc%d single%d name %s inner %" G_GINT64_FORMAT,
                           l->format, l->n_entries, l->n_files, l->n_dirs, l->total_size, l->total_packed,
                           l->incomplete, l->single, l->inner_name ? l->inner_name : "-", l->inner_size);
    if (l->inner_head != NULL) {
        gsize len = 0;
        const guchar* data = g_bytes_get_data(l->inner_head, &len);
        gchar* sum = g_compute_checksum_for_data(G_CHECKSUM_SHA1, data ? data : (const guchar*)"", len);
        g_string_append_printf(s, " head %zu %s", len, sum);
        g_free(sum);
    }
    g_string_append_printf(s, "\nmanifest [%s]", l->manifest ? l->manifest : "-");
    for (guint i = 0; i < l->entries->len; i++) {
        const ArchiveEntry* e = &g_array_index(l->entries, ArchiveEntry, i);
        g_string_append_printf(s, "\n%s|%d|%" G_GUINT64_FORMAT "|%" G_GINT64_FORMAT "|%" G_GINT64_FORMAT "|%s|%d", e->path,
                               e->type, e->size, e->packed, e->mtime, e->link ? e->link : "-", e->encrypted);
        if (rust) entries++;
    }
    return g_string_free(s, FALSE);
}

static void list(const gchar* ctx, const gchar* path, GRand* rnd) {
    static const guint limits[] = { 0, 1, 3, 1000 };
    guint max = limits[g_rand_int_range(rnd, 0, G_N_ELEMENTS(limits))];
    gint mode = g_rand_int_range(rnd, 0, 10); /* 0: cancelled, 1: NULL error, else plain */
    GCancellable* cc = g_cancellable_new();
    GCancellable* rc = g_cancellable_new();
    if (mode == 0) {
        g_cancellable_cancel(cc);
        g_cancellable_cancel(rc);
    }
    gboolean null_cancellable = mode != 0 && g_rand_boolean(rnd);
    GError *ec = NULL, *er = NULL;
    ArchiveListing* lc = c_archive_list(path, max, null_cancellable ? NULL : cc, mode == 1 ? NULL : &ec);
    ArchiveListing* lr = archive_list(path, max, null_cancellable ? NULL : rc, mode == 1 ? NULL : &er);
    gchar* full = g_strdup_printf("%s max %u mode %d", ctx, max, mode);
    same("list", full, dump(lc, ec, FALSE), dump(lr, er, TRUE));
    if (lc != NULL && lr != NULL) {
        gchar* fc = c_archive_listing_format_label(lc->format);
        gchar* fr = archive_listing_format_label(lr->format);
        same("format_label", full, fc, fr);
    }
    c_archive_listing_free(lc);
    archive_listing_free(lr);
    g_free(full);
    g_object_unref(cc);
    g_object_unref(rc);
}

static void heads(const gchar* ctx, const guchar* data, gsize len) {
    const gchar* fc = c_archive_listing_format_name(data, len);
    const gchar* fr = archive_listing_format_name(data, len);
    same("format_name", ctx, g_strdup(fc ? fc : "NULL"), g_strdup(fr ? fr : "NULL"));
    same("can_list", ctx, g_strdup_printf("%d", c_archive_listing_can_list(data, len)),
         g_strdup_printf("%d", archive_listing_can_list(data, len)));
}

/* A random change of a copy */
static void mutate(GRand* rnd, guint8* d, gsize* len) {
    gsize n = *len;
    if (n == 0) return;
    switch (g_rand_int_range(rnd, 0, 5)) {
    case 0:
        *len = (gsize)g_rand_int_range(rnd, 0, (gint)n + 1);
        break;
    case 1:
        for (gint k = g_rand_int_range(rnd, 1, 10); k > 0; k--) d[g_rand_int_range(rnd, 0, (gint)n)] = (guint8)g_rand_int_range(rnd, 0, 256);
        break;
    case 2: { /* a tar header field: size, mtime, flag, magic (checksum kept or not) */
        gsize at = (gsize)g_rand_int_range(rnd, 0, (gint)(n / 512 + 1)) * 512;
        if (at + 512 > n) break;
        static const gsize fields[] = { 124, 130, 136, 156, 257, 345, 0 };
        gsize f = fields[g_rand_int_range(rnd, 0, G_N_ELEMENTS(fields))];
        d[at + f] = (guint8)"0127x LK5\200"[g_rand_int_range(rnd, 0, 11)];
        if (g_rand_boolean(rnd)) { /* fix the checksum */
            glong sum = 0;
            for (gsize i = 0; i < 512; i++) sum += (i >= 148 && i < 156) ? ' ' : d[at + i];
            gchar field[9];
            g_snprintf(field, sizeof field, "%06lo", sum);
            memcpy(d + at + 148, field, 7);
            d[at + 155] = ' ';
        }
        break;
    }
    case 3: { /* an ar header field */
        for (gsize p = 8; p + 60 <= n; p += 2) {
            if (d[p + 58] == '`' && d[p + 59] == '\n' && g_rand_int_range(rnd, 0, 3) == 0) {
                gsize f = (gsize)g_rand_int_range(rnd, 0, 60);
                d[p + f] = (guint8)"/#1 0123456789-\n"[g_rand_int_range(rnd, 0, 16)];
                break;
            }
        }
        break;
    }
    default: /* gzip flags */
        if (n > 3 && d[0] == 0x1f) d[3] = (guint8)g_rand_int_range(rnd, 0, 32);
        break;
    }
}

static gint by_name(gconstpointer a, gconstpointer b) { return strcmp(*(gchar* const*)a, *(gchar* const*)b); }

int main(int argc, char** argv) {
    if (argc < 5) {
        fprintf(stderr, "usage: %s <variants> <seed> <work dir> <dir>...\n", argv[0]);
        return 2;
    }
    gint variants = atoi(argv[1]);
    GRand* rnd = g_rand_new_with_seed((guint32)atoi(argv[2]));
    const gchar* work = argv[3];
    g_mkdir_with_parents(work, 0700);
    GPtrArray* files = g_ptr_array_new_with_free_func(g_free);
    for (gint a = 4; a < argc; a++) {
        GDir* dir = g_dir_open(argv[a], 0, NULL);
        if (dir == NULL) return 2;
        for (const gchar* n; (n = g_dir_read_name(dir)) != NULL;) {
            if (!g_str_has_suffix(n, ".names")) g_ptr_array_add(files, g_build_filename(argv[a], n, NULL));
        }
        g_dir_close(dir);
    }
    g_ptr_array_sort(files, by_name);
    gchar* copy_path = g_build_filename(work, "copy", NULL);
    for (guint i = 0; i < files->len; i++) {
        const gchar* path = g_ptr_array_index(files, i);
        gchar* data = NULL;
        gsize len = 0;
        if (!g_file_get_contents(path, &data, &len, NULL)) continue;
        list(path, path, rnd);
        heads(path, (const guchar*)data, MIN(len, (gsize)512));
        heads(path, (const guchar*)data, (gsize)g_rand_int_range(rnd, 0, (gint)MIN(len, (gsize)600) + 1));
        for (gint v = 0; v < variants; v++) {
            guint8* copy = g_memdup2(data, len);
            gsize copy_len = len;
            for (gint k = g_rand_int_range(rnd, 1, 4); k > 0; k--) mutate(rnd, copy, &copy_len);
            g_file_set_contents(copy_path, (const gchar*)copy, (gssize)copy_len, NULL);
            gchar* ctx = g_strdup_printf("%s variant %d", path, v);
            list(ctx, copy_path, rnd);
            heads(ctx, copy, MIN(copy_len, (gsize)512));
            g_free(ctx);
            g_free(copy);
        }
        g_free(data);
    }
    list("missing", "/nonexistent/x.tar", rnd);
    list("directory", work, rnd);
    static const gchar* const formats[] = { "ZIP archive", "tar archive", "gzip-compressed tar archive",
                                            "xz-compressed tar archive", "LZ4-compressed file", "archive",
                                            "foo-compressed bar", "-compressed ", "x-compressed -compressed y",
                                            "RPM package", "", "Zstandard-compressed cpio archive" };
    for (guint i = 0; i < G_N_ELEMENTS(formats); i++) {
        same("format_label", formats[i], c_archive_listing_format_label(formats[i]),
             archive_listing_format_label(formats[i]));
    }
    same("format_label", "NULL", c_archive_listing_format_label(NULL), archive_listing_format_label(NULL));
    heads("NULL", NULL, 0);
    for (gint i = 0; i < 20000; i++) {
        guchar h[600];
        for (gsize k = 0; k < sizeof h; k++) h[k] = (guchar)g_rand_int_range(rnd, 0, g_rand_boolean(rnd) ? 256 : 3);
        static const gchar* const magics[] = { "PK\3\4", "PK\5\6", "\x1F\x8B", "BZh", "\xFD" "7zXZ", "\x28\xB5\x2F\xFD",
                                               "LZIP", "7z\xBC\xAF\x27\x1C", "Rar!\x1A\x07", "!<arch>\n",
                                               "\xED\xAB\xEE\xDB", "MSCF" };
        const gchar* m = magics[g_rand_int_range(rnd, 0, G_N_ELEMENTS(magics))];
        if (g_rand_boolean(rnd)) memcpy(h, m, strlen(m));
        if (g_rand_int_range(rnd, 0, 4) == 0) memcpy(h + 257, "ustar", 5);
        gsize len = (gsize)g_rand_int_range(rnd, 0, sizeof h + 1);
        if (g_rand_int_range(rnd, 0, 3) == 0) len = (gsize)g_rand_int_range(rnd, 0, (gint)strlen(m) + 1);
        heads("random head", h, len);
    }
    printf("%u files, %ld listings, %ld entries, %ld errors, %ld comparisons, %d differences\n", files->len, listings,
           entries, errors, compared, failures);
    g_unlink(copy_path);
    g_free(copy_path);
    return failures != 0;
}
