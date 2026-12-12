/* Unit tests of code_problems (rust/lookin/src/code/code_problems.rs),
 * on the real diagnostics (code_diag) and editor_open_at (the cursor put
 * in the open tab of the file; the real editor notebooks and Git tab):
 * the Problems tab, movable with
 * its layout key, goes after the Git and
 * References tabs, lists the workspace's files (a header per file, its
 * count, then its rows), sums them up, filters by severity and text,
 * opens a row; a workspace hidden keeps its tab aside and gets it back;
 * stepping moves the cursor and says the problem; close and close_shown
 * (also from an editor notebook, which then goes).
 * Needs a display: skipped without one. */
#include "code/code_problems.h"
#include "code/code_diag.h"
#include "editor/editor.h"
#include "git/git_tab.h"
#include "display_test.h"

#include <string.h>

static GString* log_;
static GtkWidget* git_page;

static void on_message(EditorTab* tab, const gchar* message) {
    (void)tab;
    g_string_append_printf(log_, "message %s;", message);
}

static LspDiagnostic* diag(gint line, gint col, LspSeverity sev, const gchar* message, const gchar* source) {
    LspDiagnostic* d = g_new0(LspDiagnostic, 1);
    d->line = d->end_line = line;
    d->column = col;
    d->end_column = col + 1;
    d->severity = sev;
    d->message = g_strdup(message);
    d->source = g_strdup(source);
    return d;
}

/* The text of the labels under w, '|' between them */
static void labels(GString* s, GtkWidget* w) {
    if (GTK_IS_LABEL(w) && gtk_widget_get_visible(w)) {
        g_string_append_printf(s, "%s|", gtk_label_get_text(GTK_LABEL(w)));
    }
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) labels(s, c);
}

static GtkWidget* find_type(GtkWidget* root, GType type) {
    if (G_TYPE_CHECK_INSTANCE_TYPE(root, type)) return root;
    for (GtkWidget* c = gtk_widget_get_first_child(root); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = find_type(c, type);
        if (f != NULL) return f;
    }
    return NULL;
}

static void settle(void) {
    gint64 end = g_get_monotonic_time() + 150 * 1000;
    while (g_get_monotonic_time() < end) g_main_context_iteration(NULL, FALSE);
}

static gchar* page_text(AppData* app) {
    GString* s = g_string_new(NULL);
    labels(s, app->problems_page);
    return g_string_free(s, FALSE);
}

#define ASSERT_PAGE(app, expected)                                                                                     \
    do {                                                                                                               \
        settle();                                                                                                      \
        gchar* t_ = page_text(app);                                                                                    \
        g_assert_cmpstr(t_, ==, expected);                                                                             \
        g_free(t_);                                                                                                    \
    } while (0)

/* The notebook holding child as a page, or NULL */
static GtkNotebook* page_notebook(GtkWidget* child) {
    GtkWidget* parent = gtk_widget_get_parent(child);
    GtkWidget* nb = parent != NULL ? gtk_widget_get_ancestor(parent, GTK_TYPE_NOTEBOOK) : NULL;
    return nb != NULL && gtk_notebook_page_num(GTK_NOTEBOOK(nb), child) >= 0 ? GTK_NOTEBOOK(nb) : NULL;
}

