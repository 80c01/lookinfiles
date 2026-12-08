/* Unit tests of ipynb_select (rust/lookin/src/jupyter/ipynb_select.rs): the
 * cells selected together over a tab made by hand (ipynb_test_tab.h), the
 * functions of ipynb_tab.c wrapped (TEST_WRAP_test_ipynb_select): the run
 * from the anchor to the current cell (counts, ranges, an action on another
 * cell dropping it, the cells' class), extending it, Escape; delete and
 * Undo, move, set the type, copy / cut / paste, merge and its Undo; the
 * keys; a click on a head. Needs a display: skipped without one. */
#include "display_test.h"
#include "ipynb_test_tab.h"

void __wrap_ipynb_tab_update_info(IpynbTab* t) {
    (void)t;
    ipynb_test_log("info");
}

void __wrap_ipynb_tab_focus_cell(IpynbTab* t, guint index) {
    ipynb_test_log("focus(%u,%d)", index, t->extending);
    if (index < t->views->len) t->current = index;
}

void __wrap_ipynb_tab_queue_rebuild(IpynbTab* t, guint focus) {
    ipynb_test_log("rebuild(%u)", focus);
    t->current = focus;
    ipynb_test_build_cells(t);
}

void __wrap_ipynb_tab_set_status(IpynbTab* t, const gchar* text, gboolean error) {
    (void)t;
    ipynb_test_log("status(%s,%d)", text, error);
}

static void assert_calls(const gchar* expected) {
    gchar* calls = ipynb_test_take_calls();
    g_assert_cmpstr(calls, ==, expected);
    g_free(calls);
}

/* The sources of the cells, joined by | */
static gchar* sources(IpynbTab* t) {
    GString* s = g_string_new(NULL);
    for (guint i = 0; i < ipynb_doc_n_cells(t->doc); i++) {
        gchar* source = ipynb_doc_cell_source(t->doc, i);
        g_string_append_printf(s, "%s%s", i > 0 ? "|" : "", source);
        g_free(source);
    }
    return g_string_free(s, FALSE);
}

static void assert_sources(IpynbTab* t, const gchar* expected) {
    gchar* got = sources(t);
    g_assert_cmpstr(got, ==, expected);
    g_free(got);
}

/* Which cells have the class ipynb-selected, as 0 / 1 */
static gchar* selected(IpynbTab* t) {
    GString* s = g_string_new(NULL);
    for (guint i = 0; i < t->views->len; i++) {
        GtkWidget* cell = gtk_widget_get_parent(g_ptr_array_index(t->views, i));
        g_string_append_c(s, gtk_widget_has_css_class(cell, "ipynb-selected") ? '1' : '0');
    }
    return g_string_free(s, FALSE);
}

static void assert_selected(IpynbTab* t, const gchar* expected) {
    gchar* got = selected(t);
    g_assert_cmpstr(got, ==, expected);
    g_free(got);
}

static const gchar FOUR[] =
    "{\"cells\": [{\"cell_type\": \"code\", \"metadata\": {}, \"outputs\": [], \"source\": [\"a\"]},"
    " {\"cell_type\": \"code\", \"metadata\": {}, \"outputs\": [], \"source\": [\"b\"]},"
    " {\"cell_type\": \"markdown\", \"metadata\": {}, \"source\": [\"c\"]},"
    " {\"cell_type\": \"code\", \"metadata\": {}, \"outputs\": [], \"source\": [\"d\"]}],"
    " \"metadata\": {}, \"nbformat\": 4, \"nbformat_minor\": 5}";

static IpynbTab* select_tab(GtkWidget** win) {
    IpynbTab* t = ipynb_test_tab(FOUR, win);
    ipynb_test_take_calls();
    return t;
}

static void done(IpynbTab* t, GtkWidget* win) {
    if (t->save_source != 0) g_source_remove(t->save_source);
    t->save_source = 0;
    ipynb_select_drop_deleted(t);
    gtk_window_destroy(GTK_WINDOW(win));
}

static void test_run(void) {
    if (no_display()) return;
    GtkWidget* win;
    IpynbTab* t = select_tab(&win);
    g_assert_cmpuint(ipynb_select_count(t), ==, 1);
    g_assert_cmpuint(ipynb_select_count_at(t, 2), ==, 1);
    /* From cell 3 (the anchor) up to cell 1 (the current one) */
    t->anchor = ipynb_doc_cell_key(t->doc, 3);
    t->current = 1;
    g_assert_cmpuint(ipynb_select_count(t), ==, 3);
    g_assert_cmpuint(ipynb_select_count_at(t, 2), ==, 3);
    g_assert_cmpuint(ipynb_select_count_at(t, 0), ==, 1);
    ipynb_select_show(t);
    assert_calls("info");
    assert_selected(t, "0111");
    guint first = 9, last = 9;
    ipynb_select_range(t, 3, &first, &last);
    g_assert_cmpuint(first, ==, 1);
    g_assert_cmpuint(last, ==, 3);
    assert_calls("");
    /* An action on another cell: the selection dropped */
    ipynb_select_range(t, 0, &first, &last);
    g_assert_cmpuint(first, ==, 0);
    g_assert_cmpuint(last, ==, 0);
    g_assert_cmpuint(t->anchor, ==, 0);
    assert_calls("info");
    assert_selected(t, "0000");
    ipynb_select_clear(t);
    assert_calls("");
    /* The anchor's cell gone: no run */
    t->anchor = 123456;
    g_assert_cmpuint(ipynb_select_count(t), ==, 1);
    g_assert_cmpuint(t->anchor, ==, 0);
    /* One cell selected: not shown as a run */
    t->anchor = ipynb_doc_cell_key(t->doc, 1);
    ipynb_select_show(t);
    assert_selected(t, "0000");
    ipynb_test_take_calls();
    done(t, win);
}

