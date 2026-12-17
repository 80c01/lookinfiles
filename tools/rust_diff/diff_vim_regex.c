/* Differential test: old C vim_regex (c_*) vs the Rust port. Each round:
 * 200 random Vim patterns (atoms of every magic level, \v \m \M \V, \c \C,
 * classes, collections, braces, \zs \ze, \%( , \_x, escapes of UTF-8
 * characters, unterminated pieces) translated with each caseless value
 * (NULL too), compiled with every ignorecase / smartcase pair (NULL or
 * not, the GError code and message compared, the PCRE pattern and flags of
 * the GRegex); then 40 buffers of random text (UTF-8, blank lines,
 * U+FFFC) where vim_regex_search (both directions, wrap or not, from
 * random offsets), vim_regex_search_at, vim_regex_count (with and without
 * an iterator) and vim_regex_tag_matches (the tagged ranges, with limits)
 * run on each side's own buffer; and vim_regex_expand of random
 * replacements (& \0..\9 \u \l \U \L \e \E \r \n \t, escaped UTF-8) on
 * the matches. The match bounds, flags and strings are compared.
 * usage: run <rounds> <seed> */
#include "vim/vim_regex.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

gchar* c_vim_regex_translate(const gchar* pattern, gboolean* caseless);
GRegex* c_vim_regex_compile(const gchar* pattern, gboolean ignorecase, gboolean smartcase, GError** error);
gchar* c_vim_regex_expand(const gchar* replacement, const GMatchInfo* match);
gboolean c_vim_regex_search(GtkTextBuffer* buf, GRegex* re, const GtkTextIter* from, gboolean forward,
                            gboolean wrap, gboolean* wrapped, GtkTextIter* match_start, GtkTextIter* match_end);
gboolean c_vim_regex_search_at(GtkTextBuffer* buf, GRegex* re, const GtkTextIter* from,
                               GtkTextIter* match_start, GtkTextIter* match_end);
gint c_vim_regex_count(GtkTextBuffer* buf, GRegex* re, const GtkTextIter* at, gint* index);
void c_vim_regex_tag_matches(GtkTextBuffer* buf, GRegex* re, GtkTextTag* tag, gint max_matches);

static GRand* rnd;
static gint R(gint n) { return g_rand_int_range(rnd, 0, n); }
static gint failures;
static glong checks;
static const gchar* ctx_pat = "";
static const gchar* ctx_text = "";

static void same(const gchar* what, gchar* c, gchar* r) {
    checks++;
    if (g_strcmp0(c, r) != 0 && failures++ < 10) {
        gchar* ep = g_strescape(ctx_pat, NULL);
        gchar* et = g_strescape(ctx_text, NULL);
        gchar* ec = g_strescape(c != NULL ? c : "(null)", NULL);
        gchar* er = g_strescape(r != NULL ? r : "(null)", NULL);
        printf("DIFF %s\n  pattern: \"%s\"\n  text: \"%.300s\"\n  C:    \"%.400s\"\n  Rust: \"%.400s\"\n", what, ep, et,
               ec, er);
        g_free(ep);
        g_free(et);
        g_free(ec);
        g_free(er);
    }
    g_free(c);
    g_free(r);
}

static const gchar* ATOMS[] = {
    "a", "b", "foo", "Foo", "x", "é", "É", "日", " ", "\t", ".", "*", "+", "?", "=", "{", "}", "(", ")", "|", "<",
    ">", "@", "[", "]", "^", "$", "~", "/", "-", ",", "0", "1", "\\", "\\(", "\\)", "\\|", "\\+", "\\=", "\\?",
    "\\{", "\\}", "\\{2}", "\\{1,3}", "\\{-}", "\\{-1,}", "\\{,2}", "\\{2,1}", "{2}", "\\<", "\\>", "\\.", "\\*",
    "\\[", "\\~", "\\/", "\\v", "\\m", "\\M", "\\V", "\\c", "\\C", "\\n", "\\t", "\\e", "\\r", "\\\\", "\\zs",
    "\\ze", "\\z", "\\%(", "\\%", "\\_.", "\\_s", "\\_a", "\\_x", "\\_", "\\1", "\\0", "\\9", "\\s", "\\S", "\\d",
    "\\D", "\\w", "\\W", "\\a", "\\A", "\\l", "\\L", "\\u", "\\U", "\\x", "\\X", "\\o", "\\O", "\\h", "\\H", "\\k",
    "\\i", "\\K", "\\I", "\\f", "\\p", "\\q", "\\é", "\\日", "[abc]", "[^a-z]", "[]x]", "[^]]", "[[:alpha:]]",
    "[\\n\\t\\e\\r]", "[\\\\]", "[\\]]", "[\\^]", "[\\-]", "[\\d]", "[\\q]", "[a[b]", "[", "[x", "[:x", "[[:digit:",
    "(a|b)", "a\\|b", "\\(x\\)\\+", "\\v(a|b)+", "\\v<w>", "\\v{2}", "\\V.*", "\\M.*", "\\Ma*", "%", "&", "!",
};

