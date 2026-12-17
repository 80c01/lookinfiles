/* Unit tests of pdf (rust/lookin/src/preview/pdf.rs) on PDFs drawn with
 * cairo: the pages rendered under their badges (header with the title and
 * file name, the metadata line, a picture per page carrying its scale and
 * its minimap copy), the bookmarks in the tagbar (a group without a page
 * on the page of the next bookmark), PgUp / PgDn from badge to badge,
 * show_point / point_align / page_at on the pictures (both halves; FALSE for a page
 * not shown, a raw preview, another kind), the text mode (the text of each
 * page, a blank page, the 64 KB cut), more than 20 pages (the notice, the
 * "Load Whole File" bar, then all of them), files that do not open, a
 * PostScript file and a broken one, a broken DVI, a second preview
 * dropping the first, a refit asked when the viewport widened. Without
 * poppler: the message, FALSE everywhere. The workers' results are polled
 * (10 s at most). Needs a display: skipped without one. */
#include "preview/pdf.h"
#include "preview/preview_state.h"
#include "preview/preview_full.h"
#include "preview/preview_tagbar.h"
#include "core/app_events.h"
#include "display_test.h"

#include <cairo-pdf.h>
#include <cairo-ps.h>
#include <glib/gstdio.h>
#include <string.h>

typedef struct {
    GtkWidget* win;
    GtkWidget* view;
    GtkWidget* top;
    AppData* app;
    gchar* dir;
    gint stale;
} World;

static World* the_world;

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

static gchar* buffer_text(World* w) {
    GtkTextIter a, b;
    gtk_text_buffer_get_bounds(w->app->buffer, &a, &b);
    return gtk_text_buffer_get_text(w->app->buffer, &a, &b, FALSE);
}

/* Until the buffer holds want (10 s at most) */
static void wait_text(World* w, const gchar* want) {
    /* (gs on a loaded machine can take well over 10 s) */
    gint64 end = g_get_monotonic_time() + 30 * G_USEC_PER_SEC;
    gchar* text = buffer_text(w);
    while (strstr(text, want) == NULL && g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
        g_free(text);
        text = buffer_text(w);
    }
    if (strstr(text, want) == NULL) g_printerr("buffer: %s\n", text);
    g_assert_nonnull(strstr(text, want));
    g_free(text);
}

static void on_stale(AppData* app) {
    (void)app;
    the_world->stale++;
}

static gchar* in_dir(World* w, const gchar* name) {
    return g_build_filename(w->dir, name, NULL);
}

/* n pages (A4, or 50 x 50 for the last one when tiny_last), words of text
 * each (none on page blank, -1: none), title / author NULL: none, the
 * outline of doc.pdf when outline */
static void make_pdf(World* w, const gchar* name, gint n, gint words, gint blank, const gchar* title,
                     const gchar* author, gboolean outline) {
    gchar* path = in_dir(w, name);
    cairo_surface_t* s = cairo_pdf_surface_create(path, 595, 842);
    if (title != NULL) cairo_pdf_surface_set_metadata(s, CAIRO_PDF_METADATA_TITLE, title);
    if (author != NULL) cairo_pdf_surface_set_metadata(s, CAIRO_PDF_METADATA_AUTHOR, author);
    cairo_t* cr = cairo_create(s);
    cairo_select_font_face(cr, "sans", CAIRO_FONT_SLANT_NORMAL, CAIRO_FONT_WEIGHT_NORMAL);
    cairo_set_font_size(cr, 10);
    for (gint p = 0; p < n; p++) {
        if (p != blank) {
            gchar* head = g_strdup_printf("Text of page %d.", p + 1);
            cairo_move_to(cr, 40, 40);
            cairo_show_text(cr, head);
            g_free(head);
            for (gint i = 0; i < words; i += 10) {
                cairo_move_to(cr, 40, 60 + (i / 10) % 70 * 11);
                cairo_show_text(cr, "lorem ipsum dolor sit amet élan naïve façade über tempor");
            }
        }
        cairo_show_page(cr);
    }
    if (outline) {
        gint top = cairo_pdf_surface_add_outline(s, CAIRO_PDF_OUTLINE_ROOT, "Introduction", "page=1 pos=[0 0]", 0);
        cairo_pdf_surface_add_outline(s, top, "Background", "page=2 pos=[0 0]", 0);
        cairo_pdf_surface_add_outline(s, CAIRO_PDF_OUTLINE_ROOT, "Group", "uri='https://example.org/'", 0);
        cairo_pdf_surface_add_outline(s, CAIRO_PDF_OUTLINE_ROOT, "Results", "page=3 pos=[0 0]", 0);
    }
    cairo_destroy(cr);
    cairo_surface_finish(s);
    cairo_surface_destroy(s);
    g_free(path);
}

