/* Differential test of office97 (tools/rust_difftest.sh src/office/office97.c):
 * the old C (c_office97_*) and the Rust (office97_*) on the same files.
 *
 * Files: the Office 97 fixtures as they are, with bytes changed or cut;
 * compound files built with tests/ole_builder.h from the streams of the
 * fixtures (whole, cut, with bytes changed) mixed with random streams,
 * under the names that pick the format (WordDocument, Workbook, Book,
 * PowerPoint Document, __substg1.0_*, EncryptedSummary, EncryptionInfo),
 * in storages, names with control characters, up to 260 entries (past the
 * 200 listed); a file that is not a compound file and a missing one.
 * Parameters: name NULL or not, size -1 or the length, max_text, zoom,
 * max_drawn, raw. Compared: the whole PreviewDoc (text, spans, images,
 * flags) or the error; office97_format() and office97_summary() with a
 * reason on the same readers.
 *
 * usage: tools/rust_difftest.sh src/office/office97.c <old> tools/rust_diff/diff_office97.c <rounds> <seed> <fixtures...> */
#include "office/office97.h"

#include "../../tests/ole_builder.h"

#include <glib/gstdio.h>
#include <stdlib.h>
#include <string.h>

Office97Format c_office97_format(const OleReader* ole);
const gchar* c_office97_format_label(Office97Format format);
PreviewDoc* c_office97_preview(const gchar* path, const gchar* name, gint64 size, gsize max_text, gdouble zoom,
                               guint max_drawn, gboolean raw, GError** error);
PreviewDoc* c_office97_summary(OleReader* ole, const gchar* name, gint64 size, const gchar* reason);

static GRand* rnd;

static gint pick(gint n) {
    return g_rand_int_range(rnd, 0, n);
}

typedef struct {
    gchar* path;
    GBytes* data;
} Stream;

static GPtrArray* streams; /* Stream*, from the fixtures */
static GPtrArray* fixtures; /* GBytes* */

static void load_fixture(const gchar* file) {
    gchar* data = NULL;
    gsize len = 0;
    if (!g_file_get_contents(file, &data, &len, NULL)) {
        g_printerr("cannot read %s\n", file);
        exit(2);
    }
    g_ptr_array_add(fixtures, g_bytes_new_take(data, len));
    OleReader* ole = ole_reader_open(file, NULL);
    if (ole == NULL) return;
    for (guint i = 0; i < ole_reader_get_n_entries(ole); i++) {
        OleEntryInfo info;
        if (!ole_reader_get_info(ole, i, &info) || info.type != OLE_ENTRY_STREAM) continue;
        GBytes* b = ole_reader_read_entry(ole, i, 1 << 20, NULL);
        if (b == NULL) continue;
        Stream* s = g_new(Stream, 1);
        s->path = g_strdup(info.path);
        s->data = b;
        g_ptr_array_add(streams, s);
    }
    ole_reader_free(ole);
}

static GBytes* damage(GBytes* in) {
    gsize len = 0;
    const guint8* d = g_bytes_get_data(in, &len);
    guint8* out = g_memdup2(d, len);
    switch (pick(3)) {
    case 0: /* bytes changed */
        for (gint n = 1 + pick(8); n > 0 && len > 0; n--) out[pick((gint)MIN(len, G_MAXINT))] = (guint8)pick(256);
        break;
    case 1: /* cut */
        len = len > 0 ? (gsize)pick((gint)MIN(len, G_MAXINT)) : 0;
        break;
    default: /* both */
        for (gint n = 1 + pick(3); n > 0 && len > 0; n--) out[pick((gint)MIN(len, G_MAXINT))] = (guint8)pick(256);
        if (len > 0) len -= (gsize)pick((gint)MIN(len, 64));
        break;
    }
    return g_bytes_new_take(out, len);
}

static const gchar* const NAMES[] = { "WordDocument", "Workbook", "Book", "PowerPoint Document",
                                      "__substg1.0_0037001F", "__substg1.0_1000001F", "EncryptedSummary",
                                      "EncryptionInfo", "\005SummaryInformation", "\005DocumentSummaryInformation",
                                      "1Table", "0Table", "Current User", "Pictures", "Contents", "Data",
                                      "\001CompObj", "Storage/Inner", "Dir/Sub/Deep", "__nameid_version1.0/x",
                                      "été", "a\tb", "\037x", " \177" };

