/* Differential test: old C vim_motion (c_*) vs the Rust port. Each round
 * fills a buffer per side with 30 random texts (words, punctuation,
 * brackets (blocks over lines too), quotes, tags and comments (holding
 * tags too), sentences, tabs, blank and empty
 * lines, wide and combining characters, U+00A0, U+FFFC) and at 40 random
 * positions of each calls every function of the header: vim_char_class
 * (also on random code points), the virtual columns with random tab stops
 * (0 and negative too), line helpers, the word motions with random counts
 * (for_operator both ways), f F t T with skip_adjacent, %, [( [{ ]) ]},
 * { }, ( ), and vim_textobj for every object, inner and around, counts 0
 * to 3, with and without a Visual selection (linewise NULL or not). The
 * return values, the moved iterators (offsets) and linewise are compared.
 * usage: run <rounds> <seed> */
#include "vim/vim_motion.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

gint c_vim_char_class(gunichar c, gboolean big);
gint c_vim_iter_vcol(const GtkTextIter* iter, gint tabstop);
void c_vim_iter_set_vcol(GtkTextIter* iter, gint vcol, gint tabstop);
gint c_vim_iter_vcol_end(const GtkTextIter* iter, gint tabstop);
void c_vim_iter_line_start(GtkTextIter* iter);
void c_vim_iter_line_end(GtkTextIter* iter);
void c_vim_iter_first_nonblank(GtkTextIter* iter);
void c_vim_iter_clamp_normal(GtkTextIter* iter);
gboolean c_vim_iter_at_line_end(const GtkTextIter* iter);
gboolean c_vim_line_is_empty(GtkTextBuffer* buf, gint line);
gboolean c_vim_line_is_blank(GtkTextBuffer* buf, gint line);
gint c_vim_line_indent(GtkTextBuffer* buf, gint line, gint tabstop);
gboolean c_vim_motion_word_forward(GtkTextIter* iter, gint count, gboolean big, gboolean for_operator);
gboolean c_vim_motion_word_end(GtkTextIter* iter, gint count, gboolean big);
gboolean c_vim_motion_word_backward(GtkTextIter* iter, gint count, gboolean big);
gboolean c_vim_motion_word_end_backward(GtkTextIter* iter, gint count, gboolean big);
gboolean c_vim_motion_find_char(GtkTextIter* iter, gunichar c, gint count, gboolean forward, gboolean till,
                                gboolean skip_adjacent);
gboolean c_vim_motion_match_pair(GtkTextIter* iter);
gboolean c_vim_motion_unmatched(GtkTextIter* iter, gunichar bracket, gint count);
gboolean c_vim_motion_paragraph(GtkTextIter* iter, gint count, gboolean forward);
gboolean c_vim_motion_sentence(GtkTextIter* iter, gint count, gboolean forward);
gboolean c_vim_textobj(GtkTextBuffer* buf, gunichar obj, gboolean around, gint count, GtkTextIter* start,
                       GtkTextIter* end, gboolean* linewise);

static GRand* rnd;
static gint R(gint n) { return g_rand_int_range(rnd, 0, n); }
static gint failures;
static glong checks;
static const gchar* ctx_text = "";
static gint ctx_off;

static void same(const gchar* what, gchar* c, gchar* r) {
    checks++;
    if (g_strcmp0(c, r) != 0 && failures++ < 10) {
        gchar* et = g_strescape(ctx_text, NULL);
        printf("DIFF %s at %d\n  text: \"%.400s\"\n  C:    %s\n  Rust: %s\n", what, ctx_off, et, c, r);
        g_free(et);
    }
    g_free(c);
    g_free(r);
}

static const gchar* PIECES[] = {
    "foo", "bar", "Baz", "x", "_a1", "é", "日本", "\xcc\x81", "\xc2\xa0", "\xef\xbf\xbc", " ", " ", "  ", "\t", "\n",
    "\n", "\n\n", "\n \n", ".", ". ", "! ", "? ", ".)", ".\" ", ",", ";", "-", "(", ")", "[", "]", "{", "}", "<",
    ">", "\"", "'", "`", "\\", "\\\"", "<b>", "</b>", "<div class=\"x\">", "</div>", "<br/>", "<!-- c -->", "<a",
    "</c>", "<x:y.z>", "</x:y.z>", "0x1F", "42", "\r", "(\n)", "{\n  }", "[\n\t]", "{\n x\n}", "<!-- <b> -->",
    "<!-- </div> -->",
};

