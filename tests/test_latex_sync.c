/* Unit tests of latex_sync (rust/lookin/src/latex/latex_sync.rs): the
 * cursor of a focused .tex tab followed (after a pause, "synctex view" run
 * in the PDF's folder, its place shown then again while the pages settle),
 * not without SyncTeX data, for a raw preview, for an unfocused tab or a
 * .txt tab; the same line not asked again but shown; after a compilation
 * the line asked again (keeping the place's height in the preview) and the
 * preview's changes followed; Ctrl+Click on the preview ("synctex edit",
 * the source opened at the line and followed; no Ctrl, Shift, outside a
 * page: nothing); free at any time. A fake "synctex" is first in PATH;
 * pdf_preview_show_point / point_align / page_at and
 * gtk_event_controller_get_current_event_state() (the Ctrl key) are
 * wrapped; the source opens in its tab with the real editor_open_at().
 * Needs a display (GTK): skipped without one. */
#include "latex/latex_sync.h"
#include "preview/pdf.h"
#include "preview/preview_state.h"
#include "editor/editor.h"
#include "display_test.h"
#include <glib/gstdio.h>
#include <string.h>

static GString* calls;
static gchar* dir;
static gchar* log_path;
static GdkModifierType mods;
static AppData* app;
static EditorTab tabs[2];

gboolean __wrap_pdf_preview_show_point(AppData* a, gint page, gdouble y, gdouble align);
gboolean __wrap_pdf_preview_show_point(AppData* a, gint page, gdouble y, gdouble align) {
    (void)a;
    g_string_append_printf(calls, "[show %d %.1f %.2f]", page, y, align);
    return TRUE;
}

gdouble __wrap_pdf_preview_point_align(AppData* a, gint page, gdouble y);
gdouble __wrap_pdf_preview_point_align(AppData* a, gint page, gdouble y) {
    (void)a;
    g_string_append_printf(calls, "[align %d %.1f]", page, y);
    return 0.75;
}

gboolean __wrap_pdf_preview_page_at(AppData* a, gint x, gint y, gint* page, gdouble* px, gdouble* py);
gboolean __wrap_pdf_preview_page_at(AppData* a, gint x, gint y, gint* page, gdouble* px, gdouble* py) {
    (void)a;
    (void)x;
    if (y > 1000) return FALSE;
    *page = 1;
    *px = 10.5;
    *py = 20.25;
    return TRUE;
}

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

/* Spin until calls holds want (at most 5 s) */
static void wait_calls(const gchar* want) {
    gint64 end = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    while (strcmp(calls->str, want) != 0 && g_get_monotonic_time() < end) g_main_context_iteration(NULL, FALSE);
    g_assert_cmpstr(calls->str, ==, want);
    g_string_truncate(calls, 0);
}

/* The main loop spun for ms (nothing expected meanwhile) */
static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

static GtkWidget* win;

static void setup(void) {
    calls = g_string_new(NULL);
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
    write_file("doc.pdf", "x");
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
    gtk_box_append(GTK_BOX(box), app->text_view);
    win = display_test_window(box);
    /* Laid out: the views have their height */
    gint64 end = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    for (GdkRectangle r = {0}; r.height == 0 && g_get_monotonic_time() < end;) {
        g_main_context_iteration(NULL, FALSE);
        gtk_text_view_get_visible_rect(GTK_TEXT_VIEW(tabs[1].view), &r);
    }
    app->window = GTK_WINDOW(win);
    gchar* pdf = in_dir("doc.pdf");
    preview_state_set_file(app, pdf, "doc.pdf");
    g_free(pdf);
}