/* A compound file of random streams */
static GBytes* build_file(void) {
    OleBuilder* ob = ole_builder_new();
    GHashTable* used = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, NULL);
    gint n = pick(10) == 0 ? 200 + pick(60) : pick(12);
    for (gint i = 0; i < n; i++) {
        gchar* path;
        GBytes* data;
        if (streams->len > 0 && pick(3)) {
            Stream* s = streams->pdata[pick((gint)streams->len)];
            path = g_strdup(pick(4) ? s->path : NAMES[pick(G_N_ELEMENTS(NAMES))]);
            data = pick(4) ? g_bytes_ref(s->data) : damage(s->data);
        } else {
            path = n > 50 ? g_strdup_printf("s%d", i) : g_strdup(NAMES[pick(G_N_ELEMENTS(NAMES))]);
            gsize len = (gsize)pick(600);
            guint8* bytes = g_malloc(len + 1);
            for (gsize k = 0; k < len; k++) bytes[k] = (guint8)pick(256);
            data = g_bytes_new_take(bytes, len);
        }
        if (g_hash_table_contains(used, path)) {
            g_free(path);
            if (n <= 50) {
                g_bytes_unref(data);
                continue;
            }
            path = g_strdup_printf("s%d", i); /* past 200 entries: every one counts */
            g_bytes_unref(data);
            data = g_bytes_new_static("abc", 3);
        }
        gsize len = 0;
        const void* d = g_bytes_get_data(data, &len);
        ole_builder_add(ob, path, d, len);
        g_hash_table_add(used, path);
        g_bytes_unref(data);
    }
    g_hash_table_unref(used);
    return ole_builder_finish(ob);
}

static void dump_doc(GString* s, PreviewDoc* doc) {
    if (doc == NULL) {
        g_string_append(s, "NULL");
        return;
    }
    gchar* e = g_strescape(doc->text->str, NULL);
    g_string_append_printf(s, "format=%d chars=%d mono=%d wrap=%d label=%d end=%d pages=%u paged=%d drawn=%u parts=%u zoom=%g\n%s\n",
                           doc->format, doc->n_chars, doc->monospace, doc->wrap, doc->label_width, doc->scroll_to_end,
                           doc->pages, doc->paged, doc->parts_drawn, doc->parts, doc->image_zoom, e);
    g_free(e);
    for (guint i = 0; i < doc->spans->len; i++) {
        PreviewSpan* sp = &g_array_index(doc->spans, PreviewSpan, i);
        g_string_append_printf(s, "[%d %d %d %s]", sp->start, sp->end, sp->style, sp->arg != NULL ? sp->arg : "-");
    }
    for (guint i = 0; i < doc->images->len; i++) {
        PreviewImage* im = &g_array_index(doc->images, PreviewImage, i);
        gchar* sum = im->data != NULL ? g_compute_checksum_for_bytes(G_CHECKSUM_SHA1, im->data) : g_strdup("-");
        g_string_append_printf(s, "\nimage %d %d %d %d %d %s", im->offset, im->max_width, im->width, im->height,
                               im->stride, sum);
        g_free(sum);
    }
    g_string_append_printf(s, "\nfonts=%u folds=%u paths=%u", doc->font_files != NULL ? doc->font_files->len : 0,
                           doc->folds != NULL ? doc->folds->len : 0, doc->paths != NULL ? doc->paths->len : 0);
}

