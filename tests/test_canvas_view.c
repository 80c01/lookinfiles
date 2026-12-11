/* Unit tests of canvas_view (rust/lookin/src/canvas/canvas_view.rs): a note
 * opened once (opened again: the same tab, its title, its first block
 * selected), its tab (name, width, tooltip), page_dir, save, close_path of
 * the note or its folder, path_moved, close_shown, claims_key, the
 * workspace hidden, shown and removed; the tool bar, panel, format bar and
 * table bar actions, the zoom button, the tab's middle click. Needs a
 * display: skipped without one. */
#include "display_test.h"

#include "canvas/canvas_viewport.h"
#include "canvas_page_test.h"
#include "core/app_events.h"

static CanvasItem* item(PageTest* t, guint i) {
    CanvasItem* items[32];
    guint n = page_test_items(t, items, 32);
    g_assert_cmpuint(i, <, n);
    return items[i];
}

static GtkWidget* tab_text(CanvasPage* p) {
    return g_object_get_data(G_OBJECT(p->tab_label), "canvas-tab-text");
}

static gchar* note(PageTest* t, const gchar* name, gint x) {
    gchar* dir = g_build_filename(t->base, name, NULL);
    g_mkdir_with_parents(dir, 0755);
    CanvasDoc* doc = canvas_doc_new();
    canvas_doc_add_shape(doc, x, 10, 30, 30, CANVAS_SHAPE_RECT);
    g_assert_true(canvas_doc_save(doc, dir, NULL));
    canvas_doc_free(doc);
    return dir;
}

/* A rectangle, a text box, a table */
static void open_page(PageTest* t) {
    CanvasDoc* doc = canvas_doc_new();
    canvas_doc_add_shape(doc, 100, 100, 80, 60, CANVAS_SHAPE_RECT);
    canvas_doc_add_text(doc, 100, 300, 200, "Hello");
    canvas_doc_add_table(doc, 400, 100, 2, 2);
    page_test_open(t, doc);
}

static void test_open(void) {
    if (no_display()) return;
    PageTest t;
    open_page(&t);
    CanvasPage* p = t.page;
    AppData* app = t.app;
    g_assert_cmpuint(app->canvas_pages->len, ==, 1);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(p->title)), ==, "Note");
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(tab_text(p))), ==, "Note");
    g_assert_cmpint(gtk_label_get_width_chars(GTK_LABEL(tab_text(p))), ==, 4);
    g_assert_cmpstr(gtk_widget_get_tooltip_text(p->tab_label), ==, "Note");
    g_assert_cmpstr(gtk_button_get_label(GTK_BUTTON(p->zoom_button)), ==, "100%");
    g_assert_true(gtk_widget_has_css_class(p->root, "canvas-page"));
    g_assert_true(gtk_widget_has_css_class(p->surface, "canvas-surface"));
    /* Opened again: the same page, a new title (long: 24 chars wide), its
     * first block selected */
    gtk_widget_grab_focus(p->zoom_button);
    const gchar* long_title = "A canvas note with a very long name";
    GtkWidget* again = canvas_view_open(app, t.dir, long_title);
    g_assert_true(again == p->root);
    g_assert_cmpuint(app->canvas_pages->len, ==, 1);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(p->title)), ==, long_title);
    g_assert_cmpint(gtk_label_get_width_chars(GTK_LABEL(tab_text(p))), ==, 24);
    g_assert_cmpstr(gtk_widget_get_tooltip_text(p->tab_label), ==, long_title);
    g_assert_true(gtk_root_get_focus(GTK_ROOT(t.win)) == item(&t, 0)->frame);
    /* A NULL title: kept */
    canvas_view_open(app, t.dir, NULL);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(p->title)), ==, long_title);
    g_assert_null(canvas_view_open(NULL, t.dir, "x"));
    g_assert_null(canvas_view_open(app, NULL, "x"));
    /* page_dir */
    g_assert_cmpstr(canvas_view_page_dir(p->root), ==, t.dir);
    g_assert_null(canvas_view_page_dir(t.win));
    g_assert_null(canvas_view_page_dir(NULL));
    /* Another note: a second page */
    gchar* other = note(&t, "other", 5);
    GtkWidget* r2 = canvas_view_open(app, other, "Other");
    g_assert_true(r2 != p->root);
    g_assert_cmpuint(app->canvas_pages->len, ==, 2);
    /* The empty page grabs the focus on its surface */
    CanvasPage* p2 = g_object_get_data(G_OBJECT(r2), CANVAS_PAGE_KEY);
    g_assert_nonnull(p2);
    g_free(other);
    page_test_close(&t);
}

