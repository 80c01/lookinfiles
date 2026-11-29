/* Unit tests for src/editor/line_comment.c */
#include "editor/line_comment.h"

static void test_syntax(void) {
    LineCommentSyntax s;
    g_assert_true(line_comment_syntax("/w/a.c", &s));
    g_assert_cmpstr(s.line, ==, "//");
    g_assert_true(line_comment_syntax("Main.JAVA", &s));
    g_assert_cmpstr(s.line, ==, "//");
    g_assert_true(line_comment_syntax("x.py", &s));
    g_assert_cmpstr(s.line, ==, "#");
    g_assert_true(line_comment_syntax("/p/Makefile", &s));
    g_assert_cmpstr(s.line, ==, "#");
    g_assert_true(line_comment_syntax("q.sql", &s));
    g_assert_cmpstr(s.line, ==, "--");
    g_assert_true(line_comment_syntax("doc.tex", &s));
    g_assert_cmpstr(s.line, ==, "%");
    g_assert_true(line_comment_syntax(".vimrc", &s));
    g_assert_cmpstr(s.line, ==, "\"");
    g_assert_true(line_comment_syntax("page.html", &s));
    g_assert_null(s.line);
    g_assert_cmpstr(s.open, ==, "<!--");
    g_assert_cmpstr(s.close, ==, "-->");
    g_assert_true(line_comment_syntax("a.css", &s));
    g_assert_cmpstr(s.open, ==, "/*");
    g_assert_false(line_comment_syntax("notes.txt", &s));
    g_assert_false(line_comment_syntax("README", &s));
    g_assert_false(line_comment_syntax(NULL, &s));
}

static void check(const gchar* text, const LineCommentSyntax* s, const gchar* want) {
    gchar* got = line_comment_toggle(text, s);
    g_assert_cmpstr(got, ==, want);
    g_free(got);
}

static void test_line_comments(void) {
    LineCommentSyntax c = { "//", NULL, NULL };
    /* At the smallest indentation, blank lines left alone */
    check("    int a;\n\n        b();\n    }", &c, "    // int a;\n\n    //     b();\n    // }");
    /* All commented: uncommented, with one space */
    check("    // int a;\n\n    //     b();\n    // }", &c, "    int a;\n\n        b();\n    }");
    check("//x\n  //  y", &c, "x\n   y");
    /* Some commented, some not: all commented */
    check("// a\nb", &c, "// // a\n// b");
    check("", &c, "");
    check("   \n\t", &c, "   \n\t");
    LineCommentSyntax py = { "#", NULL, NULL };
    check("\tif x:\n\t\tpass", &py, "\t# if x:\n\t# \tpass");
    check("\t# if x:\n\t# \tpass", &py, "\tif x:\n\t\tpass");
}

static void test_block_comments(void) {
    LineCommentSyntax html = { NULL, "<!--", "-->" };
    check("  <p>a</p>\n  <br>  ", &html, "  <!-- <p>a</p> -->\n  <!-- <br> -->");
    check("  <!-- <p>a</p> -->\n  <!-- <br> -->", &html, "  <p>a</p>\n  <br>");
    check("<!--x-->", &html, "x");
    LineCommentSyntax css = { NULL, "/*", "*/" };
    check("a { color: red; }", &css, "/* a { color: red; } */");
    check("/* a { color: red; } */", &css, "a { color: red; }");
    /* No syntax: unchanged */
    LineCommentSyntax none = { NULL, NULL, NULL };
    check("x", &none, "x");
    check("x", NULL, "x");
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/line_comment/syntax", test_syntax);
    g_test_add_func("/line_comment/line", test_line_comments);
    g_test_add_func("/line_comment/block", test_block_comments);
    return g_test_run();
}
