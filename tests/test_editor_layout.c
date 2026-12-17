/* Unit tests of editor_layout (rust/lookin/src/workspace/editor_layout.rs)
 * on the real editor modules (editor tabs, notebooks, splits) and terminal
 * panel (VTE terminals, their "shell" a fake that waits): the panel's
 * shape captured as text (files marker, terminal and tool tabs, splits,
 * "" when not dedicated), the tool pages' places, the counts, the shape
 * applied (tabs spread over the files panes by their source pane, the
 * split's share kept on the paned, a terminal from spare, two views of a
 * file in one pane: one closed), the tool pages placed in the preview
 * (its front tab kept), snapshots restored (splits, notebooks, order,
 * current pages, last focused tab) and compared (same_panes), file tabs
 * back in the pane of their rank, spare terminals taken in order. Needs a
 * display and VTE: skipped without. */
#include "workspace/editor_layout.h"
#include "editor/editor.h"
#include "terminal/terminal.h"
#include "terminal/terminal_private.h"
#include "widgets/dialog.h"
#include "display_test.h"
#include <glib/gstdio.h>
#include <math.h>

#ifdef HAVE_VTE

static AppData* app;
static GtkWidget* win;
static gchar* dir;

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

static void setup(void) {
    dir = g_dir_make_tmp("test-editor-layout-XXXXXX", NULL);
    gchar* shell = g_build_filename(dir, "shell", NULL);
    g_assert_true(g_file_set_contents(shell, "#!/bin/sh\nexec sleep 600\n", -1, NULL));
    g_chmod(shell, 0755);
    g_setenv("SHELL", shell, TRUE);
    g_free(shell);
    app = g_new0(AppData, 1);
    app->base_dir = g_strdup(dir);
    app->num_workspaces = 1;
    app->default_editor_mode = EDITOR_MODE_NOTEPAD;
    app->text_view = gtk_text_view_new();
    app->buffer = g_object_ref(gtk_text_view_get_buffer(GTK_TEXT_VIEW(app->text_view)));
    app->notebook = gtk_notebook_new();
    gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), gtk_label_new("preview"), gtk_label_new("Preview"));
    app->viewer_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_widget_set_hexpand(app->viewer_box, TRUE);
    gtk_box_append(GTK_BOX(app->viewer_box), app->notebook);
    gtk_box_append(GTK_BOX(app->viewer_box), app->text_view);
    app->editor_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_widget_set_hexpand(app->editor_box, TRUE);
    app->term_scroll = gtk_scrolled_window_new();
    GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    gtk_box_append(GTK_BOX(box), app->viewer_box);
    gtk_box_append(GTK_BOX(box), app->editor_box);
    gtk_box_append(GTK_BOX(box), app->term_scroll);
    terminal_init(app, app->term_scroll);
    terminal_workspace_init(app, &app->workspaces[0]);
    win = display_test_window(app_dialog_window_overlay_new(box));
    gtk_window_set_default_size(GTK_WINDOW(win), 900, 500);
    app->window = GTK_WINDOW(win);
    app->editor_dedicated = TRUE;
    app->editor_notebook = editor_notebook_new(app);
    gtk_box_append(GTK_BOX(app->editor_box), app->editor_notebook);
}

static void teardown(void) {
    editor_free_tabs(app, app->editors, TRUE);
    app->editors = NULL;
    app->workspaces[0].editors = NULL;
    gtk_window_destroy(GTK_WINDOW(win));
    app->term_scroll = NULL;
    spin(30);
    terminal_free(app);
    g_object_unref(app->buffer);
    g_free(app->base_dir);
    g_free(app);
    gchar* cmd = g_strdup_printf("rm -rf '%s'", dir);
    g_assert_cmpint(system(cmd), ==, 0);
    g_free(cmd);
    g_free(dir);
}

static GtkNotebook* root(void) {
    return GTK_NOTEBOOK(app->editor_notebook);
}

static EditorTab* tab_in(GtkNotebook* nb) {
    return editor_open_untitled(app, nb, EDITOR_MODE_NOTEPAD);
}

