/* Unit tests of canvas_text (rust/lookin/src/canvas/canvas_text.rs): the
 * style tags in bit order and their properties, styles at a place and over
 * a selection, toggling a style (on the selection, or pending at the
 * cursor), presets, indent levels, checkboxes (toggled, inserted, clicked),
 * lists going on with Enter and the keys of a text box.
 * Needs a display (the text view): skipped without one. */
#include "canvas/canvas_text.h"
#include "display_test.h"

static gchar* text_of(GtkTextBuffer* b) {
    GtkTextIter s, e;
    gtk_text_buffer_get_bounds(b, &s, &e);
    return gtk_text_buffer_get_text(b, &s, &e, FALSE);
}

static guint styles_at(GtkTextBuffer* b, gint offset) {
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_offset(b, &it, offset);
    return canvas_text_styles_at(b, &it);
}

static void select_range(GtkTextBuffer* b, gint from, gint to) {
    GtkTextIter s, e;
    gtk_text_buffer_get_iter_at_offset(b, &s, from);
    gtk_text_buffer_get_iter_at_offset(b, &e, to);
    gtk_text_buffer_select_range(b, &s, &e);
}

static void cursor_at(GtkTextBuffer* b, gint offset) {
    select_range(b, offset, offset);
}

static gint margin_of_line(GtkTextBuffer* b, gint line) {
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_line(b, &it, line);
    gint best = 0;
    GSList* tags = gtk_text_iter_get_tags(&it);
    for (GSList* l = tags; l != NULL; l = l->next) {
        gchar* name = NULL;
        gint margin = 0;
        gboolean set = FALSE;
        g_object_get(l->data, "name", &name, "left-margin", &margin, "left-margin-set", &set, NULL);
        if (name != NULL && g_str_has_prefix(name, "indent_") && set) best = MAX(best, margin);
        g_free(name);
    }
    g_slist_free(tags);
    return best;
}

static void test_tags(void) {
    if (no_display()) return;
    GtkTextBuffer* b = gtk_text_buffer_new(NULL);
    g_assert_null(canvas_text_style_tag(b, CANVAS_TEXT_STYLE_COUNT));
    for (guint k = 0; k < CANVAS_TEXT_STYLE_COUNT; k++) {
        GtkTextTag* tag = canvas_text_style_tag(b, k);
        g_assert_nonnull(tag);
        gchar* name = NULL;
        g_object_get(tag, "name", &name, NULL);
        g_assert_cmpstr(name, ==, CANVAS_TEXT_STYLE_TAGS[k]);
        g_free(name);
        g_assert_true(canvas_text_style_tag(b, k) == tag); /* made once */
    }
    gint weight = 0;
    gdouble scale = 0;
    g_object_get(canvas_text_style_tag(b, 5), "weight", &weight, "scale", &scale, NULL);
    g_assert_cmpint(weight, ==, 700);
    g_assert_cmpfloat_with_epsilon(scale, 2.0, 1e-9);
    g_object_get(canvas_text_style_tag(b, 6), "scale", &scale, NULL);
    g_assert_cmpfloat_with_epsilon(scale, 1.5, 1e-9);
    gboolean strike = FALSE;
    g_object_get(canvas_text_style_tag(b, 3), "strikethrough", &strike, NULL);
    g_assert_true(strike);
    canvas_text_ensure_tags(b);
    GtkTextTagTable* table = gtk_text_buffer_get_tag_table(b);
    for (gint level = 1; level <= 6; level++) {
        gchar* name = g_strdup_printf("indent_%d", level);
        GtkTextTag* tag = gtk_text_tag_table_lookup(table, name);
        g_assert_nonnull(tag);
        gint margin = 0;
        g_object_get(tag, "left-margin", &margin, NULL);
        g_assert_cmpint(margin, ==, level * 24);
        g_free(name);
    }
    g_assert_cmpint(gtk_text_tag_table_get_size(table), ==, CANVAS_TEXT_STYLE_COUNT + 6);
    g_object_unref(b);
}

