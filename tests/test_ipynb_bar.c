/* Unit tests of ipynb_bar (rust/lookin/src/jupyter/ipynb_bar.rs): the bar
 * of a notebook tab over a tab made by hand (ipynb_test_tab.h), the
 * functions of the files still in C wrapped (TEST_WRAP_test_ipynb_bar),
 * the effects of the tab's logged:
 * its parts and their order (the run buttons and the kernel's of
 * ipynb_run.rs first), Undo hidden and kept in t->undo_button, each
 * button calling what it should (the tagbar shown and hidden), the menu's
 * items (Clear Outputs only when there are outputs, the notebook marked
 * changed; Edit as JSON saving first, then the file opened as text in
 * an editor tab, nothing opened without a file).
 * Needs a display: skipped without one. */
#include "display_test.h"
#include "ipynb_test_tab.h"
#include "editor/editor.h"

#include <glib/gstdio.h>

/* The editor tab of path (opened by editor_open_text_file()) and how many
 * tabs app has */
static EditorTab* text_tab(AppData* app, const gchar* path, guint* n_tabs) {
    *n_tabs = g_list_length(app->editors);
    return editor_find_tab(app, path);
}

static void assert_calls(const gchar* expected) {
    gchar* calls = ipynb_test_take_calls();
    g_assert_cmpstr(calls, ==, expected);
    g_free(calls);
}

/* The button of the bar with that tooltip */
static GtkWidget* find_tip(GtkWidget* w, const gchar* tip) {
    if (g_strcmp0(gtk_widget_get_tooltip_text(w), tip) == 0) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* found = find_tip(c, tip);
        if (found != NULL) return found;
    }
    return NULL;
}

static void click(GtkWidget* bar, const gchar* tip) {
    GtkWidget* b = find_tip(bar, tip);
    g_assert_nonnull(b);
    g_signal_emit_by_name(b, "clicked");
}

static GtkWidget* make_bar(IpynbTab* t) {
    GtkWidget* bar = ipynb_bar_new(t);
    gtk_box_append(GTK_BOX(t->root), bar);
    assert_calls("");
    return bar;
}

static void test_parts(void) {
    if (no_display()) return;
    GtkWidget* win;
    IpynbTab* t = ipynb_test_tab(IPYNB_TEST_DOC, &win);
    ipynb_test_no_focus = TRUE; /* the focus given back by the popovers */
    GtkWidget* old_undo = t->undo_button;
    GtkWidget* bar = make_bar(t);
    g_assert_true(gtk_widget_has_css_class(bar, "ipynb-bar"));
    g_assert_true(t->undo_button != old_undo);
    g_assert_true(gtk_widget_is_ancestor(t->undo_button, bar));
    g_assert_false(gtk_widget_get_visible(t->undo_button));
    /* The actions clipped in a scrolled window, then the kernel button,
     * the headings button and the menu */
    GtkWidget* clip = gtk_widget_get_first_child(bar);
    g_assert_true(GTK_IS_SCROLLED_WINDOW(clip));
    g_assert_true(gtk_widget_get_hexpand(clip));
    GtkPolicyType h, v;
    gtk_scrolled_window_get_policy(GTK_SCROLLED_WINDOW(clip), &h, &v);
    g_assert_cmpint(h, ==, GTK_POLICY_EXTERNAL);
    g_assert_cmpint(v, ==, GTK_POLICY_NEVER);
    GtkWidget* kernel = gtk_widget_get_next_sibling(clip);
    g_assert_true(kernel == t->kernel_button);
    g_assert_cmpstr(gtk_widget_get_tooltip_text(kernel), ==, "Choose the Kernel");
    GtkWidget* headings = gtk_widget_get_next_sibling(kernel);
    g_assert_cmpstr(gtk_widget_get_tooltip_text(headings), ==, "Show / Hide the Headings (Ctrl+K Ctrl+O)");
    GtkWidget* more = gtk_widget_get_next_sibling(headings);
    g_assert_true(GTK_IS_MENU_BUTTON(more));
    g_assert_cmpstr(gtk_widget_get_tooltip_text(more), ==, "More Actions");
    g_assert_null(gtk_widget_get_next_sibling(more));
    /* The run buttons first among the actions */
    GtkWidget* actions = gtk_scrolled_window_get_child(GTK_SCROLLED_WINDOW(clip));
    if (GTK_IS_VIEWPORT(actions)) actions = gtk_viewport_get_child(GTK_VIEWPORT(actions));
    GtkWidget* first = gtk_widget_get_first_child(actions);
    g_assert_cmpstr(gtk_widget_get_tooltip_text(first), ==, "Run Every Code Cell");
    g_assert_true(gtk_widget_get_next_sibling(first) == t->interrupt_button);
    g_assert_true(gtk_widget_get_next_sibling(t->interrupt_button) == t->restart_button);
    g_assert_true(gtk_widget_get_last_child(actions) == t->undo_button);
    gtk_window_destroy(GTK_WINDOW(win));
}

