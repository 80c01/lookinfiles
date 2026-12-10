/* Unit tests of canvas_table_bar (rust/lookin/src/canvas/canvas_table_bar.rs):
 * its buttons in order (tooltips, a separator between rows and columns),
 * each calling back with its action, no callback, the delete buttons
 * enabled by the table shown for, the bar shown and hidden. Needs a
 * display: skipped without one. */
#include "canvas/canvas_table_bar.h"
#include "display_test.h"

static GString* calls;

static void on_action(CanvasTableAction action, gpointer data) {
    g_string_append_printf(calls, "%d %d;", action, GPOINTER_TO_INT(data));
}

static const gchar* const TIPS[] = {"Insert Row Above", "Insert Row Below", "Delete Row", NULL,
                                    "Insert Column Left", "Insert Column Right", "Delete Column"};

static GtkWidget* nth(GtkWidget* box, guint n) {
    GtkWidget* c = gtk_widget_get_first_child(box);
    while (c != NULL && n-- > 0) c = gtk_widget_get_next_sibling(c);
    return c;
}

static void test_buttons(void) {
    if (no_display()) return;
    calls = g_string_new(NULL);
    CanvasTableBar* bar = canvas_table_bar_new(on_action, GINT_TO_POINTER(9));
    GtkWidget* w = g_object_ref_sink(canvas_table_bar_get_widget(bar));
    g_assert_true(GTK_IS_BOX(w));
    g_assert_cmpint(gtk_box_get_spacing(GTK_BOX(w)), ==, 1);
    g_assert_cmpint(gtk_orientable_get_orientation(GTK_ORIENTABLE(w)), ==, GTK_ORIENTATION_HORIZONTAL);
    g_assert_true(gtk_widget_has_css_class(w, "canvas-float-bar"));
    for (guint i = 0; i < G_N_ELEMENTS(TIPS); i++) {
        GtkWidget* c = nth(w, i);
        g_assert_nonnull(c);
        if (TIPS[i] == NULL) {
            g_assert_true(GTK_IS_SEPARATOR(c));
            continue;
        }
        g_assert_cmpstr(gtk_widget_get_tooltip_text(c), ==, TIPS[i]);
        g_signal_emit_by_name(c, "clicked");
    }
    g_assert_null(nth(w, G_N_ELEMENTS(TIPS)));
    g_assert_cmpstr(calls->str, ==, "0 9;1 9;2 9;3 9;4 9;5 9;");
    canvas_table_bar_free(bar);
    g_object_unref(w);
    /* No callback */
    g_string_truncate(calls, 0);
    bar = canvas_table_bar_new(NULL, NULL);
    w = g_object_ref_sink(canvas_table_bar_get_widget(bar));
    g_signal_emit_by_name(nth(w, 0), "clicked");
    g_assert_cmpstr(calls->str, ==, "");
    canvas_table_bar_free(bar);
    canvas_table_bar_free(NULL);
    g_assert_null(canvas_table_bar_get_widget(NULL));
    canvas_table_bar_show_for(NULL, w, w);
    g_object_unref(w);
    g_string_free(calls, TRUE);
}

static void test_show(void) {
    if (no_display()) return;
    CanvasDoc* doc = canvas_doc_new();
    CanvasBlock* one = canvas_doc_add_table(doc, 0, 0, 1, 3);
    CanvasBlock* wide = canvas_doc_add_table(doc, 0, 0, 3, 1);
    CanvasBlock* big = canvas_doc_add_table(doc, 0, 0, 2, 2);
    GtkWidget* overlay = gtk_overlay_new();
    gtk_widget_set_size_request(overlay, 700, 500);
    GtkWidget* page = gtk_fixed_new();
    gtk_overlay_set_child(GTK_OVERLAY(overlay), page);
    GtkWidget* block = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_widget_set_size_request(block, 200, 100);
    gtk_fixed_put(GTK_FIXED(page), block, 100, 200);
    GtkWidget* t1 = g_object_ref_sink(canvas_table_widget_new(one, NULL, NULL));
    GtkWidget* t2 = g_object_ref_sink(canvas_table_widget_new(wide, NULL, NULL));
    GtkWidget* t3 = g_object_ref_sink(canvas_table_widget_new(big, NULL, NULL));
    CanvasTableBar* bar = canvas_table_bar_new(NULL, NULL);
    GtkWidget* w = canvas_table_bar_get_widget(bar);
    gtk_overlay_add_overlay(GTK_OVERLAY(overlay), w);
    GtkWidget* win = display_test_window(overlay);
    GtkWidget* del_row = nth(w, 2);
    GtkWidget* del_col = nth(w, 6);
    g_assert_false(gtk_widget_get_visible(w));
    /* One row: no Delete Row */
    canvas_table_bar_show_for(bar, block, t1);
    g_assert_true(gtk_widget_get_visible(w));
    g_assert_false(gtk_widget_get_sensitive(del_row));
    g_assert_true(gtk_widget_get_sensitive(del_col));
    /* One column: no Delete Column */
    canvas_table_bar_show_for(bar, block, t2);
    g_assert_true(gtk_widget_get_sensitive(del_row));
    g_assert_false(gtk_widget_get_sensitive(del_col));
    /* No table: hidden, the buttons left as they were */
    canvas_table_bar_show_for(bar, block, NULL);
    g_assert_false(gtk_widget_get_visible(w));
    g_assert_false(gtk_widget_get_sensitive(del_col));
    canvas_table_bar_show_for(bar, block, t3);
    g_assert_true(gtk_widget_get_visible(w));
    g_assert_true(gtk_widget_get_sensitive(del_row));
    g_assert_true(gtk_widget_get_sensitive(del_col));
    /* No target: hidden, the buttons left as they were */
    canvas_table_bar_show_for(bar, block, t1);
    canvas_table_bar_show_for(bar, NULL, t3);
    g_assert_false(gtk_widget_get_visible(w));
    g_assert_false(gtk_widget_get_sensitive(del_row));
    gtk_window_destroy(GTK_WINDOW(win));
    canvas_table_bar_free(bar);
    g_object_unref(t1);
    g_object_unref(t2);
    g_object_unref(t3);
    canvas_doc_free(doc);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/canvas_table_bar/buttons", test_buttons);
    g_test_add_func("/canvas_table_bar/show", test_show);
    return g_test_run();
}