static gchar* random_text(void) {
    GString* s = g_string_new(NULL);
    gint n = R(50);
    for (gint i = 0; i < n; i++) g_string_append(s, PIECES[R(G_N_ELEMENTS(PIECES))]);
    return g_string_free(s, FALSE);
}

static gchar* res(gboolean ok, const GtkTextIter* a) {
    return g_strdup_printf("%d@%d", ok, gtk_text_iter_get_offset(a));
}

static gchar* res2(gboolean ok, const GtkTextIter* a, const GtkTextIter* b, gint lw) {
    return g_strdup_printf("%d@%d-%d lw=%d", ok, gtk_text_iter_get_offset(a), gtk_text_iter_get_offset(b), lw);
}

static const gunichar OBJS[] = {'w', 'W', 's', 'p', '(', ')', 'b', '[', ']', '{', '}', 'B', '<', '>', '"', '\'',
                                '`', 't', 'x', 0x1F600};
static const gunichar FIND[] = {'a', 'o', ' ', '.', '(', ')', 'x', 0xe9, '"', '\t', '\n', 0xa0};

static void checks_at(GtkTextBuffer* bc, GtkTextBuffer* br, gint off) {
    GtkTextIter c0, r0, c, r, ce, re;
    gtk_text_buffer_get_iter_at_offset(bc, &c0, off);
    gtk_text_buffer_get_iter_at_offset(br, &r0, off);
    ctx_off = off;
    gint ts = R(5) ? 1 + R(8) : R(3) - 1;
    gint lines = gtk_text_buffer_get_line_count(bc);
    gint line = R(lines);
    same("vcol", g_strdup_printf("%d", c_vim_iter_vcol(&c0, ts)), g_strdup_printf("%d", vim_iter_vcol(&r0, ts)));
    same("vcol_end", g_strdup_printf("%d", c_vim_iter_vcol_end(&c0, ts)),
         g_strdup_printf("%d", vim_iter_vcol_end(&r0, ts)));
    gint vc = R(20) - 2;
    c = c0, r = r0;
    c_vim_iter_set_vcol(&c, vc, ts);
    vim_iter_set_vcol(&r, vc, ts);
    same("set_vcol", res(1, &c), res(1, &r));
    c = c0, r = r0;
    c_vim_iter_line_start(&c);
    vim_iter_line_start(&r);
    same("line_start", res(1, &c), res(1, &r));
    c = c0, r = r0;
    c_vim_iter_line_end(&c);
    vim_iter_line_end(&r);
    same("line_end", res(1, &c), res(1, &r));
    c = c0, r = r0;
    c_vim_iter_first_nonblank(&c);
    vim_iter_first_nonblank(&r);
    same("first_nonblank", res(1, &c), res(1, &r));
    c = c0, r = r0;
    c_vim_iter_clamp_normal(&c);
    vim_iter_clamp_normal(&r);
    same("clamp_normal", res(1, &c), res(1, &r));
    same("at_line_end", res(c_vim_iter_at_line_end(&c0), &c0), res(vim_iter_at_line_end(&r0), &r0));
    same("line_tests", g_strdup_printf("%d %d %d", c_vim_line_is_empty(bc, line), c_vim_line_is_blank(bc, line),
                                       c_vim_line_indent(bc, line, ts)),
         g_strdup_printf("%d %d %d", vim_line_is_empty(br, line), vim_line_is_blank(br, line),
                         vim_line_indent(br, line, ts)));
    gint count = R(4) - (R(8) == 0 ? 2 : 0);
    gboolean big = R(2), flag = R(2);
    c = c0, r = r0;
    same("word_forward", res(c_vim_motion_word_forward(&c, count, big, flag), &c),
         res(vim_motion_word_forward(&r, count, big, flag), &r));
    c = c0, r = r0;
    same("word_end", res(c_vim_motion_word_end(&c, count, big), &c), res(vim_motion_word_end(&r, count, big), &r));
    c = c0, r = r0;
    same("word_backward", res(c_vim_motion_word_backward(&c, count, big), &c),
         res(vim_motion_word_backward(&r, count, big), &r));
    c = c0, r = r0;
    same("word_end_backward", res(c_vim_motion_word_end_backward(&c, count, big), &c),
         res(vim_motion_word_end_backward(&r, count, big), &r));
    gunichar ch = FIND[R(G_N_ELEMENTS(FIND))];
    gboolean fwd = R(2), till = R(2), skip = R(2);
    c = c0, r = r0;
    same("find_char", res(c_vim_motion_find_char(&c, ch, count, fwd, till, skip), &c),
         res(vim_motion_find_char(&r, ch, count, fwd, till, skip), &r));
    c = c0, r = r0;
    same("match_pair", res(c_vim_motion_match_pair(&c), &c), res(vim_motion_match_pair(&r), &r));
    static const gunichar BR[] = {'(', ')', '{', '}', '[', ']', 'x'};
    gunichar b = BR[R(G_N_ELEMENTS(BR))];
    c = c0, r = r0;
    same("unmatched", res(c_vim_motion_unmatched(&c, b, count), &c), res(vim_motion_unmatched(&r, b, count), &r));
    c = c0, r = r0;
    same("paragraph", res(c_vim_motion_paragraph(&c, count, fwd), &c), res(vim_motion_paragraph(&r, count, fwd), &r));
    c = c0, r = r0;
    same("sentence", res(c_vim_motion_sentence(&c, count, fwd), &c), res(vim_motion_sentence(&r, count, fwd), &r));
    for (gint k = 0; k < 4; k++) {
        gunichar obj = OBJS[R(G_N_ELEMENTS(OBJS))];
        gboolean around = R(2);
        gint n = R(4);
        c = c0, r = r0;
        ce = c0, re = r0;
        if (R(3) == 0) {
            gint end = off + 1 + R(12);
            gtk_text_buffer_get_iter_at_offset(bc, &ce, end);
            gtk_text_buffer_get_iter_at_offset(br, &re, end);
        }
        gboolean lc = 7, lr = 7;
        gboolean with_lw = R(4) != 0;
        gboolean okc = c_vim_textobj(bc, obj, around, n, &c, &ce, with_lw ? &lc : NULL);
        gboolean okr = vim_textobj(br, obj, around, n, &r, &re, with_lw ? &lr : NULL);
        gchar* what = g_strdup_printf("textobj %c%u n=%d", around ? 'a' : 'i', obj, n);
        same(what, res2(okc, &c, &ce, lc), res2(okr, &r, &re, lr));
        g_free(what);
    }
}

