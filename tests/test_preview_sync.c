/* Unit tests of preview_sync (rust/lookin/src/preview/preview_sync.rs): a
 * file shown again keeps the line at the top of the view (a header above
 * the lines: the first line), a line asked
 * for opens a third down the view on the next load of its file only, the
 * preview of a file being edited follows the editor's cursor, at its
 * height in the editor; a preview without lines opens at its top. Waits
 * poll. Needs a display: skipped without one. */
#include "preview/preview_sync.h"
#include "preview/preview_state.h"
#include "display_test.h"

typedef struct {
    AppData* app;
    GtkWidget* win;
    GtkWidget* view;
    EditorTab tab;
    GtkTextBuffer* ebuf;
} Fixture;

static const gchar* PATH = "/tmp/doc.txt";

static gchar* lines(gint n, const gchar* word) {
    GString* t = g_string_new(NULL);
    for (gint i = 0; i < n; i++) g_string_append_printf(t, "%s %d\n", word, i);
    return g_string_free(t, FALSE);
}

static void setup(Fixture* f, gboolean editor) {
    f->app = g_new0(AppData, 1);
    f->win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(f->win), 500, 300);
    f->app->window = GTK_WINDOW(f->win);
    GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    gtk_window_set_child(GTK_WINDOW(f->win), box);
    f->view = gtk_text_view_new();
    f->app->text_view = f->view;
    f->app->buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(f->view));
    GtkWidget* sw = gtk_scrolled_window_new();
    gtk_widget_set_hexpand(sw, TRUE);
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(sw), f->view);
    gtk_box_append(GTK_BOX(box), sw);
    f->ebuf = NULL;
    memset(&f->tab, 0, sizeof f->tab);
    if (editor) {
        f->ebuf = gtk_text_buffer_new(NULL);
        gchar* t = lines(200, "src");
        gtk_text_buffer_set_text(f->ebuf, t, -1);
        g_free(t);
        f->tab.buffer = f->ebuf;
        f->tab.path = (gchar*)PATH;
        f->tab.view = gtk_text_view_new_with_buffer(f->ebuf);
        GtkWidget* esw = gtk_scrolled_window_new();
        gtk_widget_set_hexpand(esw, TRUE);
        gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(esw), f->tab.view);
        gtk_box_append(GTK_BOX(box), esw);
        f->app->editors = g_list_append(NULL, &f->tab);
    }
    gtk_window_present(GTK_WINDOW(f->win));
    gint64 end = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    while (!gtk_widget_get_mapped(f->view) && g_get_monotonic_time() < end) g_main_context_iteration(NULL, TRUE);
    g_assert_true(gtk_widget_get_mapped(f->view));
    preview_state_set_file(f->app, PATH, "doc.txt");
}

static void teardown(Fixture* f) {
    preview_sync_free(f->app);
    g_assert_null(f->app->preview_sync);
    preview_state_free(f->app);
    gtk_window_destroy(GTK_WINDOW(f->win));
    g_list_free(f->app->editors);
    if (f->ebuf != NULL) g_object_unref(f->ebuf);
    g_free(f->app);
}

static gdouble vvalue(Fixture* f) {
    return gtk_adjustment_get_value(gtk_scrollable_get_vadjustment(GTK_SCROLLABLE(f->view)));
}

/* The buffer line at the top of the preview */
static gint top_line(Fixture* f) {
    GdkRectangle visible;
    gtk_text_view_get_visible_rect(GTK_TEXT_VIEW(f->view), &visible);
    GtkTextIter it;
    gtk_text_view_get_iter_at_location(GTK_TEXT_VIEW(f->view), &it, visible.x, visible.y + 1);
    return gtk_text_iter_get_line(&it);
}

/* The buffer line at height fraction of the preview */
static gint line_at(Fixture* f, gdouble fraction) {
    GdkRectangle visible;
    gtk_text_view_get_visible_rect(GTK_TEXT_VIEW(f->view), &visible);
    GtkTextIter it;
    gtk_text_view_get_iter_at_location(GTK_TEXT_VIEW(f->view), &it, visible.x, visible.y + (gint)(visible.height * fraction));
    return gtk_text_iter_get_line(&it);
}

