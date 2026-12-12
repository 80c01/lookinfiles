/* Unit tests of code_nav (rust/lookin/src/code/code_nav.rs), on a small
 * project in a temporary folder searched by the real built-in index, with
 * the language server faked (code_intel_definition and
 * code_intel_server_label wrapped) and the real editor_open_at() (the files
 * opened as tabs made by hand by the editor's open hook, the tab focused
 * and its cursor recorded): which tabs are code; go to the
 * definition or declaration found by the index (the kind and the place
 * relative to the project said, "1 of n" when several), the word itself
 * left out, the first use in the scope, nothing found, no identifier;
 * the server's answer first (the word itself left out, an empty answer
 * handed to the index, a place that cannot be opened); a typed name
 * (trimmed, required); a lookup without jumping answers the best match
 * with its documentation, a newer one replaces it; the history walks back
 * and forward, a file that cannot be opened any more is forgotten. Needs a
 * display: skipped without one. */
#include "code/code_nav.h"
#include "code/code_index.h"
#include "code/code_intel.h"
#include "code/lsp_protocol.h"
#include "editor/editor.h"
#include "display_test.h"

#include <glib/gstdio.h>
#include <string.h>

static gchar* project;
static GString* log_;
static gboolean server_on;
static CodeIntelLocationsFunc server_func;
static gpointer server_data;
static gboolean open_fails; /* the open hook makes no tab: editor_open_at() gives NULL */
static AppData* app;
static EditorTab* tab;

/* The project's root as "<p>" */
static void log_rooted(const gchar* text) {
    gsize n = strlen(project);
    for (const gchar* p = text; *p != '\0';) {
        if (strncmp(p, project, n) == 0) {
            g_string_append(log_, "<p>");
            p += n;
        } else {
            g_string_append_c(log_, *p++);
        }
    }
}

gboolean __wrap_code_intel_definition(AppData* a, EditorTab* t, gint line, gint index, gboolean declaration,
                                      CodeIntelLocationsFunc func, gpointer data);
gboolean __wrap_code_intel_definition(AppData* a, EditorTab* t, gint line, gint index, gboolean declaration,
                                      CodeIntelLocationsFunc func, gpointer data) {
    (void)a;
    (void)t;
    if (!server_on) return FALSE;
    g_string_append_printf(log_, "server %d:%d %d;", line, index, declaration);
    server_func = func;
    server_data = data;
    return TRUE;
}

gchar* __wrap_code_intel_server_label(AppData* a, EditorTab* t);
gchar* __wrap_code_intel_server_label(AppData* a, EditorTab* t) {
    (void)a;
    (void)t;
    return g_strdup("clangd");
}

/* A tab made by hand on path (its text read from the file, a view) */
static EditorTab* tab_on(const gchar* path, const gchar* text) {
    EditorTab* t = g_new0(EditorTab, 1);
    t->app = app;
    t->name = g_path_get_basename(path);
    t->path = g_strdup(path);
    t->buffer = gtk_text_buffer_new(NULL);
    gtk_text_buffer_set_text(t->buffer, text, -1);
    t->view = g_object_ref_sink(gtk_text_view_new_with_buffer(t->buffer));
    app->editors = g_list_append(app->editors, t);
    return t;
}

/* The editor's open hook (the real editor_open_at() opening a file without
 * a tab): a tab made by hand on it, none when open_fails ("refused") */
static gboolean on_open(AppData* a, const gchar* name, const gchar* full, gboolean dedicated) {
    (void)a;
    (void)name;
    (void)dedicated;
    if (open_fails) {
        g_string_append(log_, "refused ");
        log_rooted(full);
        g_string_append_c(log_, ';');
        return TRUE;
    }
    gchar* text = NULL;
    g_assert_true(g_file_get_contents(full, &text, NULL, NULL));
    tab_on(full, text);
    g_free(text);
    return TRUE;
}

/* The place editor_open_at() went to: the tab it focused, its cursor */
static void log_opened(void) {
    EditorTab* t = app->last_focused_editor;
    if (t == NULL) return;
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_mark(t->buffer, &it, gtk_text_buffer_get_insert(t->buffer));
    g_string_append(log_, "open ");
    log_rooted(t->path);
    g_string_append_printf(log_, ":%d:%d;", gtk_text_iter_get_line(&it), gtk_text_iter_get_line_index(&it));
    app->last_focused_editor = NULL;
}

