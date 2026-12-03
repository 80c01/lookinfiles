#include "code/lsp_selection.h"

#include <string.h>

static JsonValue* parse(const gchar* json) {
    JsonValue* v = json_value_parse(json, strlen(json), NULL);
    g_assert_nonnull(v);
    return v;
}

static void test_parse(void) {
    JsonValue* v = parse("[{\"range\":{\"start\":{\"line\":1,\"character\":4},\"end\":{\"line\":1,\"character\":7}},"
                         "\"parent\":{\"range\":{\"start\":{\"line\":1,\"character\":0},\"end\":{\"line\":2,\"character\":1}},"
                         "\"parent\":{\"range\":{\"start\":{\"line\":0,\"character\":0},\"end\":{\"line\":9,\"character\":0}}}}}]");
    GArray* r = lsp_selection_parse(v);
    g_assert_cmpint(r->len, ==, 3);
    LspSelection* a = &g_array_index(r, LspSelection, 0);
    g_assert_cmpint(a->line, ==, 1);
    g_assert_cmpint(a->column, ==, 4);
    g_assert_cmpint(a->end_column, ==, 7);
    LspSelection* c = &g_array_index(r, LspSelection, 2);
    g_assert_cmpint(c->end_line, ==, 9);
    g_array_unref(r);
    json_value_free(v);
}

static void test_empty(void) {
    JsonValue* v = parse("[]");
    g_assert_null(lsp_selection_parse(v));
    json_value_free(v);
    v = parse("null");
    g_assert_null(lsp_selection_parse(v));
    json_value_free(v);
    g_assert_null(lsp_selection_parse(NULL));
}

static void test_params(void) {
    gchar* p = lsp_selection_params("/tmp/a.c", 3, 5);
    g_assert_cmpstr(p, ==, "{\"textDocument\":{\"uri\":\"file:///tmp/a.c\"},\"positions\":[{\"line\":3,\"character\":5}]}");
    g_free(p);
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/lsp_selection/parse", test_parse);
    g_test_add_func("/lsp_selection/empty", test_empty);
    g_test_add_func("/lsp_selection/params", test_params);
    return g_test_run();
}
