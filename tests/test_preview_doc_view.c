/* Unit tests of preview_doc_view (rust/lookin/src/preview/preview_doc_view.rs):
 * a styled document shown in a text view (its tags, the view's wrapping and
 * font), argument spans (font, family, scale bounds, colours made readable,
 * highlights, paragraphs; malformed ones ignored), images (decoded and
 * scaled to the view, pixels, undecodable ones left as their placeholder),
 * the cursor at the top or the end, the top of slides kept across a new
 * drawing, insert at the end of a buffer, HTML and Markdown sources handed
 * to their renderers. Needs a display: skipped without one. */
#include "preview/preview_doc_view.h"
#include "theme/palette.h"
#include "display_test.h"

#include <string.h>

typedef struct {
    GtkWidget* win;
    GtkWidget* sw;
    GtkWidget* view;
    GtkTextBuffer* buffer;
} Fixture;

static void spin_frames(GtkWidget* w) {
    for (gint i = 0; i < 20; i++) {
        while (g_main_context_iteration(NULL, FALSE)) {
        }
        if (gtk_widget_get_width(w) > 0) break;
        g_usleep(5000);
    }
}

static void setup(Fixture* f, gint width) {
    f->win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(f->win), width, 300);
    f->view = gtk_text_view_new();
    f->sw = gtk_scrolled_window_new();
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(f->sw), f->view);
    gtk_window_set_child(GTK_WINDOW(f->win), f->sw);
    gtk_text_view_set_left_margin(GTK_TEXT_VIEW(f->view), 0);
    gtk_text_view_set_right_margin(GTK_TEXT_VIEW(f->view), 0);
    gtk_window_present(GTK_WINDOW(f->win));
    f->buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(f->view));
    gint64 cap = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    while (gtk_widget_get_width(f->view) < width - 50 && g_get_monotonic_time() < cap) {
        g_main_context_iteration(NULL, FALSE);
        g_usleep(1000);
    }
}

static void teardown(Fixture* f) {
    gtk_window_destroy(GTK_WINDOW(f->win));
}

static gboolean has_tag(Fixture* f, gint offset, const gchar* name) {
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_offset(f->buffer, &it, offset);
    GtkTextTag* tag = gtk_text_tag_table_lookup(gtk_text_buffer_get_tag_table(f->buffer), name);
    return tag != NULL && gtk_text_iter_has_tag(&it, tag);
}

/* The tag named prefix:arg:<background> on offset, or NULL */
static GtkTextTag* arg_tag_at(Fixture* f, gint offset, const gchar* prefix) {
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_offset(f->buffer, &it, offset);
    GSList* tags = gtk_text_iter_get_tags(&it);
    GtkTextTag* found = NULL;
    for (GSList* l = tags; l != NULL; l = l->next) {
        gchar* name = NULL;
        g_object_get(l->data, "name", &name, NULL);
        if (name != NULL && g_str_has_prefix(name, prefix)) found = l->data;
        g_free(name);
    }
    g_slist_free(tags);
    return found;
}

static gint cursor(Fixture* f) {
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_mark(f->buffer, &it, gtk_text_buffer_get_insert(f->buffer));
    return gtk_text_iter_get_offset(&it);
}

static gchar* text(Fixture* f) {
    GtkTextIter a, b;
    gtk_text_buffer_get_bounds(f->buffer, &a, &b);
    return gtk_text_buffer_get_text(f->buffer, &a, &b, TRUE);
}

static GBytes* png_bytes(gint w, gint h) {
    GdkPixbuf* pix = gdk_pixbuf_new(GDK_COLORSPACE_RGB, TRUE, 8, w, h);
    gdk_pixbuf_fill(pix, 0x336699ff);
    gchar* buf = NULL;
    gsize len = 0;
    g_assert_true(gdk_pixbuf_save_to_buffer(pix, &buf, &len, "png", NULL, NULL));
    g_object_unref(pix);
    return g_bytes_new_take(buf, len);
}

/* Width of the paintable at offset, or -1 */
static gint paintable_width(Fixture* f, gint offset) {
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_offset(f->buffer, &it, offset);
    GdkPaintable* p = gtk_text_iter_get_paintable(&it);
    return p != NULL ? gdk_paintable_get_intrinsic_width(p) : -1;
}

