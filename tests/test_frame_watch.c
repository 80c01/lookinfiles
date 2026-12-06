/* Unit tests of frame_watch (rust/lookin/src/widgets/frame_watch.rs): with
 * LOOKIN_PROFILE set, the frames of the watched window are logged, the
 * first one marked "first frame", then "startup done"; a slow paint names
 * its phase. Needs a display: skipped without one. */
#include "widgets/frame_watch.h"
#include "core/profile.h"
#include "display_test.h"
#include <glib/gstdio.h>

static gboolean slow;
static gint frames;

static void on_draw(GtkDrawingArea* area, cairo_t* cr, int w, int h, gpointer data) {
    (void)area;
    (void)data;
    cairo_rectangle(cr, 0, 0, w, h);
    cairo_fill(cr);
    if (slow) {
        slow = FALSE;
        gint64 end = g_get_monotonic_time() + 40 * 1000;
        while (g_get_monotonic_time() < end) {
        }
    }
}

static void on_frame(GdkFrameClock* clock, gpointer data) {
    (void)clock;
    (void)data;
    frames++;
}

static void rest(void) {
    gint64 end = g_get_monotonic_time() + 3 * G_USEC_PER_SEC;
    gint64 quiet = g_get_monotonic_time();
    gint seen = frames;
    while (g_get_monotonic_time() - quiet < 200 * 1000 && g_get_monotonic_time() < end) {
        g_main_context_iteration(NULL, FALSE);
        if (frames != seen) {
            seen = frames;
            quiet = g_get_monotonic_time();
        }
    }
}

static void test_frames(void) {
    if (no_display()) return;
    gchar* dir = g_dir_make_tmp("test_frame_watch_XXXXXX", NULL);
    gchar* path = g_build_filename(dir, "p.log", NULL);
    profile_init_file(path);
    GtkWidget* win = gtk_window_new();
    GtkWidget* area = gtk_drawing_area_new();
    gtk_drawing_area_set_content_width(GTK_DRAWING_AREA(area), 50);
    gtk_drawing_area_set_content_height(GTK_DRAWING_AREA(area), 50);
    gtk_drawing_area_set_draw_func(GTK_DRAWING_AREA(area), on_draw, NULL, NULL);
    gtk_window_set_child(GTK_WINDOW(win), area);
    frame_watch_attach(win);
    gtk_window_present(GTK_WINDOW(win));
    g_signal_connect(gtk_widget_get_frame_clock(win), "after-paint", G_CALLBACK(on_frame), NULL);
    rest();
    g_assert_cmpint(frames, >, 0);
    slow = TRUE;
    gtk_widget_queue_draw(area);
    rest();
    gchar* text = NULL;
    g_assert_true(g_file_get_contents(path, &text, NULL, NULL));
    /* The first frame, then its mark, then the start-up over */
    const gchar* first = strstr(text, "profile: frame ");
    const gchar* mark = strstr(text, " first frame\n");
    const gchar* done = strstr(text, " startup done\n");
    g_assert_nonnull(first);
    g_assert_nonnull(mark);
    g_assert_nonnull(done);
    g_assert_true(first < mark && mark < done);
    g_assert_null(strstr(mark + 1, " first frame\n"));
    /* The slow frame: paint over 25 ms, update and layout not */
    const gchar* detail = strstr(done, " slow (update ");
    g_assert_nonnull(detail);
    gdouble update = g_ascii_strtod(strstr(detail, "update ") + 7, NULL);
    gdouble layout = g_ascii_strtod(strstr(detail, "layout ") + 7, NULL);
    gdouble paint = g_ascii_strtod(strstr(detail, "paint ") + 6, NULL);
    g_assert_cmpfloat(paint, >, 25.0);
    g_assert_cmpfloat(update, <, 25.0);
    g_assert_cmpfloat(layout, <, 25.0);
    gtk_window_destroy(GTK_WINDOW(win));
    g_free(text);
    g_unlink(path);
    g_rmdir(dir);
    g_free(path);
    g_free(dir);
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/frame_watch/frames", test_frames);
    return g_test_run();
}
