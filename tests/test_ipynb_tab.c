/* Unit tests of ipynb_tab (rust/lookin/src/jupyter/ipynb_tab.rs and
 * ipynb_tab_cells.rs): notebook tabs in a window made by hand (an AppData
 * with the preview notebook and an editor panel, hidden while empty; the
 * real editor notebooks place the pages). Opening (not a notebook, not JSON, empty, the same
 * file again, a name given), the cells built (prompts, Markdown rendered,
 * the cell with the focus), shown again after a run, rendered or edited,
 * typed in, inserted; the tab's keys (Alt+Enter, Alt+Delete, Ctrl+Down,
 * Ctrl+K Ctrl+O); new notebooks named as Jupyter does; the workspaces;
 * the tagbars; saving and closing. Needs a display: skipped without one. */
#include "display_test.h"
#include "ipynb_test_tab.h"
#include "editor/editor.h"
#include "jupyter/ipynb_tab.h"
#include "widgets/dialog.h"

#include <glib/gstdio.h>

static AppData* app;
static GtkWidget* win;
static gchar* folder;

/* The notebook holding child as a page, or NULL */
static GtkNotebook* page_notebook(GtkWidget* child) {
    GtkWidget* parent = gtk_widget_get_parent(child);
    GtkWidget* nb = parent != NULL ? gtk_widget_get_ancestor(parent, GTK_TYPE_NOTEBOOK) : NULL;
    return nb != NULL && gtk_notebook_page_num(GTK_NOTEBOOK(nb), child) >= 0 ? GTK_NOTEBOOK(nb) : NULL;
}

/* t's page is the current, movable page of nb (the real editor notebooks) */
static void assert_page_in(IpynbTab* t, GtkNotebook* nb) {
    g_assert_nonnull(nb);
    g_assert_true(page_notebook(t->root) == nb);
    g_assert_cmpint(gtk_notebook_get_current_page(nb), ==, gtk_notebook_page_num(nb, t->root));
    g_assert_true(editor_page_is_movable(t->root));
}

static void assert_calls(const gchar* expected) {
    gchar* calls = ipynb_test_take_calls();
    g_assert_cmpstr(calls, ==, expected);
    g_free(calls);
}

static gchar* file_in(const gchar* name) {
    return g_build_filename(folder, name, NULL);
}

static void write_file(const gchar* name, const gchar* text) {
    gchar* path = file_in(name);
    g_assert_true(g_file_set_contents(path, text, -1, NULL));
    g_free(path);
}

static void setup(void) {
    g_setenv("LANGUAGE", "C", TRUE);
    folder = g_dir_make_tmp("test-ipynb-tab-XXXXXX", NULL);
    g_assert_nonnull(folder);
    write_file("doc.ipynb", IPYNB_TEST_DOC);
    write_file("bad.ipynb", "{not json");
    write_file("empty.ipynb", " \n");
    write_file("text.txt", "text");
    write_file("notebook.json", IPYNB_TEST_DOC);
    app = g_new0(AppData, 1);
    app->base_dir = g_strdup(folder);
    app->editor_tagbar_width = 180;
    app->num_workspaces = 2;
    win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(win), 800, 600);
    app->window = GTK_WINDOW(win);
    app->notebook = gtk_notebook_new();
    /* (its tabs left empty warn under Xvfb: GtkGizmo's min height -3) */
    gtk_notebook_set_show_tabs(GTK_NOTEBOOK(app->notebook), FALSE);
    app->editor_box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    gtk_widget_set_visible(app->editor_box, FALSE);
    GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    gtk_box_append(GTK_BOX(box), app->notebook);
    gtk_box_append(GTK_BOX(box), app->editor_box);
    gtk_window_set_child(GTK_WINDOW(win), app_dialog_window_overlay_new(box));
    gtk_window_present(GTK_WINDOW(win));
    ipynb_test_spin(30);
}

