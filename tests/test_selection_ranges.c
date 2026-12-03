#include "code/selection_ranges.h"

#include <string.h>

/* The ranges around the '|' of marked (removed), as "text" slices joined by " / " */
static gchar* chain(const gchar* marked) {
    const gchar* bar = strchr(marked, '|');
    g_assert_nonnull(bar);
    gsize at = (gsize)(bar - marked);
    gchar* head = g_strndup(marked, at);
    gchar* text = g_strconcat(head, bar + 1, NULL);
    g_free(head);
    GArray* r = selection_ranges_compute(text, strlen(text), at, CODE_LANG_C);
    GString* out = g_string_new(NULL);
    for (guint i = 0; i < r->len; i++) {
        SelectionRange* s = &g_array_index(r, SelectionRange, i);
        if (i > 0) g_string_append(out, " / ");
        g_string_append_len(out, text + s->start, (gssize)(s->end - s->start));
    }
    g_array_unref(r);
    g_free(text);
    return g_string_free(out, FALSE);
}

static void test_brackets(void) {
    gchar* c = chain("f(a, g(b|c, d));");
    g_assert_cmpstr(c, ==, "bc / bc, d / (bc, d) / a, g(bc, d) / (a, g(bc, d)) / f(a, g(bc, d));");
    g_free(c);
}

static void test_string(void) {
    gchar* c = chain("  x = call(\"he|llo\", ')');\n");
    g_assert_cmpstr(c, ==, "hello / \"hello\" / \"hello\", ')' / (\"hello\", ')') / "
                           "x = call(\"hello\", ')'); /   x = call(\"hello\", ')');\n");
    g_free(c);
}

static void test_lines(void) {
    gchar* c = chain("int f() {\n    retu|rn 1;\n}\n");
    g_assert_cmpstr(c, ==, "return / return 1; / \n    return 1;\n / {\n    return 1;\n} / int f() {\n    return 1;\n}\n");
    g_free(c);
}

static void test_around(void) {
    const gchar* text = "f(ab)";
    GArray* r = selection_ranges_compute(text, strlen(text), 3, CODE_LANG_C);
    const SelectionRange* s = selection_ranges_around(r, 3, 3);
    g_assert_cmpuint(s->start, ==, 2);
    g_assert_cmpuint(s->end, ==, 4);
    s = selection_ranges_around(r, 2, 4);
    g_assert_cmpuint(s->start, ==, 1);
    g_assert_cmpuint(s->end, ==, 5);
    g_assert_null(selection_ranges_around(r, 0, 5));
    g_array_unref(r);
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/selection_ranges/brackets", test_brackets);
    g_test_add_func("/selection_ranges/string", test_string);
    g_test_add_func("/selection_ranges/lines", test_lines);
    g_test_add_func("/selection_ranges/around", test_around);
    return g_test_run();
}
