/* Unit tests of preview_busy (rust/lookin/src/preview/preview_busy.rs): the
 * notice built hidden above the preview, shown after the delay (dimming the
 * preview, the name in its label), moved at once to the next rendering
 * while shown, hidden by stop and after a cancellation, show_then running
 * its function once the notice is drawn (or at once when the preview is
 * not on screen, never when cancelled) and destroying its data in every
 * case, expect_slow from the start costs. Waits poll, up to a few seconds.
 * Needs a display: skipped without one. */
#include "preview/preview_busy.h"
#include "display_test.h"

#include <string.h>

/* Run the main loop until cond(data) or 5 s; its result */
static gboolean wait_for(gboolean (*cond)(gpointer), gpointer data) {
    gint64 end = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    while (!cond(data) && g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
    return cond(data);
}

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

typedef struct {
    GtkWidget* win;
    GtkWidget* content;
    GtkWidget* wrap;
    GtkWidget* notice;
    GtkWidget* label;
    GtkWidget* spinner;
    AppData* app;
} Fixture;

static void setup(Fixture* f, gboolean shown) {
    f->app = g_new0(AppData, 1);
    f->win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(f->win), 400, 300);
    f->content = gtk_label_new("previous");
    f->wrap = preview_busy_wrap(f->content);
    g_assert_true(GTK_IS_OVERLAY(f->wrap));
    g_assert_true(gtk_overlay_get_child(GTK_OVERLAY(f->wrap)) == f->content);
    f->notice = gtk_widget_get_next_sibling(f->content);
    g_assert_nonnull(f->notice);
    f->spinner = gtk_widget_get_first_child(f->notice);
    f->label = gtk_widget_get_last_child(f->notice);
    g_assert_true(GTK_IS_SPINNER(f->spinner));
    g_assert_true(GTK_IS_LABEL(f->label));
    gtk_window_set_child(GTK_WINDOW(f->win), f->wrap);
    preview_busy_attach(f->app, f->wrap);
    g_assert_nonnull(f->app->preview_busy);
    if (shown) {
        gtk_window_present(GTK_WINDOW(f->win));
        g_assert_true(wait_for((gboolean(*)(gpointer))gtk_widget_get_mapped, f->content));
    }
}

static void teardown(Fixture* f) {
    preview_busy_stop(f->app);
    gtk_window_destroy(GTK_WINDOW(f->win));
    spin(20);
    g_free(f->app);
}

static gboolean notice_visible(gpointer data) {
    return gtk_widget_get_visible(((Fixture*)data)->notice);
}

static gboolean notice_hidden(gpointer data) {
    return !gtk_widget_get_visible(((Fixture*)data)->notice);
}

static void test_built(void) {
    if (no_display()) return;
    Fixture f;
    setup(&f, FALSE);
    g_assert_false(gtk_widget_get_visible(f.notice));
    g_assert_true(gtk_widget_has_css_class(f.notice, "preview-busy"));
    g_assert_false(gtk_widget_get_can_target(f.notice));
    g_assert_cmpint(gtk_widget_get_halign(f.notice), ==, GTK_ALIGN_CENTER);
    g_assert_cmpint(gtk_widget_get_valign(f.notice), ==, GTK_ALIGN_START);
    g_assert_cmpint(gtk_widget_get_margin_top(f.notice), ==, 24);
    g_assert_cmpint(gtk_label_get_ellipsize(GTK_LABEL(f.label)), ==, PANGO_ELLIPSIZE_MIDDLE);
    g_assert_true(gtk_widget_get_hexpand(f.wrap) && gtk_widget_get_vexpand(f.wrap));
    /* Without a notice: nothing happens */
    AppData* none = g_new0(AppData, 1);
    GCancellable* c = g_cancellable_new();
    preview_busy_start(none, "x", c);
    preview_busy_stop(none);
    preview_busy_learn(none, PREVIEW_DISPLAY_TEXT, 100000, 0);
    g_object_unref(c);
    g_free(none);
    teardown(&f);
}