static void test_styles(void) {
    if (no_display()) return;
    GtkTextBuffer* b = gtk_text_buffer_new(NULL);
    gtk_text_buffer_set_text(b, "hello world\nnext", -1);
    canvas_text_apply_styles(b, 0, 5, (1u << 0) | (1u << 16));
    g_assert_cmpuint(styles_at(b, 0), ==, (1u << 0) | (1u << 16));
    g_assert_cmpuint(styles_at(b, 4), ==, (1u << 0) | (1u << 16));
    g_assert_cmpuint(styles_at(b, 5), ==, 0);
    /* Over a selection: the styles of all of it */
    select_range(b, 0, 5);
    g_assert_cmpuint(canvas_text_active_styles(b, 0), ==, (1u << 0) | (1u << 16));
    select_range(b, 0, 6);
    g_assert_cmpuint(canvas_text_active_styles(b, 0), ==, 0);
    /* At the cursor: the previous character's, pending toggling them */
    cursor_at(b, 5);
    g_assert_cmpuint(canvas_text_active_styles(b, 0), ==, (1u << 0) | (1u << 16));
    g_assert_cmpuint(canvas_text_active_styles(b, 1u << 0), ==, 1u << 16);
    cursor_at(b, 0);
    g_assert_cmpuint(canvas_text_active_styles(b, 1u << 2), ==, 1u << 2);
    /* Not across a line break */
    canvas_text_apply_styles(b, 11, 12, 1u << 1);
    cursor_at(b, 12);
    g_assert_cmpuint(canvas_text_active_styles(b, 0), ==, 0);
    g_object_unref(b);
}

static void test_toggle(void) {
    if (no_display()) return;
    GtkTextBuffer* b = gtk_text_buffer_new(NULL);
    gtk_text_buffer_set_text(b, "abcdef", -1);
    guint pending = 0;
    cursor_at(b, 2);
    canvas_text_toggle_style(b, &pending, 1u << 1);
    g_assert_cmpuint(pending, ==, 1u << 1);
    canvas_text_toggle_style(b, &pending, 1u << 1);
    g_assert_cmpuint(pending, ==, 0);
    canvas_text_toggle_style(b, NULL, 1u << 1); /* no pending: nothing */
    select_range(b, 1, 4);
    canvas_text_toggle_style(b, &pending, 1u << 2);
    g_assert_cmpuint(pending, ==, 0);
    g_assert_cmpuint(styles_at(b, 1) & (1u << 2), !=, 0);
    g_assert_cmpuint(styles_at(b, 3) & (1u << 2), !=, 0);
    g_assert_cmpuint(styles_at(b, 4) & (1u << 2), ==, 0);
    /* All of it styled: the style goes */
    canvas_text_toggle_style(b, &pending, 1u << 2);
    g_assert_cmpuint(styles_at(b, 1) & (1u << 2), ==, 0);
    /* Partly styled: all of it gets the style */
    canvas_text_apply_styles(b, 1, 2, 1u << 3);
    canvas_text_toggle_style(b, &pending, 1u << 3);
    g_assert_cmpuint(styles_at(b, 3) & (1u << 3), !=, 0);
    /* Two bits: the lowest one */
    select_range(b, 0, 1);
    canvas_text_toggle_style(b, &pending, (1u << 0) | (1u << 4));
    g_assert_cmpuint(styles_at(b, 0), ==, 1u << 0);
    g_object_unref(b);
}