static GtkWidget* tool_page(GtkNotebook* nb, const gchar* key) {
    GtkWidget* p = gtk_label_new(key);
    editor_page_set_movable(p);
    editor_page_set_layout_key(p, key);
    gtk_notebook_append_page(nb, p, gtk_label_new(key));
    return p;
}

static void assert_shape(const gchar* pattern) {
    gchar* got = editor_layout_capture(app);
    if (!g_regex_match_simple(pattern, got, 0, 0)) {
        g_printerr("capture %s, not %s\n", got, pattern);
        g_assert_not_reached();
    }
    g_free(got);
}

/* The notebook holding page */
static GtkNotebook* holder(GtkWidget* page) {
    GtkWidget* parent = gtk_widget_get_parent(page);
    return parent != NULL ? GTK_NOTEBOOK(gtk_widget_get_ancestor(parent, GTK_TYPE_NOTEBOOK)) : NULL;
}

static void test_capture(void) {
    if (no_display()) return;
    setup();
    gchar* t = editor_layout_capture(app);
    g_assert_cmpstr(t, ==, ""); /* nothing in the panel */
    g_free(t);
    tab_in(root());
    GtkWidget* right = editor_notebook_split(app, root(), FALSE);
    g_assert_nonnull(right);
    GtkWidget* vte = terminal_add_tab(app, root());
    g_assert_nonnull(vte);
    tool_page(GTK_NOTEBOOK(right), "build");
    tab_in(GTK_NOTEBOOK(right));
    tool_page(GTK_NOTEBOOK(app->notebook), "problems");
    spin(50);
    assert_shape("^H:0\\.[0-9]{3}\\(\\[0,t\\],\\[0,o\\]\\)$");
    t = editor_layout_capture_tools(app);
    g_assert_cmpstr(t, ==, "problems=p;build=e1");
    g_free(t);
    g_assert_cmpuint(editor_layout_file_count(app), ==, 2);
    g_assert_cmpuint(editor_layout_terminal_count(app), ==, 1);
    g_assert_cmpuint(editor_layout_file_count(NULL), ==, 0);
    g_assert_cmpuint(editor_layout_terminal_count(NULL), ==, 0);
    /* A canvas-like page counts as a file, a fixed page not at all */
    GtkWidget* other = gtk_label_new("canvas");
    editor_page_set_movable(other);
    gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), other, gtk_label_new("Canvas"));
    gtk_notebook_append_page(GTK_NOTEBOOK(right), gtk_label_new("fixed"), gtk_label_new("Fixed"));
    g_assert_cmpuint(editor_layout_file_count(app), ==, 3);
    app->editor_dedicated = FALSE;
    t = editor_layout_capture(app);
    g_assert_cmpstr(t, ==, "");
    g_free(t);
    t = editor_layout_capture_tools(app);
    g_assert_cmpstr(t, ==, "problems=p"); /* the panel is not shown */
    g_free(t);
    t = editor_layout_capture(NULL);
    g_assert_cmpstr(t, ==, "");
    g_free(t);
    g_assert_cmpuint(editor_layout_wanted_terminals("H:0.500([t,t],V:0.300([0,t],[o]))"), ==, 3);
    g_assert_cmpuint(editor_layout_wanted_terminals(NULL), ==, 0);
    g_assert_cmpuint(editor_layout_wanted_terminals("garbage("), ==, 0);
    teardown();
}

