/* Unit tests of after_frame (rust/lookin/src/widgets/after_frame.rs): the
 * function runs after the next frame of a shown window, after the wait in
 * a hidden one, never when cancelled; destroy follows; no handle without a
 * frame clock. Needs a display: skipped without one. */
#include "widgets/after_frame.h"
#include "display_test.h"

static gint frames;
static GString* calls;

static void on_paint(GdkFrameClock* clock, gpointer data) {
    (void)clock;
    (void)data;
    frames++;
}

static gboolean on_run(gpointer data) {
    g_string_append_printf(calls, "run %s @%d;", (const gchar*)data, frames);
    return TRUE; /* ignored: once only */
}

static void on_destroy(gpointer data) {
    g_string_append_printf(calls, "destroy %s;", (const gchar*)data);
}

static gboolean on_run_null(gpointer data) {
    g_assert_null(data);
    g_string_append(calls, "run NULL;");
    return FALSE;
}

/* Run the main loop until calls holds n ';' or a second is over */
static void wait_calls(gint n) {
    gint64 end = g_get_monotonic_time() + G_USEC_PER_SEC;
    while (g_get_monotonic_time() < end) {
        gint got = 0;
        for (const gchar* c = calls->str; *c != '\0'; c++) got += (*c == ';');
        if (got >= n) break;
        g_main_context_iteration(NULL, FALSE);
    }
    /* Nothing more comes after */
    for (gint i = 0; i < 20; i++) g_main_context_iteration(NULL, FALSE);
}

static GtkWidget* window_with(GtkWidget* child) {
    GtkWidget* win = gtk_window_new();
    gtk_window_set_child(GTK_WINDOW(win), child);
    gtk_window_present(GTK_WINDOW(win));
    gint64 end = g_get_monotonic_time() + 2 * G_USEC_PER_SEC;
    while (!gtk_widget_get_mapped(child) && g_get_monotonic_time() < end) g_main_context_iteration(NULL, FALSE);
    g_assert_true(gtk_widget_get_mapped(child));
    return win;
}

static void test_no_clock(void) {
    if (no_display()) return;
    calls = g_string_new(NULL);
    g_assert_null(after_frame_new(NULL, 10, on_run, "a", on_destroy));
    GtkWidget* loose = g_object_ref_sink(gtk_label_new("x"));
    g_assert_null(after_frame_new(loose, 10, on_run, "b", on_destroy));
    wait_calls(1);
    g_assert_cmpstr(calls->str, ==, "");
    after_frame_cancel(NULL);
    g_object_unref(loose);
    g_string_free(calls, TRUE);
}

static void test_after_paint(void) {
    if (no_display()) return;
    calls = g_string_new(NULL);
    GtkWidget* label = gtk_label_new("shown");
    GtkWidget* win = window_with(label);
    gulong id = g_signal_connect(gtk_widget_get_frame_clock(win), "after-paint", G_CALLBACK(on_paint), NULL);
    /* At rest: 200 ms without a frame */
    gint64 quiet = g_get_monotonic_time();
    for (gint seen = frames; g_get_monotonic_time() - quiet < 200 * 1000;) {
        g_main_context_iteration(NULL, FALSE);
        if (frames != seen) {
            seen = frames;
            quiet = g_get_monotonic_time();
        }
    }
    frames = 0;
    /* A long wait: only the frame (asked by after_frame_new) runs it */
    AfterFrame* af = after_frame_new(label, 5000, on_run, "a", on_destroy);
    g_assert_nonnull(af);
    g_assert_cmpstr(calls->str, ==, "");
    wait_calls(2);
    g_assert_cmpstr(calls->str, ==, "run a @1;destroy a;");
    g_signal_handler_disconnect(gtk_widget_get_frame_clock(win), id);
    gtk_window_destroy(GTK_WINDOW(win));
    g_string_free(calls, TRUE);
}

static void test_wait(void) {
    if (no_display()) return;
    calls = g_string_new(NULL);
    GtkWidget* label = gtk_label_new("hidden");
    GtkWidget* win = window_with(label);
    gtk_widget_set_visible(win, FALSE);
    for (gint i = 0; i < 20; i++) g_main_context_iteration(NULL, FALSE);
    /* No frame comes: the wait runs out; data NULL: no destroy */
    gint64 t0 = g_get_monotonic_time();
    g_assert_nonnull(after_frame_new(label, 30, on_run_null, NULL, on_destroy));
    wait_calls(1);
    g_assert_cmpstr(calls->str, ==, "run NULL;");
    g_assert_cmpint(g_get_monotonic_time() - t0, >=, 30 * 1000);
    gtk_window_destroy(GTK_WINDOW(win));
    g_string_free(calls, TRUE);
}

static void test_cancel(void) {
    if (no_display()) return;
    calls = g_string_new(NULL);
    GtkWidget* label = gtk_label_new("shown");
    GtkWidget* win = window_with(label);
    AfterFrame* af = after_frame_new(label, 0, on_run, "a", on_destroy);
    after_frame_cancel(af);
    g_assert_cmpstr(calls->str, ==, "destroy a;");
    /* Without destroy */
    after_frame_cancel(after_frame_new(label, 0, on_run, "b", NULL));
    wait_calls(2);
    g_assert_cmpstr(calls->str, ==, "destroy a;");
    gtk_window_destroy(GTK_WINDOW(win));
    g_string_free(calls, TRUE);
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/after_frame/no_clock", test_no_clock);
    g_test_add_func("/after_frame/after_paint", test_after_paint);
    g_test_add_func("/after_frame/wait", test_wait);
    g_test_add_func("/after_frame/cancel", test_cancel);
    return g_test_run();
}
