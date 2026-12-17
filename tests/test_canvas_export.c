/* Unit tests of canvas_export (rust/lookin/src/canvas/canvas_export.rs): the
 * page written as PNG (twice its size, the blocks' box with a margin of 24,
 * not past the page's top-left corner, the page's background) and as SVG;
 * an empty page, a path that cannot be written; a bare surface with a
 * widget that is not a block (the background painted under the blocks, the
 * SVG not scaled). Needs a display: skipped without one. */
#include "display_test.h"

#include "canvas/canvas_export.h"
#include "canvas/canvas_item.h"
#include "canvas_page_test.h"
#include "theme/palette.h"

#include <glib/gstdio.h>

static void open_page(PageTest* t, gint x, gint y) {
    CanvasDoc* doc = canvas_doc_new();
    CanvasBlock* b = canvas_doc_add_shape(doc, x, y, 80, 60, CANVAS_SHAPE_RECT);
    b->fill_style = CANVAS_FILL_SOLID;
    canvas_doc_add_shape(doc, x + 200, y + 100, 40, 40, CANVAS_SHAPE_ELLIPSE);
    page_test_open(t, doc);
    canvas_page_deselect(t->page);
    page_test_run(100);
}

static void test_png(void) {
    if (no_display()) return;
    PageTest t;
    open_page(&t, 100, 120);
    gchar* path = g_build_filename(t.base, "out.png", NULL);
    GError* error = NULL;
    g_assert_true(canvas_export_picture(t.page->surface, path, FALSE, &error));
    g_assert_no_error(error);
    GdkPixbuf* pb = gdk_pixbuf_new_from_file(path, &error);
    g_assert_no_error(error);
    /* The box (100, 120) - (340, 260), 24 around, twice as big */
    g_assert_cmpint(gdk_pixbuf_get_width(pb), ==, (240 + 48) * 2);
    g_assert_cmpint(gdk_pixbuf_get_height(pb), ==, (140 + 48) * 2);
    /* The corner: the page's background */
    gdouble r, g, b;
    palette_rgb(PAL_BG_VIEW, &r, &g, &b);
    const guchar* px = gdk_pixbuf_get_pixels(pb);
    g_assert_cmpint(ABS(px[0] - (gint)(r * 255 + 0.5)), <=, 1);
    g_assert_cmpint(ABS(px[1] - (gint)(g * 255 + 0.5)), <=, 1);
    g_assert_cmpint(ABS(px[2] - (gint)(b * 255 + 0.5)), <=, 1);
    if (gdk_pixbuf_get_has_alpha(pb)) g_assert_cmpint(px[3], ==, 255);
    /* The filled rectangle drawn inside: not the background there */
    gint stride = gdk_pixbuf_get_rowstride(pb), nc = gdk_pixbuf_get_n_channels(pb);
    const guchar* in = px + (24 + 30) * 2 * stride + (24 + 40) * 2 * nc;
    g_assert_true(ABS(in[0] - px[0]) + ABS(in[1] - px[1]) + ABS(in[2] - px[2]) > 10);
    g_object_unref(pb);
    g_free(path);
    page_test_close(&t);
}

static void test_edge_svg(void) {
    if (no_display()) return;
    PageTest t;
    /* Near the page's corner: the margin cut there */
    open_page(&t, 10, 5);
    gchar* path = g_build_filename(t.base, "out.png", NULL);
    g_assert_true(canvas_export_picture(t.page->surface, path, FALSE, NULL));
    GdkPixbuf* pb = gdk_pixbuf_new_from_file(path, NULL);
    g_assert_cmpint(gdk_pixbuf_get_width(pb), ==, (250 + 24) * 2);
    g_assert_cmpint(gdk_pixbuf_get_height(pb), ==, (145 + 24) * 2);
    g_object_unref(pb);
    g_free(path);
    /* SVG: at the page's scale */
    path = g_build_filename(t.base, "out.svg", NULL);
    GError* error = NULL;
    g_assert_true(canvas_export_picture(t.page->surface, path, TRUE, &error));
    g_assert_no_error(error);
    gchar* svg = NULL;
    g_assert_true(g_file_get_contents(path, &svg, NULL, NULL));
    g_assert_nonnull(strstr(svg, "<svg"));
    g_assert_nonnull(strstr(svg, "width=\"274\""));
    g_assert_nonnull(strstr(svg, "height=\"169\""));
    g_free(svg);
    g_free(path);
    /* A folder that does not exist: an error */
    path = g_build_filename(t.base, "no", "such", "out.png", NULL);
    g_assert_false(canvas_export_picture(t.page->surface, path, FALSE, &error));
    g_assert_nonnull(error);
    g_clear_error(&error);
    g_free(path);
    /* Empty: an error */
    canvas_page_select_all(t.page);
    canvas_page_remove_selected(t.page);
    path = g_build_filename(t.base, "empty.png", NULL);
    g_assert_false(canvas_export_picture(t.page->surface, path, FALSE, &error));
    g_assert_error(error, G_IO_ERROR, G_IO_ERROR_FAILED);
    g_assert_cmpstr(error->message, ==, "The canvas is empty.");
    g_clear_error(&error);
    g_assert_false(g_file_test(path, G_FILE_TEST_EXISTS));
    g_free(path);
    page_test_close(&t);
}

