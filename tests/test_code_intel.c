/* Unit tests of code_intel (rust/lookin/src/code/code_intel.rs), with a
 * fake language server (fake_lsp.h): no server configured; a server
 * started by a tab (its name while it starts, then the one it gives), the
 * open tab sent before a request, positions sent in UTF-16 and the
 * answer's columns turned into byte indexes with the line of the open tab
 * or of the file; a capability the server lacks refused once it is ready
 * (tried while it starts); an edit sent after the delay; diagnostics
 * stored with byte columns (and counted in the label), those of a file not
 * open forgotten; the server's workspace/applyEdit applied to the tab (and
 * a bad one refused); a cancelled completion; code_intel_request (no
 * params, a provider lacking, the tab closed before the answer: data
 * freed, no call); code actions sent with the diagnostics they touch;
 * detach closing the document; shutdown and a new server; a program that
 * cannot start (not running); the built-in checker of a JSON tab; the
 * columns of a closed file (a byte column inside a character moved to its
 * start). Needs a display (GTK): skipped without one. */
#include "code/code_diag.h"
#include "code/code_intel.h"
#include "code/lsp_protocol.h"
#include "core/app_types.h"
#include "formats/json_view.h"
#include "display_test.h"
#include "fake_lsp.h"

#include <string.h>

static gchar* project;
static GString* calls;

#define CAPS                                                                                                        \
    "{\"name\":\"Fake Server\",\"capabilities\":{\"definitionProvider\":true,\"completionProvider\":{},"            \
    "\"codeActionProvider\":true,\"foldingRangeProvider\":true}}"

static gchar* in_project(const gchar* name) {
    return g_build_filename(project, name, NULL);
}

static void write_project(const gchar* name, const gchar* text) {
    gchar* path = in_project(name);
    g_assert_true(g_file_set_contents(path, text, -1, NULL));
    g_free(path);
}

typedef struct {
    AppData* app;
    EditorTab* tab;
} World;

static EditorTab* tab_new(AppData* app, const gchar* name, const gchar* text) {
    EditorTab* t = g_new0(EditorTab, 1);
    t->app = app;
    t->path = in_project(name);
    t->buffer = gtk_text_buffer_new(NULL);
    gtk_text_buffer_set_text(t->buffer, text, -1);
    app->editors = g_list_append(app->editors, t);
    return t;
}

static void tab_free(AppData* app, EditorTab* t) {
    app->editors = g_list_remove(app->editors, t);
    g_object_unref(t->buffer);
    g_free(t->path);
    g_free(t);
}

static World world_new(const gchar* name, const gchar* text) {
    fake_lsp_reset();
    World w;
    w.app = g_new0(AppData, 1);
    w.tab = tab_new(w.app, name, text);
    g_string_truncate(calls, 0);
    return w;
}

static void world_free(World* w) {
    code_intel_shutdown(w->app);
    while (w->app->editors != NULL) tab_free(w->app, w->app->editors->data);
    code_diag_shutdown(w->app);
    g_free(w->app);
}

static gchar* label(World* w) {
    return code_intel_server_label(w->app, w->tab);
}

static void on_locations(AppData* app, EditorTab* tab, GPtrArray* locs, gpointer data) {
    (void)app;
    (void)tab;
    g_string_append_printf(calls, "[locations %d", GPOINTER_TO_INT(data));
    for (guint i = 0; locs != NULL && i < locs->len; i++) {
        LspLocation* l = g_ptr_array_index(locs, i);
        g_string_append_printf(calls, " %s:%d:%d", strrchr(l->path, '/') + 1, l->line, l->column);
    }
    g_string_append(calls, "]");
}

static void on_completion(AppData* app, EditorTab* tab, const LspCompletionList* list, gpointer data) {
    (void)app;
    (void)tab;
    (void)list;
    g_string_append_printf(calls, "[completion %d]", GPOINTER_TO_INT(data));
}

static void on_result(AppData* app, EditorTab* tab, const JsonValue* result, gboolean utf8, gpointer data) {
    (void)app;
    (void)tab;
    gchar* json = result != NULL ? json_value_to_json(result) : g_strdup("NULL");
    g_string_append_printf(calls, "[result %d u%d %s]", GPOINTER_TO_INT(data), utf8, json);
    g_free(json);
}

static void on_destroy(gpointer data) {
    g_string_append_printf(calls, "[destroy %d]", GPOINTER_TO_INT(data));
}

static gchar* params_doc(AppData* app, EditorTab* tab, const gchar* path, gboolean utf8, gpointer data) {
    (void)app;
    (void)tab;
    (void)utf8;
    if (GPOINTER_TO_INT(data) == 0) return NULL;
    return g_strdup_printf("{\"textDocument\":{\"uri\":\"file://%s\"}}", path);
}

