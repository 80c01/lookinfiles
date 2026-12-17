/* Unit tests of minimap (rust/lookin/src/widgets/minimap.rs and
 * minimap_render.rs): shown while the text is taller than the view (the
 * view's scrollbar given to it then, back when hidden), turned off one by
 * one and all at once (the ones made next too), the extra condition, the
 * preview's minimap only on the Preview page; a press below the slider and
 * the wheel scrolling the view; the render drawing the text and following
 * it. Needs a display: skipped without one. */
#include "widgets/minimap.h"
#include "display_test.h"

typedef struct {
    GtkWidget* win;
    GtkWidget* view;
    GtkWidget* sw;
    GtkWidget* minimap;
    gboolean allowed;
} World;

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

/* The minimap shows or hides once the text is laid out, later under load
 * (make check): wait up to 5 s for the expected state */
static gboolean visible_soon(GtkWidget* m, gboolean want) {
    gint64 end = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    while (gtk_widget_get_visible(m) != want && g_get_monotonic_time() < end) spin(10);
    return gtk_widget_get_visible(m);
}

static void set_lines(World* w, gint n) {
    GString* s = g_string_new(NULL);
    for (gint i = 0; i < n; i++) g_string_append_printf(s, "line %d of the text, some words\n", i);
    gtk_text_buffer_set_text(gtk_text_view_get_buffer(GTK_TEXT_VIEW(w->view)), s->str, -1);
    g_string_free(s, TRUE);
    spin(300);
}

static GtkWidget* row_of(World* w) {
    w->view = gtk_text_view_new();
    w->sw = gtk_scrolled_window_new();
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(w->sw), w->view);
    gtk_widget_set_hexpand(w->sw, TRUE);
    gtk_widget_set_size_request(w->sw, 300, 200);
    GtkWidget* row = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    gtk_box_append(GTK_BOX(row), w->sw);
    return row;
}

static World* world(void) {
    World* w = g_new0(World, 1);
    GtkWidget* row = row_of(w);
    w->minimap = minimap_new_for_view(w->view, "test");
    gtk_box_append(GTK_BOX(row), w->minimap);
    w->win = display_test_window(row);
    spin(100);
    return w;
}

static void world_free(World* w) {
    gtk_window_destroy(GTK_WINDOW(w->win));
    spin(50);
    g_free(w);
}

static GtkPolicyType vpolicy(World* w) {
    GtkPolicyType h, v;
    gtk_scrolled_window_get_policy(GTK_SCROLLED_WINDOW(w->sw), &h, &v);
    return v;
}

static gdouble value(World* w) {
    return gtk_adjustment_get_value(gtk_scrolled_window_get_vadjustment(GTK_SCROLLED_WINDOW(w->sw)));
}

static void test_shown(void) {
    if (no_display()) return;
    World* w = world();
    g_assert_false(visible_soon(w->minimap, FALSE));
    set_lines(w, 300);
    g_assert_true(visible_soon(w->minimap, TRUE));
    g_assert_cmpint(vpolicy(w), ==, GTK_POLICY_EXTERNAL);
    set_lines(w, 2);
    g_assert_false(visible_soon(w->minimap, FALSE));
    g_assert_cmpint(vpolicy(w), ==, GTK_POLICY_AUTOMATIC);
    world_free(w);
}

static gboolean shown_if(gpointer data) {
    return ((World*)data)->allowed;
}