/* The log, the places opened first */
static const gchar* logged(void) {
    log_opened();
    return log_->str;
}

static void on_message(EditorTab* t, const gchar* message) {
    g_assert_nonnull(g_list_find(app->editors, t));
    log_opened();
    g_string_append(log_, "message ");
    log_rooted(message);
    g_string_append_c(log_, ';');
}

static void on_found(AppData* a, EditorTab* t, const CodeMatch* m, const gchar* doc, const gchar* root, gpointer data) {
    (void)a;
    g_assert_true(t == tab);
    g_string_append_printf(log_, "found %d ", GPOINTER_TO_INT(data));
    if (m != NULL) {
        log_rooted(m->path);
        g_string_append_printf(log_, ":%d %s decl %d", m->symbol->line, m->symbol->name, m->symbol->declaration);
    } else {
        g_string_append(log_, "nothing");
    }
    g_string_append_printf(log_, " doc %s root ", doc != NULL ? doc : "-");
    log_rooted(root);
    g_string_append_c(log_, ';');
}

static const gchar* const LIST_H = "struct node { int v; };\nint list_count(struct node* n);\n";
static const gchar* const LIST_C = "#include \"list.h\"\n\n/* Counts the nodes. */\nint list_count(struct node* n) {\n"
                                   "    return n != 0;\n}\n\nstatic int helper(int x) { return x; }\n";
static const gchar* const OTHER_C = "int helper(int y) { return y + 1; }\n";
static const gchar* const MAIN_C = "#include \"list.h\"\nint main(void) {\n    int local = list_count(0);\n"
                                   "    local += 1;\n    return missing(local);\n}\n";

static void write_file(const gchar* rel, const gchar* text) {
    gchar* p = g_build_filename(project, rel, NULL);
    gchar* dir = g_path_get_dirname(p);
    g_mkdir_with_parents(dir, 0755);
    g_file_set_contents(p, text, -1, NULL);
    g_free(dir);
    g_free(p);
}

static void spin_until_logged(const gchar* what) {
    gint64 until = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    while (strstr(log_->str, what) == NULL && g_get_monotonic_time() < until) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
    /* what is queued as well */
    for (gint i = 0; i < 20; i++) {
        while (g_main_context_iteration(NULL, FALSE)) {
        }
        g_usleep(1000);
    }
}

/* The tab on rel, its text, the cursor at line:index */
static void world_new(const gchar* rel, const gchar* text, gint line, gint index) {
    app = g_new0(AppData, 1);
    gchar* path = g_build_filename(project, rel, NULL);
    tab = tab_on(path, text);
    g_free(path);
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_line_index(tab->buffer, &it, line, index);
    gtk_text_buffer_place_cursor(tab->buffer, &it);
    log_ = g_string_new(NULL);
    server_on = FALSE;
    open_fails = FALSE;
}

static void cursor_at(gint line, gint index) {
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_line_index(tab->buffer, &it, line, index);
    gtk_text_buffer_place_cursor(tab->buffer, &it);
}

static void world_free(void) {
    while (g_main_context_iteration(NULL, FALSE)) {
    }
    for (GList* l = app->editors; l != NULL; l = l->next) {
        EditorTab* t = l->data;
        g_object_unref(t->view);
        g_object_unref(t->buffer);
        g_free(t->path);
        g_free(t->name);
        g_free(t);
    }
    g_list_free(app->editors);
    /* app leaks: the navigation state has no free function */
    g_string_free(log_, TRUE);
}