static void remove_folder(const gchar* path) {
    GDir* d = g_dir_open(path, 0, NULL);
    const gchar* name;
    while (d != NULL && (name = g_dir_read_name(d)) != NULL) {
        gchar* sub = g_build_filename(path, name, NULL);
        g_remove(sub);
        g_free(sub);
    }
    if (d != NULL) g_dir_close(d);
    g_rmdir(path);
}

static void teardown(void) {
    gtk_window_destroy(GTK_WINDOW(win));
    ipynb_test_spin(30);
    g_free(ipynb_test_take_calls());
    remove_folder(folder);
    g_clear_pointer(&folder, g_free);
    /* app kept: a timer may still hold it */
}

static IpynbTab* open_file(const gchar* name, const gchar* given, gboolean dedicated, gboolean expect) {
    gchar* path = file_in(name);
    g_assert_cmpint(ipynb_tab_open(app, given, path, dedicated), ==, expect);
    IpynbTab* t = ipynb_tab_find(app, path);
    g_free(path);
    ipynb_test_spin(50);
    return t;
}

static const gchar* label_of(GtkWidget* view, const gchar* key) {
    GtkWidget* label = g_object_get_data(G_OBJECT(view), key);
    g_assert_nonnull(label);
    return gtk_label_get_text(GTK_LABEL(label));
}

static GtkWidget* view_of(IpynbTab* t, guint i) {
    return g_ptr_array_index(t->views, i);
}

static GtkWidget* rendered_of(IpynbTab* t, guint i) {
    return g_object_get_data(G_OBJECT(view_of(t, i)), "lookin-ipynb-rendered");
}

static gboolean send_key(GtkWidget* w, gboolean capture, guint keyval, GdkModifierType mods) {
    GListModel* list = gtk_widget_observe_controllers(w);
    GtkEventController* ctrl = NULL;
    for (guint i = 0; ctrl == NULL && i < g_list_model_get_n_items(list); i++) {
        GtkEventController* c = g_list_model_get_item(list, i);
        if (GTK_IS_EVENT_CONTROLLER_KEY(c) && (gtk_event_controller_get_propagation_phase(c) == GTK_PHASE_CAPTURE) == capture) {
            ctrl = c;
        }
        g_object_unref(c);
    }
    g_object_unref(list);
    g_assert_nonnull(ctrl);
    gboolean taken = FALSE;
    g_signal_emit_by_name(ctrl, "key-pressed", keyval, 0, mods, &taken);
    return taken;
}

