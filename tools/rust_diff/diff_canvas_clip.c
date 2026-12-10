/* Differential test of canvas_clip (tools/rust_difftest.sh
 * src/canvas/canvas_clip.c, EXTRA_LDFLAGS of CANVAS_PAGE_SIDE_WRAPS), on
 * the frame of gtk_side.h and canvas_page_side.h.
 *
 * Each round: a note of random blocks (text, pictures, tables, shapes, some
 * locked or grouped) opened in a Canvas tab, another note beside it with
 * its own picture. Random steps: a random selection (none, one, a few,
 * all), then duplicate, copy, cut, paste, paste_picture and paste_at at
 * random places, can_paste; the clipboard set from outside to blocks of the
 * other note (a picture in them), blocks with no note line (or no line at
 * all), broken blocks, a picture, text (empty, invalid UTF-8 too), both,
 * blocks with a picture and text, nothing (blocks with a picture and text,
 * blocks with no line at all, empty text and text not valid UTF-8 more
 * often), then paste_at, paste or nothing; the pointer over the page or
 * not; the page with no note, another note loaded, the page closed or its
 * note gone while a paste is read. Compared after each step (the main loop
 * run until the clipboard reads are done): the results, the page (its
 * blocks, selection, focus, flags, history size), the files of the note's
 * media folder with checksums of their bytes, the formats of the clipboard
 * and its blocks text (the side's folder replaced), every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "canvas/canvas_clip.h"
#include "canvas_page_side.h"

void c_canvas_clip_duplicate(CanvasPage* p);
gboolean c_canvas_clip_copy(CanvasPage* p, gboolean cut);
gboolean c_canvas_clip_paste(CanvasPage* p);
gboolean c_canvas_clip_paste_picture(CanvasPage* p, gint x, gint y);
gboolean c_canvas_clip_paste_at(CanvasPage* p, gint x, gint y);
gboolean c_canvas_clip_can_paste(CanvasPage* p);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)
#define CLIP_MIME "application/x-lookinfiles-canvas"

typedef struct {
    gboolean done;
    GBytes* bytes;
    GOutputStream* out;
} Read;

/* (spliced asynchronously: the clipboard's own content is written into the
 * stream from this main loop) */
static void on_splice_done(GObject* source, GAsyncResult* result, gpointer data) {
    Read* r = data;
    if (g_output_stream_splice_finish(G_OUTPUT_STREAM(source), result, NULL) >= 0) {
        r->bytes = g_memory_output_stream_steal_as_bytes(G_MEMORY_OUTPUT_STREAM(r->out));
    }
    g_object_unref(r->out);
    r->done = TRUE;
}

static void on_read_done(GObject* source, GAsyncResult* result, gpointer data) {
    Read* r = data;
    GInputStream* in = gdk_clipboard_read_finish(GDK_CLIPBOARD(source), result, NULL, NULL);
    if (in == NULL) {
        r->done = TRUE;
        return;
    }
    r->out = g_memory_output_stream_new_resizable();
    g_output_stream_splice_async(r->out, in, G_OUTPUT_STREAM_SPLICE_CLOSE_SOURCE | G_OUTPUT_STREAM_SPLICE_CLOSE_TARGET,
                                 G_PRIORITY_DEFAULT, NULL, on_splice_done, r);
    g_object_unref(in);
}

/* The main loop run until r is done (5 s at most) */
static void wait_read(Read* r) {
    gint64 end = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    while (!r->done && g_get_monotonic_time() < end) g_main_context_iteration(NULL, FALSE);
}

static void on_text_done(GObject* source, GAsyncResult* result, gpointer data) {
    Read* r = data;
    gchar* text = gdk_clipboard_read_text_finish(GDK_CLIPBOARD(source), result, NULL);
    if (text != NULL) r->bytes = g_bytes_new_take(text, strlen(text));
    r->done = TRUE;
}