static void test_is_code(void) {
    if (no_display()) return;
    world_new("src/main.c", MAIN_C, 0, 0);
    g_assert_true(code_nav_is_code(tab));
    g_assert_cmpstr(code_nav_backend_label(tab), ==, g_find_program_in_path("ctags") ? "ctags" : "built-in index");
    tab->mode = EDITOR_MODE_ORGMODE;
    g_assert_false(code_nav_is_code(tab));
    g_assert_null(code_nav_backend_label(tab));
    tab->mode = EDITOR_MODE_NOTEPAD;
    g_free(tab->path);
    tab->path = g_build_filename(project, "run", NULL); /* no extension: the #! line */
    gtk_text_buffer_set_text(tab->buffer, "echo hi\n", -1);
    g_assert_false(code_nav_is_code(tab));
    gtk_text_buffer_set_text(tab->buffer, "#!/bin/sh\necho hi\n", -1);
    g_assert_true(code_nav_is_code(tab));
    g_free(tab->path);
    tab->path = g_build_filename(project, "notes.txt", NULL);
    gtk_text_buffer_set_text(tab->buffer, "notes\n", -1);
    g_assert_false(code_nav_is_code(tab));
    g_free(tab->path);
    tab->path = NULL;
    g_assert_false(code_nav_is_code(tab));
    g_assert_false(code_nav_is_code(NULL));
    /* Not code: said */
    g_assert_false(code_nav_goto_definition(app, tab, FALSE, on_message));
    g_assert_cmpstr(logged(), ==, "message No code navigation for this file type;");
    world_free();
}

static void test_index(void) {
    if (no_display()) return;
    world_new("src/main.c", MAIN_C, 2, 18); /* "list_count" */
    g_assert_true(code_nav_goto_definition(app, tab, FALSE, on_message));
    spin_until_logged("message");
    /* the declaration counted as well */
    g_assert_cmpstr(logged(), ==,
                    "open <p>/src/list.c:3:4;message Definition of list_count (function): src/list.c:4, 1 of 2;");
    /* The declaration */
    g_string_truncate(log_, 0);
    g_assert_true(code_nav_goto_definition(app, tab, TRUE, on_message));
    spin_until_logged("message");
    g_assert_cmpstr(logged(), ==,
                    "open <p>/src/list.h:1:4;message Declaration of list_count (function): src/list.h:2, 1 of 2;");
    /* Several: the first, counted */
    g_string_truncate(log_, 0);
    g_assert_true(code_nav_goto_symbol(app, tab, "  helper\t", FALSE, on_message));
    spin_until_logged("message");
    g_assert_true(g_str_has_suffix(log_->str, ", 1 of 2;"));
    /* A local: its first use in the scope */
    g_string_truncate(log_, 0);
    cursor_at(3, 6); /* "local" */
    g_assert_true(code_nav_goto_definition(app, tab, FALSE, on_message));
    spin_until_logged("message");
    g_assert_cmpstr(logged(), ==, "open <p>/src/main.c:2:8;message No definition of local found: first use in this scope;");
    /* Nothing */
    g_string_truncate(log_, 0);
    cursor_at(4, 12); /* "missing" */
    g_assert_true(code_nav_goto_definition(app, tab, FALSE, on_message));
    spin_until_logged("message");
    g_assert_cmpstr(logged(), ==, "message No definition found for missing;");
    /* The definition is the word itself */
    g_string_truncate(log_, 0);
    cursor_at(1, 5); /* "main" */
    g_assert_true(code_nav_goto_definition(app, tab, FALSE, on_message));
    spin_until_logged("message");
    g_assert_cmpstr(logged(), ==, "message main is defined here (no other definition found);");
    /* No identifier; no name typed */
    g_string_truncate(log_, 0);
    cursor_at(3, 10); /* "+=" */
    g_assert_false(code_nav_goto_definition(app, tab, FALSE, on_message));
    g_assert_false(code_nav_goto_symbol(app, tab, "  ", FALSE, on_message));
    g_assert_cmpstr(logged(), ==,
                    "message No identifier under the cursor;message Argument required: the name to look up;");
    /* It cannot be opened (its tab closed first) */
    g_string_truncate(log_, 0);
    gchar* list_path = g_build_filename(project, "src/list.c", NULL);
    EditorTab* list_tab = editor_find_tab(app, list_path);
    g_assert_nonnull(list_tab);
    app->editors = g_list_remove(app->editors, list_tab);
    g_object_unref(list_tab->view);
    g_object_unref(list_tab->buffer);
    g_free(list_tab->path);
    g_free(list_tab->name);
    g_free(list_tab);
    g_free(list_path);
    open_fails = TRUE;
    g_assert_true(code_nav_goto_symbol(app, tab, "list_count", FALSE, on_message));
    spin_until_logged("message");
    g_assert_cmpstr(logged(), ==, "refused <p>/src/list.c;message Definition of list_count is in src/list.c:4, "
                                  "which cannot be opened in an editor tab;");
    world_free();
}