/* The colour at (x, y) of pb is the page's background */
static gboolean is_bg(GdkPixbuf* pb, gint x, gint y) {
    gdouble r, g, b;
    palette_rgb(PAL_BG_VIEW, &r, &g, &b);
    const guchar* px =
        gdk_pixbuf_get_pixels(pb) + y * gdk_pixbuf_get_rowstride(pb) + x * gdk_pixbuf_get_n_channels(pb);
    return ABS(px[0] - (gint)(r * 255 + 0.5)) <= 1 && ABS(px[1] - (gint)(g * 255 + 0.5)) <= 1 &&
           ABS(px[2] - (gint)(b * 255 + 0.5)) <= 1;
}

static void test_bare(void) {
    if (no_display()) return;
    /* A surface that draws no background of its own, a widget that is not
     * a block first on it */
    GtkWidget* win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(win), 400, 300);
    GtkWidget* fixed = gtk_fixed_new();
    gtk_window_set_child(GTK_WINDOW(win), fixed);
    gtk_fixed_put(GTK_FIXED(fixed), gtk_label_new("not a block"), 0, 0);
    CanvasDoc* doc = canvas_doc_new();
    CanvasBlock* blk = canvas_doc_add_shape(doc, 100, 80, 60, 40, CANVAS_SHAPE_RECT);
    blk->fill_style = CANVAS_FILL_SOLID;
    CanvasItem* it = canvas_item_add(NULL, fixed, NULL, blk, NULL, FALSE);
    gtk_window_present(GTK_WINDOW(win));
    page_test_run(150);
    CanvasRect box;
    canvas_item_bounds(it, &box);
    gchar* base = g_dir_make_tmp("canvas-export-XXXXXX", NULL);
    gchar* path = g_build_filename(base, "bare.png", NULL);
    g_assert_true(canvas_export_picture(fixed, path, FALSE, NULL));
    GdkPixbuf* pb = gdk_pixbuf_new_from_file(path, NULL);
    g_assert_nonnull(pb);
    /* The box of the block alone, the page's background painted under it */
    g_assert_cmpint(gdk_pixbuf_get_width(pb), ==, (box.w + 48) * 2);
    g_assert_cmpint(gdk_pixbuf_get_height(pb), ==, (box.h + 48) * 2);
    g_assert_true(is_bg(pb, 2, 2));
    g_assert_false(is_bg(pb, (24 + 30) * 2, (24 + 20) * 2));
    g_object_unref(pb);
    g_remove(path);
    g_free(path);
    /* SVG at the page's scale: the block not drawn past its place */
    path = g_build_filename(base, "bare.svg", NULL);
    g_assert_true(canvas_export_picture(fixed, path, TRUE, NULL));
    pb = gdk_pixbuf_new_from_file(path, NULL);
    g_assert_nonnull(pb);
    g_assert_cmpint(gdk_pixbuf_get_width(pb), ==, box.w + 48);
    g_assert_true(is_bg(pb, 2, 2));
    g_assert_false(is_bg(pb, 24 + 30, 24 + 20));
    g_assert_true(is_bg(pb, 24 + box.w + 10, 24 + 20));
    g_object_unref(pb);
    g_remove(path);
    g_free(path);
    g_rmdir(base);
    g_free(base);
    gtk_window_destroy(GTK_WINDOW(win));
    page_test_run(20);
    canvas_doc_free(doc);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/canvas_export/png", test_png);
    g_test_add_func("/canvas_export/edge_svg", test_edge_svg);
    g_test_add_func("/canvas_export/bare", test_bare);
    return g_test_run();
}