static void test_buttons(void) {
    if (no_display()) return;
    GtkWidget* win;
    IpynbTab* t = ipynb_test_tab(IPYNB_TEST_DOC, &win);
    ipynb_test_no_focus = TRUE; /* the focus given back by the popovers */
    GtkWidget* bar = make_bar(t);
    t->current = 2;
    click(bar, "Insert Code Cell Below (Alt+Enter)");
    assert_calls("status(Modified,0) rebuild(3)");
    g_assert_cmpint(ipynb_doc_cell_type(t->doc, 3), ==, IPYNB_CELL_CODE);
    t->current = 2;
    click(bar, "Insert Markdown Cell Below");
    assert_calls("status(Modified,0) rebuild(3)");
    g_assert_cmpint(ipynb_doc_cell_type(t->doc, 3), ==, IPYNB_CELL_MARKDOWN);
    g_assert_cmpuint(ipynb_doc_n_cells(t->doc), ==, 6);
    ipynb_doc_remove_cell(t->doc, 3); /* as it was */
    ipynb_doc_remove_cell(t->doc, 3);
    ipynb_test_build_cells(t);
    /* Undo (ipynb_select.rs): the cell deleted put back, the button hidden */
    click(bar, "Undo the Last Delete, Cut or Merge");
    assert_calls("");
    g_ptr_array_add(t->deleted, ipynb_doc_take_cell(t->doc, 1));
    t->deleted_at = 1;
    gtk_widget_set_visible(t->undo_button, TRUE);
    click(bar, "Undo the Last Delete, Cut or Merge");
    assert_calls("status(Modified,0) rebuild(1)");
    g_assert_cmpuint(ipynb_doc_n_cells(t->doc), ==, 4);
    g_assert_cmpuint(t->deleted->len, ==, 0);
    g_assert_false(gtk_widget_get_visible(t->undo_button));
    g_source_remove(t->save_source); /* marked changed */
    t->save_source = 0;
    /* The headings: the tab's tagbar (ipynb_tagbar.rs) shown and hidden */
    g_object_ref(t->scroll);
    gtk_box_remove(GTK_BOX(t->root), t->scroll);
    gtk_box_prepend(GTK_BOX(t->root), ipynb_tagbar_wrap(t, t->scroll));
    g_object_unref(t->scroll);
    click(bar, "Show / Hide the Headings (Ctrl+K Ctrl+O)");
    g_assert_true(ipynb_tagbar_shown(t));
    click(bar, "Show / Hide the Headings (Ctrl+K Ctrl+O)");
    g_assert_false(ipynb_tagbar_shown(t));
    assert_calls("");
    ipynb_tagbar_release(t);
    gtk_window_destroy(GTK_WINDOW(win));
}

