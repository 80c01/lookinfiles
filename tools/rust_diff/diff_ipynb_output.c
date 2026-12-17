/* Differential test of ipynb_output (tools/rust_difftest.sh
 * src/jupyter/ipynb_output.c), on the frame of gtk_side.h.
 *
 * Each round: a window holding a scrolled window (the cells') with a box of
 * outputs. Random steps: an output of a random kind made by the side's
 * ipynb_output_new() and appended (text and errors, valid UTF-8 or not, long
 * or empty; PNG images of random heights, or bytes that are not one; TeX
 * formulas; HTML with no table, with tables (header rows, spans across rows
 * and columns, short rows, a caption, cells over 60 characters, more rows
 * than shown) between text; Markdown), the doc path NULL or a folder; the
 * vertical wheel over a frame scrolling sideways (its scroll controller's
 * signal, with or without Shift taken from no event), the outer scroll
 * position set, the box emptied, a wait. Compared after each step: the
 * widget tree of the box (labels, classes, tooltips, sizes requested,
 * policies, controllers), the text of each text view, the intrinsic size of
 * each picture's paintable, the outer scroll position and the handled flag;
 * every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "jupyter/ipynb_output.h"
#include "gtk_side.h"

GtkWidget* c_ipynb_output_new(const IpynbOutput* o, GtkWidget* context, const gchar* doc_path);

#define C (gtk_side_me == 0)

static const gchar* const TEXTS[] = {
    "hello", "", "a\nb\nc\n", "Traceback (most recent call last):\n  File \"x\", line 1\nZeroDivisionError: division by zero",
    "\xff\xfe broken \xc3", "Élan — ünïcödé ✓", "a very long line a very long line a very long line a very long line a very long line"};

static const gchar* const TEX[] = {"x^2 + y^2 = z^2", "\\frac{a}{b}", "\\sum_{i=0}^{n} i", "\\alpha\\beta", ""};

static const gchar* const MARKDOWN[] = {"# Title\n\ntext *em* **strong**\n\n", "- a\n- b\n\n\n", "| a | b |\n|---|---|\n| 1 | 2 |\n",
                                        "`code`", "", "plain"};

static gchar* random_html(void) {
    GString* s = g_string_new(NULL);
    gint parts = 1 + gtk_side_pick(3);
    for (gint p = 0; p < parts; p++) {
        if (gtk_side_pick(2)) {
            const gchar* const texts[] = {"<p>Some <b>bold</b> text</p>\n\n", "<div style=\"color:red\">styled</div>",
                                          "<h2>Head</h2><ul><li>one</li><li>two</li></ul>", "plain words", "<br><br>"};
            g_string_append(s, gtk_side_some(texts, G_N_ELEMENTS(texts)));
            continue;
        }
        g_string_append(s, "<table>");
        if (gtk_side_pick(3) == 0) g_string_append(s, "<caption>The caption</caption>");
        gint cols = 1 + gtk_side_pick(4);
        gint head = gtk_side_pick(3);
        if (head > 0) {
            g_string_append(s, "<thead>");
            for (gint r = 0; r < head; r++) {
                g_string_append(s, "<tr>");
                for (gint c = 0; c < cols; c++) {
                    if (gtk_side_pick(4) == 0) {
                        g_string_append_printf(s, "<th colspan=\"2\">h%d</th>", c);
                        c++;
                    } else {
                        g_string_append_printf(s, "<th>head %d.%d</th>", r, c);
                    }
                }
                g_string_append(s, "</tr>");
            }
            g_string_append(s, "</thead>");
        }
        g_string_append(s, "<tbody>");
        gint rows = gtk_side_pick(8) == 0 ? 200 + gtk_side_pick(5) : gtk_side_pick(6);
        for (gint r = 0; r < rows; r++) {
            g_string_append(s, "<tr>");
            if (gtk_side_pick(2)) g_string_append_printf(s, "<th>%d</th>", r);
            gint n = gtk_side_pick(6) == 0 ? gtk_side_pick(cols + 1) : cols;
            for (gint c = 0; c < n; c++) {
                gint k = gtk_side_pick(10);
                if (k == 0) {
                    g_string_append(s, "<td rowspan=\"2\">span</td>");
                } else if (k == 1) {
                    g_string_append(s, "<td>a cell whose text is much longer than sixty characters, so it is cut</td>");
                } else if (k == 2) {
                    g_string_append(s, "<td></td>");
                } else {
                    g_string_append_printf(s, "<td>%d.%d</td>", r, gtk_side_pick(1000));
                }
            }
            g_string_append(s, "</tr>");
        }
        g_string_append(s, "</tbody></table>");
    }
    return g_string_free(s, FALSE);
}

static GBytes* random_png(void) {
    gint w = 1 + gtk_side_pick(40), h = 1 + gtk_side_pick(4) * 200 + gtk_side_pick(50);
    guchar* pixels = g_malloc0((gsize)w * h * 4);
    for (gint i = 0; i < w * h * 4; i++) pixels[i] = (guchar)(i * 7);
    GBytes* data = g_bytes_new_take(pixels, (gsize)w * h * 4);
    GdkTexture* tex = gdk_memory_texture_new(w, h, GDK_MEMORY_R8G8B8A8, data, (gsize)w * 4);
    g_bytes_unref(data);
    GBytes* png = gdk_texture_save_to_png_bytes(tex);
    g_object_unref(tex);
    return png;
}

static void dump_extra(GtkWidget* w, GString* s) {
    if (GTK_IS_TEXT_VIEW(w)) {
        GtkTextBuffer* b = gtk_text_view_get_buffer(GTK_TEXT_VIEW(w));
        GtkTextIter a, z;
        gtk_text_buffer_get_bounds(b, &a, &z);
        gchar* text = gtk_text_buffer_get_slice(b, &a, &z, TRUE);
        g_string_append_printf(s, "text[%s]\n", text);
        g_free(text);
    }
    if (GTK_IS_PICTURE(w)) {
        GdkPaintable* p = gtk_picture_get_paintable(GTK_PICTURE(w));
        g_string_append_printf(s, "picture %s %dx%d fit %d shrink %d\n", p != NULL ? G_OBJECT_TYPE_NAME(p) : "-",
                               p != NULL ? gdk_paintable_get_intrinsic_width(p) : -1,
                               p != NULL ? gdk_paintable_get_intrinsic_height(p) : -1,
                               gtk_picture_get_content_fit(GTK_PICTURE(w)), gtk_picture_get_can_shrink(GTK_PICTURE(w)));
    }
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) dump_extra(c, s);
}

static void state(GtkWidget* outer, GtkWidget* box, GString* s) {
    gchar* dump = widget_dump(box);
    g_string_append(s, dump);
    g_free(dump);
    dump_extra(box, s);
    GtkAdjustment* adj = gtk_scrolled_window_get_vadjustment(GTK_SCROLLED_WINDOW(outer));
    g_string_append_printf(s, "outer %.1f\n", gtk_adjustment_get_value(adj));
}

/* The scroll controllers of the frames in w */
static void frames(GtkWidget* w, GPtrArray* out) {
    GListModel* ctl = gtk_widget_observe_controllers(w);
    for (guint i = 0; i < g_list_model_get_n_items(ctl); i++) {
        GtkEventController* c = g_list_model_get_item(ctl, i);
        if (GTK_IS_EVENT_CONTROLLER_SCROLL(c) && GTK_IS_SCROLLED_WINDOW(w) &&
            gtk_event_controller_get_propagation_phase(c) == GTK_PHASE_CAPTURE &&
            gtk_event_controller_scroll_get_flags(GTK_EVENT_CONTROLLER_SCROLL(c)) == GTK_EVENT_CONTROLLER_SCROLL_VERTICAL) {
            g_ptr_array_add(out, c);
        }
        g_object_unref(c);
    }
    g_object_unref(ctl);
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) frames(c, out);
}

