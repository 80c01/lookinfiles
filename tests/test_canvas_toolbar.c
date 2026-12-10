/* Unit tests of canvas_toolbar (rust/lookin/src/canvas/canvas_toolbar.rs):
 * the tool of a key, the tools that draw and their shapes; the bar (its
 * tool buttons in their groups, the Select tool checked, the tooltips),
 * set_tool without a callback, a click calling on_tool, the menu's grid
 * check and export items. Needs a display: skipped without one. */
#include "canvas/canvas_toolbar.h"
#include "display_test.h"

static GString* calls;

static void on_tool(CanvasTool tool, gpointer data) {
    g_string_append_printf(calls, "tool %d %d;", tool, GPOINTER_TO_INT(data));
}

static void on_grid(gboolean on, gpointer data) {
    g_string_append_printf(calls, "grid %d %d;", on, GPOINTER_TO_INT(data));
}

static void on_export(gboolean svg, gpointer data) {
    g_string_append_printf(calls, "export %d %d;", svg, GPOINTER_TO_INT(data));
}

static void test_keys(void) {
    if (no_display()) return;
    g_assert_cmpint(canvas_tool_for_key(GDK_KEY_v), ==, CANVAS_TOOL_SELECT);
    g_assert_cmpint(canvas_tool_for_key(GDK_KEY_R), ==, CANVAS_TOOL_RECT);
    g_assert_cmpint(canvas_tool_for_key(GDK_KEY_o), ==, CANVAS_TOOL_ELLIPSE);
    g_assert_cmpint(canvas_tool_for_key(GDK_KEY_p), ==, CANVAS_TOOL_PENCIL);
    g_assert_cmpint(canvas_tool_for_key(GDK_KEY_E), ==, CANVAS_TOOL_ERASER);
    g_assert_cmpint(canvas_tool_for_key(GDK_KEY_q), ==, -1);
    g_assert_cmpint(canvas_tool_for_key(GDK_KEY_1), ==, -1);
    g_assert_false(canvas_tool_draws(CANVAS_TOOL_SELECT));
    g_assert_true(canvas_tool_draws(CANVAS_TOOL_RECT));
    g_assert_true(canvas_tool_draws(CANVAS_TOOL_PENCIL));
    g_assert_false(canvas_tool_draws(CANVAS_TOOL_TEXT));
    g_assert_false(canvas_tool_draws((CanvasTool)-1));
    g_assert_cmpint(canvas_tool_shape(CANVAS_TOOL_DIAMOND), ==, CANVAS_SHAPE_DIAMOND);
    g_assert_cmpint(canvas_tool_shape(CANVAS_TOOL_ARROW), ==, CANVAS_SHAPE_ARROW);
    g_assert_cmpint(canvas_tool_shape(CANVAS_TOOL_LINE), ==, CANVAS_SHAPE_LINE);
    g_assert_cmpint(canvas_tool_shape(CANVAS_TOOL_PENCIL), ==, CANVAS_SHAPE_FREEHAND);
    g_assert_cmpint(canvas_tool_shape(CANVAS_TOOL_TEXT), ==, CANVAS_SHAPE_RECT);
}

static GtkWidget* nth(GtkWidget* w, GType t, gint* n) {
    if (G_TYPE_CHECK_INSTANCE_TYPE(w, t) && (*n)-- == 0) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = nth(c, t, n);
        if (f != NULL) return f;
    }
    return NULL;
}

static GtkWidget* find(GtkWidget* w, GType t, gint n) {
    return nth(w, t, &n);
}

