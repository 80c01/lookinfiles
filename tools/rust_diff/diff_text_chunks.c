/* Differential test of text_chunks (tools/rust_difftest.sh
 * src/preview/text_chunks.c), on the frame of gtk_side.h.
 *
 * Each round: an AppData whose text view (line numbers on or off through
 * the diff gutter, a colour column) is in a scrolled window under the
 * "Load Whole File" bar (preview_full, Rust on both sides), attached once.
 * Files written in a folder of each side: ASCII lines, UTF-8 characters
 * cut by the 64 KB chunks, Latin-1, CRLF, NUL bytes, one long line without
 * a break, with or without a final line break, sizes from a few bytes to
 * several chunks, once in a while past the 8 MB limit. Steps: the preview
 * of a file started as the viewer does (the buffer holding its first bytes,
 * text_chunks_start() with that offset, its size, a first line, line
 * numbers or not), the view scrolled to the end until nothing more comes
 * (or once only), stopped (while loading too, then started again on the
 * same file at times), the file removed, shortened, restored or grown
 * while shown, a NULL path, the scroll near but not at the end (more or
 * less than a page from it); the first offset at times a few bytes
 * before a line end (in a character).
 * The view has the viewer's gutter (its numbers dropped by any change of
 * the buffer) and colour column (hidden by any change). Compared after
 * each step: the buffer's length in characters and lines, its text hashed
 * and its last 300 characters, line numbers shown or not and the gutter's
 * width (first lines 1, 5, 99990), the colour column, the bar, messages.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "preview/text_chunks.h"
#include "preview/preview_full.h"
#include "widgets/color_column.h"
#include "widgets/diff_gutter.h"
#include "gtk_side.h"

#include <string.h>

void c_text_chunks_attach(AppData* app);
void c_text_chunks_start(AppData* app, const gchar* path, gint64 offset, gint64 size, gint first_line,
                         gboolean line_numbers);
void c_text_chunks_stop(AppData* app);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

typedef struct {
    AppData* app;
    GtkWidget* win;
    GtkWidget* sw;
    GtkWidget* wrap;
} World;

static gchar* dir;
static guint serial;

/* A file's bytes */
static GByteArray* make_content(void) {
    GByteArray* b = g_byte_array_new();
    static const gint64 SIZES[] = { 10, 1000, 65535, 65536, 65537, 100000, 131072, 200000, 300000 };
    gint64 size = gtk_side_pick(8) == 0 ? 8 * 1024 * 1024 + 70000 : SIZES[gtk_side_pick(G_N_ELEMENTS(SIZES))];
    gint kind = gtk_side_pick(6);
    guint line = 0;
    while ((gint64)b->len < size) {
        gchar piece[128];
        gint len;
        switch (kind) {
        case 0: len = g_snprintf(piece, sizeof piece, "line %u of the file\n", line); break;
        case 1: len = g_snprintf(piece, sizeof piece, "é ü ç 中文 %u\n", line); break;
        case 2: len = g_snprintf(piece, sizeof piece, "caf\xe9 \xfc %u\r\n", line); break;
        case 3: len = g_snprintf(piece, sizeof piece, "a%cb %u\n", line % 7 == 0 ? 0 : 'x', line); piece[1] = line % 7 == 0 ? 0 : 'x'; break;
        case 4: len = g_snprintf(piece, sizeof piece, "%s", "long line without a break "); break;
        default: len = g_snprintf(piece, sizeof piece, "%u\t\xe2\x82\xac\xf0\x9f\x98\x80\n", line); break;
        }
        g_byte_array_append(b, (const guint8*)piece, (guint)len);
        line++;
    }
    g_byte_array_set_size(b, (guint)size);
    if (gtk_side_pick(2) == 0 && b->len > 0) b->data[b->len - 1] = '\n';
    return b;
}

static gchar* write_file(GByteArray* b) {
    gchar* path = g_strdup_printf("%s/f%u.txt", dir, serial++);
    g_file_set_contents(path, (const gchar*)b->data, b->len, NULL);
    return path;
}

static void settle_buffer(World* w, gint quiet_ms) {
    GtkTextBuffer* buf = w->app->buffer;
    gint last = gtk_text_buffer_get_char_count(buf);
    gint64 since = g_get_monotonic_time();
    gint64 cap = since + 10 * G_USEC_PER_SEC;
    while (g_get_monotonic_time() - since < (gint64)quiet_ms * 1000 && g_get_monotonic_time() < cap) {
        while (g_main_context_iteration(NULL, FALSE)) {
        }
        g_usleep(1000);
        gint now = gtk_text_buffer_get_char_count(buf);
        if (now != last) {
            last = now;
            since = g_get_monotonic_time();
        }
    }
}