/* Until the preview's scroll has not changed for 10 frames (5 s at most) */
static void settle(Fixture* f) {
    GdkFrameClock* clock = gtk_widget_get_frame_clock(f->view);
    gint64 end = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    gdouble last = -1;
    gint same = 0;
    gint64 frame = gdk_frame_clock_get_frame_counter(clock);
    while (same < 10 && g_get_monotonic_time() < end) {
        g_main_context_iteration(NULL, TRUE);
        gint64 now = gdk_frame_clock_get_frame_counter(clock);
        if (now == frame) {
            gtk_widget_queue_draw(f->view);
            continue;
        }
        frame = now;
        gdouble v = vvalue(f);
        same = v == last ? same + 1 : 0;
        last = v;
    }
}

/* The preview built as the viewer does: text lines from first_line */
static void show(Fixture* f, const gchar* path, const gchar* text, gint first_line, gboolean keep) {
    preview_sync_loading(f->app, path);
    gtk_text_buffer_set_text(f->app->buffer, text, -1);
    preview_sync_showing(f->app, path, NULL, keep);
    if (first_line >= 0) preview_sync_text_lines(f->app, first_line);
    settle(f);
}

static void scroll_to_line(Fixture* f, gint line) {
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_line(f->app->buffer, &it, line);
    gint y, h;
    gtk_text_view_get_line_yrange(GTK_TEXT_VIEW(f->view), &it, &y, &h);
    gtk_adjustment_set_value(gtk_scrollable_get_vadjustment(GTK_SCROLLABLE(f->view)), y);
    settle(f);
}

static void test_kept(void) {
    if (no_display()) return;
    Fixture f;
    setup(&f, FALSE);
    gchar* text = lines(300, "line");
    show(&f, PATH, text, 0, TRUE);
    g_assert_cmpint(top_line(&f), ==, 0);
    scroll_to_line(&f, 120);
    g_assert_cmpint(top_line(&f), ==, 120);
    /* Shown again (saved): the same line at the top */
    show(&f, PATH, text, 0, TRUE);
    g_assert_cmpint(top_line(&f), ==, 120);
    /* A line inserted above: the source line kept, not the offset */
    gchar* more = g_strdup_printf("new line\n%s", text);
    show(&f, PATH, more, 1, TRUE);
    g_assert_cmpint(top_line(&f), ==, 121);
    /* keep FALSE: at its own place (the top) */
    show(&f, PATH, more, 1, FALSE);
    g_assert_cmpint(top_line(&f), ==, 0);
    g_assert_cmpfloat(vvalue(&f), ==, 0.0);
    /* The top of the view on a line before the text lines (a header):
     * kept as the first source line, the header out of view after */
    gchar* header = g_strdup_printf("header\nmore\n%s", text);
    show(&f, PATH, header, 2, FALSE);
    g_assert_cmpint(top_line(&f), ==, 0);
    show(&f, PATH, header, 2, TRUE);
    g_assert_cmpint(top_line(&f), ==, 2);
    g_free(header);
    show(&f, PATH, more, 1, FALSE);
    /* Another file: at its top */
    scroll_to_line(&f, 80);
    show(&f, "/tmp/other.txt", text, 0, TRUE);
    g_assert_cmpint(top_line(&f), ==, 0);
    /* The state naming another file, or another page: at the top */
    show(&f, PATH, text, 0, TRUE);
    scroll_to_line(&f, 60);
    preview_state_set_page(f.app, 1, 2);
    show(&f, PATH, text, 0, TRUE);
    g_assert_cmpint(top_line(&f), ==, 0);
    scroll_to_line(&f, 60);
    show(&f, PATH, text, 0, TRUE);
    g_assert_cmpint(top_line(&f), ==, 60);
    preview_state_set_file(f.app, "/tmp/x", "x");
    show(&f, PATH, text, 0, TRUE);
    g_assert_cmpint(top_line(&f), ==, 0);
    /* Without lines (no text lines): the offset kept */
    preview_state_set_file(f.app, PATH, "doc.txt");
    show(&f, PATH, text, -1, TRUE);
    scroll_to_line(&f, 50);
    show(&f, PATH, text, -1, TRUE);
    g_assert_cmpint(top_line(&f), ==, 50);
    /* The view unmapped while loading: not kept */
    gtk_widget_set_visible(gtk_widget_get_parent(f.view), FALSE);
    preview_sync_loading(f.app, PATH);
    gtk_widget_set_visible(gtk_widget_get_parent(f.view), TRUE);
    preview_sync_showing(f.app, PATH, NULL, TRUE);
    settle(&f);
    g_assert_cmpint(top_line(&f), ==, 0);
    g_free(more);
    g_free(text);
    teardown(&f);
}