static void test_styles(void) {
    if (no_display()) return;
    Fixture f;
    setup(&f, 600);
    PreviewDoc* doc = preview_doc_new();
    preview_doc_append(doc, PREVIEW_STYLE_TITLE, "Title");      /* 0..5 */
    preview_doc_append(doc, PREVIEW_STYLE_PLAIN, " ");
    preview_doc_append(doc, PREVIEW_STYLE_CODE, "code");        /* 6..10 */
    preview_doc_append(doc, PREVIEW_STYLE_OUTLINE6, "h6");      /* 10..12 */
    preview_doc_append(doc, PREVIEW_STYLE_TABLE, "grid");       /* 12..16 */
    preview_doc_append(doc, PREVIEW_STYLE_SUBSCRIPT, "2");      /* 16 */
    preview_doc_append(doc, PREVIEW_STYLE_PLAIN, " after");
    doc->monospace = FALSE;
    doc->wrap = TRUE;
    preview_doc_show(GTK_TEXT_VIEW(f.view), doc, "/a.doc", "a.doc", 10);
    gchar* t = text(&f);
    g_assert_cmpstr(t, ==, "Title codeh6grid2 after");
    g_free(t);
    g_assert_true(has_tag(&f, 0, "pd_title"));
    g_assert_false(has_tag(&f, 5, "pd_title"));
    g_assert_true(has_tag(&f, 6, "pd_code"));
    g_assert_true(has_tag(&f, 10, "pd_outline_h6"));
    g_assert_true(has_tag(&f, 12, "pd_table"));
    g_assert_true(has_tag(&f, 16, "pd_sub"));
    g_assert_false(has_tag(&f, 17, "pd_sub"));
    /* Their looks */
    GtkTextTagTable* table = gtk_text_buffer_get_tag_table(f.buffer);
    gint weight = 0, wrap = -1, rise = 0;
    gdouble scale = 0;
    g_object_get(gtk_text_tag_table_lookup(table, "pd_title"), "weight", &weight, "scale", &scale, NULL);
    g_assert_cmpint(weight, ==, 700);
    g_assert_cmpfloat(scale, ==, 1.2);
    g_object_get(gtk_text_tag_table_lookup(table, "pd_table"), "wrap-mode", &wrap, NULL);
    g_assert_cmpint(wrap, ==, GTK_WRAP_NONE);
    g_object_get(gtk_text_tag_table_lookup(table, "pd_sub"), "rise", &rise, "scale", &scale, NULL);
    g_assert_cmpint(rise, ==, -2 * PANGO_SCALE);
    g_assert_cmpfloat(scale, ==, 0.75);
    gint left = 0;
    g_object_get(gtk_text_tag_table_lookup(table, "pd_indent2"), "left-margin", &left, NULL);
    g_assert_cmpint(left, ==, 10 + 112);
    gboolean fam_set = FALSE;
    g_object_get(gtk_text_tag_table_lookup(table, "pd_outline_h6"), "family-set", &fam_set, "weight-set", &fam_set,
                 NULL);
    g_assert_false(fam_set);
    g_assert_cmpint(gtk_text_view_get_wrap_mode(GTK_TEXT_VIEW(f.view)), ==, GTK_WRAP_WORD_CHAR);
    g_assert_false(gtk_text_view_get_monospace(GTK_TEXT_VIEW(f.view)));
    /* The preview's padding, the scroll bar cleared */
    g_assert_cmpint(gtk_text_view_get_left_margin(GTK_TEXT_VIEW(f.view)), ==, 10);
    g_assert_cmpint(gtk_text_view_get_right_margin(GTK_TEXT_VIEW(f.view)), ==, 10 + 14);
    g_assert_cmpint(cursor(&f), ==, 0);
    g_object_get(gtk_text_tag_table_lookup(table, "pd_h1"), "pixels-above-lines", &left, NULL);
    g_assert_cmpint(left, ==, 8);
    preview_doc_free(doc);

    /* No wrapping, monospace; the end in view */
    doc = preview_doc_new();
    preview_doc_append(doc, PREVIEW_STYLE_PLAIN, "one\ntwo\n");
    doc->wrap = FALSE;
    doc->monospace = TRUE;
    doc->scroll_to_end = TRUE;
    preview_doc_show(GTK_TEXT_VIEW(f.view), doc, NULL, NULL, 0);
    g_assert_cmpint(gtk_text_view_get_wrap_mode(GTK_TEXT_VIEW(f.view)), ==, GTK_WRAP_NONE);
    g_assert_true(gtk_text_view_get_monospace(GTK_TEXT_VIEW(f.view)));
    g_assert_cmpint(cursor(&f), ==, 8);
    g_assert_null(g_object_get_data(G_OBJECT(f.buffer), "minimap_paged"));
    preview_doc_free(doc);
    teardown(&f);
}

