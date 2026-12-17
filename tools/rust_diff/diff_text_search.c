/* Differential test: old C text_search (c_*) vs the Rust port */
#include "search/text_search.h"

#include <glib/gstdio.h>
#include <stdio.h>
#include <string.h>

gchar* c_text_search_check(const gchar* query, const TextSearchOptions* opts);
gchar* c_text_search_describe(const TextSearchOptions* opts);
GPtrArray* c_text_search_files(const gchar* query, const TextSearchOptions* opts, GPtrArray* files,
                               GCancellable* cancellable, TextSearchStats* stats);
TextMatcher* c_text_matcher_new(const gchar* query, const TextSearchOptions* opts);
void c_text_matcher_free(TextMatcher* tm);
gboolean c_text_matcher_search_file(TextMatcher* tm, const gchar* path, guint max_count, GCancellable* cancellable,
                                    TextFileMatch* out);
void c_text_file_match_clear(TextFileMatch* fm);
gboolean c_text_matcher_search_text(TextMatcher* tm, const gchar* path, gint first_line, const gchar* text, gsize len,
                                    GPtrArray* out);

static GRand* rnd;
static gint R(gint n) { return g_rand_int_range(rnd, 0, n); }
static gint failures;
static gchar* ctx;

static void same(const gchar* what, gchar* c, gchar* r) {
    if (g_strcmp0(c, r) != 0 && failures++ < 5) printf("DIFF %s\n  ctx:  %s\n  C:    %.400s\n  Rust: %.400s\n", what, ctx, c, r);
    g_free(c);
    g_free(r);
}

static const gchar* WORDS[] = { "foo", "Foo", "FOO", "bar", "foobar", "é", "É", "ÉTÉ", "été", "\xff", "\xc3", " ", "\t",
                                "\r", "\n", "\n", "\n", "\r\n", "_", "(", ")", ".", "*", "a", "b", "ab", "ﬁ", "ß", "İ" };
static const gchar* QUERIES[] = { "foo", "Foo", "o", "oo", "foo bar", "fb", "é", "É", "été", "(", "f(o", "fo+",
                                  "\\bfoo", "^foo", "foo$", "a|", "(a", "[", "(?i)FOO", "ab", "a b", "\xff",
                                  "ß", "x", "(a+)+$", " ", "ﬁ", ".", "\\n", "$" };

static gchar* random_text(gsize* len) {
    GString* s = g_string_new(NULL);
    gint n = R(60);
    for (gint i = 0; i < n; i++) g_string_append(s, WORDS[R(G_N_ELEMENTS(WORDS))]);
    if (R(15) == 0) g_string_insert_c(s, R((gint)s->len + 1), '\0');
    *len = s->len;
    return g_string_free(s, FALSE);
}

static gchar* refs(GPtrArray* a) {
    GString* s = g_string_new(NULL);
    for (guint i = 0; i < a->len; i++) {
        CodeReference* r = g_ptr_array_index(a, i);
        g_string_append_printf(s, "{%s|%d|%d|%d|%s}", r->path, r->line, r->column, r->length, r->text);
    }
    return g_string_free(s, FALSE);
}

static gchar* fm(gboolean found, const TextFileMatch* m) {
    return g_strdup_printf("%d %u %d %d %d %d %s %d %d %d %" G_GUINT64_FORMAT, found, m->count, m->capped, m->line,
                           m->column, m->length, m->text ? m->text : "NULL", m->binary, m->unreadable, m->too_complex,
                           m->bytes_read);
}

