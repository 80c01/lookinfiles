/* Unit tests of markdown_link (rust/lookin/src/markup/markdown_link.rs):
 * links off until attached, recorded with their ranges (none without a
 * URL), read back, looked up by offset, cleared; activation calling the
 * view's handler (not without a URL or handler); a table label's link
 * followed; a click on a link followed (not a double click, not at the
 * end of a selection), the hand cursor over links. Needs a display:
 * skipped without one. */
#include "markup/markdown_link.h"
#include "display_test.h"

#include <string.h>

static GString* followed;

static void on_link(GtkTextView* view, const gchar* url, gpointer data) {
    g_assert_nonnull(view);
    g_string_append_printf(followed, "%s:%s;", (const gchar*)data, url);
}

static void spin(void) {
    for (gint i = 0; i < 200 && g_main_context_iteration(NULL, FALSE); i++) {
    }
}

static GtkTextView* new_view(const gchar* text) {
    GtkTextView* view = GTK_TEXT_VIEW(gtk_text_view_new());
    gtk_text_buffer_set_text(gtk_text_view_get_buffer(view), text, -1);
    return view;
}

static void add(GtkTextBuffer* buf, gint a, gint b, const gchar* url) {
    GtkTextIter ia, ib;
    gtk_text_buffer_get_iter_at_offset(buf, &ia, a);
    gtk_text_buffer_get_iter_at_offset(buf, &ib, b);
    markdown_link_add(buf, &ia, &ib, url);
}

static gint index_at(GtkTextBuffer* buf, gint offset) {
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_offset(buf, &it, offset);
    return markdown_link_index_at(buf, &it);
}

static GtkEventController* module_controller(GtkWidget* view, GType type) {
    GListModel* list = gtk_widget_observe_controllers(view);
    GtkEventController* found = NULL;
    for (guint i = 0; i < g_list_model_get_n_items(list) && found == NULL; i++) {
        GtkEventController* c = g_list_model_get_item(list, i);
        if (G_TYPE_CHECK_INSTANCE_TYPE(c, type) &&
            (type != GTK_TYPE_GESTURE_CLICK || gtk_gesture_single_get_button(GTK_GESTURE_SINGLE(c)) == GDK_BUTTON_PRIMARY)) {
            found = c;
        }
        g_object_unref(c);
    }
    g_object_unref(list);
    return found;
}

static void test_off_until_attached(void) {
    if (no_display()) return;
    GtkTextView* view = new_view("hello world");
    g_object_ref_sink(view);
    GtkTextBuffer* buf = gtk_text_view_get_buffer(view);
    g_assert_false(markdown_link_enabled(buf));
    g_assert_false(markdown_link_enabled(NULL));
    add(buf, 0, 5, "x");
    g_assert_cmpuint(markdown_link_count(buf), ==, 0);
    g_assert_null(markdown_link_get(buf, 0, NULL, NULL));
    g_assert_cmpint(index_at(buf, 1), ==, -1);
    markdown_link_attach(view, NULL, NULL); /* no handler: still off */
    g_assert_false(markdown_link_enabled(buf));
    markdown_link_attach(NULL, on_link, NULL);
    g_object_unref(view);
}

static void test_record(void) {
    if (no_display()) return;
    followed = g_string_new(NULL);
    GtkTextView* view = new_view("hello world, a link");
    g_object_ref_sink(view);
    GtkTextBuffer* buf = gtk_text_view_get_buffer(view);
    markdown_link_attach(view, on_link, "v");
    g_assert_true(markdown_link_enabled(buf));
    add(buf, 0, 5, "first.md");
    add(buf, 6, 11, NULL); /* no URL: not recorded */
    add(buf, 15, 19, "#second");
    g_assert_cmpuint(markdown_link_count(buf), ==, 2);
    GtkTextIter s, e;
    g_assert_cmpstr(markdown_link_get(buf, 1, &s, &e), ==, "#second");
    g_assert_cmpint(gtk_text_iter_get_offset(&s), ==, 15);
    g_assert_cmpint(gtk_text_iter_get_offset(&e), ==, 19);
    g_assert_cmpstr(markdown_link_get(buf, 0, NULL, &e), ==, "first.md");
    g_assert_cmpint(gtk_text_iter_get_offset(&e), ==, 5);
    g_assert_null(markdown_link_get(buf, 2, NULL, NULL));
    g_assert_cmpint(index_at(buf, 0), ==, 0);
    g_assert_cmpint(index_at(buf, 4), ==, 0);
    g_assert_cmpint(index_at(buf, 5), ==, -1); /* end excluded */
    g_assert_cmpint(index_at(buf, 15), ==, 1);
    g_assert_cmpint(index_at(buf, 19), ==, -1);

    markdown_link_activate(view, "other.md");
    markdown_link_activate(view, NULL);
    markdown_link_activate(NULL, "nothing");
    g_assert_cmpstr(followed->str, ==, "v:other.md;");

    markdown_link_clear(buf);
    g_assert_cmpuint(markdown_link_count(buf), ==, 0);
    g_assert_true(markdown_link_enabled(buf));
    g_assert_cmpint(index_at(buf, 1), ==, -1);
    markdown_link_clear(NULL);
    g_object_unref(view);
    g_string_free(followed, TRUE);
}

