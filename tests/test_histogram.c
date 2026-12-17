/* Unit tests of histogram (rust/lookin/src/widgets/histogram.rs): the
 * chart's size, activation by click and keys (Left / Right / Home / End,
 * Enter; not with Control), the tooltip of the group, the selection and
 * its bounds, the bars drawn in their colours, the pair side by side or
 * one over the other and its handler. Needs a display: skipped without
 * one. */
#include "widgets/histogram.h"
#include "theme/palette.h"
#include "display_test.h"

static GString* calls;

static void on_activate(gpointer data, guint bin) {
    g_string_append_printf(calls, "%s%u ", (const gchar*)data, bin);
}

static GtkEventController* controller(GtkWidget* w, GType type) {
    GListModel* list = gtk_widget_observe_controllers(w);
    GtkEventController* found = NULL;
    for (guint i = 0; i < g_list_model_get_n_items(list); i++) {
        GtkEventController* c = g_list_model_get_item(list, i);
        if (G_TYPE_CHECK_INSTANCE_TYPE(c, type)) found = c;
        g_object_unref(c);
    }
    g_object_unref(list);
    return found;
}

static gboolean key(GtkWidget* chart, guint keyval, GdkModifierType mods) {
    gboolean handled = FALSE;
    g_signal_emit_by_name(controller(chart, GTK_TYPE_EVENT_CONTROLLER_KEY), "key-pressed", keyval, 0, mods, &handled);
    return handled;
}

static const HistogramBin BINS[] = {
    {"1k", "small files", 10, 100},
    {"1M", NULL, 5, 50000},
    {"1G", "big", 0, 0},
    {"more", "the rest", 1, 1},
};

static void test_size(void) {
    if (no_display()) return;
    GtkWidget* c = g_object_ref_sink(histogram_new());
    g_assert_true(GTK_IS_DRAWING_AREA(c));
    g_assert_true(gtk_widget_has_css_class(c, "histogram"));
    gint min = 0, nat = 0;
    gtk_widget_measure(c, GTK_ORIENTATION_VERTICAL, -1, &min, &nat, NULL, NULL);
    g_assert_cmpint(min, ==, 48);
    g_assert_cmpint(nat, ==, 120);
    gtk_widget_measure(c, GTK_ORIENTATION_HORIZONTAL, -1, &min, &nat, NULL, NULL);
    g_assert_cmpint(nat, ==, 0);
    g_assert_false(gtk_widget_get_focusable(c));
    g_object_unref(c);
}

static void test_activate(void) {
    if (no_display()) return;
    calls = g_string_new(NULL);
    GtkWidget* c = histogram_new();
    gtk_widget_set_size_request(c, 400, 120);
    GtkWidget* win = display_test_window(c);
    histogram_set(c, BINS, G_N_ELEMENTS(BINS));
    /* Laid out (the clicks need its width) */
    cairo_surface_destroy(display_test_render(c));
    /* No handler: keys and clicks do nothing */
    g_assert_false(key(c, GDK_KEY_Return, 0));
    histogram_set_activate(c, on_activate, "a");
    g_assert_true(gtk_widget_get_focusable(c));
    g_assert_true(key(c, GDK_KEY_Right, 0));
    g_assert_true(key(c, GDK_KEY_Right, 0));
    g_assert_true(key(c, GDK_KEY_Return, 0));
    g_assert_true(key(c, GDK_KEY_End, 0));
    g_assert_true(key(c, GDK_KEY_Right, 0)); /* stays on the last */
    g_assert_true(key(c, GDK_KEY_space, 0));
    g_assert_true(key(c, GDK_KEY_Home, 0));
    g_assert_true(key(c, GDK_KEY_KP_Enter, 0));
    g_assert_false(key(c, GDK_KEY_Return, GDK_CONTROL_MASK));
    g_assert_false(key(c, GDK_KEY_a, 0));
    g_assert_cmpstr(calls->str, ==, "a2 a3 a0 ");
    /* Fewer groups: the focus goes to the new last one */
    g_assert_true(key(c, GDK_KEY_End, 0));
    histogram_set(c, BINS, 2);
    g_assert_true(key(c, GDK_KEY_Return, 0));
    g_assert_cmpstr(calls->str, ==, "a2 a3 a0 a1 ");
    histogram_set(c, BINS, G_N_ELEMENTS(BINS));
    /* A click on the second quarter, below the legend; none above it */
    g_string_truncate(calls, 0);
    GtkEventController* click = controller(c, GTK_TYPE_GESTURE_CLICK);
    g_signal_emit_by_name(click, "pressed", 1, 150.0, 60.0);
    g_signal_emit_by_name(click, "pressed", 1, 150.0, 5.0);
    g_signal_emit_by_name(click, "pressed", 1, 399.0, 60.0);
    g_assert_cmpstr(calls->str, ==, "a1 a3 ");
    /* The tooltip of the group under the pointer, none without a tip */
    GtkTooltip* tooltip = g_object_new(GTK_TYPE_TOOLTIP, NULL);
    gboolean shown = FALSE;
    g_signal_emit_by_name(c, "query-tooltip", 10, 60, FALSE, tooltip, &shown);
    g_assert_true(shown);
    g_signal_emit_by_name(c, "query-tooltip", 150, 60, FALSE, tooltip, &shown);
    g_assert_false(shown);
    g_signal_emit_by_name(c, "query-tooltip", 10, 5, FALSE, tooltip, &shown);
    g_assert_false(shown);
    g_object_unref(tooltip);
    histogram_set_activate(c, NULL, NULL);
    g_assert_false(gtk_widget_get_focusable(c));
    gtk_window_destroy(GTK_WINDOW(win));
    g_string_free(calls, TRUE);
}