static void on_actions(AppData* app, EditorTab* tab, GPtrArray* actions, gboolean utf8, gpointer data) {
    (void)app;
    (void)tab;
    (void)utf8;
    g_string_append_printf(calls, "[actions %d %u]", GPOINTER_TO_INT(data), actions != NULL ? actions->len : 0);
}

/* Whether the server's log has the line */
static gboolean logged(const gchar* line) {
    gchar** lines = fake_lsp_lines();
    gboolean found = g_strv_contains((const gchar* const*)lines, line);
    g_strfreev(lines);
    return found;
}

static gchar* buffer_text(EditorTab* t) {
    GtkTextIter a, b;
    gtk_text_buffer_get_bounds(t->buffer, &a, &b);
    return gtk_text_buffer_get_text(t->buffer, &a, &b, TRUE);
}

static void test_none(void) {
    if (no_display()) return;
    fake_lsp_serve(NULL);
    World w = world_new("main.c", "int x;\n");
    g_assert_null(label(&w));
    g_assert_false(code_intel_definition(w.app, w.tab, 0, 0, FALSE, on_locations, NULL));
    g_assert_false(code_intel_provides(w.app, w.tab, CODE_INTEL_START, NULL));
    g_assert_null(label(&w));
    g_assert_cmpstr(code_intel_signature_triggers(w.app, w.tab), ==, "(,");
    g_assert_null(code_intel_completion_triggers(w.app, w.tab));
    g_assert_cmpuint(fake_lsp_count("initialize"), ==, 0);
    /* Org-mode: no server even when one is configured */
    fake_lsp_serve("c");
    code_intel_shutdown(w.app);
    w.tab->mode = EDITOR_MODE_ORGMODE;
    g_assert_false(code_intel_provides(w.app, w.tab, CODE_INTEL_START, NULL));
    world_free(&w);
}