static void test_open(void) {
    if (no_display()) return;
    setup();
    /* Not a notebook (even holding one), not JSON: edited as text */
    open_file("text.txt", NULL, FALSE, FALSE);
    open_file("notebook.json", NULL, FALSE, FALSE);
    open_file("bad.ipynb", NULL, FALSE, FALSE);
    gchar* missing = file_in("missing.ipynb");
    g_assert_false(ipynb_tab_open(app, NULL, missing, FALSE));
    g_free(missing);
    assert_calls("");
    g_assert_cmpint(gtk_notebook_get_n_pages(GTK_NOTEBOOK(app->notebook)), ==, 0);
    /* A notebook: its cells, in a page like a file's */
    IpynbTab* t = open_file("doc.ipynb", NULL, FALSE, TRUE);
    g_assert_nonnull(t);
    assert_calls("");
    assert_page_in(t, GTK_NOTEBOOK(app->notebook)); /* the editor panel is hidden */
    g_assert_true(ipynb_tab_of(gtk_notebook_get_nth_page(GTK_NOTEBOOK(app->notebook), 0)) == t);
    g_assert_cmpuint(t->views->len, ==, 4);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(t->status)), ==, "Saved");
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(t->info)), ==, "4 cells");
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(t->label_text)), ==, "doc.ipynb");
    gchar* path = file_in("doc.ipynb");
    g_assert_cmpstr(gtk_widget_get_tooltip_text(t->tab_label), ==, path);
    g_assert_cmpstr(t->path, ==, path);
    g_assert_cmpstr(t->dir, ==, folder);
    g_assert_cmpstr(label_of(view_of(t, 1), "lookin-ipynb-prompt"), ==, "In [3]:");
    g_assert_cmpstr(label_of(view_of(t, 3), "lookin-ipynb-prompt"), ==, "In [ ]:");
    g_assert_null(g_object_get_data(G_OBJECT(view_of(t, 0)), "lookin-ipynb-prompt"));
    /* Markdown rendered, its source hidden; the first cell current */
    g_assert_true(gtk_widget_get_visible(rendered_of(t, 0)));
    g_assert_false(gtk_widget_get_visible(view_of(t, 0)));
    g_assert_null(rendered_of(t, 1));
    g_assert_cmpuint(t->current, ==, 0);
    g_assert_true(gtk_widget_has_css_class(gtk_widget_get_parent(view_of(t, 0)), "ipynb-current"));
    g_assert_false(gtk_widget_has_css_class(gtk_widget_get_parent(view_of(t, 1)), "ipynb-current"));
    /* Opened again: the same tab */
    g_assert_true(ipynb_tab_open(app, NULL, path, TRUE));
    ipynb_test_spin(20);
    assert_calls("");
    g_assert_cmpint(gtk_notebook_get_n_pages(GTK_NOTEBOOK(app->notebook)), ==, 1);
    g_free(path);
    /* A blank file: a new notebook; the name given, a page of its own */
    IpynbTab* e = open_file("empty.ipynb", "Given.ipynb", TRUE, TRUE);
    g_assert_nonnull(e);
    assert_calls("");
    assert_page_in(e, GTK_NOTEBOOK(app->editor_notebook)); /* in the editor panel, then shown */
    g_assert_true(gtk_widget_get_parent(app->editor_notebook) == app->editor_box);
    g_assert_true(gtk_widget_get_visible(app->editor_box));
    g_assert_true(app->editor_dedicated);
    g_assert_cmpuint(e->views->len, ==, 1); /* one empty code cell */
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(e->info)), ==, "1 cell");
    g_assert_cmpint(gtk_notebook_get_n_pages(GTK_NOTEBOOK(app->notebook)), ==, 1);
    /* Another one like a file: now the editor panel shows, there */
    write_file("empty2.ipynb", "");
    IpynbTab* e2 = open_file("empty2.ipynb", NULL, FALSE, TRUE);
    assert_page_in(e2, GTK_NOTEBOOK(app->editor_notebook));
    g_assert_cmpint(gtk_notebook_get_n_pages(GTK_NOTEBOOK(app->editor_notebook)), ==, 2);
    g_assert_cmpuint(app->ipynb_pages->len, ==, 3);
    teardown();
}

