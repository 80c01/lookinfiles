/* Unit tests of canvas_preview (rust/lookin/src/canvas/canvas_preview.rs):
 * a note shown read-only in the preview stack as its "canvas" page (texts
 * not editable, nothing targeted or focused, the page sized to its blocks
 * with a margin), shown again in place of the old page; no page for an
 * empty, broken or missing note or without a stack. Needs a display:
 * skipped without one. */
#include "display_test.h"

#include "canvas/canvas_preview.h"
#include "canvas_page_test.h"

static gchar* note(const gchar* base, const gchar* name, CanvasDoc* doc) {
    gchar* dir = g_build_filename(base, name, NULL);
    g_mkdir_with_parents(dir, 0755);
    g_assert_true(canvas_doc_save(doc, dir, NULL));
    canvas_doc_free(doc);
    return dir;
}

static void collect(GtkWidget* w, GType t, GPtrArray* out) {
    if (G_TYPE_CHECK_INSTANCE_TYPE(w, t)) g_ptr_array_add(out, w);
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) collect(c, t, out);
}

static guint n_children(GtkWidget* w) {
    guint n = 0;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) n++;
    return n;
}

static void test_show(void) {
    if (no_display()) return;
    gchar* base = g_dir_make_tmp("canvas-preview-XXXXXX", NULL);
    CanvasDoc* doc = canvas_doc_new();
    canvas_doc_add_text(doc, 100, 50, 200, "Hello");
    canvas_doc_add_shape(doc, 300, 200, 80, 60, CANVAS_SHAPE_RECT);
    CanvasBlock* t = canvas_doc_add_table(doc, 10, 400, 2, 2);
    canvas_table_set_cell(t, 0, 0, "cell");
    gchar* a = note(base, "a", doc);
    doc = canvas_doc_new();
    canvas_doc_add_shape(doc, 0, 0, 40, 40, CANVAS_SHAPE_ELLIPSE);
    gchar* b = note(base, "b", doc);
    gchar* empty = note(base, "empty", canvas_doc_new());
    gchar* broken = g_build_filename(base, "broken", NULL);
    g_mkdir_with_parents(broken, 0755);
    gchar* xml = g_build_filename(broken, "page.xml", NULL);
    g_file_set_contents(xml, "<canvas><text", -1, NULL);
    gchar* missing = g_build_filename(base, "missing", NULL);

    AppData* app = g_new0(AppData, 1);
    GtkWidget* stack = gtk_stack_new();
    gtk_stack_add_named(GTK_STACK(stack), gtk_label_new("other"), "other");
    GtkWidget* win = display_test_window(stack);
    /* No stack, no folder, no app: nothing */
    g_assert_false(canvas_preview_show(app, a));
    app->preview_stack = stack;
    g_assert_false(canvas_preview_show(NULL, a));
    g_assert_false(canvas_preview_show(app, NULL));
    /* An empty, broken or missing note: no page */
    g_assert_false(canvas_preview_show(app, empty));
    g_assert_false(canvas_preview_show(app, missing));
    g_assert_false(canvas_preview_show(app, broken));
    g_assert_cmpuint(n_children(stack), ==, 1);

    /* A note: its page, shown */
    g_assert_true(canvas_preview_show(app, a));
    page_test_run(100);
    GtkWidget* page = gtk_stack_get_child_by_name(GTK_STACK(stack), "canvas");
    g_assert_nonnull(page);
    g_assert_true(gtk_stack_get_visible_child(GTK_STACK(stack)) == page);
    g_assert_true(gtk_widget_has_css_class(page, "canvas-page"));
    g_assert_cmpuint(n_children(stack), ==, 2);
    /* Read-only: no text edited, nothing targeted or focused */
    GPtrArray* fixed = g_ptr_array_new();
    collect(page, GTK_TYPE_FIXED, fixed);
    g_assert_cmpuint(fixed->len, ==, 1);
    GtkWidget* surface = g_ptr_array_index(fixed, 0);
    g_ptr_array_unref(fixed);
    g_assert_true(gtk_widget_has_css_class(surface, "canvas-surface"));
    g_assert_false(gtk_widget_get_can_target(surface));
    g_assert_false(gtk_widget_get_can_focus(surface));
    g_assert_true(gtk_widget_get_hexpand(surface));
    g_assert_true(gtk_widget_get_vexpand(surface));
    gint w, h;
    gtk_widget_get_size_request(surface, &w, &h);
    g_assert_cmpint(w, >=, 380 + 400);
    g_assert_cmpint(h, >=, 400 + 400);
    GPtrArray* views = g_ptr_array_new();
    collect(surface, GTK_TYPE_TEXT_VIEW, views);
    g_assert_cmpuint(views->len, >=, 1);
    for (guint i = 0; i < views->len; i++) {
        g_assert_false(gtk_text_view_get_editable(g_ptr_array_index(views, i)));
        g_assert_false(gtk_text_view_get_cursor_visible(g_ptr_array_index(views, i)));
    }
    g_ptr_array_unref(views);
    GPtrArray* cells = g_ptr_array_new();
    collect(surface, GTK_TYPE_TEXT, cells);
    g_assert_cmpuint(cells->len, >=, 4);
    for (guint i = 0; i < cells->len; i++) g_assert_false(gtk_editable_get_editable(g_ptr_array_index(cells, i)));
    g_ptr_array_unref(cells);
    guint n = 0;
    for (GtkWidget* c = gtk_widget_get_first_child(surface); c != NULL; c = gtk_widget_get_next_sibling(c)) n++;
    g_assert_cmpuint(n, ==, 3);

    /* Another note: in place of the first, the other page kept */
    g_assert_true(canvas_preview_show(app, b));
    page_test_run(100);
    g_assert_cmpuint(n_children(stack), ==, 2);
    GtkWidget* page2 = gtk_stack_get_child_by_name(GTK_STACK(stack), "canvas");
    g_assert_true(page2 != page);
    g_assert_true(gtk_stack_get_visible_child(GTK_STACK(stack)) == page2);
    fixed = g_ptr_array_new();
    collect(page2, GTK_TYPE_FIXED, fixed);
    surface = g_ptr_array_index(fixed, 0);
    g_ptr_array_unref(fixed);
    gtk_widget_get_size_request(surface, &w, &h);
    g_assert_cmpint(w, ==, 40 + 400);
    g_assert_cmpint(h, ==, 40 + 400);
    g_assert_nonnull(gtk_stack_get_child_by_name(GTK_STACK(stack), "other"));

    gtk_window_destroy(GTK_WINDOW(win));
    page_test_run(30);
    g_free(app);
    page_test_remove_tree(base);
    g_free(xml);
    g_free(a);
    g_free(b);
    g_free(empty);
    g_free(broken);
    g_free(missing);
    g_free(base);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/canvas_preview/show", test_show);
    return g_test_run();
}
