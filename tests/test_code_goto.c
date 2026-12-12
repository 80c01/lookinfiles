/* Unit tests of code_goto (rust/lookin/src/code/code_goto.rs), with the
 * language server faked (code_intel_provides, code_intel_request and the
 * column conversions wrapped), the real editor_open_at() (the files opened
 * as tabs made by hand by the editor's open hook, the tab focused and its
 * cursor recorded) and the real References tab (the implementations
 * list): a file without code navigation, no word under the cursor, no
 * server; one implementation is jumped to and named (path relative to the
 * project, the server named) in the destination tab; several are listed,
 * the word itself left out; a type definition among several goes to the
 * first; a failed answer is said; a stale answer is ignored. Needs a
 * display (text buffers): skipped without one. */
#include "code/code_goto.h"
#include "code/code_intel.h"
#include "code/code_refs.h"
#include "code/lsp_protocol.h"
#include "editor/editor.h"
#include "formats/json_view.h"
#include "display_test.h"

#include <glib/gstdio.h>
#include <string.h>

static GString* log_;
static gboolean provides;
static gchar* params_json;
static CodeIntelResultFunc pending_func[8];
static gpointer pending_data[8];
static GDestroyNotify pending_destroy[8];
static gint n_pending;
static AppData* the_app;

gboolean __wrap_code_intel_provides(AppData* app, EditorTab* tab, CodeIntelWhen when, const gchar* provider);
gboolean __wrap_code_intel_provides(AppData* app, EditorTab* tab, CodeIntelWhen when, const gchar* provider) {
    (void)app;
    (void)tab;
    (void)when;
    g_string_append_printf(log_, "provides %s;", provider);
    return provides;
}

gint64 __wrap_code_intel_request(AppData* app, EditorTab* tab, CodeIntelWhen when, const gchar* provider,
                                 const gchar* method, CodeIntelParamsFunc params, CodeIntelResultFunc func,
                                 gpointer data, GDestroyNotify destroy);
gint64 __wrap_code_intel_request(AppData* app, EditorTab* tab, CodeIntelWhen when, const gchar* provider,
                                 const gchar* method, CodeIntelParamsFunc params, CodeIntelResultFunc func,
                                 gpointer data, GDestroyNotify destroy) {
    (void)when;
    (void)provider;
    g_assert_cmpint(n_pending, <, 8);
    g_string_append_printf(log_, "request %s;", method);
    g_free(params_json);
    params_json = params(app, tab, tab->path, TRUE, data);
    pending_func[n_pending] = func;
    pending_data[n_pending] = data;
    pending_destroy[n_pending] = destroy;
    n_pending++;
    return n_pending;
}

gint __wrap_code_intel_server_column(AppData* app, const gchar* path, gint line, gint index, gboolean utf8);
gint __wrap_code_intel_server_column(AppData* app, const gchar* path, gint line, gint index, gboolean utf8) {
    (void)app;
    (void)path;
    (void)line;
    (void)utf8;
    return index;
}

gint __wrap_code_intel_byte_index(AppData* app, const gchar* path, gint line, gint column, gboolean utf8);
gint __wrap_code_intel_byte_index(AppData* app, const gchar* path, gint line, gint column, gboolean utf8) {
    (void)app;
    (void)path;
    (void)line;
    (void)utf8;
    return column;
}

gchar* __wrap_code_intel_server_label(AppData* app, EditorTab* tab);
gchar* __wrap_code_intel_server_label(AppData* app, EditorTab* tab) {
    (void)app;
    (void)tab;
    return g_strdup("clangd");
}

static gchar* project;

/* path with the project shown as <p> */
static void log_path(const gchar* path) {
    gsize n = strlen(project);
    if (strncmp(path, project, n) == 0) {
        g_string_append_printf(log_, "<p>%s", path + n);
    } else {
        g_string_append(log_, path);
    }
}

/* The editor's open hook (the real editor_open_at() called by the real
 * code_nav_jump() for a file without a tab): a tab made by hand on it, its
 * text read from the file */
static gboolean on_open(AppData* app, const gchar* name, const gchar* full, gboolean dedicated) {
    (void)dedicated;
    EditorTab* t = g_new0(EditorTab, 1);
    t->app = app;
    t->name = g_strdup(name);
    t->path = g_strdup(full);
    gchar* text = NULL;
    g_assert_true(g_file_get_contents(full, &text, NULL, NULL));
    t->buffer = gtk_text_buffer_new(NULL);
    gtk_text_buffer_set_text(t->buffer, text, -1);
    g_free(text);
    t->view = g_object_ref_sink(gtk_text_view_new_with_buffer(t->buffer));
    app->editors = g_list_append(app->editors, t);
    return TRUE;
}

/* The place jumped to: the tab editor_open_at() focused, its cursor */
static void log_jump(void) {
    EditorTab* t = the_app != NULL ? the_app->last_focused_editor : NULL;
    if (t == NULL) return;
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_mark(t->buffer, &it, gtk_text_buffer_get_insert(t->buffer));
    g_string_append(log_, "jump ");
    log_path(t->path);
    g_string_append_printf(log_, ":%d:%d;", gtk_text_iter_get_line(&it), gtk_text_iter_get_line_index(&it));
    the_app->last_focused_editor = NULL;
}

