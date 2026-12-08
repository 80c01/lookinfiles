/* Unit tests of animation (rust/lookin/src/media/animation.rs): frames of a
 * GIF (one frame: none; cancelled: none; refused when the memory budget
 * would make them too small), a paintable playing them at their size, stopping
 * on the last frame after its plays, a frame at least 20 ms. Needs a
 * display: skipped without one. */
#include "media/animation.h"
#include "../tools/rust_diff/gif_writer.h"
#include "display_test.h"

#include <glib/gstdio.h>
#include <string.h>
#include <gtk/gtk.h>

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

/* A GIF of frames frames of 4x2, each of one colour, delay_cs each */
static gchar* write_gif(const gchar* dir, const gchar* name, guint frames, gint loops, guint delay_cs) {
    GByteArray* a = gif_begin(4, 2, loops);
    for (guint k = 0; k < frames; k++) {
        guint8 idx[8];
        memset(idx, (gint)(1 + k % 3), sizeof(idx));
        gif_frame(a, 0, 0, 4, 2, idx, 0, -1, delay_cs);
    }
    GBytes* bytes = gif_finish(a);
    gchar* path = g_build_filename(dir, name, NULL);
    gsize len = 0;
    const gchar* data = g_bytes_get_data(bytes, &len);
    g_file_set_contents(path, data, (gssize)len, NULL);
    g_bytes_unref(bytes);
    return path;
}

static guint8 red_of_frame(GdkPaintable* p) {
    GtkSnapshot* snap = gtk_snapshot_new();
    gdk_paintable_snapshot(p, snap, 4, 2);
    GskRenderNode* node = gtk_snapshot_free_to_node(snap);
    GdkTexture* t = gsk_texture_node_get_texture(node);
    guint8 px[4 * 2 * 4];
    gdk_texture_download(t, px, 16);
    gsk_render_node_unref(node);
    return px[2]; /* BGRA */
}

static gint invalidations;

static void on_invalidate(GdkPaintable* p, gpointer data) {
    (void)p;
    (void)data;
    invalidations++;
}

static void test_load(void) {
    if (no_display()) return;
    gchar* dir = g_dir_make_tmp("animation-XXXXXX", NULL);
    gchar* one = write_gif(dir, "one.gif", 1, 0, 5);
    gchar* three = write_gif(dir, "three.gif", 3, 0, 5);
    g_assert_null(animation_frames_load(one, 4, 2, NULL));
    gchar* missing = g_build_filename(dir, "none.gif", NULL);
    g_assert_null(animation_frames_load(missing, 4, 2, NULL));
    GCancellable* cancel = g_cancellable_new();
    g_cancellable_cancel(cancel);
    g_assert_null(animation_frames_load(three, 4, 2, cancel));
    g_object_unref(cancel);
    AnimationFrames* frames = animation_frames_load(three, 40, 20, NULL);
    g_assert_nonnull(frames);
    GdkPaintable* p = lookin_animation_new(frames);
    g_assert_cmpint(gdk_paintable_get_intrinsic_width(p), ==, 40);
    g_assert_cmpint(gdk_paintable_get_intrinsic_height(p), ==, 20);
    g_object_unref(p);
    /* Too big for the budget of one animation (256 MB) to show it at a
     * quarter of its size at least: refused */
    for (gint i = 0; i < 3; i++) g_assert_null(animation_frames_load(three, 30000, 30000, NULL));
    /* The budget given back each time (512 MB in all): a small one still loads */
    frames = animation_frames_load(three, 4, 2, NULL);
    g_assert_nonnull(frames);
    animation_frames_free(frames);
    animation_frames_free(NULL);
    g_remove(one);
    g_remove(three);
    g_rmdir(dir);
    g_free(missing);
    g_free(three);
    g_free(one);
    g_free(dir);
}

static void test_play(void) {
    if (no_display()) return;
    gchar* dir = g_dir_make_tmp("animation-XXXXXX", NULL);
    /* 3 frames, red / green / blue, a loop count of 2 (played 3 times), 20 ms
     * a frame (0 or 1 cs would be 100 ms) */
    gchar* twice = write_gif(dir, "twice.gif", 3, 2, 2);
    AnimationFrames* frames = animation_frames_load(twice, 4, 2, NULL);
    GdkPaintable* p = lookin_animation_new(frames);
    g_signal_connect(p, "invalidate-contents", G_CALLBACK(on_invalidate), NULL);
    invalidations = 0;
    g_assert_cmpuint(red_of_frame(p), ==, 255); /* frame 0: red */
    spin(10);
    g_assert_cmpint(invalidations, ==, 0); /* 20 ms at least */
    spin(400);
    /* Played 3 times: 8 changes, ended on the last frame (blue) */
    g_assert_cmpint(invalidations, ==, 8);
    g_assert_cmpuint(red_of_frame(p), ==, 0);
    g_object_unref(p);
    /* Forever: still going */
    gchar* forever = write_gif(dir, "forever.gif", 2, 0, 2);
    p = lookin_animation_new(animation_frames_load(forever, 4, 2, NULL));
    g_signal_connect(p, "invalidate-contents", G_CALLBACK(on_invalidate), NULL);
    invalidations = 0;
    spin(400);
    g_assert_cmpint(invalidations, >, 6);
    g_object_unref(p);
    spin(50); /* the timer gone with it */
    g_remove(twice);
    g_remove(forever);
    g_rmdir(dir);
    g_free(forever);
    g_free(twice);
    g_free(dir);
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/animation/load", test_load);
    g_test_add_func("/animation/play", test_play);
    return g_test_run();
}