static void test_server(void) {
    if (no_display()) return;
    fake_lsp_serve("c");
    fake_lsp_write("caps.json", CAPS);
    /* The closed file of the answer, its text not the one of a tab */
    write_project("other.c", "/* \xc3\xa9t\xc3\xa9 */ int y;\n");
    write_project("main.c", "on disk\n");
    World w = world_new("main.c", "int \xc3\xa9t\xc3\xa9 = 1;\nint main(void) { return \xc3\xa9t\xc3\xa9; }\n");
    code_intel_attach(w.app, w.tab);
    /* Starting: the program's name; then the server's */
    FAKE_LSP_SPIN_UNTIL(fake_lsp_count("initialize") == 1);
    gchar* l = label(&w);
    g_assert_true(g_strcmp0(l, "clangd (starting)") == 0 || g_strcmp0(l, "Fake Server") == 0);
    g_free(l);
    /* Unknown while it starts: tried */
    if (!code_intel_provides(w.app, w.tab, CODE_INTEL_READY, NULL)) {
        g_assert_true(code_intel_provides(w.app, w.tab, CODE_INTEL_RUNNING, "hoverProvider"));
    }
    FAKE_LSP_SPIN_UNTIL(code_intel_provides(w.app, w.tab, CODE_INTEL_READY, NULL));
    l = label(&w);
    g_assert_cmpstr(l, ==, "Fake Server");
    g_free(l);
    g_assert_true(code_intel_provides(w.app, w.tab, CODE_INTEL_READY, "definitionProvider"));
    g_assert_false(code_intel_provides(w.app, w.tab, CODE_INTEL_READY, "hoverProvider"));
    g_assert_false(code_intel_hover(w.app, w.tab, 0, 0, NULL, NULL));
    g_assert_false(code_intel_utf8_positions(w.app, w.tab));
    gchar* params = NULL;
    fake_lsp_wait("textDocument/didOpen", 0, &params);
    g_assert_nonnull(strstr(params, "int main(void)"));
    gchar* uri = g_strdup_printf("\"uri\":\"file://%s/main.c\"", project);
    g_assert_nonnull(strstr(params, uri));
    g_free(params);

    /* A definition: the column in UTF-16 (two 2-byte characters before) */
    g_assert_true(code_intel_definition(w.app, w.tab, 1, 27, FALSE, on_locations, GINT_TO_POINTER(1)));
    gint64 id = fake_lsp_wait("textDocument/definition", 0, &params);
    gint line, character;
    fake_lsp_position(params, &line, &character);
    g_assert_cmpint(line, ==, 1);
    g_assert_cmpint(character, ==, 26);
    g_free(params);
    gchar* answer = g_strdup_printf("[{\"uri\":\"file://%s/other.c\",\"range\":{\"start\":{\"line\":0,\"character\":7},"
                                    "\"end\":{\"line\":0,\"character\":7}}},{\"uri\":\"file://%s/main.c\",\"range\":"
                                    "{\"start\":{\"line\":0,\"character\":6},\"end\":{\"line\":0,\"character\":6}}}]",
                                    project, project);
    fake_lsp_reply(id, answer);
    g_free(answer);
    FAKE_LSP_SPIN_UNTIL(calls->len > 0);
    g_assert_cmpstr(calls->str, ==, "[locations 1 other.c:0:9 main.c:0:7]");
    g_string_truncate(calls, 0);

    /* An edit: sent after the delay */
    GtkTextIter end;
    gtk_text_buffer_get_end_iter(w.tab->buffer, &end);
    gtk_text_buffer_insert(w.tab->buffer, &end, "// added\n", -1);
    fake_lsp_wait("textDocument/didChange", 0, &params);
    g_assert_nonnull(strstr(params, "// added"));
    g_free(params);

    /* Diagnostics: byte columns, counted; those of a file not open forgotten */
    gchar* diag = g_strdup_printf("{\"method\":\"textDocument/publishDiagnostics\",\"params\":{\"uri\":\"file://%s/main.c\","
                                  "\"diagnostics\":[{\"range\":{\"start\":{\"line\":0,\"character\":4},\"end\":{\"line\":0,"
                                  "\"character\":6}},\"severity\":1,\"message\":\"bad\"}]}}",
                                  project);
    fake_lsp_send(diag);
    g_free(diag);
    fake_lsp_barrier();
    gchar* canon = in_project("main.c");
    GPtrArray* d = code_diag_file(w.app, canon);
    g_assert_nonnull(d);
    g_assert_cmpuint(d->len, ==, 1);
    LspDiagnostic* x = g_ptr_array_index(d, 0);
    g_assert_cmpint(x->column, ==, 4);
    g_assert_cmpint(x->end_column, ==, 7);
    g_ptr_array_unref(d);
    l = label(&w);
    g_assert_cmpstr(l, ==, "Fake Server: 1 error");
    g_free(l);
    gchar* other = in_project("other.c");
    GPtrArray* none = g_ptr_array_new();
    code_diag_store(w.app, other, NULL, none);
    g_assert_true(code_diag_known(w.app, other));
    diag = g_strdup_printf("{\"method\":\"textDocument/publishDiagnostics\",\"params\":{\"uri\":\"file://%s\","
                           "\"diagnostics\":[]}}",
                           other);
    fake_lsp_send(diag);
    g_free(diag);
    fake_lsp_barrier();
    g_assert_false(code_diag_known(w.app, other));
    g_free(other);

    /* Code actions: the diagnostics they touch sent along */
    g_assert_true(code_intel_code_actions(w.app, w.tab, 0, 0, 0, 5, on_actions, GINT_TO_POINTER(2)));
    id = fake_lsp_wait("textDocument/codeAction", 0, &params);
    g_assert_nonnull(strstr(params, "\"message\":\"bad\""));
    g_assert_nonnull(strstr(params, "\"character\":4"));
    g_free(params);
    fake_lsp_reply(id, "[{\"title\":\"Fix\"}]");
    FAKE_LSP_SPIN_UNTIL(calls->len > 0);
    g_assert_cmpstr(calls->str, ==, "[actions 2 1]");
    g_string_truncate(calls, 0);
    g_assert_true(code_intel_code_actions(w.app, w.tab, 1, 0, 1, 3, on_actions, GINT_TO_POINTER(3)));
    fake_lsp_wait("textDocument/codeAction", 1, &params);
    g_assert_nonnull(strstr(params, "\"diagnostics\":[]"));
    g_free(params);

    /* The server's edit applied; a bad one refused */
    gchar* edit = g_strdup_printf("{\"id\":77,\"method\":\"workspace/applyEdit\",\"params\":{\"edit\":{\"changes\":{"
                                  "\"file://%s/main.c\":[{\"range\":{\"start\":{\"line\":0,\"character\":0},\"end\":{"
                                  "\"line\":0,\"character\":3}},\"newText\":\"long\"}]}}}}",
                                  project);
    fake_lsp_send(edit);
    g_free(edit);
    fake_lsp_send("{\"id\":78,\"method\":\"workspace/applyEdit\",\"params\":{}}");
    fake_lsp_barrier();
    gchar* text = buffer_text(w.tab);
    g_assert_true(g_str_has_prefix(text, "long \xc3\xa9t\xc3\xa9"));
    g_free(text);
    FAKE_LSP_SPIN_UNTIL(logged("response 77 {\"applied\":true}"));
    FAKE_LSP_SPIN_UNTIL(logged("response 78 {\"applied\":false}"));

    /* A completion cancelled */
    id = code_intel_completion(w.app, w.tab, 0, 0, NULL, on_completion, GINT_TO_POINTER(4));
    g_assert_cmpint(id, >, 0);
    fake_lsp_wait("textDocument/completion", 0, NULL);
    code_intel_cancel(w.app, w.tab, id);
    fake_lsp_wait("$/cancelRequest", 0, &params);
    gchar* want = g_strdup_printf("{\"id\":%" G_GINT64_FORMAT "}", id);
    g_assert_cmpstr(params, ==, want);
    g_free(want);
    g_free(params);

    /* Any request: no params, a provider lacking (data freed); answered */
    g_assert_cmpint(code_intel_request(w.app, w.tab, CODE_INTEL_READY, NULL, "x/y", params_doc, on_result,
                                       GINT_TO_POINTER(0), on_destroy), ==, 0);
    g_assert_cmpint(code_intel_request(w.app, w.tab, CODE_INTEL_READY, "hoverProvider", "x/y", params_doc, on_result,
                                       GINT_TO_POINTER(5), on_destroy), ==, 0);
    g_assert_cmpstr(calls->str, ==, "[destroy 0][destroy 5]");
    g_string_truncate(calls, 0);
    g_assert_cmpint(code_intel_request(w.app, w.tab, CODE_INTEL_READY, "foldingRangeProvider", "x/fold", params_doc,
                                       on_result, GINT_TO_POINTER(6), on_destroy), >, 0);
    id = fake_lsp_wait("x/fold", 0, &params);
    g_assert_nonnull(strstr(params, uri));
    g_free(params);
    fake_lsp_reply(id, "[1,2]");
    FAKE_LSP_SPIN_UNTIL(g_str_has_suffix(calls->str, "[destroy 6]"));
    g_assert_cmpstr(calls->str, ==, "[result 6 u0 [1,2]][destroy 6]");
    g_string_truncate(calls, 0);

    /* The tab gone before the answer: no call, data freed */
    EditorTab* second = tab_new(w.app, "util.c", "int u;\n");
    g_assert_cmpint(code_intel_request(w.app, second, CODE_INTEL_READY, NULL, "x/gone", params_doc, on_result,
                                       GINT_TO_POINTER(7), on_destroy), >, 0);
    id = fake_lsp_wait("x/gone", 0, NULL);
    fake_lsp_wait("textDocument/didOpen", 1, &params);
    g_assert_nonnull(strstr(params, "util.c"));
    g_free(params);
    tab_free(w.app, second);
    fake_lsp_reply(id, "1");
    FAKE_LSP_SPIN_UNTIL(calls->len > 0);
    g_assert_cmpstr(calls->str, ==, "[destroy 7]");
    g_string_truncate(calls, 0);
    /* util.c closed at the next request */
    code_intel_definition(w.app, w.tab, 0, 0, FALSE, on_locations, NULL);
    fake_lsp_wait("textDocument/didClose", 0, &params);
    g_assert_nonnull(strstr(params, "util.c"));
    g_free(params);

    /* Detached: closed, its diagnostics forgotten */
    code_intel_detach(w.app, w.tab);
    fake_lsp_wait("textDocument/didClose", 1, &params);
    g_assert_nonnull(strstr(params, uri));
    g_free(params);
    g_assert_false(code_diag_known(w.app, canon));
    g_free(canon);

    /* Shut down: a new server for the next request */
    code_intel_shutdown(w.app);
    fake_lsp_wait("exit", 0, NULL);
    g_assert_true(code_intel_definition(w.app, w.tab, 0, 0, FALSE, on_locations, NULL));
    FAKE_LSP_SPIN_UNTIL(fake_lsp_count("initialize") == 2);
    g_free(uri);
    world_free(&w);
}

