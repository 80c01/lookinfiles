/* Unit tests of ipynb_menu (rust/lookin/src/jupyter/ipynb_menu.rs): the
 * cell menu and Split Cell over a tab made by hand (ipynb_test_tab.h), the
 * functions of the other files wrapped (TEST_WRAP_test_ipynb_menu): a right
 * click opens the menu on the tab's root, its entries for one cell or for
 * the selected cells, their keys, each entry closing the menu and calling
 * its command with the cell's index (nothing once the tab is closed);
 * Split Cell in the view's extra menu splitting the cell at the cursor (the
 * Markdown edit ended), or saying there is nothing to split. Needs a
 * display: skipped without one. */
#include "display_test.h"
#include "ipynb_test_tab.h"

static guint count_at = 1;

guint __wrap_ipynb_select_count_at(IpynbTab* t, guint index) {
    (void)t;
    (void)index;
    return count_at;
}

#define LOG_INDEX(name)                                                                                                \
    void __wrap_##name(IpynbTab* t, guint index) {                                                                     \
        (void)t;                                                                                                       \
        ipynb_test_log(#name "(%u)", index);                                                                           \
    }
LOG_INDEX(ipynb_run_range)
LOG_INDEX(ipynb_run_from)
LOG_INDEX(ipynb_select_copy)
LOG_INDEX(ipynb_select_cut)
LOG_INDEX(ipynb_select_paste)
LOG_INDEX(ipynb_select_merge)
LOG_INDEX(ipynb_select_delete)
LOG_INDEX(ipynb_tab_queue_rebuild)

void __wrap_ipynb_select_clear(IpynbTab* t) {
    (void)t;
    ipynb_test_log("clear");
}

void __wrap_ipynb_tab_insert_cell(IpynbTab* t, guint at, IpynbCellType type) {
    (void)t;
    ipynb_test_log("insert(%u,%d)", at, type);
}

