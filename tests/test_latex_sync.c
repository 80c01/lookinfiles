/* Unit tests of latex_sync (rust/lookin/src/latex/latex_sync.rs): the
 * cursor of a focused .tex tab followed (after a pause, "synctex view" run
 * in the PDF's folder, its place shown then again while the pages settle),
 * not without SyncTeX data, for a raw preview, for an unfocused tab or a
 * .txt tab; the same line not asked again but shown; after a compilation
 * the line asked again (keeping the place's height in the preview) and the
 * preview's changes followed; Ctrl+Click on the preview ("synctex edit",
 * the source opened at the line and followed; no Ctrl, Shift, outside a
 * page: nothing); free at any time. A fake "synctex" is first in PATH;
 * the preview is the real PDF preview (pdf.h) of a PDF of ten pages drawn
 * with cairo: a place shown is seen at its height in the preview
 * (pdf_preview_point_align()), a click is put on a page's picture;
 * gtk_event_controller_get_current_event_state() (the Ctrl key) is
 * wrapped; the source opens in its tab with the real editor_open_at().
 * Without poppler only the synctex runs are checked. Needs a display
 * (GTK): skipped without one. */
#include "latex/latex_sync.h"
#include "preview/pdf.h"
#include "preview/preview_state.h"
#include "editor/editor.h"
#include "latex/latex_synctex.h"
#include "display_test.h"
#include <cairo-pdf.h>
#include <math.h>
#include <glib/gstdio.h>
#include <string.h>

static gchar* dir;
static gchar* log_path;
static GdkModifierType mods;
static AppData* app;
static EditorTab tabs[2];

GdkModifierType __wrap_gtk_event_controller_get_current_event_state(GtkEventController* c);
GdkModifierType __wrap_gtk_event_controller_get_current_event_state(GtkEventController* c) {
    (void)c;
    return mods;
}

static const gchar* FAKE =
    "#!/bin/sh\n"
    "echo \"$*\" >> \"$SYNCTEX_LOG\"\n"
    "[ \"$PWD\" = \"$SYNC_DIR\" ] || echo \"wrong folder $PWD\" >> \"$SYNCTEX_LOG\"\n"
    "if [ \"$1\" = view ]; then\n"
    "  line=${3%%:*}\n"
    "  echo 'SyncTeX result begin'; echo 'Output:x'\n"
    "  echo \"Page:$((line + 1))\"; echo 'x:1'; echo \"y:$((line * 10)).5\"; echo 'SyncTeX result end'\n"
    "else\n"
    "  echo 'SyncTeX result begin'; echo 'Output:x'; echo 'Input:./ch.tex'; echo 'Line:7'\n"
    "  echo 'SyncTeX result end'\n"
    "fi\n";

static gchar* in_dir(const gchar* name) {
    return g_build_filename(dir, name, NULL);
}

static void write_file(const gchar* name, const gchar* text) {
    gchar* path = in_dir(name);
    g_assert_true(g_file_set_contents(path, text, -1, NULL));
    g_free(path);
}

/* The synctex runs logged since the last call ('' none), the log emptied */
static gchar* runs(void) {
    gchar* text = NULL;
    if (!g_file_get_contents(log_path, &text, NULL, NULL)) return g_strdup("");
    g_unlink(log_path);
    gchar** parts = g_strsplit(text, dir, -1);
    gchar* out = g_strjoinv("D", parts);
    g_strfreev(parts);
    g_free(text);
    return out;
}

/* The place's height in the preview's view (-1: not on screen) */
static gdouble height_of(gint page, gdouble y) {
    return pdf_preview_point_align(app, page, y);
}

/* The preview scrolled to its top (a place shown later moves it) */
static void scroll_top(void) {
    gtk_adjustment_set_value(gtk_scrollable_get_vadjustment(GTK_SCROLLABLE(app->text_view)), 0);
}

/* The height in the visible text of a point put at height align of the
 * scroll range (the view's top margin is in the range, not in the text) */
static gdouble seen_at(gdouble align) {
    GtkAdjustment* vadj = gtk_scrollable_get_vadjustment(GTK_SCROLLABLE(app->text_view));
    GdkRectangle visible;
    gtk_text_view_get_visible_rect(GTK_TEXT_VIEW(app->text_view), &visible);
    gdouble page = gtk_adjustment_get_page_size(vadj);
    return (gtk_adjustment_get_value(vadj) + align * page - visible.y) / visible.height;
}