static void test_goto(void) {
    if (no_display()) return;
    Fixture f;
    setup(&f, FALSE);
    gchar* text = lines(300, "line");
    show(&f, PATH, text, 0, TRUE);
    preview_sync_goto_line(f.app, PATH, 150);
    show(&f, PATH, text, 0, TRUE);
    /* A third down the view */
    gint at = line_at(&f, 0.3);
    g_assert_cmpint(ABS(at - 150), <=, 1);
    gint top = top_line(&f);
    g_assert_cmpint(top, >, 130);
    /* Once only: a reload keeps its place */
    show(&f, PATH, text, 0, TRUE);
    g_assert_cmpint(top_line(&f), ==, top);
    /* For its file only: another file opens at its top and drops it */
    preview_sync_goto_line(f.app, PATH, 200);
    show(&f, "/tmp/other.txt", text, 0, TRUE);
    g_assert_cmpint(top_line(&f), ==, 0);
    show(&f, PATH, text, 0, TRUE);
    g_assert_cmpint(top_line(&f), ==, 0);
    /* -1 or NULL: nothing asked */
    preview_sync_goto_line(f.app, PATH, -1);
    show(&f, PATH, text, 0, TRUE);
    g_assert_cmpint(top_line(&f), ==, 0);
    preview_sync_goto_line(f.app, NULL, 100);
    show(&f, PATH, text, 0, TRUE);
    g_assert_cmpint(top_line(&f), ==, 0);
    /* A rendered document: its source line */
    MdOut* md = md_out_new();
    for (gint i = 0; i < 200; i++) {
        md_out_mark_source(md, i * 2);
        md_out_append(md, "para\n", -1);
    }
    preview_sync_goto_line(f.app, PATH, 160);
    preview_sync_loading(f.app, PATH);
    gtk_text_buffer_set_text(f.app->buffer, md->text->str, -1);
    preview_sync_showing(f.app, PATH, md, TRUE);
    md_out_free(md);
    settle(&f);
    at = line_at(&f, 0.3);
    g_assert_cmpint(ABS(at - 80), <=, 1);
    /* keep FALSE: the line asked for is dropped */
    preview_sync_goto_line(f.app, PATH, 150);
    show(&f, PATH, text, 0, FALSE);
    g_assert_cmpint(top_line(&f), ==, 0);
    g_free(text);
    teardown(&f);
}