static void test_cells(void) {
    if (no_display()) return;
    setup();
    IpynbTab* t = open_file("doc.ipynb", NULL, FALSE, TRUE);
    /* Shown again after a run: count, running */
    ipynb_doc_set_execution_count(t->doc, 3, 7);
    ipynb_tab_refresh_cell(t, 3);
    g_assert_cmpstr(label_of(view_of(t, 3), "lookin-ipynb-prompt"), ==, "In [7]:");
    g_hash_table_add(t->running, GUINT_TO_POINTER(ipynb_doc_cell_key(t->doc, 3)));
    ipynb_tab_refresh_cell(t, 3);
    g_assert_cmpstr(label_of(view_of(t, 3), "lookin-ipynb-prompt"), ==, "In [*]:");
    GtkWidget* time = g_object_get_data(G_OBJECT(view_of(t, 3)), "lookin-ipynb-time");
    g_assert_true(gtk_widget_get_visible(time));
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(time)), ==, "waiting");
    g_assert_true(gtk_widget_has_css_class(time, "ipynb-run-waiting"));
    g_hash_table_remove_all(t->running);
    ipynb_tab_refresh_time(t, 3);
    g_assert_false(gtk_widget_get_visible(time));
    g_assert_false(gtk_widget_has_css_class(time, "ipynb-run-waiting"));
    ipynb_tab_refresh_cell(t, 9); /* out of range: nothing */
    /* Enter on a rendered cell: its source, focused; rendered again */
    g_assert_true(send_key(rendered_of(t, 2), FALSE, GDK_KEY_Return, 0));
    g_assert_true(gtk_widget_get_visible(view_of(t, 2)));
    g_assert_false(gtk_widget_get_visible(rendered_of(t, 2)));
    g_assert_true(g_hash_table_contains(t->editing, GUINT_TO_POINTER(ipynb_doc_cell_key(t->doc, 2))));
    ipynb_test_spin(30);
    g_assert_true(gtk_widget_has_focus(view_of(t, 2)));
    g_assert_cmpuint(t->current, ==, 2);
    g_assert_false(send_key(rendered_of(t, 2), FALSE, GDK_KEY_a, 0));
    ipynb_tab_render_cell(t, 2);
    g_assert_false(gtk_widget_get_visible(view_of(t, 2)));
    g_assert_true(gtk_widget_get_visible(rendered_of(t, 2)));
    g_assert_cmpuint(g_hash_table_size(t->editing), ==, 0);
    /* Typing: the notebook changed */
    GtkTextBuffer* b = gtk_text_view_get_buffer(GTK_TEXT_VIEW(view_of(t, 3)));
    GtkTextIter start;
    gtk_text_buffer_get_start_iter(b, &start);
    gtk_text_buffer_insert(b, &start, "z = 3\n", -1);
    gchar* source = ipynb_doc_cell_source(t->doc, 3);
    g_assert_cmpstr(source, ==, "z = 3\nx = 1\ny = 2");
    g_free(source);
    g_assert_true(t->dirty);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(t->status)), ==, "Modified");
    /* A cell inserted: built again once idle, the new cell current */
    ipynb_tab_insert_cell(t, 1, IPYNB_CELL_MARKDOWN);
    g_assert_cmpuint(ipynb_doc_n_cells(t->doc), ==, 5);
    g_assert_cmpuint(t->rebuild_source, !=, 0);
    g_assert_cmpuint(t->views->len, ==, 4);
    ipynb_test_spin(60);
    g_assert_cmpuint(t->rebuild_source, ==, 0);
    g_assert_cmpuint(t->views->len, ==, 5);
    g_assert_cmpuint(t->current, ==, 1);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(t->info)), ==, "5 cells");
    /* An empty Markdown cell stays as its source */
    g_assert_true(gtk_widget_get_visible(view_of(t, 1)));
    g_assert_false(gtk_widget_get_visible(rendered_of(t, 1)));
    g_assert_true(gtk_widget_has_focus(view_of(t, 1)));
    /* focus_cell: past the last, the last */
    ipynb_tab_focus_cell(t, 99);
    ipynb_test_spin(30);
    g_assert_true(gtk_widget_has_focus(view_of(t, 4)));
    g_assert_cmpuint(t->current, ==, 4);
    teardown();
}

