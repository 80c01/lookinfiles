#include "code/fold_ranges.h"

/* "start-end" of every range, space-separated */
static gchar* describe(GArray* r) {
    GString* s = g_string_new(NULL);
    for (guint i = 0; i < r->len; i++) {
        FoldRange* f = &g_array_index(r, FoldRange, i);
        g_string_append_printf(s, "%s%d-%d", i > 0 ? " " : "", f->start, f->end);
    }
    return g_string_free(s, FALSE);
}

static void check(const gchar* text, FoldStyle style, const gchar* want) {
    GArray* r = fold_ranges_compute(text, -1, style);
    gchar* got = describe(r);
    g_assert_cmpstr(got, ==, want);
    g_free(got);
    g_array_unref(r);
}

static void test_style(void) {
    g_assert_cmpint(fold_style_for_name("/a/b.c"), ==, FOLD_STYLE_BRACES);
    g_assert_cmpint(fold_style_for_name("x.rs"), ==, FOLD_STYLE_BRACES);
    g_assert_cmpint(fold_style_for_name("x.json"), ==, FOLD_STYLE_BRACES);
    g_assert_cmpint(fold_style_for_name("x.py"), ==, FOLD_STYLE_INDENT);
    g_assert_cmpint(fold_style_for_name("README.md"), ==, FOLD_STYLE_MARKDOWN);
    g_assert_cmpint(fold_style_for_name("a.tex"), ==, FOLD_STYLE_LATEX);
    g_assert_cmpint(fold_style_for_name("a.pl"), ==, FOLD_STYLE_BRACES_HASH);
    g_assert_cmpint(fold_style_for_name("notes.txt"), ==, FOLD_STYLE_INDENT);
    g_assert_cmpint(fold_style_for_name(NULL), ==, FOLD_STYLE_INDENT);
}

static void test_braces(void) {
    /* The closing line stays shown */
    check("int f(void) {\n"
          "    if (x) {\n"
          "        y();\n"
          "    } else {\n"
          "        z();\n"
          "    }\n"
          "}\n",
          FOLD_STYLE_BRACES, "0-5 1-2 3-4");
    /* Nothing between the lines: nothing to fold */
    check("f() {\n}\n", FOLD_STYLE_BRACES, "");
    /* A close not at the start of its line is hidden with the block */
    check("x = [\n  1,\n  2];\nnext\n", FOLD_STYLE_BRACES, "0-2");
}

static void test_braces_ignored(void) {
    /* Braces in strings, characters, comments and preprocessor lines */
    check("a {\n"
          "  s = \"}\";\n"
          "  c = '}';\n"
          "  // }\n"
          "#define X }\n"
          "  b;\n"
          "}\n",
          FOLD_STYLE_BRACES, "0-5");
    /* A Rust lifetime is not a character */
    check("fn f<'a>(x: &'a str) {\n  x;\n  y;\n}\n", FOLD_STYLE_BRACES, "0-2");
    /* Unbalanced closes are skipped */
    check("}\n{\n a\n b\n}\n", FOLD_STYLE_BRACES, "1-3");
}

static void test_comments_and_imports(void) {
    check("/*\n * a\n */\nint x;\n", FOLD_STYLE_BRACES, "0-2");
    check("// a\n// b\n// c\nint x;\n", FOLD_STYLE_BRACES, "0-2");
    check("#include <a.h>\n#include <b.h>\n\n#include \"c.h\"\nint x;\n", FOLD_STYLE_BRACES, "0-3");
    GArray* r = fold_ranges_compute("/*\n a\n*/\n", -1, FOLD_STYLE_BRACES);
    g_assert_cmpint(g_array_index(r, FoldRange, 0).kind, ==, FOLD_KIND_COMMENT);
    g_array_unref(r);
    r = fold_ranges_compute("import a\nimport b\n", -1, FOLD_STYLE_BRACES);
    g_assert_cmpint(r->len, ==, 1);
    g_assert_cmpint(g_array_index(r, FoldRange, 0).kind, ==, FOLD_KIND_IMPORTS);
    g_array_unref(r);
    check("# a\n# b\nsub f {\n  1;\n  2;\n}\n", FOLD_STYLE_BRACES_HASH, "0-1 2-4");
}