static void test_apply(void) {
    if (no_display()) return;
    setup();
    EditorTab* a = tab_in(root());
    EditorTab* b = tab_in(root());
    EditorTab* c = tab_in(root());
    GtkWidget* vte = terminal_add_tab(app, root());
    spin(30);
    /* Three files panes: each takes a tab (not the current one first) */
    editor_layout_apply(app, "H:0.300([0],V:0.600([0],[0,t]))");
    spin(30);
    GtkWidget* top = gtk_widget_get_first_child(app->editor_box);
    g_assert_true(GTK_IS_PANED(top));
    gdouble* frac = g_object_get_data(G_OBJECT(top), "term-paned-frac");
    g_assert_nonnull(frac);
    g_assert_cmpfloat(fabs(*frac - 0.3), <, 1e-9);
    GtkNotebook* na = GTK_NOTEBOOK(a->nb);
    GtkNotebook* nb = GTK_NOTEBOOK(b->nb);
    GtkNotebook* nc = GTK_NOTEBOOK(c->nb);
    g_assert_true(na != nb && nb != nc && na != nc);
    g_assert_true(holder(vte) == GTK_NOTEBOOK(gtk_paned_get_end_child(GTK_PANED(gtk_paned_get_end_child(GTK_PANED(top))))));
    g_assert_cmpuint(editor_layout_terminal_count(app), ==, 1);
    /* Back to one pane: everything in it, the terminal stacked after the files */
    editor_layout_apply(app, "[0]");
    spin(30);
    g_assert_true(GTK_IS_NOTEBOOK(gtk_widget_get_first_child(app->editor_box)));
    g_assert_true(holder(vte) == GTK_NOTEBOOK(a->nb));
    g_assert_true(a->nb == b->nb && b->nb == c->nb);
    g_assert_cmpint(gtk_notebook_get_n_pages(GTK_NOTEBOOK(a->nb)), ==, 4);
    /* A terminal tab wanted: one from spare first */
    GtkWidget* held = terminal_detach_tab(vte);
    g_assert_nonnull(held);
    GPtrArray* spare = g_ptr_array_new_with_free_func(g_object_unref);
    g_ptr_array_add(spare, held);
    editor_layout_apply_spare(app, "V:0.500([0],[t])", spare, NULL);
    spin(30);
    g_assert_cmpuint(spare->len, ==, 0);
    g_assert_nonnull(holder(held));
    g_assert_true(holder(held) != GTK_NOTEBOOK(a->nb));
    g_ptr_array_unref(spare);
    /* Invalid text: nothing changes */
    editor_layout_apply(app, "garbage(");
    editor_layout_apply(NULL, "[0]");
    g_assert_true(GTK_IS_PANED(gtk_widget_get_first_child(app->editor_box)));
    teardown();
}

static void test_two_views(void) {
    if (no_display()) return;
    setup();
    EditorTab* a = tab_in(root());
    GtkWidget* right = editor_notebook_split(app, root(), FALSE);
    EditorTab* v = editor_add_view(app, a, GTK_NOTEBOOK(right));
    g_assert_nonnull(v);
    g_assert_cmpuint(g_list_length(app->editors), ==, 2);
    app->last_focused_editor = v;
    /* With spare (a preview): both stay */
    GPtrArray* spare = g_ptr_array_new_with_free_func(g_object_unref);
    editor_layout_apply_spare(app, "[0]", spare, NULL);
    g_assert_cmpuint(g_list_length(app->editors), ==, 2);
    g_ptr_array_unref(spare);
    /* Applied: the second view of the file closes, the focus goes to the first */
    editor_layout_apply(app, "[0]");
    spin(30);
    g_assert_cmpuint(g_list_length(app->editors), ==, 1);
    g_assert_true(app->last_focused_editor == a);
    teardown();
}

static void test_place_tools(void) {
    if (no_display()) return;
    setup();
    GtkWidget* front = gtk_label_new("front");
    gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), front, gtk_label_new("Front"));
    gtk_notebook_set_current_page(GTK_NOTEBOOK(app->notebook), 1);
    tab_in(root());
    GtkWidget* p = tool_page(root(), "problems");
    GtkWidget* q = tool_page(root(), "build");
    editor_layout_place_tools(app, "problems=p;build=e0");
    g_assert_true(holder(p) == GTK_NOTEBOOK(app->notebook));
    g_assert_true(holder(q) == root());
    g_assert_cmpint(gtk_notebook_get_current_page(GTK_NOTEBOOK(app->notebook)), ==, 1);
    g_assert_cmpint(gtk_notebook_page_num(GTK_NOTEBOOK(app->notebook), p), ==, 2);
    /* Applied with tools: the preview's tool page goes to its pane */
    editor_layout_apply_spare(app, "H:0.500([0],[o])", NULL, "problems=e1");
    spin(30);
    GtkWidget* top = gtk_widget_get_first_child(app->editor_box);
    g_assert_true(GTK_IS_PANED(top));
    g_assert_true(holder(p) == GTK_NOTEBOOK(gtk_paned_get_end_child(GTK_PANED(top))));
    editor_layout_place_tools(app, NULL);
    editor_layout_place_tools(app, "");
    g_assert_true(holder(p) == GTK_NOTEBOOK(gtk_paned_get_end_child(GTK_PANED(top))));
    teardown();
}

