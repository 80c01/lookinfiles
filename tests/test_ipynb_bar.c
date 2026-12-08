/* Unit tests of ipynb_bar (rust/lookin/src/jupyter/ipynb_bar.rs): the bar
 * of a notebook tab over a tab made by hand (ipynb_test_tab.h), the
 * functions of the other files wrapped (TEST_WRAP_test_ipynb_bar): its
 * parts and their order, Undo hidden and kept in t->undo_button, each
 * button calling what it should (the tagbar shown and hidden), the menu's
 * items (Clear Outputs only when there are outputs, Edit as JSON saving
 * first, asking for a file when there is none). Needs a display: skipped
 * without one. */
#include "display_test.h"
#include "ipynb_test_tab.h"
#include "editor/editor.h"

GtkWidget* __wrap_ipynb_run_bar(IpynbTab* t, GtkWidget* bar) {
    (void)t;
    ipynb_test_log("run_bar");
    gtk_box_append(GTK_BOX(bar), gtk_button_new_with_label("Run"));
    return gtk_button_new_with_label("Kernel");
}

void __wrap_ipynb_tab_insert_cell(IpynbTab* t, guint at, IpynbCellType type) {
    (void)t;
    ipynb_test_log("insert(%u,%d)", at, type);
}

void __wrap_ipynb_select_undo_delete(IpynbTab* t) {
    (void)t;
    ipynb_test_log("undo");
}

void __wrap_ipynb_tab_mark_changed(IpynbTab* t) {
    (void)t;
    ipynb_test_log("changed");
}

void __wrap_ipynb_tab_rebuild_cells(IpynbTab* t) {
    (void)t;
    ipynb_test_log("rebuild");
}

static gboolean save_as_answer;

gboolean __wrap_ipynb_save_as(IpynbTab* t) {
    ipynb_test_log("save_as");
    if (save_as_answer) t->path = g_strdup("/tmp/Saved.ipynb");
    return save_as_answer;
}

void __wrap_ipynb_tab_save_now(IpynbTab* t) {
    (void)t;
    ipynb_test_log("save_now");
}

void __wrap_editor_open_text_file(AppData* app, const gchar* name, const gchar* full) {
    (void)app;
    ipynb_test_log("open(%s,%s)", name, full);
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
    assert_calls("run_bar");
    return bar;
}

static void test_parts(void) {
    if (no_display()) return;
    GtkWidget* win;
    IpynbTab* t = ipynb_test_tab(IPYNB_TEST_DOC, &win);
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
    g_assert_cmpstr(gtk_button_get_label(GTK_BUTTON(kernel)), ==, "Kernel");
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
    g_assert_cmpstr(gtk_button_get_label(GTK_BUTTON(first)), ==, "Run");
    g_assert_true(gtk_widget_get_last_child(actions) == t->undo_button);
    gtk_window_destroy(GTK_WINDOW(win));
}

static void test_buttons(void) {
    if (no_display()) return;
    GtkWidget* win;
    IpynbTab* t = ipynb_test_tab(IPYNB_TEST_DOC, &win);
    GtkWidget* bar = make_bar(t);
    t->current = 2;
    click(bar, "Insert Code Cell Below (Alt+Enter)");
    assert_calls("insert(3,0)");
    click(bar, "Insert Markdown Cell Below");
    assert_calls("insert(3,1)");
    click(bar, "Undo the Last Delete, Cut or Merge");
    assert_calls("undo");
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
    GtkWidget* bar = make_bar(t);
    GtkWidget* more = gtk_widget_get_last_child(bar);
    GtkPopover* popover = gtk_menu_button_get_popover(GTK_MENU_BUTTON(more));
    gtk_menu_button_popup(GTK_MENU_BUTTON(more));
    ipynb_test_spin(50);
    g_assert_true(gtk_widget_get_visible(GTK_WIDGET(popover)));
    /* Outputs cleared once: the menu closes first */
    click(GTK_WIDGET(popover), "Clear the Outputs of Every Cell");
    assert_calls("changed rebuild");
    g_assert_false(gtk_widget_get_visible(GTK_WIDGET(popover)));
    GPtrArray* outputs = ipynb_doc_cell_outputs(t->doc, 1, 0);
    g_assert_cmpuint(outputs->len, ==, 0);
    g_ptr_array_unref(outputs);
    click(GTK_WIDGET(popover), "Clear the Outputs of Every Cell");
    assert_calls("");
    /* Edit as JSON: no file yet, Save As cancelled: nothing more */
    save_as_answer = FALSE;
    click(GTK_WIDGET(popover), "Open the File as Text in an Editor Tab");
    assert_calls("save_as");
    save_as_answer = TRUE;
    click(GTK_WIDGET(popover), "Open the File as Text in an Editor Tab");
    assert_calls("save_as save_now open(Test.ipynb,/tmp/Saved.ipynb)");
    click(GTK_WIDGET(popover), "Open the File as Text in an Editor Tab");
    assert_calls("save_now open(Test.ipynb,/tmp/Saved.ipynb)");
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