/* The list view under w */
static GtkWidget* find_list(GtkWidget* w) {
    if (GTK_IS_LIST_VIEW(w)) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = find_list(c);
        if (f != NULL) return f;
    }
    return NULL;
}

/* The text of the visible labels under w, '|' after each */
static void labels(GString* s, GtkWidget* w) {
    if (GTK_IS_LABEL(w) && gtk_widget_get_visible(w)) g_string_append_printf(s, "%s|", gtk_label_get_text(GTK_LABEL(w)));
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) labels(s, c);
}

static void on_message(EditorTab* tab, const gchar* message) {
    log_jump();
    g_string_append_printf(log_, "message %s: %s;", tab->name, message);
}

typedef struct {
    AppData* app;
    EditorTab* tab;
} World;

static World world_new(const gchar* name, const gchar* text, gint line, gint offset) {
    World w;
    w.app = g_new0(AppData, 1);
    the_app = w.app;
    w.tab = g_new0(EditorTab, 1);
    w.tab->path = g_build_filename(project, name, NULL);
    w.tab->name = g_strdup(name);
    w.tab->buffer = gtk_text_buffer_new(NULL);
    gtk_text_buffer_set_text(w.tab->buffer, text, -1);
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_line_offset(w.tab->buffer, &it, line, offset);
    gtk_text_buffer_place_cursor(w.tab->buffer, &it);
    g_string_truncate(log_, 0);
    provides = TRUE;
    n_pending = 0;
    w.app->editors = g_list_append(NULL, w.tab);
    return w;
}

static void world_free(World* w) {
    for (gint i = 0; i < n_pending; i++) {
        if (pending_destroy[i] != NULL) pending_destroy[i](pending_data[i]);
    }
    n_pending = 0;
    while (g_main_context_iteration(NULL, FALSE)) {
    }
    for (GList* l = w->app->editors; l != NULL; l = l->next) {
        EditorTab* t = l->data;
        if (t->view != NULL) g_object_unref(t->view);
        g_object_unref(t->buffer);
        g_free(t->path);
        g_free(t->name);
        g_free(t);
    }
    g_list_free(w->app->editors);
    the_app = NULL;
    g_free(w->app);
}

/* The answer to request i: JSON (NULL: the server failed) */
static void answer(World* w, gint i, const gchar* json) {
    gchar* text = json != NULL ? g_strdup(json) : NULL;
    if (text != NULL) {
        gchar* fixed = NULL;
        GRegex* re = g_regex_new("@P", 0, 0, NULL);
        fixed = g_regex_replace_literal(re, text, -1, 0, project, 0, NULL);
        g_regex_unref(re);
        g_free(text);
        text = fixed;
    }
    JsonValue* v = text != NULL ? json_value_parse(text, strlen(text), NULL) : NULL;
    pending_func[i](w->app, w->tab, v, TRUE, pending_data[i]);
    if (v != NULL) json_value_free(v);
    g_free(text);
}

#define LOC(path, line, col) \
    "{\"uri\":\"file://" path "\",\"range\":{\"start\":{\"line\":" #line ",\"character\":" #col "}," \
    "\"end\":{\"line\":" #line ",\"character\":" #col "}}}"

static const gchar* C_TEXT = "int area(struct shape* s) {\n    return shape_area(s);\n}\n\n";

static void test_refusals(void) {
    if (no_display()) return;
    World w = world_new("notes.txt", "shape_area\n", 0, 2);
    g_assert_false(code_goto_implementation(w.app, w.tab, FALSE, on_message));
    g_assert_cmpstr(log_->str, ==, "message notes.txt: No code navigation for this file type;");
    world_free(&w);

    w = world_new("main.c", C_TEXT, 3, 0);
    g_assert_true(code_goto_implementation(w.app, w.tab, FALSE, on_message));
    g_assert_cmpstr(log_->str, ==, "message main.c: No identifier under the cursor;");
    world_free(&w);

    w = world_new("main.c", C_TEXT, 1, 12);
    provides = FALSE;
    g_assert_true(code_goto_implementation(w.app, w.tab, TRUE, on_message));
    g_assert_cmpstr(log_->str, ==,
                    "provides typeDefinitionProvider;message main.c: No language server gives type definitions for "
                    "this file;");
    g_assert_false(code_goto_implementation(NULL, w.tab, TRUE, on_message));
    world_free(&w);
}