static World world_new(void) {
    World w = {0};
    w.dir = g_dir_make_tmp("test-pdf-XXXXXX", NULL);
    w.app = g_new0(AppData, 1);
    w.app->settings.preview_tagbar = TRUE;
    w.app->editor_tagbar_width = 200;
    w.win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(w.win), 900, 600);
    w.view = gtk_text_view_new();
    w.app->text_view = w.view;
    w.app->buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(w.view));
    GtkWidget* sw = gtk_scrolled_window_new();
    gtk_widget_set_hexpand(sw, TRUE);
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(sw), w.view);
    GtkWidget* paned = preview_tagbar_wrap(w.app, sw, w.view);
    w.top = preview_full_wrap(w.app, paned);
    gtk_window_set_child(GTK_WINDOW(w.win), w.top);
    app_events_subscribe(w.app, APP_EVENT_PREVIEW_STALE, on_stale);
    gtk_window_present(GTK_WINDOW(w.win));
    preview_tagbar_set_shown(w.app, TRUE);
    spin(100);
    return w;
}

/* Show the file in the preview (a PDF, rendered unless raw), render it */
static void show(World* w, const gchar* name, gboolean raw) {
    gchar* path = in_dir(w, name);
    preview_full_reset(w->app, path);
    preview_state_set_file(w->app, path, name);
    preview_state_set_detected(w->app, FILE_KIND_PDF, NULL, NULL);
    preview_state_set_raw(w->app, raw);
    render_pdf_preview(w->app, name, path);
    g_free(path);
}

