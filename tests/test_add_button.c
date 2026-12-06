/* Unit tests of the "+" add button (add_button, rust/lookin/src/widgets/
 * add_button.rs): the drawing (headless: colours of the box, the border,
 * the plus, the rounded corners, hovered or not) and the widget (needs a
 * display, skipped without one). */
#include "widgets/add_button.h"
#include "theme/palette.h"
#include "display_test.h"

/* The pixel at x, y of a drawing of the button filling w x h, as 0xRRGGBB
 * (0x1000000 when transparent) */
static guint32 pixel(gboolean hover, gint w, gint h, gint x, gint y) {
    cairo_surface_t* s = cairo_image_surface_create(CAIRO_FORMAT_ARGB32, w, h);
    cairo_t* cr = cairo_create(s);
    add_button_draw(cr, 0.5, 0.5, w - 1.0, h - 1.0, hover);
    cairo_destroy(cr);
    cairo_surface_flush(s);
    guint32 v = *(guint32*)(cairo_image_surface_get_data(s) + y * cairo_image_surface_get_stride(s) + x * 4);
    cairo_surface_destroy(s);
    return (v >> 24) == 0 ? 0x1000000 : (v & 0xffffff);
}

static guint32 role(PaletteRole r) {
    double cr, cg, cb;
    palette_rgb(r, &cr, &cg, &cb);
    return ((guint32)(cr * 255 + 0.5) << 16) | ((guint32)(cg * 255 + 0.5) << 8) | (guint32)(cb * 255 + 0.5);
}

/* bar mixed with 0.4 of selected */
static guint32 hover_fill(void) {
    double ar, ag, ab, br, bg, bb;
    palette_rgb(PAL_BG_BAR, &ar, &ag, &ab);
    palette_rgb(PAL_BG_SELECTED, &br, &bg, &bb);
    double c[3] = {ar + (br - ar) * 0.4, ag + (bg - ag) * 0.4, ab + (bb - ab) * 0.4};
    return ((guint32)(c[0] * 255 + 0.5) << 16) | ((guint32)(c[1] * 255 + 0.5) << 8) | (guint32)(c[2] * 255 + 0.5);
}

static void assert_near(guint32 a, guint32 b) {
    for (gint shift = 0; shift <= 24; shift += 8) {
        gint d = (gint)((a >> shift) & 0xff) - (gint)((b >> shift) & 0xff);
        if (ABS(d) > 1) g_error("pixel %06x, expected %06x", a, b);
    }
}

static gint distance(guint32 a, guint32 b) {
    gint d = 0;
    for (gint shift = 0; shift <= 16; shift += 8) d += ABS((gint)((a >> shift) & 0xff) - (gint)((b >> shift) & 0xff));
    return d;
}

/* An antialiased pixel of a line: nearer the line's colour than the fill */
static void assert_line(guint32 p, guint32 line, guint32 fill) {
    if (p >= 0x1000000 || distance(p, line) >= distance(p, fill)) g_error("pixel %06x, line %06x, fill %06x", p, line, fill);
}

static void test_draw(void) {
    palette_reset();
    palette_set(PAL_BG_WINDOW, "#102030");
    palette_set(PAL_BG_BAR, "#000000");
    palette_set(PAL_BG_SELECTED, "#ff8000");
    palette_set(PAL_FG_MUTED, "#00ff00");
    palette_set(PAL_FG_BRIGHT, "#ffffff");
    palette_set(PAL_BORDER_STRONG, "#ff0000");
    palette_set(PAL_ACCENT, "#0000ff");
    gint w = ADD_BUTTON_WIDTH, h = ADD_BUTTON_HEIGHT;
    /* Inside the box, away from the plus */
    assert_near(pixel(FALSE, w, h, 4, 4), role(PAL_BG_WINDOW));
    assert_near(pixel(TRUE, w, h, 4, 4), hover_fill());
    /* The plus (centre 11, 10; arms of 4 px, 1.6 wide, antialiased) */
    guint32 fill = role(PAL_BG_WINDOW);
    assert_line(pixel(FALSE, w, h, 10, 10), role(PAL_FG_MUTED), fill);
    assert_line(pixel(TRUE, w, h, 10, 10), role(PAL_FG_BRIGHT), hover_fill());
    assert_line(pixel(FALSE, w, h, 13, 10), role(PAL_FG_MUTED), fill);
    assert_line(pixel(FALSE, w, h, 10, 7), role(PAL_FG_MUTED), fill);
    assert_near(pixel(FALSE, w, h, 16, 10), fill);
    assert_near(pixel(FALSE, w, h, 10, 15), fill);
    /* The border: on the edges, half a pixel in */
    assert_near(pixel(FALSE, w, h, w / 2, 0), role(PAL_BORDER_STRONG));
    assert_line(pixel(TRUE, w, h, 0, h / 2), role(PAL_ACCENT), hover_fill());
    /* Rounded corners: the very corner is not painted */
    g_assert_cmphex(pixel(FALSE, w, h, 0, 0), ==, 0x1000000);
    g_assert_cmphex(pixel(FALSE, w, h, w - 1, h - 1), ==, 0x1000000);
    palette_reset();
}

/* The radius is at most half the smaller side: a tiny box is still drawn */
static void test_draw_small(void) {
    palette_reset();
    palette_set(PAL_BG_WINDOW, "#102030");
    cairo_surface_t* s = cairo_image_surface_create(CAIRO_FORMAT_ARGB32, 3, 3);
    cairo_t* cr = cairo_create(s);
    add_button_draw(cr, 0, 0, 3, 3, FALSE);
    g_assert_cmpint(cairo_status(cr), ==, CAIRO_STATUS_SUCCESS);
    cairo_destroy(cr);
    cairo_surface_destroy(s);
    palette_reset();
}

static void test_widget(void) {
    if (no_display()) return;
    GtkWidget* b = add_button_new("New Tab");
    g_assert_true(g_object_is_floating(b));
    g_object_ref_sink(b);
    g_assert_true(GTK_IS_BUTTON(b));
    g_assert_false(gtk_button_get_has_frame(GTK_BUTTON(b)));
    g_assert_true(gtk_widget_has_css_class(b, "tab-add-btn"));
    g_assert_cmpint(gtk_widget_get_valign(b), ==, GTK_ALIGN_CENTER);
    g_assert_cmpstr(gtk_widget_get_tooltip_text(b), ==, "New Tab");
    GtkWidget* area = gtk_button_get_child(GTK_BUTTON(b));
    g_assert_true(GTK_IS_DRAWING_AREA(area));
    g_assert_cmpint(gtk_drawing_area_get_content_width(GTK_DRAWING_AREA(area)), ==, ADD_BUTTON_WIDTH);
    g_assert_cmpint(gtk_drawing_area_get_content_height(GTK_DRAWING_AREA(area)), ==, ADD_BUTTON_HEIGHT);
    g_object_unref(b);
    b = g_object_ref_sink(add_button_new(NULL));
    g_assert_null(gtk_widget_get_tooltip_text(b));
    g_object_unref(b);
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/add_button/draw", test_draw);
    g_test_add_func("/add_button/draw_small", test_draw_small);
    g_test_add_func("/add_button/widget", test_widget);
    return g_test_run();
}