static void clipboard_state(PageSide* w, GString* s) {
    GdkClipboard* clip = gtk_widget_get_clipboard(w->win);
    GdkContentFormats* f = gdk_clipboard_get_formats(clip);
    gchar* fs = gdk_content_formats_to_string(f);
    g_string_append_printf(s, "clipboard %s\n", fs);
    g_free(fs);
    if (gdk_content_formats_contain_mime_type(f, CLIP_MIME)) {
        static const gchar* MIMES[] = {CLIP_MIME, NULL};
        Read r = {0};
        gdk_clipboard_read_async(clip, MIMES, G_PRIORITY_DEFAULT, NULL, on_read_done, &r);
        wait_read(&r);
        if (r.bytes != NULL) {
            gchar* text = g_strndup(g_bytes_get_data(r.bytes, NULL), g_bytes_get_size(r.bytes));
            gchar* a = page_side_replace(text, w->dir2, "<other>");
            gchar* b = page_side_replace(a, w->dir, "<note>");
            g_string_append_printf(s, "blocks %s\n", b);
            g_free(a);
            g_free(b);
            g_free(text);
            g_bytes_unref(r.bytes);
        }
    }
    if (gdk_content_formats_contain_gtype(f, G_TYPE_STRING)) {
        Read r = {0};
        gdk_clipboard_read_text_async(clip, NULL, on_text_done, &r);
        wait_read(&r);
        if (r.bytes != NULL) {
            g_string_append_printf(s, "text %.*s\n", (int)g_bytes_get_size(r.bytes),
                                   (const gchar*)g_bytes_get_data(r.bytes, NULL));
            g_bytes_unref(r.bytes);
        }
    }
}

static void media_state(const gchar* dir, GString* s) {
    gchar* media = g_build_filename(dir, "media", NULL);
    GDir* d = g_dir_open(media, 0, NULL);
    GPtrArray* names = g_ptr_array_new_with_free_func(g_free);
    for (const gchar* n; d != NULL && (n = g_dir_read_name(d)) != NULL;) g_ptr_array_add(names, g_strdup(n));
    if (d != NULL) g_dir_close(d);
    g_ptr_array_sort_values(names, (GCompareFunc)g_strcmp0);
    g_string_append(s, "media");
    for (guint i = 0; i < names->len; i++) {
        gchar* path = g_build_filename(media, g_ptr_array_index(names, i), NULL);
        gchar* data = NULL;
        gsize len = 0;
        g_file_get_contents(path, &data, &len, NULL);
        gchar* sum = g_compute_checksum_for_data(G_CHECKSUM_MD5, (const guchar*)data, len);
        g_string_append_printf(s, " %s:%.8s", (const gchar*)g_ptr_array_index(names, i), sum);
        g_free(sum);
        g_free(data);
        g_free(path);
    }
    g_string_append_c(s, '\n');
    g_ptr_array_unref(names);
    g_free(media);
}

static void random_selection(PageSide* w, GString* s) {
    CanvasItem* items[64];
    gint n = page_side_items(w, items, 64);
    gint k = gtk_side_pick(5);
    canvas_page_selection_clear(w->page);
    if (k == 0 || n == 0) {
        g_string_append(s, " none");
    } else if (k == 1) {
        canvas_page_select_all(w->page);
        g_string_append(s, " all");
    } else {
        gint m = k == 2 ? 1 : 1 + gtk_side_pick(n);
        for (gint i = 0; i < m; i++) {
            gint j = gtk_side_pick(n);
            g_string_append_printf(s, " %d", j);
            canvas_page_select_toggle(w->page, items[j]);
        }
    }
}

/* The clipboard set from outside: k as below (-1: at random), text the
 * index of the text for k 6 and 7 (-1: at random) */