static void world_free(World* w) {
#ifdef HAVE_POPPLER
    /* Every task ended (the app outlives them): the shown one dropped by
     * the preview of a missing file (its error resets the outline), the
     * old cancellable held by this test and the tagbar (its outline's
     * owner) only */
    GCancellable* old = w->app->preview_cancellable != NULL ? g_object_ref(w->app->preview_cancellable) : NULL;
    show(w, "gone.pdf", FALSE);
    wait_text(w, "Cannot open PDF: gone.pdf");
    gint64 end = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    while (((old != NULL && G_OBJECT(old)->ref_count > 2) || G_OBJECT(w->app->preview_cancellable)->ref_count > 1) &&
           g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
    g_assert_true(old == NULL || G_OBJECT(old)->ref_count <= 2);
    spin(100);
    g_clear_object(&old);
#endif
    g_clear_object(&w->app->preview_cancellable);
    gtk_window_destroy(GTK_WINDOW(w->win));
    spin(50);
    preview_state_free(w->app);
    app_events_free(w->app);
    gchar* cmd = g_strdup_printf("rm -rf '%s'", w->dir);
    g_assert_cmpint(system(cmd), ==, 0);
    g_free(cmd);
    g_free(w->dir);
    g_free(w->app);
}

#ifdef HAVE_POPPLER

/* The pictures of the buffer, in order, with the iter of each */
static GPtrArray* pictures(World* w, GArray* offsets) {
    GPtrArray* list = g_ptr_array_new();
    GtkTextIter it;
    gtk_text_buffer_get_start_iter(w->app->buffer, &it);
    do {
        GdkPaintable* p = gtk_text_iter_get_paintable(&it);
        if (p != NULL && g_object_get_data(G_OBJECT(p), "pdf-page-scale") != NULL) {
            g_ptr_array_add(list, p);
            gint off = gtk_text_iter_get_offset(&it);
            if (offsets != NULL) g_array_append_val(offsets, off);
        }
    } while (gtk_text_iter_forward_char(&it));
    return list;
}

static guint tagbar_rows(World* w) {
    GtkWidget* list = preview_tagbar_list(w->app);
    if (list == NULL) return 0;
    return g_list_model_get_n_items(G_LIST_MODEL(gtk_list_view_get_model(GTK_LIST_VIEW(list))));
}

/* The buffer rectangle of the picture at offset (its top on the line's baseline) */
static GdkRectangle picture_rect(World* w, gint offset, GdkPaintable* p) {
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_offset(w->app->buffer, &it, offset);
    GdkRectangle r;
    gtk_text_view_get_iter_location(GTK_TEXT_VIEW(w->view), &it, &r);
    gint h = gdk_paintable_get_intrinsic_height(p);
    GdkRectangle pic = {r.x, r.y + r.height - h, gdk_paintable_get_intrinsic_width(p), h};
    return pic;
}

static gdouble vvalue(World* w) {
    return gtk_adjustment_get_value(gtk_scrollable_get_vadjustment(GTK_SCROLLABLE(w->view)));
}

static void test_pages(void) {
    if (no_display()) return;
    World w = world_new();
    the_world = &w;
    make_pdf(&w, "doc.pdf", 5, 40, -1, "A Title", "Ann Author", TRUE);
    show(&w, "doc.pdf", FALSE);
    wait_text(&w, "─── Page 5 of 5 ───");
    gchar* text = buffer_text(&w);
    g_assert_nonnull(strstr(text, "A Title (doc.pdf)\n"));
    g_assert_nonnull(strstr(text, "By Ann Author  •  PDF 1."));
    g_assert_null(strstr(text, "PDF PDF"));
    g_assert_nonnull(strstr(text, "  •  5 pages  •  "));
    g_assert_nonnull(strstr(text, "  [rendered pages, press m for text]\n\n"));
    g_assert_nonnull(strstr(text, "─── Page 1 of 5 ───\n\n"));
    g_assert_null(strstr(text, "Showing first"));
    g_free(text);
    GArray* offsets = g_array_new(FALSE, FALSE, sizeof(gint));
    GPtrArray* pics = pictures(&w, offsets);
    g_assert_cmpuint(pics->len, ==, 5);
    /* Fitted: the viewport less 60 (no minimap), within the scale bounds */
    gint fit = gtk_widget_get_width(gtk_widget_get_ancestor(w.view, GTK_TYPE_SCROLLED_WINDOW)) - 60;
    for (guint i = 0; i < pics->len; i++) {
        GdkPaintable* p = pics->pdata[i];
        const gdouble* scale = g_object_get_data(G_OBJECT(p), "pdf-page-scale");
        g_assert_cmpfloat_with_epsilon(*scale, fit / 595.0, 1e-9);
        g_assert_cmpint(gdk_paintable_get_intrinsic_width(p), ==, (gint)(595 * *scale));
        g_assert_cmpint(gdk_paintable_get_intrinsic_height(p), ==, (gint)(842 * *scale));
        cairo_surface_t* small = g_object_get_data(G_OBJECT(p), "minimap-source");
        g_assert_nonnull(small);
        g_assert_cmpint(cairo_image_surface_get_width(small), ==, 220);
        g_assert_cmpint(cairo_image_surface_get_height(small), ==,
                        (gint)(gdk_paintable_get_intrinsic_height(p) * 220.0 / gdk_paintable_get_intrinsic_width(p) + 0.5));
    }
    g_assert_nonnull(g_object_get_data(G_OBJECT(w.app->buffer), "minimap_paged"));
    g_assert_cmpint(gtk_text_view_get_wrap_mode(GTK_TEXT_VIEW(w.view)), ==, GTK_WRAP_WORD_CHAR);

    /* The bookmarks: the group shows on page 3, as the next one */
    gint64 end = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    while (tagbar_rows(&w) < 4 && g_get_monotonic_time() < end) g_main_context_iteration(NULL, TRUE);
    g_assert_cmpuint(tagbar_rows(&w), ==, 4);
    GtkWidget* list = preview_tagbar_list(w.app);
    static const gint PAGE_OF_ROW[] = {0, 1, 2, 2};
    for (guint i = 0; i < 4; i++) {
        g_signal_emit_by_name(list, "activate", i);
        GtkTextIter at, badge;
        gtk_text_buffer_get_iter_at_mark(w.app->buffer, &at, gtk_text_buffer_get_insert(w.app->buffer));
        /* the badge line of its page: the line before the picture's, less the blank one */
        gtk_text_buffer_get_iter_at_offset(w.app->buffer, &badge, g_array_index(offsets, gint, PAGE_OF_ROW[i]));
        g_assert_cmpint(gtk_text_iter_get_line(&at), ==, gtk_text_iter_get_line(&badge) - 2);
    }
    g_ptr_array_unref(pics);
    g_array_unref(offsets);
    world_free(&w);
}

static void test_navigation(void) {
    if (no_display()) return;
    World w = world_new();
    the_world = &w;
    make_pdf(&w, "doc.pdf", 4, 20, -1, NULL, NULL, FALSE);
    show(&w, "doc.pdf", FALSE);
    wait_text(&w, "─── Page 4 of 4 ───");
    gchar* text = buffer_text(&w);
    g_assert_true(g_str_has_prefix(text, "\n doc.pdf\nPDF 1.")); /* the icon, then the name */
    g_free(text);
    spin(200); /* laid out */
    GArray* offsets = g_array_new(FALSE, FALSE, sizeof(gint));
    GPtrArray* pics = pictures(&w, offsets);
    g_assert_cmpuint(pics->len, ==, 4);
    GtkAdjustment* vadj = gtk_scrollable_get_vadjustment(GTK_SCROLLABLE(w.view));

    /* PgDn: the first badge below, then the next; PgUp: back */
    GtkTextIter from, a, b;
    gdouble badge_y[4];
    gtk_text_buffer_get_start_iter(w.app->buffer, &from);
    for (gint i = 0; i < 4; i++) {
        g_assert_true(gtk_text_iter_forward_search(&from, "─── ", GTK_TEXT_SEARCH_TEXT_ONLY, &a, &b, NULL));
        GdkRectangle r;
        gtk_text_view_get_iter_location(GTK_TEXT_VIEW(w.view), &a, &r);
        badge_y[i] = r.y;
        from = b;
    }
    g_assert_true(pdf_preview_jump(w.app, 1));
    g_assert_cmpfloat(vvalue(&w), ==, badge_y[0]);
    g_assert_true(pdf_preview_jump(w.app, 1));
    g_assert_cmpfloat(vvalue(&w), ==, badge_y[1]);
    g_assert_true(pdf_preview_jump(w.app, -1));
    g_assert_cmpfloat(vvalue(&w), ==, badge_y[0]);
    g_assert_true(pdf_preview_jump(w.app, -1));
    g_assert_cmpfloat(vvalue(&w), ==, 0);

    /* A point shown at a height of the view, and found there */
    const gdouble* scale = g_object_get_data(G_OBJECT(pics->pdata[2]), "pdf-page-scale");
    GdkRectangle pic = picture_rect(&w, g_array_index(offsets, gint, 2), pics->pdata[2]);
    g_assert_true(pdf_preview_show_point(w.app, 2, 100.0, 0.25));
    gdouble top = pic.y + 100.0 * *scale;
    gdouble page_size = gtk_adjustment_get_page_size(vadj);
    g_assert_cmpfloat_with_epsilon(vvalue(&w), top - 0.25 * page_size, 1e-6);
    GdkRectangle visible;
    gtk_text_view_get_visible_rect(GTK_TEXT_VIEW(w.view), &visible);
    g_assert_cmpfloat_with_epsilon(pdf_preview_point_align(w.app, 2, 100.0), (top - visible.y) / visible.height, 1e-9);
    /* align beyond 1: the bottom; the first page's top: the start */
    g_assert_true(pdf_preview_show_point(w.app, 2, 100.0, 7.0));
    g_assert_cmpfloat_with_epsilon(vvalue(&w), top - page_size, 1e-6);
    g_assert_true(pdf_preview_show_point(w.app, 0, 0.0, 0.5));
    g_assert_cmpfloat(vvalue(&w), ==, 0);
    /* Off screen: -1 */
    g_assert_cmpfloat(pdf_preview_point_align(w.app, 3, 800.0), ==, -1.0);
    /* Pages not there */
    g_assert_false(pdf_preview_show_point(w.app, 4, 10, 0));
    g_assert_false(pdf_preview_show_point(w.app, -1, 10, 0));
    g_assert_cmpfloat(pdf_preview_point_align(w.app, 9, 10), ==, -1.0);

    /* The page under a point of the buffer, in PDF points */
    gint page = -1;
    gdouble px = -1, py = -1;
    g_assert_true(pdf_preview_page_at(w.app, pic.x + 30, pic.y + 50, &page, &px, &py));
    g_assert_cmpint(page, ==, 2);
    g_assert_cmpfloat_with_epsilon(px, 30 / *scale, 1e-9);
    g_assert_cmpfloat_with_epsilon(py, 50 / *scale, 1e-9);
    g_assert_true(pdf_preview_page_at(w.app, pic.x + 1, pic.y + pic.height - 1, &page, &px, &py));
    g_assert_cmpint(page, ==, 2);
    /* The right half of the picture too */
    page = -1;
    g_assert_true(pdf_preview_page_at(w.app, pic.x + pic.width - 2, pic.y + 50, &page, &px, &py));
    g_assert_cmpint(page, ==, 2);
    g_assert_cmpfloat_with_epsilon(px, (pic.width - 2) / *scale, 1e-9);
    g_assert_cmpfloat_with_epsilon(py, 50 / *scale, 1e-9);
    page = -1;
    g_assert_false(pdf_preview_page_at(w.app, pic.x - 1, pic.y + 50, &page, &px, &py));
    g_assert_false(pdf_preview_page_at(w.app, 5, 5, &page, &px, &py)); /* the header */
    g_assert_cmpint(page, ==, -1);
    GdkRectangle first = picture_rect(&w, g_array_index(offsets, gint, 0), pics->pdata[0]);
    g_assert_true(pdf_preview_page_at(w.app, first.x + 1, first.y + 1, &page, &px, &py));
    g_assert_cmpint(page, ==, 0);

    /* Raw, or not a PDF: nothing */
    preview_state_set_raw(w.app, TRUE);
    g_assert_false(pdf_preview_jump(w.app, 1));
    g_assert_false(pdf_preview_show_point(w.app, 1, 10, 0));
    g_assert_cmpfloat(pdf_preview_point_align(w.app, 1, 10), ==, -1.0);
    g_assert_false(pdf_preview_page_at(w.app, pic.x + 30, pic.y + 50, &page, &px, &py));
    preview_state_set_raw(w.app, FALSE);
    preview_state_set_detected(w.app, FILE_KIND_TEXT, NULL, NULL);
    g_assert_false(pdf_preview_jump(w.app, 1));
    g_assert_false(pdf_preview_show_point(w.app, 1, 10, 0));
    g_assert_false(pdf_preview_page_at(w.app, pic.x + 30, pic.y + 50, &page, &px, &py));
    preview_state_set_detected(w.app, FILE_KIND_PDF, NULL, NULL);
    g_ptr_array_unref(pics);
    g_array_unref(offsets);
    world_free(&w);
}

static void test_text_mode(void) {
    if (no_display()) return;
    g_setenv("LANGUAGE", "C", TRUE);
    World w = world_new();
    the_world = &w;
    make_pdf(&w, "doc.pdf", 3, 20, 1, "Titled", NULL, TRUE);
    show(&w, "doc.pdf", TRUE);
    wait_text(&w, "--- Page 3 of 3 ---");
    gchar* text = buffer_text(&w);
    g_assert_nonnull(strstr(text, "Titled (doc.pdf)\n"));
    g_assert_nonnull(strstr(text, "  •  3 pages  •  "));
    g_assert_nonnull(strstr(text, "  [text mode, press m for rendered pages]\n\n--- Page 1 of 3 ---\n\nText of page 1."));
    g_assert_nonnull(strstr(text, "--- Page 2 of 3 ---\n\n(no text on this page)\n\n\n"));
    g_assert_nonnull(strstr(text, "naïve façade"));
    g_assert_null(strstr(text, "Text shown up to"));
    g_free(text);
    g_assert_null(g_object_get_data(G_OBJECT(w.app->buffer), "minimap_paged"));
    GPtrArray* pics = pictures(&w, NULL);
    g_assert_cmpuint(pics->len, ==, 0);
    g_ptr_array_unref(pics);
    gint64 end = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    while (tagbar_rows(&w) < 4 && g_get_monotonic_time() < end) g_main_context_iteration(NULL, TRUE);
    g_assert_cmpuint(tagbar_rows(&w), ==, 4);

    /* 64 KB of text at most, cut at a character boundary */
    make_pdf(&w, "long.pdf", 30, 700, -1, NULL, NULL, FALSE);
    show(&w, "long.pdf", TRUE);
    wait_text(&w, "(first 64 KB) ]");
    text = buffer_text(&w);
    g_assert_true(g_utf8_validate(text, -1, NULL));
    const gchar* cut = strstr(text, "[ Text shown up to page ");
    gint shown = atoi(cut + strlen("[ Text shown up to page "));
    g_assert_cmpint(shown, >, 1);
    g_assert_cmpint(shown, <, 30);
    gchar* last = g_strdup_printf("--- Page %d of 30 ---", shown);
    gchar* after = g_strdup_printf("--- Page %d of 30 ---", shown + 1);
    g_assert_nonnull(strstr(text, last));
    g_assert_null(strstr(text, after));
    /* the pages' text is 64 KB, the last page cut (with the page headers
     * and blank lines around, under 40 bytes a page) */
    const gchar* first = strstr(text, "--- Page 1 of 30 ---");
    g_assert_nonnull(first);
    gsize span = (gsize)(cut - first);
    g_assert_cmpuint(span, >=, 64 * 1024);
    g_assert_cmpuint(span, <, 64 * 1024 + 40 * (gsize)shown);
    g_free(last);
    g_free(after);
    g_free(text);
    /* The bar offers the rest */
    gchar* dump = NULL;
    GtkWidget* label = gtk_widget_get_first_child(gtk_widget_get_first_child(w.top));
    dump = g_strdup(gtk_label_get_text(GTK_LABEL(label)));
    g_assert_nonnull(strstr(dump, "of 30 pages"));
    g_free(dump);
    world_free(&w);
}

/* The bar's "Load Whole File" button */
static GtkWidget* load_button(World* w) {
    GtkWidget* bar = gtk_widget_get_first_child(w->top);
    for (GtkWidget* c = gtk_widget_get_first_child(bar); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (GTK_IS_BUTTON(c)) return c;
    }
    return NULL;
}

static void test_many_pages(void) {
    if (no_display()) return;
    g_setenv("LANGUAGE", "C", TRUE);
    World w = world_new();
    the_world = &w;
    make_pdf(&w, "many.pdf", 23, 5, -1, NULL, NULL, FALSE);
    show(&w, "many.pdf", FALSE);
    wait_text(&w, "[ Showing first 20 of 23 pages • press m for the extracted text ]\n\n");
    gchar* text = buffer_text(&w);
    g_assert_nonnull(strstr(text, "─── Page 20 of 23 ───"));
    g_assert_null(strstr(text, "─── Page 21 of 23 ───"));
    g_free(text);
    GPtrArray* pics = pictures(&w, NULL);
    g_assert_cmpuint(pics->len, ==, 20);
    g_ptr_array_unref(pics);
    GtkWidget* bar = gtk_widget_get_first_child(w.top);
    g_assert_true(gtk_widget_get_visible(bar));
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(gtk_widget_get_first_child(bar))), ==,
                    "Partial preview: 20 of 23 pages shown");
    /* Whole: every page, no notice, no bar */
    gint stale = w.stale;
    g_signal_emit_by_name(load_button(&w), "clicked");
    g_assert_cmpint(w.stale, ==, stale + 1);
    show(&w, "many.pdf", FALSE);
    wait_text(&w, "─── Page 23 of 23 ───");
    text = buffer_text(&w);
    g_assert_null(strstr(text, "Showing first"));
    g_free(text);
    g_assert_false(gtk_widget_get_visible(bar));
    world_free(&w);
}

