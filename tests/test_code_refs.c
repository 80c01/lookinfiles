/* Unit tests of code_refs (rust/lookin/src/code/code_refs.rs and
 * code_refs_find.rs) on a small project on disk, with the language server
 * and the editor faked (code_intel_references, code_intel_server_label,
 * editor_open_at, editor_find_tab, editor_remove_page,
 * editor_page_set_movable, editor_page_set_layout_key,
 * editor_page_show_context_menu, git_tab_page and
 * remote_path_display_name wrapped): the server's references are listed
 * in a References tab after the Git tab (the file of the lookup first, a
 * header per file with its count, then its lines), a row opens its place
 * (remembered first), the back key returns to the lookup; without a
 * server the project's whole words are found in a worker (an unsaved tab's
 * text used); not code or no word is said; the Search tab shows
 * "searching", then the results (relative paths, a note, an area that
 * describes and opens its files), and a page set aside gets its results;
 * close_shown, open / close, and the workspaces hidden / shown / removed.
 * Needs a display: skipped without one. */
#include "code/code_refs.h"
#include "code/code_index.h"
#include "code/code_intel.h"
#include "code/code_nav.h"
#include "code/lsp_protocol.h"
#include "editor/editor.h"
#include "display_test.h"

#include <glib/gstdio.h>
#include <string.h>

static GString* log_;
static gchar* root;
static GtkWidget* git_page;
static gboolean server_on;
static CodeIntelLocationsFunc refs_func;
static gpointer refs_data;
static EditorPageCloseFunc menu_close;
static gpointer menu_data;
static GtkWidget* menu_child;
static EditorTab* open_tab; /* what editor_open_at() gives */

/* text with root as <p> */
static void log_rooted(const gchar* text) {
    gchar** parts = g_strsplit(text != NULL ? text : "(null)", root, -1);
    gchar* joined = g_strjoinv("<p>", parts);
    g_string_append(log_, joined);
    g_free(joined);
    g_strfreev(parts);
}

gboolean __wrap_code_intel_references(AppData* app, EditorTab* tab, gint line, gint index,
                                      CodeIntelLocationsFunc func, gpointer data);
gboolean __wrap_code_intel_references(AppData* app, EditorTab* tab, gint line, gint index,
                                      CodeIntelLocationsFunc func, gpointer data) {
    (void)app;
    (void)tab;
    g_string_append_printf(log_, "references %d:%d;", line, index);
    if (!server_on) return FALSE;
    refs_func = func;
    refs_data = data;
    return TRUE;
}

gchar* __wrap_code_intel_server_label(AppData* app, EditorTab* tab);
gchar* __wrap_code_intel_server_label(AppData* app, EditorTab* tab) {
    (void)app;
    (void)tab;
    return server_on ? g_strdup("clangd") : NULL;
}

EditorTab* __wrap_editor_find_tab(AppData* app, const gchar* path);
EditorTab* __wrap_editor_find_tab(AppData* app, const gchar* path) {
    gchar* want = g_canonicalize_filename(path, NULL);
    EditorTab* found = NULL;
    for (GList* l = app->editors; l != NULL && found == NULL; l = l->next) {
        EditorTab* t = l->data;
        if (t->path != NULL && g_strcmp0(t->path, want) == 0) found = t;
    }
    g_free(want);
    return found;
}

EditorTab* __wrap_editor_open_at(AppData* app, const gchar* path, gint line, gint index);
EditorTab* __wrap_editor_open_at(AppData* app, const gchar* path, gint line, gint index) {
    (void)app;
    g_string_append(log_, "open ");
    log_rooted(path);
    g_string_append_printf(log_, " %d:%d;", line, index);
    return open_tab;
}

void __wrap_editor_remove_page(AppData* app, GtkWidget* page);
void __wrap_editor_remove_page(AppData* app, GtkWidget* page) {
    (void)app;
    (void)page;
    g_string_append(log_, "editor remove;");
}

void __wrap_editor_page_set_movable(GtkWidget* page);
void __wrap_editor_page_set_movable(GtkWidget* page) {
    (void)page;
}

void __wrap_editor_page_set_layout_key(GtkWidget* page, const gchar* key);
void __wrap_editor_page_set_layout_key(GtkWidget* page, const gchar* key) {
    (void)page;
    g_string_append_printf(log_, "key %s;", key);
}

void __wrap_editor_page_show_context_menu(AppData* app, GtkWidget* child, GtkWidget* target, EditorPageCloseFunc close,
                                          gpointer data);
