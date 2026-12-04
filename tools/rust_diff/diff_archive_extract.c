/* Differential test: old C archive_extract (c_*, git show <port>~1) vs the
 * Rust port. usage: run <dir> <seed> <work dir>: every archive of dir (made
 * by tools/rust_diff/gen_archives.py, with its .names list) extracted by
 * both, each name of its list with a random size limit, a cancelled
 * cancellable now and then, and a destination that may sit under a file or
 * be a directory: result, error (domain, code, message with the work
 * folder of each side named alike, the temporary file name masked), the file written (SHA-1) or none; then
 * can_browse, clean_path and cache_path on the names, the archives, every
 * suffix of both lists and random strings, and a missing archive. Needs a build with libarchive. */
#include "formats/archive_extract.h"

#include <glib/gstdio.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

gboolean c_archive_extract_can_browse(const gchar* name);
gchar* c_archive_extract_clean_path(const gchar* entry);
gchar* c_archive_extract_cache_path(const gchar* archive, const gchar* entry);
gboolean c_archive_extract_entry(const gchar* archive, const gchar* entry, const gchar* dest, guint64 max_size,
                                 GCancellable* cancellable, GError** error);

static gint failures;
static glong compared, extracted, errors;

static void same(const gchar* what, const gchar* ctx, gchar* c, gchar* r) {
    compared++;
    if (g_strcmp0(c, r) != 0 && failures++ < 5) printf("DIFF %s %s\n  C:    %.600s\n  Rust: %.600s\n", what, ctx, c, r);
    g_free(c);
    g_free(r);
}

static gchar* replace(const gchar* s, const gchar* what, const gchar* by) {
    gchar** parts = g_strsplit(s, what, -1);
    gchar* out = g_strjoinv(by, parts);
    g_strfreev(parts);
    return out;
}

/* What one side did: result, error, the file at dest */
static gchar* outcome(gboolean ok, GError* error, const gchar* dest, const gchar* root, gboolean count) {
    gchar* message = error ? replace(error->message, root, "ROOT") : g_strdup("-");
    /* the random name of g_file_set_contents()'s temporary file */
    GRegex* tmp = g_regex_new("\\.[A-Za-z0-9]{6}\xe2\x80\x9d", 0, 0, NULL);
    gchar* masked = g_regex_replace_literal(tmp, message, -1, 0, ".XXXXXX\xe2\x80\x9d", 0, NULL);
    g_regex_unref(tmp);
    g_free(message);
    message = masked;
    gchar* sum = NULL;
    gchar* data = NULL;
    gsize len = 0;
    if (g_file_test(dest, G_FILE_TEST_IS_REGULAR) && g_file_get_contents(dest, &data, &len, NULL)) {
        sum = g_compute_checksum_for_data(G_CHECKSUM_SHA1, (const guchar*)data, len);
    }
    if (count) {
        if (ok) extracted++;
        if (error) errors++;
    }
    gchar* out = g_strdup_printf("ok%d %s %d %s | %s %zu", ok, error ? g_quark_to_string(error->domain) : "-",
                                 error ? error->code : -1, message, sum ? sum : "no file", len);
    g_clear_error(&error);
    g_free(message);
    g_free(sum);
    g_free(data);
    return out;
}

static void rm_rf(const gchar* path) {
    if (g_file_test(path, G_FILE_TEST_IS_DIR) && !g_file_test(path, G_FILE_TEST_IS_SYMLINK)) {
        GDir* d = g_dir_open(path, 0, NULL);
        for (const gchar* n; d && (n = g_dir_read_name(d)) != NULL;) {
            gchar* sub = g_build_filename(path, n, NULL);
            rm_rf(sub);
            g_free(sub);
        }
        if (d) g_dir_close(d);
        g_rmdir(path);
    } else {
        g_unlink(path);
    }
}

