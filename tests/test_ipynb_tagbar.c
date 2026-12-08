/* Unit tests of ipynb_tagbar (rust/lookin/src/jupyter/ipynb_tagbar.rs): the
 * tagbar of a notebook tab made by hand (ipynb_test_tab.h), its cells
 * beside it, ipynb_tab_focus_cell() wrapped (TEST_WRAP_test_ipynb_tagbar):
 * hidden at first, shown with the headings read at once, toggled (the
 * focus in the list, then back in the current cell), read again after a
 * pause once changed, a row activated focusing its cell, released (then
 * every call does nothing). Needs a display: skipped without one. */
#include "display_test.h"
#include "ipynb_test_tab.h"

void __wrap_ipynb_tab_focus_cell(IpynbTab* t, guint index) {
    ipynb_test_log("focus(%u)", index);
    if (index < t->views->len) {
        t->current = index;
        gtk_widget_grab_focus(g_ptr_array_index(t->views, index));
    }
}

static void assert_calls(const gchar* expected) {
    gchar* calls = ipynb_test_take_calls();
    g_assert_cmpstr(calls, ==, expected);
    g_free(calls);
}

/* The tab with its cells beside the tagbar */
static IpynbTab* tagbar_tab(GtkWidget** win) {
    IpynbTab* t = ipynb_test_tab(IPYNB_TEST_DOC, win);
    g_object_ref(t->scroll);
    gtk_box_remove(GTK_BOX(t->root), t->scroll);
    GtkWidget* paned = ipynb_tagbar_wrap(t, t->scroll);
    g_object_unref(t->scroll);
    g_assert_true(GTK_IS_PANED(paned));
    gtk_widget_set_vexpand(paned, TRUE);
    gtk_box_prepend(GTK_BOX(t->root), paned);
    g_assert_nonnull(t->tagbar);
    return t;
}

static guint rows(IpynbTab* t) {
    GtkWidget* list = ipynb_tagbar_list(t);
    g_assert_nonnull(list);
    return g_list_model_get_n_items(G_LIST_MODEL(gtk_list_view_get_model(GTK_LIST_VIEW(list))));
}

static void test_shown(void) {
    if (no_display()) return;
    GtkWidget* win;
    IpynbTab* t = tagbar_tab(&win);
    ipynb_test_spin(50);
    g_assert_false(ipynb_tagbar_shown(t));
    g_assert_null(ipynb_tagbar_list(t));
    g_assert_false(ipynb_tagbar_has_focus(t));
    /* Changes while hidden: nothing read yet */
    ipynb_tagbar_changed(t);
    ipynb_tagbar_cursor_moved(t);
    ipynb_test_spin(50);
    /* Shown: the headings at once (# Title, ## Part under it) */
    ipynb_tagbar_set_shown(t, TRUE);
    g_assert_true(ipynb_tagbar_shown(t));
    g_assert_cmpuint(rows(t), ==, 2);
    g_assert_false(ipynb_tagbar_has_focus(t));
    assert_calls("");
    /* Toggled: hidden, the focus back in the current cell; shown, the focus in the list */
    t->current = 3;
    ipynb_tagbar_toggle(t);
    g_assert_false(ipynb_tagbar_shown(t));
    assert_calls("focus(3)");
    ipynb_tagbar_toggle(t);
    ipynb_test_spin(50);
    g_assert_true(ipynb_tagbar_shown(t));
    g_assert_true(ipynb_tagbar_has_focus(t));
    assert_calls("");
    g_assert_cmpuint(rows(t), ==, 2);
    ipynb_tagbar_release(t);
    gtk_window_destroy(GTK_WINDOW(win));
}