static void test_menu(void) {
    if (no_display()) return;
    GtkWidget* win;
    IpynbTab* t = ipynb_test_tab(IPYNB_TEST_DOC, &win);
    ipynb_test_no_focus = TRUE; /* the focus given back by the popovers */
    GtkWidget* bar = make_bar(t);
    GtkWidget* more = gtk_widget_get_last_child(bar);
    GtkPopover* popover = gtk_menu_button_get_popover(GTK_MENU_BUTTON(more));
    gtk_menu_button_popup(GTK_MENU_BUTTON(more));
    ipynb_test_spin(50);
    g_assert_true(gtk_widget_get_visible(GTK_WIDGET(popover)));
    /* Outputs cleared once (marked changed, saved later): the menu closes first */
    click(GTK_WIDGET(popover), "Clear the Outputs of Every Cell");
    assert_calls("status(Modified,0) rebuild(0)");
    g_assert_false(gtk_widget_get_visible(GTK_WIDGET(popover)));
    GPtrArray* outputs = ipynb_doc_cell_outputs(t->doc, 1, 0);
    g_assert_cmpuint(outputs->len, ==, 0);
    g_ptr_array_unref(outputs);
    g_assert_true(t->dirty);
    g_assert_cmpuint(t->save_source, !=, 0);
    click(GTK_WIDGET(popover), "Clear the Outputs of Every Cell");
    assert_calls("");
    /* Edit as JSON: no file yet, Save As refused (the tab closing): nothing more */
    t->closed = TRUE;
    click(GTK_WIDGET(popover), "Open the File as Text in an Editor Tab");
    assert_calls("");
    t->closed = FALSE;
    /* With a file: saved first, then opened as text in an editor tab of the
     * preview notebook (the real editor_open_text_file()); again: the same
     * tab */
    GtkWidget* preview_nb = g_object_ref_sink(gtk_notebook_new());
    gtk_notebook_append_page(GTK_NOTEBOOK(preview_nb), gtk_label_new("preview"), NULL);
    t->app->notebook = preview_nb;
    gchar* dir = g_dir_make_tmp("test_ipynb_bar-XXXXXX", NULL);
    t->path = g_build_filename(dir, "Saved.ipynb", NULL);
    click(GTK_WIDGET(popover), "Open the File as Text in an Editor Tab");
    assert_calls("status(Saved,0)");
    g_assert_false(t->dirty);
    g_assert_cmpuint(t->save_source, ==, 0);
    g_assert_true(g_file_test(t->path, G_FILE_TEST_IS_REGULAR));
    guint n_tabs = 0;
    EditorTab* text = text_tab(t->app, t->path, &n_tabs);
    g_assert_nonnull(text);
    g_assert_cmpuint(n_tabs, ==, 1);
    g_assert_cmpstr(text->name, ==, "Test.ipynb");
    g_assert_cmpint(gtk_notebook_page_num(GTK_NOTEBOOK(preview_nb), text->container), ==, 1);
    gtk_notebook_set_current_page(GTK_NOTEBOOK(preview_nb), 0);
    click(GTK_WIDGET(popover), "Open the File as Text in an Editor Tab");
    assert_calls("");
    g_assert_true(text_tab(t->app, t->path, &n_tabs) == text);
    g_assert_cmpuint(n_tabs, ==, 1);
    g_assert_cmpint(gtk_notebook_get_current_page(GTK_NOTEBOOK(preview_nb)), ==, 1);
    editor_free_tabs(t->app, t->app->editors, TRUE);
    t->app->editors = NULL;
    t->app->notebook = NULL;
    g_object_unref(preview_nb);
    g_unlink(t->path);
    g_rmdir(dir);
    g_free(dir);
    /* The items: flat, their text on the left */
    GtkWidget* item = find_tip(GTK_WIDGET(popover), "Clear the Outputs of Every Cell");
    g_assert_true(gtk_widget_has_css_class(item, "flat"));
    g_assert_cmpstr(gtk_button_get_label(GTK_BUTTON(item)), ==, "Clear Outputs");
    g_assert_cmpfloat(gtk_label_get_xalign(GTK_LABEL(gtk_button_get_child(GTK_BUTTON(item)))), ==, 0.0f);
    gtk_window_destroy(GTK_WINDOW(win));
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/ipynb_bar/parts", test_parts);
    g_test_add_func("/ipynb_bar/buttons", test_buttons);
    g_test_add_func("/ipynb_bar/menu", test_menu);
    return g_test_run();
}