static void test_not_running(void) {
    if (no_display()) return;
    /* A program that ends at once */
    gchar* base = g_path_get_dirname(fake_lsp_dir);
    gchar* program = g_build_filename(base, "bin", "broken-ls", NULL);
    g_assert_true(g_file_set_contents(program, "#!/bin/sh\nexit 1\n", -1, NULL));
    g_chmod(program, 0755);
    gchar* ini = g_build_filename(fake_lsp_config, "lookinfiles", "lsp.ini", NULL);
    gchar* text = g_strdup_printf("[servers]\nc=%s\n", program);
    g_assert_true(g_file_set_contents(ini, text, -1, NULL));
    g_free(text);
    g_free(ini);
    g_free(program);
    g_free(base);
    World w = world_new("main.c", "int x;\n");
    /* Tried while it starts, then not running */
    g_assert_true(code_intel_definition(w.app, w.tab, 0, 0, FALSE, on_locations, GINT_TO_POINTER(8)));
    gchar* l = NULL;
    FAKE_LSP_SPIN_UNTIL((g_free(l), l = label(&w), g_strcmp0(l, "broken-ls (not running)") == 0));
    g_free(l);
    /* The request answered with nothing */
    FAKE_LSP_SPIN_UNTIL(calls->len > 0);
    g_assert_cmpstr(calls->str, ==, "[locations 8]");
    /* Not started again at once */
    g_assert_false(code_intel_definition(w.app, w.tab, 0, 0, FALSE, on_locations, NULL));
    g_assert_false(code_intel_provides(w.app, w.tab, CODE_INTEL_START, NULL));
    world_free(&w);
    fake_lsp_serve("c");
}

