/* Differential test: old C cert_view (c_*) vs the Rust port */
#include "formats/cert_view.h"

#include <stdio.h>
#include <string.h>

X509Info* c_x509_parse(const guchar* der, gsize len, GError** error);
void c_x509_info_free(X509Info* info);
gboolean c_cert_view_append(PreviewDoc* doc, const guchar* data, gsize len, gint64 now, GError** error);

static GRand* rnd;
static gint R(gint n) { return g_rand_int_range(rnd, 0, n); }
static gint failures;

static void same(const gchar* what, const gchar* input, gchar* c, gchar* r) {
    if (g_strcmp0(c, r) != 0 && failures++ < 5) printf("DIFF %s\n  input: %s\n  C:    %.3000s\n  Rust: %.3000s\n", what, input, c, r);
    g_free(c);
    g_free(r);
}

#define S(x) ((x) ? (x) : "NULL")

static gchar* dump_info(X509Info* i, GError* e, gboolean c) {
    if (i == NULL) return g_strdup_printf("NULL %s", e ? e->message : "-");
    GString* s = g_string_new(NULL);
    g_string_append_printf(s, "%s|%s|%s|%s|%" G_GINT64_FORMAT "|%" G_GINT64_FORMAT "|%s|%s|%d|%s|%s|%s|%s|%u", S(i->subject),
                           S(i->subject_cn), S(i->issuer), S(i->serial), i->not_before, i->not_after, S(i->key),
                           S(i->signature), i->is_ca, S(i->key_usage), S(i->ext_key_usage), S(i->sha256), S(i->sha1),
                           i->version);
    for (guint k = 0; k < i->alt_names->len; k++) g_string_append_printf(s, " A(%s)", (gchar*)i->alt_names->pdata[k]);
    if (c) c_x509_info_free(i);
    else x509_info_free(i);
    return g_string_free(s, FALSE);
}

static gchar* dump_doc(gboolean ok, PreviewDoc* d, GError* e) {
    GString* s = g_string_new(NULL);
    g_string_append_printf(s, "%d %s: ", ok, e ? e->message : "-");
    g_string_append_len(s, d->text->str, (gssize)d->text->len);
    for (guint i = 0; i < d->spans->len; i++) {
        PreviewSpan* sp = &g_array_index(d->spans, PreviewSpan, i);
        g_string_append_printf(s, " [%d-%d %d]", sp->start, sp->end, sp->style);
    }
    return g_string_free(s, FALSE);
}

static void compare(const gchar* label, const guchar* data, gsize len, gint64 now) {
    GError *ec = NULL, *er = NULL;
    same("parse", label, dump_info(c_x509_parse(data, len, &ec), ec, TRUE), dump_info(x509_parse(data, len, &er), er, FALSE));
    g_clear_error(&ec);
    g_clear_error(&er);
    PreviewDoc* dc = preview_doc_new();
    PreviewDoc* dr = preview_doc_new();
    gboolean bc = c_cert_view_append(dc, data, len, now, &ec);
    gboolean br = cert_view_append(dr, data, len, now, &er);
    same("append", label, dump_doc(bc, dc, ec), dump_doc(br, dr, er));
    g_clear_error(&ec);
    g_clear_error(&er);
    preview_doc_free(dc);
    preview_doc_free(dr);
}

/* The DER blocks of a PEM text */
static GPtrArray* ders(const gchar* text) {
    GPtrArray* out = g_ptr_array_new_with_free_func((GDestroyNotify)g_bytes_unref);
    const gchar* p = text;
    while ((p = strstr(p, "-----BEGIN ")) != NULL) {
        const gchar* body = strstr(p, "-----\n");
        const gchar* stop = body ? strstr(body, "-----END ") : NULL;
        if (stop == NULL) break;
        gchar* b64 = g_strndup(body + 6, (gsize)(stop - body - 6));
        gsize n = 0;
        guchar* der = g_base64_decode(b64, &n);
        g_ptr_array_add(out, g_bytes_new_take(der, n));
        g_free(b64);
        p = stop + 1;
    }
    return out;
}

int main(int argc, char** argv) {
    gint iters = argc > 1 ? atoi(argv[1]) : 20;
    rnd = g_rand_new_with_seed(argc > 2 ? atoi(argv[2]) : 42);
    static const gint64 NOWS[] = { 1764806400, 0, 4102444800, 1765000000 };
    gint blocks = 0;
    for (gint a = 3; a < argc; a++) {
        gchar* data = NULL;
        gsize len = 0;
        if (!g_file_get_contents(argv[a], &data, &len, NULL)) continue;
        for (guint k = 0; k < G_N_ELEMENTS(NOWS); k++) compare(argv[a], (guchar*)data, len, NOWS[k]);
        /* Each DER block, whole then damaged */
        GPtrArray* list = ders(data);
        for (guint b = 0; b < list->len; b++) {
            gsize n = 0;
            const guchar* der = g_bytes_get_data(list->pdata[b], &n);
            blocks++;
            for (gint it = 0; it < iters; it++) {
                guchar* copy = g_memdup2(der, n ? n : 1);
                gsize m = n;
                gint muts = it == 0 ? 0 : 1 + R(6);
                for (gint k = 0; k < muts && m > 0; k++) copy[R((gint)m)] = R(3) == 0 ? (guchar)R(256) : copy[R((gint)m)] ^ (guchar)(1 << R(8));
                if (it > 0 && R(5) == 0 && m > 0) m = (gsize)R((gint)m + 1);
                gchar* label = g_strdup_printf("%s block %u #%d", argv[a], b, it);
                compare(label, copy, m, NOWS[R(G_N_ELEMENTS(NOWS))]);
                g_free(label);
                g_free(copy);
            }
        }
        g_ptr_array_unref(list);
        /* Damaged PEM text */
        for (gint it = 0; it < iters; it++) {
            gchar* copy = g_memdup2(data, len + 1);
            gsize m = len;
            gint muts = 1 + R(8);
            for (gint k = 0; k < muts && m > 0; k++) {
                gsize at = (gsize)R((gint)m);
                copy[at] = R(4) == 0 ? "-:\n\r =A0"[R(8)] : (gchar)R(256);
            }
            if (R(4) == 0) m = (gsize)R((gint)m + 1);
            gchar* label = g_strdup_printf("%s pem #%d", argv[a], it);
            compare(label, (guchar*)copy, m, NOWS[R(G_N_ELEMENTS(NOWS))]);
            g_free(label);
            g_free(copy);
        }
        g_free(data);
    }
    compare("empty", (const guchar*)"", 0, 0);
    compare("junk", (const guchar*)"-----BEGIN X-----\nAAAA\n-----END X-----\n", 37, 0);
    printf("%d differences (%d DER blocks)\n", failures, blocks);
    return failures != 0;
}