static void test_args(void) {
    if (no_display()) return;
    Fixture f;
    setup(&f, 600);
    PreviewDoc* doc = preview_doc_new();
    preview_doc_append(doc, PREVIEW_STYLE_PLAIN, "abcdefghijklmnop");
    preview_doc_add_arg_span(doc, 0, 1, PREVIEW_STYLE_FONT, "Serif Bold 9");
    preview_doc_add_arg_span(doc, 1, 2, PREVIEW_STYLE_FAMILY, "@font_code");
    preview_doc_add_arg_span(doc, 2, 3, PREVIEW_STYLE_SCALE, "1.5");
    preview_doc_add_arg_span(doc, 3, 4, PREVIEW_STYLE_SCALE, "0.2");  /* out of range */
    preview_doc_add_arg_span(doc, 4, 5, PREVIEW_STYLE_SCALE, "10");   /* out of range */
    preview_doc_add_arg_span(doc, 5, 6, PREVIEW_STYLE_COLOR, "#000080");
    preview_doc_add_arg_span(doc, 6, 7, PREVIEW_STYLE_COLOR, "#zz");  /* malformed */
    preview_doc_add_arg_span(doc, 7, 8, PREVIEW_STYLE_HIGHLIGHT, "#ffff00");
    PreviewParagraph para = { 2, 10, -5, 7, 3, -1 };
    preview_doc_add_paragraph_span(doc, 8, 9, &para);
    preview_doc_add_arg_span(doc, 9, 10, PREVIEW_STYLE_PARAGRAPH, "9 0 0 0 0 0"); /* malformed */
    preview_doc_add_arg_span(doc, 10, 11, PREVIEW_STYLE_BOLD, "1 20 10 5 2 2"); /* takes no argument */
    preview_doc_add_arg_span(doc, 11, 12, PREVIEW_STYLE_SCALE, "0.21");
    preview_doc_add_arg_span(doc, 12, 13, PREVIEW_STYLE_SCALE, "9.99");
    preview_doc_show(GTK_TEXT_VIEW(f.view), doc, NULL, NULL, 0);
    gchar* font = NULL;
    g_object_get(arg_tag_at(&f, 0, "pd_font:Serif Bold 9:"), "font", &font, NULL);
    g_assert_cmpstr(font, ==, "Serif Bold 9");
    g_free(font);
    /* A document's family is its own (no palette role) */
    gchar* family = NULL;
    g_object_get(arg_tag_at(&f, 1, "pd_family:"), "family", &family, NULL);
    g_assert_cmpstr(family, ==, "@font_code");
    g_free(family);
    gdouble scale = 0;
    g_object_get(arg_tag_at(&f, 2, "pd_scale:1.5:"), "scale", &scale, NULL);
    g_assert_cmpfloat(scale, ==, 1.5);
    g_assert_null(arg_tag_at(&f, 3, "pd_scale"));
    g_assert_null(arg_tag_at(&f, 4, "pd_scale"));
    g_assert_nonnull(arg_tag_at(&f, 11, "pd_scale:0.21"));
    g_assert_nonnull(arg_tag_at(&f, 12, "pd_scale:9.99"));
    /* Navy made readable on the dark view: still blue, lighter */
    GdkRGBA* rgba = NULL;
    gchar* color_name = g_strconcat("pd_color:#000080:", palette_color(PAL_BG_VIEW), NULL);
    GtkTextTag* color_tag = arg_tag_at(&f, 5, "pd_color:#000080:");
    gchar* got_name = NULL;
    g_object_get(color_tag, "name", &got_name, "foreground-rgba", &rgba, NULL);
    /* Named with the background it was made readable on */
    g_assert_cmpstr(got_name, ==, color_name);
    g_free(got_name);
    g_free(color_name);
    g_assert_nonnull(rgba);
    g_assert_cmpfloat(rgba->blue, >, rgba->red);
    g_assert_cmpfloat(rgba->blue, >, 128 / 255.0 + 0.01);
    gdk_rgba_free(rgba);
    g_assert_null(arg_tag_at(&f, 6, "pd_color"));
    /* Yellow highlight: the dark background colour stands out on it */
    GdkRGBA *back = NULL, *fore = NULL;
    g_object_get(arg_tag_at(&f, 7, "pd_highlight:#ffff00:"), "background-rgba", &back, "foreground-rgba", &fore, NULL);
    g_assert_cmpfloat(back->red, ==, 1.0);
    g_assert_cmpfloat(back->blue, ==, 0.0);
    g_assert_cmpfloat(fore->red, <, 0.5);
    gdk_rgba_free(back);
    gdk_rgba_free(fore);
    gint justify = -1, l = 0, r = 0, indent = 0, above = 0, below = -1;
    g_object_get(arg_tag_at(&f, 8, "pd_para:"), "justification", &justify, "left-margin", &l, "right-margin", &r,
                 "indent", &indent, "pixels-above-lines", &above, "pixels-below-lines", &below, NULL);
    g_assert_cmpint(justify, ==, GTK_JUSTIFY_RIGHT);
    g_assert_cmpint(l, ==, 10 + 10);
    g_assert_cmpint(r, ==, 10 + 14);
    g_assert_cmpint(indent, ==, 7);
    g_assert_cmpint(above, ==, 3);
    g_assert_cmpint(below, ==, 0);
    g_assert_null(arg_tag_at(&f, 9, "pd_para"));
    g_assert_null(arg_tag_at(&f, 10, "pd_"));
    /* Shown again: the same tags (looked up, not made twice) */
    gint before = gtk_text_tag_table_get_size(gtk_text_buffer_get_tag_table(f.buffer));
    preview_doc_show(GTK_TEXT_VIEW(f.view), doc, NULL, NULL, 0);
    g_assert_cmpint(gtk_text_tag_table_get_size(gtk_text_buffer_get_tag_table(f.buffer)), ==, before);
    preview_doc_free(doc);
    teardown(&f);
}

