/* Unit tests of text_chunks (rust/lookin/src/preview/text_chunks.rs): a
 * large file's next chunks appended as the view scrolls to its end, cut at
 * line ends, a character cut by a chunk skipped at the next one's start,
 * the file's final line break dropped, the "Load Whole File" bar updated,
 * the stop past 8 MB with its note, line numbers (from the first line
 * given) and the colour column shown again after a chunk when asked, nothing once stopped or for a file
 * that cannot be read. Waits poll. Needs a display: skipped without one. */
#include "preview/text_chunks.h"
#include "preview/preview_full.h"
#include "widgets/color_column.h"
#include "widgets/diff_gutter.h"
#include "display_test.h"

#include <string.h>

typedef struct {
    AppData* app;
    GtkWidget* win;
    GtkWidget* wrap;
    gchar* dir;
} Fixture;

static void setup(Fixture* f) {
    f->app = g_new0(AppData, 1);
    f->win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(f->win), 500, 300);
    f->app->text_view = gtk_text_view_new();
    f->app->buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(f->app->text_view));
    GtkWidget* sw = gtk_scrolled_window_new();
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(sw), f->app->text_view);
    /* As the viewer: line numbers and the colour column dropped by any
     * change of the buffer */
    diff_gutter_attach(f->app->text_view, FALSE);
    GtkWidget* overlay = color_column_wrap(sw, f->app->text_view);
    color_column_hide_on_change(f->app->text_view);
    f->app->settings.color_column = 80;
    f->wrap = preview_full_wrap(f->app, overlay);
    gtk_window_set_child(GTK_WINDOW(f->win), f->wrap);
    gtk_window_present(GTK_WINDOW(f->win));
    text_chunks_attach(f->app);
    f->dir = g_dir_make_tmp("test-text-chunks-XXXXXX", NULL);
}

static void teardown(Fixture* f) {
    text_chunks_stop(f->app);
    /* The scroll handler stays on the adjustment: the view kept */
    g_object_ref(f->app->text_view);
    gtk_window_destroy(GTK_WINDOW(f->win));
    GDir* d = g_dir_open(f->dir, 0, NULL);
    const gchar* n;
    while ((n = g_dir_read_name(d)) != NULL) {
        gchar* p = g_build_filename(f->dir, n, NULL);
        g_unlink(p);
        g_free(p);
    }
    g_dir_close(d);
    g_rmdir(f->dir);
    g_free(f->dir);
}

static gchar* write_file(Fixture* f, const gchar* name, const gchar* data, gsize len) {
    gchar* path = g_build_filename(f->dir, name, NULL);
    g_assert_true(g_file_set_contents(path, data, (gssize)len, NULL));
    return path;
}

static gchar* all_text(Fixture* f) {
    GtkTextIter a, b;
    gtk_text_buffer_get_bounds(f->app->buffer, &a, &b);
    return gtk_text_buffer_get_text(f->app->buffer, &a, &b, TRUE);
}

static void scroll_end(Fixture* f) {
    GtkAdjustment* adj = gtk_scrollable_get_vadjustment(GTK_SCROLLABLE(f->app->text_view));
    for (gint i = 0; i < 50; i++) g_main_context_iteration(NULL, FALSE);
    gdouble to = gtk_adjustment_get_upper(adj) - gtk_adjustment_get_page_size(adj);
    gtk_adjustment_set_value(adj, MAX(0, to));
    /* Emitted even when it was there already (an empty view) */
    g_signal_emit_by_name(adj, "value-changed");
}

/* The view scrolled so that its bottom is from_end pages above the end */
static void scroll_to(Fixture* f, gdouble from_end) {
    GtkAdjustment* adj = gtk_scrollable_get_vadjustment(GTK_SCROLLABLE(f->app->text_view));
    /* The lines measured: the range the same for 200 ms */
    gint64 cap = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    gdouble upper = -1;
    gint64 since = g_get_monotonic_time();
    while (g_get_monotonic_time() - since < 200 * 1000 && g_get_monotonic_time() < cap) {
        g_main_context_iteration(NULL, FALSE);
        g_usleep(1000);
        if (gtk_adjustment_get_upper(adj) != upper) {
            upper = gtk_adjustment_get_upper(adj);
            since = g_get_monotonic_time();
        }
    }
    gdouble page = gtk_adjustment_get_page_size(adj);
    gtk_adjustment_set_value(adj, MAX(0, gtk_adjustment_get_upper(adj) - page - from_end * page));
    g_signal_emit_by_name(adj, "value-changed");
}

