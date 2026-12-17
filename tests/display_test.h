/* For the unit tests of widget modules (DISPLAY_TESTS in the Makefile,
 * which make test runs under xvfb-run when there is no display): GTK
 * started once, the test skipped without a display. */
#ifndef DISPLAY_TEST_H
#define DISPLAY_TEST_H

#include <gtk/gtk.h>

/* TRUE (and the test skipped) without a display; start each test with
 * if (no_display()) return; */
static inline gboolean no_display(void) {
    static gint state = -1;
    if (state < 0) {
        /* No accessibility bus: its warning would be fatal in a test */
        g_setenv("GTK_A11Y", "none", TRUE);
        /* Mesa warns on stderr under an X server without DRI3 (Xvfb on CI):
         * keep it out of the tests that compare stderr */
        g_setenv("EGL_LOG_LEVEL", "fatal", TRUE);
#ifndef HAVE_GSTREAMER
        /* Built without GStreamer, a media stream is GTK's own GtkMediaFile:
         * keep GTK's GStreamer backend (installed on CI) out of the tests, as
         * on a machine without it; it asserts on a stream with no file */
        g_setenv("GTK_MEDIA", "none", TRUE);
#endif
        state = gtk_init_check();
    }
    if (state) return FALSE;
    g_test_skip("no display (run under xvfb-run)");
    return TRUE;
}

static inline gboolean display_test_tick(GtkWidget* w, GdkFrameClock* clock, gpointer data) {
    (void)w;
    (void)clock;
    (*(gint*)data)++;
    return G_SOURCE_CONTINUE;
}

/* A window of the test holding w, presented and mapped (caller destroys
 * it with gtk_window_destroy()) */
static inline GtkWidget* display_test_window(GtkWidget* w) {
    GtkWidget* win = gtk_window_new();
    gtk_window_set_child(GTK_WINDOW(win), w);
    gtk_window_present(GTK_WINDOW(win));
    gint64 end = g_get_monotonic_time() + 2 * G_USEC_PER_SEC;
    while (!gtk_widget_get_mapped(w) && g_get_monotonic_time() < end) g_main_context_iteration(NULL, FALSE);
    g_assert_true(gtk_widget_get_mapped(w));
    return win;
}

/* What w (mapped) last drew, after two frames, as an image surface of its
 * size (caller destroys it) */
static inline cairo_surface_t* display_test_render(GtkWidget* w) {
    gint frames = 0;
    guint id = gtk_widget_add_tick_callback(w, display_test_tick, &frames, NULL);
    gint64 end = g_get_monotonic_time() + G_USEC_PER_SEC;
    while (frames < 2 && g_get_monotonic_time() < end) g_main_context_iteration(NULL, FALSE);
    gtk_widget_remove_tick_callback(w, id);
    gint width = MAX(gtk_widget_get_width(w), 1), height = MAX(gtk_widget_get_height(w), 1);
    GdkPaintable* paintable = gtk_widget_paintable_new(w);
    GtkSnapshot* snapshot = gtk_snapshot_new();
    gdk_paintable_snapshot(paintable, GDK_SNAPSHOT(snapshot), width, height);
    GskRenderNode* node = gtk_snapshot_free_to_node(snapshot);
    cairo_surface_t* surface = cairo_image_surface_create(CAIRO_FORMAT_ARGB32, width, height);
    if (node != NULL) {
        cairo_t* cr = cairo_create(surface);
        gsk_render_node_draw(node, cr);
        cairo_destroy(cr);
        gsk_render_node_unref(node);
    }
    cairo_surface_flush(surface);
    g_object_unref(paintable);
    return surface;
}

/* Pixels of a surface not fully transparent */
static inline gint display_test_painted(cairo_surface_t* s) {
    gint n = 0, stride = cairo_image_surface_get_stride(s);
    const guchar* data = cairo_image_surface_get_data(s);
    for (gint y = 0; y < cairo_image_surface_get_height(s); y++) {
        for (gint x = 0; x < cairo_image_surface_get_width(s); x++) n += (((const guint32*)(data + y * stride))[x] >> 24) != 0;
    }
    return n;
}

#endif /* DISPLAY_TEST_H */
