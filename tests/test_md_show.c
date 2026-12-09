/* Unit tests of md_show (rust/lookin/src/markup/md_show.rs): an MdOut shown
 * in a text buffer: its text, its tags by name (unknown names skipped), its
 * links (the old ones forgotten), pictures, glyphs and formulas as
 * paintables in place of their characters (a formula lowered by a rise
 * tag), a table as a grid with a view and nothing without, code coloured
 * like the editor (md_hl_* tags). Needs a display: skipped without one. */
#include "markup/md_show.h"
#include "markup/md_out.h"
#include "markup/markdown.h"
#include "markup/markdown_link.h"
#include "theme/text_style.h"
#include "display_test.h"

#include <stdlib.h>
#include <string.h>

static void on_link(GtkTextView* view, const gchar* url, gpointer data) {
    (void)view;
    (void)url;
    (void)data;
}

static gboolean has_tag_at(GtkTextBuffer* buffer, gint offset, const gchar* name) {
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_offset(buffer, &it, offset);
    GtkTextTag* tag = gtk_text_tag_table_lookup(gtk_text_buffer_get_tag_table(buffer), name);
    return tag != NULL && gtk_text_iter_has_tag(&it, tag);
}

static GdkPaintable* paintable_at(GtkTextBuffer* buffer, gint offset) {
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_offset(buffer, &it, offset);
    return gtk_text_iter_get_paintable(&it);
}

static void test_text_tags_links(void) {
    if (no_display()) return;
    GtkTextView* view = GTK_TEXT_VIEW(gtk_text_view_new());
    g_object_ref_sink(view);
    markdown_link_attach(view, on_link, NULL);
    GtkTextBuffer* buffer = gtk_text_view_get_buffer(view);
    ensure_markdown_tags(buffer);
    gtk_text_buffer_set_text(buffer, "old text", -1);
    GtkTextIter a, b;
    gtk_text_buffer_get_bounds(buffer, &a, &b);
    markdown_link_add(buffer, &a, &b, "old.md");

    MdOut* md = md_out_new();
    md_out_append_tagged(md, "Bold", "md_bold");
    md_out_append(md, " and ", -1);
    gint start = md_out_offset(md);
    md_out_append(md, "link", -1);
    md_out_link_from(md, start, "http://x.org");
    md_out_append_tagged(md, " odd", "no_such_tag");
    md_out_show(buffer, view, md);
    md_out_free(md);

    gtk_text_buffer_get_bounds(buffer, &a, &b);
    gchar* text = gtk_text_buffer_get_text(buffer, &a, &b, TRUE);
    g_assert_cmpstr(text, ==, "Bold and link odd");
    g_free(text);
    g_assert_true(has_tag_at(buffer, 0, "md_bold"));
    g_assert_true(has_tag_at(buffer, 3, "md_bold"));
    g_assert_false(has_tag_at(buffer, 4, "md_bold"));
    g_assert_false(has_tag_at(buffer, 14, "md_bold"));
    g_assert_null(gtk_text_tag_table_lookup(gtk_text_buffer_get_tag_table(buffer), "no_such_tag"));
    g_assert_cmpuint(markdown_link_count(buffer), ==, 1);
    g_assert_cmpstr(markdown_link_get(buffer, 0, &a, &b), ==, "http://x.org");
    g_assert_cmpint(gtk_text_iter_get_offset(&a), ==, 9);
    g_assert_cmpint(gtk_text_iter_get_offset(&b), ==, 13);
    g_object_unref(view);
}

