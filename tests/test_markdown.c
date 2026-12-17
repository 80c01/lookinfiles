/* Unit tests of markdown (rust/lookin/src/markup/markdown.rs): the
 * Markdown tags with their values (headings, code panel margins, list
 * markers, list tags of each depth with their tab stop, alerts), tags
 * already there kept, a role colour following the palette, and Markdown
 * rendered into a buffer (tables as grids with a view, as text without).
 * Needs a display: skipped without one. */
#include "markup/markdown.h"
#include "theme/palette.h"
#include "theme/text_tags.h"
#include "display_test.h"

#include <string.h>

static GtkTextTag* tag(GtkTextBuffer* buf, const gchar* name) {
    GtkTextTag* t = gtk_text_tag_table_lookup(gtk_text_buffer_get_tag_table(buf), name);
    g_assert_nonnull(t);
    return t;
}

static void test_tags(void) {
    if (no_display()) return;
    palette_reset();
    GtkTextBuffer* buf = gtk_text_buffer_new(NULL);
    ensure_markdown_tags(buf);
    gdouble scale = 0;
    gint weight = 0, above = 0, below = 0, margin = 0, right = 0, indent = 0, rise = 0, just = 0;
    g_object_get(tag(buf, "md_h3"), "scale", &scale, "weight", &weight, "pixels-above-lines", &above,
                 "pixels-below-lines", &below, NULL);
    g_assert_cmpfloat(scale, ==, 1.25);
    g_assert_cmpint(weight, ==, 600);
    g_assert_cmpint(above, ==, 14);
    g_assert_cmpint(below, ==, 4);
    g_object_get(tag(buf, "md_code_block"), "left-margin", &margin, "right-margin", &right, "indent", &indent, NULL);
    g_assert_cmpint(margin, ==, 10);
    g_assert_cmpint(right, ==, 30);
    g_assert_cmpint(indent, ==, 16);
    g_object_get(tag(buf, "md_list_disc"), "rise", &rise, "scale", &scale, NULL);
    g_assert_cmpint(rise, ==, PANGO_SCALE);
    g_assert_cmpfloat(scale, ==, 0.62);
    g_object_get(tag(buf, "md_math_display"), "justification", &just, NULL);
    g_assert_cmpint(just, ==, GTK_JUSTIFY_CENTER);
    g_object_get(tag(buf, "md_table_header"), "weight", &weight, NULL);
    g_assert_cmpint(weight, ==, PANGO_WEIGHT_BOLD);
    /* List tags: marker at text_x - width, text at the tab stop */
    PangoTabArray* tabs = NULL;
    g_object_get(tag(buf, "md_li_ol_d2"), "left-margin", &margin, "indent", &indent, "tabs", &tabs, NULL);
    g_assert_cmpint(margin, ==, 34 + 2 * 24 - 24);
    g_assert_cmpint(indent, ==, -24);
    g_assert_nonnull(tabs);
    gint pos = 0;
    PangoTabAlign align;
    pango_tab_array_get_tab(tabs, 0, &align, &pos);
    g_assert_cmpint(pos, ==, 24);
    g_assert_true(pango_tab_array_get_positions_in_pixels(tabs));
    pango_tab_array_free(tabs);
    g_object_get(tag(buf, "md_li_p_ul_d7"), "left-margin", &margin, "pixels-above-lines", &above,
                 "pixels-below-lines", &below, NULL);
    g_assert_cmpint(margin, ==, 34 + 7 * 24);
    g_assert_cmpint(above, ==, 6);
    g_assert_cmpint(below, ==, 4);
    g_assert_null(gtk_text_tag_table_lookup(gtk_text_buffer_get_tag_table(buf), "md_li_ul_d8"));
    g_object_unref(buf);
}

static void test_kept_and_roles(void) {
    if (no_display()) return;
    palette_reset();
    GtkTextBuffer* buf = gtk_text_buffer_new(NULL);
    GtkTextTag* mine = gtk_text_buffer_create_tag(buf, "md_h1", "weight", 300, NULL);
    gtk_text_buffer_create_tag(buf, "md_li_task_d1", "left-margin", 5, NULL);
    ensure_markdown_tags(buf);
    g_assert_true(tag(buf, "md_h1") == mine);
    gint weight = 0, margin = 0;
    g_object_get(mine, "weight", &weight, NULL);
    g_assert_cmpint(weight, ==, 300);
    g_object_get(tag(buf, "md_li_task_d1"), "left-margin", &margin, NULL);
    g_assert_cmpint(margin, ==, 5);
    gint size = gtk_text_tag_table_get_size(gtk_text_buffer_get_tag_table(buf));
    ensure_markdown_tags(buf);
    g_assert_cmpint(gtk_text_tag_table_get_size(gtk_text_buffer_get_tag_table(buf)), ==, size);

    g_assert_true(palette_set(PAL_SUCCESS, "#123456"));
    text_tags_refresh_all();
    GdkRGBA* c = NULL;
    g_object_get(tag(buf, "md_alert_tip"), "foreground-rgba", &c, NULL);
    gchar* s = gdk_rgba_to_string(c);
    g_assert_cmpstr(s, ==, "rgb(18,52,86)");
    g_free(s);
    gdk_rgba_free(c);
    palette_reset();
    text_tags_refresh_all();
    g_object_unref(buf);
}

static void test_render(void) {
    if (no_display()) return;
    GtkTextView* view = GTK_TEXT_VIEW(gtk_text_view_new());
    g_object_ref_sink(view);
    GtkTextBuffer* buf = gtk_text_view_get_buffer(view);
    ensure_markdown_tags(buf);
    const gchar* md = "# Head\n\n| a | b |\n|---|---|\n| 1 | 2 |\n";
    render_markdown_to_buffer(buf, view, md, NULL, FALSE, NULL, 0);
    GtkTextIter a, b;
    gtk_text_buffer_get_bounds(buf, &a, &b);
    gchar* text = gtk_text_buffer_get_text(buf, &a, &b, FALSE);
    g_assert_true(g_str_has_prefix(text, "Head\n"));
    g_assert_null(strstr(text, "│")); /* a grid */
    g_free(text);
    gboolean anchored = FALSE;
    for (GtkTextIter it = a; !gtk_text_iter_is_end(&it); gtk_text_iter_forward_char(&it)) {
        anchored |= gtk_text_iter_get_child_anchor(&it) != NULL;
    }
    g_assert_true(anchored);
    gtk_text_buffer_get_start_iter(buf, &a);
    g_assert_true(gtk_text_iter_has_tag(&a, tag(buf, "md_h1")));

    GtkTextBuffer* plain = gtk_text_buffer_new(NULL);
    ensure_markdown_tags(plain);
    render_markdown_to_buffer(plain, NULL, md, NULL, TRUE, "x.md", 12345);
    gtk_text_buffer_get_bounds(plain, &a, &b);
    text = gtk_text_buffer_get_text(plain, &a, &b, FALSE);
    g_assert_true(strstr(text, "[ PREVIEW ] x.md (12345 bytes total)") != NULL);
    g_assert_nonnull(strstr(text, "│ a   │ b   │"));
    g_free(text);
    g_object_unref(plain);
    g_object_unref(view);
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_add_func("/markdown/tags", test_tags);
    g_test_add_func("/markdown/kept_and_roles", test_kept_and_roles);
    g_test_add_func("/markdown/render", test_render);
    return g_test_run();
}