static void test_delay(void) {
    if (no_display()) return;
    Fixture f;
    setup(&f, TRUE);
    GCancellable* c = g_cancellable_new();
    /* NULL or cancelled: no notice */
    preview_busy_start(f.app, "a.txt", NULL);
    GCancellable* done = g_cancellable_new();
    g_cancellable_cancel(done);
    preview_busy_start(f.app, "a.txt", done);
    spin(250);
    g_assert_false(gtk_widget_get_visible(f.notice));

    preview_busy_start(f.app, "a.txt", c);
    spin(40); /* before the delay */
    g_assert_false(gtk_widget_get_visible(f.notice));
    g_assert_true(wait_for(notice_visible, &f));
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(f.label)), ==, "Rendering a.txt…");
    g_assert_cmpfloat_with_epsilon(gtk_widget_get_opacity(f.content), 0.45, 0.01);
    g_assert_true(gtk_spinner_get_spinning(GTK_SPINNER(f.spinner)));

    /* Shown: the next rendering takes it at once */
    GCancellable* c2 = g_cancellable_new();
    preview_busy_start(f.app, "b.md", c2);
    g_assert_true(gtk_widget_get_visible(f.notice));
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(f.label)), ==, "Rendering b.md…");
    /* The previous cancellable is no longer followed */
    g_cancellable_cancel(c);
    spin(50);
    g_assert_true(gtk_widget_get_visible(f.notice));

    preview_busy_stop(f.app);
    g_assert_false(gtk_widget_get_visible(f.notice));
    g_assert_cmpfloat_with_epsilon(gtk_widget_get_opacity(f.content), 1.0, 0.01);
    g_assert_false(gtk_spinner_get_spinning(GTK_SPINNER(f.spinner)));
    /* Stopped before the delay: never shown */
    GCancellable* c3 = g_cancellable_new();
    preview_busy_start(f.app, "c", c3);
    preview_busy_stop(f.app);
    spin(250);
    g_assert_false(gtk_widget_get_visible(f.notice));
    /* A NULL name */
    preview_busy_start(f.app, NULL, c3);
    g_assert_true(wait_for(notice_visible, &f));
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(f.label)), ==, "Rendering …");
    /* Cancelled: hidden once idle */
    g_cancellable_cancel(c3);
    g_assert_true(gtk_widget_get_visible(f.notice));
    g_assert_true(wait_for(notice_hidden, &f));
    g_assert_cmpfloat_with_epsilon(gtk_widget_get_opacity(f.content), 1.0, 0.01);
    /* Cancelled before the delay: never shown */
    GCancellable* c4 = g_cancellable_new();
    preview_busy_start(f.app, "d", c4);
    g_cancellable_cancel(c4);
    spin(250);
    g_assert_false(gtk_widget_get_visible(f.notice));
    g_object_unref(c);
    g_object_unref(c2);
    g_object_unref(c3);
    g_object_unref(c4);
    g_object_unref(done);
    teardown(&f);
}

static gint then_calls, destroy_calls;

static gboolean on_then(gpointer data) {
    (void)data;
    then_calls++;
    return FALSE;
}

static void on_destroy(gpointer data) {
    g_assert_cmpint(GPOINTER_TO_INT(data), ==, 7);
    destroy_calls++;
}

/* then run data times */
static gboolean then_ran(gpointer data) {
    return then_calls >= GPOINTER_TO_INT(data);
}

static void test_show_then(void) {
    if (no_display()) return;
    Fixture hidden;
    setup(&hidden, FALSE);
    /* Not on screen: at once */
    then_calls = destroy_calls = 0;
    GCancellable* c = g_cancellable_new();
    preview_busy_show_then(hidden.app, "a", c, on_then, GINT_TO_POINTER(7), on_destroy);
    g_assert_cmpint(then_calls, ==, 1);
    g_assert_cmpint(destroy_calls, ==, 1);
    g_assert_false(gtk_widget_get_visible(hidden.notice));
    preview_busy_show_then(hidden.app, "a", NULL, on_then, GINT_TO_POINTER(7), on_destroy);
    g_assert_cmpint(then_calls, ==, 2);
    /* Cancelled: never run, destroyed */
    GCancellable* gone = g_cancellable_new();
    g_cancellable_cancel(gone);
    preview_busy_show_then(hidden.app, "a", gone, on_then, GINT_TO_POINTER(7), on_destroy);
    g_assert_cmpint(then_calls, ==, 2);
    g_assert_cmpint(destroy_calls, ==, 3);
    teardown(&hidden);

    Fixture f;
    setup(&f, TRUE);
    then_calls = destroy_calls = 0;
    preview_busy_show_then(f.app, "slow.md", gone, on_then, GINT_TO_POINTER(7), on_destroy);
    g_assert_cmpint(then_calls, ==, 0);
    g_assert_cmpint(destroy_calls, ==, 1);
    /* On screen: the notice at once, the function after its frame */
    preview_busy_show_then(f.app, "slow.md", c, on_then, GINT_TO_POINTER(7), on_destroy);
    g_assert_true(gtk_widget_get_visible(f.notice));
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(f.label)), ==, "Rendering slow.md…");
    g_assert_cmpint(then_calls, ==, 0);
    g_assert_true(wait_for(then_ran, GINT_TO_POINTER(1)));
    g_assert_cmpint(then_calls, ==, 1);
    g_assert_cmpint(destroy_calls, ==, 2);
    /* A second one for the same rendering replaces the first; stop drops it */
    preview_busy_show_then(f.app, "slow.md", c, on_then, GINT_TO_POINTER(7), on_destroy);
    preview_busy_show_then(f.app, "slow.md", c, on_then, GINT_TO_POINTER(7), on_destroy);
    g_assert_cmpint(destroy_calls, ==, 3);
    preview_busy_stop(f.app);
    g_assert_cmpint(destroy_calls, ==, 4);
    spin(200);
    g_assert_cmpint(then_calls, ==, 1);
    /* A cancellation drops it too */
    GCancellable* c2 = g_cancellable_new();
    preview_busy_show_then(f.app, "x", c2, on_then, GINT_TO_POINTER(7), on_destroy);
    g_cancellable_cancel(c2);
    g_assert_cmpint(destroy_calls, ==, 5);
    spin(200);
    g_assert_cmpint(then_calls, ==, 1);
    /* NULL data: not destroyed */
    GCancellable* c3 = g_cancellable_new();
    preview_busy_show_then(f.app, "y", c3, on_then, NULL, on_destroy);
    g_assert_true(wait_for(then_ran, GINT_TO_POINTER(2)));
    g_assert_cmpint(then_calls, ==, 2);
    g_assert_cmpint(destroy_calls, ==, 5);
    g_object_unref(c);
    g_object_unref(c2);
    g_object_unref(c3);
    g_object_unref(gone);
    teardown(&f);
}

