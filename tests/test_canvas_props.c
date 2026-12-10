/* Unit tests of canvas_props (rust/lookin/src/canvas/canvas_props.rs): the
 * default style and the colour names (older ones mapped); the panel hidden
 * until a section shows; a style shown (its choices checked, the nearest
 * width, no callback) and the user's choices (callback with the style);
 * the fill row; the selection section (align and distribute by the number
 * of boxes, the lock button unlocking, group, ungroup and crop shown) and
 * its buttons' callbacks. Needs a display: skipped without one. */
#include "canvas/canvas_props.h"
#include "display_test.h"

static GString* calls;

static void on_shape_style(const CanvasShapeStyle* st, gpointer d) {
    g_string_append_printf(calls, "style %s %d %d %d %d;", st->stroke_color, st->fill, st->stroke_width, st->rough,
                           GPOINTER_TO_INT(d));
}

static void on_align(CanvasAlignOp op, gpointer d) {
    g_string_append_printf(calls, "align %d %d;", op, GPOINTER_TO_INT(d));
}

static void on_order(gint where, gpointer d) {
    g_string_append_printf(calls, "order %d %d;", where, GPOINTER_TO_INT(d));
}

static void on_lock(gpointer d) {
    g_string_append_printf(calls, "lock %d;", GPOINTER_TO_INT(d));
}

static void on_group(gboolean group, gpointer d) {
    g_string_append_printf(calls, "group %d %d;", group, GPOINTER_TO_INT(d));
}

static void on_crop(gpointer d) {
    g_string_append_printf(calls, "crop %d;", GPOINTER_TO_INT(d));
}

static void collect(GtkWidget* w, GType type, gboolean exact, GPtrArray* out) {
    if (exact ? G_OBJECT_TYPE(w) == type : G_TYPE_CHECK_INSTANCE_TYPE(w, type)) g_ptr_array_add(out, w);
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        collect(c, type, exact, out);
    }
}

/* The choices (toggle buttons) of the panel: 7 colours, 3 fills, 3 widths,
 * 2 styles */
static GPtrArray* choices(GtkWidget* panel) {
    GPtrArray* a = g_ptr_array_new();
    collect(panel, GTK_TYPE_TOGGLE_BUTTON, FALSE, a);
    g_assert_cmpuint(a->len, ==, 15);
    return a;
}

/* The action buttons: 6 align, 2 distribute, 4 layers, lock, group,
 * ungroup, crop */
static GPtrArray* actions(GtkWidget* panel) {
    GPtrArray* a = g_ptr_array_new();
    collect(panel, GTK_TYPE_BUTTON, TRUE, a);
    g_assert_cmpuint(a->len, ==, 16);
    return a;
}

/* Which choices are active, as a string of 0 and 1 */
static gchar* active(GPtrArray* c) {
    GString* s = g_string_new(NULL);
    for (guint i = 0; i < c->len; i++) {
        g_string_append_c(s, gtk_toggle_button_get_active(g_ptr_array_index(c, i)) ? '1' : '0');
        if (i == 6 || i == 9 || i == 12) g_string_append_c(s, ' ');
    }
    return g_string_free(s, FALSE);
}

static void assert_active(GPtrArray* c, const gchar* want) {
    gchar* got = active(c);
    g_assert_cmpstr(got, ==, want);
    g_free(got);
}

static void click(GPtrArray* a, guint i) {
    g_signal_emit_by_name(g_ptr_array_index(a, i), "clicked");
}

static void test_names(void) {
    if (no_display()) return;
    CanvasShapeStyle st = {"x", CANVAS_FILL_SOLID, 9, FALSE};
    canvas_props_default_style(&st);
    g_assert_cmpstr(st.stroke_color, ==, "fg");
    g_assert_cmpint(st.fill, ==, CANVAS_FILL_NONE);
    g_assert_cmpint(st.stroke_width, ==, 2);
    g_assert_true(st.rough);
    g_assert_cmpstr(canvas_props_color_name("danger"), ==, "error");
    g_assert_cmpstr(canvas_props_color_name("muted"), ==, "fg_subtle");
    g_assert_cmpstr(canvas_props_color_name("icon_purple"), ==, "icon_purple");
    g_assert_cmpstr(canvas_props_color_name("success"), ==, "success");
    g_assert_cmpstr(canvas_props_color_name("purple"), ==, "fg");
    g_assert_cmpstr(canvas_props_color_name(""), ==, "fg");
    g_assert_cmpstr(canvas_props_color_name(NULL), ==, "fg");
}

