/* Unit tests of code_workspace_symbols
 * (rust/lookin/src/code/code_workspace_symbols.rs), on a small project in a
 * temporary folder, with the language server faked
 * (code_intel_workspace_symbols wrapped) and the real editor_open_at (the
 * file opened in a tab, the cursor there): without a server the index lists the project's symbols
 * matching the query, Enter jumps to the selected one and closes; with a
 * server its symbols are listed (detail and container, the server named in
 * the note), the kind drop-down counts and filters them; a server that
 * fails leaves the search to the index; Escape closes. Needs a display:
 * skipped without one. */
#include "code/code_workspace_symbols.h"
#include "editor/editor.h"
#include "code/code_intel.h"
#include "code/lsp_protocol.h"
#include "widgets/dialog.h"
#include "display_test.h"

#include <glib/gstdio.h>
#include <string.h>

static gint server_mode; /* 0 none, 1 symbols, 2 failure */

gint64 __wrap_code_intel_workspace_symbols(AppData* app, EditorTab* tab, const gchar* query,
                                           CodeIntelSymbolsFunc func, gpointer data);
gint64 __wrap_code_intel_workspace_symbols(AppData* app, EditorTab* tab, const gchar* query,
                                           CodeIntelSymbolsFunc func, gpointer data) {
    (void)query;
    if (server_mode == 0) return 0;
    GPtrArray* syms = NULL;
    if (server_mode == 1) {
        syms = g_ptr_array_new_with_free_func((GDestroyNotify)lsp_symbol_free);
        static const struct { const gchar* name; const gchar* detail; const gchar* container; CodeSymbolKind kind; } S[] = {
            {"run", "void ()", "Tool", CODE_SYM_METHOD},
            {"Tool", NULL, NULL, CODE_SYM_CLASS},
            {"helper", "int (int)", NULL, CODE_SYM_FUNCTION},
            {"LIMIT", NULL, NULL, CODE_SYM_CONSTANT},
        };
        for (guint i = 0; i < G_N_ELEMENTS(S); i++) {
            LspSymbol* s = g_new0(LspSymbol, 1);
            s->name = g_strdup(S[i].name);
            s->detail = g_strdup(S[i].detail);
            s->container = g_strdup(S[i].container);
            s->path = g_strdup("/srv/tool.py");
            s->kind = S[i].kind;
            s->line = (gint)i * 10;
            s->column = 4;
            g_ptr_array_add(syms, s);
        }
    }
    func(app, tab, syms, data);
    if (syms != NULL) g_ptr_array_unref(syms);
    return 7;
}

/* No language server for the files opened */
void __wrap_code_intel_attach(AppData* app, EditorTab* tab);
void __wrap_code_intel_attach(AppData* app, EditorTab* tab) {
    (void)app;
    (void)tab;
}
void __wrap_code_intel_detach(AppData* app, EditorTab* tab);
void __wrap_code_intel_detach(AppData* app, EditorTab* tab) {
    (void)app;
    (void)tab;
}

gchar* __wrap_code_intel_server_label(AppData* app, EditorTab* tab);
gchar* __wrap_code_intel_server_label(AppData* app, EditorTab* tab) {
    (void)app;
    (void)tab;
    return g_strdup("pyright");
}

/* The real code_nav_jump() opens the destination with editor_open_at():
 * recorded with the name of the (only) tab, which stays the current one */
/* The file opened by editor_open_at, in a tab of its own: "name
 * line:index", or "" */
static gchar* jumped(AppData* app, const gchar* path) {
    EditorTab* tab = editor_find_tab(app, path);
    if (tab == NULL) return g_strdup("");
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_mark(tab->buffer, &it, gtk_text_buffer_get_insert(tab->buffer));
    return g_strdup_printf("%s %d:%d", tab->name, gtk_text_iter_get_line(&it), gtk_text_iter_get_line_index(&it));
}

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

static GtkWidget* find_type(GtkWidget* root, GType type) {
    if (root == NULL) return NULL;
    if (G_TYPE_CHECK_INSTANCE_TYPE(root, type)) return root;
    if (GTK_IS_DROP_DOWN(root)) return NULL; /* not the rows of its popover */
    for (GtkWidget* c = gtk_widget_get_first_child(root); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* found = find_type(c, type);
        if (found != NULL) return found;
    }
    return NULL;
}