static void test_one(void) {
    if (no_display()) return;
    World w = world_new("main.c", C_TEXT, 1, 12);
    g_assert_true(code_goto_implementation(w.app, w.tab, FALSE, on_message));
    g_assert_cmpstr(log_->str, ==, "provides implementationProvider;request textDocument/implementation;");
    /* The start of the word, in the server's columns */
    g_assert_nonnull(strstr(params_json, "\"line\":1,\"character\":11"));
    g_string_truncate(log_, 0);
    answer(&w, 0, "[" LOC("@P/src/shape.c", 9, 4) "]");
    g_assert_cmpstr(log_->str, ==,
                    "jump <p>/src/shape.c:9:4;message shape.c: Implementation of shape_area: src/shape.c:10 (clangd);");
    /* The jump fails (no such file) */
    g_string_truncate(log_, 0);
    code_goto_implementation(w.app, w.tab, TRUE, on_message);
    g_string_truncate(log_, 0);
    answer(&w, 1, LOC("/nonexistent/shape.h", 2, 0));
    g_assert_cmpstr(log_->str, ==,
                    "message main.c: /nonexistent/shape.h:3 cannot be opened in an editor tab;");
    world_free(&w);
}

static void test_several(void) {
    if (no_display()) return;
    World w = world_new("main.c", C_TEXT, 1, 12);
    code_goto_implementation(w.app, w.tab, FALSE, on_message);
    g_string_truncate(log_, 0);
    /* The word itself (line 1, bytes 11 to 21) is not a destination */
    /* Listed in the References tab (the real one, code_refs): a header and
     * a row per file */
    w.app->notebook = gtk_notebook_new();
    g_object_ref_sink(w.app->notebook);
    answer(&w, 0, "[" LOC("@P/main.c", 1, 21) "," LOC("@P/a.c", 3, 0) "," LOC("@P/b.c", 5, 2) "]");
    g_assert_cmpstr(log_->str, ==, "message main.c: 2 implementations of shape_area (References tab);");
    g_assert_nonnull(w.app->refs_page);
    GString* shown = g_string_new(NULL);
    labels(shown, w.app->refs_page);
    g_assert_cmpstr(shown->str, ==, "Implementations of shape_area: 2 in 2 files (clangd; Enter opens)|");
    g_string_free(shown, TRUE);
    GtkWidget* list = find_list(w.app->refs_page);
    g_assert_cmpuint(g_list_model_get_n_items(G_LIST_MODEL(gtk_list_view_get_model(GTK_LIST_VIEW(list)))), ==, 4);
    g_object_unref(w.app->notebook);
    w.app->notebook = NULL;
    /* Only the word: nothing found */
    g_string_truncate(log_, 0);
    code_goto_implementation(w.app, w.tab, FALSE, on_message);
    g_string_truncate(log_, 0);
    answer(&w, 1, "[" LOC("@P/main.c", 1, 11) "]");
    g_assert_cmpstr(log_->str, ==, "message main.c: No implementation of shape_area found;");
    /* A type definition among several: the first */
    g_string_truncate(log_, 0);
    code_goto_implementation(w.app, w.tab, TRUE, on_message);
    g_string_truncate(log_, 0);
    answer(&w, 2, "[" LOC("@P/a.c", 3, 0) "," LOC("@P/b.c", 5, 2) "]");
    g_assert_cmpstr(log_->str, ==, "jump <p>/a.c:3:0;message a.c: Type of shape_area: a.c:4 (clangd);");
    world_free(&w);
}

static void test_failure_and_stale(void) {
    if (no_display()) return;
    World w = world_new("main.c", C_TEXT, 1, 12);
    code_goto_implementation(w.app, w.tab, FALSE, on_message);
    g_string_truncate(log_, 0);
    answer(&w, 0, NULL);
    g_assert_cmpstr(log_->str, ==, "message main.c: The language server did not answer;");
    /* Two requests: the first one's answer comes too late */
    code_goto_implementation(w.app, w.tab, FALSE, on_message);
    code_goto_implementation(w.app, w.tab, TRUE, on_message);
    g_string_truncate(log_, 0);
    answer(&w, 1, "[" LOC("@P/a.c", 3, 0) "]");
    g_assert_cmpstr(log_->str, ==, "");
    answer(&w, 2, "[]");
    g_assert_cmpstr(log_->str, ==, "message main.c: No type definition found for shape_area;");
    world_free(&w);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    log_ = g_string_new(NULL);
    project = g_dir_make_tmp("goto-test-XXXXXX", NULL);
    gchar* git = g_build_filename(project, ".git", NULL);
    g_mkdir(git, 0755);
    gchar* src = g_build_filename(project, "src", NULL);
    g_mkdir(src, 0755);
    gchar* shape_c = g_build_filename(src, "shape.c", NULL);
    g_file_set_contents(shape_c, "\n\n\n\n\n\n\n\n\nint shape_area(struct shape* s) { return 0; }\n", -1, NULL);
    gchar* a_c = g_build_filename(project, "a.c", NULL);
    g_file_set_contents(a_c, "\n\n\nstruct shape;\n", -1, NULL);
    editor_set_open_hook(on_open);
    g_test_add_func("/code_goto/refusals", test_refusals);
    g_test_add_func("/code_goto/one", test_one);
    g_test_add_func("/code_goto/several", test_several);
    g_test_add_func("/code_goto/failure_and_stale", test_failure_and_stale);
    gint rc = g_test_run();
    g_unlink(shape_c);
    g_unlink(a_c);
    g_rmdir(src);
    g_free(shape_c);
    g_free(a_c);
    g_free(src);
    g_rmdir(git);
    g_free(git);
    g_rmdir(project);
    return rc;
}