/* Run the loop until the buffer holds more than before (10 s at most) */
static gboolean wait_more(Fixture* f, gint before) {
    gint64 cap = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    while (gtk_text_buffer_get_char_count(f->app->buffer) <= before && g_get_monotonic_time() < cap) {
        g_main_context_iteration(NULL, FALSE);
        g_usleep(1000);
    }
    return gtk_text_buffer_get_char_count(f->app->buffer) > before;
}

/* Run the loop until the buffer holds want characters (10 s at most) */
static gboolean wait_chars(Fixture* f, gint want) {
    gint64 cap = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    while (gtk_text_buffer_get_char_count(f->app->buffer) != want && g_get_monotonic_time() < cap) {
        g_main_context_iteration(NULL, FALSE);
        g_usleep(1000);
    }
    return gtk_text_buffer_get_char_count(f->app->buffer) == want;
}

/* The loop run while the buffer keeps its length for 300 ms (to see that
 * nothing comes) */
static void settle(Fixture* f) {
    gint last = gtk_text_buffer_get_char_count(f->app->buffer);
    gint64 since = g_get_monotonic_time();
    while (g_get_monotonic_time() - since < 300 * 1000) {
        g_main_context_iteration(NULL, FALSE);
        g_usleep(1000);
        gint now = gtk_text_buffer_get_char_count(f->app->buffer);
        if (now != last) {
            last = now;
            since = g_get_monotonic_time();
        }
    }
}

static const gchar* bar_text(Fixture* f) {
    GtkWidget* bar = gtk_widget_get_first_child(f->wrap);
    return gtk_widget_get_visible(bar) ? gtk_label_get_text(GTK_LABEL(gtk_widget_get_first_child(bar))) : NULL;
}

static void test_chunks(void) {
    if (no_display()) return;
    Fixture f;
    setup(&f);
    /* 3 chunks and a bit, in lines of 17 bytes, a two-byte character
     * across the first chunk's end (in a line the next chunk starts with) */
    GString* s = g_string_new(NULL);
    guint n = 0;
    while (s->len < 3 * 65536 + 5000) g_string_append_printf(s, "line %08u ok\n", n++);
    gsize cut = 2 * 65536 - 1;
    s->str[cut] = (gchar)0xc3;
    s->str[cut + 1] = (gchar)0xa9;
    gchar* path = write_file(&f, "big.txt", s->str, s->len);
    /* The first 64 KB shown, as the viewer does */
    gtk_text_buffer_set_text(f.app->buffer, s->str, 65536);
    preview_full_update(f.app, path, 65536, s->len);
    text_chunks_start(f.app, path, 65536, s->len, 1, FALSE);
    /* Each scroll to the end: one chunk more */
    scroll_end(&f);
    g_assert_true(wait_more(&f, 65536));
    settle(&f);
    gchar* t = all_text(&f);
    gsize len1 = strlen(t);
    /* Cut at the last line end of the chunk */
    g_assert_cmpint(t[len1 - 1], ==, '\n');
    g_assert_cmpuint(len1, <=, 2 * 65536);
    g_assert_cmpuint(len1, >, 2 * 65536 - 32);
    g_assert_true(g_str_has_prefix(bar_text(&f), "Partial preview: "));
    g_free(t);
    for (gint i = 0; i < 10 && bar_text(&f) != NULL; i++) {
        gint before = gtk_text_buffer_get_char_count(f.app->buffer);
        scroll_end(&f);
        g_assert_true(wait_more(&f, before));
    }
    /* Nothing more once whole */
    gint whole = gtk_text_buffer_get_char_count(f.app->buffer);
    scroll_end(&f);
    settle(&f);
    g_assert_cmpint(gtk_text_buffer_get_char_count(f.app->buffer), ==, whole);
    t = all_text(&f);
    /* The whole file, its final line break dropped, the é kept whole */
    g_assert_cmpuint(strlen(t), ==, s->len - 1);
    g_assert_true(memcmp(t, s->str, s->len - 1) == 0);
    g_assert_null(bar_text(&f));
    g_free(t);
    g_string_free(s, TRUE);
    g_free(path);
    teardown(&f);
}