static void test_extend(void) {
    if (no_display()) return;
    GtkWidget* win;
    IpynbTab* t = select_tab(&win);
    t->current = 1;
    ipynb_select_extend(t, 1);
    assert_calls("focus(2,1) info");
    g_assert_false(t->extending);
    g_assert_cmpuint(t->anchor, ==, ipynb_doc_cell_key(t->doc, 1));
    assert_selected(t, "0110");
    ipynb_select_extend_to(t, 0);
    assert_calls("focus(0,1) info");
    assert_selected(t, "1100");
    ipynb_select_extend_to(t, 4); /* past the end */
    assert_calls("");
    /* Escape drops a run, else is not taken */
    g_assert_true(ipynb_select_key(t, GDK_KEY_Escape, 0));
    assert_calls("info");
    assert_selected(t, "0000");
    g_assert_false(ipynb_select_key(t, GDK_KEY_Escape, 0));
    /* Ctrl+Shift+Up / Down */
    t->current = 2;
    g_assert_true(ipynb_select_key(t, GDK_KEY_Up, GDK_CONTROL_MASK | GDK_SHIFT_MASK));
    assert_calls("focus(1,1) info");
    g_assert_true(ipynb_select_key(t, GDK_KEY_Down, GDK_CONTROL_MASK | GDK_SHIFT_MASK));
    assert_calls("focus(2,1) info");
    g_assert_false(ipynb_select_key(t, GDK_KEY_Down, GDK_CONTROL_MASK));
    g_assert_false(ipynb_select_key(t, GDK_KEY_a, GDK_CONTROL_MASK | GDK_SHIFT_MASK));
    assert_calls("");
    done(t, win);
}

static void test_delete_undo(void) {
    if (no_display()) return;
    GtkWidget* win;
    IpynbTab* t = select_tab(&win);
    ipynb_select_undo_delete(t); /* nothing deleted */
    assert_calls("");
    ipynb_select_delete(t, 1);
    assert_calls("status(Modified,0) rebuild(1)");
    assert_sources(t, "a|c|d");
    g_assert_true(t->dirty);
    g_assert_true(gtk_widget_get_visible(t->undo_button));
    g_assert_cmpuint(t->deleted->len, ==, 1);
    ipynb_select_undo_delete(t);
    assert_calls("status(Modified,0) rebuild(1)");
    assert_sources(t, "a|b|c|d");
    g_assert_false(gtk_widget_get_visible(t->undo_button));
    g_assert_cmpuint(t->deleted->len, ==, 0);
    /* A run deleted: the last cells, the focus on the cell before */
    t->anchor = ipynb_doc_cell_key(t->doc, 2);
    t->current = 3;
    ipynb_select_delete(t, 3);
    assert_calls("status(Modified,0) rebuild(1)");
    assert_sources(t, "a|b");
    g_assert_cmpuint(t->anchor, ==, 0);
    /* Every cell deleted: one empty cell left */
    t->anchor = ipynb_doc_cell_key(t->doc, 0);
    t->current = 1;
    ipynb_select_delete(t, 0);
    assert_calls("status(Modified,0) rebuild(0)");
    assert_sources(t, "");
    g_assert_cmpuint(t->deleted->len, ==, 2);
    ipynb_select_delete(t, 5); /* no such cell */
    assert_calls("");
    ipynb_select_undo_delete(t);
    ipynb_test_take_calls();
    assert_sources(t, "a|b|");
    done(t, win);
}

static void test_move_type(void) {
    if (no_display()) return;
    GtkWidget* win;
    IpynbTab* t = select_tab(&win);
    ipynb_select_move(t, 0, -1);
    ipynb_select_move(t, 3, 1);
    assert_calls("");
    ipynb_select_move(t, 0, 1);
    assert_calls("status(Modified,0) rebuild(1)");
    assert_sources(t, "b|a|c|d");
    /* A run moved up: kept as it is */
    t->anchor = ipynb_doc_cell_key(t->doc, 2);
    t->current = 3;
    ipynb_select_move(t, 2, -1);
    assert_calls("status(Modified,0) rebuild(2)");
    assert_sources(t, "b|c|d|a");
    /* The type: only the cells of another type, made Markdown still edited */
    t->anchor = 0;
    ipynb_select_set_type(t, 0, IPYNB_CELL_CODE);
    assert_calls("");
    ipynb_select_set_type(t, 0, IPYNB_CELL_MARKDOWN);
    assert_calls("status(Modified,0) rebuild(0)");
    g_assert_cmpint(ipynb_doc_cell_type(t->doc, 0), ==, IPYNB_CELL_MARKDOWN);
    g_assert_true(g_hash_table_contains(t->editing, GUINT_TO_POINTER(ipynb_doc_cell_key(t->doc, 0))));
    done(t, win);
}

