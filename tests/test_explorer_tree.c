/* Unit tests of explorer_tree (rust/lookin/src/explorer/explorer_tree.rs):
 * visible rows and positions, selection and its signal (again on the same
 * row), expansion by the API and by the expander (row-toggled), collapsing
 * moving the selection to the collapsed row, the row widgets (inline
 * badge, git class, badge label), activation after the click, swapping
 * states, rows removed, scrolling and the page size, row_at. Needs a
 * display: skipped without one. */
#include "explorer/explorer_tree.h"
#include "display_test.h"

#include <string.h>

static GString* events;

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

static void on_selection(ExplorerTree* tree, gpointer data) {
    (void)data;
    ExplorerRow* row = explorer_tree_get_selected(tree);
    g_string_append_printf(events, "[sel %s]", row != NULL ? row->name : "-");
}

static void on_toggled(ExplorerTree* tree, ExplorerRow* row, gboolean expanded, gpointer data) {
    (void)tree;
    (void)data;
    g_string_append_printf(events, "[toggled %s %d]", row->name, expanded);
}

static void on_activated(ExplorerTree* tree, ExplorerRow* row, gpointer data) {
    (void)tree;
    (void)data;
    g_string_append_printf(events, "[activated %s]", row->name);
}

static ExplorerTree* new_tree(void) {
    ExplorerTree* tree = explorer_tree_new();
    g_assert_true(EXPLORER_IS_TREE(tree));
    g_signal_connect(tree, "selection-changed", G_CALLBACK(on_selection), NULL);
    g_signal_connect(tree, "row-toggled", G_CALLBACK(on_toggled), NULL);
    g_signal_connect(tree, "row-activated", G_CALLBACK(on_activated), NULL);
    if (events == NULL) events = g_string_new(NULL);
    g_string_truncate(events, 0);
    return tree;
}

/* a (b (c, d), e), f */
static void fill(ExplorerTree* tree, ExplorerRow** rows) {
    ExplorerRow* root = explorer_tree_get_root(tree);
    rows[0] = explorer_row_append_container(root, "dir", "a", "a", "/a");
    rows[1] = explorer_row_append_container(rows[0], "dir", "b", "b", "/a/b");
    rows[2] = explorer_row_append(rows[1], "file", "c", "c", "/a/b/c");
    rows[3] = explorer_row_append(rows[1], "file", "d", "d", "/a/b/d");
    rows[4] = explorer_row_append(rows[0], "file", "e", "e", "/a/e");
    rows[5] = explorer_row_append(root, "file", "f", "f", "/f");
}

