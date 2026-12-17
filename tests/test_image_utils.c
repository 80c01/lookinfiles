/* Unit tests of image_utils (rust/lookin/src/media/image_utils.rs): PNG
 * bytes decoded and scaled down (never up), data URIs, a WebP file's first
 * frame, the animated formats flagged, the local file of a path (with a
 * function set), textures of RGB and RGBA pixbufs, and a fit image following
 * the width of its text view (an animation expected, then set). Needs a
 * display: skipped without one. */
#include "media/image_utils.h"
#include "display_test.h"

#include <glib/gstdio.h>

/* Two 2x2 lossless frames (rust/lookin/tests/unit/media/webp_decoder.rs) */
static const guint8 WEBP[] = {
    0x52, 0x49, 0x46, 0x46, 0x84, 0x00, 0x00, 0x00, 0x57, 0x45, 0x42, 0x50, 0x56, 0x50, 0x38, 0x58, 0x0a, 0x00,
    0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x01, 0x00, 0x00, 0x41, 0x4e, 0x49, 0x4d, 0x06, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x03, 0x00, 0x41, 0x4e, 0x4d, 0x46, 0x28, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x01, 0x00, 0x00, 0x50, 0x00, 0x00, 0x02, 0x56, 0x50, 0x38, 0x4c,
    0x0f, 0x00, 0x00, 0x00, 0x2f, 0x01, 0x40, 0x00, 0x00, 0x07, 0x10, 0xfd, 0x8f, 0xfe, 0x07, 0x22, 0xa2, 0xff,
    0x01, 0x00, 0x41, 0x4e, 0x4d, 0x46, 0x28, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00,
    0x00, 0x01, 0x00, 0x00, 0x78, 0x00, 0x00, 0x00, 0x56, 0x50, 0x38, 0x4c, 0x0f, 0x00, 0x00, 0x00, 0x2f, 0x01,
    0x40, 0x00, 0x00, 0x07, 0x10, 0xd1, 0xff, 0xfe, 0x07, 0x22, 0xa2, 0xff, 0x01, 0x00,
};

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

static GdkPixbuf* solid(gint w, gint h, gboolean alpha, guint32 rgba) {
    GdkPixbuf* pix = gdk_pixbuf_new(GDK_COLORSPACE_RGB, alpha, 8, w, h);
    gdk_pixbuf_fill(pix, rgba);
    return pix;
}

static GBytes* png_of(GdkPixbuf* pix) {
    gchar* buf = NULL;
    gsize len = 0;
    g_assert_true(gdk_pixbuf_save_to_buffer(pix, &buf, &len, "png", NULL, NULL));
    return g_bytes_new_take(buf, len);
}

static void test_bytes(void) {
    GdkPixbuf* src = solid(40, 20, FALSE, 0x336699ff);
    GBytes* png = png_of(src);
    gsize len = 0;
    const guchar* data = g_bytes_get_data(png, &len);
    GdkPixbuf* full = pixbuf_from_bytes(data, len, 0);
    g_assert_cmpint(gdk_pixbuf_get_width(full), ==, 40);
    g_assert_cmpint(gdk_pixbuf_get_height(full), ==, 20);
    GdkPixbuf* same = pixbuf_from_bytes(data, len, 40); /* never scaled up, nor at its width */
    g_assert_cmpint(gdk_pixbuf_get_width(same), ==, 40);
    GdkPixbuf* less = pixbuf_from_bytes(data, len, 39); /* a pixel narrower: scaled */
    g_assert_cmpint(gdk_pixbuf_get_width(less), ==, 39);
    g_object_unref(less);
    GdkPixbuf* half = pixbuf_from_bytes(data, len, 10);
    g_assert_cmpint(gdk_pixbuf_get_width(half), ==, 10);
    g_assert_cmpint(gdk_pixbuf_get_height(half), ==, 5);
    GdkPixbuf* thin = pixbuf_from_bytes(data, len, 1); /* at least a pixel high */
    g_assert_cmpint(gdk_pixbuf_get_height(thin), ==, 1);
    g_assert_null(pixbuf_from_bytes(data, 0, 0));
    g_assert_null(pixbuf_from_bytes(NULL, 3, 0));
    g_assert_null(pixbuf_from_bytes((const guchar*)"nonsense", 8, 0));
    /* Data URIs */
    gchar* b64 = g_base64_encode(data, len);
    gchar* uri = g_strconcat("data:image/png;base64,", b64, NULL);
    GdkPixbuf* fromuri = pixbuf_from_data_uri(uri, 20);
    g_assert_cmpint(gdk_pixbuf_get_width(fromuri), ==, 20);
    gchar* plain = g_strconcat("data:image/png,", b64, NULL);
    g_assert_null(pixbuf_from_data_uri(plain, 0));
    gchar* text = g_strconcat("data:text/plain;base64,", b64, NULL);
    g_assert_null(pixbuf_from_data_uri(text, 0));
    g_assert_null(pixbuf_from_data_uri(NULL, 0));
    g_free(text);
    g_free(plain);
    g_free(uri);
    g_free(b64);
    g_object_unref(fromuri);
    g_object_unref(thin);
    g_object_unref(half);
    g_object_unref(same);
    g_object_unref(full);
    g_bytes_unref(png);
    g_object_unref(src);
}