static void test_enabled(void) {
    if (no_display()) return;
    World* w = world();
    set_lines(w, 300);
    g_assert_true(minimap_view_enabled(w->minimap));
    minimap_view_set_enabled(w->minimap, FALSE);
    spin(50);
    g_assert_false(visible_soon(w->minimap, FALSE));
    g_assert_cmpint(vpolicy(w), ==, GTK_POLICY_AUTOMATIC);
    minimap_view_set_enabled(w->minimap, TRUE);
    spin(100);
    g_assert_true(visible_soon(w->minimap, TRUE));
    /* All of them, and the next ones */
    minimap_set_enabled(FALSE);
    spin(50);
    g_assert_false(visible_soon(w->minimap, FALSE));
    GtkWidget* view = gtk_text_view_new();
    g_object_ref_sink(view);
    GtkWidget* next = minimap_new_for_view(view, "next");
    g_object_ref_sink(next);
    g_assert_false(minimap_view_enabled(next));
    g_object_unref(next);
    g_object_unref(view);
    minimap_set_enabled(TRUE);
    spin(100);
    g_assert_true(visible_soon(w->minimap, TRUE));
    /* The extra condition */
    w->allowed = FALSE;
    minimap_view_set_shown_if(w->minimap, shown_if, w);
    minimap_view_update_visibility(w->minimap);
    spin(100);
    g_assert_false(visible_soon(w->minimap, FALSE));
    w->allowed = TRUE;
    minimap_view_update_visibility(w->minimap);
    spin(100);
    g_assert_true(visible_soon(w->minimap, TRUE));
    /* NULL is refused quietly */
    g_assert_false(minimap_view_enabled(NULL));
    minimap_view_update_visibility(NULL);
    minimap_view_cache_clear(NULL);
    world_free(w);
}

static void test_viewer(void) {
    if (no_display()) return;
    World w = {0};
    AppData* app = g_new0(AppData, 1);
    g_assert_false(minimap_viewer_is_hidden(app));
    minimap_update_visibility(app); /* before it exists: nothing */
    GtkWidget* row = row_of(&w);
    app->text_view = w.view;
    GtkWidget* nb = gtk_notebook_new();
    gtk_notebook_append_page(GTK_NOTEBOOK(nb), row, gtk_label_new("Preview"));
    gtk_notebook_append_page(GTK_NOTEBOOK(nb), gtk_label_new("other"), gtk_label_new("Git"));
    app->notebook = nb;
    w.minimap = minimap_viewer_new(app);
    g_assert_true(app->viewer_minimap == w.minimap);
    gtk_box_append(GTK_BOX(row), w.minimap);
    w.win = display_test_window(nb);
    set_lines(&w, 300);
    g_assert_true(visible_soon(w.minimap, TRUE));
    g_assert_false(minimap_viewer_is_hidden(app));
    /* Another page: hidden */
    gtk_notebook_set_current_page(GTK_NOTEBOOK(nb), 1);
    minimap_update_visibility(app);
    spin(100);
    g_assert_false(visible_soon(w.minimap, FALSE));
    g_assert_true(minimap_viewer_is_hidden(app));
    gtk_notebook_set_current_page(GTK_NOTEBOOK(nb), 0);
    minimap_update_visibility(app);
    spin(100);
    g_assert_true(visible_soon(w.minimap, TRUE));
    /* Turned off: not "hidden" (it would not show) */
    minimap_viewer_set_enabled(app, FALSE);
    spin(50);
    g_assert_false(minimap_viewer_enabled(app));
    g_assert_false(minimap_viewer_is_hidden(app));
    minimap_viewer_set_enabled(app, TRUE);
    minimap_viewer_cache_clear(app);
    minimap_invalidate(app);
    spin(100);
    g_assert_true(visible_soon(w.minimap, TRUE));
    gtk_window_destroy(GTK_WINDOW(w.win));
    spin(50);
    g_free(app);
}

