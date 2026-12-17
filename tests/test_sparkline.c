/* Unit tests of sparkline (rust/lookin/src/widgets/sparkline.rs): series
 * and their indices, the scale fixed or following the largest value kept
 * (×1.1), the ring forgetting the oldest values, clear, the drawing (a
 * line from the right edge, the grid), calls on what is not a chart. Needs
 * a display: skipped without one. */
#include "widgets/sparkline.h"
#include "display_test.h"

static void test_series(void) {
    if (no_display()) return;
    GtkWidget* c = sparkline_new(4);
    g_assert_true(g_object_is_floating(c));
    g_object_ref_sink(c);
    g_assert_true(GTK_IS_DRAWING_AREA(c));
    g_assert_true(gtk_widget_has_css_class(c, "sparkline"));
    g_assert_cmpuint(sparkline_add_series(c, PAL_ACCENT), ==, 0);
    g_assert_cmpuint(sparkline_add_series(c, PAL_BORDER), ==, 1);
    /* Nothing pushed: a scale of 1 */
    g_assert_cmpfloat(sparkline_get_max(c), ==, 1.0);
    sparkline_push(c, 0, 10);
    sparkline_push(c, 1, 20);
    sparkline_push(c, 7, 500); /* no such series */
    g_assert_cmpfloat_with_epsilon(sparkline_get_max(c), 22.0, 1e-9);
    /* The ring keeps 4: 20 is the oldest of series 1 and goes */
    for (gint i = 0; i < 4; i++) sparkline_push(c, 1, 5);
    g_assert_cmpfloat_with_epsilon(sparkline_get_max(c), 11.0, 1e-9);
    sparkline_set_max(c, 100);
    g_assert_cmpfloat(sparkline_get_max(c), ==, 100.0);
    sparkline_set_max(c, -3); /* automatic again */
    g_assert_cmpfloat_with_epsilon(sparkline_get_max(c), 11.0, 1e-9);
    sparkline_clear(c);
    g_assert_cmpfloat(sparkline_get_max(c), ==, 1.0);
    /* Negative values do not raise the scale */
    sparkline_push(c, 0, -40);
    g_assert_cmpfloat(sparkline_get_max(c), ==, 1.0);
    g_object_unref(c);
}

static void test_capacity(void) {
    if (no_display()) return;
    /* At least 2 */
    GtkWidget* c = g_object_ref_sink(sparkline_new(0));
    sparkline_add_series(c, PAL_ACCENT);
    sparkline_push(c, 0, 50);
    sparkline_push(c, 0, 10);
    sparkline_push(c, 0, 20);
    g_assert_cmpfloat_with_epsilon(sparkline_get_max(c), 22.0, 1e-9);
    g_object_unref(c);
}

static void test_not_chart(void) {
    if (no_display()) return;
    GtkWidget* other = g_object_ref_sink(gtk_drawing_area_new());
    g_assert_cmpuint(sparkline_add_series(other, PAL_ACCENT), ==, 0);
    g_assert_cmpuint(sparkline_add_series(NULL, PAL_ACCENT), ==, 0);
    sparkline_push(other, 0, 1);
    sparkline_push(NULL, 0, 1);
    sparkline_set_max(NULL, 5);
    sparkline_set_grid(NULL, TRUE);
    sparkline_clear(NULL);
    g_assert_cmpfloat(sparkline_get_max(NULL), ==, 1.0);
    g_assert_cmpfloat(sparkline_get_max(other), ==, 1.0);
    g_object_unref(other);
}

/* Painted pixels of column x */
static gint column_painted(cairo_surface_t* s, gint x) {
    gint n = 0, stride = cairo_image_surface_get_stride(s);
    const guchar* data = cairo_image_surface_get_data(s);
    for (gint y = 0; y < cairo_image_surface_get_height(s); y++) n += (((const guint32*)(data + y * stride))[x] >> 24) != 0;
    return n;
}

static void test_draw(void) {
    if (no_display()) return;
    GtkWidget* c = sparkline_new(11);
    gtk_widget_set_size_request(c, 100, 40);
    sparkline_add_series(c, PAL_ACCENT);
    sparkline_set_max(c, 100);
    GtkWidget* win = display_test_window(c);
    /* One value: no line yet */
    sparkline_push(c, 0, 50);
    cairo_surface_t* s = display_test_render(c);
    g_assert_cmpint(display_test_painted(s), ==, 0);
    cairo_surface_destroy(s);
    /* Three values: the right fifth drawn (2 steps of 10), not the left */
    sparkline_push(c, 0, 50);
    sparkline_push(c, 0, 50);
    s = display_test_render(c);
    g_assert_cmpint(column_painted(s, 90), >, 0);
    g_assert_cmpint(column_painted(s, 70), ==, 0);
    cairo_surface_destroy(s);
    /* The grid: lines across the whole width */
    sparkline_set_grid(c, TRUE);
    s = display_test_render(c);
    g_assert_cmpint(column_painted(s, 10), >=, 3);
    cairo_surface_destroy(s);
    gtk_window_destroy(GTK_WINDOW(win));
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/sparkline/series", test_series);
    g_test_add_func("/sparkline/capacity", test_capacity);
    g_test_add_func("/sparkline/not_chart", test_not_chart);
    g_test_add_func("/sparkline/draw", test_draw);
    return g_test_run();
}