/* The label of d whose text starts with prefix, or NULL */
static const gchar* label_with(GtkWidget* root, const gchar* prefix) {
    if (root == NULL) return NULL;
    if (GTK_IS_LABEL(root) && g_str_has_prefix(gtk_label_get_text(GTK_LABEL(root)), prefix)) {
        return gtk_label_get_text(GTK_LABEL(root));
    }
    if (GTK_IS_DROP_DOWN(root)) return NULL;
    for (GtkWidget* c = gtk_widget_get_first_child(root); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        const gchar* found = label_with(c, prefix);
        if (found != NULL) return found;
    }
    return NULL;
}

typedef struct {
    AppData* app;
    EditorTab* tab;
    GtkWidget* win;
} World;

static gchar* project;

static void make_project(void) {
    project = g_dir_make_tmp("ws-test-XXXXXX", NULL);
    gchar* git = g_build_filename(project, ".git", NULL);
    g_mkdir(git, 0755);
    g_free(git);
    gchar* p = g_build_filename(project, "main.c", NULL);
    g_file_set_contents(p, "int main(void) {\n    return 0;\n}\n", -1, NULL);
    g_free(p);
    p = g_build_filename(project, "node.c", NULL);
    g_file_set_contents(p, "struct node { int v; };\nvoid node_free(struct node* n) {\n}\nint node_count(void) {\n"
                           "    return 0;\n}\n", -1, NULL);
    g_free(p);
}

static World world_new(const gchar* file) {
    World w;
    w.app = g_new0(AppData, 1);
    w.app->base_dir = g_strdup(project);
    w.tab = g_new0(EditorTab, 1);
    w.tab->path = g_build_filename(project, file, NULL);
    w.tab->name = g_strdup(file);
    w.tab->buffer = gtk_text_buffer_new(NULL);
    w.app->editors = g_list_append(NULL, w.tab);
    w.win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(w.win), 900, 700);
    /* The preview notebook: where editor_open_at opens a file */
    w.app->notebook = gtk_notebook_new();
    gtk_notebook_append_page(GTK_NOTEBOOK(w.app->notebook), gtk_label_new("preview"), NULL);
    gtk_window_set_child(GTK_WINDOW(w.win), app_dialog_window_overlay_new(w.app->notebook));
    w.app->window = GTK_WINDOW(w.win);
    gtk_window_present(GTK_WINDOW(w.win));
    return w;
}

static void world_free(World* w) {
    app_dialog_dismiss_top(GTK_WINDOW(w->win));
    spin(20);
    /* The tabs editor_open_at opened */
    w->app->editors = g_list_remove(w->app->editors, w->tab);
    editor_free_tabs(w->app, w->app->editors, TRUE);
    w->app->editors = g_list_append(NULL, w->tab);
    gtk_window_destroy(GTK_WINDOW(w->win));
    spin(20);
    g_list_free(w->app->editors);
    g_object_unref(w->tab->buffer);
    g_free(w->tab->path);
    g_free(w->tab->name);
    g_free(w->tab);
    g_free(w->app->base_dir);
    g_free(w->app);
}

static GtkWidget* dialog_of(World* w) {
    return find_type(gtk_window_get_child(GTK_WINDOW(w->win)), APP_TYPE_DIALOG);
}

/* Until the search answered */
static void wait_search(World* w) {
    for (gint i = 0; i < 500 && label_with(dialog_of(w), "Searching") != NULL; i++) spin(10);
    spin(30);
}

static GtkSingleSelection* selection_of(GtkWidget* d) {
    return GTK_SINGLE_SELECTION(gtk_list_view_get_model(GTK_LIST_VIEW(find_type(d, GTK_TYPE_LIST_VIEW))));
}

static void query(World* w, const gchar* text) {
    gtk_editable_set_text(GTK_EDITABLE(find_type(dialog_of(w), GTK_TYPE_SEARCH_ENTRY)), text);
    spin(450); /* the entry's search delay (150 ms) and the debounce (120 ms) */
    wait_search(w);
}

static gboolean key(GtkWidget* entry, guint keyval, GdkModifierType mods) {
    GListModel* list = gtk_widget_observe_controllers(entry);
    gboolean handled = FALSE;
    for (guint i = 0; i < g_list_model_get_n_items(list); i++) {
        GtkEventController* c = g_list_model_get_item(list, i);
        if (GTK_IS_EVENT_CONTROLLER_KEY(c) && gtk_event_controller_get_propagation_phase(c) == GTK_PHASE_CAPTURE) {
            g_signal_emit_by_name(c, "key-pressed", keyval, 0, mods, &handled);
            g_object_unref(c);
            break;
        }
        g_object_unref(c);
    }
    g_object_unref(list);
    return handled;
}