static gchar* copy_func(const gchar* path) {
    return g_strconcat(path, ".copy", NULL);
}

static void test_files(void) {
    gchar* dir = g_dir_make_tmp("image-utils-XXXXXX", NULL);
    gchar* webp = g_build_filename(dir, "a.webp", NULL);
    g_file_set_contents(webp, (const gchar*)WEBP, sizeof(WEBP), NULL);
    gchar* png = g_build_filename(dir, "b.png", NULL);
    GdkPixbuf* src = solid(30, 10, TRUE, 0x11223344);
    gdk_pixbuf_save(src, png, "png", NULL, NULL);
    /* The first frame of a WebP, red, flagged as animated */
    GdkPixbuf* pix = pixbuf_from_file(webp, 0);
    g_assert_nonnull(pix);
    g_assert_cmpint(gdk_pixbuf_get_width(pix), ==, 2);
    g_assert_cmpint(gdk_pixbuf_get_n_channels(pix), ==, 4);
    g_assert_cmpstr(pixbuf_animated_file(pix), ==, webp);
    g_object_unref(pix);
    pix = pixbuf_from_file(webp, 1);
    g_assert_cmpint(gdk_pixbuf_get_width(pix), ==, 1);
    g_assert_cmpint(gdk_pixbuf_get_height(pix), ==, 1);
    g_object_unref(pix);
    /* A PNG: scaled to its width, not animated */
    pix = pixbuf_from_file(png, 15);
    g_assert_cmpint(gdk_pixbuf_get_width(pix), ==, 15);
    g_assert_cmpint(gdk_pixbuf_get_height(pix), ==, 5);
    g_assert_null(pixbuf_animated_file(pix));
    g_object_unref(pix);
    gchar* missing = g_build_filename(dir, "none.png", NULL);
    g_assert_null(pixbuf_from_file(missing, 0));
    g_assert_null(pixbuf_from_file(NULL, 0));
    /* The formats that may be animated */
    g_assert_true(file_may_be_animated((const guint8*)"GIF89a", 6));
    g_assert_false(file_may_be_animated((const guint8*)"GIF89", 5));
    g_assert_true(file_may_be_animated(WEBP, 12));
    g_assert_false(file_may_be_animated((const guint8*)"\x89PNG\r\n\x1a\n", 8));
    /* The local file */
    gchar* local = image_file_local(png);
    g_assert_cmpstr(local, ==, png);
    g_free(local);
    g_assert_null(image_file_local(dir));
    g_assert_null(image_file_local(missing));
    g_assert_null(image_file_local(NULL));
    image_file_set_func(copy_func);
    local = image_file_local(missing);
    g_assert_true(g_str_has_suffix(local, "none.png.copy"));
    g_free(local);
    image_file_set_func(NULL);
    g_object_unref(src);
    g_remove(webp);
    g_remove(png);
    g_rmdir(dir);
    g_free(missing);
    g_free(png);
    g_free(webp);
    g_free(dir);
}

