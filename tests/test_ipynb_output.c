/* Unit tests of ipynb_output (rust/lookin/src/jupyter/ipynb_output.rs): the
 * widgets of a notebook's outputs: text and errors (made valid UTF-8),
 * images (their height capped, bytes that are not one), a formula, HTML
 * without a table (rich text without its trailing blank lines) and with
 * tables (the grid's cells, their classes, a long cell cut, the places
 * left empty filled, a caption, the rows not shown), Markdown, the wheel
 * over a frame going to the outer scrolled window. Needs a display: skipped
 * without one. */
#include "display_test.h"
#include "jupyter/ipynb_output.h"

static GtkWidget* window_box(GtkWidget** win, GtkWidget** outer) {
    *win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(*win), 400, 200);
    *outer = gtk_scrolled_window_new();
    GtkWidget* box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(*outer), box);
    gtk_window_set_child(GTK_WINDOW(*win), *outer);
    gtk_window_present(GTK_WINDOW(*win));
    return box;
}

static GtkWidget* make(GtkWidget* box, IpynbOutputKind kind, const gchar* text) {
    IpynbOutput o = {.kind = kind, .text = (gchar*)text};
    GtkWidget* w = ipynb_output_new(&o, box, NULL);
    gtk_box_append(GTK_BOX(box), w);
    return w;
}

static gchar* view_text(GtkWidget* frame) {
    g_assert_true(GTK_IS_SCROLLED_WINDOW(frame));
    GtkWidget* view = gtk_scrolled_window_get_child(GTK_SCROLLED_WINDOW(frame));
    g_assert_true(GTK_IS_TEXT_VIEW(view));
    GtkTextBuffer* b = gtk_text_view_get_buffer(GTK_TEXT_VIEW(view));
    GtkTextIter a, z;
    gtk_text_buffer_get_bounds(b, &a, &z);
    return gtk_text_buffer_get_text(b, &a, &z, FALSE);
}

static void test_text(void) {
    if (no_display()) return;
    GtkWidget *win, *outer;
    GtkWidget* box = window_box(&win, &outer);
    GtkWidget* l = make(box, IPYNB_OUTPUT_TEXT, "a\nb");
    g_assert_true(GTK_IS_LABEL(l));
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(l)), ==, "a\nb");
    g_assert_true(gtk_widget_has_css_class(l, "ipynb-output"));
    g_assert_false(gtk_widget_has_css_class(l, "ipynb-error"));
    g_assert_true(gtk_label_get_selectable(GTK_LABEL(l)));
    g_assert_true(gtk_label_get_wrap(GTK_LABEL(l)));
    g_assert_cmpint(gtk_label_get_wrap_mode(GTK_LABEL(l)), ==, PANGO_WRAP_WORD_CHAR);
    g_assert_false(gtk_widget_get_focusable(l));
    g_assert_cmpfloat(gtk_label_get_xalign(GTK_LABEL(l)), ==, 0.0f);
    l = make(box, IPYNB_OUTPUT_ERROR, "bad \xff");
    g_assert_true(gtk_widget_has_css_class(l, "ipynb-error"));
    g_assert_true(g_utf8_validate(gtk_label_get_text(GTK_LABEL(l)), -1, NULL));
    g_assert_true(g_str_has_prefix(gtk_label_get_text(GTK_LABEL(l)), "bad "));
    gtk_window_destroy(GTK_WINDOW(win));
}

static GBytes* png(gint w, gint h) {
    guchar* pixels = g_malloc0((gsize)w * h * 4);
    GBytes* data = g_bytes_new_take(pixels, (gsize)w * h * 4);
    GdkTexture* tex = gdk_memory_texture_new(w, h, GDK_MEMORY_R8G8B8A8, data, (gsize)w * 4);
    g_bytes_unref(data);
    GBytes* bytes = gdk_texture_save_to_png_bytes(tex);
    g_object_unref(tex);
    return bytes;
}

