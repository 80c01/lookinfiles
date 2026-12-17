/* Unit tests of icons (rust/lookin/src/theme/icons.rs): the bundled icon
 * first (with the icon set's names before it), fallbacks ending with a
 * GTK built-in, a button's content kept in place when it has the same
 * shape, the file-type colour class replaced, glyphs (known, bundled
 * Adwaita names in grey, unknown), the 16 px paintables and the icons put
 * in a text buffer with a tag. Needs a display: skipped without one. */
#include "theme/icons.h"
#include "display_test.h"

/* The icon names of image */
static gchar* names(GtkWidget* image) {
    GIcon* icon = gtk_image_get_gicon(GTK_IMAGE(image));
    return icon != NULL ? g_icon_to_string(icon) : g_strdup("");
}

/* The names asked for, in order (GThemedIcon adds the plain names of the
 * symbolic ones after them) */
#define assert_names(image, expected)                                \
    do {                                                             \
        gchar* got_ = names(image);                                  \
        if (!g_str_has_prefix(got_, expected)) g_assert_cmpstr(got_, ==, expected); \
        g_free(got_);                                                \
    } while (0)

static void test_images(void) {
    if (no_display()) return;
    GtkWidget* image = g_object_ref_sink(icon_image_new("list-add"));
    assert_names(image, ". GThemedIcon lookin-set-list-add-symbolic lookin-set-list-add lookin-list-add-symbolic");
    g_object_unref(image);
    /* Not bundled: the theme's name, then the fallbacks */
    image = g_object_ref_sink(icon_image_new("swap-horizontal"));
    gchar* got = names(image);
    if (!g_str_has_prefix(got, ". GThemedIcon lookin-") &&
        !g_str_has_prefix(got, ". GThemedIcon swap-horizontal-symbolic object-flip-horizontal-symbolic view-dual-symbolic")) {
        g_assert_cmpstr(got, ==, "the fallbacks");
    }
    g_free(got);
    g_object_unref(image);
    GtkWidget* label = g_object_ref_sink(icon_label_new("folder", NULL));
    g_assert_true(GTK_IS_IMAGE(gtk_widget_get_first_child(label)));
    g_assert_null(gtk_widget_get_next_sibling(gtk_widget_get_first_child(label)));
    g_object_unref(label);
    label = g_object_ref_sink(icon_label_new("folder", "Files"));
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(gtk_widget_get_last_child(label))), ==, "Files");
    g_object_unref(label);
}

static void test_button(void) {
    if (no_display()) return;
    GtkWidget* button = g_object_ref_sink(icon_button_new("list-add", "Add"));
    g_assert_false(gtk_widget_get_focusable(button));
    g_assert_false(gtk_button_get_has_frame(GTK_BUTTON(button)));
    g_assert_cmpstr(gtk_widget_get_tooltip_text(button), ==, "Add");
    /* Same shape: the child kept, its icon changed */
    GtkWidget* child = gtk_button_get_child(GTK_BUTTON(button));
    icon_button_set_content(button, "edit-delete", NULL);
    g_assert_true(gtk_button_get_child(GTK_BUTTON(button)) == child);
    assert_names(child, ". GThemedIcon lookin-set-edit-delete-symbolic lookin-set-edit-delete lookin-edit-delete-symbolic");
    /* Another shape: a new child with a label, then kept with its text */
    icon_button_set_content(button, "folder", "Open");
    child = gtk_button_get_child(GTK_BUTTON(button));
    g_assert_true(GTK_IS_BOX(child));
    icon_button_set_content(button, "list-add", "Close");
    g_assert_true(gtk_button_get_child(GTK_BUTTON(button)) == child);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(gtk_widget_get_last_child(child))), ==, "Close");
    g_object_unref(button);
}

static void test_file_types(void) {
    if (no_display()) return;
    GtkWidget* image = g_object_ref_sink(file_type_image_new());
    g_assert_true(gtk_widget_has_css_class(image, "file-type-icon"));
    file_type_image_set(image, "main.c", FALSE);
    assert_names(image, ". GThemedIcon lookin-set-ft-c-symbolic lookin-set-ft-c lookin-ft-c-symbolic");
    g_assert_true(gtk_widget_has_css_class(image, "ft-blue"));
    /* The colour class replaced */
    glyph_image_set(image, "remote-connected");
    g_assert_false(gtk_widget_has_css_class(image, "ft-blue"));
    g_assert_true(gtk_widget_has_css_class(image, "ft-green"));
    file_type_image_set(image, "README.md", FALSE);
    g_assert_false(gtk_widget_has_css_class(image, "ft-green"));
    g_assert_cmpstr(g_object_get_data(G_OBJECT(image), "ft-class"), !=, NULL);
    g_assert_true(gtk_widget_has_css_class(image, g_object_get_data(G_OBJECT(image), "ft-class")));
    g_object_unref(image);
    GtkWidget* label = g_object_ref_sink(file_type_label_new("x.py", "x.py"));
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(gtk_widget_get_last_child(label))), ==, "x.py");
    g_object_unref(label);
}

