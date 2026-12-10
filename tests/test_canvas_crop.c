/* Unit tests of canvas_crop (rust/lookin/src/canvas/canvas_crop.rs): a
 * cropped picture drawn, and the Crop dialog (its start frame, the size
 * label, a corner dragged, the frame moved, Reset, Apply, Cancel, the
 * destroy notify). Needs a display: skipped without one. */
#include "canvas/canvas_crop.h"
#include "widgets/dialog.h"
#include "display_test.h"

#include <gdk-pixbuf/gdk-pixbuf.h>
#include <glib/gstdio.h>

static GString* calls;

static void on_done(double x, double y, double w, double h, gpointer data) {
    g_string_append_printf(calls, "done %.6f %.6f %.6f %.6f %d;", x, y, w, h, GPOINTER_TO_INT(data));
}

static void on_destroy(gpointer data) {
    g_string_append_printf(calls, "destroy %d;", GPOINTER_TO_INT(data));
}

/* A picture w x h: its left half red, its right half blue */
static gchar* picture_new(gint w, gint h) {
    GdkPixbuf* pb = gdk_pixbuf_new(GDK_COLORSPACE_RGB, FALSE, 8, w, h);
    guchar* px = gdk_pixbuf_get_pixels(pb);
    gint stride = gdk_pixbuf_get_rowstride(pb);
    for (gint y = 0; y < h; y++) {
        for (gint x = 0; x < w; x++) {
            guchar* p = px + y * stride + 3 * x;
            p[0] = x < w / 2 ? 255 : 0;
            p[1] = 0;
            p[2] = x < w / 2 ? 0 : 255;
        }
    }
    gchar* path = g_build_filename(g_get_tmp_dir(), "test-canvas-crop.png", NULL);
    g_assert_true(gdk_pixbuf_save(pb, path, "png", NULL, NULL));
    g_object_unref(pb);
    return path;
}

static guint32 pixel(cairo_surface_t* s, gint x, gint y) {
    cairo_surface_flush(s);
    return *(const guint32*)(cairo_image_surface_get_data(s) + y * cairo_image_surface_get_stride(s) + 4 * x);
}

static void test_draw(void) {
    if (no_display()) return;
    gchar* path = picture_new(40, 20);
    cairo_surface_t* s = cairo_image_surface_create(CAIRO_FORMAT_ARGB32, 10, 10);
    cairo_t* cr = cairo_create(s);
    /* Nothing: no cairo, no file, a missing one, no size */
    canvas_draw_cropped_image(NULL, path, 0, 0, 1, 1, 10, 10);
    canvas_draw_cropped_image(cr, NULL, 0, 0, 1, 1, 10, 10);
    canvas_draw_cropped_image(cr, "/nonexistent/picture.png", 0, 0, 1, 1, 10, 10);
    canvas_draw_cropped_image(cr, path, 0, 0, 1, 1, 0, 10);
    canvas_draw_cropped_image(cr, path, 0, 0, 1, 1, 10, -1);
    g_assert_cmphex(pixel(s, 5, 5), ==, 0);
    /* The right half, scaled to the whole surface: blue */
    canvas_draw_cropped_image(cr, path, 0.5, 0, 0.5, 1, 10, 10);
    g_assert_cmphex(pixel(s, 0, 0), ==, 0xff0000ff);
    g_assert_cmphex(pixel(s, 9, 9), ==, 0xff0000ff);
    /* The whole picture: red then blue */
    canvas_draw_cropped_image(cr, path, 0, 0, 1, 1, 10, 10);
    g_assert_cmphex(pixel(s, 1, 5), ==, 0xffff0000);
    g_assert_cmphex(pixel(s, 8, 5), ==, 0xff0000ff);
    /* Out of the picture: clamped to its last column */
    canvas_draw_cropped_image(cr, path, 1.5, -1, 2, 3, 10, 10);
    g_assert_cmphex(pixel(s, 1, 1), ==, 0xff0000ff);
    /* Only the destination size is painted */
    cairo_set_operator(cr, CAIRO_OPERATOR_CLEAR);
    cairo_paint(cr);
    cairo_set_operator(cr, CAIRO_OPERATOR_OVER);
    canvas_draw_cropped_image(cr, path, 0, 0, 0.5, 1, 4, 3);
    g_assert_cmphex(pixel(s, 3, 2), ==, 0xffff0000);
    g_assert_cmphex(pixel(s, 4, 2), ==, 0);
    g_assert_cmphex(pixel(s, 3, 3), ==, 0);
    cairo_destroy(cr);
    cairo_surface_destroy(s);
    g_remove(path);
    g_free(path);
}