static LspLocation* location(const gchar* rel, gint line, gint column) {
    LspLocation* loc = g_new0(LspLocation, 1);
    loc->path = g_build_filename(project, rel, NULL);
    loc->line = line;
    loc->column = column;
    return loc;
}

static void test_server(void) {
    if (no_display()) return;
    world_new("src/main.c", MAIN_C, 2, 20); /* in "list_count" */
    server_on = TRUE;
    g_assert_true(code_nav_goto_definition(app, tab, TRUE, on_message));
    g_assert_cmpstr(logged(), ==, "server 2:16 1;");
    /* The word itself is left out; the others counted */
    GPtrArray* locs = g_ptr_array_new_with_free_func((GDestroyNotify)lsp_location_free);
    g_ptr_array_add(locs, location("src/../src/main.c", 2, 26));
    g_ptr_array_add(locs, location("src/list.h", 1, 4));
    g_ptr_array_add(locs, location("src/list.c", 3, 4));
    g_string_truncate(log_, 0);
    server_func(app, tab, locs, server_data);
    g_assert_cmpstr(logged(), ==, "open <p>/src/list.h:1:4;message Declaration of list_count: src/list.h:2, 1 of 2 (clangd);");
    g_ptr_array_unref(locs);
    /* Only the word itself: the index looks */
    g_string_truncate(log_, 0);
    g_assert_true(code_nav_goto_definition(app, tab, FALSE, on_message));
    locs = g_ptr_array_new_with_free_func((GDestroyNotify)lsp_location_free);
    g_ptr_array_add(locs, location("src/main.c", 2, 16));
    server_func(app, tab, locs, server_data);
    g_ptr_array_unref(locs);
    spin_until_logged("message");
    g_assert_cmpstr(logged(), ==, "server 2:16 0;open <p>/src/list.c:3:4;message Definition of list_count (function): "
                                   "src/list.c:4, 1 of 2;");
    /* A stale answer is dropped */
    g_string_truncate(log_, 0);
    g_assert_true(code_nav_goto_definition(app, tab, FALSE, on_message));
    CodeIntelLocationsFunc stale = server_func;
    gpointer stale_data = server_data;
    g_assert_true(code_nav_goto_definition(app, tab, FALSE, on_message));
    locs = g_ptr_array_new_with_free_func((GDestroyNotify)lsp_location_free);
    g_ptr_array_add(locs, location("src/list.c", 3, 4));
    stale(app, tab, locs, stale_data);
    g_assert_cmpstr(logged(), ==, "server 2:16 0;server 2:16 0;");
    /* Outside the project; cannot be opened */
    open_fails = TRUE;
    LspLocation* far = g_new0(LspLocation, 1);
    far->path = g_strdup("/nonexistent/stdio.h");
    far->line = 9;
    g_ptr_array_insert(locs, 0, far);
    server_func(app, tab, locs, server_data);
    g_ptr_array_unref(locs);
    g_assert_cmpstr(logged(), ==, "server 2:16 0;server 2:16 0;message Definition of "
                                  "list_count is in /nonexistent/stdio.h:10, which cannot be opened in an editor tab;");
    world_free();
}

static void test_find(void) {
    if (no_display()) return;
    world_new("src/main.c", MAIN_C, 0, 0);
    g_assert_true(code_nav_find(app, tab, "list_count", on_found, GINT_TO_POINTER(1)));
    spin_until_logged("found");
    g_assert_cmpstr(logged(), ==, "found 1 <p>/src/list.c:3 list_count decl 0 doc Counts the nodes. root <p>;");
    /* A newer lookup replaces the first */
    g_string_truncate(log_, 0);
    g_assert_true(code_nav_find(app, tab, "list_count", on_found, GINT_TO_POINTER(2)));
    g_assert_true(code_nav_find(app, tab, "nothing_here", on_found, GINT_TO_POINTER(3)));
    spin_until_logged("found");
    g_assert_cmpstr(logged(), ==, "found 3 nothing doc - root <p>;");
    /* An edited buffer is searched as edited */
    g_string_truncate(log_, 0);
    gtk_text_buffer_set_text(tab->buffer, "int list_count(void) { return 0; }\n", -1);
    g_assert_true(code_nav_find(app, tab, "list_count", on_found, GINT_TO_POINTER(4)));
    spin_until_logged("found");
    g_assert_cmpstr(logged(), ==, "found 4 <p>/src/main.c:0 list_count decl 0 doc - root <p>;");
    /* Not code; no function */
    g_free(tab->path);
    tab->path = g_build_filename(project, "notes.txt", NULL);
    g_assert_false(code_nav_find(app, tab, "list_count", on_found, NULL));
    g_assert_false(code_nav_find(app, tab, "list_count", NULL, NULL));
    world_free();
}