void __wrap_editor_page_show_context_menu(AppData* app, GtkWidget* child, GtkWidget* target, EditorPageCloseFunc close,
                                          gpointer data) {
    (void)app;
    (void)target;
    g_string_append(log_, "menu;");
    menu_close = close;
    menu_data = data;
    menu_child = child;
}

GtkWidget* __wrap_git_tab_page(AppData* app);
GtkWidget* __wrap_git_tab_page(AppData* app) {
    (void)app;
    return git_page;
}

gchar* __wrap_remote_path_display_name(AppData* app, const gchar* path);
gchar* __wrap_remote_path_display_name(AppData* app, const gchar* path) {
    (void)app;
    return g_path_get_basename(path);
}

static void on_message(EditorTab* tab, const gchar* message) {
    (void)tab;
    g_string_append(log_, "message ");
    log_rooted(message);
    g_string_append_c(log_, ';');
}

/* The visible labels under w, '|' after each, root as <p>, its name as <name> */
static void labels(GString* s, GtkWidget* w) {
    if (GTK_IS_LABEL(w) && gtk_widget_get_visible(w)) {
        gchar** parts = g_strsplit(gtk_label_get_text(GTK_LABEL(w)), root, -1);
        gchar* joined = g_strjoinv("<p>", parts);
        gchar* name = g_path_get_basename(root);
        gchar** parts2 = g_strsplit(joined, name, -1);
        gchar* joined2 = g_strjoinv("<name>", parts2);
        g_string_append_printf(s, "%s|", joined2);
        g_free(joined2);
        g_strfreev(parts2);
        g_free(name);
        g_free(joined);
        g_strfreev(parts);
    }
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) labels(s, c);
}

static GtkWidget* find_type(GtkWidget* w, GType type) {
    if (G_TYPE_CHECK_INSTANCE_TYPE(w, type)) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = find_type(c, type);
        if (f != NULL) return f;
    }
    return NULL;
}

static void settle(gint ms) {
    gint64 end = g_get_monotonic_time() + ms * 1000;
    while (g_get_monotonic_time() < end) g_main_context_iteration(NULL, FALSE);
}

#define ASSERT_LABELS(page, expected)                                                                                  \
    do {                                                                                                               \
        settle(120);                                                                                                   \
        GString* s_ = g_string_new(NULL);                                                                              \
        labels(s_, page);                                                                                              \
        g_assert_cmpstr(s_->str, ==, expected);                                                                        \
        g_string_free(s_, TRUE);                                                                                       \
    } while (0)

typedef struct {
    AppData* app;
    EditorTab* tab;
    GtkWidget* win;
} World;

static void write_file(const gchar* name, const gchar* text) {
    gchar* path = g_build_filename(root, name, NULL);
    g_file_set_contents(path, text, -1, NULL);
    g_free(path);
}

/* A project (a.c open in a tab, cursor in "count" on line 1; b.c and a
 * header on disk), a window with the preview notebook: preview, Git, other */
static World world_new(void) {
    World w;
    root = g_dir_make_tmp("lookin-refs-XXXXXX", NULL);
    gchar* git = g_build_filename(root, ".git", NULL);
    g_mkdir(git, 0700);
    g_free(git);
    write_file("a.c", "int count;\n");
    write_file("b.c", "extern int count;\nint counter = 1;\nint g(void) { return count; }\n");
    write_file("c.h", "int count(void);\n");
    w.app = g_new0(AppData, 1);
    w.tab = g_new0(EditorTab, 1);
    w.tab->name = g_strdup("a.c");
    w.tab->path = g_build_filename(root, "a.c", NULL);
    w.tab->buffer = gtk_text_buffer_new(NULL);
    gtk_text_buffer_set_text(w.tab->buffer, "int count;\nint f(void) { return count + 1; }\n", -1);
    gtk_text_buffer_set_modified(w.tab->buffer, TRUE); /* not saved: its text is searched */
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_line_offset(w.tab->buffer, &it, 1, 23);
    gtk_text_buffer_place_cursor(w.tab->buffer, &it);
    w.tab->view = gtk_text_view_new_with_buffer(w.tab->buffer);
    w.app->editors = g_list_append(NULL, w.tab);
    open_tab = w.tab;
    w.app->notebook = gtk_notebook_new();
    gtk_notebook_append_page(GTK_NOTEBOOK(w.app->notebook), gtk_label_new("preview"), NULL);
    git_page = gtk_label_new("git");
    gtk_notebook_append_page(GTK_NOTEBOOK(w.app->notebook), git_page, NULL);
    gtk_notebook_append_page(GTK_NOTEBOOK(w.app->notebook), gtk_label_new("other"), NULL);
    w.app->viewer_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_widget_set_size_request(w.app->viewer_box, 600, 400);
    gtk_box_append(GTK_BOX(w.app->viewer_box), w.app->notebook);
    GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    gtk_box_append(GTK_BOX(box), w.tab->view);
    gtk_box_append(GTK_BOX(box), w.app->viewer_box);
    w.win = display_test_window(box);
    w.app->window = GTK_WINDOW(w.win);
    log_ = g_string_new(NULL);
    server_on = FALSE;
    refs_func = NULL;
    menu_close = NULL;
    return w;
}

