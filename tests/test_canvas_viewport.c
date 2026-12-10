/* Unit tests of canvas_viewport (rust/lookin/src/canvas/canvas_viewport.rs):
 * the zoom steps (stopping at 100 % on the way, the limits, the callback),
 * the zoom box measured and the page allocated at the scale, reset, the
 * top inset (never negative) and the right one (it only grows), the origin
 * at a scale, the pan key's cursor (the page's own cursor given back), the
 * view scrolled to a focused block out of sight and left alone for one in
 * sight. Needs a display: skipped without one. */
#include "canvas/canvas_viewport.h"
#include "display_test.h"

#include <math.h>
#include <string.h>

typedef struct {
    GtkWidget* win;
    GtkWidget* surface;
    GtkWidget* far;  /* a block far down and right */
    GtkWidget* near; /* a block at the top-left corner */
    CanvasViewport* v;
    GtkWidget* scroll;
    gint zooms;
    gdouble last;
} Fixture;

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

static void on_zoom(gdouble scale, gpointer data) {
    Fixture* f = data;
    f->zooms++;
    f->last = scale;
}

static void setup(Fixture* f) {
    memset(f, 0, sizeof(*f));
    f->surface = gtk_fixed_new();
    gtk_widget_set_focusable(f->surface, TRUE);
    gtk_widget_set_size_request(f->surface, 2000, 1500);
    f->near = gtk_button_new_with_label("near");
    gtk_fixed_put(GTK_FIXED(f->surface), f->near, 10, 10);
    f->far = gtk_button_new_with_label("far");
    gtk_fixed_put(GTK_FIXED(f->surface), f->far, 1800, 1400);
    f->v = canvas_viewport_new(f->surface, on_zoom, f);
    f->scroll = canvas_viewport_get_widget(f->v);
    g_assert_true(GTK_IS_SCROLLED_WINDOW(f->scroll));
    f->win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(f->win), 400, 300);
    gtk_window_set_child(GTK_WINDOW(f->win), f->scroll);
    gtk_window_present(GTK_WINDOW(f->win));
    gint64 end = g_get_monotonic_time() + 2 * G_USEC_PER_SEC;
    while (!gtk_widget_get_mapped(f->scroll) && g_get_monotonic_time() < end) g_main_context_iteration(NULL, FALSE);
    spin(100);
}

static void teardown(Fixture* f) {
    gtk_window_destroy(GTK_WINDOW(f->win));
    spin(30);
    canvas_viewport_free(f->v);
}

static GtkAdjustment* hadj(Fixture* f) {
    return gtk_scrolled_window_get_hadjustment(GTK_SCROLLED_WINDOW(f->scroll));
}

static GtkAdjustment* vadj(Fixture* f) {
    return gtk_scrolled_window_get_vadjustment(GTK_SCROLLED_WINDOW(f->scroll));
}

static GtkWidget* zoom_box(Fixture* f) {
    GtkWidget* view = gtk_scrolled_window_get_child(GTK_SCROLLED_WINDOW(f->scroll));
    g_assert_true(GTK_IS_VIEWPORT(view));
    return gtk_viewport_get_child(GTK_VIEWPORT(view));
}

