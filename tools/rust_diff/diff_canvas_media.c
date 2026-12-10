/* Differential test of canvas_media (tools/rust_difftest.sh
 * src/canvas/canvas_media.c), on the frame of gtk_side.h.
 *
 * Each round: a note folder (a media/ folder in it or not, now and then a
 * file in the way of media/) and a few files beside it: PNG and JPEG
 * pictures of random sizes (some PNG named .txt or ending with a dot), a
 * text file named .png, a broken PNG, a file without extension holding a
 * PNG, a folder, missing files. Random steps:
 * canvas_media_drop_files() of a random list of them (a value of another
 * type, the folder NULL, start places and offset steps at random, the
 * callback logging or NULL); canvas_media_save_texture() of a random
 * texture (into the note, NULL folder, a folder that cannot be made);
 * the display's clipboard set to a picture, text, both, nothing, then
 * has_picture / has_text (NULL too). Compared after each step: the
 * results, the callbacks logged (src, place, size, the page given), the
 * files of the note's media/ folder with the checksums of their bytes;
 * every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "canvas/canvas_media.h"
#include "gtk_side.h"

#include <gdk-pixbuf/gdk-pixbuf.h>

gboolean c_canvas_media_clipboard_has_picture(GdkClipboard* clipboard);
gboolean c_canvas_media_clipboard_has_text(GdkClipboard* clipboard);
gchar* c_canvas_media_save_texture(GdkTexture* texture, const gchar* dir);
gboolean c_canvas_media_drop_files(const GValue* value, const gchar* dir, gint start_x, gint start_y,
                                   gint offset_step, CanvasNewPictureFunc on_new_picture, CanvasPage* page);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GString* log_s;

static void on_new_picture(CanvasPage* p, const gchar* src, gint x, gint y, gint w, gint h) {
    g_string_append_printf(log_s, " picture(%p, %s, %d, %d, %d, %d)", (gpointer)p, src, x, y, w, h);
}

static GdkPixbuf* random_pixbuf(gint w, gint h, gboolean alpha) {
    GdkPixbuf* pb = gdk_pixbuf_new(GDK_COLORSPACE_RGB, alpha, 8, w, h);
    guchar* px = gdk_pixbuf_get_pixels(pb);
    gint stride = gdk_pixbuf_get_rowstride(pb), n = gdk_pixbuf_get_n_channels(pb);
    guint32 seed = (guint32)gtk_side_pick(1 << 30);
    for (gint y = 0; y < h; y++) {
        for (gint x = 0; x < w; x++) {
            seed = seed * 1103515245u + 12345u;
            guchar* p = px + y * stride + x * n;
            for (gint c = 0; c < n; c++) p[c] = (guchar)(seed >> (8 + 4 * c));
        }
    }
    return pb;
}

static void write_file(const gchar* path, const gchar* text) {
    g_file_set_contents(path, text, -1, NULL);
}

/* The files of dir/media, with the checksums of their bytes */
static void media_state(GString* s, const gchar* dir) {
    gchar* media = g_build_filename(dir, "media", NULL);
    GDir* d = g_dir_open(media, 0, NULL);
    if (d == NULL) {
        g_string_append_printf(s, " media: %s", g_file_test(media, G_FILE_TEST_EXISTS) ? "not a folder" : "none");
        g_free(media);
        return;
    }
    GPtrArray* names = g_ptr_array_new_with_free_func(g_free);
    const gchar* name;
    while ((name = g_dir_read_name(d)) != NULL) g_ptr_array_add(names, g_strdup(name));
    g_dir_close(d);
    g_ptr_array_sort_values(names, (GCompareFunc)g_strcmp0);
    g_string_append(s, " media:");
    for (guint i = 0; i < names->len; i++) {
        gchar* f = g_build_filename(media, g_ptr_array_index(names, i), NULL);
        gchar* data = NULL;
        gsize len = 0;
        g_file_get_contents(f, &data, &len, NULL);
        gchar* sum = g_compute_checksum_for_data(G_CHECKSUM_MD5, (const guchar*)data, len);
        g_string_append_printf(s, " %s(%zu %s)", (const gchar*)g_ptr_array_index(names, i), len, sum);
        g_free(sum);
        g_free(data);
        g_free(f);
    }
    g_ptr_array_unref(names);
    g_free(media);
}