static void test_images(void) {
    if (no_display()) return;
    Fixture f;
    setup(&f, 600);
    /* 600 - 2 * 10 - 14 = 566 available */
    gint avail = gtk_widget_get_width(f.view) - 2 * 10 - 14;
    g_assert_cmpint(avail, >=, 160);
    PreviewDoc* doc = preview_doc_new();
    GBytes* big = png_bytes(2000, 10);
    GBytes* small = png_bytes(40, 10);
    preview_doc_append(doc, PREVIEW_STYLE_PLAIN, "a");
    preview_doc_add_image(doc, big, 0);       /* 1: the view's width */
    preview_doc_add_image(doc, big, 100);     /* 2: its own limit */
    preview_doc_add_image(doc, small, 0);     /* 3: as it is */
    GBytes* junk = g_bytes_new_static("junk", 4);
    preview_doc_add_image(doc, junk, 0);      /* 4: left as its placeholder */
    gint pw = 1000, ph = 4, stride = pw * 4;
    guchar* px = g_malloc0((gsize)stride * ph);
    GBytes* pixels = g_bytes_new_take(px, (gsize)stride * ph);
    preview_doc_add_pixels(doc, pixels, pw, ph, stride, 0);  /* 5: scaled to the view */
    preview_doc_add_pixels(doc, pixels, 50, ph, stride, 0);  /* 6: narrower: as it is */
    preview_doc_add_image(doc, big, 1500);    /* 7: its own limit wider than the view's */
    preview_doc_append(doc, PREVIEW_STYLE_PLAIN, "z");
    preview_doc_add_span(doc, 8, 9, PREVIEW_STYLE_BOLD);
    preview_doc_add_span(doc, 0, 1, PREVIEW_STYLE_ITALIC);
    doc->image_zoom = 0.5;
    preview_doc_show(GTK_TEXT_VIEW(f.view), doc, NULL, NULL, 0);
    gint zoomed = (gint)(avail * 0.5);
    g_assert_cmpint(paintable_width(&f, 1), ==, zoomed);
    g_assert_cmpint(paintable_width(&f, 2), ==, 100);
    g_assert_cmpint(paintable_width(&f, 3), ==, 40);
    g_assert_cmpint(paintable_width(&f, 4), ==, -1);
    g_assert_cmpint(paintable_width(&f, 5), ==, zoomed);
    g_assert_cmpint(paintable_width(&f, 6), ==, 50);
    g_assert_cmpint(paintable_width(&f, 7), ==, zoomed);
    g_assert_cmpint(gtk_text_buffer_get_char_count(f.buffer), ==, 9);
    g_assert_true(has_tag(&f, 8, "pd_bold"));
    /* Inserted at the end of a buffer: no limit but their own */
    gtk_text_buffer_set_text(f.buffer, "xy", -1);
    preview_doc_insert(f.buffer, doc);
    g_assert_cmpint(paintable_width(&f, 3), ==, 2000);
    g_assert_cmpint(paintable_width(&f, 4), ==, 100);
    g_assert_cmpint(paintable_width(&f, 7), ==, 1000);
    g_assert_cmpint(paintable_width(&f, 9), ==, 1500);
    /* Its spans moved with it */
    g_assert_true(has_tag(&f, 10, "pd_bold"));
    g_assert_false(has_tag(&f, 8, "pd_bold"));
    g_assert_true(has_tag(&f, 2, "pd_italic"));
    g_assert_false(has_tag(&f, 1, "pd_italic"));
    g_assert_false(has_tag(&f, 3, "pd_italic"));
    preview_doc_free(doc);
    g_bytes_unref(big);
    g_bytes_unref(small);
    g_bytes_unref(junk);
    g_bytes_unref(pixels);
    teardown(&f);

    /* 160 px available or more: scaled to the view */
    setup(&f, 300);
    avail = gtk_widget_get_width(f.view) - 2 * 10 - 14;
    g_assert_cmpint(avail, >=, 160);
    g_assert_cmpint(avail, <, 400);
    doc = preview_doc_new();
    big = png_bytes(1000, 10);
    preview_doc_add_image(doc, big, 0);
    preview_doc_show(GTK_TEXT_VIEW(f.view), doc, NULL, NULL, 0);
    g_assert_cmpint(paintable_width(&f, 0), ==, avail);
    preview_doc_free(doc);
    g_bytes_unref(big);
    teardown(&f);

    /* A narrow view: images at their own sizes */
    setup(&f, 150);
    doc = preview_doc_new();
    big = png_bytes(300, 10);
    preview_doc_add_image(doc, big, 0);
    preview_doc_show(GTK_TEXT_VIEW(f.view), doc, NULL, NULL, 0);
    g_assert_cmpint(paintable_width(&f, 0), ==, 300);
    preview_doc_free(doc);
    g_bytes_unref(big);
    teardown(&f);
}