/* Spin until the place (page, y) is shown at height align of the preview
 * (at most 5 s); without poppler, a moment */
static void wait_shown(gint page, gdouble y, gdouble align) {
#ifdef HAVE_POPPLER
    gint64 end = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    while (fabs(height_of(page, y) - seen_at(align)) > 0.005 && g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
    g_assert_cmpfloat_with_epsilon(height_of(page, y), seen_at(align), 0.005);
#else
    (void)page;
    (void)y;
    (void)align;
    gint64 end = g_get_monotonic_time() + 300 * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
#endif
}

/* Spin until a synctex run is logged (at most 5 s) */
static void wait_run(void) {
    gint64 end = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    while (!g_file_test(log_path, G_FILE_TEST_EXISTS) && g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

/* The main loop spun for ms (nothing expected meanwhile) */
static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

/* doc.pdf: ten A4 pages */
static void make_pdf(void) {
    gchar* path = in_dir("doc.pdf");
    cairo_surface_t* s = cairo_pdf_surface_create(path, 595, 842);
    cairo_t* cr = cairo_create(s);
    for (gint p = 0; p < 10; p++) {
        cairo_rectangle(cr, 50, 50 + p * 60, 200, 40);
        cairo_fill(cr);
        cairo_show_page(cr);
    }
    cairo_destroy(cr);
    cairo_surface_finish(s);
    cairo_surface_destroy(s);
    g_free(path);
}

/* The preview's buffer text */
static gchar* preview_text(void) {
    GtkTextIter a, b;
    gtk_text_buffer_get_bounds(app->buffer, &a, &b);
    return gtk_text_buffer_get_text(app->buffer, &a, &b, FALSE);
}

static GtkWidget* win;

static void setup(void) {
    dir = g_dir_make_tmp("test-latex-sync-XXXXXX", NULL);
    gchar* bin = in_dir("bin");
    g_mkdir(bin, 0700);
    gchar* fake = g_build_filename(bin, "synctex", NULL);
    g_assert_true(g_file_set_contents(fake, FAKE, -1, NULL));
    g_chmod(fake, 0755);
    gchar* path = g_strdup_printf("%s:%s", bin, g_getenv("PATH"));
    g_setenv("PATH", path, TRUE);
    log_path = in_dir("log");
    g_setenv("SYNCTEX_LOG", log_path, TRUE);
    g_setenv("SYNC_DIR", dir, TRUE);
    g_free(path);
    g_free(fake);
    g_free(bin);
    write_file("doc.tex", "x");
    write_file("ch.tex", "x");
    make_pdf();
    write_file("doc.synctex.gz", "x");
    write_file("plain.pdf", "x");

    app = g_new0(AppData, 1);
    GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    static const gchar* const NAMES[] = {"doc.tex", "ch.tex"};
    for (gint i = 0; i < 2; i++) {
        memset(&tabs[i], 0, sizeof tabs[i]);
        tabs[i].path = in_dir(NAMES[i]);
        tabs[i].buffer = gtk_text_buffer_new(NULL);
        gtk_text_buffer_set_text(tabs[i].buffer, "a\nb\nc\nd\ne\nf\ng\nh\ni\nj", -1);
        tabs[i].view = gtk_text_view_new_with_buffer(tabs[i].buffer);
        GtkWidget* sw = gtk_scrolled_window_new();
        gtk_widget_set_size_request(sw, 100, 300);
        gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(sw), tabs[i].view);
        /* a page of a notebook of its own (editor_open_at() shows it) */
        GtkWidget* nb = gtk_notebook_new();
        gtk_notebook_set_show_tabs(GTK_NOTEBOOK(nb), FALSE);
        gtk_notebook_set_show_border(GTK_NOTEBOOK(nb), FALSE);
        gtk_notebook_append_page(GTK_NOTEBOOK(nb), sw, NULL);
        tabs[i].nb = nb;
        tabs[i].container = sw;
        gtk_box_append(GTK_BOX(box), nb);
        app->editors = g_list_append(app->editors, &tabs[i]);
    }
    app->text_view = gtk_text_view_new();
    app->buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(app->text_view));
    GtkWidget* preview = gtk_scrolled_window_new();
    gtk_widget_set_size_request(preview, 300, 300);
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(preview), app->text_view);
    gtk_box_append(GTK_BOX(box), preview);
    win = display_test_window(box);
    /* Laid out: the views have their height */
    gint64 end = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    for (GdkRectangle r = {0}; r.height == 0 && g_get_monotonic_time() < end;) {
        g_main_context_iteration(NULL, FALSE);
        gtk_text_view_get_visible_rect(GTK_TEXT_VIEW(tabs[1].view), &r);
    }
    app->window = GTK_WINDOW(win);
    /* The PDF previewed, its ten pages shown */
    gchar* pdf = in_dir("doc.pdf");
    preview_state_set_file(app, pdf, "doc.pdf");
    preview_state_set_detected(app, FILE_KIND_PDF, NULL, NULL);
    render_pdf_preview(app, "doc.pdf", pdf);
    g_free(pdf);
#ifdef HAVE_POPPLER
    end = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    gchar* text = preview_text();
    while (strstr(text, "Page 10 of 10") == NULL && g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
        g_free(text);
        text = preview_text();
    }
    g_assert_nonnull(strstr(text, "Page 10 of 10"));
    g_free(text);
    spin(100); /* laid out */
#endif
    scroll_top();
}