/* The destination of one side under root: plain, nested, under a file or a directory */
static gchar* make_dest(const gchar* root, gint kind) {
    g_mkdir_with_parents(root, 0700);
    switch (kind) {
    case 0: {
        gchar* blocker = g_build_filename(root, "file", NULL);
        g_file_set_contents(blocker, "x", 1, NULL);
        g_free(blocker);
        return g_build_filename(root, "file", "sub", "out", NULL);
    }
    case 1: {
        gchar* dir = g_build_filename(root, "isdir", NULL);
        g_mkdir_with_parents(dir, 0700);
        return dir;
    }
    case 2:
        return g_build_filename(root, "n1", "n2", "n3", "out.bin", NULL);
    default:
        return g_build_filename(root, "out", NULL);
    }
}

static void extract(const gchar* work, const gchar* archive, const gchar* entry, GRand* rnd) {
    static const guint64 limits[] = { 0, 1, 10, 4096, 65536, 65537, 100000, 299999, 300000, G_MAXUINT64 };
    guint64 max = limits[g_rand_int_range(rnd, 0, G_N_ELEMENTS(limits))];
    gint kind = g_rand_int_range(rnd, 0, 12);
    gboolean cancel = g_rand_int_range(rnd, 0, 10) == 0;
    gchar* croot = g_build_filename(work, "c", NULL);
    gchar* rroot = g_build_filename(work, "r", NULL);
    gchar* cdest = make_dest(croot, kind);
    gchar* rdest = make_dest(rroot, kind);
    GCancellable* cc = g_cancellable_new();
    GCancellable* rc = g_cancellable_new();
    if (cancel) {
        g_cancellable_cancel(cc);
        g_cancellable_cancel(rc);
    }
    gboolean pass_null_cancellable = g_rand_boolean(rnd);
    GError *ec = NULL, *er = NULL;
    gboolean okc = c_archive_extract_entry(archive, entry, cdest, max, pass_null_cancellable ? NULL : cc, &ec);
    gboolean okr = archive_extract_entry(archive, entry, rdest, max, pass_null_cancellable ? NULL : rc, &er);
    gchar* ctx = g_strdup_printf("%s [%s] max %" G_GUINT64_FORMAT " dest %d cancel %d", archive, entry, max, kind,
                                 cancel && !pass_null_cancellable);
    same("extract", ctx, outcome(okc, ec, cdest, croot, FALSE), outcome(okr, er, rdest, rroot, TRUE));
    /* NULL error: no crash, same result */
    if (g_rand_int_range(rnd, 0, 4) == 0) {
        rm_rf(croot);
        rm_rf(rroot);
        g_free(cdest);
        g_free(rdest);
        cdest = make_dest(croot, kind);
        rdest = make_dest(rroot, kind);
        same("extract NULL error", ctx, g_strdup_printf("%d", c_archive_extract_entry(archive, entry, cdest, max, NULL, NULL)),
             g_strdup_printf("%d", archive_extract_entry(archive, entry, rdest, max, NULL, NULL)));
    }
    g_free(ctx);
    g_object_unref(cc);
    g_object_unref(rc);
    rm_rf(croot);
    rm_rf(rroot);
    g_free(cdest);
    g_free(rdest);
    g_free(croot);
    g_free(rroot);
}

static void names(const gchar* ctx, const gchar* name, const gchar* archive) {
    same("can_browse", ctx, g_strdup_printf("%d", c_archive_extract_can_browse(name)),
         g_strdup_printf("%d", archive_extract_can_browse(name)));
    same("clean_path", ctx, c_archive_extract_clean_path(name), archive_extract_clean_path(name));
    same("cache_path", ctx, c_archive_extract_cache_path(archive, name), archive_extract_cache_path(archive, name));
}

static gint by_name(gconstpointer a, gconstpointer b) { return strcmp(*(gchar* const*)a, *(gchar* const*)b); }