static void test_snapshot(void) {
    if (no_display()) return;
    setup();
    EditorTab* a = tab_in(root());
    EditorTab* b = tab_in(root());
    GtkWidget* right = editor_notebook_split(app, root(), TRUE);
    EditorTab* c = tab_in(GTK_NOTEBOOK(right));
    GtkWidget* vte = terminal_add_tab(app, GTK_NOTEBOOK(right));
    EditorTab* d = tab_in(GTK_NOTEBOOK(app->notebook));
    gtk_notebook_set_current_page(root(), 0);
    gtk_notebook_set_current_page(GTK_NOTEBOOK(right), 0);
    app->last_focused_editor = b;
    spin(30);
    EditorSnapshot* s0 = editor_layout_snapshot(app);
    EditorSnapshot* same = editor_layout_snapshot(app);
    g_assert_true(editor_snapshot_same_panes(s0, same));
    g_assert_true(editor_snapshot_same_panes(s0, s0));
    g_assert_false(editor_snapshot_same_panes(s0, NULL));
    /* Everything in one pane, reordered */
    editor_layout_apply(app, "[0,t]");
    spin(30);
    editor_move_tab_to(app, d, root(), 0, FALSE);
    app->last_focused_editor = c;
    EditorSnapshot* s1 = editor_layout_snapshot(app);
    g_assert_false(editor_snapshot_same_panes(s0, s1));
    /* Put back as taken */
    editor_layout_restore(app, s0, NULL);
    spin(30);
    GtkWidget* top = gtk_widget_get_first_child(app->editor_box);
    g_assert_true(GTK_IS_PANED(top));
    g_assert_cmpint(gtk_orientable_get_orientation(GTK_ORIENTABLE(top)), ==, GTK_ORIENTATION_VERTICAL);
    GtkNotebook* first = GTK_NOTEBOOK(gtk_paned_get_start_child(GTK_PANED(top)));
    GtkNotebook* second = GTK_NOTEBOOK(gtk_paned_get_end_child(GTK_PANED(top)));
    g_assert_true(holder(a->container) == first && holder(b->container) == first);
    g_assert_cmpint(gtk_notebook_page_num(first, a->container), ==, 0);
    g_assert_cmpint(gtk_notebook_page_num(first, b->container), ==, 1);
    g_assert_cmpint(gtk_notebook_get_current_page(first), ==, 0);
    g_assert_true(holder(c->container) == second && holder(vte) == second);
    g_assert_true(holder(d->container) == GTK_NOTEBOOK(app->notebook));
    g_assert_true(app->last_focused_editor == b);
    EditorSnapshot* s2 = editor_layout_snapshot(app);
    g_assert_true(editor_snapshot_same_panes(s0, s2));
    /* A terminal not in the snapshot goes to spare with one */
    GtkWidget* extra = terminal_add_tab(app, first);
    GPtrArray* spare = g_ptr_array_new_with_free_func(g_object_unref);
    editor_layout_restore(app, s0, spare);
    g_assert_cmpuint(spare->len, ==, 1);
    g_assert_true(g_ptr_array_index(spare, 0) == extra);
    g_assert_null(gtk_widget_get_parent(extra));
    g_ptr_array_unref(spare);
    editor_layout_restore(app, NULL, NULL);
    editor_snapshot_free(s0);
    editor_snapshot_free(same);
    editor_snapshot_free(s1);
    editor_snapshot_free(s2);
    editor_snapshot_free(NULL);
    teardown();
}