static void test_errors(void) {
    if (no_display()) return;
    g_setenv("LANGUAGE", "C", TRUE);
    World w = world_new();
    the_world = &w;
    show(&w, "missing.pdf", FALSE);
    wait_text(&w, "[ Cannot open PDF: missing.pdf (");
    gchar* empty = in_dir(&w, "empty.pdf");
    g_file_set_contents(empty, "", 0, NULL);
    g_free(empty);
    show(&w, "empty.pdf", FALSE);
    wait_text(&w, "[ Cannot open PDF: empty.pdf (");
    gchar* text = buffer_text(&w);
    g_assert_true(g_str_has_prefix(text, "[ Cannot open PDF: empty.pdf ("));
    g_assert_true(g_str_has_suffix(text, ") ]"));
    g_free(text);
    /* A second preview drops the first */
    make_pdf(&w, "a.pdf", 2, 5, -1, "First", NULL, FALSE);
    make_pdf(&w, "b.pdf", 1, 5, -1, "Second", NULL, FALSE);
    show(&w, "a.pdf", FALSE);
    show(&w, "b.pdf", FALSE);
    wait_text(&w, "Second (b.pdf)");
    spin(300);
    text = buffer_text(&w);
    g_assert_null(strstr(text, "First"));
    g_assert_nonnull(strstr(text, "─── Page 1 of 1 ───"));
    g_free(text);
    /* PostScript (through gs when there is one), broken PostScript and DVI */
    gchar* bad = in_dir(&w, "bad.ps");
    g_file_set_contents(bad, "%!PS-Adobe-3.0\n{ { garbage ) showpage\n", -1, NULL);
    g_free(bad);
    show(&w, "bad.ps", FALSE);
    wait_text(&w, "[ Cannot preview bad.ps: ");
    gchar* dvi = in_dir(&w, "bad.dvi");
    g_file_set_contents(dvi, "\367\002\001\203\222\300\034;\000\000\000\000garbage", 24, NULL);
    g_free(dvi);
    show(&w, "bad.dvi", FALSE);
    wait_text(&w, "[ Cannot preview bad.dvi: ");
    /* The source of a PostScript file in text mode */
    show(&w, "bad.ps", TRUE);
    wait_text(&w, "--- Page 1 of 1 ---\n\n%!PS-Adobe-3.0\n{ { garbage ) showpage\n");
    text = buffer_text(&w);
    g_assert_nonnull(strstr(text, "bad.ps\nPostScript  •  1 page  •  "));
    g_free(text);
    gchar* gs = g_find_program_in_path("gs");
    if (gs != NULL) {
        gchar* path = in_dir(&w, "pic.ps");
        cairo_surface_t* s = cairo_ps_surface_create(path, 300, 400);
        cairo_t* cr = cairo_create(s);
        for (gint p = 0; p < 2; p++) {
            cairo_rectangle(cr, 20, 20, 100, 100);
            cairo_fill(cr);
            cairo_show_page(cr);
        }
        cairo_destroy(cr);
        cairo_surface_destroy(s);
        show(&w, "pic.ps", FALSE);
        wait_text(&w, "─── Page 2 of 2 ───");
        text = buffer_text(&w);
        g_assert_nonnull(strstr(text, "pic.ps\nPostScript  •  2 pages  •  "));
        g_free(text);
        g_free(path);
        g_free(gs);
    }
    world_free(&w);
}

