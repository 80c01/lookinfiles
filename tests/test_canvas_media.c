/* Unit tests of canvas_media (rust/lookin/src/canvas/canvas_media.rs): what
 * the clipboard holds, a picture saved under the note's media/ folder, and
 * dropped files (pictures copied there with their extension, the others
 * skipped, a picture named as text too, each new picture called back at its
 * place). Needs a display (the clipboard): skipped without one. */
#include "canvas/canvas_media.h"
#include "display_test.h"

#include <gdk-pixbuf/gdk-pixbuf.h>
#include <glib/gstdio.h>

static GString* calls;

static void on_picture(CanvasPage* p, const gchar* src, gint x, gint y, gint w, gint h) {
    g_string_append_printf(calls, "%s %d,%d %dx%d %p;", src, x, y, w, h, (gpointer)p);
}

static GdkTexture* texture_new(gint w, gint h) {
    GdkPixbuf* pb = gdk_pixbuf_new(GDK_COLORSPACE_RGB, FALSE, 8, w, h);
    gdk_pixbuf_fill(pb, 0x336699ff);
    GdkTexture* t = gdk_texture_new_for_pixbuf(pb);
    g_object_unref(pb);
    return t;
}

static void save_png(const gchar* path, gint w, gint h) {
    GdkPixbuf* pb = gdk_pixbuf_new(GDK_COLORSPACE_RGB, TRUE, 8, w, h);
    gdk_pixbuf_fill(pb, 0x11223344);
    g_assert_true(gdk_pixbuf_save(pb, path, "png", NULL, NULL));
    g_object_unref(pb);
}

static void remove_tree(const gchar* dir) {
    GDir* d = g_dir_open(dir, 0, NULL);
    if (d != NULL) {
        const gchar* name;
        while ((name = g_dir_read_name(d)) != NULL) {
            gchar* f = g_build_filename(dir, name, NULL);
            if (g_file_test(f, G_FILE_TEST_IS_DIR)) remove_tree(f);
            else g_remove(f);
            g_free(f);
        }
        g_dir_close(d);
    }
    g_rmdir(dir);
}

static void test_clipboard(void) {
    if (no_display()) return;
    GdkClipboard* clip = gdk_display_get_clipboard(gdk_display_get_default());
    g_assert_false(canvas_media_clipboard_has_picture(NULL));
    g_assert_false(canvas_media_clipboard_has_text(NULL));
    gdk_clipboard_set_text(clip, "words");
    g_assert_false(canvas_media_clipboard_has_picture(clip));
    g_assert_true(canvas_media_clipboard_has_text(clip));
    GdkTexture* t = texture_new(4, 3);
    gdk_clipboard_set_texture(clip, t);
    g_assert_true(canvas_media_clipboard_has_picture(clip));
    g_assert_false(canvas_media_clipboard_has_text(clip));
    gdk_clipboard_set_content(clip, NULL);
    g_assert_false(canvas_media_clipboard_has_picture(clip));
    g_object_unref(t);
}

static void test_save(void) {
    if (no_display()) return;
    gchar* dir = g_dir_make_tmp("canvas-media-XXXXXX", NULL);
    GdkTexture* t = texture_new(5, 7);
    g_assert_null(canvas_media_save_texture(NULL, dir));
    g_assert_null(canvas_media_save_texture(t, NULL));
    /* media/ made, numbered after the highest there */
    gchar* src = canvas_media_save_texture(t, dir);
    g_assert_cmpstr(src, ==, "media/0001.png");
    gchar* full = g_build_filename(dir, src, NULL);
    GdkTexture* back = gdk_texture_new_from_filename(full, NULL);
    g_assert_nonnull(back);
    g_assert_cmpint(gdk_texture_get_width(back), ==, 5);
    g_assert_cmpint(gdk_texture_get_height(back), ==, 7);
    g_object_unref(back);
    g_free(full);
    g_free(src);
    src = canvas_media_save_texture(t, dir);
    g_assert_cmpstr(src, ==, "media/0002.png");
    g_free(src);
    /* media/ cannot be made (a file in its way): NULL */
    gchar* other = g_build_filename(dir, "other", NULL);
    g_mkdir(other, 0755);
    gchar* blocker = g_build_filename(other, "media", NULL);
    g_file_set_contents(blocker, "x", -1, NULL);
    g_assert_null(canvas_media_save_texture(t, other));
    g_free(blocker);
    g_free(other);
    g_object_unref(t);
    remove_tree(dir);
    g_free(dir);
}