static void test_objects(void) {
    if (no_display()) return;
    GtkTextBuffer* buffer = gtk_text_buffer_new(NULL);
    ensure_markdown_tags(buffer);
    MdOut* md = md_out_new();
    md_out_append(md, "a", -1);
    GdkPixbuf* pix = gdk_pixbuf_new(GDK_COLORSPACE_RGB, FALSE, 8, 30, 20);
    md_out_add_image(md, G_OBJECT(pix));
    g_object_unref(pix);
    md_out_add_glyph(md, "note", NULL);
    md_out_add_math(md, "a_{i_j}", FALSE);
    GPtrArray* rows = g_ptr_array_new_with_free_func((GDestroyNotify)g_ptr_array_unref);
    GPtrArray* cells = g_ptr_array_new_with_free_func(g_free);
    g_ptr_array_add(cells, g_strdup("x"));
    g_ptr_array_add(rows, cells);
    md_out_add_table(md, rows, g_ptr_array_new_with_free_func(g_free), 1);
    md_out_append(md, "z", -1);
    md_out_show(buffer, NULL, md);
    md_out_free(md);

    GdkPaintable* p = paintable_at(buffer, 1);
    g_assert_nonnull(p);
    g_assert_cmpint(gdk_paintable_get_intrinsic_width(p), ==, 30);
    g_assert_nonnull(paintable_at(buffer, 2)); /* the glyph, then a space */
    GdkPaintable* math = paintable_at(buffer, 4);
    g_assert_nonnull(math);
    g_assert_cmpstr(G_OBJECT_TYPE_NAME(math), ==, "MathPaintable");
    /* lowered: a rise tag of its descent */
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_offset(buffer, &it, 4);
    GSList* tags = gtk_text_iter_get_tags(&it);
    gint rise = 0;
    for (GSList* l = tags; l != NULL; l = l->next) {
        gchar* name = NULL;
        g_object_get(l->data, "name", &name, NULL);
        if (name != NULL && g_str_has_prefix(name, "md_math_rise_")) {
            g_object_get(l->data, "rise", &rise, NULL);
            g_assert_cmpint(rise, ==, -atoi(name + strlen("md_math_rise_")) * PANGO_SCALE);
        }
        g_free(name);
    }
    g_slist_free(tags);
    g_assert_cmpint(rise, <, 0);
    g_assert_cmpint(rise % PANGO_SCALE, ==, 0);
    /* No view: the table's character goes, nothing in its place */
    GtkTextIter a, b;
    gtk_text_buffer_get_bounds(buffer, &a, &b);
    gchar* text = gtk_text_buffer_get_slice(buffer, &a, &b, FALSE);
    g_assert_true(g_str_has_suffix(text, "\nz"));
    g_assert_cmpint(g_utf8_strlen(text, -1), ==, 7); /* a, image, glyph, space, math, (table gone) \n z */
    g_free(text);
    g_object_unref(buffer);
}

static void test_table_view(void) {
    if (no_display()) return;
    GtkWidget* sw = gtk_scrolled_window_new();
    GtkTextView* view = GTK_TEXT_VIEW(gtk_text_view_new());
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(sw), GTK_WIDGET(view));
    GtkWidget* win = display_test_window(sw);
    GtkTextBuffer* buffer = gtk_text_view_get_buffer(view);
    ensure_markdown_tags(buffer);
    MdOut* md = md_out_new();
    GPtrArray* rows = g_ptr_array_new_with_free_func((GDestroyNotify)g_ptr_array_unref);
    GPtrArray* cells = g_ptr_array_new_with_free_func(g_free);
    g_ptr_array_add(cells, g_strdup("x"));
    g_ptr_array_add(rows, cells);
    md_out_add_table(md, rows, g_ptr_array_new_with_free_func(g_free), 1);
    md_out_show(buffer, view, md);
    md_out_free(md);
    GtkTextIter it;
    gtk_text_buffer_get_start_iter(buffer, &it);
    g_assert_nonnull(gtk_text_iter_get_child_anchor(&it));
    gtk_window_destroy(GTK_WINDOW(win));
}

static void test_code(void) {
#ifdef HAVE_GSV
    if (no_display()) return;
    text_style_refresh_scheme(TRUE);
    GtkTextBuffer* buffer = gtk_text_buffer_new(NULL);
    ensure_markdown_tags(buffer);
    MdOut* md = md_out_new();
    const gchar* code = "int main(void) { return 0; }\n";
    md_out_append(md, "> ", -1);
    gint start = md_out_offset(md);
    md_out_append(md, code, -1);
    md_out_add_code(md, start, code, "C{.line-numbers}");
    md_out_show(buffer, NULL, md);
    md_out_free(md);
    /* "int": a keyword colour */
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_offset(buffer, &it, 2);
    GSList* tags = gtk_text_iter_get_tags(&it);
    gboolean coloured = FALSE;
    for (GSList* l = tags; l != NULL; l = l->next) {
        gchar* name = NULL;
        g_object_get(l->data, "name", &name, NULL);
        coloured |= name != NULL && g_str_has_prefix(name, "md_hl_");
        g_free(name);
    }
    g_slist_free(tags);
    g_assert_true(coloured);
    /* "> " is not code */
    gtk_text_buffer_get_iter_at_offset(buffer, &it, 0);
    tags = gtk_text_iter_get_tags(&it);
    g_assert_null(tags);
    g_object_unref(buffer);
#endif
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_add_func("/md_show/text_tags_links", test_text_tags_links);
    g_test_add_func("/md_show/objects", test_objects);
    g_test_add_func("/md_show/table_view", test_table_view);
    g_test_add_func("/md_show/code", test_code);
    return g_test_run();
}