static void teardown(void) {
    latex_sync_free(app);
    spin(50);
    if (app->preview_cancellable != NULL) g_cancellable_cancel(app->preview_cancellable);
    spin(50);
    gtk_window_destroy(GTK_WINDOW(win));
    for (gint i = 0; i < 2; i++) {
        g_clear_object(&tabs[i].buffer);
        g_free(tabs[i].path);
    }
    g_clear_object(&app->preview_cancellable);
    preview_state_set_file(app, NULL, NULL);
    g_free(app->preview_state);
    g_list_free(app->editors);
    g_free(app);
    gchar* cmd = g_strdup_printf("rm -rf '%s'", dir);
    g_assert_cmpint(system(cmd), ==, 0);
    g_free(cmd);
    g_free(dir);
    g_free(log_path);
}

static void move_to(gint tab, gint line) {
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_line(tabs[tab].buffer, &it, line);
    gtk_text_buffer_place_cursor(tabs[tab].buffer, &it);
}

static void focus(gint tab) {
    gtk_widget_grab_focus(tabs[tab].view);
    gint64 end = g_get_monotonic_time() + 2 * G_USEC_PER_SEC;
    while (!gtk_widget_has_focus(tabs[tab].view) && g_get_monotonic_time() < end) g_main_context_iteration(NULL, FALSE);
    g_assert_true(gtk_widget_has_focus(tabs[tab].view));
}

/* The height of line in the tab's view as cursor_align() reckons it */
static gdouble line_align(gint tab, gint line) {
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_line(tabs[tab].buffer, &it, line);
    GdkRectangle visible, at;
    gtk_text_view_get_visible_rect(GTK_TEXT_VIEW(tabs[tab].view), &visible);
    gtk_text_view_get_iter_location(GTK_TEXT_VIEW(tabs[tab].view), &it, &at);
    g_assert_cmpint(visible.height, >, 0);
    return CLAMP((gdouble)(at.y - visible.y) / visible.height, 0.0, 1.0);
}

/* The place of line (the fake: page line + 1 from 0, y 10 * (line + 1) + 0.5)
 * shown at the height of the line in the tab's view */
static void wait_line_shown(gint tab, gint line) {
    wait_shown(line + 1, (line + 1) * 10 + 0.5, line_align(tab, line));
}

/* The preview not scrolled for a while (it was at its top) */
static void still_at_top(gint ms) {
    spin(ms);
    g_assert_cmpfloat(gtk_adjustment_get_value(gtk_scrollable_get_vadjustment(GTK_SCROLLABLE(app->text_view))), ==, 0);
}

static void test_cursor_followed(void) {
    if (no_display()) return;
    setup();
    latex_sync_init(app);
    latex_sync_init(app); /* once */
    g_assert_nonnull(app->latex_sync);
    focus(1); /* the first view may have the focus already */
    focus(0);
    move_to(0, 3);
    wait_run();
    wait_line_shown(0, 3);
    gchar* r = runs();
    g_assert_cmpstr(r, ==, "view -i 4:0:D/doc.tex -o D/doc.pdf\n");
    g_free(r);

    /* The same line: shown again, not asked */
    scroll_top();
    move_to(0, 4);
    move_to(0, 3);
    wait_line_shown(0, 3);
    spin(250);
    r = runs();
    g_assert_cmpstr(r, ==, "");
    g_free(r);

    /* Not focused: the tab that has the cursor is not followed */
    scroll_top();
    move_to(1, 2);
    still_at_top(300);
    r = runs();
    g_assert_cmpstr(r, ==, "");
    g_free(r);
    teardown();
}

