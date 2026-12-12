/* Differential test of preview_doc_view (tools/rust_difftest.sh
 * src/preview/preview_doc_view.c), on the frame of gtk_side.h.
 *
 * Each round a text view in a scrolled window in a window (narrow, wide,
 * not shown at times). Random documents: text of a few words to many lines
 * (Unicode), spans of every style (ranges inside, empty, reversed, past
 * the end), argument spans (fonts, families, scales in and out of range,
 * colours dark and light and malformed, highlights, paragraphs valid and
 * not, a style that takes no argument, a NULL argument), images (PNG bytes,
 * bytes that are no image, pixels wider and narrower than the limits) with
 * their own maximum widths, font files (missing), paged or not, monospace,
 * wrap, scroll to the end, an image zoom; at times HTML or Markdown
 * sources. Steps: preview_doc_show() (paths among two and NULL),
 * preview_doc_keep_top() after scrolling then a show of the same or
 * another path, preview_doc_insert() at the end of the buffer, the view
 * resized. Compared after each step: the buffer's text in runs of tags with
 * its paintables (type, size), the tag table with every property, the
 * cursor, where it is scrolled (top, end, between), the view's wrap mode,
 * margins and CSS classes, the buffer's kept_top / minimap_paged data,
 * messages.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "preview/preview_doc_view.h"
#include "gtk_side.h"
#include "text_dump.h"

void c_preview_doc_show(GtkTextView* view, const PreviewDoc* doc, const gchar* path, const gchar* name, gint64 size);
void c_preview_doc_keep_top(GtkTextView* view, const gchar* path);
void c_preview_doc_insert(GtkTextBuffer* buffer, const PreviewDoc* doc);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static const gchar* const WORDS[] = { "alpha", "été", "数据", "line\n", "\n", "tab\tx", "a longer piece of text ",
                                      "x", "", "\U0001F600" };
static const gchar* const FONTS[] = { "Sans 12", "Serif Bold 9", "monospace", "", "Nonexistent Font 30" };
static const gchar* const FAMILIES[] = { "Liberation Serif", "@font_code", "DejaVu Sans", "" };
static const gchar* const SCALES[] = { "1.5", "0.1", "0.2", "0.21", "9.99", "10", "abc", "2" };
static const gchar* const COLORS[] = { "#000000", "#ffffff", "#ff0000", "#123456", "red", "#12345", "#zzzzzz", "" };
static const gchar* const PARAS[] = { "0 0 0 0 0 0", "1 10 20 -5 4 2", "2 -3 -4 8 -1 -2", "3 100 0 0 10 10",
                                      "4 0 0 0 0 0", "1 2 3", "x", "" };
static const gchar* const PATHS[] = { "/tmp/slides.pptx", "/tmp/doc.docx", NULL };
static const gchar* const HTML[] = { "<h1>Title</h1><p>Some <b>bold</b> text</p>", "<ul><li>one</li><li>two</li></ul>",
                                     "" };
static const gchar* const MD[] = { "# Heading\n\nText with *emphasis* and `code`.\n", "- a\n- b\n\n> quote\n", "" };

typedef struct {
    GtkWidget* win;
    GtkWidget* sw;
    GtkWidget* view;
} World;

static GBytes* png_bytes(gint w, gint h) {
    GdkPixbuf* pix = gdk_pixbuf_new(GDK_COLORSPACE_RGB, TRUE, 8, w, h);
    gdk_pixbuf_fill(pix, 0x336699ff);
    gchar* buf = NULL;
    gsize len = 0;
    gdk_pixbuf_save_to_buffer(pix, &buf, &len, "png", NULL, NULL);
    g_object_unref(pix);
    return g_bytes_new_take(buf, len);
}

static GBytes* pixel_bytes(gint w, gint h, gint stride) {
    guchar* data = g_malloc0((gsize)stride * h);
    for (gint y = 0; y < h; y++)
        for (gint x = 0; x < w; x++) {
            guint32 px = 0xff000000u | (guint32)(x * 255 / MAX(w, 1)) << 16 | (guint32)(y * 255 / MAX(h, 1)) << 8;
            memcpy(data + y * stride + x * 4, &px, 4);
        }
    return g_bytes_new_take(data, (gsize)stride * h);
}

static PreviewDoc* random_doc(void) {
    gint pick = gtk_side_pick(10);
    if (pick == 0) return preview_doc_new_source(PREVIEW_DOC_HTML, g_strdup(GTK_SIDE_SOME(HTML) ?: ""));
    if (pick == 1) return preview_doc_new_source(PREVIEW_DOC_MARKDOWN, g_strdup(GTK_SIDE_SOME(MD) ?: ""));
    PreviewDoc* doc = preview_doc_new();
    gint pieces = gtk_side_pick(4) == 0 ? 200 + gtk_side_pick(200) : gtk_side_pick(30);
    for (gint i = 0; i < pieces; i++) {
        const gchar* w = GTK_SIDE_SOME(WORDS);
        gint what = gtk_side_pick(12);
        if (what == 0) {
            /* An image */
            gint kind = gtk_side_pick(3);
            gint max = gtk_side_pick(3) == 0 ? 0 : 50 + gtk_side_pick(900);
            if (kind == 0) {
                GBytes* b = png_bytes(1 + gtk_side_pick(1200), 1 + gtk_side_pick(300));
                preview_doc_add_image(doc, b, max);
                g_bytes_unref(b);
            } else if (kind == 1) {
                GBytes* b = g_bytes_new_static("not an image", 12);
                preview_doc_add_image(doc, b, max);
                g_bytes_unref(b);
            } else {
                gint pw = 1 + gtk_side_pick(1000), ph = 1 + gtk_side_pick(200);
                gint stride = pw * 4;
                GBytes* b = pixel_bytes(pw, ph, stride);
                preview_doc_add_pixels(doc, b, pw, ph, stride, max);
                g_bytes_unref(b);
            }
        } else if (what < 6) {
            preview_doc_append(doc, (PreviewStyle)gtk_side_pick(PREVIEW_STYLE_COUNT), w ? w : "");
        } else {
            preview_doc_append(doc, PREVIEW_STYLE_PLAIN, w ? w : "");
        }
    }
    gint n = preview_doc_offset(doc);
    gint spans = gtk_side_pick(15);
    for (gint i = 0; i < spans; i++) {
        gint a = gtk_side_pick(n + 3) - 1, b = gtk_side_pick(n + 3) - 1;
        gint kind = gtk_side_pick(8);
        const gchar* arg = NULL;
        PreviewStyle style;
        switch (kind) {
        case 0: style = PREVIEW_STYLE_FONT; arg = GTK_SIDE_SOME(FONTS); break;
        case 1: style = PREVIEW_STYLE_FAMILY; arg = GTK_SIDE_SOME(FAMILIES); break;
        case 2: style = PREVIEW_STYLE_SCALE; arg = GTK_SIDE_SOME(SCALES); break;
        case 3: style = PREVIEW_STYLE_COLOR; arg = GTK_SIDE_SOME(COLORS); break;
        case 4: style = PREVIEW_STYLE_HIGHLIGHT; arg = GTK_SIDE_SOME(COLORS); break;
        case 5: style = PREVIEW_STYLE_PARAGRAPH; arg = GTK_SIDE_SOME(PARAS); break;
        case 6:
            /* Any style, an argument at times (a paragraph's, that a style
             * without argument must not take) */
            style = (PreviewStyle)gtk_side_pick(PREVIEW_STYLE_COUNT);
            arg = gtk_side_pick(3) == 0 ? NULL : gtk_side_pick(2) ? "1.5" : "1 20 10 5 2 2";
            break;
        default: style = (PreviewStyle)(1 + gtk_side_pick(PREVIEW_STYLE_COUNT - 1)); break;
        }
        if (arg != NULL || kind < 6) preview_doc_add_arg_span(doc, a, b, style, arg);
        else preview_doc_add_span(doc, a, b, style);
    }
    if (gtk_side_pick(6) == 0) preview_doc_add_font_file(doc, "/nonexistent/font.ttf");
    doc->paged = gtk_side_pick(2);
    doc->monospace = gtk_side_pick(2);
    doc->wrap = gtk_side_pick(2);
    doc->scroll_to_end = gtk_side_pick(5) == 0;
    static const gdouble ZOOMS[] = { 1.0, 0.5, 2.0, 0.25 };
    doc->image_zoom = ZOOMS[gtk_side_pick(G_N_ELEMENTS(ZOOMS))];
    return doc;
}