static void test_clipboard(void) {
    if (no_display()) return;
    GtkWidget* win;
    IpynbTab* t = select_tab(&win);
    ipynb_select_paste(t, 0);
    assert_calls("status(No cells to paste: copy some first,0)");
    ipynb_select_copy(t, 1);
    assert_calls("status(1 cell copied,0)");
    ipynb_select_paste(t, 3);
    assert_calls("status(Modified,0) rebuild(4)");
    assert_sources(t, "a|b|c|d|b");
    /* The pasted cells selected */
    g_assert_cmpuint(t->anchor, ==, ipynb_doc_cell_key(t->doc, 4));
    /* Ctrl+Shift+C on a run of two, Ctrl+Shift+V */
    t->anchor = ipynb_doc_cell_key(t->doc, 0);
    t->current = 1;
    g_assert_true(ipynb_select_key(t, GDK_KEY_C, GDK_CONTROL_MASK | GDK_SHIFT_MASK));
    assert_calls("status(2 cells copied,0)");
    g_assert_true(ipynb_select_key(t, GDK_KEY_v, GDK_CONTROL_MASK | GDK_SHIFT_MASK));
    assert_calls("status(Modified,0) rebuild(3)");
    assert_sources(t, "a|b|a|b|c|d|b");
    /* Cut: copied, then deleted */
    t->anchor = 0;
    g_assert_true(ipynb_select_key(t, GDK_KEY_x, GDK_CONTROL_MASK | GDK_SHIFT_MASK));
    assert_calls("status(1 cell copied,0) status(Modified,0) rebuild(3)");
    assert_sources(t, "a|b|a|c|d|b");
    done(t, win);
}

static void test_merge(void) {
    if (no_display()) return;
    GtkWidget* win;
    IpynbTab* t = select_tab(&win);
    ipynb_select_merge(t, 3);
    assert_calls("status(No cell below to merge with,0)");
    g_assert_true(ipynb_select_key(t, GDK_KEY_m, GDK_CONTROL_MASK | GDK_SHIFT_MASK)); /* cell 0 with cell 1 */
    assert_calls("status(2 cells merged,0) status(Modified,0) rebuild(0)");
    g_assert_cmpuint(ipynb_doc_n_cells(t->doc), ==, 3);
    g_assert_true(gtk_widget_get_visible(t->undo_button));
    /* A run of three */
    t->anchor = ipynb_doc_cell_key(t->doc, 0);
    t->current = 2;
    ipynb_select_merge(t, 1);
    assert_calls("status(3 cells merged,0) status(Modified,0) rebuild(0)");
    g_assert_cmpuint(ipynb_doc_n_cells(t->doc), ==, 1);
    g_assert_cmpuint(t->anchor, ==, 0);
    /* Undo: the merged cell gives way to the cells it was made of */
    ipynb_select_undo_delete(t);
    assert_calls("status(Modified,0) rebuild(0)");
    g_assert_cmpuint(ipynb_doc_n_cells(t->doc), ==, 3);
    gchar* last = ipynb_doc_cell_source(t->doc, 2);
    g_assert_cmpstr(last, ==, "d");
    g_free(last);
    done(t, win);
}

static void test_head(void) {
    if (no_display()) return;
    GtkWidget* win;
    IpynbTab* t = select_tab(&win);
    GtkWidget* head = gtk_widget_get_first_child(gtk_widget_get_parent(g_ptr_array_index(t->views, 2)));
    ipynb_select_add_head(t, 2, head);
    GListModel* ctl = gtk_widget_observe_controllers(head);
    GtkGesture* click = NULL;
    for (guint i = 0; i < g_list_model_get_n_items(ctl); i++) {
        GtkEventController* c = g_list_model_get_item(ctl, i);
        if (GTK_IS_GESTURE_CLICK(c)) click = GTK_GESTURE(c);
        g_object_unref(c);
    }
    g_object_unref(ctl);
    g_assert_nonnull(click);
    g_assert_cmpuint(gtk_gesture_single_get_button(GTK_GESTURE_SINGLE(click)), ==, GDK_BUTTON_PRIMARY);
    g_signal_emit_by_name(click, "pressed", 1, 2.0, 2.0);
    assert_calls("focus(2,0)");
    done(t, win);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/ipynb_select/run", test_run);
    g_test_add_func("/ipynb_select/extend", test_extend);
    g_test_add_func("/ipynb_select/delete_undo", test_delete_undo);
    g_test_add_func("/ipynb_select/move_type", test_move_type);
    g_test_add_func("/ipynb_select/clipboard", test_clipboard);
    g_test_add_func("/ipynb_select/merge", test_merge);
    g_test_add_func("/ipynb_select/head", test_head);
    return g_test_run();
}