static void test_not_followed(void) {
    if (no_display()) return;
    setup();
    latex_sync_init(app);
    focus(1);
    focus(0);
    /* No SyncTeX data */
    gchar* plain = in_dir("plain.pdf");
    preview_state_set_file(app, plain, "plain.pdf");
    g_free(plain);
    move_to(0, 5);
    still_at_top(300);
    /* Raw */
    gchar* pdf = in_dir("doc.pdf");
    preview_state_set_file(app, pdf, "doc.pdf");
    g_free(pdf);
    preview_state_set_raw(app, TRUE);
    move_to(0, 6);
    still_at_top(300);
    preview_state_set_raw(app, FALSE);
    /* Not a .tex file */
    g_free(tabs[0].path);
    tabs[0].path = in_dir("notes.txt");
    focus(1);
    focus(0);
    move_to(0, 2);
    still_at_top(300);
    gchar* r = runs();
    g_assert_cmpstr(r, ==, "");
    g_free(r);
    teardown();
}

static void test_after_build(void) {
    if (no_display()) return;
    setup();
    latex_sync_init(app);
    latex_sync_after_build(app); /* nothing followed yet, no tab: no run */
    still_at_top(200);
    gchar* r = runs();
    g_assert_cmpstr(r, ==, "");
    g_free(r);
    app->last_focused_editor = &tabs[1];
    move_to(1, 1);
    latex_sync_after_build(app); /* follows the last tab, asks at once */
    wait_run();
    wait_line_shown(1, 1);
    r = runs();
    g_assert_cmpstr(r, ==, "view -i 2:0:D/ch.tex -o D/doc.pdf\n");
    g_free(r);
#ifdef HAVE_POPPLER
    /* Again on the same line: forced, the place kept at its height (the
     * preview scrolled meanwhile: shown there again) */
    g_assert_true(pdf_preview_show_point(app, 2, 20.5, 0.6));
    gdouble keep = height_of(2, 20.5);
    g_assert_cmpfloat(keep, >, 0.5);
    latex_sync_after_build(app);
    scroll_top();
    wait_run();
    wait_shown(2, 20.5, keep);
    r = runs();
    g_assert_cmpstr(r, ==, "view -i 2:0:D/ch.tex -o D/doc.pdf\n");
    g_free(r);
    /* The preview's changes are followed: the place shown again */
    spin(500); /* the settling shows done */
    scroll_top();
    GtkTextIter end;
    gtk_text_buffer_get_end_iter(app->buffer, &end);
    gtk_text_buffer_insert(app->buffer, &end, "page\n", -1);
    wait_shown(2, 20.5, keep);
#endif
    teardown();
}

static void press(gint x, gint y) {
    for (guint i = 0;; i++) {
        GListModel* list = gtk_widget_observe_controllers(app->text_view);
        GObject* c = g_list_model_get_item(list, i);
        g_object_unref(list);
        g_assert_nonnull(c);
        g_object_unref(c);
        if (GTK_IS_GESTURE_CLICK(c)) {
            g_signal_emit_by_name(c, "pressed", 1, (gdouble)x, (gdouble)y);
            return;
        }
    }
}