static void test_presets_indent(void) {
    if (no_display()) return;
    GtkTextBuffer* b = gtk_text_buffer_new(NULL);
    gtk_text_buffer_set_text(b, "title\nbody text\nlast", -1);
    /* Indents need their tags: none without them */
    cursor_at(b, 8);
    canvas_text_indent(b, 1);
    g_assert_cmpint(margin_of_line(b, 1), ==, 0);
    canvas_text_ensure_tags(b);
    cursor_at(b, 2);
    canvas_text_apply_preset(b, CANVAS_PRESET_H1);
    g_assert_cmpuint(styles_at(b, 0), ==, 1u << 5);
    g_assert_cmpuint(styles_at(b, 4), ==, 1u << 5);
    g_assert_cmpuint(styles_at(b, 6), ==, 0);
    canvas_text_apply_preset(b, CANVAS_PRESET_H2);
    g_assert_cmpuint(styles_at(b, 4), ==, 1u << 6);
    canvas_text_apply_preset(b, CANVAS_PRESET_BODY);
    g_assert_cmpuint(styles_at(b, 4), ==, 0);
    cursor_at(b, 8);
    canvas_text_apply_preset(b, CANVAS_PRESET_QUOTE);
    g_assert_cmpuint(styles_at(b, 7), ==, (1u << 1) | (1u << 12));
    g_assert_cmpint(margin_of_line(b, 1), ==, 24);
    g_assert_cmpint(margin_of_line(b, 0), ==, 0);
    /* Indent up to 6 levels and back to none */
    for (gint i = 0; i < 8; i++) canvas_text_indent(b, 1);
    g_assert_cmpint(margin_of_line(b, 1), ==, 6 * 24);
    canvas_text_indent(b, -1);
    g_assert_cmpint(margin_of_line(b, 1), ==, 5 * 24);
    for (gint i = 0; i < 8; i++) canvas_text_indent(b, -1);
    g_assert_cmpint(margin_of_line(b, 1), ==, 0);
    /* A selection over lines: each of them */
    select_range(b, 2, 18);
    canvas_text_indent(b, 1);
    g_assert_cmpint(margin_of_line(b, 0), ==, 24);
    g_assert_cmpint(margin_of_line(b, 1), ==, 24);
    g_assert_cmpint(margin_of_line(b, 2), ==, 24);
    g_object_unref(b);
}

static void test_checkbox_lists(void) {
    if (no_display()) return;
    GtkTextBuffer* b = gtk_text_buffer_new(NULL);
    gtk_text_buffer_set_text(b, "todo", -1);
    cursor_at(b, 2);
    g_assert_true(canvas_text_toggle_checkbox(b));
    gchar* t = text_of(b);
    g_assert_cmpstr(t, ==, "- [ ] todo");
    g_free(t);
    canvas_text_toggle_checkbox(b);
    t = text_of(b);
    g_assert_cmpstr(t, ==, "- [X] todo");
    g_free(t);
    canvas_text_toggle_checkbox(b);
    t = text_of(b);
    g_assert_cmpstr(t, ==, "- [ ] todo");
    g_free(t);
    gtk_text_buffer_set_text(b, "a\nb", -1);
    cursor_at(b, 3);
    canvas_text_insert_list(b, "1. ");
    canvas_text_insert_list(b, NULL);
    t = text_of(b);
    g_assert_cmpstr(t, ==, "a\n1. b");
    g_free(t);
    g_object_unref(b);
}