static void test_expect_slow(void) {
    /* The start costs: 100, 500, 2000 µs per KB, slow above 100 ms */
    g_assert_false(preview_busy_expect_slow(PREVIEW_DISPLAY_TEXT, 0));
    g_assert_false(preview_busy_expect_slow(PREVIEW_DISPLAY_TEXT, 1000 * 1024));
    g_assert_true(preview_busy_expect_slow(PREVIEW_DISPLAY_TEXT, 1001 * 1024));
    g_assert_false(preview_busy_expect_slow(PREVIEW_DISPLAY_DOC, 200 * 1024));
    g_assert_true(preview_busy_expect_slow(PREVIEW_DISPLAY_DOC, 201 * 1024));
    g_assert_false(preview_busy_expect_slow(PREVIEW_DISPLAY_RENDERED, 50 * 1024));
    g_assert_true(preview_busy_expect_slow(PREVIEW_DISPLAY_RENDERED, 51 * 1024));
}

static void test_learn(void) {
    if (no_display()) return;
    /* Hidden (realized, unmapped): no frame comes, the wait (2 s at most)
     * says nothing */
    Fixture hidden;
    setup(&hidden, TRUE);
    gtk_widget_set_visible(hidden.win, FALSE);
    g_assert_false(gtk_widget_get_mapped(hidden.content));
    preview_busy_learn(hidden.app, PREVIEW_DISPLAY_RENDERED, 4096, g_get_monotonic_time() - 10 * G_USEC_PER_SEC);
    spin(2300);
    g_assert_false(preview_busy_expect_slow(PREVIEW_DISPLAY_RENDERED, 50 * 1024));
    teardown(&hidden);
    Fixture f;
    setup(&f, TRUE);
    /* Too small to say anything: nothing learnt */
    preview_busy_learn(f.app, PREVIEW_DISPLAY_RENDERED, 4095, g_get_monotonic_time() - 10 * G_USEC_PER_SEC);
    spin(100);
    g_assert_false(preview_busy_expect_slow(PREVIEW_DISPLAY_RENDERED, 50 * 1024));
    /* A display of 4 KB that took 10 s: the cost becomes (2000 + 2.5 s) / 2 per KB */
    gtk_widget_queue_draw(f.content);
    preview_busy_learn(f.app, PREVIEW_DISPLAY_RENDERED, 4096, g_get_monotonic_time() - 10 * G_USEC_PER_SEC);
    gint64 end = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    while (!preview_busy_expect_slow(PREVIEW_DISPLAY_RENDERED, 1024) && g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
    g_assert_true(preview_busy_expect_slow(PREVIEW_DISPLAY_RENDERED, 1024));
    g_assert_false(preview_busy_expect_slow(PREVIEW_DISPLAY_RENDERED, 0));
    /* Half the measure (about 1.25 s per KB, not 2.5 s): 60 bytes are not slow */
    g_assert_false(preview_busy_expect_slow(PREVIEW_DISPLAY_RENDERED, 60));
    g_assert_true(preview_busy_expect_slow(PREVIEW_DISPLAY_RENDERED, 100));
    /* The other kinds keep theirs */
    g_assert_false(preview_busy_expect_slow(PREVIEW_DISPLAY_DOC, 200 * 1024));
    g_assert_false(preview_busy_expect_slow(PREVIEW_DISPLAY_TEXT, 1000 * 1024));
    teardown(&f);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/preview_busy/built", test_built);
    g_test_add_func("/preview_busy/delay", test_delay);
    g_test_add_func("/preview_busy/show_then", test_show_then);
    g_test_add_func("/preview_busy/expect_slow", test_expect_slow);
    g_test_add_func("/preview_busy/learn", test_learn);
    return g_test_run();
}