static void test_page(void) {
    if (no_display()) return;
    log_ = g_string_new(NULL);
    AppData* app = g_new0(AppData, 1);
    app->base_dir = g_strdup("/p");
    EditorTab* tab = g_new0(EditorTab, 1);
    tab->path = g_strdup("/q/open.c");
    tab->buffer = gtk_text_buffer_new(NULL);
    gtk_text_buffer_set_text(tab->buffer, "int x;\nint y\nint z\n", -1);
    tab->view = gtk_text_view_new_with_buffer(tab->buffer);
    app->editors = g_list_append(NULL, tab);
    app->notebook = gtk_notebook_new();
    gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), gtk_label_new("preview"), NULL);
    git_tab_init(app); /* the real Git tab, second */
    git_page = git_tab_page(app);
    gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), gtk_label_new("other"), NULL);
    app->viewer_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_box_append(GTK_BOX(app->viewer_box), app->notebook);
    gtk_widget_set_visible(app->viewer_box, FALSE);
    GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    gtk_box_append(GTK_BOX(box), tab->view);
    gtk_box_append(GTK_BOX(box), app->viewer_box);
    GtkWidget* win = display_test_window(box);
    app->window = GTK_WINDOW(win);

    GPtrArray* d = g_ptr_array_new_with_free_func((GDestroyNotify)lsp_diagnostic_free);
    g_ptr_array_add(d, diag(1, 5, LSP_SEVERITY_ERROR, "expected ';'\r\nhere", "clang"));
    g_ptr_array_add(d, diag(0, 4, LSP_SEVERITY_WARNING, "unused x", NULL));
    code_diag_store(app, "/q/open.c", NULL, d); /* open in the workspace */
    d = g_ptr_array_new_with_free_func((GDestroyNotify)lsp_diagnostic_free);
    g_ptr_array_add(d, diag(2, 0, LSP_SEVERITY_INFO, "note", ""));
    code_diag_store(app, "/p/sub/b.py", NULL, d); /* under the folder */
    d = g_ptr_array_new_with_free_func((GDestroyNotify)lsp_diagnostic_free);
    g_ptr_array_add(d, diag(0, 0, LSP_SEVERITY_ERROR, "elsewhere", NULL));
    code_diag_store(app, "/z/far.c", NULL, d); /* neither */

    code_problems_show(app, tab);
    g_assert_nonnull(app->problems_page);
    g_assert_true(gtk_widget_get_visible(app->viewer_box));
    GtkNotebook* nb = GTK_NOTEBOOK(app->notebook);
    g_assert_cmpint(gtk_notebook_page_num(nb, app->problems_page), ==, 2); /* after Git */
    g_assert_cmpint(gtk_notebook_get_current_page(nb), ==, 2);
    g_assert_cmpstr(log_->str, ==, "");
    g_assert_cmpstr(editor_page_layout_key(app->problems_page), ==, "problems");
    g_assert_true(editor_page_is_movable(app->problems_page));
    ASSERT_PAGE(app, "1 error · 1 warning · 1 info|Errors|Warnings|Info|Filter…|"
                     "sub/b.py  (1)|info  note   (3:1)|"
                     "open.c  (2)|warning  unused x   (1:5)|error  expected ';' here   [clang] (2:6)|");
    GtkWidget* list = find_type(app->problems_page, GTK_TYPE_LIST_VIEW);
    GtkSelectionModel* sel = gtk_list_view_get_model(GTK_LIST_VIEW(list));
    g_assert_cmpuint(gtk_single_selection_get_selected(GTK_SINGLE_SELECTION(sel)), ==, 1); /* the first row */

    /* Rows open their place (the open tab of the file: the cursor there);
     * headers nothing */
    g_string_truncate(log_, 0);
    g_signal_emit_by_name(list, "activate", 4);
    GtkTextIter at;
    gtk_text_buffer_get_iter_at_mark(tab->buffer, &at, gtk_text_buffer_get_insert(tab->buffer));
    g_assert_cmpint(gtk_text_iter_get_line(&at), ==, 1);
    g_assert_cmpint(gtk_text_iter_get_line_index(&at), ==, 5);
    g_assert_true(app->last_focused_editor == tab);
    gtk_text_buffer_get_start_iter(tab->buffer, &at);
    gtk_text_buffer_place_cursor(tab->buffer, &at);
    g_signal_emit_by_name(list, "activate", 0);
    gtk_text_buffer_get_iter_at_mark(tab->buffer, &at, gtk_text_buffer_get_insert(tab->buffer));
    g_assert_cmpint(gtk_text_iter_get_offset(&at), ==, 0);
    g_assert_cmpstr(log_->str, ==, "");

    /* Filters: the warnings off, then a text */
    GtkWidget* warn = gtk_widget_get_next_sibling(find_type(app->problems_page, GTK_TYPE_TOGGLE_BUTTON));
    gtk_toggle_button_set_active(GTK_TOGGLE_BUTTON(warn), FALSE);
    ASSERT_PAGE(app, "1 error · 1 warning · 1 info|Errors|Warnings|Info|Filter…|"
                     "sub/b.py  (1)|info  note   (3:1)|open.c  (1)|error  expected ';' here   [clang] (2:6)|");
    GtkWidget* entry = find_type(app->problems_page, GTK_TYPE_SEARCH_ENTRY);
    gtk_editable_set_text(GTK_EDITABLE(entry), "CLANG");
    g_signal_emit_by_name(entry, "search-changed");
    ASSERT_PAGE(app, "1 error · 1 warning · 1 info|Errors|Warnings|Info|Filter…|"
                     "open.c  (1)|error  expected ';' here   [clang] (2:6)|");
    gtk_editable_set_text(GTK_EDITABLE(entry), "");
    g_signal_emit_by_name(entry, "search-changed");
    gtk_toggle_button_set_active(GTK_TOGGLE_BUTTON(warn), TRUE);

    /* Another folder: what is under it */
    g_free(app->base_dir);
    app->base_dir = g_strdup("/z");
    code_problems_folder_changed(app);
    ASSERT_PAGE(app, "2 errors · 1 warning|Errors|Warnings|Info|Filter…|"
                     "open.c  (2)|warning  unused x   (1:5)|error  expected ';' here   [clang] (2:6)|"
                     "far.c  (1)|error  elsewhere   (1:1)|"); /* by full path */

    /* Stepping: forward from the start of the tab, wrapping; nothing in a clean file */
    g_string_truncate(log_, 0);
    g_assert_true(code_problems_step(app, tab, TRUE, on_message));
    g_assert_true(code_problems_step(app, tab, TRUE, on_message));
    g_assert_true(code_problems_step(app, tab, TRUE, on_message));
    g_assert_cmpstr(log_->str, ==,
                    "message [warning] unused x (1:5);message [error] expected ';' here (2:6);"
                    "message [warning] unused x (1:5);");
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_mark(tab->buffer, &it, gtk_text_buffer_get_insert(tab->buffer));
    g_assert_cmpint(gtk_text_iter_get_offset(&it), ==, 4);
    g_assert_true(code_problems_step(app, tab, FALSE, NULL));
    gtk_text_buffer_get_iter_at_mark(tab->buffer, &it, gtk_text_buffer_get_insert(tab->buffer));
    g_assert_cmpint(gtk_text_iter_get_offset(&it), ==, 12);
    code_diag_forget(app, "/q/open.c");
    g_string_truncate(log_, 0);
    g_assert_false(code_problems_step(app, tab, TRUE, on_message));
    g_assert_cmpstr(log_->str, ==, "message No diagnostics in this file;");
    code_problems_refresh(app);
    ASSERT_PAGE(app, "1 error · 0 warnings|Errors|Warnings|Info|Filter…|far.c  (1)|error  elsewhere   (1:1)|");
    code_diag_forget(app, "/z/far.c");
    code_problems_refresh(app);
    ASSERT_PAGE(app, "No problems detected in this workspace's files|Errors|Warnings|Info|Filter…|");

    /* A workspace hidden keeps the tab aside, shown puts it back */
    app->num_workspaces = 2;
    app->current_ws = 0;
    GtkWidget* page = app->problems_page;
    code_problems_workspace_hidden(app, &app->workspaces[0]);
    g_assert_null(app->problems_page);
    g_assert_true(app->workspaces[0].problems_page == page);
    g_assert_cmpint(gtk_notebook_page_num(nb, page), ==, -1);
    code_problems_workspace_shown(app, &app->workspaces[0]);
    g_assert_true(app->problems_page == page);
    g_assert_null(app->workspaces[0].problems_page);
    g_assert_cmpint(gtk_notebook_page_num(nb, page), ==, 2);

    /* Close it when it is the current page; not when another one is */
    gtk_notebook_set_current_page(nb, 0);
    settle();
    g_assert_false(code_problems_close_shown(app));
    gtk_notebook_set_current_page(nb, gtk_notebook_page_num(nb, page));
    settle();
    g_assert_true(code_problems_close_shown(app));
    g_assert_null(app->problems_page);
    g_assert_cmpint(gtk_notebook_get_n_pages(nb), ==, 3);
    g_assert_false(code_problems_close_shown(app));

    /* Opened without being shown; closed; removed with its workspace */
    g_assert_nonnull(code_problems_open(app));
    gtk_notebook_set_current_page(nb, 0);
    code_problems_close(app);
    g_assert_null(app->problems_page);
    code_problems_open(app);
    code_problems_workspace_removed(app, &app->workspaces[0]);
    g_assert_null(app->problems_page);
    g_assert_cmpint(gtk_notebook_get_n_pages(nb), ==, 3);

    /* In an editor notebook (the real editor_remove_page): closed, the
     * notebook left empty goes and the editor panel hides */
    app->editor_box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    gtk_box_append(GTK_BOX(box), app->editor_box);
    GtkWidget* enb = gtk_notebook_new();
    gtk_box_append(GTK_BOX(app->editor_box), enb);
    page = code_problems_open(app);
    editor_move_page_to(app, page, GTK_NOTEBOOK(enb), -1);
    g_assert_true(page_notebook(page) == GTK_NOTEBOOK(enb));
    g_assert_cmpint(gtk_notebook_get_n_pages(nb), ==, 3);
    code_problems_close(app);
    g_assert_null(app->problems_page);
    g_assert_null(gtk_widget_get_first_child(app->editor_box));
    g_assert_false(gtk_widget_get_visible(app->editor_box));
    g_assert_cmpint(gtk_notebook_get_n_pages(nb), ==, 3);

    gtk_window_destroy(GTK_WINDOW(win));
    code_diag_shutdown(app);
    g_string_free(log_, TRUE);
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/code_problems/page", test_page);
    return g_test_run();
}
