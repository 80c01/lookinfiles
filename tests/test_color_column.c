/* Unit tests of color_column (rust/lookin/src/widgets/color_column.rs):
 * the overlay over the scrolled window, the column set, read and cleared,
 * the line drawn at the column (further right for a larger column), none
 * at 0 or past the view, hidden on a buffer change when asked, nothing for
 * a view not wrapped. Needs a display: skipped without one. */
#include "widgets/color_column.h"
#include "display_test.h"

typedef struct {
    GtkWidget* view;
    GtkWidget* overlay;
    GtkWidget* area;
    GtkWidget* win;
} Wrapped;

static Wrapped wrapped(void) {
    Wrapped w;
    w.view = gtk_text_view_new();
    gtk_text_view_set_monospace(GTK_TEXT_VIEW(w.view), TRUE);
    gtk_text_buffer_set_text(gtk_text_view_get_buffer(GTK_TEXT_VIEW(w.view)), "int main(void) {\n}\n", -1);
    GtkWidget* scroll = gtk_scrolled_window_new();
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), w.view);
    gtk_widget_set_size_request(scroll, 300, 120);
    w.overlay = color_column_wrap(scroll, w.view);
    g_assert_true(g_object_is_floating(w.overlay));
    w.area = gtk_widget_get_last_child(w.overlay);
    w.win = display_test_window(w.overlay);
    return w;
}

/* The x of the line drawn (its first painted column), -1 if none */
static gint line_x(GtkWidget* area) {
    cairo_surface_t* s = display_test_render(area);
    gint found = -1, stride = cairo_image_surface_get_stride(s);
    const guchar* data = cairo_image_surface_get_data(s);
    gint y = cairo_image_surface_get_height(s) / 2;
    for (gint x = 0; x < cairo_image_surface_get_width(s) && found < 0; x++) {
        if ((((const guint32*)(data + y * stride))[x] >> 24) != 0) found = x;
    }
    cairo_surface_destroy(s);
    return found;
}

static void test_wrap(void) {
    if (no_display()) return;
    Wrapped w = wrapped();
    g_assert_true(GTK_IS_OVERLAY(w.overlay));
    g_assert_true(gtk_widget_get_hexpand(w.overlay));
    g_assert_true(gtk_widget_get_vexpand(w.overlay));
    g_assert_true(GTK_IS_SCROLLED_WINDOW(gtk_overlay_get_child(GTK_OVERLAY(w.overlay))));
    g_assert_true(GTK_IS_DRAWING_AREA(w.area));
    g_assert_false(gtk_widget_get_can_target(w.area));
    g_assert_false(gtk_widget_get_visible(w.area));
    g_assert_cmpint(color_column_get(w.view), ==, 0);
    gtk_window_destroy(GTK_WINDOW(w.win));
}

static void test_column(void) {
    if (no_display()) return;
    Wrapped w = wrapped();
    color_column_set(w.view, 5);
    g_assert_cmpint(color_column_get(w.view), ==, 5);
    g_assert_true(gtk_widget_get_visible(w.area));
    gint x5 = line_x(w.area);
    g_assert_cmpint(x5, >, 0);
    color_column_set(w.view, 11);
    gint x11 = line_x(w.area);
    g_assert_cmpint(x11, >, x5);
    /* Six characters further (in the font of the view's layout) */
    PangoLayout* layout = gtk_widget_create_pango_layout(w.view, "0000000000");
    gint ten = 0;
    pango_layout_get_pixel_size(layout, &ten, NULL);
    g_object_unref(layout);
    g_assert_cmpint(ABS(x11 - x5 - ten * 6 / 10), <=, 1);
    /* Past the view: not drawn */
    color_column_set(w.view, 500);
    g_assert_cmpint(line_x(w.area), ==, -1);
    color_column_set(w.view, -3);
    g_assert_cmpint(color_column_get(w.view), ==, 0);
    g_assert_false(gtk_widget_get_visible(w.area));
    gtk_window_destroy(GTK_WINDOW(w.win));
}

static void test_hide_on_change(void) {
    if (no_display()) return;
    Wrapped w = wrapped();
    color_column_set(w.view, 8);
    color_column_hide_on_change(w.view);
    g_assert_cmpint(color_column_get(w.view), ==, 8);
    gtk_text_buffer_set_text(gtk_text_view_get_buffer(GTK_TEXT_VIEW(w.view)), "other text", -1);
    g_assert_cmpint(color_column_get(w.view), ==, 0);
    g_assert_false(gtk_widget_get_visible(w.area));
    gtk_window_destroy(GTK_WINDOW(w.win));
}

static void test_not_wrapped(void) {
    if (no_display()) return;
    GtkWidget* view = g_object_ref_sink(gtk_text_view_new());
    color_column_set(view, 40);
    g_assert_cmpint(color_column_get(view), ==, 0);
    color_column_hide_on_change(view);
    gtk_text_buffer_set_text(gtk_text_view_get_buffer(GTK_TEXT_VIEW(view)), "x", -1);
    color_column_set(NULL, 40);
    g_assert_cmpint(color_column_get(NULL), ==, 0);
    g_object_unref(view);
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/color_column/wrap", test_wrap);
    g_test_add_func("/color_column/column", test_column);
    g_test_add_func("/color_column/hide_on_change", test_hide_on_change);
    g_test_add_func("/color_column/not_wrapped", test_not_wrapped);
    return g_test_run();
}