/* Scroll to the end (near it: a page and a half above) */
static void scroll(World* w, gboolean near) {
    GtkAdjustment* adj = gtk_scrollable_get_vadjustment(GTK_SCROLLABLE(w->app->text_view));
    gtk_side_wait(w->win, 10);
    gdouble page = gtk_adjustment_get_page_size(adj);
    gdouble upper = gtk_adjustment_get_upper(adj);
    /* Near: more than a page from the end (nothing loaded) or less */
    gdouble to = near ? upper - (gtk_side_pick(2) ? 2.5 : 1.5) * page : upper - page;
    /* value-changed only when the value changes */
    gtk_adjustment_set_value(adj, MAX(0, to - 1));
    gtk_adjustment_set_value(adj, MAX(0, to));
}

static gchar* state(gpointer data) {
    World* w = data;
    GtkTextBuffer* buf = w->app->buffer;
    GtkTextIter a, b;
    gtk_text_buffer_get_bounds(buf, &a, &b);
    gchar* text = gtk_text_buffer_get_text(buf, &a, &b, TRUE);
    gsize len = strlen(text);
    gchar* sum = g_compute_checksum_for_string(G_CHECKSUM_SHA1, text, -1);
    const gchar* tail = len > 300 ? g_utf8_find_next_char(text + len - 300, NULL) : text;
    gchar* dump = widget_dump(gtk_widget_get_first_child(w->wrap));
    GtkWidget* gutter = gtk_text_view_get_gutter(GTK_TEXT_VIEW(w->app->text_view), GTK_TEXT_WINDOW_LEFT);
    gint gutter_w = -1;
    if (gutter != NULL) gtk_widget_measure(gutter, GTK_ORIENTATION_HORIZONTAL, -1, &gutter_w, NULL, NULL, NULL);
    gchar* s = g_strdup_printf("chars %d lines %d bytes %zu sha %s\ntail [%s]\nnumbers %d gutter %d column %d\nbar %s",
                               gtk_text_buffer_get_char_count(buf), gtk_text_buffer_get_line_count(buf), len, sum,
                               tail != NULL ? tail : "", diff_gutter_get_line_numbers(w->app->text_view), gutter_w,
                               color_column_get(w->app->text_view), dump);
    g_free(dump);
    g_free(sum);
    g_free(text);
    return s;
}