static void test_scrolling(void) {
    if (no_display()) return;
    World* w = world();
    set_lines(w, 1000);
    g_assert_cmpfloat(value(w), ==, 0.0);
    /* A press near the bottom: the view centred on what is there */
    GListModel* controllers = gtk_widget_observe_controllers(w->minimap);
    GtkEventController* click = NULL;
    GtkEventController* wheel = NULL;
    for (guint i = 0; i < g_list_model_get_n_items(controllers); i++) {
        GtkEventController* c = g_list_model_get_item(controllers, i);
        if (GTK_IS_GESTURE_CLICK(c)) click = c;
        if (GTK_IS_EVENT_CONTROLLER_SCROLL(c)) wheel = c;
        g_object_unref(c);
    }
    g_object_unref(controllers);
    g_assert_nonnull(click);
    g_assert_nonnull(wheel);
    /* Under load (make check) the layout and the scroll come late: poll */
    gint64 end = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    while (gtk_widget_get_height(w->minimap) <= 0 && g_get_monotonic_time() < end) spin(10);
    gint h = gtk_widget_get_height(w->minimap);
    g_signal_emit_by_name(click, "pressed", 1, 10.0, (gdouble)h - 5.0);
    g_signal_emit_by_name(click, "released", 1, 10.0, (gdouble)h - 5.0);
    spin(30);
    while (value(w) <= 0.0 && g_get_monotonic_time() < end) spin(10);
    gdouble pressed = value(w);
    g_assert_cmpfloat(pressed, >, 0.0);
    /* The wheel: up scrolls back */
    gboolean handled = FALSE;
    g_signal_emit_by_name(wheel, "scroll", 0.0, -1.0, &handled);
    g_assert_true(handled);
    g_assert_cmpfloat(value(w), <, pressed);
    g_signal_emit_by_name(wheel, "scroll", 0.0, 0.0, &handled);
    g_assert_false(handled);
    world_free(w);
}

static gchar* render(GtkWidget* w) {
    gint width = gtk_widget_get_width(w), height = gtk_widget_get_height(w);
    GdkPaintable* paintable = gtk_widget_paintable_new(w);
    GtkSnapshot* snapshot = gtk_snapshot_new();
    gdk_paintable_snapshot(paintable, GDK_SNAPSHOT(snapshot), width, height);
    GskRenderNode* node = gtk_snapshot_free_to_node(snapshot);
    cairo_surface_t* surface = cairo_image_surface_create(CAIRO_FORMAT_ARGB32, width, height);
    if (node != NULL) {
        cairo_t* cr = cairo_create(surface);
        gsk_render_node_draw(node, cr);
        cairo_destroy(cr);
        gsk_render_node_unref(node);
    }
    cairo_surface_flush(surface);
    gchar* sum = g_compute_checksum_for_data(G_CHECKSUM_MD5, cairo_image_surface_get_data(surface),
                                             (gsize)cairo_image_surface_get_stride(surface) * height);
    cairo_surface_destroy(surface);
    g_object_unref(paintable);
    return sum;
}

static void test_render(void) {
    if (no_display()) return;
    World* w = world();
    set_lines(w, 300);
    gchar* first = render(w->minimap);
    /* The same text: the same render */
    gchar* again = render(w->minimap);
    g_assert_cmpstr(first, ==, again);
    g_free(again);
    /* Scrolled: the slider moves */
    gtk_adjustment_set_value(gtk_scrolled_window_get_vadjustment(GTK_SCROLLED_WINDOW(w->sw)), 2000);
    spin(100);
    gchar* scrolled = render(w->minimap);
    g_assert_cmpstr(first, !=, scrolled);
    /* A tag coloured: the render follows */
    GtkTextBuffer* b = gtk_text_view_get_buffer(GTK_TEXT_VIEW(w->view));
    GtkTextIter a, z;
    gtk_text_buffer_get_bounds(b, &a, &z);
    GtkTextTag* tag = gtk_text_buffer_create_tag(b, NULL, "paragraph-background", "#ff0000", NULL);
    gtk_text_buffer_apply_tag(b, tag, &a, &z);
    spin(300);
    gchar* coloured = render(w->minimap);
    g_assert_cmpstr(scrolled, !=, coloured);
    g_free(first);
    g_free(scrolled);
    g_free(coloured);
    world_free(w);
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/minimap/shown", test_shown);
    g_test_add_func("/minimap/enabled", test_enabled);
    g_test_add_func("/minimap/viewer", test_viewer);
    g_test_add_func("/minimap/scrolling", test_scrolling);
    g_test_add_func("/minimap/render", test_render);
    return g_test_run();
}