static void test_rows(void) {
    if (no_display()) return;
    ExplorerTree* tree = new_tree();
    ExplorerRow* r[6];
    fill(tree, r);
    g_assert_true(GTK_IS_LIST_VIEW(explorer_tree_get_widget(tree)));
    g_assert_true(explorer_tree_get_root(tree)->is_root);
    g_assert_cmpuint(explorer_tree_n_visible(tree), ==, 2);
    g_assert_true(explorer_tree_visible_row(tree, 1) == r[5]);
    g_assert_null(explorer_tree_visible_row(tree, 2));
    g_assert_cmpint(explorer_tree_position(tree, r[2]), ==, -1);
    g_assert_cmpint(explorer_tree_position(tree, NULL), ==, -1);
    g_assert_false(explorer_tree_select(tree, r[2]));
    g_assert_cmpstr(events->str, ==, "");

    /* expand_to: every ancestor, toggled outermost first */
    explorer_tree_expand_to(tree, r[3]);
    g_assert_cmpstr(events->str, ==, "[toggled a 1][toggled b 1]");
    g_assert_cmpuint(explorer_tree_n_visible(tree), ==, 6);
    g_assert_cmpint(explorer_tree_position(tree, r[3]), ==, 3);
    g_assert_cmpint(explorer_tree_position(tree, r[5]), ==, 5);
    g_assert_true(explorer_tree_is_expanded(tree, r[1]));
    g_assert_false(explorer_tree_is_expanded(tree, r[2]));
    g_string_truncate(events, 0);

    /* A leaf or an unchanged row: nothing */
    explorer_tree_set_expanded(tree, r[2], TRUE);
    explorer_tree_set_expanded(tree, r[0], TRUE);
    g_assert_cmpstr(events->str, ==, "");

    g_assert_true(explorer_tree_select(tree, r[3]));
    g_assert_cmpstr(events->str, ==, "[sel d]");
    g_assert_true(explorer_tree_select(tree, r[3]));
    g_assert_cmpstr(events->str, ==, "[sel d][sel d]");
    g_string_truncate(events, 0);

    /* Collapsing an ancestor of the selection selects it */
    explorer_tree_toggle_expanded(tree, r[0]);
    g_assert_cmpuint(explorer_tree_n_visible(tree), ==, 2);
    g_assert_true(explorer_tree_get_selected(tree) == r[0]);
    g_assert_nonnull(strstr(events->str, "[sel a][toggled a 0]"));
    g_string_truncate(events, 0);

    explorer_tree_unselect_all(tree);
    g_assert_null(explorer_tree_get_selected(tree));
    g_assert_cmpstr(events->str, ==, "[sel -]");
    g_string_truncate(events, 0);

    explorer_tree_set_expanded(tree, r[0], TRUE);
    g_string_truncate(events, 0);

    /* collapse_all: the top-level rows */
    explorer_tree_collapse_all(tree);
    g_assert_cmpstr(events->str, ==, "[toggled a 0]");
    g_assert_false(explorer_tree_is_expanded(tree, r[1])); /* hidden */
    g_string_truncate(events, 0);

    /* Contains: no longer after a removal */
    g_assert_true(explorer_tree_contains(tree, r[4]));
    g_object_ref(r[4]);
    explorer_row_remove(r[4]);
    g_assert_false(explorer_tree_contains(tree, r[4]));
    g_assert_false(explorer_tree_contains(tree, NULL));
    g_object_unref(r[4]);

    explorer_tree_clear(tree);
    g_assert_cmpuint(explorer_tree_n_visible(tree), ==, 0);
    g_object_unref(tree);
}

static GtkWidget* label_of(GtkWidget* w, const gchar* cls) {
    if (GTK_IS_LABEL(w) && gtk_widget_has_css_class(w, cls)) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* found = label_of(c, cls);
        if (found != NULL) return found;
    }
    return NULL;
}

/* The row widget (expander) of row: the one row_at() finds at its middle */
static GtkWidget* row_widget(GtkWidget* view, ExplorerRow* row) {
    for (GtkWidget* c = gtk_widget_get_first_child(view); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* exp = gtk_widget_get_first_child(c);
        if (exp != NULL && g_object_get_data(G_OBJECT(exp), "explorer-row") == row) return exp;
    }
    return NULL;
}