static void run(guint rounds) {
    dir = g_strdup_printf("%s/files-%d", gtk_side_dir, gtk_side_me);
    g_mkdir_with_parents(dir, 0700);
    for (guint round = 0; round < rounds; round++) {
        World w = { 0 };
        w.app = g_new0(AppData, 1);
        w.app->settings.color_column = gtk_side_pick(4) ? 80 : 0;
        w.win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(w.win), 600, 300);
        w.app->text_view = gtk_text_view_new();
        w.app->buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(w.app->text_view));
        w.sw = gtk_scrolled_window_new();
        gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(w.sw), w.app->text_view);
        /* As the viewer: a gutter whose numbers go with any change of the
         * buffer, a colour column hidden by any change */
        diff_gutter_attach(w.app->text_view, FALSE);
        GtkWidget* overlay = color_column_wrap(w.sw, w.app->text_view);
        color_column_hide_on_change(w.app->text_view);
        w.wrap = preview_full_wrap(w.app, overlay);
        gtk_window_set_child(GTK_WINDOW(w.win), w.wrap);
        gtk_window_present(GTK_WINDOW(w.win));
        CALL(text_chunks_attach)(w.app);
        gtk_side_set_state(state, &w);
        gtk_side_wait(w.win, 50);
        GByteArray* content = NULL;
        gchar* path = NULL;
        gsize first = 0;
        gint first_line = 1;
        gboolean numbers = FALSE;
        gint steps = 2 + gtk_side_pick(6);
        for (gint i = 0; i < steps; i++) {
            GString* s = g_string_new(NULL);
            gint what = gtk_side_pick(12);
            if (what < 4 || path == NULL) {
                if (content != NULL) g_byte_array_unref(content);
                g_free(path);
                content = make_content();
                path = write_file(content);
                /* As the viewer: the first PREVIEW_BYTES (to a line end),
                 * as UTF-8 */
                first = MIN(content->len, (gsize)PREVIEW_BYTES);
                if (gtk_side_pick(4) == 0) first = MIN(first, 1000);
                /* At times a few bytes before: in a character, at times;
                 * or just after the first byte of a 4-byte one */
                if (gtk_side_pick(3) == 0 && first >= 8) first -= gtk_side_pick(8);
                gboolean in_char = FALSE;
                if (gtk_side_pick(2) == 0) {
                    for (gsize k = first; k > 1 && k + 64 > first; k--) {
                        if (content->data[k - 1] == 0xf0) {
                            g_string_append(s, "in a 4-byte character, ");
                            in_char = TRUE;
                            first = k;
                            break;
                        }
                    }
                }
                /* Past 8 MB: started a chunk or two before the limit (the
                 * text shown is the first bytes all the same) */
                if (content->len > 8 * 1024 * 1024 && gtk_side_pick(3) > 0) {
                    first = 8 * 1024 * 1024 - (gsize)PREVIEW_BYTES * (1 + gtk_side_pick(2));
                }
                gchar* shown = g_utf8_make_valid((const gchar*)content->data, (gssize)MIN(first, (gsize)PREVIEW_BYTES));
                gtk_text_buffer_set_text(w.app->buffer, shown, -1);
                g_free(shown);
                static const gint FIRST_LINES[] = { 1, 1, 5, 99990 };
                first_line = FIRST_LINES[gtk_side_pick(4)];
                numbers = gtk_side_pick(2);
                if (numbers) {
                    diff_gutter_set_line_numbers(w.app->text_view, first_line);
                    color_column_set(w.app->text_view, w.app->settings.color_column);
                }
                gboolean null_path = gtk_side_pick(15) == 0;
                g_string_append_printf(s, "start size %u offset %zu first %d numbers %d%s\n", content->len, first,
                                       first_line, numbers, null_path ? " NULL path" : "");
                preview_full_update(w.app, path, (gint64)first, content->len);
                CALL(text_chunks_start)(w.app, null_path ? NULL : path, (gint64)first, content->len, first_line, numbers);
                if (in_char) {
                    /* Its next chunk read at once */
                    scroll(&w, FALSE);
                    settle_buffer(&w, 120);
                }
            } else if (what < 7) {
                gboolean once = gtk_side_pick(3) == 0;
                gint times = once ? 1 : 200;
                g_string_append_printf(s, "scroll%s\n", once ? " once" : "");
                gint prev = -1;
                for (gint k = 0; k < times; k++) {
                    scroll(&w, FALSE);
                    settle_buffer(&w, 120);
                    gint now = gtk_text_buffer_get_char_count(w.app->buffer);
                    if (now == prev) break;
                    prev = now;
                }
            } else if (what == 7) {
                g_string_append(s, "scroll near\n");
                scroll(&w, TRUE);
                settle_buffer(&w, 150);
            } else if (what == 8 || what == 9) {
                gboolean during = gtk_side_pick(3) > 0;
                g_string_append_printf(s, "stop%s\n", during ? " while loading" : "");
                if (during) scroll(&w, FALSE);
                CALL(text_chunks_stop)(w.app);
                if (during && gtk_side_pick(2)) {
                    /* Started again on the same file at once, from an
                     * earlier offset: the chunk read before must not come */
                    first = MIN(first, (gsize)PREVIEW_BYTES) / 2;
                    gchar* again = g_utf8_make_valid((const gchar*)content->data, (gssize)first);
                    gtk_text_buffer_set_text(w.app->buffer, again, -1);
                    g_free(again);
                    g_string_append_printf(s, "start again at %zu, scroll\n", first);
                    CALL(text_chunks_start)(w.app, path, (gint64)first, content->len, first_line, numbers);
                    scroll(&w, FALSE);
                }
                settle_buffer(&w, 150);
            } else {
                static const gchar* const HOW[] = { "remove", "shorten", "restore", "grow" };
                gint how = gtk_side_pick(4);
                g_string_append_printf(s, "%s the file\n", HOW[how]);
                if (how == 0) {
                    g_unlink(path);
                } else if (how == 1) {
                    g_file_set_contents(path, "short\n", -1, NULL);
                } else if (how == 2) {
                    g_file_set_contents(path, (const gchar*)content->data, content->len, NULL);
                } else {
                    /* Longer than when it was started */
                    GString* more = g_string_new_len((const gchar*)content->data, content->len);
                    for (gint k = 0; k < 400; k++) g_string_append_printf(more, "grown line %d\n", k);
                    g_file_set_contents(path, more->str, (gssize)more->len, NULL);
                    g_string_free(more, TRUE);
                }
            }
            gchar* st = state(&w);
            g_string_append(s, st);
            g_free(st);
            gchar* label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_free(s, TRUE);
        }
        CALL(text_chunks_stop)(w.app);
        gtk_side_set_state(NULL, NULL);
        settle_buffer(&w, 50);
        /* The handler stays on the adjustment: the view kept */
        g_object_ref(w.app->text_view);
        gtk_window_destroy(GTK_WINDOW(w.win));
        gtk_side_wait(NULL, 20);
        if (content != NULL) g_byte_array_unref(content);
        if (path != NULL) g_unlink(path);
        g_free(path);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "text_chunks", run);
}