static void test_zoom_steps(void) {
    if (no_display()) return;
    Fixture f;
    setup(&f);
    g_assert_cmpfloat_with_epsilon(canvas_viewport_get_scale(f.v), 1.0, 1e-9);
    canvas_viewport_zoom_step(f.v, 1);
    g_assert_cmpfloat_with_epsilon(canvas_viewport_get_scale(f.v), 1.25, 1e-9);
    g_assert_cmpint(f.zooms, ==, 1);
    g_assert_cmpfloat_with_epsilon(f.last, 1.25, 1e-9);
    /* Two steps down from 125 %: stops at 100 % */
    canvas_viewport_zoom_step(f.v, -2);
    g_assert_cmpfloat_with_epsilon(canvas_viewport_get_scale(f.v), 1.0, 1e-9);
    canvas_viewport_zoom_step(f.v, -1);
    g_assert_cmpfloat_with_epsilon(canvas_viewport_get_scale(f.v), 0.8, 1e-9);
    /* The limits */
    for (gint i = 0; i < 20; i++) canvas_viewport_zoom_step(f.v, -1);
    g_assert_cmpfloat_with_epsilon(canvas_viewport_get_scale(f.v), CANVAS_ZOOM_MIN, 1e-9);
    gint before = f.zooms;
    canvas_viewport_zoom_step(f.v, -1); /* no change: no callback */
    g_assert_cmpint(f.zooms, ==, before);
    for (gint i = 0; i < 30; i++) canvas_viewport_zoom_step(f.v, 1);
    g_assert_cmpfloat_with_epsilon(canvas_viewport_get_scale(f.v), CANVAS_ZOOM_MAX, 1e-9);
    canvas_viewport_zoom_step(f.v, 0);
    g_assert_cmpfloat_with_epsilon(canvas_viewport_get_scale(f.v), 1.0, 1e-9);
    teardown(&f);
}

static void test_measure(void) {
    if (no_display()) return;
    Fixture f;
    setup(&f);
    canvas_viewport_zoom_step(f.v, -1); /* 80 % */
    spin(100);
    GtkWidget* z = zoom_box(&f);
    gint min = 0, nat = 0;
    gtk_widget_measure(z, GTK_ORIENTATION_HORIZONTAL, -1, &min, &nat, NULL, NULL);
    g_assert_cmpint(nat, ==, 1600);
    gtk_widget_measure(z, GTK_ORIENTATION_VERTICAL, -1, &min, &nat, NULL, NULL);
    g_assert_cmpint(nat, ==, 1200);
    /* The page keeps its own size, drawn scaled */
    g_assert_cmpint(gtk_widget_get_width(f.surface), ==, 2000);
    g_assert_cmpint(gtk_widget_get_height(f.surface), ==, 1500);
    g_assert_cmpfloat(gtk_adjustment_get_upper(hadj(&f)), ==, 1600);
    /* 3 x 1.25^-1 x ... : 0.512, sizes rounded up */
    canvas_viewport_zoom_step(f.v, -2);
    spin(100);
    gtk_widget_measure(z, GTK_ORIENTATION_HORIZONTAL, -1, &min, &nat, NULL, NULL);
    g_assert_cmpint(nat, ==, (gint)ceil(2000 * canvas_viewport_get_scale(f.v)));
    teardown(&f);
}

static void test_insets_origin(void) {
    if (no_display()) return;
    Fixture f;
    setup(&f);
    GtkWidget* z = zoom_box(&f);
    canvas_viewport_set_top_inset(f.v, 40);
    g_assert_cmpint(gtk_widget_get_margin_top(z), ==, 40);
    canvas_viewport_set_top_inset(f.v, -5);
    g_assert_cmpint(gtk_widget_get_margin_top(z), ==, 0);
    canvas_viewport_reserve_right(f.v, 120);
    g_assert_cmpint(gtk_widget_get_margin_end(z), ==, 120);
    canvas_viewport_reserve_right(f.v, 60); /* only grows */
    g_assert_cmpint(gtk_widget_get_margin_end(z), ==, 120);
    spin(100);
    gtk_adjustment_set_value(hadj(&f), 300);
    gtk_adjustment_set_value(vadj(&f), 200);
    gint x = -1, y = -1;
    canvas_viewport_origin(f.v, &x, &y);
    g_assert_cmpint(x, ==, 300);
    g_assert_cmpint(y, ==, 200);
    canvas_viewport_zoom_step(f.v, 3); /* 1.953 */
    spin(100);
    gdouble s = canvas_viewport_get_scale(f.v);
    canvas_viewport_origin(f.v, &x, &y);
    g_assert_cmpint(x, ==, (gint)(gtk_adjustment_get_value(hadj(&f)) / s));
    g_assert_cmpint(y, ==, (gint)(gtk_adjustment_get_value(vadj(&f)) / s));
    /* Zoomed around the centre: the page point there stays */
    g_assert_cmpfloat_with_epsilon((gtk_adjustment_get_value(hadj(&f)) + gtk_adjustment_get_page_size(hadj(&f)) / 2) / s,
                                   300 + gtk_adjustment_get_page_size(hadj(&f)) / 2, 1.0);
    canvas_viewport_reset(f.v);
    spin(50);
    g_assert_cmpfloat_with_epsilon(canvas_viewport_get_scale(f.v), 1.0, 1e-9);
    g_assert_cmpfloat(gtk_adjustment_get_value(hadj(&f)), ==, 0);
    g_assert_cmpfloat(gtk_adjustment_get_value(vadj(&f)), ==, 0);
    teardown(&f);
}