int main(int argc, char** argv) {
    if (argc < 4) {
        fprintf(stderr, "usage: %s <dir> <seed> <work dir>\n", argv[0]);
        return 2;
    }
    GRand* rnd = g_rand_new_with_seed((guint32)atoi(argv[2]));
    const gchar* work = argv[3];
    gchar* cache = g_build_filename(work, "cache", NULL);
    g_setenv("XDG_CACHE_HOME", cache, TRUE);
    GDir* dir = g_dir_open(argv[1], 0, NULL);
    if (dir == NULL) return 2;
    GPtrArray* files = g_ptr_array_new_with_free_func(g_free);
    for (const gchar* n; (n = g_dir_read_name(dir)) != NULL;) {
        if (!g_str_has_suffix(n, ".names")) g_ptr_array_add(files, g_build_filename(argv[1], n, NULL));
    }
    g_dir_close(dir);
    g_ptr_array_sort(files, by_name);
    for (guint i = 0; i < files->len; i++) {
        const gchar* archive = g_ptr_array_index(files, i);
        gchar* list_path = g_strconcat(archive, ".names", NULL);
        gchar* list = NULL;
        if (!g_file_get_contents(list_path, &list, NULL, NULL)) list = g_strdup("");
        gchar** entries = g_strsplit(list, "\n", -1);
        names(archive, archive, archive);
        for (gint k = 0; entries[k] != NULL; k++) {
            extract(work, archive, entries[k], rnd);
            names(entries[k], entries[k], archive);
        }
        g_strfreev(entries);
        g_free(list);
        g_free(list_path);
    }
    extract(work, "/nonexistent/x.tar", "a.txt", rnd);
    extract(work, argv[1], "a.txt", rnd); /* a directory */
    names("missing archive", "a.txt", "/nonexistent/x.tar");
    names("NULL", NULL, "/nonexistent/x.tar");
    static const gchar* const exts[] = { ".zip", ".jar", ".war", ".ear", ".apk", ".aar", ".whl", ".nupkg", ".vsix",
                                         ".xpi", ".cbz", ".tar", ".tgz", ".tbz", ".tbz2", ".txz", ".tzst", ".tar.gz",
                                         ".tar.bz2", ".tar.xz", ".tar.zst", ".tar.lz", ".tar.lzma", ".tar.lz4", ".tar.z",
                                         ".7z", ".rar", ".cbr", ".iso", ".cpio", ".cab", ".deb", ".rpm", ".gz", ".xz" };
    for (guint i = 0; i < G_N_ELEMENTS(exts); i++) { /* every suffix, alone, named, in capitals */
        gchar* up = g_ascii_strup(exts[i], -1);
        gchar* named = g_strconcat("a", exts[i], NULL);
        gchar* named_up = g_strconcat("dir/a", up, NULL);
        gchar* cut = g_strndup(named, strlen(named) - 1);
        const gchar* all[] = { exts[i], up, named, named_up, cut };
        for (guint k = 0; k < G_N_ELEMENTS(all); k++) names(all[k], all[k], "/nonexistent");
        g_free(up);
        g_free(named);
        g_free(named_up);
        g_free(cut);
    }
    static const gchar* const pieces[] = { "a", "/", "/", ".", "..", "\\", ":", ".tar", ".gz", ".ZIP", ".7z", "x", "é",
                                           ".tar.Z", ".cbr", ".Deb" };
    for (gint i = 0; i < 30000; i++) {
        GString* s = g_string_new(NULL);
        for (gint k = g_rand_int_range(rnd, 0, 8); k > 0; k--) {
            g_string_append(s, pieces[g_rand_int_range(rnd, 0, G_N_ELEMENTS(pieces))]);
        }
        gchar* archive = files->len > 0 ? g_ptr_array_index(files, g_rand_int_range(rnd, 0, (gint)files->len)) : NULL;
        names(s->str, s->str, archive != NULL ? archive : "/nonexistent");
        g_string_free(s, TRUE);
    }
    printf("%u archives, %ld extracted, %ld errors, %ld comparisons, %d differences\n", files->len, extracted, errors,
           compared, failures);
    return failures != 0;
}