/* The loop run until the scroll position and its range stay the same for
 * 150 ms (scrolling to a mark waits for the lines to be measured) */
static void settle_scroll(World* w) {
    GtkAdjustment* v = gtk_scrolled_window_get_vadjustment(GTK_SCROLLED_WINDOW(w->sw));
    gdouble value = -1, upper = -1;
    gint64 since = g_get_monotonic_time();
    gint64 cap = since + 3 * G_USEC_PER_SEC;
    while (g_get_monotonic_time() - since < 150 * 1000 && g_get_monotonic_time() < cap) {
        while (g_main_context_iteration(NULL, FALSE)) {
        }
        g_usleep(2000);
        if (gtk_adjustment_get_value(v) != value || gtk_adjustment_get_upper(v) != upper) {
            value = gtk_adjustment_get_value(v);
            upper = gtk_adjustment_get_upper(v);
            since = g_get_monotonic_time();
        }
    }
}

/* Where the view is scrolled: at the top, at the end or between (the
 * exact value depends on how many lines GTK has measured yet: not the
 * same from one run to the next) */
static const gchar* scroll_place(GtkAdjustment* v) {
    gdouble value = gtk_adjustment_get_value(v);
    if (value <= 0) return "top";
    if (value + gtk_adjustment_get_page_size(v) >= gtk_adjustment_get_upper(v) - 1) return "end";
    return "between";
}

