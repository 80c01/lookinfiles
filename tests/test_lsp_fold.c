#include "code/lsp_fold.h"

#include <string.h>

static JsonValue* parse(const gchar* json) {
    JsonValue* v = json_value_parse(json, strlen(json), NULL);
    g_assert_nonnull(v);
    return v;
}

static void test_parse(void) {
    JsonValue* v = parse("[{\"startLine\":4,\"endLine\":9},"
                         "{\"startLine\":0,\"startCharacter\":2,\"endLine\":2,\"kind\":\"comment\"},"
                         "{\"startLine\":4,\"endLine\":6},"
                         "{\"startLine\":11,\"endLine\":11},"
                         "{\"startLine\":12,\"endLine\":40,\"kind\":\"imports\"},"
                         "{\"endLine\":3}]");
    GArray* r = lsp_fold_parse(v, 20);
    g_assert_cmpint(r->len, ==, 3);
    FoldRange* a = &g_array_index(r, FoldRange, 0);
    g_assert_cmpint(a->start, ==, 0);
    g_assert_cmpint(a->end, ==, 2);
    g_assert_cmpint(a->kind, ==, FOLD_KIND_COMMENT);
    FoldRange* b = &g_array_index(r, FoldRange, 1);
    g_assert_cmpint(b->start, ==, 4);
    g_assert_cmpint(b->end, ==, 9); /* the longest of the same line */
    FoldRange* c = &g_array_index(r, FoldRange, 2);
    g_assert_cmpint(c->end, ==, 19); /* clamped */
    g_assert_cmpint(c->kind, ==, FOLD_KIND_IMPORTS);
    g_array_unref(r);
    json_value_free(v);
}

static void test_null(void) {
    JsonValue* v = parse("null");
    GArray* r = lsp_fold_parse(v, -1);
    g_assert_nonnull(r);
    g_assert_cmpint(r->len, ==, 0);
    g_array_unref(r);
    json_value_free(v);
    v = parse("{\"a\":1}");
    g_assert_null(lsp_fold_parse(v, -1));
    json_value_free(v);
    g_assert_null(lsp_fold_parse(NULL, -1));
}

static void test_params(void) {
    gchar* p = lsp_fold_params("/tmp/a b.c");
    g_assert_cmpstr(p, ==, "{\"textDocument\":{\"uri\":\"file:///tmp/a%20b.c\"}}");
    g_free(p);
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/lsp_fold/parse", test_parse);
    g_test_add_func("/lsp_fold/null", test_null);
    g_test_add_func("/lsp_fold/params", test_params);
    return g_test_run();
}