static void test_image_math(void) {
    if (no_display()) return;
    GtkWidget *win, *outer;
    GtkWidget* box = window_box(&win, &outer);
    IpynbOutput o = {.kind = IPYNB_OUTPUT_IMAGE, .image = png(10, 30)};
    GtkWidget* p = ipynb_output_new(&o, box, NULL);
    g_bytes_unref(o.image);
    g_assert_true(GTK_IS_PICTURE(p));
    gint w, h;
    gtk_widget_get_size_request(p, &w, &h);
    g_assert_cmpint(h, ==, 30);
    g_assert_cmpint(gtk_picture_get_content_fit(GTK_PICTURE(p)), ==, GTK_CONTENT_FIT_SCALE_DOWN);
    g_assert_true(gtk_picture_get_can_shrink(GTK_PICTURE(p)));
    g_assert_cmpint(gtk_widget_get_halign(p), ==, GTK_ALIGN_START);
    g_object_ref_sink(p);
    g_object_unref(p);
    o.image = png(4, 900);
    p = ipynb_output_new(&o, box, NULL);
    g_bytes_unref(o.image);
    gtk_widget_get_size_request(p, &w, &h);
    g_assert_cmpint(h, ==, 480);
    g_object_ref_sink(p);
    g_object_unref(p);
    o.image = g_bytes_new_static("nope", 4);
    p = ipynb_output_new(&o, box, NULL);
    g_bytes_unref(o.image);
    g_assert_true(GTK_IS_LABEL(p));
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(p)), ==, "(image not shown)");
    g_object_ref_sink(p);
    g_object_unref(p);
    p = make(box, IPYNB_OUTPUT_MATH, "x^2");
    g_assert_true(GTK_IS_PICTURE(p));
    g_assert_cmpstr(gtk_widget_get_tooltip_text(p), ==, "x^2");
    gtk_widget_get_size_request(p, &w, &h);
    g_assert_cmpint(h, ==, gdk_paintable_get_intrinsic_height(gtk_picture_get_paintable(GTK_PICTURE(p))));
    g_assert_cmpint(h, >, 0);
    gtk_window_destroy(GTK_WINDOW(win));
}

static void test_rich(void) {
    if (no_display()) return;
    GtkWidget *win, *outer;
    GtkWidget* box = window_box(&win, &outer);
    GtkWidget* f = make(box, IPYNB_OUTPUT_HTML, "<p>Hello <b>world</b></p>\n\n<p>Two</p>\n\n\n");
    GtkPolicyType hp, vp;
    gtk_scrolled_window_get_policy(GTK_SCROLLED_WINDOW(f), &hp, &vp);
    g_assert_cmpint(hp, ==, GTK_POLICY_EXTERNAL);
    g_assert_cmpint(vp, ==, GTK_POLICY_NEVER);
    gchar* text = view_text(f);
    g_assert_true(g_str_has_prefix(text, "Hello world"));
    g_assert_true(g_str_has_suffix(text, "Two"));
    g_free(text);
    GtkWidget* view = gtk_scrolled_window_get_child(GTK_SCROLLED_WINDOW(f));
    g_assert_true(gtk_widget_has_css_class(view, "ipynb-rich-output"));
    g_assert_false(gtk_text_view_get_editable(GTK_TEXT_VIEW(view)));
    g_assert_false(gtk_widget_get_focusable(view));
    f = make(box, IPYNB_OUTPUT_MARKDOWN, "# Title\n\nsome *text*\n\n");
    text = view_text(f);
    g_assert_true(g_str_has_suffix(text, "some text"));
    g_free(text);
    gtk_window_destroy(GTK_WINDOW(win));
}

/* The label at col, row of grid */
static GtkWidget* at(GtkWidget* grid, gint col, gint row) {
    GtkWidget* w = gtk_grid_get_child_at(GTK_GRID(grid), col, row);
    g_assert_true(GTK_IS_LABEL(w));
    return w;
}

