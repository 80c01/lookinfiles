/* Unit tests for text_tags (rust/lookin/src/theme/text_tags.rs, its
 * C-variadic wrappers in text_tags.h): text tags whose colours and fonts
 * are palette / font roles, set again after a theme change. Headless. */
#include "theme/text_tags.h"
#include "theme/fonts.h"
#include "theme/palette.h"

static gchar* tag_string(GtkTextTag* tag, const gchar* property) {
    gchar* value = NULL;
    g_object_get(tag, property, &value, NULL);
    return value;
}

static gchar* rgba_hex(const GdkRGBA* c) {
    return g_strdup_printf("#%02x%02x%02x", (guint)(c->red * 255 + 0.5), (guint)(c->green * 255 + 0.5),
                           (guint)(c->blue * 255 + 0.5));
}

static gchar* tag_color(GtkTextTag* tag, const gchar* property) {
    GdkRGBA* c = NULL;
    g_object_get(tag, property, &c, NULL);
    g_assert_nonnull(c);
    gchar* hex = rgba_hex(c);
    gdk_rgba_free(c);
    return hex;
}

static void test_resolve(void) {
    palette_reset();
    fonts_reset();
    g_assert_cmpstr(text_tags_resolve("@accent"), ==, palette_default(PAL_ACCENT));
    g_assert_cmpstr(text_tags_resolve("@font_code"), ==, fonts_family(FONT_CODE));
    g_assert_null(text_tags_resolve("@nope"));
    g_assert_null(text_tags_resolve("#123456"));
    g_assert_null(text_tags_resolve(NULL));
}

static void test_create_and_refresh(void) {
    palette_reset();
    fonts_reset();
    GtkTextBuffer* buf = gtk_text_buffer_new(NULL);
    GtkTextTag* tag = text_tag_create(buf, "t", "foreground", "@accent", "weight", 700, "family", "@font_code",
                                      "underline-rgba", "@error", "paragraph-background", "#102030", NULL);
    gint weight = 0;
    g_object_get(tag, "weight", &weight, NULL);
    g_assert_cmpint(weight, ==, 700);
    gchar* s = tag_color(tag, "foreground-rgba");
    g_assert_cmpstr(s, ==, palette_default(PAL_ACCENT));
    g_free(s);
    s = tag_string(tag, "family");
    g_assert_cmpstr(s, ==, fonts_family(FONT_CODE));
    g_free(s);

    /* Theme change: roles follow, literal values stay */
    palette_set(PAL_ACCENT, "#ff0000");
    palette_set(PAL_ERROR, "#00ff00");
    fonts_set(FONT_CODE, "Hack", 0);
    text_tags_refresh_all();
    s = tag_color(tag, "foreground-rgba");
    g_assert_cmpstr(s, ==, "#ff0000");
    g_free(s);
    s = tag_color(tag, "underline-rgba");
    g_assert_cmpstr(s, ==, "#00ff00");
    g_free(s);
    s = tag_string(tag, "family");
    g_assert_cmpstr(s, ==, "Hack");
    g_free(s);
    s = tag_color(tag, "paragraph-background-rgba");
    g_assert_cmpstr(s, ==, "#102030");
    g_free(s);

    /* ensure: an existing tag is returned as is */
    g_assert_true(text_tag_ensure(buf, "t", "foreground", "@fg", NULL) == tag);
    GtkTextTag* other = text_tag_ensure(buf, "u", "background", "@bg_view", NULL);
    g_assert_true(other != tag);

    /* A finalized tag is forgotten (no crash on refresh) */
    g_object_unref(buf);
    text_tags_refresh_all();
    palette_reset();
    fonts_reset();
}

static void test_bindings(void) {
    palette_reset();
    fonts_reset();
    GtkTextBuffer* buf = gtk_text_buffer_new(NULL);
    /* The same property twice: the last role is the one refreshed */
    GtkTextTag* twice = text_tag_create(buf, NULL, "foreground", "@accent", "foreground", "@error", NULL);
    /* A literal after a role: set now, but the role is still remembered */
    GtkTextTag* literal = text_tag_create(buf, NULL, "background", "@accent", "background", "#010203", NULL);
    gchar* s = tag_color(literal, "background-rgba");
    g_assert_cmpstr(s, ==, "#010203");
    g_free(s);
    palette_set(PAL_ACCENT, "#0000ff");
    palette_set(PAL_ERROR, "#00ff00");
    text_tags_refresh_all();
    s = tag_color(twice, "foreground-rgba");
    g_assert_cmpstr(s, ==, "#00ff00");
    g_free(s);
    s = tag_color(literal, "background-rgba");
    g_assert_cmpstr(s, ==, "#0000ff");
    g_free(s);
    /* A colour that does not parse leaves a GdkRGBA property unset */
    GtkTextTag* bad = text_tag_create(buf, NULL, "underline-rgba", "not a colour", "scale", 2.0, NULL);
    gboolean set = TRUE;
    gdouble scale = 0;
    g_object_get(bad, "underline-rgba-set", &set, "scale", &scale, NULL);
    g_assert_false(set);
    g_assert_cmpfloat(scale, ==, 2.0);
    g_object_unref(buf);
    palette_reset();
}

static void test_unknown_property(void) {
    GtkTextBuffer* buf = gtk_text_buffer_new(NULL);
    /* Warned about; the list ends there */
    g_test_expect_message(NULL, G_LOG_LEVEL_WARNING, "text_tag_create: no property \"nosuch\"");
    GtkTextTag* tag = text_tag_create(buf, "w", "weight", 800, "nosuch", "x", "weight", 300, NULL);
    g_test_assert_expected_messages();
    gint weight = 0;
    g_object_get(tag, "weight", &weight, NULL);
    g_assert_cmpint(weight, ==, 800);
    g_object_unref(buf);
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/text_tags/resolve", test_resolve);
    g_test_add_func("/text_tags/create_and_refresh", test_create_and_refresh);
    g_test_add_func("/text_tags/bindings", test_bindings);
    g_test_add_func("/text_tags/unknown_property", test_unknown_property);
    return g_test_run();
}