static void test_kept_top(void) {
    if (no_display()) return;
    Fixture f;
    setup(&f, 400);
    PreviewDoc* doc = preview_doc_new();
    for (gint i = 0; i < 300; i++) preview_doc_appendf(doc, PREVIEW_STYLE_PLAIN, "slide line %d\n", i);
    doc->paged = TRUE;
    preview_doc_show(GTK_TEXT_VIEW(f.view), doc, "/s.pptx", NULL, 0);
    g_assert_nonnull(g_object_get_data(G_OBJECT(f.buffer), "minimap_paged"));
    /* Scrolled down: the line at the top kept */
    GtkAdjustment* v = gtk_scrolled_window_get_vadjustment(GTK_SCROLLED_WINDOW(f.sw));
    gint64 cap = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    while (gtk_adjustment_get_upper(v) < 2000 && g_get_monotonic_time() < cap) g_main_context_iteration(NULL, FALSE);
    gtk_adjustment_set_value(v, gtk_adjustment_get_upper(v) / 2);
    spin_frames(f.view);
    GdkRectangle rect;
    gtk_text_view_get_visible_rect(GTK_TEXT_VIEW(f.view), &rect);
    GtkTextIter top;
    gtk_text_view_get_iter_at_location(GTK_TEXT_VIEW(f.view), &top, rect.x, rect.y);
    gint kept = gtk_text_iter_get_offset(&top);
    g_assert_cmpint(kept, >, 0);
    preview_doc_keep_top(GTK_TEXT_VIEW(f.view), "/s.pptx");
    g_assert_cmpstr(g_object_get_data(G_OBJECT(f.buffer), "kept_top_path"), ==, "/s.pptx");
    g_assert_cmpint(GPOINTER_TO_INT(g_object_get_data(G_OBJECT(f.buffer), "kept_top")), ==, kept);
    /* Another path: forgotten, the cursor at the top */
    preview_doc_show(GTK_TEXT_VIEW(f.view), doc, "/other.pptx", NULL, 0);
    g_assert_null(g_object_get_data(G_OBJECT(f.buffer), "kept_top_path"));
    g_assert_cmpint(cursor(&f), ==, 0);
    /* The same path: the cursor at the kept line */
    preview_doc_keep_top(GTK_TEXT_VIEW(f.view), "/s.pptx");
    g_object_set_data(G_OBJECT(f.buffer), "kept_top", GINT_TO_POINTER(kept));
    preview_doc_show(GTK_TEXT_VIEW(f.view), doc, "/s.pptx", NULL, 0);
    g_assert_cmpint(cursor(&f), ==, kept);
    g_assert_null(g_object_get_data(G_OBJECT(f.buffer), "kept_top_path"));
    /* Not paged: forgotten */
    preview_doc_keep_top(GTK_TEXT_VIEW(f.view), "/s.pptx");
    g_object_set_data(G_OBJECT(f.buffer), "kept_top", GINT_TO_POINTER(kept));
    doc->paged = FALSE;
    preview_doc_show(GTK_TEXT_VIEW(f.view), doc, "/s.pptx", NULL, 0);
    g_assert_cmpint(cursor(&f), ==, 0);
    g_assert_null(g_object_get_data(G_OBJECT(f.buffer), "minimap_paged"));
    preview_doc_free(doc);
    teardown(&f);
}