static void test_history(void) {
    if (no_display()) return;
    world_new("src/main.c", MAIN_C, 1, 4);
    g_assert_false(code_nav_back(app, tab, on_message));
    g_assert_false(code_nav_forward(app, tab, on_message));
    g_assert_cmpstr(logged(), ==, "message No previous location;message No next location;");
    /* Two jumps, from main.c:1:4 then gone.c:5:0 */
    g_string_truncate(log_, 0);
    gchar* list = g_build_filename(project, "src/list.c", NULL);
    EditorTab* list_tab = code_nav_jump(app, tab, list, 3, 4);
    g_assert_nonnull(list_tab);
    g_assert_cmpstr(list_tab->path, ==, list);
    code_nav_remember(app, "/nonexistent/gone.c", 5, 0);
    cursor_at(4, 2);
    g_assert_null(code_nav_jump(NULL, tab, list, 3, 4));
    g_assert_null(code_nav_jump(app, tab, NULL, 3, 4));
    g_assert_cmpstr(logged(), ==, "open <p>/src/list.c:3:4;");
    /* Back: gone.c cannot be opened, forgotten; then main.c; then nothing */
    g_string_truncate(log_, 0);
    open_fails = TRUE;
    g_assert_true(code_nav_back(app, tab, on_message));
    g_assert_cmpstr(logged(), ==, "open <p>/src/main.c:1:4;message Back to main.c:2;");
    g_assert_false(code_nav_back(app, tab, on_message));
    g_assert_cmpstr(logged(), ==, "open <p>/src/main.c:1:4;message Back to main.c:2;message No previous location;");
    cursor_at(4, 2);
    open_fails = FALSE;
    g_string_truncate(log_, 0);
    code_nav_remember(app, "/nonexistent/gone.c", 5, 0);
    code_nav_remember(app, list, 7, 1);
    g_assert_true(code_nav_back(app, tab, on_message));
    g_assert_cmpstr(logged(), ==, "open <p>/src/list.c:7:1;message Back to list.c:8;");
    g_string_truncate(log_, 0);
    g_assert_true(code_nav_forward(app, tab, on_message));
    g_assert_cmpstr(logged(), ==, "open <p>/src/main.c:4:2;message Forward to main.c:5;");
    g_free(list);
    world_free();
}

int main(int argc, char** argv) {
    gtk_test_init(&argc, &argv, NULL);
    editor_set_open_hook(on_open);
    project = g_dir_make_tmp("code-nav-XXXXXX", NULL);
    write_file(".git/HEAD", "ref: refs/heads/main\n");
    write_file("src/list.h", LIST_H);
    write_file("src/list.c", LIST_C);
    write_file("src/other.c", OTHER_C);
    write_file("src/main.c", MAIN_C);
    write_file("notes.txt", "list_count\n");
    g_test_add_func("/code_nav/is_code", test_is_code);
    g_test_add_func("/code_nav/index", test_index);
    g_test_add_func("/code_nav/server", test_server);
    g_test_add_func("/code_nav/find", test_find);
    g_test_add_func("/code_nav/history", test_history);
    int rc = g_test_run();
    static const gchar* const FILES[] = {".git/HEAD", "src/list.h", "src/list.c", "src/other.c", "src/main.c",
                                         "notes.txt", "src", ".git", ""};
    for (guint i = 0; i < G_N_ELEMENTS(FILES); i++) {
        gchar* p = g_build_filename(project, FILES[i], NULL);
        g_remove(p);
        g_free(p);
    }
    g_free(project);
    return rc;
}
