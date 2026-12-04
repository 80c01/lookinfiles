/* Differential test: old C parquet_view (c_*) vs the Rust port */
#include "formats/parquet_view.h"

#include <glib/gstdio.h>
#include <stdio.h>
#include <string.h>

gboolean c_parquet_view_append_bytes(PreviewDoc* doc, const guchar* data, gsize len, GError** error);
gboolean c_parquet_view_append_file(PreviewDoc* doc, const gchar* path, GCancellable* cancellable, GError** error);

static GRand* rnd;
static gint R(gint n) { return g_rand_int_range(rnd, 0, n); }
static gint failures;

static void same(const gchar* what, const gchar* input, gchar* c, gchar* r) {
    if (g_strcmp0(c, r) != 0 && failures++ < 5) printf("DIFF %s\n  input: %s\n  C:    %.3000s\n  Rust: %.3000s\n", what, input, c, r);
    g_free(c);
    g_free(r);
}

static gchar* dump(gboolean ok, PreviewDoc* d, GError* e) {
    GString* s = g_string_new(NULL);
    g_string_append_printf(s, "%d %s %d %s: ", ok, e ? g_quark_to_string(e->domain) : "-", e ? e->code : 0, e ? e->message : "-");
    g_string_append_len(s, d->text->str, (gssize)d->text->len);
    for (guint i = 0; i < d->spans->len; i++) {
        PreviewSpan* sp = &g_array_index(d->spans, PreviewSpan, i);
        g_string_append_printf(s, " [%d-%d %d]", sp->start, sp->end, sp->style);
    }
    return g_string_free(s, FALSE);
}

static void compare(const gchar* label, const guchar* data, gsize len, const gchar* path) {
    GError *ec = NULL, *er = NULL;
    PreviewDoc* dc = preview_doc_new();
    PreviewDoc* dr = preview_doc_new();
    gboolean bc = path ? c_parquet_view_append_file(dc, path, NULL, &ec) : c_parquet_view_append_bytes(dc, data, len, &ec);
    gboolean br = path ? parquet_view_append_file(dr, path, NULL, &er) : parquet_view_append_bytes(dr, data, len, &er);
    same(path ? "file" : "bytes", label, dump(bc, dc, ec), dump(br, dr, er));
    g_clear_error(&ec);
    g_clear_error(&er);
    preview_doc_free(dc);
    preview_doc_free(dr);
}

int main(int argc, char** argv) {
    gint iters = argc > 1 ? atoi(argv[1]) : 200;
    rnd = g_rand_new_with_seed(argc > 2 ? atoi(argv[2]) : 42);
    for (gint a = 3; a < argc; a++) {
        gchar* data = NULL;
        gsize len = 0;
        if (!g_file_get_contents(argv[a], &data, &len, NULL)) continue;
        compare(argv[a], NULL, 0, argv[a]);
        for (gint it = 0; it < iters; it++) {
            guchar* copy = g_memdup2(data, len);
            gsize m = len;
            gint muts = it == 0 ? 0 : 1 + R(6);
            for (gint k = 0; k < muts; k++) {
                /* Mostly in the footer, where the metadata is */
                gsize at = R(3) ? m - 1 - (gsize)R((gint)MIN(m, 600)) : (gsize)R((gint)m);
                copy[at] = R(3) == 0 ? (guchar)R(256) : copy[at] ^ (guchar)(1 << R(8));
            }
            if (it > 0 && R(10) == 0) m = (gsize)R((gint)m + 1);
            gchar* label = g_strdup_printf("%s #%d", argv[a], it);
            compare(label, copy, m, NULL);
            g_free(label);
            g_free(copy);
        }
        g_free(data);
    }
    compare("null", NULL, 0, NULL);
    compare("missing", NULL, 0, "/nonexistent/x.parquet");
    printf("%d differences\n", failures);
    return failures != 0;
}