void __wrap_ipynb_select_move(IpynbTab* t, guint index, gint by) {
    (void)t;
    ipynb_test_log("move(%u,%d)", index, by);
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

static GtkWidget* head_of(IpynbTab* t, guint i) {
    return gtk_widget_get_first_child(gtk_widget_get_parent(g_ptr_array_index(t->views, i)));
}

static GtkWidget* popover_of(IpynbTab* t) {
    GtkWidget* found = NULL;
    for (GtkWidget* c = gtk_widget_get_first_child(t->root); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (GTK_IS_POPOVER(c)) found = c;
    }
    return found;
}

static void right_click(IpynbTab* t, guint index) {
    GListModel* ctl = gtk_widget_observe_controllers(head_of(t, index));
    GtkGesture* g = NULL;
    for (guint i = 0; i < g_list_model_get_n_items(ctl); i++) {
        GtkEventController* c = g_list_model_get_item(ctl, i);
        if (GTK_IS_GESTURE_CLICK(c)) g = GTK_GESTURE(c);
        g_object_unref(c);
    }
    g_object_unref(ctl);
    g_assert_nonnull(g);
    g_assert_cmpuint(gtk_gesture_single_get_button(GTK_GESTURE_SINGLE(g)), ==, GDK_BUTTON_SECONDARY);
    g_signal_emit_by_name(g, "pressed", 1, 5.0, 5.0);
}

/* The entries of the menu: "label|keys" each, separators as "-" */
static gchar* entries(GtkWidget* popover) {
    GString* s = g_string_new(NULL);
    GtkWidget* box = gtk_popover_get_child(GTK_POPOVER(popover));
    for (GtkWidget* c = gtk_widget_get_first_child(box); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (GTK_IS_SEPARATOR(c)) {
            g_string_append(s, "-;");
            continue;
        }
        GtkWidget* row = gtk_button_get_child(GTK_BUTTON(c));
        GtkWidget* text = gtk_widget_get_first_child(row);
        GtkWidget* badge = gtk_widget_get_next_sibling(text);
        g_string_append_printf(s, "%s|%s;", gtk_label_get_text(GTK_LABEL(text)),
                               badge != NULL ? gtk_label_get_text(GTK_LABEL(badge)) : "");
    }
    return g_string_free(s, FALSE);
}

static GtkWidget* entry(GtkWidget* popover, const gchar* label) {
    GtkWidget* box = gtk_popover_get_child(GTK_POPOVER(popover));
    for (GtkWidget* c = gtk_widget_get_first_child(box); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (!GTK_IS_BUTTON(c)) continue;
        GtkWidget* text = gtk_widget_get_first_child(gtk_button_get_child(GTK_BUTTON(c)));
        if (g_strcmp0(gtk_label_get_text(GTK_LABEL(text)), label) == 0) return c;
    }
    return NULL;
}

static void choose(IpynbTab* t, guint index, const gchar* label) {
    right_click(t, index);
    GtkWidget* popover = popover_of(t);
    g_assert_nonnull(popover);
    GtkWidget* item = entry(popover, label);
    g_assert_nonnull(item);
    g_signal_emit_by_name(item, "clicked");
    ipynb_test_spin(20);
    g_assert_null(popover_of(t)); /* closed and gone */
}

static void test_cell_menu(void) {
    if (no_display()) return;
    GtkWidget* win;
    IpynbTab* t = ipynb_test_tab(IPYNB_TEST_DOC, &win);
    for (guint i = 0; i < t->views->len; i++) ipynb_menu_attach(t, i, head_of(t, i));
    ipynb_test_spin(50);
    count_at = 1;
    right_click(t, 1);
    GtkWidget* popover = popover_of(t);
    g_assert_nonnull(popover);
    g_assert_true(gtk_widget_get_visible(popover));
    g_assert_cmpint(gtk_popover_get_position(GTK_POPOVER(popover)), ==, GTK_POS_RIGHT);
    g_assert_false(gtk_popover_get_has_arrow(GTK_POPOVER(popover)));
    gchar* text = entries(popover);
    g_assert_cmpstr(text, ==,
                    "Run Cell|Ctrl+Enter;Run This Cell and the Ones Below|;-;Copy Cell|Ctrl+Shift+C;"
                    "Cut Cell|Ctrl+Shift+X;Paste Cells Below|Ctrl+Shift+V;Merge with the Next Cell|Ctrl+Shift+M;-;"
                    "Insert Code Cell Above|Alt+Shift+Enter;Insert Code Cell Below|Alt+Enter;Move Cell Up|Alt+Up;"
                    "Move Cell Down|Alt+Down;-;Delete Cell|Alt+Delete;");
    g_free(text);
    gtk_popover_popdown(GTK_POPOVER(popover));
    ipynb_test_spin(20);
    g_assert_null(popover_of(t));
    count_at = 3;
    right_click(t, 2);
    text = entries(popover_of(t));
    g_assert_cmpstr(text, ==,
                    "Run Cells|Ctrl+Enter;Run This Cell and the Ones Below|;-;Copy Cells|Ctrl+Shift+C;"
                    "Cut Cells|Ctrl+Shift+X;Paste Cells Below|Ctrl+Shift+V;Merge Cells|Ctrl+Shift+M;-;"
                    "Insert Code Cell Above|Alt+Shift+Enter;Insert Code Cell Below|Alt+Enter;Move Cells Up|Alt+Up;"
                    "Move Cells Down|Alt+Down;-;Delete Cells|Alt+Delete;");
    g_free(text);
    gtk_popover_popdown(GTK_POPOVER(popover_of(t)));
    ipynb_test_spin(20);
    assert_calls("");
    count_at = 1;
    choose(t, 2, "Run Cell");
    assert_calls("ipynb_run_range(2)");
    choose(t, 0, "Run This Cell and the Ones Below");
    assert_calls("ipynb_run_from(0)");
    choose(t, 3, "Copy Cell");
    assert_calls("ipynb_select_copy(3)");
    choose(t, 3, "Cut Cell");
    assert_calls("ipynb_select_cut(3)");
    choose(t, 1, "Paste Cells Below");
    assert_calls("ipynb_select_paste(1)");
    choose(t, 1, "Merge with the Next Cell");
    assert_calls("ipynb_select_merge(1)");
    choose(t, 2, "Insert Code Cell Above");
    assert_calls("clear insert(2,0)");
    choose(t, 2, "Insert Code Cell Below");
    assert_calls("clear insert(3,0)");
    choose(t, 2, "Move Cell Up");
    assert_calls("move(2,-1)");
    choose(t, 2, "Move Cell Down");
    assert_calls("move(2,1)");
    choose(t, 0, "Delete Cell");
    assert_calls("ipynb_select_delete(0)");
    /* The tab closed: no menu; closed while it shows: the entry does nothing */
    t->closed = TRUE;
    right_click(t, 1);
    g_assert_null(popover_of(t));
    t->closed = FALSE;
    right_click(t, 1);
    t->closed = TRUE;
    g_signal_emit_by_name(entry(popover_of(t), "Delete Cell"), "clicked");
    ipynb_test_spin(20);
    assert_calls("");
    g_assert_null(popover_of(t));
    gtk_window_destroy(GTK_WINDOW(win));
}

static gchar* extra_menu(GtkWidget* view) {
    GMenuModel* menu = gtk_text_view_get_extra_menu(GTK_TEXT_VIEW(view));
    g_assert_nonnull(menu);
    g_assert_cmpint(g_menu_model_get_n_items(menu), ==, 1);
    GMenuModel* section = g_menu_model_get_item_link(menu, 0, G_MENU_LINK_SECTION);
    g_assert_nonnull(section);
    gchar *label = NULL, *action = NULL;
    g_menu_model_get_item_attribute(section, 0, G_MENU_ATTRIBUTE_LABEL, "s", &label);
    g_menu_model_get_item_attribute(section, 0, G_MENU_ATTRIBUTE_ACTION, "s", &action);
    gchar* text = g_strdup_printf("%s %s", label, action);
    g_free(label);
    g_free(action);
    g_object_unref(section);
    return text;
}

static void test_split(void) {
    if (no_display()) return;
    GtkWidget* win;
    IpynbTab* t = ipynb_test_tab(IPYNB_TEST_DOC, &win);
    for (guint i = 0; i < t->views->len; i++) ipynb_menu_add_text(t, i, g_ptr_array_index(t->views, i));
    gchar* text = extra_menu(g_ptr_array_index(t->views, 3));
    g_assert_cmpstr(text, ==, "Split Cell cell.split");
    g_free(text);
    /* "x = 1\ny = 2" split at the start of its second line */
    GtkWidget* view = g_ptr_array_index(t->views, 3);
    GtkTextBuffer* buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(view));
    GtkTextIter at;
    gtk_text_buffer_get_iter_at_offset(buffer, &at, 6);
    gtk_text_buffer_place_cursor(buffer, &at);
    guint n = ipynb_doc_n_cells(t->doc);
    gtk_widget_activate_action(view, "cell.split", NULL);
    g_assert_cmpuint(ipynb_doc_n_cells(t->doc), ==, n + 1);
    gchar* first = ipynb_doc_cell_source(t->doc, 3);
    gchar* second = ipynb_doc_cell_source(t->doc, 4);
    g_assert_cmpstr(first, ==, "x = 1");
    g_assert_cmpstr(second, ==, "y = 2");
    g_free(first);
    g_free(second);
    assert_calls("status(Modified,0) ipynb_tab_queue_rebuild(4)");
    g_assert_true(t->dirty);
    /* A Markdown cell being edited: no longer once split */
    g_hash_table_add(t->editing, GUINT_TO_POINTER(ipynb_doc_cell_key(t->doc, 0)));
    view = g_ptr_array_index(t->views, 0);
    buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(view));
    gtk_text_buffer_get_iter_at_offset(buffer, &at, 8);
    gtk_text_buffer_place_cursor(buffer, &at);
    gtk_widget_activate_action(view, "cell.split", NULL);
    g_assert_false(g_hash_table_contains(t->editing, GUINT_TO_POINTER(ipynb_doc_cell_key(t->doc, 1))));
    g_assert_cmpuint(g_hash_table_size(t->editing), ==, 0);
    assert_calls("status(Modified,0) ipynb_tab_queue_rebuild(1)");
    /* At the very start: nothing to split */
    view = g_ptr_array_index(t->views, 2);
    buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(view));
    gtk_text_buffer_get_start_iter(buffer, &at);
    gtk_text_buffer_place_cursor(buffer, &at);
    n = ipynb_doc_n_cells(t->doc);
    gtk_widget_activate_action(view, "cell.split", NULL);
    assert_calls("status(Nothing to split here,0)");
    g_assert_cmpuint(ipynb_doc_n_cells(t->doc), ==, n);
    /* Closed: nothing */
    t->closed = TRUE;
    gtk_widget_activate_action(view, "cell.split", NULL);
    assert_calls("");
    g_source_remove(t->save_source); /* the save after the splits */
    gtk_window_destroy(GTK_WINDOW(win));
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/ipynb_menu/cell_menu", test_cell_menu);
    g_test_add_func("/ipynb_menu/split", test_split);
    return g_test_run();
}