static void test_pan_cursor(void) {
    if (no_display()) return;
    Fixture f;
    setup(&f);
    gtk_widget_set_cursor_from_name(f.surface, "crosshair");
    canvas_viewport_set_pan_key(f.v, TRUE);
    g_assert_cmpstr(gdk_cursor_get_name(gtk_widget_get_cursor(f.surface)), ==, "grab");
    canvas_viewport_set_pan_key(f.v, TRUE);
    g_assert_cmpstr(gdk_cursor_get_name(gtk_widget_get_cursor(f.surface)), ==, "grab");
    canvas_viewport_set_pan_key(f.v, FALSE);
    g_assert_cmpstr(gdk_cursor_get_name(gtk_widget_get_cursor(f.surface)), ==, "crosshair");
    gtk_widget_set_cursor(f.surface, NULL);
    canvas_viewport_set_pan_key(f.v, TRUE);
    canvas_viewport_set_pan_key(f.v, FALSE);
    g_assert_null(gtk_widget_get_cursor(f.surface));
    teardown(&f);
}

static void test_reveal(void) {
    if (no_display()) return;
    Fixture f;
    setup(&f);
    gtk_widget_grab_focus(f.near);
    spin(100);
    g_assert_cmpfloat(gtk_adjustment_get_value(hadj(&f)), ==, 0);
    g_assert_cmpfloat(gtk_adjustment_get_value(vadj(&f)), ==, 0);
    /* Wholly out of sight: brought in at the bottom-right */
    gtk_widget_grab_focus(f.far);
    spin(150);
    gdouble h = gtk_adjustment_get_value(hadj(&f)), v = gtk_adjustment_get_value(vadj(&f));
    g_assert_cmpfloat(h, >, 1000);
    g_assert_cmpfloat(v, >, 1000);
    graphene_rect_t r;
    GtkWidget* view = gtk_scrolled_window_get_child(GTK_SCROLLED_WINDOW(f.scroll));
    g_assert_true(gtk_widget_compute_bounds(f.far, view, &r));
    g_assert_cmpfloat(r.origin.x + r.size.width, <=, gtk_widget_get_width(view) + 1);
    g_assert_cmpfloat(r.origin.y + r.size.height, <=, gtk_widget_get_height(view) + 1);
    /* The page taking the focus leaves the view where it is */
    gtk_widget_grab_focus(f.surface);
    spin(100);
    g_assert_cmpfloat(gtk_adjustment_get_value(hadj(&f)), ==, h);
    g_assert_cmpfloat(gtk_adjustment_get_value(vadj(&f)), ==, v);
    /* Back to the corner block: the view goes back left and up */
    gtk_widget_grab_focus(f.near);
    spin(150);
    g_assert_cmpfloat(gtk_adjustment_get_value(hadj(&f)), <, 20);
    g_assert_cmpfloat(gtk_adjustment_get_value(vadj(&f)), <, 20);
    teardown(&f);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/canvas_viewport/zoom_steps", test_zoom_steps);
    g_test_add_func("/canvas_viewport/measure", test_measure);
    g_test_add_func("/canvas_viewport/insets_origin", test_insets_origin);
    g_test_add_func("/canvas_viewport/pan_cursor", test_pan_cursor);
    g_test_add_func("/canvas_viewport/reveal", test_reveal);
    return g_test_run();
}