static void test_keys(void) {
    if (no_display()) return;
    setup();
    IpynbTab* t = open_file("doc.ipynb", NULL, FALSE, TRUE);
    ipynb_tab_focus_cell(t, 1);
    ipynb_test_spin(30);
    /* Alt+Enter: a code cell below */
    g_assert_true(send_key(t->root, TRUE, GDK_KEY_Return, GDK_ALT_MASK));
    ipynb_test_spin(60);
    g_assert_cmpuint(t->views->len, ==, 5);
    g_assert_cmpint(ipynb_doc_cell_type(t->doc, 2), ==, IPYNB_CELL_CODE);
    g_assert_cmpuint(t->current, ==, 2);
    /* Alt+Shift+Enter: above */
    g_assert_true(send_key(t->root, TRUE, GDK_KEY_KP_Enter, GDK_ALT_MASK | GDK_SHIFT_MASK));
    ipynb_test_spin(60);
    g_assert_cmpuint(t->views->len, ==, 6);
    g_assert_cmpuint(t->current, ==, 2);
    /* Alt+Delete: the cell goes */
    g_assert_true(send_key(t->root, TRUE, GDK_KEY_Delete, GDK_ALT_MASK));
    ipynb_test_spin(60);
    g_assert_cmpuint(t->views->len, ==, 5);
    /* Ctrl+Down: the next cell */
    ipynb_tab_focus_cell(t, 0);
    ipynb_test_spin(30);
    g_assert_true(send_key(t->root, TRUE, GDK_KEY_Down, GDK_CONTROL_MASK));
    ipynb_test_spin(30);
    g_assert_cmpuint(t->current, ==, 1);
    /* Ctrl+K Ctrl+O: the headings; Ctrl+K then another key: that key */
    g_assert_false(ipynb_tagbar_shown(t));
    g_assert_true(send_key(t->root, TRUE, GDK_KEY_k, GDK_CONTROL_MASK));
    g_assert_true(t->chord_k);
    g_assert_true(send_key(t->root, TRUE, GDK_KEY_O, GDK_CONTROL_MASK));
    g_assert_false(t->chord_k);
    g_assert_true(ipynb_tagbar_shown(t));
    g_assert_true(send_key(t->root, TRUE, GDK_KEY_K, GDK_CONTROL_MASK));
    g_assert_false(send_key(t->root, TRUE, GDK_KEY_x, 0));
    g_assert_false(t->chord_k);
    g_assert_true(ipynb_tagbar_shown(t));
    /* Other keys go on; a closed tab takes none */
    g_assert_false(send_key(t->root, TRUE, GDK_KEY_a, GDK_ALT_MASK));
    t->closed = TRUE;
    g_assert_false(send_key(t->root, TRUE, GDK_KEY_Return, GDK_ALT_MASK));
    t->closed = FALSE;
    teardown();
}

static void test_untitled(void) {
    if (no_display()) return;
    setup();
    GtkNotebook* nb = GTK_NOTEBOOK(app->notebook);
    ipynb_tab_new_untitled(app, nb);
    ipynb_tab_new_untitled(app, nb);
    write_file("Untitled2.ipynb", "");
    ipynb_tab_new_untitled(app, nb);
    ipynb_test_spin(30);
    assert_calls("");
    g_assert_cmpint(gtk_notebook_get_n_pages(nb), ==, 3);
    const gchar* names[] = {"Untitled.ipynb", "Untitled1.ipynb", "Untitled3.ipynb"};
    for (gint i = 0; i < 3; i++) {
        IpynbTab* u = ipynb_tab_of(gtk_notebook_get_nth_page(nb, i));
        g_assert_cmpstr(u->name, ==, names[i]);
        g_assert_true(editor_page_is_movable(u->root));
    }
    g_assert_cmpint(gtk_notebook_get_current_page(nb), ==, 2);
    g_assert_false(gtk_widget_get_visible(app->editor_box)); /* the preview notebook's: no panel */
    IpynbTab* t = ipynb_tab_of(gtk_notebook_get_nth_page(nb, 0));
    g_assert_null(t->path);
    g_assert_cmpstr(t->dir, ==, folder);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(t->status)), ==, "Not saved yet (Ctrl+S to choose a file)");
    g_assert_null(gtk_widget_get_tooltip_text(t->tab_label));
    g_assert_cmpuint(t->views->len, ==, 1);
    /* Workspaces: the tabs kept while another shows */
    ipynb_tab_workspace_hidden(app, &app->workspaces[0]);
    g_assert_cmpint(gtk_notebook_get_n_pages(nb), ==, 0);
    g_assert_cmpuint(app->workspaces[0].ipynb_pages->len, ==, 3);
    g_assert_true(ipynb_tab_of(g_ptr_array_index(app->workspaces[0].ipynb_pages, 0)) == t);
    ipynb_tab_workspace_shown(app, &app->workspaces[0]);
    g_assert_null(app->workspaces[0].ipynb_pages);
    g_assert_cmpint(gtk_notebook_get_n_pages(nb), ==, 3);
    g_assert_true(ipynb_tab_of(gtk_notebook_get_nth_page(nb, 0)) == t);
    /* The tagbars */
    ipynb_tab_set_tagbar_shown(app, TRUE);
    g_assert_true(ipynb_tagbar_shown(t));
    g_assert_nonnull(ipynb_tab_tagbar_list(t->root));
    g_assert_null(ipynb_tab_tagbar_list(app->notebook));
    ipynb_tab_set_tagbar_shown(app, FALSE);
    g_assert_false(ipynb_tagbar_shown(t));
    /* Closing the page shown (nothing to save) */
    gtk_notebook_set_current_page(nb, 1);
    ipynb_test_spin(30);
    IpynbTab* closed = ipynb_tab_of(gtk_notebook_get_nth_page(nb, 1));
    g_assert_true(ipynb_tab_close_shown(app));
    assert_calls("");
    g_assert_cmpint(gtk_notebook_get_n_pages(nb), ==, 2);
    g_assert_cmpstr(ipynb_tab_of(gtk_notebook_get_nth_page(nb, 0))->name, ==, "Untitled.ipynb");
    g_assert_cmpstr(ipynb_tab_of(gtk_notebook_get_nth_page(nb, 1))->name, ==, "Untitled3.ipynb");
    (void)closed;
    g_assert_cmpuint(app->ipynb_pages->len, ==, 2);
    /* A workspace removed: its tabs go */
    ipynb_tab_workspace_removed(app, &app->workspaces[0]);
    g_assert_cmpint(gtk_notebook_get_n_pages(nb), ==, 0);
    g_assert_null(app->workspaces[0].ipynb_pages);
    ipynb_test_spin(30);
    g_assert_cmpuint(app->ipynb_pages->len, ==, 0);
    g_assert_false(ipynb_tab_close_shown(app));
    teardown();
}