static void world_free(World* w) {
    gtk_window_destroy(GTK_WINDOW(w->win));
    gchar* argv[] = {"rm", "-rf", root, NULL};
    g_spawn_sync(NULL, argv, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL, NULL, NULL, NULL, NULL);
    g_free(root);
    root = NULL;
    g_string_free(log_, TRUE);
    /* app and tab leak: pages may still point at them */
}

static LspLocation* loc(const gchar* name, gint line, gint column) {
    LspLocation* l = g_new0(LspLocation, 1);
    l->path = g_build_filename(root, name, NULL);
    l->line = line;
    l->column = column;
    return l;
}

static guint n_rows(GtkWidget* page) {
    GtkWidget* list = find_type(page, GTK_TYPE_LIST_VIEW);
    return g_list_model_get_n_items(G_LIST_MODEL(gtk_list_view_get_model(GTK_LIST_VIEW(list))));
}

/* The key controllers of the list, newest first, until one handles it */
static gboolean list_key(GtkWidget* page, guint keyval, GdkModifierType state) {
    GtkWidget* list = find_type(page, GTK_TYPE_LIST_VIEW);
    GListModel* ctls = gtk_widget_observe_controllers(list);
    gboolean handled = FALSE;
    for (guint i = 0; i < g_list_model_get_n_items(ctls) && !handled; i++) {
        GtkEventController* c = g_list_model_get_item(ctls, i);
        if (GTK_IS_EVENT_CONTROLLER_KEY(c)) g_signal_emit_by_name(c, "key-pressed", keyval, 0, state, &handled);
        g_object_unref(c);
    }
    g_object_unref(ctls);
    return handled;
}

static void test_server(void) {
    if (no_display()) return;
    World w = world_new();
    server_on = TRUE;
    g_assert_true(code_refs_find(w.app, w.tab, on_message));
    g_assert_cmpstr(log_->str, ==, "message Searching the references of count...;references 1:21;"); /* the word's start */
    g_assert_null(code_refs_page(w.app));
    /* Answered: b.c's then the tab's own; the lookup's file comes first */
    GPtrArray* locs = g_ptr_array_new_with_free_func((GDestroyNotify)lsp_location_free);
    g_ptr_array_add(locs, loc("b.c", 2, 21));
    g_ptr_array_add(locs, loc("a.c", 1, 23));
    g_ptr_array_add(locs, loc("b.c", 0, 11));
    g_ptr_array_add(locs, loc("a.c", 0, 4));
    g_string_truncate(log_, 0);
    refs_func(w.app, w.tab, locs, refs_data);
    g_ptr_array_unref(locs);
    GtkWidget* page = code_refs_page(w.app);
    g_assert_nonnull(page);
    GtkNotebook* nb = GTK_NOTEBOOK(w.app->notebook);
    g_assert_cmpint(gtk_notebook_page_num(nb, page), ==, 2); /* after Git */
    g_assert_cmpint(gtk_notebook_get_current_page(nb), ==, 2);
    g_assert_cmpuint(n_rows(page), ==, 6);
    ASSERT_LABELS(page, "References to count: 4 in 2 files (clangd; Enter opens)|"
                        "a.c  a.c · 2|    1  int count;|    2  int f(void) { return count + 1; }|" /* the tab's text */
                        "b.c  b.c · 2|    1  extern int count;|    3  int g(void) { return count; }|");

    /* A row opens its place, the lookup remembered first */
    GtkWidget* list = find_type(page, GTK_TYPE_LIST_VIEW);
    g_string_truncate(log_, 0);
    g_signal_emit_by_name(list, "activate", 4);
    g_signal_emit_by_name(list, "activate", 0); /* a header: nothing */
    /* a header: its file's first occurrence; the cursor of the lookup remembered */
    g_assert_cmpstr(log_->str, ==, "open <p>/b.c 0:11;open <p>/a.c 0:4;");
    /* The back key (Notepad: Ctrl+Alt+-) returns to the lookup */
    g_string_truncate(log_, 0);
    g_assert_false(list_key(page, GDK_KEY_a, GDK_CONTROL_MASK | GDK_ALT_MASK));
    g_assert_true(list_key(page, GDK_KEY_minus, GDK_CONTROL_MASK | GDK_ALT_MASK));
    g_assert_cmpstr(log_->str, ==, "open <p>/a.c 1:23;");
    /* The cursor of the lookup was remembered in the jump history: once
     * the cursor moved, Back returns there */
    GtkTextIter start;
    gtk_text_buffer_get_start_iter(w.tab->buffer, &start);
    gtk_text_buffer_place_cursor(w.tab->buffer, &start);
    g_string_truncate(log_, 0);
    g_assert_true(code_nav_back(w.app, w.tab, on_message));
    g_assert_cmpstr(log_->str, ==, "open <p>/a.c 1:23;message Back to a.c:2;");
    gtk_text_buffer_get_iter_at_line_index(w.tab->buffer, &start, 1, 23);
    gtk_text_buffer_place_cursor(w.tab->buffer, &start);

    /* None found: said in the page */
    code_refs_find(w.app, w.tab, on_message);
    locs = g_ptr_array_new_with_free_func((GDestroyNotify)lsp_location_free);
    g_string_truncate(log_, 0);
    refs_func(w.app, w.tab, locs, refs_data);
    g_ptr_array_unref(locs);
    g_assert_cmpstr(log_->str, ==, "message 0 references to count (References tab);");
    ASSERT_LABELS(page, "No references to count found (clangd)|");
    world_free(&w);
}