static void test_shape(void) {
    if (no_display()) return;
    calls = g_string_new(NULL);
    CanvasPropsCallbacks cbs = {on_shape_style, on_align, on_order, on_lock, on_group, on_crop};
    CanvasProps* props = canvas_props_new(&cbs, GINT_TO_POINTER(5));
    GtkWidget* panel = canvas_props_get_widget(props);
    g_object_ref_sink(panel);
    g_assert_true(gtk_widget_has_css_class(panel, "canvas-props"));
    g_assert_cmpint(gtk_widget_get_halign(panel), ==, GTK_ALIGN_END);
    g_assert_cmpint(gtk_widget_get_valign(panel), ==, GTK_ALIGN_START);
    g_assert_false(gtk_widget_get_visible(panel));
    GPtrArray* c = choices(panel);
    GtkWidget* swatch = gtk_button_get_child(g_ptr_array_index(c, 3));
    g_assert_true(gtk_widget_has_css_class(swatch, "canvas-c-error"));
    g_assert_cmpstr(gtk_widget_get_tooltip_text(g_ptr_array_index(c, 3)), ==, "Red");
    g_assert_cmpstr(gtk_widget_get_tooltip_text(g_ptr_array_index(c, 8)), ==, "Hatched Fill");
    g_assert_cmpstr(gtk_widget_get_tooltip_text(g_ptr_array_index(c, 12)), ==, "Extra Bold");
    g_assert_cmpstr(gtk_widget_get_tooltip_text(g_ptr_array_index(c, 14)), ==, "Clean");
    g_assert_false(gtk_widget_get_focusable(g_ptr_array_index(c, 0)));

    /* Shown: checked as the style, no callback */
    CanvasShapeStyle st = {"danger", CANVAS_FILL_SKETCH, 3, FALSE};
    canvas_props_show_shape(props, &st, TRUE);
    g_assert_true(gtk_widget_get_visible(panel));
    assert_active(c, "0001000 010 010 01");
    g_assert_cmpstr(calls->str, ==, "");
    /* A width between two: the first nearest */
    st.stroke_color = "muted";
    st.stroke_width = 0;
    st.fill = CANVAS_FILL_SOLID;
    st.rough = TRUE;
    canvas_props_show_shape(props, &st, FALSE);
    assert_active(c, "0100000 001 100 10");
    GtkWidget* fill_row = gtk_widget_get_parent(gtk_widget_get_parent(g_ptr_array_index(c, 7)));
    g_assert_false(gtk_widget_get_visible(fill_row));
    st.stroke_color = "unknown";
    st.stroke_width = 8;
    canvas_props_show_shape(props, &st, TRUE);
    assert_active(c, "1000000 001 001 10");
    g_assert_true(gtk_widget_get_visible(fill_row));
    g_assert_cmpstr(calls->str, ==, "");
    canvas_props_show_shape(props, NULL, TRUE);
    canvas_props_show_shape(NULL, &st, TRUE);

    /* The user's choices: the style shown with each change */
    gtk_toggle_button_set_active(g_ptr_array_index(c, 2), TRUE);
    g_assert_cmpstr(calls->str, ==, "style accent 1 8 1 5;");
    g_string_truncate(calls, 0);
    gtk_toggle_button_set_active(g_ptr_array_index(c, 8), TRUE);
    gtk_toggle_button_set_active(g_ptr_array_index(c, 10), TRUE);
    gtk_toggle_button_set_active(g_ptr_array_index(c, 11), TRUE);
    gtk_toggle_button_set_active(g_ptr_array_index(c, 14), TRUE);
    gtk_toggle_button_set_active(g_ptr_array_index(c, 13), TRUE);
    gtk_toggle_button_set_active(g_ptr_array_index(c, 13), TRUE);
    g_assert_cmpstr(calls->str, ==,
                    "style accent 2 8 1 5;style accent 2 1 1 5;style accent 2 2 1 5;style accent 2 2 0 5;"
                    "style accent 2 2 1 5;");
    assert_active(c, "0010000 010 010 10");
    g_string_truncate(calls, 0);
    /* Extra Bold: 4 */
    gtk_toggle_button_set_active(g_ptr_array_index(c, 12), TRUE);
    g_assert_cmpstr(calls->str, ==, "style accent 2 4 1 5;");
    g_string_truncate(calls, 0);

    /* Hidden: the panel too */
    canvas_props_hide_shape(props);
    g_assert_false(gtk_widget_get_visible(panel));
    canvas_props_hide_shape(NULL);
    g_ptr_array_unref(c);
    g_object_unref(panel);
    canvas_props_free(props);
    g_string_free(calls, TRUE);
}

/* The first name of the themed icon of button */
static const gchar* icon_of(GtkWidget* button) {
    GIcon* icon = gtk_image_get_gicon(GTK_IMAGE(gtk_button_get_child(GTK_BUTTON(button))));
    g_assert_true(G_IS_THEMED_ICON(icon));
    return g_themed_icon_get_names(G_THEMED_ICON(icon))[0];
}