static void test_cut_char(void) {
    if (no_display()) return;
    Fixture f;
    setup(&f);
    /* The first chunk ends inside a 3-byte character (one long line, no
     * break to cut at): the next one skips its rest */
    GString* s = g_string_new(NULL);
    while (s->len < 65536 - 1) g_string_append_c(s, 'a');
    g_string_append(s, "€");          /* bytes 65535..65537 */
    for (gint i = 0; i < 100; i++) g_string_append_c(s, 'b');
    gchar* path = write_file(&f, "cut.txt", s->str, s->len);
    gtk_text_buffer_set_text(f.app->buffer, "", 0);
    text_chunks_start(f.app, path, 0, s->len, 1, FALSE);
    scroll_end(&f);
    g_assert_true(wait_more(&f, 0));
    gint first = gtk_text_buffer_get_char_count(f.app->buffer);
    scroll_end(&f);
    g_assert_true(wait_more(&f, first));
    /* The b only: never the two continuation bytes */
    g_assert_cmpint(gtk_text_buffer_get_char_count(f.app->buffer), ==, first + 100);
    gchar* t = all_text(&f);
    g_assert_true(g_str_has_suffix(t, "bbbb"));
    g_free(t);
    /* The whole file read: its bar hidden */
    g_assert_null(bar_text(&f));
    g_string_free(s, TRUE);
    g_free(path);

    /* A 4-byte character cut after its first byte: its three other bytes
     * skipped */
    s = g_string_new(NULL);
    while (s->len < 65536 - 1) g_string_append_c(s, 'a');
    g_string_append(s, "\xf0\x9f\x98\x80");
    for (gint i = 0; i < 100; i++) g_string_append_c(s, 'b');
    path = write_file(&f, "cut4.txt", s->str, s->len);
    gtk_text_buffer_set_text(f.app->buffer, "", 0);
    text_chunks_start(f.app, path, 0, s->len, 1, FALSE);
    scroll_end(&f);
    g_assert_true(wait_more(&f, 0));
    first = gtk_text_buffer_get_char_count(f.app->buffer);
    scroll_end(&f);
    g_assert_true(wait_more(&f, first));
    g_assert_cmpint(gtk_text_buffer_get_char_count(f.app->buffer), ==, first + 100);
    g_string_free(s, TRUE);
    g_free(path);
    teardown(&f);
}

static void test_cuts(void) {
    if (no_display()) return;
    Fixture f;
    setup(&f);
    /* A last chunk shorter than 64 KB: whole, even after its last break */
    GString* s = g_string_new(NULL);
    while (s->len < 65536 + 1000) g_string_append(s, "0123456789abcde\n");
    g_string_append(s, "no break at the end");
    gchar* path = write_file(&f, "tail.txt", s->str, s->len);
    gtk_text_buffer_set_text(f.app->buffer, s->str, 65536);
    text_chunks_start(f.app, path, 65536, s->len, 1, FALSE);
    scroll_end(&f);
    g_assert_true(wait_more(&f, 65536));
    settle(&f);
    gchar* t = all_text(&f);
    g_assert_true(g_str_has_suffix(t, "\nno break at the end"));
    g_assert_null(bar_text(&f));
    g_free(t);
    g_string_free(s, TRUE);
    g_free(path);

    /* A NUL byte in a full chunk: cut at the last break before it (where
     * the C's search stopped) */
    s = g_string_new("line\n");
    g_string_append_c(s, '\0');
    while (s->len < 3 * 65536) g_string_append(s, "after the nul\n");
    path = write_file(&f, "nul.txt", s->str, s->len);
    gtk_text_buffer_set_text(f.app->buffer, "", 0);
    text_chunks_start(f.app, path, 0, s->len, 1, FALSE);
    scroll_end(&f);
    g_assert_true(wait_more(&f, 0));
    settle(&f);
    g_assert_cmpint(gtk_text_buffer_get_char_count(f.app->buffer), ==, 5);
    scroll_end(&f);
    g_assert_true(wait_more(&f, 5));
    settle(&f);
    /* The next chunk read from the NUL on, not from the first chunk's
     * last break (whole lines of "after the nul" would follow) */
    t = all_text(&f);
    g_assert_true(g_str_has_prefix(t, "line\n"));
    g_assert_false(g_str_has_prefix(t, "line\nafter the nul\n"));
    g_assert_cmpint(gtk_text_buffer_get_char_count(f.app->buffer), >, 5);
    g_free(t);
    g_string_free(s, TRUE);
    g_free(path);
    teardown(&f);
}