static void test_index(void) {
    if (no_display()) return;
    World w = world_new();
    /* No server: whole words of the project, the tab's unsaved text */
    g_assert_true(code_refs_find(w.app, w.tab, on_message));
    GtkWidget* page = NULL;
    gint64 end = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    while (g_get_monotonic_time() < end && (page = code_refs_page(w.app)) == NULL) g_main_context_iteration(NULL, FALSE);
    g_assert_nonnull(page);
    ASSERT_LABELS(page, "References to count: 5 in 3 files (whole words in the project; Enter opens)|"
                        "a.c  a.c · 2|    1  int count;|    2  int f(void) { return count + 1; }|"
                        "b.c  b.c · 2|    1  extern int count;|    3  int g(void) { return count; }|" /* not counter */
                        "c.h  c.h · 1|    1  int count(void);|");
    g_assert_cmpstr(log_->str, ==,
                    "message Searching the references of count...;references 1:21;key references;"
                    "message 5 references to count (References tab);");

    /* Not on a word; not code */
    g_string_truncate(log_, 0);
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_line_offset(w.tab->buffer, &it, 1, 12); /* on "{" */
    gtk_text_buffer_place_cursor(w.tab->buffer, &it);
    g_assert_false(code_refs_find(w.app, w.tab, on_message));
    g_free(w.tab->path);
    w.tab->path = g_build_filename(root, "notes.txt", NULL);
    g_assert_false(code_refs_find(w.app, w.tab, on_message));
    g_assert_cmpstr(log_->str, ==, "message No identifier under the cursor;message No code navigation for this file type;");
    world_free(&w);
}

static gboolean area_describe(AppData* app, const gchar* path, gchar** title, gchar** detail, gchar** icon_name) {
    (void)app;
    if (!g_str_has_suffix(path, ".h")) return FALSE;
    *title = g_strdup("Header");
    *detail = g_strdup("in notes");
    *icon_name = g_strdup("x.h");
    return TRUE;
}

static gboolean area_open(AppData* app, const gchar* path, gint line, gint column) {
    (void)app;
    g_string_append(log_, "area open ");
    log_rooted(path);
    g_string_append_printf(log_, " %d:%d;", line, column);
    return TRUE;
}

static const SearchArea AREA = {NULL, NULL, area_describe, area_open};

static CodeReference* ref(const gchar* name, gint line, gint column, gint length, const gchar* text) {
    CodeReference* r = g_new0(CodeReference, 1);
    r->path = g_build_filename(root, name, NULL);
    r->line = line;
    r->column = column;
    r->length = length;
    r->text = g_strdup(text);
    return r;
}