/* Pixels of the render close to role's colour */
static gint count_colour(cairo_surface_t* s, PaletteRole role) {
    gdouble r, g, b;
    palette_rgb(role, &r, &g, &b);
    gint n = 0, stride = cairo_image_surface_get_stride(s);
    const guchar* data = cairo_image_surface_get_data(s);
    for (gint y = 0; y < cairo_image_surface_get_height(s); y++) {
        for (gint x = 0; x < cairo_image_surface_get_width(s); x++) {
            guint32 p = ((const guint32*)(data + y * stride))[x];
            gint a = p >> 24;
            if (a < 200) continue;
            gint pr = ((p >> 16) & 0xff) * 255 / a, pg = ((p >> 8) & 0xff) * 255 / a, pb = (p & 0xff) * 255 / a;
            if (ABS(pr - (gint)(r * 255)) < 12 && ABS(pg - (gint)(g * 255)) < 12 && ABS(pb - (gint)(b * 255)) < 12) n++;
        }
    }
    return n;
}

static void test_draw(void) {
    if (no_display()) return;
    GtkWidget* c = histogram_new();
    gtk_widget_set_size_request(c, 200, 120);
    GtkWidget* win = display_test_window(c);
    cairo_surface_t* s = display_test_render(c);
    /* No group: only the legend's swatches */
    gint blue = count_colour(s, PAL_ICON_BLUE);
    g_assert_cmpint(blue, >, 0);
    cairo_surface_destroy(s);
    histogram_set(c, BINS, G_N_ELEMENTS(BINS));
    s = display_test_render(c);
    g_assert_cmpint(count_colour(s, PAL_ICON_BLUE), >, blue + 100);
    g_assert_cmpint(count_colour(s, PAL_ICON_ORANGE), >, 100);
    cairo_surface_destroy(s);
    /* A group chosen: its background drawn, out of range ignored */
    histogram_set_selected(c, 1);
    s = display_test_render(c);
    g_assert_cmpint(count_colour(s, PAL_BG_SELECTED), >, 100);
    cairo_surface_destroy(s);
    histogram_set_selected(c, 9);
    s = display_test_render(c);
    g_assert_cmpint(count_colour(s, PAL_BG_SELECTED), ==, 0);
    cairo_surface_destroy(s);
    histogram_set(NULL, BINS, 1);
    histogram_set_selected(NULL, 0);
    gtk_window_destroy(GTK_WINDOW(win));
}

/* A frame drawn, then the idles run */
static void settle(GtkWidget* w) {
    cairo_surface_destroy(display_test_render(w));
    for (gint i = 0; i < 10; i++) g_main_context_iteration(NULL, FALSE);
}

static void on_changed(gpointer data, gboolean side) {
    g_string_append_printf(data, "%d ", side);
}

static void test_pair(void) {
    if (no_display()) return;
    GtkWidget* a = histogram_new();
    GtkWidget* b = histogram_new();
    GtkWidget* pair = histogram_pair_new(a, b);
    g_assert_true(gtk_widget_has_css_class(pair, "histogram-pair"));
    GString* changes = g_string_new(NULL);
    histogram_pair_set_changed(pair, on_changed, changes);
    GtkWidget* fixed = gtk_fixed_new();
    gtk_fixed_put(GTK_FIXED(fixed), pair, 0, 0);
    gtk_widget_set_size_request(pair, 2 * HISTOGRAM_PAIR_MIN_WIDTH + 16, 120);
    GtkWidget* win = display_test_window(fixed);
    settle(fixed);
    graphene_rect_t r;
    g_assert_true(gtk_widget_compute_bounds(b, pair, &r));
    g_assert_cmpfloat(r.origin.x, >, 0);
    g_assert_cmpfloat(r.origin.y, ==, 0);
    /* Narrow and tall: one over the other, told once the layout is over */
    gtk_widget_set_size_request(pair, 300, 300);
    settle(fixed);
    g_assert_true(gtk_widget_compute_bounds(b, pair, &r));
    g_assert_cmpfloat(r.origin.x, ==, 0);
    g_assert_cmpfloat(r.origin.y, >, 0);
    g_assert_cmpstr(changes->str, ==, "0 ");
    /* Measures: one over the other when narrow, side by side when wide */
    gint min = 0, nat = 0;
    gtk_widget_set_size_request(pair, -1, -1);
    gtk_widget_measure(pair, GTK_ORIENTATION_VERTICAL, 300, &min, &nat, NULL, NULL);
    g_assert_cmpint(min, ==, 48 + 48 + 16);
    g_assert_cmpint(nat, ==, 120 + 120 + 16);
    gtk_widget_measure(pair, GTK_ORIENTATION_VERTICAL, 2 * HISTOGRAM_PAIR_MIN_WIDTH + 16, &min, &nat, NULL, NULL);
    g_assert_cmpint(min, ==, 48);
    g_assert_cmpint(nat, ==, 120);
    g_assert_cmpint(gtk_widget_get_request_mode(pair), ==, GTK_SIZE_REQUEST_HEIGHT_FOR_WIDTH);
    gtk_window_destroy(GTK_WINDOW(win));
    g_string_free(changes, TRUE);
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/histogram/size", test_size);
    g_test_add_func("/histogram/activate", test_activate);
    g_test_add_func("/histogram/draw", test_draw);
    g_test_add_func("/histogram/pair", test_pair);
    return g_test_run();
}