static void test_refit(void) {
    if (no_display()) return;
    World w = world_new();
    the_world = &w;
    make_pdf(&w, "doc.pdf", 1, 5, -1, NULL, NULL, FALSE);
    show(&w, "doc.pdf", FALSE);
    wait_text(&w, "─── Page 1 of 1 ───");
    spin(300);
    w.stale = 0;
    pdf_preview_refit(w.app); /* the same width */
    g_assert_cmpint(w.stale, ==, 0);
    /* Wider: the watch's timer asks for a new preview */
    gtk_widget_set_size_request(gtk_widget_get_ancestor(w.view, GTK_TYPE_SCROLLED_WINDOW), 1300, -1);
    gint64 end = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    while (w.stale == 0 && g_get_monotonic_time() < end) g_main_context_iteration(NULL, TRUE);
    g_assert_cmpint(w.stale, ==, 1);
    pdf_preview_refit(w.app);
    g_assert_cmpint(w.stale, ==, 2);
    /* Raw: no refit */
    preview_state_set_raw(w.app, TRUE);
    pdf_preview_refit(w.app);
    g_assert_cmpint(w.stale, ==, 2);
    preview_state_set_raw(w.app, FALSE);
    /* Rendered at that width: nothing more */
    show(&w, "doc.pdf", FALSE);
    pdf_preview_refit(w.app);
    g_assert_cmpint(w.stale, ==, 2);
    wait_text(&w, "─── Page 1 of 1 ───");
    world_free(&w);
}