static void test_widgets(void) {
    if (no_display()) return;
    ExplorerTree* tree = new_tree();
    ExplorerRow* root = explorer_tree_get_root(tree);
    ExplorerRow* file = explorer_row_append(root, "file", "m.c", "m <&>.c", "/m.c");
    explorer_row_set_icon_name(file, "m.c");
    explorer_row_set_badge(file, "<span weight=\"bold\">M</span>");
    ExplorerRow* bm = explorer_row_append(root, "bookmark", "bm", "Mark", "/t");
    explorer_row_set_glyph(bm, "folder");
    explorer_row_set_badge(bm, "<i>/t</i>");
    ExplorerRow* plain = explorer_row_append(root, "file", "p", "p", "/p");
    explorer_row_set_badge(plain, "<b>?</b>");
    ExplorerRow* dir = explorer_row_append_container(root, "dir", "dir", "dir", "/dir");
    explorer_row_append(dir, "file", "in", "in", "/dir/in");
    GtkWidget* view = explorer_tree_get_widget(tree);
    GtkWidget* scroll = gtk_scrolled_window_new();
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), view);
    gtk_widget_set_size_request(scroll, 300, 200);
    GtkWidget* win = display_test_window(scroll);
    spin(100);

    GtkWidget* w = row_widget(view, file);
    g_assert_nonnull(w);
    GtkWidget* name = label_of(w, "row-name");
    GtkWidget* badge = label_of(w, "row-badge");
    g_assert_cmpstr(gtk_label_get_label(GTK_LABEL(name)), ==, "m &lt;&amp;&gt;.c");
    g_assert_true(gtk_widget_has_css_class(name, "git-modified"));
    g_assert_true(gtk_widget_get_visible(badge));
    g_assert_cmpstr(gtk_label_get_label(GTK_LABEL(badge)), ==, "<span weight=\"bold\">M</span>");
    g_assert_cmpint(gtk_label_get_max_width_chars(GTK_LABEL(badge)), ==, 8);
    /* A change redraws: deleted */
    explorer_row_set_badge(file, "<b>D</b>");
    g_assert_false(gtk_widget_has_css_class(name, "git-modified"));
    g_assert_true(gtk_widget_has_css_class(name, "git-deleted"));
    explorer_row_set_badge(file, "");
    g_assert_false(gtk_widget_has_css_class(name, "git-deleted"));
    g_assert_false(gtk_widget_get_visible(badge));

    /* A bookmark: the target after the name, in the same label */
    w = row_widget(view, bm);
    name = label_of(w, "row-name");
    badge = label_of(w, "row-badge");
    g_assert_cmpstr(gtk_label_get_label(GTK_LABEL(name)), ==, "Mark  <i>/t</i>");
    g_assert_false(gtk_widget_get_visible(badge));
    /* No git class for an unknown letter */
    w = row_widget(view, plain);
    g_assert_false(gtk_widget_has_css_class(label_of(w, "row-name"), "git-added"));
    g_assert_true(gtk_widget_get_visible(label_of(w, "row-badge")));

    /* row_at: the row in the middle of its widget */
    graphene_point_t in = GRAPHENE_POINT_INIT(10, 5), at;
    GtkWidget* bw = row_widget(view, bm);
    g_assert_true(gtk_widget_compute_point(bw, view, &in, &at));
    g_assert_true(explorer_tree_row_at(tree, at.x, at.y) == bm);
    g_assert_null(explorer_tree_row_at(tree, 10, 190));

    /* The expander (as a click, bound rows only): row-toggled too */
    GtkSelectionModel* sel = gtk_list_view_get_model(GTK_LIST_VIEW(view));
    GtkTreeListModel* model = GTK_TREE_LIST_MODEL(gtk_single_selection_get_model(GTK_SINGLE_SELECTION(sel)));
    GtkTreeListRow* lr = gtk_tree_list_model_get_row(model, 3);
    g_string_truncate(events, 0);
    gtk_tree_list_row_set_expanded(lr, TRUE);
    g_assert_cmpstr(events->str, ==, "[toggled dir 1]");
    gtk_tree_list_row_set_expanded(lr, FALSE);
    g_assert_cmpstr(events->str, ==, "[toggled dir 1][toggled dir 0]");
    g_object_unref(lr);
    g_string_truncate(events, 0);

    /* Activation: after the click, in an idle */
    g_signal_emit_by_name(view, "activate", 1u);
    g_assert_cmpstr(events->str, ==, "");
    spin(50);
    g_assert_cmpstr(events->str, ==, "[activated bm]");

    gtk_window_destroy(GTK_WINDOW(win));
    spin(20);
    g_object_unref(tree);
}