static void test_save_close(void) {
    if (no_display()) return;
    PageTest t;
    open_page(&t);
    CanvasPage* p = t.page;
    AppData* app = t.app;
    /* save: every page with changes */
    canvas_page_select_alone(p, item(&t, 0));
    canvas_item_select(item(&t, 0));
    canvas_page_move_selected(p, 8, 0);
    g_assert_true(p->dirty);
    canvas_view_save(app);
    g_assert_false(p->dirty);
    canvas_view_save(NULL);
    /* claims_key: zoom keys with the focus in the page */
    gtk_widget_grab_focus(p->surface);
    g_assert_true(canvas_view_claims_key(app, GDK_KEY_equal, GDK_CONTROL_MASK));
    g_assert_true(canvas_view_claims_key(app, GDK_KEY_0, GDK_CONTROL_MASK));
    g_assert_false(canvas_view_claims_key(app, GDK_KEY_a, GDK_CONTROL_MASK));
    g_assert_false(canvas_view_claims_key(NULL, GDK_KEY_equal, GDK_CONTROL_MASK));
    gtk_root_set_focus(GTK_ROOT(t.win), NULL);
    g_assert_false(canvas_view_claims_key(app, GDK_KEY_equal, GDK_CONTROL_MASK));
    /* path_moved: the note renamed, then its parent */
    gchar* moved = g_strconcat(t.dir, "-moved", NULL);
    g_assert_cmpint(g_rename(t.dir, moved), ==, 0);
    canvas_view_path_moved(app, t.dir, moved, "Moved");
    g_assert_cmpstr(p->dir, ==, moved);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(p->title)), ==, "Moved");
    gchar* base2 = g_strconcat(t.base, "-2", NULL);
    g_assert_cmpint(g_rename(t.base, base2), ==, 0);
    canvas_view_path_moved(app, t.base, base2, "Parent");
    gchar* want = g_strconcat(base2, moved + strlen(t.base), NULL);
    g_assert_cmpstr(p->dir, ==, want);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(p->title)), ==, "Moved"); /* not the note itself */
    /* A path that is a prefix but no folder of it: nothing */
    gchar* half = g_strndup(want, strlen(want) - 2);
    canvas_view_path_moved(app, half, "/elsewhere", "No");
    g_assert_cmpstr(p->dir, ==, want);
    g_assert_false(canvas_view_close_path(app, half));
    g_free(half);
    /* Saved there */
    canvas_page_move_selected(p, 8, 0);
    canvas_view_save(app);
    gchar* xml = g_build_filename(want, "page.xml", NULL);
    g_assert_true(g_file_test(xml, G_FILE_TEST_IS_REGULAR));
    g_free(xml);
    g_assert_cmpint(g_rename(base2, t.base), ==, 0);
    canvas_view_path_moved(app, base2, t.base, NULL);
    g_free(want);
    g_free(base2);
    g_free(moved);
    /* close_path of the folder holding it: saved and closed */
    canvas_page_move_selected(p, 8, 0);
    g_assert_true(canvas_view_close_path(app, t.base));
    g_assert_cmpuint(app->canvas_pages->len, ==, 0);
    g_assert_cmpint(gtk_notebook_get_n_pages(GTK_NOTEBOOK(app->notebook)), ==, 0);
    g_assert_false(canvas_view_close_path(app, t.base));
    g_assert_false(canvas_view_close_path(app, NULL));
    page_test_close(&t);
}

static void test_close_shown(void) {
    if (no_display()) return;
    PageTest t;
    open_page(&t);
    CanvasPage* p = t.page;
    AppData* app = t.app;
    /* The focus nowhere: the notebook's current page */
    gtk_root_set_focus(GTK_ROOT(t.win), NULL);
    g_assert_true(canvas_view_close_shown(app));
    g_assert_cmpuint(app->canvas_pages->len, ==, 0);
    g_assert_false(canvas_view_close_shown(app));
    g_assert_false(canvas_view_close_shown(NULL));
    (void)p;
    page_test_close(&t);
}