static void test_scroll_place(void) {
    if (no_display()) return;
    Fixture f;
    setup(&f);
    GString* s = g_string_new(NULL);
    while (s->len < 200000) g_string_append(s, "0123456789\n");
    gchar* path = write_file(&f, "p.txt", s->str, s->len);
    gtk_text_buffer_set_text(f.app->buffer, s->str, 65536);
    text_chunks_start(f.app, path, 65536, s->len, 1, FALSE);
    /* More than a page above the end: nothing */
    scroll_to(&f, 3);
    settle(&f);
    g_assert_cmpint(gtk_text_buffer_get_char_count(f.app->buffer), ==, 65536);
    /* Less than a page above it: the next chunk */
    scroll_to(&f, 0.5);
    g_assert_true(wait_more(&f, 65536));
    g_string_free(s, TRUE);
    g_free(path);
    teardown(&f);
}

static void test_limit(void) {
    if (no_display()) return;
    Fixture f;
    setup(&f);
    /* Past 8 MB: the note, then nothing more */
    gsize size = 8 * 1024 * 1024 + 300000;
    gchar* data = g_malloc(size);
    for (gsize i = 0; i < size; i++) data[i] = (i % 64 == 63) ? '\n' : 'x';
    gchar* path = write_file(&f, "huge.txt", data, size);
    gtk_text_buffer_set_text(f.app->buffer, data, 65536);
    text_chunks_start(f.app, path, 8 * 1024 * 1024 - 65536, size, 1, FALSE);
    scroll_end(&f);
    g_assert_true(wait_more(&f, 65536));
    settle(&f);
    gchar* t = all_text(&f);
    g_assert_nonnull(strstr(t, "[ Showing the first 8.4\302\240MB: the preview stops here;"));
    gint chars = gtk_text_buffer_get_char_count(f.app->buffer);
    g_free(t);
    scroll_end(&f);
    settle(&f);
    g_assert_cmpint(gtk_text_buffer_get_char_count(f.app->buffer), ==, chars);
    g_free(data);
    g_free(path);
    teardown(&f);
}

static gint gutter_width(Fixture* f) {
    GtkWidget* g = gtk_text_view_get_gutter(GTK_TEXT_VIEW(f->app->text_view), GTK_TEXT_WINDOW_LEFT);
    gint w = -1;
    gtk_widget_measure(g, GTK_ORIENTATION_HORIZONTAL, -1, &w, NULL, NULL, NULL);
    return w;
}

static void test_line_numbers(void) {
    if (no_display()) return;
    Fixture f;
    setup(&f);
    GString* s = g_string_new(NULL);
    while (s->len < 70000) g_string_append(s, "0123456789\n");
    gchar* path = write_file(&f, "n.txt", s->str, s->len);
    gtk_text_buffer_set_text(f.app->buffer, s->str, 65536);
    diff_gutter_set_line_numbers(f.app->text_view, 99990);
    color_column_set(f.app->text_view, 80);
    /* Shown again after the chunk, from the first line given */
    text_chunks_start(f.app, path, 65536, s->len, 99990, TRUE);
    scroll_end(&f);
    g_assert_true(wait_more(&f, 65536));
    g_assert_true(diff_gutter_get_line_numbers(f.app->text_view));
    g_assert_cmpint(color_column_get(f.app->text_view), ==, 80);
    gint wide = gutter_width(&f);
    diff_gutter_set_line_numbers(f.app->text_view, 1);
    g_assert_cmpint(gutter_width(&f), !=, wide);
    /* Not asked: left dropped */
    gtk_text_buffer_set_text(f.app->buffer, s->str, 65536);
    diff_gutter_set_line_numbers(f.app->text_view, 1);
    color_column_set(f.app->text_view, 80);
    text_chunks_start(f.app, path, 65536, s->len, 1, FALSE);
    scroll_end(&f);
    g_assert_true(wait_more(&f, 65536));
    g_assert_false(diff_gutter_get_line_numbers(f.app->text_view));
    g_assert_cmpint(color_column_get(f.app->text_view), ==, 0);
    g_free(path);
    g_string_free(s, TRUE);
    teardown(&f);
}