typedef struct {
    GtkWidget* win;
    AppDialog* dialog;
    GtkWidget* area;
    GtkWidget* size;
    GtkGesture* drag;
} Crop;

static GtkWidget* find(GtkWidget* w, GType type, const gchar* text) {
    if (G_TYPE_CHECK_INSTANCE_TYPE(w, type) &&
        (text == NULL || (GTK_IS_LABEL(w) && strstr(gtk_label_get_text(GTK_LABEL(w)), text) != NULL))) {
        return w;
    }
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = find(c, type, text);
        if (f != NULL) return f;
    }
    return NULL;
}

static void settle(GtkWidget* w) {
    cairo_surface_t* s = display_test_render(w);
    cairo_surface_destroy(s);
}

static gboolean open_crop(Crop* c, const gchar* path, double x, double y, double w, double h, gint id) {
    if (c->win == NULL) c->win = display_test_window(app_dialog_window_overlay_new(gtk_label_new("page")));
    canvas_crop_dialog_show(GTK_WINDOW(c->win), path, x, y, w, h, on_done, GINT_TO_POINTER(id), on_destroy);
    GtkWidget* d = find(c->win, APP_TYPE_DIALOG, NULL);
    c->dialog = d != NULL ? APP_DIALOG(d) : NULL;
    if (d == NULL) return FALSE;
    c->area = find(d, GTK_TYPE_DRAWING_AREA, NULL);
    c->size = find(d, GTK_TYPE_LABEL, "pixels");
    GListModel* ctl = gtk_widget_observe_controllers(c->area);
    c->drag = NULL;
    for (guint i = 0; i < g_list_model_get_n_items(ctl); i++) {
        GObject* o = g_list_model_get_item(ctl, i);
        if (GTK_IS_GESTURE_DRAG(o)) c->drag = GTK_GESTURE(o);
        g_object_unref(o);
    }
    g_object_unref(ctl);
    settle(c->area);
    return TRUE;
}

static const gchar* size_text(Crop* c) {
    return gtk_label_get_text(GTK_LABEL(c->size));
}

/* Where the picture (pw x ph) is shown in the area: scale and origin */
static void placement(Crop* c, gint pw, gint ph, double* scale, double* ox, double* oy) {
    gint w = gtk_widget_get_width(c->area), h = gtk_widget_get_height(c->area);
    *scale = MIN((w - 28.0) / pw, (h - 28.0) / ph);
    *ox = (w - pw * *scale) / 2.0;
    *oy = (h - ph * *scale) / 2.0;
}

static void drag(Crop* c, double x, double y, double dx, double dy) {
    g_signal_emit_by_name(c->drag, "drag-begin", x, y);
    g_signal_emit_by_name(c->drag, "drag-update", dx, dy);
    g_signal_emit_by_name(c->drag, "drag-end", dx, dy);
}

