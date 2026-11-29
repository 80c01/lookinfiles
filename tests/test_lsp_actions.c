/* Unit tests for src/code/lsp_actions.c */
#include "code/lsp_actions.h"
#include "formats/json_view.h"

#include <string.h>

/* The value of a JSON text (the text is kept with the tree: freed together) */
static JsonValue* parse(const gchar* json, gchar** keep) {
    *keep = g_strdup(json);
    JsonValue* v = json_value_parse(*keep, strlen(*keep), NULL);
    g_assert_nonnull(v);
    return v;
}

static void test_params(void) {
    gchar* p = lsp_params_formatting("/w/a.c", 4, TRUE);
    g_assert_cmpstr(p, ==, "{\"textDocument\":{\"uri\":\"file:///w/a.c\"},\"options\":{\"tabSize\":4,"
                           "\"insertSpaces\":true,\"trimTrailingWhitespace\":true,\"insertFinalNewline\":true}}");
    g_free(p);
    p = lsp_params_range_formatting("/w/a.c", 1, 0, 3, 2, 8, FALSE);
    g_assert_nonnull(strstr(p, "\"range\":{\"start\":{\"line\":1,\"character\":0},\"end\":{\"line\":3,\"character\":2}}"));
    g_assert_nonnull(strstr(p, "\"tabSize\":8,\"insertSpaces\":false"));
    g_free(p);

    GPtrArray* diags = g_ptr_array_new();
    LspDiagnostic d = { 2, 4, 2, 9, LSP_SEVERITY_WARNING, (gchar*)"unused \"x\"", (gchar*)"clang" };
    g_ptr_array_add(diags, &d);
    p = lsp_params_code_action("/w/a.c", 2, 4, 2, 4, diags);
    g_assert_cmpstr(p, ==, "{\"textDocument\":{\"uri\":\"file:///w/a.c\"},\"range\":{\"start\":{\"line\":2,"
                           "\"character\":4},\"end\":{\"line\":2,\"character\":4}},\"context\":{\"diagnostics\":[{"
                           "\"range\":{\"start\":{\"line\":2,\"character\":4},\"end\":{\"line\":2,\"character\":9}},"
                           "\"severity\":2,\"message\":\"unused \\\"x\\\"\",\"source\":\"clang\"}]}}");
    g_free(p);
    g_ptr_array_unref(diags);
    p = lsp_params_code_action("/w/a.c", 0, 0, 0, 0, NULL);
    g_assert_nonnull(strstr(p, "\"context\":{\"diagnostics\":[]}"));
    g_free(p);

    p = lsp_params_execute_command("clangd.applyFix", "[{\"a\":1}]");
    g_assert_cmpstr(p, ==, "{\"command\":\"clangd.applyFix\",\"arguments\":[{\"a\":1}]}");
    g_free(p);
    p = lsp_params_execute_command("x", NULL);
    g_assert_cmpstr(p, ==, "{\"command\":\"x\"}");
    g_free(p);
}

static void test_text_edits(void) {
    gchar* keep = NULL;
    JsonValue* v = parse("[{\"range\":{\"start\":{\"line\":0,\"character\":0},\"end\":{\"line\":0,\"character\":3}},"
                         "\"newText\":\"int\"},{\"range\":{}},{\"range\":{\"start\":{\"line\":4,\"character\":1},"
                         "\"end\":{\"line\":5,\"character\":0}},\"newText\":\"\"}]", &keep);
    GPtrArray* edits = lsp_parse_text_edits(v);
    g_assert_cmpuint(edits->len, ==, 2);
    LspTextEdit* e = g_ptr_array_index(edits, 1);
    g_assert_cmpint(e->start_line, ==, 4);
    g_assert_cmpint(e->start_col, ==, 1);
    g_assert_cmpint(e->end_line, ==, 5);
    g_assert_cmpstr(e->new_text, ==, "");
    g_ptr_array_unref(edits);
    json_value_free(v);
    g_free(keep);
    v = parse("null", &keep);
    g_assert_null(lsp_parse_text_edits(v));
    json_value_free(v);
    g_free(keep);
}