static void test_index(void) {
    if (no_display()) return;
    server_mode = 0;
    World w = world_new("main.c");
    code_workspace_symbols_show(w.app, w.tab, NULL);
    GtkWidget* d = dialog_of(&w);
    g_assert_nonnull(d);
    wait_search(&w);
    query(&w, "NODE_");
    GtkSingleSelection* sel = selection_of(d);
    g_assert_cmpuint(g_list_model_get_n_items(G_LIST_MODEL(sel)), ==, 2);
    g_assert_nonnull(label_with(d, "2 symbols"));
    g_assert_nonnull(strstr(label_with(d, "2 symbols"), "built-in index"));
    g_assert_cmpuint(gtk_single_selection_get_selected(sel), ==, 0);
    /* Down: the second; Enter jumps there and closes */
    GtkWidget* entry = find_type(d, GTK_TYPE_SEARCH_ENTRY);
    g_assert_true(key(entry, GDK_KEY_Down, 0));
    g_assert_cmpuint(gtk_single_selection_get_selected(sel), ==, 1);
    g_signal_emit_by_name(entry, "activate");
    spin(30);
    g_assert_null(dialog_of(&w));
    gchar* path = g_build_filename(project, "node.c", NULL);
    gchar* at = jumped(w.app, path);
    g_assert_cmpstr(at, ==, "node.c 1:5"); /* node_free */
    g_free(at);
    g_free(path);
    world_free(&w);
}

static void test_server(void) {
    if (no_display()) return;
    server_mode = 1;
    World w = world_new("main.c");
    code_workspace_symbols_show(w.app, w.tab, NULL);
    GtkWidget* d = dialog_of(&w);
    g_assert_nonnull(d);
    wait_search(&w);
    GtkSingleSelection* sel = selection_of(d);
    g_assert_cmpuint(g_list_model_get_n_items(G_LIST_MODEL(sel)), ==, 4);
    g_assert_nonnull(label_with(d, "4 symbols (pyright)"));
    g_assert_nonnull(label_with(d, "run  method · void () · in Tool"));
    /* The kind drop-down counts the server's symbols; Methods only */
    GtkDropDown* drop = GTK_DROP_DOWN(find_type(d, GTK_TYPE_DROP_DOWN));
    GListModel* rows = gtk_drop_down_get_model(drop);
    g_assert_cmpstr(gtk_string_list_get_string(GTK_STRING_LIST(rows), 0), ==, "All kinds (4)");
    g_assert_cmpstr(gtk_string_list_get_string(GTK_STRING_LIST(rows), 2), ==, "Methods (1)");
    gtk_drop_down_set_selected(drop, 2);
    wait_search(&w);
    g_assert_cmpuint(g_list_model_get_n_items(G_LIST_MODEL(sel)), ==, 1);
    gtk_drop_down_set_selected(drop, 0);
    wait_search(&w);
    /* Activating a row jumps to the server's place */
    g_signal_emit_by_name(find_type(d, GTK_TYPE_LIST_VIEW), "activate", 2);
    spin(30);
    /* (a file missing here: nothing opened) */
    gchar* at = jumped(w.app, "/srv/tool.py");
    g_assert_cmpstr(at, ==, "");
    g_free(at);
    g_assert_cmpuint(g_list_length(w.app->editors), ==, 1);
    world_free(&w);
}

static void test_server_failure(void) {
    if (no_display()) return;
    server_mode = 2;
    World w = world_new("node.c");
    code_workspace_symbols_show(w.app, w.tab, NULL);
    GtkWidget* d = dialog_of(&w);
    wait_search(&w);
    query(&w, "main");
    g_assert_cmpuint(g_list_model_get_n_items(G_LIST_MODEL(selection_of(d))), ==, 1);
    /* Escape closes without a jump */
    g_assert_true(key(find_type(d, GTK_TYPE_SEARCH_ENTRY), GDK_KEY_Escape, 0));
    spin(30);
    g_assert_null(dialog_of(&w));
    g_assert_cmpuint(g_list_length(w.app->editors), ==, 1);
    world_free(&w);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    make_project();
    g_test_add_func("/code_workspace_symbols/index", test_index);
    g_test_add_func("/code_workspace_symbols/server", test_server);
    g_test_add_func("/code_workspace_symbols/server_failure", test_server_failure);
    gint rc = g_test_run();
    static const gchar* const FILES[] = {"main.c", "node.c", ".git"};
    for (guint i = 0; i < G_N_ELEMENTS(FILES); i++) {
        gchar* p = g_build_filename(project, FILES[i], NULL);
        g_remove(p);
        g_free(p);
    }
    g_rmdir(project);
    return rc;
}