static void test_changed(void) {
    if (no_display()) return;
    GtkWidget* win;
    IpynbTab* t = tagbar_tab(&win);
    ipynb_tagbar_set_shown(t, TRUE);
    g_assert_cmpuint(rows(t), ==, 2);
    /* A heading added: read again after a pause, not at once */
    ipynb_doc_insert_cell(t->doc, 4, IPYNB_CELL_MARKDOWN);
    ipynb_doc_set_source(t->doc, 4, "# End");
    ipynb_test_build_cells(t);
    ipynb_tagbar_changed(t);
    ipynb_test_spin(100);
    g_assert_cmpuint(rows(t), ==, 2);
    for (gint i = 0; i < 300 && rows(t) != 3; i++) ipynb_test_spin(10);
    g_assert_cmpuint(rows(t), ==, 3);
    /* Hidden: marked stale, read when shown again */
    ipynb_tagbar_set_shown(t, FALSE);
    ipynb_doc_remove_cell(t->doc, 4);
    ipynb_doc_remove_cell(t->doc, 2);
    ipynb_test_build_cells(t);
    ipynb_tagbar_changed(t);
    ipynb_tagbar_set_shown(t, TRUE);
    g_assert_cmpuint(rows(t), ==, 1);
    /* The cursor followed after a pause: the heading of the current cell selected */
    t->current = 1;
    ipynb_tagbar_cursor_moved(t);
    GtkSingleSelection* sel = GTK_SINGLE_SELECTION(gtk_list_view_get_model(GTK_LIST_VIEW(ipynb_tagbar_list(t))));
    gtk_single_selection_set_selected(sel, GTK_INVALID_LIST_POSITION);
    for (gint i = 0; i < 300 && gtk_single_selection_get_selected(sel) != 0; i++) ipynb_test_spin(10);
    g_assert_cmpuint(gtk_single_selection_get_selected(sel), ==, 0);
    assert_calls("");
    ipynb_tagbar_release(t);
    gtk_window_destroy(GTK_WINDOW(win));
}

static void test_go_to(void) {
    if (no_display()) return;
    GtkWidget* win;
    IpynbTab* t = tagbar_tab(&win);
    gtk_window_set_default_size(GTK_WINDOW(win), 400, 120);
    ipynb_tagbar_set_shown(t, TRUE);
    ipynb_test_spin(100);
    /* ## Part (cell 2): focused, then at the top of the view */
    g_signal_emit_by_name(ipynb_tagbar_list(t), "activate", 1);
    assert_calls("focus(2)");
    g_assert_cmpuint(t->current, ==, 2);
    ipynb_test_spin(100);
    GtkWidget* cell = gtk_widget_get_parent(g_ptr_array_index(t->views, 2));
    graphene_point_t top;
    g_assert_true(gtk_widget_compute_point(cell, t->cells_box, &GRAPHENE_POINT_INIT(0, 0), &top));
    GtkAdjustment* adj = gtk_scrolled_window_get_vadjustment(GTK_SCROLLED_WINDOW(t->scroll));
    gdouble want = MIN(top.y, gtk_adjustment_get_upper(adj) - gtk_adjustment_get_page_size(adj));
    g_assert_cmpfloat(gtk_adjustment_get_value(adj), ==, want);
    g_assert_cmpfloat(want, >, 0);
    ipynb_tagbar_release(t);
    gtk_window_destroy(GTK_WINDOW(win));
}

static void test_release(void) {
    if (no_display()) return;
    GtkWidget* win;
    IpynbTab* t = tagbar_tab(&win);
    ipynb_tagbar_set_shown(t, TRUE);
    ipynb_tagbar_changed(t);
    ipynb_tagbar_cursor_moved(t);
    gpointer tagbar = t->tagbar;
    g_assert_nonnull(g_main_context_find_source_by_user_data(NULL, tagbar));
    ipynb_tagbar_release(t);
    /* Its timers removed (the tagbar is freed with the widget) */
    g_assert_null(g_main_context_find_source_by_user_data(NULL, tagbar));
    g_assert_null(t->tagbar);
    g_assert_false(ipynb_tagbar_shown(t));
    g_assert_null(ipynb_tagbar_list(t));
    g_assert_false(ipynb_tagbar_has_focus(t));
    ipynb_tagbar_toggle(t);
    ipynb_tagbar_set_shown(t, FALSE);
    ipynb_tagbar_changed(t);
    ipynb_tagbar_cursor_moved(t);
    ipynb_tagbar_release(t);
    ipynb_test_spin(800); /* no timer left on the tagbar */
    assert_calls("");
    gtk_window_destroy(GTK_WINDOW(win));
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/ipynb_tagbar/shown", test_shown);
    g_test_add_func("/ipynb_tagbar/changed", test_changed);
    g_test_add_func("/ipynb_tagbar/go_to", test_go_to);
    g_test_add_func("/ipynb_tagbar/release", test_release);
    return g_test_run();
}