static void run(guint rounds) {
    log_s = g_string_new(NULL);
    GdkClipboard* clip = gdk_display_get_clipboard(gdk_display_get_default());
    for (guint round = 0; round < rounds; round++) {
        /* Each side its own files: both sides run at once in DIFF_DIR */
        gchar* base = g_strdup_printf("%s/media-%d-round-%u", gtk_side_dir, gtk_side_me, round);
        gchar* note = g_build_filename(base, "note.canvas", NULL);
        g_mkdir_with_parents(note, 0755);
        gint way = gtk_side_pick(6);
        gchar* media = g_build_filename(note, "media", NULL);
        if (way == 0) write_file(media, "in the way");
        if (way == 1) g_mkdir_with_parents(media, 0755);
        g_free(media);
        /* The files */
        GPtrArray* files = g_ptr_array_new_with_free_func(g_free);
        GPtrArray* kinds = g_ptr_array_new();
        gint n = 3 + gtk_side_pick(6);
        for (gint i = 0; i < n; i++) {
            gint kind = gtk_side_pick(8);
            gchar* path = NULL;
            switch (kind) {
            case 0:
            case 1: {
                /* Named as a picture, as text, or ending with a dot */
                static const gchar* const NAMES[] = {"%s/picture%d.png", "%s/picture%d.png", "%s/shot%d.txt",
                                                     "%s/shot%d."};
                path = g_strdup_printf(NAMES[gtk_side_pick(4)], base, i);
                GdkPixbuf* pb = random_pixbuf(1 + gtk_side_pick(90), 1 + gtk_side_pick(90), gtk_side_pick(2));
                gdk_pixbuf_save(pb, path, "png", NULL, NULL);
                g_object_unref(pb);
                break;
            }
            case 2: {
                path = g_strdup_printf("%s/photo%d.JPG", base, i);
                GdkPixbuf* pb = random_pixbuf(1 + gtk_side_pick(90), 1 + gtk_side_pick(90), FALSE);
                gdk_pixbuf_save(pb, path, "jpeg", NULL, NULL);
                g_object_unref(pb);
                break;
            }
            case 3:
                path = g_strdup_printf("%s/text%d.png", base, i);
                write_file(path, "not a picture at all\n");
                break;
            case 4:
                path = g_strdup_printf("%s/noext%d", base, i);
                {
                    GdkPixbuf* pb = random_pixbuf(3, 4, FALSE);
                    gdk_pixbuf_save(pb, path, "png", NULL, NULL);
                    g_object_unref(pb);
                }
                break;
            case 5:
                path = g_strdup_printf("%s/folder%d.png", base, i);
                g_mkdir_with_parents(path, 0755);
                break;
            case 6:
                path = g_strdup_printf("%s/notes%d.txt", base, i);
                write_file(path, "plain text");
                break;
            default:
                path = g_strdup_printf("%s/missing%d.png", base, i);
                break;
            }
            g_ptr_array_add(files, path);
            g_ptr_array_add(kinds, GINT_TO_POINTER(kind));
        }
        GString* s = g_string_new(NULL);
        gint steps = 3 + gtk_side_pick(8);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(6);
            g_string_append_printf(s, "step %d: ", what);
            switch (what) {
            case 0:
            case 1:
            case 2: {
                GSList* list = NULL;
                gint k = gtk_side_pick(5);
                g_string_append(s, "drop");
                for (gint j = 0; j < k; j++) {
                    gint f = gtk_side_pick((gint)files->len);
                    g_string_append_printf(s, " %d(kind %d)", f, GPOINTER_TO_INT(g_ptr_array_index(kinds, f)));
                    list = g_slist_append(list, g_file_new_for_path(g_ptr_array_index(files, f)));
                }
                GValue v = G_VALUE_INIT;
                gboolean other = gtk_side_pick(10) == 0;
                if (other) {
                    g_value_init(&v, G_TYPE_STRING);
                    g_value_set_string(&v, "files");
                } else {
                    g_value_init(&v, GDK_TYPE_FILE_LIST);
                    g_value_take_boxed(&v, gdk_file_list_new_from_list(list));
                }
                g_slist_free_full(list, g_object_unref);
                gboolean null_dir = gtk_side_pick(10) == 0;
                gint x = gtk_side_pick(500) - 50, y = gtk_side_pick(500) - 50, step = gtk_side_pick(40) - 5;
                gboolean cb = gtk_side_pick(6) != 0;
                g_string_append_printf(s, "%s%s at %d,%d step %d%s", other ? " (a string)" : "",
                                       null_dir ? " (no folder)" : "", x, y, step, cb ? "" : " (no callback)");
                gboolean ok = CALL(canvas_media_drop_files)(&v, null_dir ? NULL : note, x, y, step,
                                                           cb ? on_new_picture : NULL, (CanvasPage*)GINT_TO_POINTER(0x40));
                g_value_unset(&v);
                g_string_append_printf(s, " -> %d", ok);
                break;
            }
            case 3:
            case 4: {
                gint w = 1 + gtk_side_pick(60), h = 1 + gtk_side_pick(60);
                GdkPixbuf* pb = random_pixbuf(w, h, gtk_side_pick(2));
                GdkTexture* t = gdk_texture_new_for_pixbuf(pb);
                g_object_unref(pb);
                gint where = gtk_side_pick(8);
                gchar* blocked = g_build_filename(base, "blocked", NULL);
                if (where == 1) {
                    write_file(blocked, "a file");
                }
                const gchar* dir = where == 0 ? NULL : where == 1 ? blocked : note;
                gboolean null_texture = gtk_side_pick(12) == 0;
                g_string_append_printf(s, "save %dx%d to %s%s", w, h, where == 0 ? "NULL" : where == 1 ? "a file's folder" : "the note",
                                       null_texture ? " (no texture)" : "");
                gchar* src = CALL(canvas_media_save_texture)(null_texture ? NULL : t, dir);
                g_string_append_printf(s, " -> %s", src != NULL ? src : "(null)");
                g_free(src);
                g_free(blocked);
                g_object_unref(t);
                break;
            }
            default: {
                gint k = gtk_side_pick(4);
                GdkPixbuf* pb = random_pixbuf(4, 4, FALSE);
                GdkTexture* t = gdk_texture_new_for_pixbuf(pb);
                g_object_unref(pb);
                if (k == 0) {
                    gdk_clipboard_set_texture(clip, t);
                } else if (k == 1) {
                    gdk_clipboard_set_text(clip, "text");
                } else if (k == 2) {
                    GdkContentProvider* both[2] = {gdk_content_provider_new_typed(GDK_TYPE_TEXTURE, t),
                                                   gdk_content_provider_new_typed(G_TYPE_STRING, "text")};
                    GdkContentProvider* u = gdk_content_provider_new_union(both, 2);
                    gdk_clipboard_set_content(clip, u);
                    g_object_unref(u);
                } else {
                    gdk_clipboard_set_content(clip, NULL);
                }
                g_object_unref(t);
                gboolean null_clip = gtk_side_pick(6) == 0;
                g_string_append_printf(s, "clipboard %d%s: picture %d text %d", k, null_clip ? " (NULL)" : "",
                                       CALL(canvas_media_clipboard_has_picture)(null_clip ? NULL : clip),
                                       CALL(canvas_media_clipboard_has_text)(null_clip ? NULL : clip));
                break;
            }
            }
            media_state(s, note);
            g_string_append_printf(s, "\nlog%s\n", log_s->str);
            g_string_truncate(log_s, 0);
            gchar* label = g_strdup_printf("round %u step %d", round, i);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_truncate(s, 0);
        }
        g_string_free(s, TRUE);
        g_ptr_array_unref(files);
        g_ptr_array_unref(kinds);
        gtk_side_remove_tree(base);
        g_free(note);
        g_free(base);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "canvas_media", run);
}