static gchar* random_pattern(void) {
    GString* s = g_string_new(NULL);
    gint n = 1 + R(6);
    for (gint i = 0; i < n; i++) g_string_append(s, ATOMS[R(G_N_ELEMENTS(ATOMS))]);
    return g_string_free(s, FALSE);
}

static const gchar* WORDS[] = {"foo", "Foo", "FOO", "bar", "a", "ab", "b", "x", "é", "É", "日本", "\xef\xbf\xbc",
                               " ", " ", "\t", "\n", "\n", "\n\n", ".", "*", "(", ")", "[", "]", "0", "12", "_",
                               "foo_bar", "<b>", "-", "~", "/"};

static gchar* random_text(void) {
    GString* s = g_string_new(NULL);
    gint n = R(40);
    for (gint i = 0; i < n; i++) g_string_append(s, WORDS[R(G_N_ELEMENTS(WORDS))]);
    return g_string_free(s, FALSE);
}

static const gchar* REPS[] = {"&", "\\0", "\\1", "\\2", "\\9", "x", "é", "\\u", "\\l", "\\U", "\\L", "\\e", "\\E",
                              "\\r", "\\n", "\\t", "\\&", "\\\\", "\\x", "\\é", "~", " ", "日", "\\", "&&"};

static gchar* random_rep(void) {
    GString* s = g_string_new(NULL);
    gint n = R(6);
    for (gint i = 0; i < n; i++) g_string_append(s, REPS[R(G_N_ELEMENTS(REPS))]);
    /* A lone '\' is not left at the end of a lead byte: plain text follows */
    g_string_append(s, "..");
    return g_string_free(s, FALSE);
}

static gchar* err_str(GRegex* re, GError* err) {
    gchar* s = g_strdup_printf("%s|%s|%d|%d|%s", re ? g_regex_get_pattern(re) : "NULL",
                               re ? "" : "", re ? g_regex_get_compile_flags(re) : -1, err ? err->code : -1,
                               err ? err->message : "");
    return s;
}

static gchar* iters(gboolean ok, const GtkTextIter* a, const GtkTextIter* b, gboolean wrapped) {
    if (!ok) return g_strdup_printf("no w=%d", wrapped);
    return g_strdup_printf("%d-%d w=%d", gtk_text_iter_get_offset(a), gtk_text_iter_get_offset(b), wrapped);
}

static gchar* tagged(GtkTextBuffer* buf, GtkTextTag* tag) {
    GString* s = g_string_new(NULL);
    GtkTextIter it;
    gtk_text_buffer_get_start_iter(buf, &it);
    do {
        if (gtk_text_iter_starts_tag(&it, tag)) g_string_append_printf(s, "[%d", gtk_text_iter_get_offset(&it));
        if (gtk_text_iter_ends_tag(&it, tag)) g_string_append_printf(s, "%d]", gtk_text_iter_get_offset(&it));
    } while (gtk_text_iter_forward_char(&it));
    if (gtk_text_iter_ends_tag(&it, tag)) g_string_append_printf(s, "%d]", gtk_text_iter_get_offset(&it));
    return g_string_free(s, FALSE);
}

static void buffer_checks(GtkTextBuffer* bc, GtkTextBuffer* br, GtkTextTag* tc, GtkTextTag* tr, GRegex* re) {
    gint n = gtk_text_buffer_get_char_count(bc);
    for (gint k = 0; k < 6; k++) {
        gint off = R(n + 2);
        GtkTextIter fc, fr, cs, ce, rs, re_;
        gtk_text_buffer_get_iter_at_offset(bc, &fc, off);
        gtk_text_buffer_get_iter_at_offset(br, &fr, off);
        gboolean fwd = R(2), wrap = R(2);
        gboolean wc = 7, wr = 7;
        gboolean* wpc = R(5) ? &wc : NULL;
        gboolean* wpr = wpc ? &wr : NULL;
        gboolean okc = c_vim_regex_search(bc, re, &fc, fwd, wrap, wpc, &cs, &ce);
        gboolean okr = vim_regex_search(br, re, &fr, fwd, wrap, wpr, &rs, &re_);
        same("search", iters(okc, &cs, &ce, wc), iters(okr, &rs, &re_, wr));
        okc = c_vim_regex_search_at(bc, re, &fc, &cs, &ce);
        okr = vim_regex_search_at(br, re, &fr, &rs, &re_);
        same("search_at", iters(okc, &cs, &ce, 0), iters(okr, &rs, &re_, 0));
        if (okc && okr && R(2)) {
            okc = c_vim_regex_search_at(bc, re, &fc, NULL, &ce);
            okr = vim_regex_search_at(br, re, &fr, NULL, &re_);
            same("search_at(NULL)", iters(okc, &ce, &ce, 0), iters(okr, &re_, &re_, 0));
        }
        gint ic = -5, ir = -5;
        gint nc = c_vim_regex_count(bc, re, R(4) ? &fc : NULL, R(4) ? &ic : NULL);
        gint nr = vim_regex_count(br, re, R(4) ? &fr : NULL, R(4) ? &ir : NULL);
        (void)nc;
        (void)nr;
        /* The NULL choices differ per side: compare a call with the same arguments */
        ic = ir = -5;
        nc = c_vim_regex_count(bc, re, &fc, &ic);
        nr = vim_regex_count(br, re, &fr, &ir);
        same("count", g_strdup_printf("%d %d", nc, ic), g_strdup_printf("%d %d", nr, ir));
        nc = c_vim_regex_count(bc, re, NULL, &ic);
        nr = vim_regex_count(br, re, NULL, &ir);
        same("count(NULL)", g_strdup_printf("%d %d", nc, ic), g_strdup_printf("%d %d", nr, ir));
    }
    gint max = R(3) ? 0 : R(4) - 1;
    c_vim_regex_tag_matches(bc, re, tc, max);
    vim_regex_tag_matches(br, re, tr, max);
    same("tag_matches", tagged(bc, tc), tagged(br, tr));
}

