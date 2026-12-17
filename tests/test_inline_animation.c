/* Unit tests of inline_animation (rust/lookin/src/media/inline_animation.rs):
 * a still picture gives a static fit image; an animated GIF shows its first
 * frame, flagged as changing, then plays once its frames are decoded and
 * ends on its last frame; released at once, its decoding stops. Needs a
 * display: skipped without one. */
#include "media/inline_animation.h"
#include "media/image_utils.h"
#include "../tools/rust_diff/gif_writer.h"
#include "display_test.h"

#include <glib/gstdio.h>
#include <string.h>

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

static gint texture_width;
static gint texture_height;

/* The red of the frame drawn at its size (its texture's size kept) */
static guint8 red_of(GdkPaintable* p, gint w, gint h) {
    GtkSnapshot* snap = gtk_snapshot_new();
    gdk_paintable_snapshot(p, snap, w, h);
    GskRenderNode* node = gtk_snapshot_free_to_node(snap);
    GskRenderNodeType type = gsk_render_node_get_node_type(node);
    GdkTexture* t = type == GSK_TEXTURE_NODE ? gsk_texture_node_get_texture(node)
                                             : gsk_texture_scale_node_get_texture(node);
    gint tw = gdk_texture_get_width(t);
    texture_width = tw;
    texture_height = gdk_texture_get_height(t);
    guchar* px = g_malloc((gsize)tw * gdk_texture_get_height(t) * 4);
    gdk_texture_download(t, px, (gsize)tw * 4);
    guint8 red = px[2]; /* BGRA */
    g_free(px);
    gsk_render_node_unref(node);
    return red;
}

static void test_images(void) {
    if (no_display()) return;
    gchar* dir = g_dir_make_tmp("inline-animation-XXXXXX", NULL);
    /* 6x4, red then green then blue, played once (no loop extension) */
    GByteArray* a = gif_begin(6, 4, -1);
    for (guint k = 0; k < 3; k++) {
        guint8 idx[24];
        memset(idx, (gint)(1 + k), sizeof(idx));
        gif_frame(a, 0, 0, 6, 4, idx, 0, -1, 2);
    }
    GBytes* bytes = gif_finish(a);
    gchar* gif = g_build_filename(dir, "a.gif", NULL);
    gsize len = 0;
    const gchar* data = g_bytes_get_data(bytes, &len);
    g_file_set_contents(gif, data, (gssize)len, NULL);
    g_bytes_unref(bytes);

    GdkPixbuf* pix = pixbuf_from_file(gif, 0);
    g_assert_nonnull(pix);
    GdkPaintable* p = inline_image_new(pix, NULL);
    g_assert_cmpint(gdk_paintable_get_intrinsic_width(p), ==, 6);
    g_assert_cmpint(gdk_paintable_get_intrinsic_height(p), ==, 4);
    g_assert_cmpint(gdk_paintable_get_flags(p), ==, 0); /* an animation comes */
    g_assert_cmpuint(red_of(p, 6, 4), ==, 255);         /* the first frame */
    /* Decoded, played once (3 frames of 20 ms): ends on blue */
    spin(600);
    g_assert_cmpuint(red_of(p, 6, 4), ==, 0);
    /* Decoded at the picture's size */
    g_assert_cmpint(texture_width, ==, 6);
    g_assert_cmpint(texture_height, ==, 4);
    g_object_unref(p);
    /* Released at once: its decoding is cancelled, nothing left behind */
    p = inline_image_new(pix, NULL);
    g_object_unref(p);
    spin(100);
    g_object_unref(pix);

    /* A still picture */
    GdkPixbuf* still = gdk_pixbuf_new(GDK_COLORSPACE_RGB, FALSE, 8, 5, 3);
    gdk_pixbuf_fill(still, 0x00ff00ff);
    p = inline_image_new(still, NULL);
    g_assert_cmpint(gdk_paintable_get_flags(p), ==, GDK_PAINTABLE_STATIC_CONTENTS);
    g_assert_cmpint(gdk_paintable_get_intrinsic_width(p), ==, 5);
    g_object_unref(p);
    g_object_unref(still);
    g_remove(gif);
    g_rmdir(dir);
    g_free(gif);
    g_free(dir);
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/inline_animation/images", test_images);
    return g_test_run();
}