static void test_editor(void) {
    if (no_display()) return;
    Fixture f;
    setup(&f, TRUE);
    gchar* text = lines(300, "line");
    show(&f, PATH, text, 0, TRUE);
    gtk_widget_grab_focus(f.tab.view);
    /* The cursor moved in the editor, its line at the top of the editor */
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_line(f.ebuf, &it, 100);
    gtk_text_view_scroll_to_iter(GTK_TEXT_VIEW(f.tab.view), &it, 0.0, TRUE, 0.0, 0.0);
    settle(&f);
    gtk_text_buffer_place_cursor(f.ebuf, &it);
    settle(&f);
    g_assert_cmpint(ABS(top_line(&f) - 100), <=, 1);
    /* The tab saved under another name: no longer followed */
    f.tab.path = (gchar*)"/tmp/renamed.txt";
    gtk_text_buffer_get_iter_at_line(f.ebuf, &it, 40);
    gtk_text_buffer_place_cursor(f.ebuf, &it);
    settle(&f);
    g_assert_cmpint(ABS(top_line(&f) - 100), <=, 1);
    f.tab.path = (gchar*)PATH;
    /* A preview opened at its own place (keep FALSE): not followed */
    show(&f, PATH, text, 0, FALSE);
    gtk_widget_grab_focus(f.tab.view);
    gtk_text_buffer_get_iter_at_line(f.ebuf, &it, 60);
    gtk_text_buffer_place_cursor(f.ebuf, &it);
    settle(&f);
    g_assert_cmpint(top_line(&f), ==, 0);
    show(&f, PATH, text, 0, TRUE);
    gtk_text_buffer_get_iter_at_line(f.ebuf, &it, 100);
    gtk_text_view_scroll_to_iter(GTK_TEXT_VIEW(f.tab.view), &it, 0.0, TRUE, 0.0, 0.0);
    settle(&f);
    gtk_text_buffer_place_cursor(f.ebuf, &it);
    settle(&f);
    g_assert_cmpint(ABS(top_line(&f) - 100), <=, 1);
    /* Shown again while editing (the editor has the focus): the cursor's
     * line, at its height in the editor */
    gtk_text_buffer_get_iter_at_line(f.ebuf, &it, 150);
    preview_state_set_file(f.app, "/tmp/x", "x"); /* not followed meanwhile */
    gtk_text_buffer_place_cursor(f.ebuf, &it);
    preview_state_set_file(f.app, PATH, "doc.txt");
    gtk_text_view_scroll_to_iter(GTK_TEXT_VIEW(f.tab.view), &it, 0.0, TRUE, 0.0, 0.5);
    settle(&f);
    g_assert_cmpint(ABS(top_line(&f) - 100), <=, 1);
    show(&f, PATH, text, 0, FALSE);
    g_assert_cmpint(top_line(&f), ==, 0);
    preview_sync_loading(f.app, "/tmp/elsewhere");
    gtk_text_buffer_set_text(f.app->buffer, text, -1);
    preview_sync_showing(f.app, PATH, NULL, TRUE);
    preview_sync_text_lines(f.app, 0);
    settle(&f);
    g_assert_cmpint(ABS(line_at(&f, 0.5) - 150), <=, 2);
    /* The focus in the preview: the cursor no longer followed */
    gtk_widget_grab_focus(f.view);
    gint top = top_line(&f);
    gtk_text_buffer_get_iter_at_line(f.ebuf, &it, 20);
    gtk_text_buffer_place_cursor(f.ebuf, &it);
    settle(&f);
    g_assert_cmpint(top_line(&f), ==, top);
    /* The editor last focused: followed when shown again */
    f.app->last_focused_editor = &f.tab;
    gtk_text_view_scroll_to_iter(GTK_TEXT_VIEW(f.tab.view), &it, 0.0, TRUE, 0.0, 0.0);
    settle(&f);
    gtk_window_set_focus(GTK_WINDOW(f.win), NULL);
    show(&f, "/tmp/elsewhere2", text, 0, FALSE);
    preview_sync_loading(f.app, "/tmp/elsewhere");
    preview_sync_showing(f.app, PATH, NULL, TRUE);
    preview_sync_text_lines(f.app, 0);
    settle(&f);
    g_assert_cmpint(ABS(top_line(&f) - 20), <=, 1);
    g_free(text);
    teardown(&f);
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/preview_sync/kept", test_kept);
    g_test_add_func("/preview_sync/goto", test_goto);
    g_test_add_func("/preview_sync/editor", test_editor);
    return g_test_run();
}
