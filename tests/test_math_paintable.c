/* Unit tests of math_paintable (rust/lookin/src/markup/math_paintable.rs):
 * the size of a formula (larger with the text size, a display fraction
 * taller than an inline one, a subscript going under the baseline: the
 * descent), the flags (static size), an empty formula, the drawing in the
 * palette's text colour, a view's Pango context or none. Needs a display:
 * skipped without one. */
#include "markup/math_paintable.h"
#include "theme/palette.h"
#include "display_test.h"

static gint w_of(GdkPaintable* p) {
    return gdk_paintable_get_intrinsic_width(p);
}

static gint h_of(GdkPaintable* p) {
    return gdk_paintable_get_intrinsic_height(p);
}

static void test_sizes(void) {
    if (no_display()) return;
    gint d_small = -1, d_big = -1;
    GdkPaintable* small = math_paintable_new(NULL, "x^2 + y", FALSE, 10, &d_small);
    GdkPaintable* big = math_paintable_new(NULL, "x^2 + y", FALSE, 30, &d_big);
    g_assert_cmpstr(G_OBJECT_TYPE_NAME(small), ==, "MathPaintable");
    g_assert_cmpint(w_of(big), >, w_of(small));
    g_assert_cmpint(h_of(big), >, h_of(small));
    g_assert_cmpint(d_small, >=, 1);
    g_assert_cmpint(gdk_paintable_get_flags(small), ==, GDK_PAINTABLE_STATIC_SIZE);
    g_object_unref(small);
    g_object_unref(big);

    gint d_inline = 0, d_display = 0;
    GdkPaintable* in = math_paintable_new(NULL, "\\frac{a+b}{c}", FALSE, 16, &d_inline);
    GdkPaintable* disp = math_paintable_new(NULL, "\\frac{a+b}{c}", TRUE, 16, &d_display);
    g_assert_cmpint(h_of(disp), >, h_of(in));
    g_assert_cmpint(d_display, >, d_inline);
    g_object_unref(in);
    g_object_unref(disp);

    gint d_plain = 0, d_sub = 0;
    GdkPaintable* plain = math_paintable_new(NULL, "a", FALSE, 16, &d_plain);
    GdkPaintable* sub = math_paintable_new(NULL, "a_{i_j}", FALSE, 16, &d_sub);
    g_assert_cmpint(d_sub, >, d_plain);
    g_object_unref(plain);
    g_object_unref(sub);

    /* Nothing: the smallest box (1 px wide plus padding), descent untouched NULL */
    GdkPaintable* empty = math_paintable_new(NULL, "", FALSE, 16, NULL);
    g_assert_cmpint(w_of(empty), >=, 1);
    g_assert_cmpint(w_of(empty), <=, 4);
    g_assert_cmpint(h_of(empty), >=, 1);
    g_object_unref(empty);
}

static void test_context(void) {
    if (no_display()) return;
    GtkWidget* label = gtk_label_new("x");
    g_object_ref_sink(label);
    gint d1 = 0, d2 = 0;
    GdkPaintable* a = math_paintable_new(gtk_widget_get_pango_context(label), "\\sqrt[3]{x}", TRUE, 14, &d1);
    GdkPaintable* b = math_paintable_new(NULL, "\\sqrt[3]{x}", TRUE, 14, &d2);
    g_assert_cmpint(w_of(a), >, 0);
    g_assert_cmpint(w_of(b), >, 0);
    g_object_unref(a);
    g_object_unref(b);
    g_object_unref(label);
}

/* The pixels of p drawn at its size */
static cairo_surface_t* draw(GdkPaintable* p) {
    gint w = w_of(p), h = h_of(p);
    GtkSnapshot* snapshot = gtk_snapshot_new();
    gdk_paintable_snapshot(p, GDK_SNAPSHOT(snapshot), w, h);
    GskRenderNode* node = gtk_snapshot_free_to_node(snapshot);
    g_assert_nonnull(node);
    cairo_surface_t* surface = cairo_image_surface_create(CAIRO_FORMAT_ARGB32, w, h);
    cairo_t* cr = cairo_create(surface);
    gsk_render_node_draw(node, cr);
    cairo_destroy(cr);
    gsk_render_node_unref(node);
    cairo_surface_flush(surface);
    return surface;
}

static void test_colour(void) {
    if (no_display()) return;
    g_assert_true(palette_set(PAL_FG_TEXT, "#ff0000"));
    /* a fraction bar: solid pixels */
    GdkPaintable* p = math_paintable_new(NULL, "\\frac{WWW}{WWW}", TRUE, 40, NULL);
    cairo_surface_t* s = draw(p);
    guchar* data = cairo_image_surface_get_data(s);
    gint stride = cairo_image_surface_get_stride(s), n_red = 0, n_other = 0;
    for (gint y = 0; y < cairo_image_surface_get_height(s); y++) {
        for (gint x = 0; x < cairo_image_surface_get_width(s); x++) {
            guint32 px = *(guint32*)(data + y * stride + x * 4);
            if ((px >> 24) != 0xff) continue; /* opaque pixels only */
            /* red, give or take what the font rendering does to the edges
             * (antialiasing, subpixel order: #fe0000 on GitHub CI) */
            guint r = (px >> 16) & 0xff, g = (px >> 8) & 0xff, b = px & 0xff;
            if (r >= 0x80 && g <= 0x20 && b <= 0x20) n_red++;
            else n_other++;
        }
    }
    g_assert_cmpint(n_red, >, 10);
    g_assert_cmpint(n_other, ==, 0);
    cairo_surface_destroy(s);
    g_object_unref(p);
    palette_reset();
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_add_func("/math_paintable/sizes", test_sizes);
    g_test_add_func("/math_paintable/context", test_context);
    g_test_add_func("/math_paintable/colour", test_colour);
    return g_test_run();
}