#else /* !HAVE_POPPLER */

static void test_disabled(void) {
    if (no_display()) return;
    g_setenv("LANGUAGE", "C", TRUE);
    World w = world_new();
    the_world = &w;
    w.app->preview_cancellable = g_cancellable_new();
    GCancellable* old = g_object_ref(w.app->preview_cancellable);
    show(&w, "doc.pdf", FALSE);
    g_assert_true(g_cancellable_is_cancelled(old));
    g_assert_null(w.app->preview_cancellable);
    g_object_unref(old);
    gchar* text = buffer_text(&w);
    g_assert_cmpstr(text, ==, "[ PDF preview disabled for doc.pdf:\n  install libpoppler-glib-dev then rebuild (make). ]");
    g_free(text);
    gint page = -1;
    gdouble px = 0, py = 0;
    g_assert_false(pdf_preview_jump(w.app, 1));
    g_assert_false(pdf_preview_show_point(w.app, 0, 0, 0));
    g_assert_cmpfloat(pdf_preview_point_align(w.app, 0, 0), ==, -1.0);
    g_assert_false(pdf_preview_page_at(w.app, 0, 0, &page, &px, &py));
    g_assert_cmpint(page, ==, -1);
    pdf_preview_refit(w.app);
    g_assert_cmpint(w.stale, ==, 0);
    world_free(&w);
}

#endif

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    /* PostScript conversions are cached in a folder of the test's own */
    gchar* cache = g_dir_make_tmp("test-pdf-cache-XXXXXX", NULL);
    g_setenv("XDG_CACHE_HOME", cache, TRUE);
    g_test_init(&argc, &argv, NULL);
#ifdef HAVE_POPPLER
    /* First: the viewport is watched once per process (the first preview's) */
    g_test_add_func("/pdf/refit", test_refit);
    g_test_add_func("/pdf/pages", test_pages);
    g_test_add_func("/pdf/navigation", test_navigation);
    g_test_add_func("/pdf/text_mode", test_text_mode);
    g_test_add_func("/pdf/many_pages", test_many_pages);
    g_test_add_func("/pdf/errors", test_errors);
#else
    g_test_add_func("/pdf/disabled", test_disabled);
#endif
    int status = g_test_run();
    gchar* cmd = g_strdup_printf("rm -rf '%s'", cache);
    if (system(cmd) != 0) status = 1;
    g_free(cmd);
    g_free(cache);
    return status;
}