static void test_texture(void) {
    GdkPixbuf* rgb = solid(3, 2, FALSE, 0x102030ff);
    GdkTexture* t = texture_new_for_pixbuf(rgb);
    g_assert_cmpint(gdk_texture_get_width(t), ==, 3);
    g_assert_cmpint(gdk_texture_get_height(t), ==, 2);
    g_assert_cmpint(gdk_texture_get_format(t), ==, GDK_MEMORY_R8G8B8);
    guchar px[3 * 2 * 4];
    gdk_texture_download(t, px, 12);
    g_assert_cmpuint(px[0], ==, 0x30); /* BGRA in memory, little-endian */
    g_assert_cmpuint(px[2], ==, 0x10);
    g_object_unref(t);
    GdkPixbuf* rgba = solid(2, 2, TRUE, 0x10203040);
    t = texture_new_for_pixbuf(rgba);
    g_assert_cmpint(gdk_texture_get_format(t), ==, GDK_MEMORY_R8G8B8A8);
    g_object_unref(t);
    g_object_unref(rgba);
    g_object_unref(rgb);
}

static void test_fit(void) {
    if (no_display()) return;
    GtkWidget* view = gtk_text_view_new();
    gtk_text_view_set_left_margin(GTK_TEXT_VIEW(view), 4);
    gtk_text_view_set_right_margin(GTK_TEXT_VIEW(view), 6);
    gtk_widget_set_size_request(view, 62, 40);
    GtkWidget* win = display_test_window(view);
    spin(100);
    GdkPixbuf* pix = solid(100, 33, FALSE, 0x445566ff);
    GdkTexture* t = texture_new_for_pixbuf(pix);
    GdkPaintable* fit = fit_image_new(t, GTK_TEXT_VIEW(view));
    gint width = gtk_widget_get_width(view);
    g_assert_cmpint(width, >=, 62);
    /* The view's width less its margins and 2 pixels of slack */
    g_assert_cmpint(gdk_paintable_get_intrinsic_width(fit), ==, width - 12);
    gint w = width - 12;
    g_assert_cmpint(gdk_paintable_get_intrinsic_height(fit), ==, (gint)(33.0 * w / 100 + 0.5));
    g_assert_cmpfloat(gdk_paintable_get_intrinsic_aspect_ratio(fit), ==, 100.0 / 33);
    g_assert_cmpint(gdk_paintable_get_flags(fit), ==, GDK_PAINTABLE_STATIC_CONTENTS);
    /* Without a view: its natural size */
    GdkPaintable* natural = fit_image_new(t, NULL);
    g_assert_cmpint(gdk_paintable_get_intrinsic_width(natural), ==, 100);
    g_assert_cmpint(gdk_paintable_get_intrinsic_height(natural), ==, 33);
    /* The view wider than the picture: its natural width, at idle */
    gtk_widget_set_size_request(view, 300, 40);
    spin(300);
    g_assert_cmpint(gdk_paintable_get_intrinsic_width(fit), ==, 100);
    g_assert_cmpint(gdk_paintable_get_intrinsic_height(fit), ==, 33);
    /* An animation */
    fit_image_expect_animation(LOOKIN_FIT_IMAGE(natural));
    g_assert_cmpint(gdk_paintable_get_flags(natural), ==, 0);
    GdkPixbuf* other = solid(4, 4, FALSE, 0x00ff00ff);
    GdkTexture* frame = texture_new_for_pixbuf(other);
    fit_image_set_animation(LOOKIN_FIT_IMAGE(fit), GDK_PAINTABLE(frame));
    g_assert_cmpint(gdk_paintable_get_flags(fit), ==, 0);
    GtkSnapshot* snap = gtk_snapshot_new();
    gdk_paintable_snapshot(fit, snap, 8, 8);
    GskRenderNode* node = gtk_snapshot_free_to_node(snap);
    g_assert_nonnull(node);
    g_assert_true(gsk_texture_node_get_texture(node) == frame); /* the animation drawn */
    gsk_render_node_unref(node);
    g_object_unref(frame);
    g_object_unref(other);
    g_object_unref(natural);
    g_object_unref(fit);
    g_object_unref(t);
    g_object_unref(pix);
    gtk_window_destroy(GTK_WINDOW(win));
    spin(30);
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/image_utils/bytes", test_bytes);
    g_test_add_func("/image_utils/files", test_files);
    g_test_add_func("/image_utils/texture", test_texture);
    g_test_add_func("/image_utils/fit", test_fit);
    return g_test_run();
}