static void test_builtin(void) {
    if (no_display()) return;
    fake_lsp_serve(NULL);
    World w = world_new("data.json", "{\"a\": [1, 2}\n");
    code_intel_attach(w.app, w.tab);
    gchar* canon = in_project("data.json");
    FAKE_LSP_SPIN_UNTIL(code_diag_known(w.app, canon));
    gchar* l = label(&w);
    g_assert_true(g_str_has_prefix(l, "built-in: 1 error"));
    g_free(l);
    /* Fixed: no diagnostic after the delay */
    gtk_text_buffer_set_text(w.tab->buffer, "{\"a\": [1, 2]}\n", -1);
    gchar* ok = NULL;
    FAKE_LSP_SPIN_UNTIL((g_free(ok), ok = label(&w), g_strcmp0(ok, "built-in") == 0));
    g_free(ok);
    g_free(canon);
    world_free(&w);
    fake_lsp_serve("c");
}

static void test_columns(void) {
    if (no_display()) return;
    write_project("cols.c", "a\n\xc3\xa9\xf0\x9f\x98\x80x\n");
    gchar* path = in_project("cols.c");
    AppData* app = g_new0(AppData, 1);
    g_assert_cmpint(code_intel_server_column(app, path, 1, 6, FALSE), ==, 3);
    g_assert_cmpint(code_intel_server_column(app, path, 1, 6, TRUE), ==, 6);
    g_assert_cmpint(code_intel_byte_index(app, path, 1, 3, FALSE), ==, 6);
    g_assert_cmpint(code_intel_byte_index(app, path, 1, 1, FALSE), ==, 2);
    /* A byte column inside a character: its start (tags there abort GTK) */
    g_assert_cmpint(code_intel_byte_index(app, path, 1, 1, TRUE), ==, 0);
    g_assert_cmpint(code_intel_byte_index(app, path, 1, 4, TRUE), ==, 2);
    g_assert_cmpint(code_intel_byte_index(app, path, 1, 6, TRUE), ==, 6);
    g_assert_cmpint(code_intel_byte_index(app, path, 1, 99, TRUE), ==, 7);
    g_assert_cmpint(code_intel_byte_index(app, path, 9, 4, FALSE), ==, 0);
    gchar* missing = in_project("missing.c");
    g_assert_cmpint(code_intel_byte_index(app, missing, 0, 4, FALSE), ==, 0);
    g_free(missing);
    /* An open tab's text, not the file's */
    EditorTab* t = tab_new(app, "cols.c", "a\nxyz\n");
    g_assert_cmpint(code_intel_byte_index(app, path, 1, 3, FALSE), ==, 3);
    tab_free(app, t);
    g_free(path);
    g_free(app);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    fake_lsp_init("clangd", "c");
    project = g_dir_make_tmp("intel-test-XXXXXX", NULL);
    calls = g_string_new(NULL);
    g_test_add_func("/code_intel/none", test_none);
    g_test_add_func("/code_intel/server", test_server);
    g_test_add_func("/code_intel/not_running", test_not_running);
    g_test_add_func("/code_intel/builtin", test_builtin);
    g_test_add_func("/code_intel/columns", test_columns);
    gint rc = g_test_run();
    fake_lsp_cleanup();
    gchar* q = g_shell_quote(project);
    gchar* cmd = g_strdup_printf("rm -rf %s", q);
    g_spawn_command_line_sync(cmd, NULL, NULL, NULL, NULL);
    g_free(cmd);
    g_free(q);
    return rc;
}