static void test_label(void) {
    if (no_display()) return;
    followed = g_string_new(NULL);
    GtkTextView* view = new_view("x");
    g_object_ref_sink(view);
    markdown_link_attach(view, on_link, "t");
    GtkWidget* label = gtk_label_new(NULL);
    g_object_ref_sink(label);
    gtk_label_set_markup(GTK_LABEL(label), "<a href=\"cell.md\">cell</a>");
    markdown_link_connect_label(label, view);
    gboolean handled = FALSE;
    g_signal_emit_by_name(label, "activate-link", "cell.md", &handled);
    g_assert_true(handled);
    g_assert_cmpstr(followed->str, ==, "t:cell.md;");
    g_object_unref(label);
    g_object_unref(view);
    g_string_free(followed, TRUE);
}

static void point_of(GtkTextView* view, gint offset, gdouble* x, gdouble* y) {
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_offset(gtk_text_view_get_buffer(view), &it, offset);
    GdkRectangle r;
    gtk_text_view_get_iter_location(view, &it, &r);
    gint wx = 0, wy = 0;
    gtk_text_view_buffer_to_window_coords(view, GTK_TEXT_WINDOW_WIDGET, r.x, r.y, &wx, &wy);
    *x = wx + 1;
    *y = wy + r.height / 2.0;
}

static void test_click(void) {
    if (no_display()) return;
    followed = g_string_new(NULL);
    GtkTextView* view = new_view("plain text then a link");
    GtkWidget* win = display_test_window(GTK_WIDGET(view));
    GtkTextBuffer* buf = gtk_text_view_get_buffer(view);
    markdown_link_attach(view, on_link, "c");
    add(buf, 18, 22, "target.md");
    spin();
    GtkEventController* click = module_controller(GTK_WIDGET(view), GTK_TYPE_GESTURE_CLICK);
    GtkEventController* motion = module_controller(GTK_WIDGET(view), GTK_TYPE_EVENT_CONTROLLER_MOTION);
    g_assert_nonnull(click);
    g_assert_nonnull(motion);
    gdouble x, y, px, py;
    point_of(view, 19, &x, &y);
    point_of(view, 2, &px, &py);

    g_signal_emit_by_name(click, "released", 1, px, py); /* not on a link */
    g_signal_emit_by_name(click, "released", 2, x, y);   /* a double click */
    g_assert_cmpstr(followed->str, ==, "");
    GtkTextIter a, b;
    gtk_text_buffer_get_iter_at_offset(buf, &a, 0);
    gtk_text_buffer_get_iter_at_offset(buf, &b, 3);
    gtk_text_buffer_select_range(buf, &a, &b);
    g_signal_emit_by_name(click, "released", 1, x, y); /* end of a selection */
    g_assert_cmpstr(followed->str, ==, "");
    gtk_text_buffer_select_range(buf, &a, &a);
    g_signal_emit_by_name(click, "released", 1, x, y);
    g_assert_cmpstr(followed->str, ==, "c:target.md;");

    g_signal_emit_by_name(motion, "motion", x, y);
    g_assert_nonnull(gtk_widget_get_cursor(GTK_WIDGET(view)));
    g_assert_cmpstr(gdk_cursor_get_name(gtk_widget_get_cursor(GTK_WIDGET(view))), ==, "pointer");
    g_signal_emit_by_name(motion, "motion", px, py);
    g_assert_null(gtk_widget_get_cursor(GTK_WIDGET(view)));
    gtk_window_destroy(GTK_WINDOW(win));
    g_string_free(followed, TRUE);
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_add_func("/markdown_link/off_until_attached", test_off_until_attached);
    g_test_add_func("/markdown_link/record", test_record);
    g_test_add_func("/markdown_link/label", test_label);
    g_test_add_func("/markdown_link/click", test_click);
    return g_test_run();
}