static void test_glyphs(void) {
    if (no_display()) return;
    g_assert_true(glyph_exists("folder"));
    g_assert_true(glyph_exists("starred"));
    g_assert_false(glyph_exists("no-such-glyph"));
    g_assert_false(glyph_exists(""));
    g_assert_false(glyph_exists(NULL));
    g_assert_false(glyph_exists("a/b"));
    GtkWidget* image = g_object_ref_sink(glyph_image_new("remote-connected"));
    g_assert_true(gtk_widget_has_css_class(image, "ft-green"));
    glyph_image_set(image, "starred");
    g_assert_true(gtk_widget_has_css_class(image, "ft-grey_light"));
    g_assert_false(gtk_widget_has_css_class(image, "ft-green"));
    /* Unknown: the last glyph ("unknown", white) */
    glyph_image_set(image, "no-such-glyph");
    g_assert_true(gtk_widget_has_css_class(image, "ft-white"));
    assert_names(image, ". GThemedIcon lookin-set-ft-default-symbolic lookin-set-ft-default lookin-ft-default-symbolic");
    g_object_unref(image);
    GtkWidget* label = g_object_ref_sink(glyph_label_new("home", "Home"));
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(gtk_widget_get_last_child(label))), ==, "Home");
    g_object_unref(label);
}

static void test_paintables(void) {
    if (no_display()) return;
    GdkPaintable* p = glyph_paintable("folder");
    g_assert_cmpint(gdk_paintable_get_intrinsic_width(p), ==, 16);
    g_assert_cmpint(gdk_paintable_get_intrinsic_height(p), ==, 16);
    g_assert_cmpint(gdk_paintable_get_flags(p), ==, GDK_PAINTABLE_STATIC_SIZE | GDK_PAINTABLE_STATIC_CONTENTS);
    /* Drawn: some pixels painted */
    GtkWidget* image = gtk_image_new_from_paintable(p);
    gtk_image_set_pixel_size(GTK_IMAGE(image), 16);
    GtkWidget* win = display_test_window(image);
    cairo_surface_t* drawn = display_test_render(image);
    g_assert_cmpint(display_test_painted(drawn), >, 20);
    cairo_surface_destroy(drawn);
    gtk_window_destroy(GTK_WINDOW(win));
    g_object_unref(p);
    /* In a text buffer, then a space, both with the tag */
    GtkTextBuffer* buffer = gtk_text_buffer_new(NULL);
    gtk_text_buffer_create_tag(buffer, "t", "pixels-above-lines", 3, NULL);
    gtk_text_buffer_set_text(buffer, "ab", -1);
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_offset(buffer, &it, 1);
    text_insert_file_icon(buffer, &it, "a.c", FALSE, "t");
    g_assert_cmpint(gtk_text_iter_get_offset(&it), ==, 3);
    text_insert_glyph(buffer, &it, "folder", NULL);
    g_assert_cmpint(gtk_text_buffer_get_char_count(buffer), ==, 6);
    GtkTextTag* tag = gtk_text_tag_table_lookup(gtk_text_buffer_get_tag_table(buffer), "t");
    for (gint i = 0; i < 6; i++) {
        gtk_text_buffer_get_iter_at_offset(buffer, &it, i);
        g_assert_cmpint(gtk_text_iter_get_paintable(&it) != NULL, ==, i == 1 || i == 3);
        g_assert_cmpint(gtk_text_iter_has_tag(&it, tag), ==, i == 1 || i == 2);
    }
    g_object_unref(buffer);
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/icons/images", test_images);
    g_test_add_func("/icons/button", test_button);
    g_test_add_func("/icons/file_types", test_file_types);
    g_test_add_func("/icons/glyphs", test_glyphs);
    g_test_add_func("/icons/paintables", test_paintables);
    return g_test_run();
}