int main(int argc, char** argv) {
    gint rounds = argc > 1 ? atoi(argv[1]) : 10;
    rnd = g_rand_new_with_seed(argc > 2 ? atoi(argv[2]) : 1);
    GtkTextBuffer* bc = gtk_text_buffer_new(NULL);
    GtkTextBuffer* br = gtk_text_buffer_new(NULL);
    GtkTextTag* tc = gtk_text_buffer_create_tag(bc, "m", NULL);
    GtkTextTag* tr = gtk_text_buffer_create_tag(br, "m", NULL);
    for (gint round = 0; round < rounds; round++) {
        for (gint i = 0; i < 200; i++) {
            gchar* pat = random_pattern();
            ctx_pat = pat;
            ctx_text = "";
            for (gint init = 0; init < 3; init++) {
                gboolean cc = init == 2 ? 5 : init, cr = cc;
                gchar* tc_ = c_vim_regex_translate(pat, &cc);
                gchar* tr_ = vim_regex_translate(pat, &cr);
                same("translate", g_strdup_printf("%s|%d", tc_, cc), g_strdup_printf("%s|%d", tr_, cr));
                g_free(tc_);
                g_free(tr_);
            }
            same("translate(NULL)", c_vim_regex_translate(pat, NULL), vim_regex_translate(pat, NULL));
            for (gint f = 0; f < 4; f++) {
                GError* ec = NULL;
                GError* er = NULL;
                gboolean with_err = R(3) != 0;
                GRegex* rc = c_vim_regex_compile(pat, f & 1, f >> 1, with_err ? &ec : NULL);
                GRegex* rr = vim_regex_compile(pat, f & 1, f >> 1, with_err ? &er : NULL);
                same("compile", err_str(rc, ec), err_str(rr, er));
                g_clear_error(&ec);
                g_clear_error(&er);
                if (rc != NULL) g_regex_unref(rc);
                if (rr != NULL) g_regex_unref(rr);
            }
            g_free(pat);
        }
        same("translate(NULL pattern)", c_vim_regex_translate(NULL, NULL), vim_regex_translate(NULL, NULL));
        for (gint b = 0; b < 40; b++) {
            gchar* text = random_text();
            ctx_text = text;
            gtk_text_buffer_set_text(bc, text, -1);
            gtk_text_buffer_set_text(br, text, -1);
            for (gint p = 0; p < 4; p++) {
                gchar* pat = random_pattern();
                ctx_pat = pat;
                GRegex* re = c_vim_regex_compile(pat, R(2), R(2), NULL);
                if (R(10) == 0 && re != NULL) {
                    g_regex_unref(re);
                    re = NULL;
                }
                buffer_checks(bc, br, tc, tr, re);
                if (re != NULL) {
                    /* Replacements on the matches of the buffer text */
                    GMatchInfo* mi = NULL;
                    g_regex_match(re, text, 0, &mi);
                    for (gint m = 0; m < 5 && g_match_info_matches(mi); m++) {
                        gchar* rep = random_rep();
                        same("expand", c_vim_regex_expand(rep, mi), vim_regex_expand(rep, mi));
                        g_free(rep);
                        g_match_info_next(mi, NULL);
                    }
                    g_match_info_free(mi);
                    g_regex_unref(re);
                }
                g_free(pat);
            }
            g_free(text);
        }
    }
    printf("%s: %d rounds, %ld checks, %d differences\n", failures ? "FAIL" : "OK", rounds, checks, failures);
    return failures ? 1 : 0;
}
