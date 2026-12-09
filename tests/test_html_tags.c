/* Unit tests of html_tags (rust/lookin/src/markup/html_tags.rs): the tags
 * of the HTML preview made with their properties (scale, weight, roles,
 * margins, wrap), the list tags of each depth, a second call and a tag
 * already there kept as they are, a role colour following a palette
 * change. Needs a display: skipped without one. */
#include "markup/html_tags.h"
#include "theme/fonts.h"
#include "theme/palette.h"
#include "theme/text_tags.h"
#include "display_test.h"

static GtkTextTag* tag(GtkTextBuffer* buf, const gchar* name) {
    GtkTextTag* t = gtk_text_tag_table_lookup(gtk_text_buffer_get_tag_table(buf), name);
    g_assert_nonnull(t);
    return t;
}

static gchar* fg(GtkTextTag* t) {
    GdkRGBA* c = NULL;
    g_object_get(t, "foreground-rgba", &c, NULL);
    gchar* s = gdk_rgba_to_string(c);
    gdk_rgba_free(c);
    return s;
}

static void test_tags(void) {
    if (no_display()) return;
    palette_reset();
    GtkTextBuffer* buf = gtk_text_buffer_new(NULL);
    ensure_html_tags(buf);
    gdouble scale = 0;
    gint weight = 0, above = 0, below = 0, margin = 0, indent = 0, wrap = -1, style = 0;
    g_object_get(tag(buf, "html_h1"), "scale", &scale, "weight", &weight, "pixels-above-lines", &above,
                 "pixels-below-lines", &below, NULL);
    g_assert_cmpfloat(scale, ==, FONT_SCALE_H1);
    g_assert_cmpint(weight, ==, PANGO_WEIGHT_BOLD);
    g_assert_cmpint(above, ==, 14);
    g_assert_cmpint(below, ==, 6);
    g_object_get(tag(buf, "html_h5"), "scale", &scale, NULL);
    g_assert_cmpfloat(scale, ==, FONT_SCALE_H5);
    g_object_get(tag(buf, "html_pre"), "left-margin", &margin, "wrap-mode", &wrap, NULL);
    g_assert_cmpint(margin, ==, 24);
    g_assert_cmpint(wrap, ==, GTK_WRAP_NONE);
    g_object_get(tag(buf, "html_quote"), "style", &style, NULL);
    g_assert_cmpint(style, ==, PANGO_STYLE_ITALIC);
    gboolean strike = FALSE;
    g_object_get(tag(buf, "html_strike"), "strikethrough", &strike, NULL);
    g_assert_true(strike);
    gchar* family = NULL;
    g_object_get(tag(buf, "html_code"), "family", &family, NULL);
    g_assert_cmpstr(family, ==, fonts_family(FONT_CODE));
    g_free(family);
    g_object_get(tag(buf, "html_sub"), "scale", &scale, NULL);
    g_assert_cmpfloat(scale, ==, 0.8);
    /* Lists: depth 3 */
    g_object_get(tag(buf, "html_li_ul_d3"), "left-margin", &margin, "indent", &indent, NULL);
    g_assert_cmpint(margin, ==, 78);
    g_assert_cmpint(indent, ==, -14);
    g_object_get(tag(buf, "html_li_task_d0"), "left-margin", &margin, "indent", &indent, NULL);
    g_assert_cmpint(margin, ==, 18);
    g_assert_cmpint(indent, ==, -17);
    g_object_get(tag(buf, "html_li_p_ol_d7"), "left-margin", &margin, "indent", &indent, "pixels-above-lines", &above, NULL);
    g_assert_cmpint(margin, ==, 18 + 7 * 20 + 19);
    g_assert_cmpint(indent, ==, 0);
    g_assert_cmpint(above, ==, 6);
    g_assert_null(gtk_text_tag_table_lookup(gtk_text_buffer_get_tag_table(buf), "html_li_ul_d8"));
    g_assert_cmpint(gtk_text_tag_table_get_size(gtk_text_buffer_get_tag_table(buf)), ==, 38 + 40);
    g_object_unref(buf);
}

static void test_kept(void) {
    if (no_display()) return;
    GtkTextBuffer* buf = gtk_text_buffer_new(NULL);
    GtkTextTag* mine = gtk_text_buffer_create_tag(buf, "html_h2", "weight", 300, NULL);
    gtk_text_buffer_create_tag(buf, "html_li_ol_d2", "left-margin", 5, NULL);
    ensure_html_tags(buf);
    g_assert_true(tag(buf, "html_h2") == mine);
    gint weight = 0, margin = 0;
    g_object_get(mine, "weight", &weight, NULL);
    g_assert_cmpint(weight, ==, 300);
    g_object_get(tag(buf, "html_li_ol_d2"), "left-margin", &margin, NULL);
    g_assert_cmpint(margin, ==, 5);
    GtkTextTag* code = tag(buf, "html_code");
    gint size = gtk_text_tag_table_get_size(gtk_text_buffer_get_tag_table(buf));
    ensure_html_tags(buf);
    g_assert_true(tag(buf, "html_code") == code);
    g_assert_cmpint(gtk_text_tag_table_get_size(gtk_text_buffer_get_tag_table(buf)), ==, size);
    g_object_unref(buf);
}

static void test_roles(void) {
    if (no_display()) return;
    palette_reset();
    GtkTextBuffer* buf = gtk_text_buffer_new(NULL);
    ensure_html_tags(buf);
    g_assert_true(palette_set(PAL_LINK, "#123456"));
    text_tags_refresh_all();
    gchar* c = fg(tag(buf, "html_link"));
    g_assert_cmpstr(c, ==, "rgb(18,52,86)");
    g_free(c);
    palette_reset();
    text_tags_refresh_all();
    c = fg(tag(buf, "html_link"));
    g_assert_cmpstr(c, !=, "rgb(18,52,86)");
    g_free(c);
    g_object_unref(buf);
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_add_func("/html_tags/tags", test_tags);
    g_test_add_func("/html_tags/kept", test_kept);
    g_test_add_func("/html_tags/roles", test_roles);
    return g_test_run();
}