static void set_clipboard(PageSide* w, GString* s, gint k, gint text) {
    GdkClipboard* clip = gtk_widget_get_clipboard(w->win);
    if (k < 0) k = gtk_side_pick(11);
    g_string_append_printf(s, "clipboard set %d", k);
    if (k == 9) {
        /* Blocks of the note, a picture and text at once */
        CanvasDoc* doc = canvas_doc_new();
        page_side_block(doc);
        gchar* xml = canvas_doc_to_xml(doc);
        canvas_doc_free(doc);
        gchar* data = g_strconcat(w->dir, "\n", xml, NULL);
        g_free(xml);
        GBytes* bytes = g_bytes_new_take(data, strlen(data));
        GdkPixbuf* pb = gdk_pixbuf_new(GDK_COLORSPACE_RGB, FALSE, 8, 40, 30);
        gdk_pixbuf_fill(pb, 0x3060c0ff);
        GdkTexture* t = gdk_texture_new_for_pixbuf(pb);
        GdkContentProvider* all[3] = {gdk_content_provider_new_for_bytes(CLIP_MIME, bytes),
                                      gdk_content_provider_new_typed(GDK_TYPE_TEXTURE, t),
                                      gdk_content_provider_new_typed(G_TYPE_STRING, "all three")};
        GdkContentProvider* u = gdk_content_provider_new_union(all, 3);
        gdk_clipboard_set_content(clip, u);
        g_object_unref(u);
        g_object_unref(t);
        g_object_unref(pb);
        g_bytes_unref(bytes);
    } else if (k <= 2 || k == 10) {
        /* Blocks of the other note (k 0), with no note line (1) or no line
         * at all (10), broken (2) */
        CanvasDoc* doc = canvas_doc_new();
        gint n = 1 + gtk_side_pick(3);
        for (gint i = 0; i < n; i++) page_side_block(doc);
        if (gtk_side_pick(2) == 0) canvas_doc_add_image(doc, 20, 30, 50, 40, "media/0001.png");
        gchar* xml = canvas_doc_to_xml(doc);
        canvas_doc_free(doc);
        gchar* data = k == 0 ? g_strconcat(w->dir2, "\n", xml, NULL)
                      : k == 1 || k == 10 ? g_strdup(xml)
                               : g_strconcat(w->dir2, "\n<page><block kind=", NULL);
        if (k == 10) g_strdelimit(data, "\n", ' '); /* no line at all */
        GBytes* bytes = g_bytes_new_take(data, strlen(data));
        GdkContentProvider* pr = gdk_content_provider_new_for_bytes(CLIP_MIME, bytes);
        gdk_clipboard_set_content(clip, pr);
        g_object_unref(pr);
        g_bytes_unref(bytes);
        g_free(xml);
    } else if (k <= 5) {
        GdkPixbuf* pb = gdk_pixbuf_new(GDK_COLORSPACE_RGB, FALSE, 8, 3 + gtk_side_pick(30), 3 + gtk_side_pick(30));
        gdk_pixbuf_fill(pb, (guint32)gtk_side_pick(1 << 30) << 2);
        GdkTexture* t = gdk_texture_new_for_pixbuf(pb);
        if (k == 5) {
            GdkContentProvider* both[2] = {gdk_content_provider_new_typed(GDK_TYPE_TEXTURE, t),
                                           gdk_content_provider_new_typed(G_TYPE_STRING, "and text")};
            GdkContentProvider* u = gdk_content_provider_new_union(both, 2);
            gdk_clipboard_set_content(clip, u);
            g_object_unref(u);
        } else {
            gdk_clipboard_set_texture(clip, t);
        }
        g_object_unref(t);
        g_object_unref(pb);
    } else if (k <= 7) {
        static const gchar* const TEXTS[] = {"pasted", "", "two\nlines", "bad \xff utf8", "é", "more \xc3 bad"};
        gdk_clipboard_set_text(clip, text >= 0 ? TEXTS[text] : GTK_SIDE_SOME(TEXTS));
    } else {
        gdk_clipboard_set_content(clip, NULL);
    }
}