static void teardown(void) {
    latex_sync_free(app);
    spin(50);
    gtk_window_destroy(GTK_WINDOW(win));
    for (gint i = 0; i < 2; i++) {
        g_clear_object(&tabs[i].buffer);
        g_free(tabs[i].path);
    }
    preview_state_set_file(app, NULL, NULL);
    g_free(app->preview_state);
    g_list_free(app->editors);
    g_free(app);
    gchar* cmd = g_strdup_printf("rm -rf '%s'", dir);
    g_assert_cmpint(system(cmd), ==, 0);
    g_free(cmd);
    g_free(dir);
    g_free(log_path);
    g_string_free(calls, TRUE);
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

/* The place of line shown 4 times (then as the pages settle), at the
 * height of the line in the tab's view as cursor_align() reckons it */
static gchar* show_line(gint tab, gint line) {
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_line(tabs[tab].buffer, &it, line);
    GdkRectangle visible, at;
    gtk_text_view_get_visible_rect(GTK_TEXT_VIEW(tabs[tab].view), &visible);
    gtk_text_view_get_iter_location(GTK_TEXT_VIEW(tabs[tab].view), &it, &at);
    g_assert_cmpint(visible.height, >, 0);
    gdouble align = CLAMP((gdouble)(at.y - visible.y) / visible.height, 0.0, 1.0);
    /* The fake: page line + 1 (from 1), y 10 * line + 0.5 (lines from 1) */
    gchar* one = g_strdup_printf("[show %d %d.5 %.2f]", line + 1, (line + 1) * 10, align);
    gchar* all = g_strconcat(one, one, one, one, NULL);
    g_free(one);
    return all;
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
    gchar* want = show_line(0, 3);
    wait_calls(want);
    g_free(want);
    gchar* r = runs();
    g_assert_cmpstr(r, ==, "view -i 4:0:D/doc.tex -o D/doc.pdf\n");
    g_free(r);

    /* The same line: shown again, not asked */
    move_to(0, 4);
    move_to(0, 3);
    spin(250);
    g_assert_true(g_str_has_prefix(calls->str, "[show 4 40.5"));
    g_string_truncate(calls, 0);
    r = runs();
    g_assert_cmpstr(r, ==, "");
    g_free(r);

    /* Not focused: the tab that has the cursor is not followed */
    move_to(1, 2);
    spin(300);
    g_assert_cmpstr(calls->str, ==, "");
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
    spin(300);
    /* Raw */
    gchar* pdf = in_dir("doc.pdf");
    preview_state_set_file(app, pdf, "doc.pdf");
    g_free(pdf);
    preview_state_set_raw(app, TRUE);
    move_to(0, 6);
    spin(300);
    preview_state_set_raw(app, FALSE);
    /* Not a .tex file */
    g_free(tabs[0].path);
    tabs[0].path = in_dir("notes.txt");
    focus(1);
    focus(0);
    move_to(0, 2);
    spin(300);
    g_assert_cmpstr(calls->str, ==, "");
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
    spin(200);
    g_assert_cmpstr(calls->str, ==, "");
    app->last_focused_editor = &tabs[1];
    move_to(1, 1);
    latex_sync_after_build(app); /* follows the last tab, asks at once */
    gchar* want = show_line(1, 1);
    wait_calls(want);
    g_free(want);
    gchar* r = runs();
    g_assert_cmpstr(r, ==, "view -i 2:0:D/ch.tex -o D/doc.pdf\n");
    g_free(r);
    /* Again on the same line: forced, the place kept at its height */
    latex_sync_after_build(app);
    wait_calls("[align 2 20.5][show 2 20.5 0.75][show 2 20.5 0.75][show 2 20.5 0.75][show 2 20.5 0.75]");
    r = runs();
    g_assert_cmpstr(r, ==, "view -i 2:0:D/ch.tex -o D/doc.pdf\n");
    g_free(r);
    /* The preview's changes are followed: the place shown again */
    GtkTextIter end;
    gtk_text_buffer_get_end_iter(app->buffer, &end);
    gtk_text_buffer_insert(app->buffer, &end, "page\n", -1);
    wait_calls("[show 2 20.5 0.75][show 2 20.5 0.75][show 2 20.5 0.75][show 2 20.5 0.75]");
    teardown();
}

static void press(gint y) {
    for (guint i = 0;; i++) {
        GListModel* list = gtk_widget_observe_controllers(app->text_view);
        GObject* c = g_list_model_get_item(list, i);
        g_object_unref(list);
        g_assert_nonnull(c);
        g_object_unref(c);
        if (GTK_IS_GESTURE_CLICK(c)) {
            g_signal_emit_by_name(c, "pressed", 1, 5.0, (gdouble)y);
            return;
        }
    }
}

static void test_ctrl_click(void) {
    if (no_display()) return;
    setup();
    latex_sync_attach_preview(app); /* not initialised: nothing */
    g_assert_null(app->latex_sync);
    latex_sync_init(app);
    latex_sync_attach_preview(app);
    focus(1);
    focus(0); /* doc.tex followed */
    mods = 0;
    press(10);
    mods = GDK_CONTROL_MASK | GDK_SHIFT_MASK;
    press(10);
    mods = GDK_CONTROL_MASK;
    press(5000); /* outside the pages */
    spin(200);
    g_assert_cmpstr(calls->str, ==, "");
    press(10);
    wait_calls("[align 1 20.2]");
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
    gchar* r = runs();
    g_assert_cmpstr(r, ==, "edit -o 2:10.50:20.25:D/doc.pdf\n");
    g_free(r);
    /* ch.tex is followed now (doc.tex had the focus): a compilation asks
     * for its cursor's line (7, where the click opened it), at the height
     * of the place clicked */
    latex_sync_after_build(app);
    wait_calls("[align 1 20.2][show 7 70.5 0.75][show 7 70.5 0.75][show 7 70.5 0.75][show 7 70.5 0.75]");
    r = runs();
    g_assert_cmpstr(r, ==, "view -i 7:0:D/ch.tex -o D/doc.pdf\n");
    g_free(r);
    /* Freed while a click's run is under way */
    mods = GDK_CONTROL_MASK;
    press(10);
    latex_sync_free(app);
    g_assert_null(app->latex_sync);
    spin(300);
    g_assert_cmpstr(calls->str, ==, "[align 1 20.2]");
    g_string_truncate(calls, 0);
    latex_sync_free(app);
    latex_sync_free(NULL);
    teardown();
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