static void test_swap_scroll(void) {
    if (no_display()) return;
    ExplorerTree* tree = new_tree();
    ExplorerRow* root = explorer_tree_get_root(tree);
    for (gint i = 0; i < 60; i++) {
        gchar* n = g_strdup_printf("n%d", i);
        explorer_row_append(root, "file", n, n, n);
        g_free(n);
    }
    GtkWidget* view = explorer_tree_get_widget(tree);
    GtkWidget* scroll = gtk_scrolled_window_new();
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), view);
    gtk_widget_set_size_request(scroll, 200, 150);
    GtkWidget* win = display_test_window(scroll);
    spin(100);
    GtkAdjustment* vadj = gtk_scrollable_get_vadjustment(GTK_SCROLLABLE(view));
    gdouble h = gtk_adjustment_get_upper(vadj) / 60;
    g_assert_cmpfloat(h, >, 0);
    gint page = explorer_tree_page_rows(tree);
    g_assert_cmpint(page, ==, (gint)(gtk_adjustment_get_page_size(vadj) / h));
    ExplorerRow* r30 = explorer_tree_visible_row(tree, 30);
    explorer_tree_scroll_to(tree, r30, 0.0);
    g_assert_cmpfloat_with_epsilon(gtk_adjustment_get_value(vadj), 30 * h, 0.01);
    explorer_tree_scroll_to(tree, r30, 1.0);
    g_assert_cmpfloat_with_epsilon(gtk_adjustment_get_value(vadj), 31 * h - gtk_adjustment_get_page_size(vadj), 0.01);
    explorer_tree_scroll_to(tree, explorer_tree_visible_row(tree, 0), 1.0);
    g_assert_cmpfloat(gtk_adjustment_get_value(vadj), ==, 0);
    explorer_tree_scroll_to(tree, explorer_tree_visible_row(tree, 59), 0.0);
    g_assert_cmpfloat_with_epsilon(gtk_adjustment_get_value(vadj), gtk_adjustment_get_upper(vadj) - gtk_adjustment_get_page_size(vadj), 0.01);
    explorer_tree_select(tree, r30);
    explorer_tree_scroll_to(tree, r30, 0.0);
    spin(50);
    gdouble before = gtk_adjustment_get_value(vadj);
    g_string_truncate(events, 0);

    /* Swapped out: an empty tree, without "selection-changed" */
    ExplorerTreeState* st = explorer_tree_swap_state(tree, NULL);
    g_assert_nonnull(st);
    g_assert_cmpuint(explorer_tree_n_visible(tree), ==, 0);
    g_assert_null(explorer_tree_get_selected(tree));
    g_assert_true(explorer_tree_get_root(tree) != root);
    explorer_row_append(explorer_tree_get_root(tree), "file", "other", "other", "other");
    spin(100);
    /* Back: rows, selection and scroll position */
    ExplorerTreeState* other = explorer_tree_swap_state(tree, st);
    g_assert_cmpstr(events->str, ==, "");
    g_assert_true(explorer_tree_get_root(tree) == root);
    g_assert_true(explorer_tree_get_selected(tree) == r30);
    gint64 end = g_get_monotonic_time() + 2 * G_USEC_PER_SEC;
    while (gtk_adjustment_get_value(vadj) != before && g_get_monotonic_time() < end) spin(10);
    g_assert_cmpfloat(gtk_adjustment_get_value(vadj), ==, before);
    /* The selection signal follows the swapped-in content */
    explorer_tree_select(tree, explorer_tree_visible_row(tree, 2));
    g_assert_cmpstr(events->str, ==, "[sel n2]");
    explorer_tree_state_free(other);
    explorer_tree_state_free(NULL);
    gtk_window_destroy(GTK_WINDOW(win));
    spin(20);
    g_object_unref(tree);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/explorer_tree/rows", test_rows);
    g_test_add_func("/explorer_tree/widgets", test_widgets);
    g_test_add_func("/explorer_tree/swap_scroll", test_swap_scroll);
    return g_test_run();
}