static void run(guint rounds) {
    GString* s = g_string_new(NULL);
    for (guint round = 0; round < rounds; round++) {
        PageSide w;
        page_side_open(&w, round, gtk_side_pick(8));
        if (w.page == NULL) {
            page_side_record("open", "no page");
            page_side_close(&w);
            continue;
        }
        gint steps = 4 + gtk_side_pick(10);
        for (gint i = 0; i < steps; i++) {
            CanvasPage* p = w.page;
            gint op = gtk_side_pick(18);
            p->pointer_in = gtk_side_pick(2);
            p->pointer_x = gtk_side_pick(600) - 20;
            p->pointer_y = gtk_side_pick(500) - 20;
            g_string_append_printf(s, "op %d pointer %d %.0f,%.0f select", op, p->pointer_in, p->pointer_x,
                                   p->pointer_y);
            random_selection(&w, s);
            g_string_append_c(s, ':');
            gchar* saved_dir = NULL;
            if (gtk_side_pick(14) == 0) {
                /* No note open */
                saved_dir = p->dir;
                p->dir = NULL;
                g_string_append(s, " (no note)");
            }
            gint x = gtk_side_pick(700) - 50, y = gtk_side_pick(600) - 50;
            gint r = -1;
            switch (op) {
            case 0:
            case 1:
                CALL(canvas_clip_duplicate)(p);
                g_string_append(s, " duplicate");
                break;
            case 2:
            case 3:
            case 4: {
                gboolean cut = gtk_side_pick(2);
                r = CALL(canvas_clip_copy)(p, cut);
                g_string_append_printf(s, " copy cut %d", cut);
                break;
            }
            case 5:
            case 6:
                r = CALL(canvas_clip_paste)(p);
                g_string_append(s, " paste");
                break;
            case 7:
                r = CALL(canvas_clip_paste_picture)(p, x, y);
                g_string_append_printf(s, " paste picture at %d,%d", x, y);
                break;
            case 8:
            case 9:
                r = CALL(canvas_clip_paste_at)(p, x, y);
                g_string_append_printf(s, " paste at %d,%d", x, y);
                break;
            case 10:
                r = CALL(canvas_clip_can_paste)(p);
                g_string_append(s, " can paste");
                break;
            default:
                if (op >= 14) {
                    /* Set to blocks, a picture and text at once; blocks with
                     * no line at all; empty text; text not valid UTF-8 */
                    static const gint K[] = {9, 10, 6, 7}, TEXT[] = {-1, -1, 1, 3};
                    set_clipboard(&w, s, K[op - 14], TEXT[op - 14]);
                } else {
                    set_clipboard(&w, s, -1, -1);
                }
                r = CALL(canvas_clip_can_paste)(p);
                gint then = op >= 14 ? (gtk_side_pick(4) ? 1 : 2) : gtk_side_pick(3);
                if (then == 1) {
                    g_string_append_printf(s, " -> %d, paste at %d,%d", r, x, y);
                    r = CALL(canvas_clip_paste_at)(p, x, y);
                } else if (then == 2) {
                    g_string_append_printf(s, " -> %d, paste", r);
                    r = CALL(canvas_clip_paste)(p);
                }
                break;
            }
            g_string_append_printf(s, " -> %d\n", r);
            if (saved_dir != NULL) p->dir = saved_dir;
            /* While a paste is read: another note loaded, the page closed,
             * or no note */
            gint late = (op >= 5) ? gtk_side_pick(5) : 7;
            gchar* late_dir = NULL;
            if (late == 0) {
                g_string_append(s, "other note loaded\n");
                canvas_page_load(p, w.dir2, "Other");
            } else if (late == 1) {
                g_string_append(s, "closed\n");
                p->closed = TRUE;
            } else if (late == 2) {
                g_string_append(s, "no note\n");
                late_dir = p->dir;
                p->dir = NULL;
            }
            gtk_side_wait(w.win, 60);
            if (late == 1) p->closed = FALSE;
            if (late == 2) p->dir = late_dir;
            page_side_state(&w, s);
            media_state(p->dir, s);
            clipboard_state(&w, s);
            gchar* label = g_strdup_printf("round %u step %d", round, i);
            page_side_record(label, s->str);
            g_free(label);
            g_string_truncate(s, 0);
            if (late == 0) canvas_page_load(p, w.dir, "Note");
        }
        page_side_close(&w);
    }
    g_string_free(s, TRUE);
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "canvas_clip", run);
}