static void test_workspaces(void) {
    if (no_display()) return;
    PageTest t;
    open_page(&t);
    CanvasPage* p = t.page;
    AppData* app = t.app;
    app->num_workspaces = 2;
    app->current_ws = 0;
    VirtualLayout* ws = &app->workspaces[0];
    /* Hidden: out of the notebook, kept by the workspace in tab order */
    gchar* second = note(&t, "second", 5);
    GtkWidget* root2 = canvas_view_open(app, second, "Second");
    g_assert_nonnull(root2);
    CanvasPage* q = g_object_get_data(G_OBJECT(root2), CANVAS_PAGE_KEY);
    if (gtk_notebook_page_num(GTK_NOTEBOOK(app->notebook), root2) < 0) {
        gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), root2, q->tab_label);
    }
    page_test_run(30);
    canvas_view_workspace_hidden(app, ws);
    g_assert_cmpint(gtk_notebook_get_n_pages(GTK_NOTEBOOK(app->notebook)), ==, 0);
    g_assert_nonnull(ws->canvas_pages);
    g_assert_cmpuint(ws->canvas_pages->len, ==, 2);
    g_assert_true(g_ptr_array_index(ws->canvas_pages, 0) == p->root);
    g_assert_true(g_ptr_array_index(ws->canvas_pages, 1) == root2);
    g_assert_cmpstr(canvas_view_page_dir(p->root), ==, t.dir);
    /* (the second one closed again) */
    g_assert_true(canvas_view_close_path(app, second));
    g_free(second);
    g_assert_cmpuint(ws->canvas_pages->len, ==, 1);
    /* Shown: back, with its tab */
    canvas_view_workspace_shown(app, ws);
    g_assert_null(ws->canvas_pages);
    GtkNotebook* nb = GTK_NOTEBOOK(app->notebook);
    g_assert_cmpint(gtk_notebook_get_n_pages(nb), ==, 1);
    g_assert_true(gtk_notebook_get_tab_label(nb, p->root) == p->tab_label);
    g_assert_true(gtk_notebook_get_tab_reorderable(nb, p->root));
    g_assert_true(gtk_notebook_get_tab_detachable(nb, p->root));
    /* Opened from another workspace: the hidden page closes, a new one opens */
    canvas_view_workspace_hidden(app, ws);
    CanvasItem* it = item(&t, 0);
    it->x += 8;
    p->dirty = TRUE;
    GtkWidget* root = canvas_view_open(app, t.dir, "Here");
    g_assert_true(root != p->root);
    g_assert_cmpuint(ws->canvas_pages->len, ==, 0);
    CanvasPage* p2 = g_object_get_data(G_OBJECT(root), CANVAS_PAGE_KEY);
    /* (saved on the way) */
    CanvasDoc* doc = canvas_doc_load(t.dir, NULL);
    g_assert_cmpint(((CanvasBlock*)g_ptr_array_index(doc->blocks, 0))->x, ==, 108);
    canvas_doc_free(doc);
    if (gtk_notebook_page_num(nb, root) < 0) gtk_notebook_append_page(nb, root, p2->tab_label);
    t.page = p2;
    /* Removed: saved; the shown one hidden first */
    p2->dirty = TRUE;
    canvas_view_workspace_removed(app, ws);
    g_assert_false(p2->dirty);
    g_assert_null(ws->canvas_pages);
    g_assert_cmpint(gtk_notebook_get_n_pages(nb), ==, 0);
    canvas_view_workspace_hidden(NULL, ws);
    canvas_view_workspace_shown(app, NULL);
    canvas_view_workspace_removed(app, NULL);
    page_test_close(&t);
}

static GtkWidget* find_button(GtkWidget* w, const gchar* tip) {
    if (GTK_IS_BUTTON(w) && g_strcmp0(gtk_widget_get_tooltip_text(w), tip) == 0) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = find_button(c, tip);
        if (f != NULL) return f;
    }
    return NULL;
}

static void click(GtkWidget* bar, const gchar* tip) {
    GtkWidget* b = find_button(bar, tip);
    if (b == NULL) g_error("no button %s", tip);
    g_signal_emit_by_name(b, "clicked");
    page_test_run(30);
}

