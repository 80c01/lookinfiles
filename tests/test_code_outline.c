/* Unit tests of code_outline (rust/lookin/src/code/code_outline.rs), with
 * the language server faked (code_intel_document_symbols and
 * code_intel_server_label wrapped): without a server the built-in scanner
 * answers, sorted, on the UI thread; a Markdown file gets its headings
 * without asking the server; a server's symbols are the outline, named by
 * the server; a server with no symbols leaves it to the scanner, as does
 * one too slow (its late answer dropped); a cancelled request or a closed
 * tab gets no answer; data is destroyed once, also for a file without an
 * outline. Needs a display (text buffers): skipped without one. */
#include "code/code_outline.h"
#include "code/code_intel.h"
#include "code/lsp_protocol.h"
#include "display_test.h"

#include <string.h>

static gboolean server_on;
static CodeIntelSymbolsFunc pending_func;
static gpointer pending_data;
static gint server_asked;

gboolean __wrap_code_intel_document_symbols(AppData* app, EditorTab* tab, CodeIntelSymbolsFunc func, gpointer data);
gboolean __wrap_code_intel_document_symbols(AppData* app, EditorTab* tab, CodeIntelSymbolsFunc func, gpointer data) {
    (void)app;
    (void)tab;
    server_asked++;
    if (!server_on) return FALSE;
    pending_func = func;
    pending_data = data;
    return TRUE;
}

gchar* __wrap_code_intel_server_label(AppData* app, EditorTab* tab);
gchar* __wrap_code_intel_server_label(AppData* app, EditorTab* tab) {
    (void)app;
    (void)tab;
    return g_strdup("clangd");
}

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

static World world_new(const gchar* path, const gchar* text) {
    World w;
    w.app = g_new0(AppData, 1);
    w.tab = g_new0(EditorTab, 1);
    w.tab->path = g_strdup(path);
    w.tab->name = g_path_get_basename(path);
    w.tab->buffer = gtk_text_buffer_new(NULL);
    gtk_text_buffer_set_text(w.tab->buffer, text, -1);
    w.app->editors = g_list_append(NULL, w.tab);
    g_string_truncate(answers, 0);
    destroyed = 0;
    server_asked = 0;
    pending_func = NULL;
    return w;
}

static void world_free(World* w) {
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
    World w = world_new("/p/x.c", C_TEXT);
    g_assert_true(code_outline_supported(w.tab));
    code_outline_collect(w.app, w.tab, NULL, on_outline, "data", on_destroy);
    g_assert_cmpstr(answers->str, ==, ""); /* in a worker: later */
    spin(100);
    g_assert_cmpstr(answers->str, ==, "built-in scanner: b@0 MAX@2 a@3;");
    g_assert_cmpint(destroyed, ==, 1);
    g_assert_cmpint(server_asked, ==, 1);
    world_free(&w);
}

static void test_markdown(void) {
    if (no_display()) return;
    server_on = TRUE;
    World w = world_new("/p/README.md", "# One\n\n```\n# not\n```\n## Two\n");
    g_assert_true(code_outline_supported(w.tab));
    code_outline_collect(w.app, w.tab, NULL, on_outline, "data", on_destroy);
    spin(100);
    g_assert_cmpstr(answers->str, ==, "Markdown headings: One@0/h1 Two@5/h2;");
    g_assert_cmpint(server_asked, ==, 0);
    g_assert_cmpint(destroyed, ==, 1);
    world_free(&w);
}

static GPtrArray* symbols(void) {
    GPtrArray* out = g_ptr_array_new_with_free_func((GDestroyNotify)lsp_symbol_free);
    static const struct { const gchar* name; const gchar* container; gint line; } S[] = {
        {"run", "Tool", 4}, {"Tool", NULL, 1}, {"main", NULL, 9}};
    for (guint i = 0; i < G_N_ELEMENTS(S); i++) {
        LspSymbol* s = g_new0(LspSymbol, 1);
        s->name = g_strdup(S[i].name);
        s->container = g_strdup(S[i].container);
        s->kind = CODE_SYM_FUNCTION;
        s->line = S[i].line;
        g_ptr_array_add(out, s);
    }
    return out;
}

static void test_server(void) {
    if (no_display()) return;
    server_on = TRUE;
    World w = world_new("/p/x.c", C_TEXT);
    code_outline_collect(w.app, w.tab, NULL, on_outline, "data", on_destroy);
    g_assert_nonnull(pending_func);
    spin(50);
    g_assert_cmpstr(answers->str, ==, "");
    GPtrArray* syms = symbols();
    pending_func(w.app, w.tab, syms, pending_data);
    g_ptr_array_unref(syms);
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
    World w = world_new("/p/x.c", C_TEXT);
    code_outline_collect(w.app, w.tab, NULL, on_outline, "data", on_destroy);
    GPtrArray* none = g_ptr_array_new();
    pending_func(w.app, w.tab, none, pending_data);
    g_ptr_array_unref(none);
    spin(100);
    g_assert_cmpstr(answers->str, ==, "built-in scanner: b@0 MAX@2 a@3;");
    g_assert_cmpint(destroyed, ==, 1);
    world_free(&w);
}

static void test_server_slow(void) {
    if (no_display()) return;
    server_on = TRUE;
    World w = world_new("/p/x.c", C_TEXT);
    code_outline_collect(w.app, w.tab, NULL, on_outline, "data", on_destroy);
    spin(2200);
    g_assert_cmpstr(answers->str, ==, "");
    spin(500);
    g_assert_cmpstr(answers->str, ==, "built-in scanner: b@0 MAX@2 a@3;");
    g_assert_cmpint(destroyed, ==, 0); /* the server still holds it */
    GPtrArray* syms = symbols();
    pending_func(w.app, w.tab, syms, pending_data);
    g_ptr_array_unref(syms);
    g_assert_cmpstr(answers->str, ==, "built-in scanner: b@0 MAX@2 a@3;");
    g_assert_cmpint(destroyed, ==, 1);
    world_free(&w);
}

static void test_cancelled(void) {
    if (no_display()) return;
    server_on = FALSE;
    World w = world_new("/p/x.c", C_TEXT);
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
    World w = world_new("/p/notes.txt", "# not markdown\n");
    g_assert_false(code_outline_supported(w.tab));
    g_assert_false(code_outline_supported(NULL));
    code_outline_collect(w.app, w.tab, NULL, on_outline, "data", on_destroy);
    g_assert_cmpint(destroyed, ==, 1);
    code_outline_collect(NULL, w.tab, NULL, on_outline, "data", on_destroy);
    g_assert_cmpint(destroyed, ==, 2);
    spin(50);
    g_assert_cmpstr(answers->str, ==, "");
    g_assert_cmpint(server_asked, ==, 0);
    world_free(&w);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    answers = g_string_new(NULL);
    g_test_add_func("/code_outline/scanner", test_scanner);
    g_test_add_func("/code_outline/markdown", test_markdown);
    g_test_add_func("/code_outline/server", test_server);
    g_test_add_func("/code_outline/server_empty", test_server_empty);
    g_test_add_func("/code_outline/server_slow", test_server_slow);
    g_test_add_func("/code_outline/cancelled", test_cancelled);
    g_test_add_func("/code_outline/unsupported", test_unsupported);
    return g_test_run();
}