static void test_regions(void) {
    check("// #region setup\nint a;\nint b;\n// #endregion\n", FOLD_STYLE_BRACES, "0-3");
    check("#pragma region X\nint a;\n#pragma endregion\n", FOLD_STYLE_BRACES, "0-2");
}

static void test_indent(void) {
    check("def f():\n"
          "    if x:\n"
          "        y()\n"
          "\n"
          "    return 1\n"
          "\n"
          "z = 2\n",
          FOLD_STYLE_INDENT, "0-4 1-2");
    check("a:\n  b: 1\n  c:\n    - d\n", FOLD_STYLE_INDENT, "0-3 2-3");
    check("one\ntwo\n", FOLD_STYLE_INDENT, "");
    /* Tabs count to the next multiple of 8 */
    check("all:\n\tcc a.c\n\tcc b.c\nclean:\n\trm x\n", FOLD_STYLE_INDENT, "0-2 3-4");
}

static void test_markdown(void) {
    check("# A\n"
          "text\n"
          "## B\n"
          "more\n"
          "\n"
          "# C\n"
          "```\n"
          "# not a heading\n"
          "```\n",
          FOLD_STYLE_MARKDOWN, "0-3 2-3 5-8 6-8");
    check("#hashtag\n#\n", FOLD_STYLE_MARKDOWN, "");
}

static void test_latex(void) {
    check("\\section{A}\n"
          "text\n"
          "\\begin{itemize}\n"
          "\\item x\n"
          "\\end{itemize}\n"
          "\\subsection*{B}\n"
          "b\n"
          "\\section{C}\n"
          "c\n"
          "\\end{document}\n",
          FOLD_STYLE_LATEX, "0-6 2-3 5-6 7-8");
}

static void test_normalize(void) {
    GArray* r = g_array_new(FALSE, FALSE, sizeof(FoldRange));
    FoldRange in[] = {{5, 9, 0}, {1, 3, 0}, {1, 8, 0}, {4, 4, 0}, {6, 50, 0}};
    g_array_append_vals(r, in, G_N_ELEMENTS(in));
    fold_ranges_normalize(r, 20);
    gchar* got = describe(r);
    g_assert_cmpstr(got, ==, "1-8 5-9 6-19");
    g_free(got);
    g_assert_cmpint(fold_ranges_starting(r, 5), ==, 1);
    g_assert_cmpint(fold_ranges_starting(r, 2), ==, -1);
    g_assert_cmpint(fold_ranges_innermost(r, 7), ==, 2);
    g_assert_cmpint(fold_ranges_innermost(r, 5), ==, 1);
    g_assert_cmpint(fold_ranges_innermost(r, 1), ==, 0);
    g_assert_cmpint(fold_ranges_innermost(r, 0), ==, -1);
    g_assert_cmpint(fold_ranges_innermost(r, 25), ==, -1);
    g_array_unref(r);
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/fold_ranges/style", test_style);
    g_test_add_func("/fold_ranges/braces", test_braces);
    g_test_add_func("/fold_ranges/braces_ignored", test_braces_ignored);
    g_test_add_func("/fold_ranges/comments_and_imports", test_comments_and_imports);
    g_test_add_func("/fold_ranges/regions", test_regions);
    g_test_add_func("/fold_ranges/indent", test_indent);
    g_test_add_func("/fold_ranges/markdown", test_markdown);
    g_test_add_func("/fold_ranges/latex", test_latex);
    g_test_add_func("/fold_ranges/normalize", test_normalize);
    return g_test_run();
}