static gchar* state(gpointer data) {
    World* w = data;
    GtkTextView* tv = GTK_TEXT_VIEW(w->view);
    GtkTextBuffer* b = gtk_text_view_get_buffer(tv);
    GString* s = g_string_new(NULL);
    text_dump_text(s, b);
    text_dump_tags(s, b);
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_mark(b, &it, gtk_text_buffer_get_insert(b));
    GtkAdjustment* v = gtk_scrolled_window_get_vadjustment(GTK_SCROLLED_WINDOW(w->sw));
    gchar** classes = gtk_widget_get_css_classes(w->view);
    gchar* cls = g_strjoinv(" ", classes);
    g_strfreev(classes);
    const gchar* kept = g_object_get_data(G_OBJECT(b), "kept_top_path");
    g_string_append_printf(s, "cursor %d scroll %s wrap %d margins %d %d %d %d classes [%s] kept %s %d paged %d\n",
                           gtk_text_iter_get_offset(&it), scroll_place(v),
                           gtk_text_view_get_wrap_mode(tv), gtk_text_view_get_left_margin(tv),
                           gtk_text_view_get_right_margin(tv), gtk_text_view_get_top_margin(tv),
                           gtk_text_view_get_bottom_margin(tv), cls, kept ? kept : "-",
                           GPOINTER_TO_INT(g_object_get_data(G_OBJECT(b), "kept_top")),
                           GPOINTER_TO_INT(g_object_get_data(G_OBJECT(b), "minimap_paged")));
    g_free(cls);
    return g_string_free(s, FALSE);
}

