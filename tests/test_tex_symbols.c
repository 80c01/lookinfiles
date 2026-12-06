/* Unit tests for src/markup/tex_symbols.c: symbols by name and by text
 * (the first of a shared text wins), big operators, functions, accents,
 * negated relations. */
#include "markup/tex_symbols.h"

static void test_find(void) {
    const TexSymbol* s = tex_symbol_find("alpha");
    g_assert_nonnull(s);
    g_assert_cmpstr(s->text, ==, "α");
    g_assert_cmpint(s->cls, ==, TEX_ORD);
    g_assert_true(s->italic);
    s = tex_symbol_find("Gamma");
    g_assert_false(s->italic); /* uppercase Greek: upright */
    g_assert_cmpint(tex_symbol_find("leq")->cls, ==, TEX_REL);
    g_assert_cmpint(tex_symbol_find("ldots")->cls, ==, TEX_INNER);
    g_assert_cmpint(tex_symbol_find("langle")->cls, ==, TEX_OPEN);
    g_assert_null(tex_symbol_find("alph"));
    g_assert_null(tex_symbol_find("\\alpha"));
    g_assert_null(tex_symbol_find(""));
    /* "≤" is \leq and \le: the first */
    g_assert_cmpstr(tex_symbol_find_text("≤")->name, ==, "leq");
    g_assert_cmpstr(tex_symbol_find_text("{")->name, ==, "lbrace");
    g_assert_null(tex_symbol_find_text("<="));
}

static void test_operators(void) {
    const gchar* text = NULL;
    TexLimits limits = TEX_LIMITS_ALWAYS;
    g_assert_true(tex_symbol_big_op("sum", &text, &limits));
    g_assert_cmpstr(text, ==, "∑");
    g_assert_cmpint(limits, ==, TEX_LIMITS_DISPLAY);
    g_assert_true(tex_symbol_big_op("int", &text, &limits));
    g_assert_cmpint(limits, ==, TEX_LIMITS_SIDE);
    g_assert_false(tex_symbol_big_op("sin", &text, &limits));
    g_assert_true(tex_symbol_function("liminf", &text, &limits));
    g_assert_cmpstr(text, ==, "lim inf");
    g_assert_cmpint(limits, ==, TEX_LIMITS_DISPLAY);
    g_assert_true(tex_symbol_function("sin", &text, &limits));
    g_assert_cmpint(limits, ==, TEX_LIMITS_SIDE);
    g_assert_false(tex_symbol_function("sum", &text, &limits));
}

static void test_accents(void) {
    TexAccent kind = TEX_ACCENT_UNDERBRACE;
    const gchar* glyph = "";
    g_assert_true(tex_symbol_accent("widehat", &kind, &glyph));
    g_assert_cmpint(kind, ==, TEX_ACCENT_WIDE);
    g_assert_cmpstr(glyph, ==, "ˆ");
    g_assert_true(tex_symbol_accent("vec", &kind, &glyph));
    g_assert_cmpint(kind, ==, TEX_ACCENT_VEC);
    g_assert_null(glyph); /* drawn */
    g_assert_false(tex_symbol_accent("hats", &kind, &glyph));
    g_assert_cmpstr(tex_symbol_negated("="), ==, "≠");
    g_assert_cmpstr(tex_symbol_negated("≺"), ==, "⊀");
    g_assert_null(tex_symbol_negated("≠"));
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/tex_symbols/find", test_find);
    g_test_add_func("/tex_symbols/operators", test_operators);
    g_test_add_func("/tex_symbols/accents", test_accents);
    return g_test_run();
}
