/* Differential test: old C sqlite_view (c_*, git show <port>~1) vs the Rust
 * port. usage: run <dir> <seed>: every database of dir (made by
 * tools/rust_diff/gen_sqlite.py: odd table names, every column type,
 * blobs, NULLs, invalid UTF-8, views, WAL, UTF-16, damaged and cut files,
 * names with spaces, '?', '#', '%') read by both with its whole head or a
 * cut one: the header fields, the preview (text, spans) and the errors
 * (domain, code, message); then random 100-byte headers behind the magic. */
#include "formats/sqlite_view.h"

#include <gio/gio.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

gboolean c_sqlite_view_read_header(const guchar* head, gsize len, SqliteHeader* header);
gboolean c_sqlite_view_append(PreviewDoc* doc, const gchar* path, const guchar* head, gsize head_len, GError** error);

static gint failures;
static glong compared, docs, tables;

static void same(const gchar* what, const gchar* ctx, gchar* c, gchar* r) {
    compared++;
    if (g_strcmp0(c, r) != 0 && failures++ < 5) {
        gsize i = 0;
        while (c && r && c[i] != '\0' && c[i] == r[i]) i++;
        gsize from = i > 300 ? i - 300 : 0;
        printf("DIFF %s %s at %zu\n  C:    %.900s\n  Rust: %.900s\n", what, ctx, i, c ? c + from : "(null)",
               r ? r + from : "(null)");
    }
    g_free(c);
    g_free(r);
}

static gchar* header_dump(gboolean ok, const SqliteHeader* h) {
    if (!ok) return g_strdup("no header");
    return g_strdup_printf("%u %" G_GUINT64_FORMAT " %s %u %u %u %d", h->page_size, h->page_count, h->encoding,
                           h->user_version, h->application_id, h->sqlite_version, h->wal);
}

static gchar* doc_dump(gboolean ok, PreviewDoc* doc, GError* error) {
    GString* s = g_string_new(NULL);
    g_string_append_printf(s, "ok%d %s %d %s\n", ok, error ? g_quark_to_string(error->domain) : "-",
                           error ? error->code : -1, error ? error->message : "-");
    g_clear_error(&error);
    g_string_append_len(s, doc->text->str, (gssize)doc->text->len);
    for (guint i = 0; i < doc->spans->len; i++) {
        const PreviewSpan* sp = &g_array_index(doc->spans, PreviewSpan, i);
        g_string_append_printf(s, "\n[%d,%d) %d %s", sp->start, sp->end, sp->style, sp->arg ? sp->arg : "-");
    }
    if (strstr(doc->text->str, "Columns") != NULL) tables++;
    docs++;
    preview_doc_free(doc);
    return g_string_free(s, FALSE);
}

static void one(const gchar* ctx, const gchar* path, const guchar* head, gsize len) {
    SqliteHeader hc, hr;
    memset(&hc, 0x5a, sizeof hc);
    memset(&hr, 0x5a, sizeof hr);
    gboolean okc = c_sqlite_view_read_header(head, len, &hc);
    gboolean okr = sqlite_view_read_header(head, len, &hr);
    same("header", ctx, header_dump(okc, &hc), header_dump(okr, &hr));
    if (path == NULL) return;
    GError *ec = NULL, *er = NULL;
    PreviewDoc* dc = preview_doc_new();
    PreviewDoc* dr = preview_doc_new();
    gboolean ac = c_sqlite_view_append(dc, path, head, len, &ec);
    gboolean ar = sqlite_view_append(dr, path, head, len, &er);
    same("append", ctx, doc_dump(ac, dc, ec), doc_dump(ar, dr, er));
}

static gint by_name(gconstpointer a, gconstpointer b) { return strcmp(*(gchar* const*)a, *(gchar* const*)b); }

int main(int argc, char** argv) {
    if (argc < 3) {
        fprintf(stderr, "usage: %s <dir> <seed>\n", argv[0]);
        return 2;
    }
    GRand* rnd = g_rand_new_with_seed((guint32)atoi(argv[2]));
    GDir* dir = g_dir_open(argv[1], 0, NULL);
    if (dir == NULL) return 2;
    GPtrArray* files = g_ptr_array_new_with_free_func(g_free);
    for (const gchar* n; (n = g_dir_read_name(dir)) != NULL;) g_ptr_array_add(files, g_build_filename(argv[1], n, NULL));
    g_dir_close(dir);
    g_ptr_array_sort(files, by_name);
    for (guint i = 0; i < files->len; i++) {
        const gchar* path = g_ptr_array_index(files, i);
        gchar* data = NULL;
        gsize len = 0;
        if (!g_file_get_contents(path, &data, &len, NULL)) continue;
        gsize head = MIN(len, (gsize)4096);
        one(path, path, (const guchar*)data, head);
        gsize cut = (gsize)g_rand_int_range(rnd, 0, (gint)head + 1);
        gchar* ctx = g_strdup_printf("%s cut %zu", path, cut);
        one(ctx, path, (const guchar*)data, cut);
        g_free(ctx);
        g_free(data);
    }
    one("NULL head", "/nonexistent.db", NULL, 0);
    /* A valid header for a file that is gone */
    guchar head[100] = "SQLite format 3";
    one("gone", "/nonexistent/x.db", head, sizeof head);
    for (gint i = 0; i < 20000; i++) {
        guchar h[120];
        for (gsize k = 0; k < sizeof h; k++) h[k] = (guchar)g_rand_int_range(rnd, 0, g_rand_boolean(rnd) ? 256 : 4);
        memcpy(h, "SQLite format 3", 16);
        if (g_rand_int_range(rnd, 0, 5) == 0) h[g_rand_int_range(rnd, 0, 16)] ^= 1;
        gsize len = (gsize)g_rand_int_range(rnd, 95, 121);
        one("random header", NULL, h, len);
    }
    printf("%u files, %ld previews, %ld with tables, %ld comparisons, %d differences\n", files->len, docs, tables,
           compared, failures);
    return failures != 0;
}