static void run(guint rounds) {
    gchar* folder = g_build_filename(gtk_side_dir, "notebooks", NULL);
    for (guint round = 0; round < rounds; round++) {
        GtkWidget* win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(win), 500, 400);
        GtkWidget* outer = gtk_scrolled_window_new();
        GtkWidget* box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 4);
        gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(outer), box);
        gtk_window_set_child(GTK_WINDOW(win), outer);
        gtk_window_present(GTK_WINDOW(win));
        gtk_side_wait(win, 40);
        GString* s = g_string_new(NULL);
        gint steps = 3 + gtk_side_pick(10);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(10);
            g_string_append_printf(s, "step %d: ", what);
            if (what < 6) {
                IpynbOutput o = {0};
                o.kind = (IpynbOutputKind)gtk_side_pick(6);
                o.result = gtk_side_pick(2);
                gchar* html = NULL;
                switch (o.kind) {
                case IPYNB_OUTPUT_IMAGE:
                    if (gtk_side_pick(5) == 0) {
                        o.image = g_bytes_new_static("not an image", 12);
                    } else {
                        o.image = random_png();
                    }
                    break;
                case IPYNB_OUTPUT_MATH:
                    o.text = (gchar*)gtk_side_some(TEX, G_N_ELEMENTS(TEX));
                    break;
                case IPYNB_OUTPUT_HTML:
                    html = random_html();
                    o.text = html;
                    break;
                case IPYNB_OUTPUT_MARKDOWN:
                    o.text = (gchar*)gtk_side_some(MARKDOWN, G_N_ELEMENTS(MARKDOWN));
                    break;
                default:
                    o.text = (gchar*)gtk_side_some(TEXTS, G_N_ELEMENTS(TEXTS));
                    break;
                }
                const gchar* path = gtk_side_pick(2) ? folder : NULL;
                g_string_append_printf(s, "output kind %d path %d text %s", o.kind, path != NULL,
                                       o.text != NULL ? o.text : "(image)");
                GtkWidget* w = C ? c_ipynb_output_new(&o, box, path) : ipynb_output_new(&o, box, path);
                gtk_box_append(GTK_BOX(box), w);
                g_free(html);
                if (o.image != NULL) g_bytes_unref(o.image);
            } else if (what == 6) {
                GPtrArray* found = g_ptr_array_new();
                frames(box, found);
                gint k = gtk_side_pick((gint)MAX(found->len, 1));
                gdouble dy = (gtk_side_pick(7) - 3) * 0.5;
                gboolean handled = FALSE;
                if ((guint)k < found->len) g_signal_emit_by_name(found->pdata[k], "scroll", 0.0, dy, &handled);
                g_string_append_printf(s, "wheel %d of %u dy %.1f handled %d", k, found->len, dy, handled);
                g_ptr_array_unref(found);
            } else if (what == 7) {
                GtkAdjustment* adj = gtk_scrolled_window_get_vadjustment(GTK_SCROLLED_WINDOW(outer));
                gdouble v = gtk_side_pick(500);
                gtk_adjustment_set_value(adj, v);
                g_string_append_printf(s, "outer set %.0f", v);
            } else if (what == 8) {
                GtkWidget* c;
                while ((c = gtk_widget_get_first_child(box)) != NULL) gtk_box_remove(GTK_BOX(box), c);
                g_string_append(s, "emptied");
            } else {
                g_string_append(s, "wait");
            }
            gtk_side_wait(win, 40);
            g_string_append_c(s, '\n');
            state(outer, box, s);
            gchar* label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_truncate(s, 0);
        }
        g_string_free(s, TRUE);
        gtk_window_destroy(GTK_WINDOW(win));
        gtk_side_wait(NULL, 30);
    }
    g_free(folder);
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "ipynb_output", run);
}