static void test_sources(void) {
    if (no_display()) return;
    Fixture f;
    setup(&f, 400);
    gtk_text_view_set_monospace(GTK_TEXT_VIEW(f.view), TRUE);
    PreviewDoc* doc = preview_doc_new_source(PREVIEW_DOC_HTML, g_strdup("<h1>Big</h1><p>text</p>"));
    preview_doc_show(GTK_TEXT_VIEW(f.view), doc, NULL, "x.html", 10);
    gchar* t = text(&f);
    g_assert_nonnull(strstr(t, "Big"));
    g_assert_null(strstr(t, "<h1>"));
    g_free(t);
    g_assert_false(gtk_text_view_get_monospace(GTK_TEXT_VIEW(f.view)));
    g_assert_cmpint(gtk_text_view_get_wrap_mode(GTK_TEXT_VIEW(f.view)), ==, GTK_WRAP_WORD_CHAR);
    g_assert_nonnull(gtk_text_tag_table_lookup(gtk_text_buffer_get_tag_table(f.buffer), "html_h1"));
    preview_doc_free(doc);
    doc = preview_doc_new_source(PREVIEW_DOC_MARKDOWN, g_strdup("# Head\n\n*em*\n"));
    preview_doc_show(GTK_TEXT_VIEW(f.view), doc, NULL, "x.md", 10);
    t = text(&f);
    g_assert_nonnull(strstr(t, "Head"));
    g_assert_null(strstr(t, "# Head"));
    g_free(t);
    g_assert_cmpint(gtk_text_view_get_wrap_mode(GTK_TEXT_VIEW(f.view)), ==, GTK_WRAP_WORD_CHAR);
    preview_doc_free(doc);
    teardown(&f);
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/preview_doc_view/styles", test_styles);
    g_test_add_func("/preview_doc_view/args", test_args);
    g_test_add_func("/preview_doc_view/images", test_images);
    g_test_add_func("/preview_doc_view/kept_top", test_kept_top);
    g_test_add_func("/preview_doc_view/sources", test_sources);
    return g_test_run();
}