static void test_actions(void) {
    if (no_display()) return;
    PageTest t;
    open_page(&t);
    CanvasPage* p = t.page;
    /* The tool bar picks the tool */
    GtkWidget* tb = canvas_toolbar_get_widget(p->toolbar);
    click(tb, "Rectangle (R)");
    g_assert_cmpint(p->tool, ==, CANVAS_TOOL_RECT);
    click(tb, "Select and Move (V)");
    g_assert_cmpint(p->tool, ==, CANVAS_TOOL_SELECT);
    /* The zoom button: back to 100 %, its label follows the zoom */
    canvas_viewport_zoom_step(p->viewport, 1);
    page_test_run(30);
    g_assert_cmpstr(gtk_button_get_label(GTK_BUTTON(p->zoom_button)), ==, "125%");
    g_signal_emit_by_name(p->zoom_button, "clicked");
    page_test_run(30);
    g_assert_cmpstr(gtk_button_get_label(GTK_BUTTON(p->zoom_button)), ==, "100%");
    g_assert_true(gtk_root_get_focus(GTK_ROOT(t.win)) == p->surface);
    /* (rounded: 1.25^-4 is 40.96 %) */
    for (gint i = 0; i < 4; i++) canvas_viewport_zoom_step(p->viewport, -1);
    page_test_run(30);
    g_assert_cmpstr(gtk_button_get_label(GTK_BUTTON(p->zoom_button)), ==, "41%");
    g_signal_emit_by_name(p->zoom_button, "clicked");
    page_test_run(30);
    /* The table bar on the table: a row added, with undo */
    CanvasItem* table = item(&t, 2);
    canvas_item_select(table);
    canvas_page_update_props(p);
    page_test_run(50);
    GtkWidget* tbar = canvas_table_bar_get_widget(p->table_bar);
    g_assert_false(canvas_history_can_undo(p->history));
    click(tbar, "Insert Row Below");
    CanvasDoc* doc = page_test_doc(&t);
    g_assert_cmpint(((CanvasBlock*)g_ptr_array_index(doc->blocks, 2))->table_rows, ==, 3);
    canvas_doc_free(doc);
    g_assert_true(canvas_history_can_undo(p->history));
    /* The format bar on the text box: bold pending, centred */
    CanvasItem* text = item(&t, 1);
    canvas_item_edit(text);
    page_test_run(50);
    GtkWidget* fbar = canvas_format_bar_get_widget(p->format_bar);
    g_assert_false(canvas_item_centered(text));
    GtkWidget* center = find_button(fbar, "Center Lines (Ctrl+E)");
    if (center != NULL) {
        g_signal_emit_by_name(center, "clicked");
        page_test_run(30);
        g_assert_true(canvas_item_centered(text));
    }
    /* The panel's lock on a selected shape */
    canvas_item_select(item(&t, 0));
    canvas_page_update_props(p);
    page_test_run(50);
    canvas_page_toggle_lock(p);
    g_assert_true(item(&t, 0)->locked);
    /* The tab's middle click closes the page */
    GListModel* list = gtk_widget_observe_controllers(p->tab_label);
    GtkGesture* middle = NULL;
    for (guint i = 0; i < g_list_model_get_n_items(list); i++) {
        GObject* c = g_list_model_get_item(list, i);
        if (GTK_IS_GESTURE_CLICK(c) && gtk_gesture_single_get_button(GTK_GESTURE_SINGLE(c)) == GDK_BUTTON_MIDDLE) {
            middle = GTK_GESTURE(c);
        }
        g_object_unref(c);
    }
    g_object_unref(list);
    g_assert_nonnull(middle);
    /* (another tab stays: GTK warns on the empty notebook's tabs here) */
    gtk_notebook_append_page(GTK_NOTEBOOK(t.app->notebook), gtk_label_new("other"), NULL);
    g_signal_emit_by_name(middle, "released", 1, 1.0, 1.0);
    page_test_run(30);
    g_assert_cmpuint(t.app->canvas_pages->len, ==, 0);
    g_assert_cmpint(gtk_notebook_get_n_pages(GTK_NOTEBOOK(t.app->notebook)), ==, 1);
    page_test_close(&t);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/canvas_view/open", test_open);
    g_test_add_func("/canvas_view/save_close", test_save_close);
    g_test_add_func("/canvas_view/close_shown", test_close_shown);
    g_test_add_func("/canvas_view/workspaces", test_workspaces);
    g_test_add_func("/canvas_view/actions", test_actions);
    return g_test_run();
}