static void test_enter_keys(void) {
    if (no_display()) return;
    GtkWidget* view = gtk_text_view_new();
    GtkTextBuffer* b = gtk_text_view_get_buffer(GTK_TEXT_VIEW(view));
    struct {
        const gchar* line;
        gboolean handled;
        const gchar* after;
    } cases[] = {
        {"- [ ] item", TRUE, "- [ ] item\n- [ ] "},
        {"- [x] done", TRUE, "- [x] done\n- [ ] "},
        {"- [ ] ", TRUE, ""},
        {"* point", TRUE, "* point\n* "},
        {"  - sub", TRUE, "  - sub\n- "},
        {"- ", TRUE, ""},
        {"9. nine", TRUE, "9. nine\n10. "},
        {"12. ", TRUE, ""},
        {"123456. far", FALSE, "123456. far"},
        {"plain", FALSE, "plain"},
    };
    for (gsize i = 0; i < G_N_ELEMENTS(cases); i++) {
        gtk_text_buffer_set_text(b, cases[i].line, -1);
        GtkTextIter end;
        gtk_text_buffer_get_end_iter(b, &end);
        gtk_text_buffer_place_cursor(b, &end);
        g_assert_cmpint(canvas_text_handle_enter(GTK_TEXT_VIEW(view)), ==, cases[i].handled);
        gchar* t = text_of(b);
        g_assert_cmpstr(t, ==, cases[i].after);
        g_free(t);
    }
    /* The keys */
    guint pending = 0;
    gtk_text_buffer_set_text(b, "x", -1);
    g_assert_true(canvas_text_key(GTK_TEXT_VIEW(view), &pending, GDK_KEY_b, GDK_CONTROL_MASK));
    g_assert_cmpuint(pending, ==, 1u << 0);
    g_assert_false(canvas_text_key(GTK_TEXT_VIEW(view), &pending, GDK_KEY_b, GDK_CONTROL_MASK | GDK_SHIFT_MASK));
    g_assert_false(canvas_text_key(GTK_TEXT_VIEW(view), &pending, GDK_KEY_s, GDK_CONTROL_MASK));
    g_assert_true(canvas_text_key(GTK_TEXT_VIEW(view), &pending, GDK_KEY_S, GDK_CONTROL_MASK | GDK_SHIFT_MASK));
    g_assert_cmpuint(pending, ==, (1u << 0) | (1u << 3));
    g_assert_true(canvas_text_key(GTK_TEXT_VIEW(view), &pending, GDK_KEY_H, GDK_CONTROL_MASK | GDK_SHIFT_MASK));
    g_assert_cmpuint(pending, ==, (1u << 0) | (1u << 3) | (1u << 7));
    g_assert_false(canvas_text_key(GTK_TEXT_VIEW(view), &pending, GDK_KEY_b, 0));
    g_assert_true(canvas_text_key(GTK_TEXT_VIEW(view), &pending, GDK_KEY_space, GDK_CONTROL_MASK));
    gchar* t = text_of(b);
    g_assert_cmpstr(t, ==, "- [ ] x");
    g_free(t);
    g_assert_true(canvas_text_key(GTK_TEXT_VIEW(view), &pending, GDK_KEY_1, GDK_CONTROL_MASK | GDK_ALT_MASK));
    g_assert_cmpuint(styles_at(b, 0) & (1u << 5), !=, 0);
    g_assert_false(canvas_text_key(GTK_TEXT_VIEW(view), &pending, GDK_KEY_Return, GDK_CONTROL_MASK));
    g_object_ref_sink(view);
    g_object_unref(view);
}

static void test_click(void) {
    if (no_display()) return;
    GtkWidget* view = gtk_text_view_new();
    gtk_widget_set_size_request(view, 300, 100);
    GtkTextBuffer* b = gtk_text_view_get_buffer(GTK_TEXT_VIEW(view));
    gtk_text_buffer_set_text(b, "- [ ] a task with some words", -1);
    GtkWidget* win = display_test_window(view);
    /* Next to the box (the character after it): toggled; far right on the
     * line: not */
    GdkRectangle r;
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_offset(b, &it, 5);
    gtk_text_view_get_iter_location(GTK_TEXT_VIEW(view), &it, &r);
    gint wx = 0, wy = 0;
    gtk_text_view_buffer_to_window_coords(GTK_TEXT_VIEW(view), GTK_TEXT_WINDOW_WIDGET, r.x, r.y, &wx, &wy);
    g_assert_true(canvas_text_click_checkbox(GTK_TEXT_VIEW(view), wx + 1, wy + 1));
    gchar* t = text_of(b);
    g_assert_cmpstr(t, ==, "- [X] a task with some words");
    g_free(t);
    gtk_text_buffer_get_iter_at_offset(b, &it, 20);
    gtk_text_view_get_iter_location(GTK_TEXT_VIEW(view), &it, &r);
    gtk_text_view_buffer_to_window_coords(GTK_TEXT_VIEW(view), GTK_TEXT_WINDOW_WIDGET, r.x, r.y, &wx, &wy);
    g_assert_false(canvas_text_click_checkbox(GTK_TEXT_VIEW(view), wx + 1, wy + 1));
    gtk_window_destroy(GTK_WINDOW(win));
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/canvas_text/tags", test_tags);
    g_test_add_func("/canvas_text/styles", test_styles);
    g_test_add_func("/canvas_text/toggle", test_toggle);
    g_test_add_func("/canvas_text/presets_indent", test_presets_indent);
    g_test_add_func("/canvas_text/checkbox_lists", test_checkbox_lists);
    g_test_add_func("/canvas_text/enter_keys", test_enter_keys);
    g_test_add_func("/canvas_text/click", test_click);
    return g_test_run();
}