int main(int argc, char** argv) {
    gint rounds = argc > 1 ? atoi(argv[1]) : 10;
    rnd = g_rand_new_with_seed(argc > 2 ? atoi(argv[2]) : 1);
    GtkTextBuffer* bc = gtk_text_buffer_new(NULL);
    GtkTextBuffer* br = gtk_text_buffer_new(NULL);
    for (gint round = 0; round < rounds; round++) {
        for (gint i = 0; i < 300; i++) {
            gunichar u = R(3) ? (gunichar)R(0x3000) : g_rand_int(rnd) % 0x110000;
            gboolean big = R(2);
            same("char_class", g_strdup_printf("%d", c_vim_char_class(u, big)),
                 g_strdup_printf("%d", vim_char_class(u, big)));
        }
        for (gint t = 0; t < 30; t++) {
            gchar* text = random_text();
            ctx_text = text;
            gtk_text_buffer_set_text(bc, text, -1);
            gtk_text_buffer_set_text(br, text, -1);
            gint n = gtk_text_buffer_get_char_count(bc);
            for (gint k = 0; k < 40; k++) checks_at(bc, br, R(n + 1));
            g_free(text);
        }
    }
    printf("%s: %d rounds, %ld checks, %d differences\n", failures ? "FAIL" : "OK", rounds, checks, failures);
    return failures ? 1 : 0;
}