/* Each file tab goes back to the pane of its rank; the spare terminals are
 * taken first to last; a snapshot puts the order of a notebook's tabs back */
static void test_ranks_spares_order(void) {
    if (no_display()) return;
    setup();
    EditorTab* a = tab_in(root());
    GtkWidget* right = editor_notebook_split(app, root(), FALSE);
    EditorTab* b = tab_in(GTK_NOTEBOOK(right));
    EditorTab* c = tab_in(GTK_NOTEBOOK(right));
    editor_layout_apply(app, "H:0.500([0],[0])");
    spin(30);
    GtkWidget* top = gtk_widget_get_first_child(app->editor_box);
    g_assert_true(GTK_IS_PANED(top));
    GtkNotebook* first = GTK_NOTEBOOK(gtk_paned_get_start_child(GTK_PANED(top)));
    GtkNotebook* second = GTK_NOTEBOOK(gtk_paned_get_end_child(GTK_PANED(top)));
    g_assert_true(holder(a->container) == first);
    g_assert_true(holder(b->container) == second && holder(c->container) == second);
    /* Two terminals out of a snapshot go to spare, then come back in that order */
    EditorSnapshot* s0 = editor_layout_snapshot(app);
    GtkWidget* x = terminal_add_tab(app, first);
    GtkWidget* y = terminal_add_tab(app, first);
    GPtrArray* spare = g_ptr_array_new_with_free_func(g_object_unref);
    editor_layout_restore(app, s0, spare);
    g_assert_cmpuint(spare->len, ==, 2);
    GtkWidget* taken = g_ptr_array_index(spare, 0);
    GtkWidget* left = g_ptr_array_index(spare, 1);
    g_assert_true((taken == x && left == y) || (taken == y && left == x));
    editor_layout_apply_spare(app, "[0,t]", spare, NULL);
    spin(30);
    g_assert_cmpuint(spare->len, ==, 1);
    g_assert_true(g_ptr_array_index(spare, 0) == left);
    g_assert_nonnull(gtk_widget_get_parent(taken));
    g_ptr_array_unref(spare);
    editor_snapshot_free(s0);
    /* The order of the preview's tabs put back */
    EditorTab* d = tab_in(GTK_NOTEBOOK(app->notebook));
    EditorTab* e = tab_in(GTK_NOTEBOOK(app->notebook));
    GtkNotebook* pv = GTK_NOTEBOOK(app->notebook);
    gint pd = gtk_notebook_page_num(pv, d->container);
    gint pe = gtk_notebook_page_num(pv, e->container);
    g_assert_cmpint(pd, <, pe);
    EditorSnapshot* s1 = editor_layout_snapshot(app);
    gtk_notebook_reorder_child(pv, e->container, 0);
    GtkWidget* later = gtk_label_new("later"); /* not in the snapshot: after its pages */
    gtk_notebook_append_page(pv, later, gtk_label_new("Later"));
    editor_layout_restore(app, s1, NULL);
    spin(30);
    g_assert_cmpint(gtk_notebook_page_num(pv, later), ==, gtk_notebook_get_n_pages(pv) - 1);
    g_assert_cmpint(gtk_notebook_page_num(pv, d->container), ==, pd);
    g_assert_cmpint(gtk_notebook_page_num(pv, e->container), ==, pe);
    editor_snapshot_free(s1);
    teardown();
}

#endif

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
#ifdef HAVE_VTE
    g_test_add_func("/editor_layout/capture", test_capture);
    g_test_add_func("/editor_layout/apply", test_apply);
    g_test_add_func("/editor_layout/two_views", test_two_views);
    g_test_add_func("/editor_layout/place_tools", test_place_tools);
    g_test_add_func("/editor_layout/snapshot", test_snapshot);
    g_test_add_func("/editor_layout/ranks_spares_order", test_ranks_spares_order);
#endif
    return g_test_run();
}