static void test_drop(void) {
    if (no_display()) return;
    calls = g_string_new(NULL);
    gchar* dir = g_dir_make_tmp("canvas-media-XXXXXX", NULL);
    gchar* note = g_build_filename(dir, "note", NULL);
    g_mkdir(note, 0755);
    gchar* a = g_build_filename(dir, "a.PNG", NULL);
    gchar* text = g_build_filename(dir, "t.txt", NULL);
    gchar* fake = g_build_filename(dir, "fake.png", NULL);
    gchar* noext = g_build_filename(dir, "plain", NULL);
    gchar* missing = g_build_filename(dir, "missing.png", NULL);
    save_png(a, 3, 2);
    save_png(noext, 6, 4);
    g_file_set_contents(text, "text", -1, NULL);
    g_file_set_contents(fake, "\x89PNG broken", -1, NULL);
    GSList* list = NULL;
    const gchar* order[] = {text, a, missing, fake, noext};
    for (guint i = 0; i < G_N_ELEMENTS(order); i++) list = g_slist_append(list, g_file_new_for_path(order[i]));
    GValue v = G_VALUE_INIT;
    g_value_init(&v, GDK_TYPE_FILE_LIST);
    g_value_take_boxed(&v, gdk_file_list_new_from_list(list));
    g_slist_free_full(list, g_object_unref);
    CanvasPage* page = (CanvasPage*)GINT_TO_POINTER(0x10);
    g_assert_false(canvas_media_drop_files(&v, NULL, 0, 0, 10, on_picture, page));
    g_assert_cmpstr(calls->str, ==, "");
    /* The two pictures, the second one step further; the extension kept
     * (png without one) */
    g_assert_true(canvas_media_drop_files(&v, note, 40, 50, 24, on_picture, page));
    g_assert_cmpstr(calls->str, ==, "media/0001.PNG 40,50 3x2 0x10;media/0002.png 64,74 6x4 0x10;");
    gchar* copy = g_build_filename(note, "media", "0002.png", NULL);
    gchar *x = NULL, *y = NULL;
    gsize lx = 0, ly = 0;
    g_assert_true(g_file_get_contents(copy, &x, &lx, NULL));
    g_assert_true(g_file_get_contents(noext, &y, &ly, NULL));
    g_assert_cmpmem(x, lx, y, ly);
    g_free(x);
    g_free(y);
    g_free(copy);
    /* No callback: copied all the same */
    g_string_truncate(calls, 0);
    g_assert_true(canvas_media_drop_files(&v, note, 0, 0, 5, NULL, page));
    gchar* third = g_build_filename(note, "media", "0004.png", NULL);
    g_assert_true(g_file_test(third, G_FILE_TEST_EXISTS));
    g_free(third);
    g_value_unset(&v);
    /* Only files that are not pictures (a picture named as text is not one);
     * a value of another type */
    gchar* astxt = g_build_filename(dir, "shot.txt", NULL);
    save_png(astxt, 2, 2);
    g_value_init(&v, GDK_TYPE_FILE_LIST);
    list = g_slist_append(NULL, g_file_new_for_path(text));
    list = g_slist_append(list, g_file_new_for_path(astxt));
    g_value_take_boxed(&v, gdk_file_list_new_from_list(list));
    g_assert_false(canvas_media_drop_files(&v, note, 0, 0, 5, on_picture, page));
    g_value_unset(&v);
    g_slist_free_full(list, g_object_unref);
    /* A name ending with a dot: png */
    gchar* dot = g_build_filename(dir, "dot.", NULL);
    save_png(dot, 2, 3);
    g_value_init(&v, GDK_TYPE_FILE_LIST);
    list = g_slist_append(NULL, g_file_new_for_path(dot));
    g_value_take_boxed(&v, gdk_file_list_new_from_list(list));
    g_assert_true(canvas_media_drop_files(&v, note, 1, 2, 5, on_picture, page));
    g_assert_cmpstr(calls->str, ==, "media/0005.png 1,2 2x3 0x10;");
    g_string_truncate(calls, 0);
    g_value_unset(&v);
    g_slist_free_full(list, g_object_unref);
    list = NULL;
    g_value_init(&v, G_TYPE_STRING);
    g_value_set_string(&v, a);
    g_assert_false(canvas_media_drop_files(&v, note, 0, 0, 5, on_picture, page));
    g_value_unset(&v);
    g_assert_cmpstr(calls->str, ==, "");
    g_slist_free_full(list, g_object_unref);
    g_free(a);
    g_free(text);
    g_free(astxt);
    g_free(dot);
    g_free(fake);
    g_free(noext);
    g_free(missing);
    g_free(note);
    remove_tree(dir);
    g_free(dir);
    g_string_free(calls, TRUE);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/canvas_media/clipboard", test_clipboard);
    g_test_add_func("/canvas_media/save", test_save);
    g_test_add_func("/canvas_media/drop", test_drop);
    return g_test_run();
}
