#include "code/lsp_highlight.h"

#include <string.h>

static JsonValue* parse(const gchar* json) {
    JsonValue* v = json_value_parse(json, strlen(json), NULL);
    g_assert_nonnull(v);
    return v;
}

static void test_parse(void) {
    JsonValue* v = parse("[{\"range\":{\"start\":{\"line\":2,\"character\":4},\"end\":{\"line\":2,\"character\":7}},\"kind\":3},"
                         "{\"range\":{\"start\":{\"line\":5,\"character\":1},\"end\":{\"line\":5,\"character\":4}}},"
                         "{\"range\":{\"start\":{\"line\":6,\"character\":4},\"end\":{\"line\":6,\"character\":4}}},"
                         "{\"range\":{\"start\":{\"line\":7}}},"
                         "{\"range\":{\"start\":{\"line\":8,\"character\":0},\"end\":{\"line\":9,\"character\":2}},\"kind\":2}]");
    GArray* r = lsp_highlight_parse(v);
    g_assert_cmpint(r->len, ==, 3);
    LspHighlight* a = &g_array_index(r, LspHighlight, 0);
    g_assert_cmpint(a->line, ==, 2);
    g_assert_cmpint(a->column, ==, 4);
    g_assert_cmpint(a->end_line, ==, 2);
    g_assert_cmpint(a->end_column, ==, 7);
    g_assert_cmpint(a->kind, ==, LSP_HIGHLIGHT_WRITE);
    LspHighlight* b = &g_array_index(r, LspHighlight, 1);
    g_assert_cmpint(b->kind, ==, LSP_HIGHLIGHT_TEXT); /* the default */
    LspHighlight* c = &g_array_index(r, LspHighlight, 2);
    g_assert_cmpint(c->end_line, ==, 9);
    g_assert_cmpint(c->kind, ==, LSP_HIGHLIGHT_READ);
    g_array_unref(r);
    json_value_free(v);
}

static void test_null(void) {
    JsonValue* v = parse("null");
    GArray* r = lsp_highlight_parse(v);
    g_assert_nonnull(r);
    g_assert_cmpint(r->len, ==, 0);
    g_array_unref(r);
    json_value_free(v);
    v = parse("{\"a\":1}");
    g_assert_null(lsp_highlight_parse(v));
    json_value_free(v);
    g_assert_null(lsp_highlight_parse(NULL));
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/lsp_highlight/parse", test_parse);
    g_test_add_func("/lsp_highlight/null", test_null);
    return g_test_run();
}