static GPtrArray* some_refs(void) {
    GPtrArray* refs = g_ptr_array_new_with_free_func((GDestroyNotify)code_reference_free);
    g_ptr_array_add(refs, ref("b.c", 1, 4, 5, "int counter = 1;"));
    g_ptr_array_add(refs, ref("c.h", 0, 4, 5, "int count(void);"));
    return refs;
}

static void test_search(void) {
    if (no_display()) return;
    World w = world_new();
    code_refs_show_searching(w.app, "count", root);
    GtkWidget* page = code_refs_search_page(w.app);
    g_assert_nonnull(page);
    ASSERT_LABELS(page, "Searching for count in <name>…|");
    GPtrArray* refs = some_refs();
    code_refs_show_search(w.app, "count", refs, root, "any case", "stopped at 2", &AREA);
    g_ptr_array_unref(refs);
    ASSERT_LABELS(page, "count: 2 results in 2 files · stopped at 2 (any case; Enter opens)|"
                        "b.c  b.c · 1|    2  int counter = 1;|Header  in notes · 1|    1  int count(void);|");
    /* The area opens its files its own way */
    g_string_truncate(log_, 0);
    g_signal_emit_by_name(find_type(page, GTK_TYPE_LIST_VIEW), "activate", 3);
    g_assert_cmpstr(log_->str, ==, "area open <p>/c.h 0:4;");

    /* Set aside with its workspace's results, then back */
    GtkWidget* aside = code_refs_detach_search(w.app);
    g_assert_true(aside == page);
    g_assert_null(code_refs_search_page(w.app));
    refs = some_refs();
    code_refs_set_search(aside, "counter", refs, root, "whole words", NULL, NULL);
    g_ptr_array_unref(refs);
    code_refs_attach_search(w.app, aside);
    g_assert_true(code_refs_search_page(w.app) == page);
    ASSERT_LABELS(page, "counter: 2 results in 2 files (whole words; Enter opens)|"
                        "b.c  b.c · 1|    2  int counter = 1;|c.h  c.h · 1|    1  int count(void);|"); /* no area now */
    world_free(&w);
}

static void test_pages(void) {
    if (no_display()) return;
    World w = world_new();
    GtkNotebook* nb = GTK_NOTEBOOK(w.app->notebook);
    GtkWidget* refs = code_refs_open(w.app, FALSE);
    GtkWidget* search = code_refs_open(w.app, TRUE);
    g_assert_nonnull(refs);
    g_assert_nonnull(search);
    g_assert_cmpint(gtk_notebook_get_n_pages(nb), ==, 5);
    g_assert_cmpint(gtk_notebook_page_num(nb, refs), ==, 2);
    g_assert_cmpint(gtk_notebook_page_num(nb, search), ==, 3);
    /* close_shown: only the current one */
    gtk_notebook_set_current_page(nb, 0);
    settle(50);
    g_assert_false(code_refs_close_shown(w.app));
    gtk_notebook_set_current_page(nb, 3);
    settle(50);
    g_assert_true(code_refs_close_shown(w.app));
    g_assert_null(code_refs_search_page(w.app));
    g_assert_cmpint(gtk_notebook_get_n_pages(nb), ==, 4);
    /* Workspaces: set aside, back, dropped */
    w.app->num_workspaces = 2;
    w.app->current_ws = 0;
    code_refs_workspace_hidden(w.app, &w.app->workspaces[0]);
    g_assert_null(code_refs_page(w.app));
    g_assert_true(w.app->workspaces[0].refs_page == refs);
    code_refs_workspace_shown(w.app, &w.app->workspaces[0]);
    g_assert_true(code_refs_page(w.app) == refs);
    g_assert_cmpint(gtk_notebook_page_num(nb, refs), ==, 2);
    /* The tab label's menu closes it */
    g_string_truncate(log_, 0);
    code_refs_close(w.app, FALSE);
    g_assert_null(code_refs_page(w.app));
    g_assert_cmpint(gtk_notebook_get_n_pages(nb), ==, 3);
    code_refs_open(w.app, FALSE);
    code_refs_workspace_removed(w.app, &w.app->workspaces[0]);
    g_assert_null(code_refs_page(w.app));
    g_assert_cmpint(gtk_notebook_get_n_pages(nb), ==, 3);
    world_free(&w);
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/code_refs/server", test_server);
    g_test_add_func("/code_refs/index", test_index);
    g_test_add_func("/code_refs/search", test_search);
    g_test_add_func("/code_refs/pages", test_pages);
    return g_test_run();
}
