/* Unit tests of filler_lines (rust/lookin/src/widgets/filler_lines.rs):
 * the overlay over the view's scrolled window, the "~" lines below a short
 * text when shown, none when hidden or past a long text, nothing for a
 * view not wrapped. Needs a display: skipped without one. */
#include "widgets/filler_lines.h"
#include "display_test.h"

typedef struct {
    GtkWidget* view;
    GtkWidget* overlay;
    GtkWidget* area;
    GtkWidget* win;
} Wrapped;

static Wrapped wrapped(const gchar* text) {
    Wrapped w;
    w.view = gtk_text_view_new();
    gtk_text_buffer_set_text(gtk_text_view_get_buffer(GTK_TEXT_VIEW(w.view)), text, -1);
    GtkWidget* scroll = gtk_scrolled_window_new();
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), w.view);
    gtk_widget_set_size_request(scroll, 200, 200);
    w.overlay = filler_lines_wrap(scroll, w.view);
    g_assert_true(g_object_is_floating(w.overlay));
    w.area = gtk_widget_get_last_child(w.overlay);
    w.win = display_test_window(w.overlay);
    return w;
}

static gint painted(GtkWidget* area) {
    cairo_surface_t* s = display_test_render(area);
    gint n = display_test_painted(s);
    cairo_surface_destroy(s);
    return n;
}

static void test_wrap(void) {
    if (no_display()) return;
    Wrapped w = wrapped("a\nb\n");
    g_assert_true(GTK_IS_OVERLAY(w.overlay));
    g_assert_true(gtk_widget_get_hexpand(w.overlay));
    g_assert_true(gtk_widget_get_vexpand(w.overlay));
    g_assert_true(GTK_IS_SCROLLED_WINDOW(gtk_overlay_get_child(GTK_OVERLAY(w.overlay))));
    g_assert_true(GTK_IS_DRAWING_AREA(w.area));
    g_assert_false(gtk_widget_get_can_target(w.area));
    g_assert_false(gtk_widget_get_visible(w.area));
    gtk_window_destroy(GTK_WINDOW(w.win));
}

static void test_lines(void) {
    if (no_display()) return;
    Wrapped w = wrapped("a\nb\n");
    filler_lines_set(w.view, TRUE);
    g_assert_true(gtk_widget_get_visible(w.area));
    gint shown = painted(w.area);
    g_assert_cmpint(shown, >, 0);
    /* More text: fewer lines below it, redrawn */
    gtk_text_buffer_set_text(gtk_text_view_get_buffer(GTK_TEXT_VIEW(w.view)), "a\nb\nc\nd\ne\nf\ng\n", -1);
    gint fewer = painted(w.area);
    g_assert_cmpint(fewer, >, 0);
    g_assert_cmpint(fewer, <, shown);
    filler_lines_set(w.view, FALSE);
    g_assert_false(gtk_widget_get_visible(w.area));
    gtk_window_destroy(GTK_WINDOW(w.win));
}

static void test_long_text(void) {
    if (no_display()) return;
    GString* text = g_string_new(NULL);
    for (gint i = 0; i < 100; i++) g_string_append(text, "line\n");
    Wrapped w = wrapped(text->str);
    filler_lines_set(w.view, TRUE);
    g_assert_cmpint(painted(w.area), ==, 0);
    gtk_window_destroy(GTK_WINDOW(w.win));
    g_string_free(text, TRUE);
}

static void test_not_wrapped(void) {
    if (no_display()) return;
    GtkWidget* view = g_object_ref_sink(gtk_text_view_new());
    filler_lines_set(view, TRUE);
    filler_lines_set(NULL, TRUE);
    g_object_unref(view);
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/filler_lines/wrap", test_wrap);
    g_test_add_func("/filler_lines/lines", test_lines);
    g_test_add_func("/filler_lines/long_text", test_long_text);
    g_test_add_func("/filler_lines/not_wrapped", test_not_wrapped);
    return g_test_run();
}