static void test_code_actions(void) {
    gchar* keep = NULL;
    JsonValue* v = parse(
        "[{\"title\":\"Run tests\",\"command\":\"run\",\"arguments\":[1,\"a\"]},"
        "{\"title\":\"Extract\",\"kind\":\"refactor.extract\",\"data\":{\"id\":7}},"
        "{\"title\":\"Not here\",\"kind\":\"refactor\",\"disabled\":{\"reason\":\"no selection\"}},"
        "{\"title\":\"Add ;\",\"kind\":\"quickfix\",\"edit\":{\"changes\":{\"file:///w/a.c\":[{\"range\":"
        "{\"start\":{\"line\":1,\"character\":5},\"end\":{\"line\":1,\"character\":5}},\"newText\":\";\"}]}}},"
        "{\"title\":\"Include <stdio.h>\",\"kind\":\"quickfix\",\"isPreferred\":true,"
        "\"command\":{\"title\":\"x\",\"command\":\"clangd.applyFix\",\"arguments\":[{\"f\":2}]}},"
        "{\"kind\":\"quickfix\"}]",
        &keep);
    GPtrArray* list = lsp_parse_code_actions(v);
    g_assert_cmpuint(list->len, ==, 5);
    const gchar* order[] = { "Include <stdio.h>", "Add ;", "Run tests", "Extract", "Not here" };
    for (guint i = 0; i < 5; i++) {
        LspCodeAction* a = g_ptr_array_index(list, i);
        g_assert_cmpstr(a->title, ==, order[i]);
    }
    LspCodeAction* inc = g_ptr_array_index(list, 0);
    g_assert_true(inc->preferred);
    g_assert_null(inc->edit);
    g_assert_cmpstr(inc->command, ==, "clangd.applyFix");
    g_assert_cmpstr(inc->arguments, ==, "[{\"f\":2}]");
    LspCodeAction* semi = g_ptr_array_index(list, 1);
    g_assert_nonnull(semi->edit);
    g_assert_cmpuint(semi->edit->files->len, ==, 1);
    LspFileEdits* fe = g_ptr_array_index(semi->edit->files, 0);
    g_assert_cmpstr(fe->path, ==, "/w/a.c");
    g_assert_null(semi->command);
    LspCodeAction* run = g_ptr_array_index(list, 2);
    g_assert_cmpstr(run->command, ==, "run");
    g_assert_cmpstr(run->arguments, ==, "[1,\"a\"]");
    g_assert_null(run->kind);
    LspCodeAction* ext = g_ptr_array_index(list, 3);
    g_assert_cmpstr(ext->json, ==, "{\"title\":\"Extract\",\"kind\":\"refactor.extract\",\"data\":{\"id\":7}}");
    LspCodeAction* off = g_ptr_array_index(list, 4);
    g_assert_cmpstr(off->disabled, ==, "no selection");
    g_ptr_array_unref(list);
    json_value_free(v);
    g_free(keep);

    v = parse("[]", &keep);
    g_assert_null(lsp_parse_code_actions(v));
    json_value_free(v);
    g_free(keep);
}

static void test_apply_edit(void) {
    gchar* keep = NULL;
    JsonValue* v = parse("{\"label\":\"fix\",\"edit\":{\"documentChanges\":[{\"textDocument\":{\"uri\":"
                         "\"file:///w/b.c\",\"version\":3},\"edits\":[{\"range\":{\"start\":{\"line\":0,"
                         "\"character\":0},\"end\":{\"line\":0,\"character\":0}},\"newText\":\"#include <x.h>\\n\"}]}]}}",
                         &keep);
    LspWorkspaceEdit* edit = lsp_parse_apply_edit(v);
    g_assert_nonnull(edit);
    LspFileEdits* fe = g_ptr_array_index(edit->files, 0);
    g_assert_cmpstr(fe->path, ==, "/w/b.c");
    LspTextEdit* te = g_ptr_array_index(fe->edits, 0);
    g_assert_cmpstr(te->new_text, ==, "#include <x.h>\n");
    lsp_workspace_edit_free(edit);
    json_value_free(v);
    g_free(keep);
    g_assert_null(lsp_parse_apply_edit(NULL));
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/lsp_actions/params", test_params);
    g_test_add_func("/lsp_actions/text_edits", test_text_edits);
    g_test_add_func("/lsp_actions/code_actions", test_code_actions);
    g_test_add_func("/lsp_actions/apply_edit", test_apply_edit);
    return g_test_run();
}