static void test_stopped(void) {
    if (no_display()) return;
    Fixture f;
    setup(&f);
    GString* s = g_string_new(NULL);
    while (s->len < 70000) g_string_append(s, "0123456789\n");
    gchar* path = write_file(&f, "s.txt", s->str, s->len);
    gtk_text_buffer_set_text(f.app->buffer, s->str, 65536);
    gint shown = gtk_text_buffer_get_char_count(f.app->buffer);
    /* Stopped: nothing */
    text_chunks_start(f.app, path, 65536, s->len, 1, FALSE);
    text_chunks_stop(f.app);
    scroll_end(&f);
    settle(&f);
    g_assert_cmpint(gtk_text_buffer_get_char_count(f.app->buffer), ==, shown);
    /* Stopped while it reads: dropped */
    text_chunks_start(f.app, path, 65536, s->len, 1, FALSE);
    scroll_end(&f);
    text_chunks_stop(f.app);
    settle(&f);
    g_assert_cmpint(gtk_text_buffer_get_char_count(f.app->buffer), ==, shown);
    /* Stopped while it reads, started again at once from an earlier
     * offset: the chunk read before never comes */
    text_chunks_start(f.app, path, 65536, s->len, 1, FALSE);
    scroll_end(&f);
    text_chunks_stop(f.app);
    gtk_text_buffer_set_text(f.app->buffer, s->str, 60000);
    text_chunks_start(f.app, path, 60000, s->len, 1, FALSE);
    scroll_end(&f);
    g_assert_true(wait_more(&f, 60000));
    settle(&f);
    gchar* t = all_text(&f);
    g_assert_cmpuint(strlen(t), ==, s->len - 1);
    g_assert_true(memcmp(t, s->str, s->len - 1) == 0);
    g_free(t);
    gtk_text_buffer_set_text(f.app->buffer, s->str, 65536);
    /* Whole already: nothing */
    text_chunks_start(f.app, path, s->len, s->len, 1, FALSE);
    scroll_end(&f);
    settle(&f);
    g_assert_cmpint(gtk_text_buffer_get_char_count(f.app->buffer), ==, shown);
    /* Gone: nothing, and no more tries */
    gchar* gone = g_build_filename(f.dir, "gone.txt", NULL);
    text_chunks_start(f.app, gone, 10, 100000, 1, FALSE);
    scroll_end(&f);
    settle(&f);
    g_assert_cmpint(gtk_text_buffer_get_char_count(f.app->buffer), ==, shown);
    /* Whole when started, then grown: nothing more */
    gchar* grown = g_build_filename(f.dir, "grown.txt", NULL);
    g_file_set_contents(grown, "small\n", -1, NULL);
    text_chunks_start(f.app, grown, 6, 6, 1, FALSE);
    g_file_set_contents(grown, "small\nand more now\n", -1, NULL);
    scroll_end(&f);
    settle(&f);
    g_assert_cmpint(gtk_text_buffer_get_char_count(f.app->buffer), ==, shown);
    /* Shortened under it: nothing read, and nothing once it grows again */
    text_chunks_start(f.app, grown, 30, 100000, 1, FALSE);
    scroll_end(&f);
    settle(&f);
    GString* big = g_string_new(NULL);
    while (big->len < 100000) g_string_append(big, "grown again\n");
    g_file_set_contents(grown, big->str, (gssize)big->len, NULL);
    scroll_end(&f);
    settle(&f);
    g_assert_cmpint(gtk_text_buffer_get_char_count(f.app->buffer), ==, shown);
    g_string_free(big, TRUE);
    g_unlink(grown);
    g_free(grown);
    /* Read again from where it was: the rest appended */
    text_chunks_start(f.app, path, 65536, s->len, 1, FALSE);
    scroll_end(&f);
    g_assert_true(wait_chars(&f, (gint)s->len - 1));
    g_free(gone);
    g_free(path);
    g_string_free(s, TRUE);
    teardown(&f);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/text_chunks/chunks", test_chunks);
    g_test_add_func("/text_chunks/cut_char", test_cut_char);
    g_test_add_func("/text_chunks/limit", test_limit);
    g_test_add_func("/text_chunks/cuts", test_cuts);
    g_test_add_func("/text_chunks/scroll_place", test_scroll_place);
    g_test_add_func("/text_chunks/stopped", test_stopped);
    g_test_add_func("/text_chunks/line_numbers", test_line_numbers);
    return g_test_run();
}