static void test_dialog(void) {
    if (no_display()) return;
    calls = g_string_new(NULL);
    gchar* path = picture_new(40, 20);
    Crop c = {0};
    /* No picture, no window: no dialog, the data freed */
    g_assert_false(open_crop(&c, "/nonexistent/picture.png", 0, 0, 1, 1, 1));
    canvas_crop_dialog_show(NULL, path, 0, 0, 1, 1, on_done, GINT_TO_POINTER(2), on_destroy);
    canvas_crop_dialog_show(GTK_WINDOW(c.win), NULL, 0, 0, 1, 1, on_done, GINT_TO_POINTER(3), NULL);
    g_assert_cmpstr(calls->str, ==, "destroy 1;destroy 2;");
    g_string_truncate(calls, 0);

    /* A frame of a quarter of the picture, its size shown */
    g_assert_true(open_crop(&c, path, 0.25, 0.25, 0.5, 0.5, 4));
    g_assert_cmpstr(size_text(&c), ==, "20 × 10 pixels");
    g_assert_cmpint(gtk_widget_get_width(c.area), >=, 360);
    g_assert_cmpint(gtk_widget_get_height(c.area), >=, 240);
    g_assert_nonnull(c.drag);
    double scale, ox, oy;
    placement(&c, 40, 20, &scale, &ox, &oy);
    /* Its bottom right corner dragged half way in: 10 wide, 5 high */
    double bx = ox + 0.75 * 40 * scale, by = oy + 0.75 * 20 * scale;
    drag(&c, bx + 3, by - 2, -0.25 * 40 * scale, -0.125 * 20 * scale);
    g_assert_cmpstr(size_text(&c), ==, "10 × 8 pixels");
    /* Dragged past the opposite corner: 8 pixels at least */
    drag(&c, ox + 0.5 * 40 * scale, oy + 0.625 * 20 * scale, -400, -400);
    g_assert_cmpstr(size_text(&c), ==, "8 × 8 pixels");
    /* Reset: the whole picture, the dialog still open */
    app_dialog_response(c.dialog, APP_RESPONSE_REJECT);
    g_assert_cmpstr(size_text(&c), ==, "40 × 20 pixels");
    g_assert_nonnull(find(c.win, APP_TYPE_DIALOG, NULL));
    g_assert_cmpstr(calls->str, ==, "");
    /* Top left corner dragged right and down by a quarter */
    settle(c.area);
    drag(&c, ox - 4, oy + 4, 0.25 * 40 * scale, 0.25 * 20 * scale);
    g_assert_cmpstr(size_text(&c), ==, "30 × 15 pixels");
    /* The frame moved far left and up: kept in the picture */
    drag(&c, ox + 0.6 * 40 * scale, oy + 0.6 * 20 * scale, -1000, -1000);
    g_assert_cmpstr(size_text(&c), ==, "30 × 15 pixels");
    /* A press outside the frame and the picture: nothing */
    drag(&c, 2, 2, 50, 50);
    g_assert_cmpstr(size_text(&c), ==, "30 × 15 pixels");
    /* Moved far right and down: kept in the picture */
    drag(&c, ox + 0.3 * 40 * scale, oy + 0.3 * 20 * scale, 1000, 1000);
    g_assert_cmpstr(size_text(&c), ==, "30 × 15 pixels");
    /* Its bottom left corner dragged right by a quarter */
    drag(&c, ox + 0.25 * 40 * scale, oy + 20 * scale, 0.25 * 40 * scale, 0);
    g_assert_cmpstr(size_text(&c), ==, "20 × 15 pixels");
    /* Above the frame, in the picture: nothing either */
    drag(&c, ox + 0.7 * 40 * scale, oy + 0.1 * 20 * scale, -1000, 0);
    /* Apply: the frame given back, the dialog gone */
    app_dialog_response(c.dialog, APP_RESPONSE_APPLY);
    g_assert_cmpstr(calls->str, ==, "done 0.500000 0.250000 0.500000 0.750000 4;destroy 4;");
    g_assert_null(find(c.win, APP_TYPE_DIALOG, NULL));
    g_string_truncate(calls, 0);

    /* A frame out of the picture: the whole picture; Cancel gives nothing */
    g_assert_true(open_crop(&c, path, 0.5, 0.5, 0.75, 0.2, 5));
    g_assert_cmpstr(size_text(&c), ==, "40 × 20 pixels");
    app_dialog_response(c.dialog, APP_RESPONSE_CANCEL);
    g_assert_cmpstr(calls->str, ==, "destroy 5;");
    g_string_truncate(calls, 0);
    /* OK applies too; a frame inside the picture but for rounding kept,
     * cut at its side */
    g_assert_true(open_crop(&c, path, 0.5, 0.0, 0.50008, 1.0, 6));
    g_assert_cmpstr(size_text(&c), ==, "20 × 20 pixels");
    app_dialog_response(c.dialog, APP_RESPONSE_OK);
    g_assert_cmpstr(calls->str, ==, "done 0.500000 0.000000 0.500000 1.000000 6;destroy 6;");

    gtk_window_destroy(GTK_WINDOW(c.win));
    g_remove(path);
    g_free(path);
    g_string_free(calls, TRUE);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/canvas_crop/draw", test_draw);
    g_test_add_func("/canvas_crop/dialog", test_dialog);
    return g_test_run();
}