static void test_ctrl_click(void) {
    if (no_display()) return;
#ifndef HAVE_POPPLER
    g_test_skip("no PDF pages without poppler");
    return;
#else
    setup();
    latex_sync_attach_preview(app); /* not initialised: nothing */
    g_assert_null(app->latex_sync);
    latex_sync_init(app);
    latex_sync_attach_preview(app);
    focus(1);
    focus(0); /* doc.tex followed */
    /* A point of the second page's picture (its left half), in the view's
     * coordinates, and that point in PDF points */
    g_assert_true(pdf_preview_show_point(app, 1, 0, 0.1));
    GtkTextIter it;
    gtk_text_buffer_get_start_iter(app->buffer, &it);
    gint n = 0;
    GdkPaintable* picture = NULL;
    do {
        GdkPaintable* p = gtk_text_iter_get_paintable(&it);
        if (p != NULL && g_object_get_data(G_OBJECT(p), "pdf-page-scale") != NULL && n++ == 1) picture = p;
    } while (picture == NULL && gtk_text_iter_forward_char(&it));
    g_assert_nonnull(picture);
    const gdouble* scale = g_object_get_data(G_OBJECT(picture), "pdf-page-scale");
    GdkRectangle r;
    gtk_text_view_get_iter_location(GTK_TEXT_VIEW(app->text_view), &it, &r);
    gint bx = r.x + 20, by = r.y + r.height - gdk_paintable_get_intrinsic_height(picture) + 30;
    gint x = 0, y = 0;
    gtk_text_view_buffer_to_window_coords(GTK_TEXT_VIEW(app->text_view), GTK_TEXT_WINDOW_WIDGET, bx, by, &x, &y);
    gdouble py = 30 / *scale;
    gchar* pdf = in_dir("doc.pdf");
    gchar* arg = latex_synctex_edit_arg(1, 20 / *scale, py, pdf);
    g_free(pdf);
    gchar* want_edit = g_strdup_printf("edit -o %s\n", arg);
    g_free(arg);
    gchar* parts_dir = g_strdup(dir);
    gchar** parts = g_strsplit(want_edit, parts_dir, -1);
    g_free(want_edit);
    want_edit = g_strjoinv("D", parts);
    g_strfreev(parts);
    g_free(parts_dir);

    /* No Ctrl, Ctrl+Shift, outside the pages: nothing */
    mods = 0;
    press(x, y);
    mods = GDK_CONTROL_MASK | GDK_SHIFT_MASK;
    press(x, y);
    mods = GDK_CONTROL_MASK;
    press(5, 5); /* the header */
    spin(200);
    gchar* runs_text = runs();
    g_assert_cmpstr(runs_text, ==, "");
    g_free(runs_text);
    press(x, y);
    /* ch.tex opened at line 6 (the real editor_open_at()) */
    GtkTextIter at;
    gint64 until = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    do {
        g_main_context_iteration(NULL, FALSE);
        gtk_text_buffer_get_iter_at_mark(tabs[1].buffer, &at, gtk_text_buffer_get_insert(tabs[1].buffer));
    } while (gtk_text_iter_get_line(&at) != 6 && g_get_monotonic_time() < until);
    g_assert_cmpint(gtk_text_iter_get_line(&at), ==, 6);
    g_assert_cmpint(gtk_text_iter_get_line_offset(&at), ==, 0);
    g_assert_true(app->last_focused_editor == &tabs[1]);
    gchar* rr = runs();
    g_assert_cmpstr(rr, ==, want_edit);
    g_free(rr);
    g_free(want_edit);
    /* ch.tex is followed now (doc.tex had the focus): a compilation asks
     * for its cursor's line (7, where the click opened it), at the height
     * of the place clicked */
    g_assert_true(pdf_preview_show_point(app, 1, py, 0.4));
    gdouble keep = height_of(1, py);
    g_assert_cmpfloat(keep, >, 0.3);
    latex_sync_after_build(app);
    wait_run();
    wait_shown(7, 70.5, keep);
    rr = runs();
    g_assert_cmpstr(rr, ==, "view -i 7:0:D/ch.tex -o D/doc.pdf\n");
    g_free(rr);
    /* Freed while a click's run is under way: ch.tex not opened again */
    spin(500); /* the settling shows done */
    move_to(1, 0);
    mods = GDK_CONTROL_MASK;
    press(x, y);
    latex_sync_free(app);
    g_assert_null(app->latex_sync);
    spin(300);
    gtk_text_buffer_get_iter_at_mark(tabs[1].buffer, &at, gtk_text_buffer_get_insert(tabs[1].buffer));
    g_assert_cmpint(gtk_text_iter_get_line(&at), ==, 0);
    latex_sync_free(app);
    latex_sync_free(NULL);
    teardown();
#endif
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/latex_sync/cursor_followed", test_cursor_followed);
    g_test_add_func("/latex_sync/not_followed", test_not_followed);
    g_test_add_func("/latex_sync/after_build", test_after_build);
    g_test_add_func("/latex_sync/ctrl_click", test_ctrl_click);
    return g_test_run();
}