static void test_save(void) {
    if (no_display()) return;
    setup();
    IpynbTab* t = open_file("doc.ipynb", NULL, FALSE, TRUE);
    assert_calls("");
    assert_page_in(t, GTK_NOTEBOOK(app->notebook));
    /* No focus in a tab: not this one's Ctrl+S */
    gtk_root_set_focus(GTK_ROOT(win), NULL);
    g_assert_false(ipynb_tab_save_focused(app));
    GtkTextBuffer* b = gtk_text_view_get_buffer(GTK_TEXT_VIEW(view_of(t, 3)));
    gtk_text_buffer_set_text(b, "saved = 1", -1);
    g_assert_true(t->dirty);
    gtk_widget_grab_focus(view_of(t, 3));
    ipynb_test_spin(30);
    g_assert_true(ipynb_tab_save_focused(app));
    g_assert_false(t->dirty);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(t->status)), ==, "Saved");
    gchar* path = file_in("doc.ipynb");
    gchar* text = NULL;
    g_assert_true(g_file_get_contents(path, &text, NULL, NULL));
    g_assert_nonnull(strstr(text, "saved = 1"));
    g_free(text);
    /* save_all: every tab's changes */
    gtk_text_buffer_set_text(b, "again = 2", -1);
    ipynb_tab_save_all(app);
    g_assert_false(t->dirty);
    g_assert_true(g_file_get_contents(path, &text, NULL, NULL));
    g_assert_nonnull(strstr(text, "again = 2"));
    g_free(text);
    /* Closed with the focus in it: gone, found no more */
    g_assert_true(ipynb_tab_close_shown(app));
    assert_calls("");
    g_assert_null(ipynb_tab_find(app, path));
    g_assert_cmpint(gtk_notebook_get_n_pages(GTK_NOTEBOOK(app->notebook)), ==, 0);
    g_free(path);
    teardown();
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/ipynb_tab/open", test_open);
    g_test_add_func("/ipynb_tab/cells", test_cells);
    g_test_add_func("/ipynb_tab/keys", test_keys);
    g_test_add_func("/ipynb_tab/untitled", test_untitled);
    g_test_add_func("/ipynb_tab/save", test_save);
    return g_test_run();
}