static void run(guint rounds) {
    for (guint round = 0; round < rounds; round++) {
        World w = { 0 };
        w.win = gtk_window_new();
        static const gint WIDTHS[] = { 150, 400, 900 };
        gtk_window_set_default_size(GTK_WINDOW(w.win), WIDTHS[gtk_side_pick(3)], 400);
        w.view = gtk_text_view_new();
        w.sw = gtk_scrolled_window_new();
        gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(w.sw), w.view);
        gtk_window_set_child(GTK_WINDOW(w.win), w.sw);
        gboolean shown = gtk_side_pick(6) > 0;
        if (shown) gtk_window_present(GTK_WINDOW(w.win));
        gtk_side_set_state(state, &w);
        gtk_side_wait(shown ? w.win : NULL, 50);
        gint steps = 2 + gtk_side_pick(8);
        for (gint i = 0; i < steps; i++) {
            GString* s = g_string_new(NULL);
            gint what = gtk_side_pick(8);
            if (what < 4) {
                PreviewDoc* doc = random_doc();
                const gchar* path = GTK_SIDE_SOME(PATHS);
                g_string_append_printf(s, "show %s format %d paged %d end %d\n", path ? path : "NULL", doc->format,
                                       doc->paged, doc->scroll_to_end);
                CALL(preview_doc_show)(GTK_TEXT_VIEW(w.view), doc, path, "name.txt", 1234);
                preview_doc_free(doc);
            } else if (what < 6) {
                /* Scrolled down, kept, shown again */
                GtkAdjustment* v = gtk_scrolled_window_get_vadjustment(GTK_SCROLLED_WINDOW(w.sw));
                if (gtk_side_pick(2)) {
                    /* Long enough to scroll, so the kept top is not 0 */
                    GString* lines = g_string_new(NULL);
                    for (gint l = 0; l < 300; l++) g_string_append_printf(lines, "line %d\n", l);
                    gtk_text_buffer_set_text(gtk_text_view_get_buffer(GTK_TEXT_VIEW(w.view)), lines->str, -1);
                    g_string_free(lines, TRUE);
                    g_string_append(s, "long\n");
                }
                gtk_side_wait(shown ? w.win : NULL, 20);
                gdouble to = gtk_adjustment_get_upper(v) * gtk_side_pick(4) / 4;
                gtk_adjustment_set_value(v, to);
                gtk_side_wait(shown ? w.win : NULL, 20);
                const gchar* kept = GTK_SIDE_SOME(PATHS);
                CALL(preview_doc_keep_top)(GTK_TEXT_VIEW(w.view), kept);
                PreviewDoc* doc = random_doc();
                const gchar* path = gtk_side_pick(3) ? kept : GTK_SIDE_SOME(PATHS);
                g_string_append_printf(s, "keep %s show %s format %d paged %d\n", kept ? kept : "NULL",
                                       path ? path : "NULL", doc->format, doc->paged);
                CALL(preview_doc_show)(GTK_TEXT_VIEW(w.view), doc, path, "name.txt", 1234);
                preview_doc_free(doc);
            } else if (what == 6) {
                PreviewDoc* doc = random_doc();
                if (doc->format != PREVIEW_DOC_TEXT) {
                    preview_doc_free(doc);
                    doc = preview_doc_new();
                    preview_doc_append(doc, PREVIEW_STYLE_BOLD, "appended");
                }
                g_string_append(s, "insert\n");
                CALL(preview_doc_insert)(gtk_text_view_get_buffer(GTK_TEXT_VIEW(w.view)), doc);
                preview_doc_free(doc);
            } else {
                gint width = WIDTHS[gtk_side_pick(3)];
                g_string_append_printf(s, "resize %d\n", width);
                gtk_window_set_default_size(GTK_WINDOW(w.win), width, 400);
            }
            gtk_side_wait(shown ? w.win : NULL, 30);
            settle_scroll(&w);
            gchar* st = state(&w);
            g_string_append(s, st);
            g_free(st);
            gchar* label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_free(s, TRUE);
        }
        gtk_side_set_state(NULL, NULL);
        gtk_window_destroy(GTK_WINDOW(w.win));
        gtk_side_wait(NULL, 20);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "preview_doc_view", run);
}