static void test_selection(void) {
    if (no_display()) return;
    calls = g_string_new(NULL);
    CanvasPropsCallbacks cbs = {on_shape_style, on_align, on_order, on_lock, on_group, on_crop};
    CanvasProps* props = canvas_props_new(&cbs, GINT_TO_POINTER(3));
    GtkWidget* panel = g_object_ref_sink(canvas_props_get_widget(props));
    GPtrArray* a = actions(panel);
    GtkWidget* align_box = gtk_widget_get_parent(gtk_widget_get_parent(g_ptr_array_index(a, 0)));
    GtkWidget* lock = g_ptr_array_index(a, 12);
    g_assert_cmpstr(gtk_widget_get_tooltip_text(g_ptr_array_index(a, 4)), ==, "Align Middles");
    g_assert_cmpstr(gtk_widget_get_tooltip_text(g_ptr_array_index(a, 7)), ==, "Distribute Vertically");
    g_assert_cmpstr(gtk_widget_get_tooltip_text(g_ptr_array_index(a, 9)), ==, "Bring Forward (Ctrl+])");

    CanvasPropsSelection sel = {1, 1, FALSE, FALSE, FALSE, TRUE};
    canvas_props_show_selection(props, &sel);
    g_assert_true(gtk_widget_get_visible(panel));
    g_assert_false(gtk_widget_get_visible(align_box));
    g_assert_true(gtk_widget_get_visible(g_ptr_array_index(a, 15)));
    g_assert_false(gtk_widget_get_visible(g_ptr_array_index(a, 13)));
    g_assert_false(gtk_widget_get_visible(g_ptr_array_index(a, 14)));
    g_assert_cmpstr(gtk_widget_get_tooltip_text(lock), ==, "Lock (Ctrl+Shift+K)");
    g_assert_cmpstr(icon_of(lock), ==, "canvas-lock-symbolic");

    /* Two boxes: align, not distribute; locked; group and ungroup */
    sel = (CanvasPropsSelection){3, 2, TRUE, TRUE, TRUE, FALSE};
    canvas_props_show_selection(props, &sel);
    g_assert_true(gtk_widget_get_visible(align_box));
    g_assert_false(gtk_widget_get_sensitive(g_ptr_array_index(a, 6)));
    g_assert_false(gtk_widget_get_sensitive(g_ptr_array_index(a, 7)));
    g_assert_cmpstr(gtk_widget_get_tooltip_text(lock), ==, "Unlock (Ctrl+Shift+K)");
    g_assert_cmpstr(icon_of(lock), ==, "canvas-unlock-symbolic");
    g_assert_true(gtk_widget_get_visible(g_ptr_array_index(a, 13)));
    g_assert_true(gtk_widget_get_visible(g_ptr_array_index(a, 14)));
    g_assert_false(gtk_widget_get_visible(g_ptr_array_index(a, 15)));
    sel.movable = 3;
    canvas_props_show_selection(props, &sel);
    g_assert_true(gtk_widget_get_sensitive(g_ptr_array_index(a, 6)));

    /* The buttons */
    for (guint i = 0; i < a->len; i++) click(a, i);
    g_assert_cmpstr(calls->str, ==,
                    "align 0 3;align 1 3;align 2 3;align 3 3;align 4 3;align 5 3;align 6 3;align 7 3;"
                    "order 2 3;order 1 3;order -1 3;order -2 3;lock 3;group 1 3;group 0 3;crop 3;");

    /* With a shape shown, the panel stays when the selection goes */
    CanvasShapeStyle st;
    canvas_props_default_style(&st);
    canvas_props_show_shape(props, &st, TRUE);
    sel.selected = 0;
    canvas_props_show_selection(props, &sel);
    g_assert_true(gtk_widget_get_visible(panel));
    canvas_props_hide_shape(props);
    g_assert_false(gtk_widget_get_visible(panel));
    sel.selected = 1;
    canvas_props_show_selection(props, &sel);
    g_assert_true(gtk_widget_get_visible(panel));
    canvas_props_show_selection(props, NULL);
    g_assert_false(gtk_widget_get_visible(panel));
    canvas_props_show_selection(NULL, &sel);
    g_assert_null(canvas_props_get_widget(NULL));
    g_ptr_array_unref(a);
    g_object_unref(panel);
    canvas_props_free(props);

    /* No callbacks: clicks do nothing */
    props = canvas_props_new(NULL, NULL);
    panel = g_object_ref_sink(canvas_props_get_widget(props));
    a = actions(panel);
    for (guint i = 0; i < a->len; i++) click(a, i);
    GPtrArray* c = choices(panel);
    gtk_toggle_button_set_active(g_ptr_array_index(c, 4), TRUE);
    g_ptr_array_unref(c);
    g_ptr_array_unref(a);
    g_object_unref(panel);
    canvas_props_free(props);
    g_string_free(calls, TRUE);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/canvas_props/names", test_names);
    g_test_add_func("/canvas_props/shape", test_shape);
    g_test_add_func("/canvas_props/selection", test_selection);
    return g_test_run();
}
