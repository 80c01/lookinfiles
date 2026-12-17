/* Unit tests of code_outline (rust/lookin/src/code/code_outline.rs), with
 * the real code_intel and a fake language server (fake_lsp.h): without a
 * server the built-in scanner
 * answers, sorted, on the UI thread; a Markdown file gets its headings
 * without asking the server; a server's symbols are the outline, named by
 * the server; a server with no symbols leaves it to the scanner, as does
 * one too slow (its late answer dropped); a cancelled request or a closed
 * tab gets no answer; data is destroyed once, also for a file without an
 * outline. Needs a display (text buffers): skipped without one. */
#include "code/code_outline.h"
#include "code/code_intel.h"
#include "display_test.h"
#include "fake_lsp.h"

#include <string.h>

static gboolean server_on;
static gchar* project;

#define SYMBOLS "textDocument/documentSymbol"

static GString* answers;
static gint destroyed;

static void on_outline(AppData* app, EditorTab* tab, GPtrArray* entries, const gchar* source, gpointer data) {
    (void)app;
    (void)tab;
    g_assert_cmpstr(data, ==, "data");
    g_string_append_printf(answers, "%s:", source);
    for (guint i = 0; i < entries->len; i++) {
        CodeOutlineEntry* e = g_ptr_array_index(entries, i);
        g_string_append_printf(answers, " %s@%d", e->name, e->line);
        if (e->level > 0) g_string_append_printf(answers, "/h%d", e->level);
        if (e->container != NULL) g_string_append_printf(answers, "<%s", e->container);
    }
    g_string_append(answers, ";");
}

static void on_destroy(gpointer data) {
    g_assert_cmpstr(data, ==, "data");
    destroyed++;
}

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

typedef struct {
    AppData* app;
    EditorTab* tab;
} World;

/* A tab on name in the project; the fake server serves C when server_on */
static World world_new(const gchar* name, const gchar* text) {
    World w;
    fake_lsp_reset();
    fake_lsp_serve(server_on ? "c" : NULL);
    fake_lsp_caps("{\"positionEncoding\":\"utf-8\",\"documentSymbolProvider\":true}");
    w.app = g_new0(AppData, 1);
    w.tab = g_new0(EditorTab, 1);
    w.tab->path = g_build_filename(project, name, NULL);
    w.tab->name = g_strdup(name);
    w.tab->buffer = gtk_text_buffer_new(NULL);
    gtk_text_buffer_set_text(w.tab->buffer, text, -1);
    w.app->editors = g_list_append(NULL, w.tab);
    g_string_truncate(answers, 0);
    destroyed = 0;
    return w;
}

static void world_free(World* w) {
    code_intel_shutdown(w->app);
    g_list_free(w->app->editors);
    g_object_unref(w->tab->buffer);
    g_free(w->tab->path);
    g_free(w->tab->name);
    g_free(w->tab);
    g_free(w->app);
}

static const gchar* C_TEXT = "int b(void) {\n}\n#define MAX 3\nint a(void) {\n}\n";

static void test_scanner(void) {
    if (no_display()) return;
    server_on = FALSE;
    World w = world_new("x.c", C_TEXT);
    g_assert_true(code_outline_supported(w.tab));
    code_outline_collect(w.app, w.tab, NULL, on_outline, "data", on_destroy);
    g_assert_cmpstr(answers->str, ==, ""); /* in a worker: later */
    spin(100);
    g_assert_cmpstr(answers->str, ==, "built-in scanner: b@0 MAX@2 a@3;");
    g_assert_cmpint(destroyed, ==, 1);
    world_free(&w);
}

static void test_markdown(void) {
    if (no_display()) return;
    server_on = TRUE;
    World w = world_new("README.md", "# One\n\n```\n# not\n```\n## Two\n");
    g_assert_true(code_outline_supported(w.tab));
    code_outline_collect(w.app, w.tab, NULL, on_outline, "data", on_destroy);
    spin(100);
    g_assert_cmpstr(answers->str, ==, "Markdown headings: One@0/h1 Two@5/h2;");
    g_assert_cmpuint(fake_lsp_count(SYMBOLS), ==, 0);
    g_assert_cmpint(destroyed, ==, 1);
    world_free(&w);
}

/* The server's symbols (JSON) */
static gchar* symbols(World* w) {
    GString* out = g_string_new("[");
    static const struct { const gchar* name; const gchar* container; gint line; } S[] = {
        {"run", "Tool", 4}, {"Tool", NULL, 1}, {"main", NULL, 9}};
    for (guint i = 0; i < G_N_ELEMENTS(S); i++) {
        g_string_append_printf(out,
                               "%s{\"name\":\"%s\",\"kind\":12,%s%s%s\"location\":{\"uri\":\"file://%s\","
                               "\"range\":{\"start\":{\"line\":%d,\"character\":0},\"end\":{\"line\":%d,"
                               "\"character\":0}}}}",
                               i > 0 ? "," : "", S[i].name, S[i].container != NULL ? "\"containerName\":\"" : "",
                               S[i].container != NULL ? S[i].container : "", S[i].container != NULL ? "\"," : "",
                               w->tab->path, S[i].line, S[i].line);
    }
    g_string_append(out, "]");
    return g_string_free(out, FALSE);
}