static void test_table(void) {
    if (no_display()) return;
    GtkWidget *win, *outer;
    GtkWidget* box = window_box(&win, &outer);
    GString* html = g_string_new("<p>before</p><table><caption>Cap</caption><thead><tr><th></th><th>a</th><th>b</th></tr></thead><tbody>");
    g_string_append(html, "<tr><th>0</th><td>x</td></tr>");
    g_string_append(html, "<tr><th>1</th><td>this cell is far longer than sixty characters, so the grid cuts it</td><td>z</td></tr>");
    for (gint i = 2; i < 205; i++) g_string_append_printf(html, "<tr><th>%d</th><td>1</td><td>2</td></tr>", i);
    g_string_append(html, "</tbody></table>");
    GtkWidget* shown = make(box, IPYNB_OUTPUT_HTML, html->str);
    g_string_free(html, TRUE);
    g_assert_true(GTK_IS_BOX(shown));
    GtkWidget* rich = gtk_widget_get_first_child(shown);
    gchar* text = view_text(rich);
    g_assert_cmpstr(text, ==, "before");
    g_free(text);
    GtkWidget* tbox = gtk_widget_get_next_sibling(rich);
    GtkWidget* caption = gtk_widget_get_first_child(tbox);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(caption)), ==, "Cap");
    g_assert_true(gtk_widget_has_css_class(caption, "ipynb-table-note"));
    GtkWidget* frame = gtk_widget_get_next_sibling(caption);
    GtkPolicyType hp, vp;
    gtk_scrolled_window_get_policy(GTK_SCROLLED_WINDOW(frame), &hp, &vp);
    g_assert_cmpint(hp, ==, GTK_POLICY_AUTOMATIC);
    g_assert_true(gtk_scrolled_window_get_propagate_natural_width(GTK_SCROLLED_WINDOW(frame)));
    GtkWidget* grid = gtk_scrolled_window_get_child(GTK_SCROLLED_WINDOW(frame));
    if (GTK_IS_VIEWPORT(grid)) grid = gtk_viewport_get_child(GTK_VIEWPORT(grid));
    g_assert_true(gtk_widget_has_css_class(grid, "ipynb-table"));
    /* The head row */
    GtkWidget* a = at(grid, 1, 0);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(a)), ==, "a");
    g_assert_true(gtk_widget_has_css_class(a, "ipynb-th"));
    g_assert_true(gtk_widget_has_css_class(a, "ipynb-thead-end"));
    g_assert_false(gtk_label_get_selectable(GTK_LABEL(at(grid, 0, 0))));
    g_assert_cmpfloat(gtk_label_get_xalign(GTK_LABEL(a)), ==, 1.0f);
    /* Body rows: striped from the second, the place left in row 1 filled */
    g_assert_false(gtk_widget_has_css_class(at(grid, 1, 1), "ipynb-row-alt"));
    g_assert_false(gtk_widget_has_css_class(at(grid, 1, 1), "ipynb-th"));
    g_assert_true(gtk_widget_has_css_class(at(grid, 0, 1), "ipynb-th"));
    GtkWidget* filler = at(grid, 2, 1);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(filler)), ==, "");
    g_assert_true(gtk_widget_has_css_class(at(grid, 1, 2), "ipynb-row-alt"));
    GtkWidget* cut = at(grid, 1, 2);
    g_assert_cmpint(g_utf8_strlen(gtk_label_get_text(GTK_LABEL(cut)), -1), ==, 60);
    g_assert_true(g_str_has_suffix(gtk_label_get_text(GTK_LABEL(cut)), "…"));
    g_assert_cmpstr(gtk_widget_get_tooltip_text(cut), ==, "this cell is far longer than sixty characters, so the grid cuts it");
    /* 200 rows shown, the rest said */
    GtkWidget* more = gtk_widget_get_last_child(tbox);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(more)), ==, "… (5 more rows not shown)");
    gtk_window_destroy(GTK_WINDOW(win));
}

static void test_wheel(void) {
    if (no_display()) return;
    GtkWidget *win, *outer;
    GtkWidget* box = window_box(&win, &outer);
    for (gint i = 0; i < 20; i++) make(box, IPYNB_OUTPUT_TEXT, "line\nline\nline");
    GtkWidget* f = make(box, IPYNB_OUTPUT_MARKDOWN, "text");
    for (gint i = 0; i < 20; i++) make(box, IPYNB_OUTPUT_TEXT, "line\nline\nline");
    for (gint i = 0; i < 20; i++) g_main_context_iteration(NULL, FALSE);
    gint64 end = g_get_monotonic_time() + 500000;
    while (g_get_monotonic_time() < end) g_main_context_iteration(NULL, FALSE);
    GtkEventController* wheel = NULL;
    GListModel* ctl = gtk_widget_observe_controllers(f);
    for (guint i = 0; i < g_list_model_get_n_items(ctl); i++) {
        GtkEventController* c = g_list_model_get_item(ctl, i);
        /* Its own: vertical only, in the capture phase (not the scrolled window's) */
        if (GTK_IS_EVENT_CONTROLLER_SCROLL(c) && gtk_event_controller_get_propagation_phase(c) == GTK_PHASE_CAPTURE &&
            gtk_event_controller_scroll_get_flags(GTK_EVENT_CONTROLLER_SCROLL(c)) == GTK_EVENT_CONTROLLER_SCROLL_VERTICAL) {
            wheel = c;
        }
        g_object_unref(c);
    }
    g_object_unref(ctl);
    g_assert_nonnull(wheel);
    GtkAdjustment* adj = gtk_scrolled_window_get_vadjustment(GTK_SCROLLED_WINDOW(outer));
    g_assert_cmpfloat(gtk_adjustment_get_value(adj), ==, 0);
    gboolean handled = FALSE;
    g_signal_emit_by_name(wheel, "scroll", 0.0, 2.0, &handled);
    g_assert_true(handled);
    g_assert_cmpfloat(gtk_adjustment_get_value(adj), >, 0);
    handled = TRUE;
    g_signal_emit_by_name(wheel, "scroll", 0.0, 0.0, &handled);
    g_assert_false(handled);
    gtk_window_destroy(GTK_WINDOW(win));
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/ipynb_output/text", test_text);
    g_test_add_func("/ipynb_output/image_math", test_image_math);
    g_test_add_func("/ipynb_output/rich", test_rich);
    g_test_add_func("/ipynb_output/table", test_table);
    g_test_add_func("/ipynb_output/wheel", test_wheel);
    return g_test_run();
}