int main(int argc, char** argv) {
    gint iters = argc > 1 ? atoi(argv[1]) : 2000;
    rnd = g_rand_new_with_seed(argc > 2 ? atoi(argv[2]) : 42);
    gchar* dir = g_dir_make_tmp("difftsXXXXXX", NULL);
    gint total = 0;
    for (gint it = 0; it < iters; it++) {
        TextSearchOptions o = { R(2), R(2), R(2), R(4) == 0 };
        const gchar* q = R(30) ? QUERIES[R(G_N_ELEMENTS(QUERIES))] : (R(2) ? "" : NULL);
        g_free(ctx);
        ctx = g_strdup_printf("q=%s case=%d word=%d re=%d fuzzy=%d", q ? q : "NULL", o.match_case, o.whole_word,
                              o.regex, o.fuzzy);
        TextSearchOptions* op = R(40) ? &o : NULL;
        same("check", c_text_search_check(q, op), text_search_check(q, op));
        same("describe", c_text_search_describe(op), text_search_describe(op));

        GPtrArray* files = g_ptr_array_new_with_free_func(g_free);
        gint nf = R(5);
        for (gint i = 0; i < nf; i++) {
            gchar* path = g_strdup_printf("%s/f%d", dir, R(6));
            gsize len;
            gchar* text = random_text(&len);
            g_file_set_contents(path, text, (gssize)len, NULL);
            g_free(text);
            g_ptr_array_add(files, path);
        }
        if (R(5) == 0) g_ptr_array_add(files, g_strdup_printf("%s/missing", dir));
        if (R(8) == 0) g_ptr_array_add(files, g_strdup(dir));

        TextSearchStats sc, sr;
        GPtrArray* rc = c_text_search_files(q, op, R(30) ? files : NULL, NULL, &sc);
        GPtrArray* rr = text_search_files(q, op, R(30) ? files : NULL, NULL, &sr);
        /* both calls must see the same files argument: redo when they differ */
        g_ptr_array_unref(rc);
        g_ptr_array_unref(rr);
        GPtrArray* fl = R(30) ? files : NULL;
        rc = c_text_search_files(q, op, fl, NULL, &sc);
        rr = text_search_files(q, op, fl, NULL, &sr);
        total += rc->len;
        same("files", refs(rc), refs(rr));
        same("stats", g_strdup_printf("%d %u %u %u", sc.stop, sc.searched, sc.skipped_large, sc.too_complex),
             g_strdup_printf("%d %u %u %u", sr.stop, sr.searched, sr.skipped_large, sr.too_complex));
        g_ptr_array_unref(rc);
        g_ptr_array_unref(rr);

        TextMatcher* mc = c_text_matcher_new(q, op);
        TextMatcher* mr = text_matcher_new(q, op);
        same("matcher_new", g_strdup(mc ? "yes" : "NULL"), g_strdup(mr ? "yes" : "NULL"));
        for (guint i = 0; i < files->len; i++) {
            const gchar* path = g_ptr_array_index(files, i);
            guint max = (guint)R(4);
            TextFileMatch fc, fr;
            gboolean bc = c_text_matcher_search_file(mc, path, max, NULL, &fc);
            gboolean br = text_matcher_search_file(mr, path, max, NULL, &fr);
            same("search_file", fm(bc, &fc), fm(br, &fr));
            c_text_file_match_clear(&fc);
            text_file_match_clear(&fr);
        }
        gsize len;
        gchar* text = random_text(&len);
        gint first = R(100);
        GPtrArray* oc = g_ptr_array_new_with_free_func((GDestroyNotify)code_reference_free);
        GPtrArray* or = g_ptr_array_new_with_free_func((GDestroyNotify)code_reference_free);
        gboolean gc = c_text_matcher_search_text(mc, "/p", first, text, len, oc);
        gboolean gr = text_matcher_search_text(mr, "/p", first, text, len, or);
        gchar* rcs = refs(oc);
        gchar* rrs = refs(or);
        same("search_text", g_strdup_printf("%d %s", gc, rcs), g_strdup_printf("%d %s", gr, rrs));
        g_free(rcs);
        g_free(rrs);
        g_ptr_array_unref(oc);
        g_ptr_array_unref(or);
        g_free(text);
        c_text_matcher_free(mc);
        text_matcher_free(mr);
        g_ptr_array_unref(files);
    }
    /* A large file: blocks, long lines, capped counts */
    gchar* big = g_strdup_printf("%s/big", dir);
    GString* s = g_string_new(NULL);
    for (gint i = 0; i < 300000; i++) g_string_append(s, i % 1000 == 0 ? "foo bar\n" : "lorem ipsum dolor\n");
    g_string_append_len(s, "x", 1);
    for (gint i = 0; i < 2 * 1024 * 1024; i++) g_string_append_c(s, 'a');
    g_string_append(s, "foo\nend foo");
    g_file_set_contents(big, s->str, (gssize)s->len, NULL);
    static const gchar* BQ[] = { "foo", "ipsum", "end", "aaaa" };
    for (guint i = 0; i < G_N_ELEMENTS(BQ); i++) {
        for (guint max = 1; max < 100000; max *= 50) {
            TextSearchOptions o = { FALSE, i == 1, FALSE, FALSE };
            TextMatcher* mc = c_text_matcher_new(BQ[i], &o);
            TextMatcher* mr = text_matcher_new(BQ[i], &o);
            TextFileMatch fc, fr;
            gboolean bc = c_text_matcher_search_file(mc, big, max, NULL, &fc);
            gboolean br = text_matcher_search_file(mr, big, max, NULL, &fr);
            g_free(ctx);
            ctx = g_strdup_printf("big q=%s max=%u", BQ[i], max);
            same("big", fm(bc, &fc), fm(br, &fr));
            c_text_file_match_clear(&fc);
            text_file_match_clear(&fr);
            c_text_matcher_free(mc);
            text_matcher_free(mr);
        }
    }
    printf("%d iterations, %d differences (%d references)\n", iters, failures, total);
    return failures != 0;
}