int main(int argc, char** argv) {
    if (argc < 4) {
        g_printerr("usage: run <rounds> <seed> <fixtures...>\n");
        return 2;
    }
    guint rounds = (guint)atoi(argv[1]);
    rnd = g_rand_new_with_seed((guint32)atoi(argv[2]));
    streams = g_ptr_array_new();
    fixtures = g_ptr_array_new_with_free_func((GDestroyNotify)g_bytes_unref);
    for (int i = 3; i < argc; i++) load_fixture(argv[i]);
    gboolean verbose = g_getenv("DIFF_VERBOSE") != NULL;
    gchar* dir = g_dir_make_tmp("diff_office97_XXXXXX", NULL);
    gchar* path = g_build_filename(dir, "file", NULL);
    guint64 differences = 0, comparisons = 0;
    for (guint round = 0; round < rounds; round++) {
        GBytes* file = NULL;
        gboolean missing = FALSE;
        switch (pick(10)) {
        case 0: file = g_bytes_ref(fixtures->pdata[pick((gint)fixtures->len)]); break;
        case 1:
        case 2: file = damage(fixtures->pdata[pick((gint)fixtures->len)]); break;
        case 3:
            if (pick(4) == 0) {
                missing = TRUE;
            } else {
                file = g_bytes_new_static("not a compound file", 19);
            }
            break;
        default: file = build_file(); break;
        }
        g_unlink(path);
        if (!missing) g_file_set_contents(path, g_bytes_get_data(file, NULL), (gssize)g_bytes_get_size(file), NULL);
        gint64 len = file != NULL ? (gint64)g_bytes_get_size(file) : 0;
        static const gchar* const FILE_NAMES[] = { "report.doc", "budget.xls", "talk.ppt", "mail.msg", "x" };
        const gchar* name = pick(10) == 0 ? NULL : FILE_NAMES[pick(G_N_ELEMENTS(FILE_NAMES))];
        gint64 size = pick(4) == 0 ? -1 : pick(10) == 0 ? (gint64)pick(1 << 30) * 1024 : len;
        static const gsize MAX_TEXT[] = { 0, 10, 200, 65536 };
        gsize max_text = MAX_TEXT[pick(4)];
        static const gdouble ZOOM[] = { 1.0, 0.5, 2.0 };
        gdouble zoom = ZOOM[pick(3)];
        static const guint DRAWN[] = { 0, 1, OFFICE97_MAX_DRAWN, G_MAXUINT };
        guint max_drawn = DRAWN[pick(4)];
        gboolean raw = pick(4) == 0;
        GString* res[2];
        for (int side = 0; side < 2; side++) {
            GString* s = res[side] = g_string_new(NULL);
            GError* err = NULL;
            PreviewDoc* doc = side == 0 ? c_office97_preview(path, name, size, max_text, zoom, max_drawn, raw, &err)
                                        : office97_preview(path, name, size, max_text, zoom, max_drawn, raw, &err);
            dump_doc(s, doc);
            if (doc != NULL) preview_doc_free(doc);
            g_string_append_printf(s, "\nerror=%s %d", err != NULL ? err->message : "-", err != NULL ? err->code : 0);
            g_clear_error(&err);
            OleReader* ole = missing ? NULL : ole_reader_open(path, NULL);
            if (ole != NULL) {
                Office97Format f = side == 0 ? c_office97_format(ole) : office97_format(ole);
                g_string_append_printf(s, "\nentries=%u format=%d label=%s", ole_reader_get_n_entries(ole), f,
                                       side == 0 ? c_office97_format_label(f) : office97_format_label(f));
                const gchar* reason = (round & 3) == 0 ? NULL : "a reason";
                PreviewDoc* sum = side == 0 ? c_office97_summary(ole, name, size, reason)
                                            : office97_summary(ole, name, size, reason);
                g_string_append(s, "\nsummary ");
                dump_doc(s, sum);
                preview_doc_free(sum);
                ole_reader_free(ole);
            }
        }
        g_string_append_printf(res[0], "\nlabels");
        g_string_append_printf(res[1], "\nlabels");
        for (int f = -1; f <= 7; f++) {
            g_string_append_printf(res[0], " %s", c_office97_format_label((Office97Format)f));
            g_string_append_printf(res[1], " %s", office97_format_label((Office97Format)f));
        }
        comparisons++;
        if (verbose) g_print("%u: %s\n", round, res[0]->str);
        if (strcmp(res[0]->str, res[1]->str) != 0) {
            differences++;
            g_print("DIFF round %u\n  C:    %s\n  Rust: %s\n", round, res[0]->str, res[1]->str);
        }
        g_string_free(res[0], TRUE);
        g_string_free(res[1], TRUE);
        if (file != NULL) g_bytes_unref(file);
    }
    g_unlink(path);
    g_rmdir(dir);
    g_free(path);
    g_free(dir);
    g_print("%u rounds, %" G_GUINT64_FORMAT " comparisons, %" G_GUINT64_FORMAT " differences\n", rounds, comparisons,
            differences);
    g_rand_free(rnd);
    return differences == 0 ? 0 : 1;
}