/* The reply to the nth symbols request (JSON, freed) */
static void reply(guint nth, gchar* json) {
    fake_lsp_reply(fake_lsp_wait(SYMBOLS, nth, NULL), json);
    g_free(json);
}

static void test_server(void) {
    if (no_display()) return;
    server_on = TRUE;
    World w = world_new("x.c", C_TEXT);
    fake_lsp_ready(w.app, w.tab); /* a server slow to start would miss the wait */
    code_outline_collect(w.app, w.tab, NULL, on_outline, "data", on_destroy);
    fake_lsp_wait(SYMBOLS, 0, NULL);
    g_assert_cmpstr(answers->str, ==, "");
    reply(0, symbols(&w));
    FAKE_LSP_SPIN_UNTIL(answers->len > 0);
    /* Sorted by line; named by the server */
    g_assert_cmpstr(answers->str, ==, "clangd: Tool@1 run@4<Tool main@9;");
    g_assert_cmpint(destroyed, ==, 1);
    /* The wait is over: nothing more */
    spin(2700);
    g_assert_cmpstr(answers->str, ==, "clangd: Tool@1 run@4<Tool main@9;");
    g_assert_cmpint(destroyed, ==, 1);
    world_free(&w);
}

static void test_server_empty(void) {
    if (no_display()) return;
    server_on = TRUE;
    World w = world_new("x.c", C_TEXT);
    fake_lsp_ready(w.app, w.tab);
    code_outline_collect(w.app, w.tab, NULL, on_outline, "data", on_destroy);
    reply(0, g_strdup("[]"));
    FAKE_LSP_SPIN_UNTIL(answers->len > 0);
    g_assert_cmpstr(answers->str, ==, "built-in scanner: b@0 MAX@2 a@3;");
    g_assert_cmpint(destroyed, ==, 1);
    world_free(&w);
}

static void test_server_slow(void) {
    if (no_display()) return;
    server_on = TRUE;
    World w = world_new("x.c", C_TEXT);
    code_outline_collect(w.app, w.tab, NULL, on_outline, "data", on_destroy);
    spin(2200);
    g_assert_cmpstr(answers->str, ==, "");
    spin(500);
    g_assert_cmpstr(answers->str, ==, "built-in scanner: b@0 MAX@2 a@3;");
    g_assert_cmpint(destroyed, ==, 0); /* the server still holds it */
    reply(0, symbols(&w));
    FAKE_LSP_SPIN_UNTIL(destroyed == 1);
    g_assert_cmpstr(answers->str, ==, "built-in scanner: b@0 MAX@2 a@3;");
    world_free(&w);
}

static void test_cancelled(void) {
    if (no_display()) return;
    server_on = FALSE;
    World w = world_new("x.c", C_TEXT);
    GCancellable* c = g_cancellable_new();
    code_outline_collect(w.app, w.tab, c, on_outline, "data", on_destroy);
    g_cancellable_cancel(c);
    spin(100);
    g_assert_cmpstr(answers->str, ==, "");
    g_assert_cmpint(destroyed, ==, 1);
    g_object_unref(c);
    /* A tab closed while the scanner runs: no answer either */
    code_outline_collect(w.app, w.tab, NULL, on_outline, "data", on_destroy);
    g_list_free(w.app->editors);
    w.app->editors = NULL;
    spin(100);
    g_assert_cmpstr(answers->str, ==, "");
    g_assert_cmpint(destroyed, ==, 2);
    /* Open in another workspace: it answers */
    w.app->num_workspaces = 2;
    w.app->current_ws = 0;
    w.app->workspaces[1].editors = g_list_append(NULL, w.tab);
    code_outline_collect(w.app, w.tab, NULL, on_outline, "data", on_destroy);
    spin(100);
    g_assert_cmpstr(answers->str, ==, "built-in scanner: b@0 MAX@2 a@3;");
    g_list_free(w.app->workspaces[1].editors);
    world_free(&w);
}

static void test_unsupported(void) {
    if (no_display()) return;
    server_on = TRUE;
    World w = world_new("notes.txt", "# not markdown\n");
    g_assert_false(code_outline_supported(w.tab));
    g_assert_false(code_outline_supported(NULL));
    code_outline_collect(w.app, w.tab, NULL, on_outline, "data", on_destroy);
    g_assert_cmpint(destroyed, ==, 1);
    code_outline_collect(NULL, w.tab, NULL, on_outline, "data", on_destroy);
    g_assert_cmpint(destroyed, ==, 2);
    spin(50);
    g_assert_cmpstr(answers->str, ==, "");
    g_assert_cmpuint(fake_lsp_count("initialize"), ==, 0);
    world_free(&w);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    fake_lsp_init("clangd", NULL);
    project = g_dir_make_tmp("outline-test-XXXXXX", NULL);
    answers = g_string_new(NULL);
    g_test_add_func("/code_outline/scanner", test_scanner);
    g_test_add_func("/code_outline/markdown", test_markdown);
    g_test_add_func("/code_outline/server", test_server);
    g_test_add_func("/code_outline/server_empty", test_server_empty);
    g_test_add_func("/code_outline/server_slow", test_server_slow);
    g_test_add_func("/code_outline/cancelled", test_cancelled);
    g_test_add_func("/code_outline/unsupported", test_unsupported);
    gint rc = g_test_run();
    fake_lsp_cleanup();
    g_rmdir(project);
    return rc;
}