static void test_bar(void) {
    if (no_display()) return;
    calls = g_string_new(NULL);
    CanvasToolbarCallbacks cbs = {on_tool, on_grid, on_export};
    CanvasToolbar* tb = canvas_toolbar_new(&cbs, GINT_TO_POINTER(7));
    GtkWidget* bar = canvas_toolbar_get_widget(tb);
    g_assert_true(gtk_widget_has_css_class(bar, "canvas-island"));
    g_assert_cmpint(gtk_widget_get_halign(bar), ==, GTK_ALIGN_CENTER);
    /* The tools, then the separators of the groups and the menu */
    gint seps = 0;
    for (GtkWidget* c = gtk_widget_get_first_child(bar); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (GTK_IS_SEPARATOR(c)) {
            seps++;
            g_assert_true(gtk_widget_has_css_class(c, "canvas-island-sep"));
        }
    }
    g_assert_cmpint(seps, ==, 4);
    GtkWidget* select = find(bar, GTK_TYPE_TOGGLE_BUTTON, CANVAS_TOOL_SELECT);
    GtkWidget* rect = find(bar, GTK_TYPE_TOGGLE_BUTTON, CANVAS_TOOL_RECT);
    GtkWidget* eraser = find(bar, GTK_TYPE_TOGGLE_BUTTON, CANVAS_TOOL_ERASER);
    g_assert_true(gtk_toggle_button_get_active(GTK_TOGGLE_BUTTON(select)));
    g_assert_cmpstr(gtk_widget_get_tooltip_text(rect), ==, "Rectangle (R)");
    g_assert_cmpstr(gtk_widget_get_tooltip_text(eraser), ==, "Eraser (E)");
    g_assert_true(gtk_widget_has_css_class(rect, "canvas-tool"));
    g_assert_false(gtk_widget_get_focus_on_click(rect));
    g_assert_cmpstr(calls->str, ==, "");
    /* set_tool: shown, no callback; out of range: nothing */
    canvas_toolbar_set_tool(tb, CANVAS_TOOL_ERASER);
    g_assert_true(gtk_toggle_button_get_active(GTK_TOGGLE_BUTTON(eraser)));
    g_assert_false(gtk_toggle_button_get_active(GTK_TOGGLE_BUTTON(select)));
    canvas_toolbar_set_tool(tb, CANVAS_TOOL_COUNT);
    canvas_toolbar_set_tool(tb, (CanvasTool)-1);
    g_assert_true(gtk_toggle_button_get_active(GTK_TOGGLE_BUTTON(eraser)));
    g_assert_cmpstr(calls->str, ==, "");
    /* A click: on_tool */
    gtk_toggle_button_set_active(GTK_TOGGLE_BUTTON(rect), TRUE);
    g_assert_cmpstr(calls->str, ==, "tool 1 7;");
    g_assert_false(gtk_toggle_button_get_active(GTK_TOGGLE_BUTTON(eraser)));
    g_string_truncate(calls, 0);
    /* The menu */
    GtkWidget* mb = find(bar, GTK_TYPE_MENU_BUTTON, 0);
    g_assert_cmpstr(gtk_widget_get_tooltip_text(mb), ==, "Grid and Export");
    GtkWidget* pop = GTK_WIDGET(gtk_menu_button_get_popover(GTK_MENU_BUTTON(mb)));
    GtkWidget* grid = find(pop, GTK_TYPE_CHECK_BUTTON, 0);
    g_assert_true(gtk_check_button_get_active(GTK_CHECK_BUTTON(grid)));
    g_assert_cmpstr(gtk_check_button_get_label(GTK_CHECK_BUTTON(grid)), ==, "Snap to Grid");
    gtk_check_button_set_active(GTK_CHECK_BUTTON(grid), FALSE);
    GtkWidget* png = find(pop, GTK_TYPE_BUTTON, 0);
    GtkWidget* svg = find(pop, GTK_TYPE_BUTTON, 1);
    g_assert_cmpstr(gtk_button_get_label(GTK_BUTTON(png)), ==, "Export as PNG");
    g_assert_cmpstr(gtk_button_get_label(GTK_BUTTON(svg)), ==, "Export as SVG");
    g_signal_emit_by_name(png, "clicked");
    g_signal_emit_by_name(svg, "clicked");
    g_assert_cmpstr(calls->str, ==, "grid 0 7;export 0 7;export 1 7;");
    g_object_ref_sink(bar);
    g_object_unref(bar);
    canvas_toolbar_free(tb);
    /* No callbacks: nothing called, nothing fails */
    tb = canvas_toolbar_new(NULL, NULL);
    gtk_toggle_button_set_active(GTK_TOGGLE_BUTTON(find(canvas_toolbar_get_widget(tb), GTK_TYPE_TOGGLE_BUTTON, 3)),
                                 TRUE);
    g_object_ref_sink(canvas_toolbar_get_widget(tb));
    g_object_unref(canvas_toolbar_get_widget(tb));
    canvas_toolbar_free(tb);
    g_assert_null(canvas_toolbar_get_widget(NULL));
    g_string_free(calls, TRUE);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/canvas_toolbar/keys", test_keys);
    g_test_add_func("/canvas_toolbar/bar", test_bar);
    return g_test_run();
}
