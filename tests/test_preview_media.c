/* Unit tests of preview_media (rust/lookin/src/preview/preview_media.rs):
 * audio stops the video and plays its file, video stops the audio and
 * plays its file, a PDF or an image shows the text page and stops both
 * players; an image is decoded into the buffer and its neighbours in the
 * explorer are decoded ahead; leaving the players shows the text page and
 * stops both. The PDF preview (C) is wrapped: its calls are recorded with
 * the stack's page at that time. The players are seen on their streams
 * (the file they hold), the neighbours decoded ahead on the named pipes
 * they open. Waits poll. Needs a display: skipped without one. */
#include "preview/preview_media.h"
#include "explorer/explorer_row.h"
#include "explorer/explorer_tree.h"
#include "media/audio.h"
#include "media/video.h"
#include "preview/preview_state.h"
#include "media_test_files.h"
#include "display_test.h"

#include <fcntl.h>
#include <glib/gstdio.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

static GString* calls;

static const gchar* page(AppData* app) {
    if (app->preview_stack == NULL) return "-";
    return gtk_stack_get_visible_child_name(GTK_STACK(app->preview_stack));
}

static void record(const gchar* what, AppData* app, const gchar* name, const gchar* full) {
    g_string_append_printf(calls, "%s%s%s%s%s@%s;", what, name != NULL ? " " : "", name != NULL ? name : "",
                           full != NULL ? " " : "", full != NULL ? full : "", page(app));
}

void __wrap_render_pdf_preview(AppData* app, const gchar* name, const gchar* full);
void __wrap_render_pdf_preview(AppData* app, const gchar* name, const gchar* full) {
    record("pdf", app, name, full);
}

typedef struct {
    AppData* app;
    GtkWidget* win;
} Fixture;

static GtkWidget* find_named(GtkWidget* root, const gchar* name) {
    if (root == NULL) return NULL;
    if (g_strcmp0(gtk_widget_get_name(root), name) == 0) return root;
    for (GtkWidget* c = gtk_widget_get_first_child(root); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = find_named(c, name);
        if (f != NULL) return f;
    }
    return NULL;
}

/* The file a player's stream holds ("-": none) */
static gchar* playing_file(Fixture* f, gboolean video) {
    GtkWidget* w = find_named(f->app->preview_stack, video ? "video-player" : "audio-controls");
    GtkMediaStream* st = video ? gtk_video_get_media_stream(GTK_VIDEO(w))
                               : gtk_media_controls_get_media_stream(GTK_MEDIA_CONTROLS(w));
    GFile* file = st != NULL ? gtk_media_file_get_file(GTK_MEDIA_FILE(st)) : NULL;
    return file != NULL ? g_file_get_basename(file) : g_strdup("-");
}

static void assert_files(Fixture* f, const gchar* audio, const gchar* video) {
    gchar* a = playing_file(f, FALSE);
    gchar* v = playing_file(f, TRUE);
    g_assert_cmpstr(a, ==, audio);
    g_assert_cmpstr(v, ==, video);
    g_free(a);
    g_free(v);
}

static void setup(Fixture* f) {
    f->app = g_new0(AppData, 1);
    f->win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(f->win), 400, 300);
    GtkWidget* view = gtk_text_view_new();
    f->app->text_view = view;
    f->app->buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(view));
    GtkWidget* stack = gtk_stack_new();
    gtk_stack_add_named(GTK_STACK(stack), view, "text");
    gtk_window_set_child(GTK_WINDOW(f->win), stack);
    f->app->preview_stack = stack;
    f->app->window = GTK_WINDOW(f->win);
    audio_preview_init(f->app);
    video_preview_init(f->app);
    gtk_window_present(GTK_WINDOW(f->win));
    calls = g_string_new(NULL);
}

static void teardown(Fixture* f) {
    audio_preview_free(f->app);
    video_preview_free(f->app);
    preview_state_free(f->app);
    if (f->app->preview_cancellable != NULL) {
        g_cancellable_cancel(f->app->preview_cancellable);
        g_clear_object(&f->app->preview_cancellable);
    }
    gtk_window_destroy(GTK_WINDOW(f->win));
    g_string_free(calls, TRUE);
    g_free(f->app);
}

static const gchar* label_text(Fixture* f, const gchar* name) {
    return gtk_label_get_text(GTK_LABEL(find_named(f->app->preview_stack, name)));
}

static void test_players(void) {
    if (no_display()) return;
    Fixture f;
    setup(&f);
    gchar* dir = g_dir_make_tmp("preview_media-XXXXXX", NULL);
    gchar* a = g_build_filename(dir, "a.ogg", NULL);
    gchar* v = g_build_filename(dir, "v.mkv", NULL);
    g_file_set_contents(a, "not audio", -1, NULL);
    g_file_set_contents(v, "not video", -1, NULL);
    /* Audio: the video stopped, the audio page */
    preview_media_show(f.app, FILE_KIND_VIDEO, "v.mkv", v);
    assert_files(&f, "-", "v.mkv");
    preview_media_show(f.app, FILE_KIND_AUDIO, "Song.ogg", a);
    assert_files(&f, "a.ogg", "-");
    g_assert_cmpstr(page(f.app), ==, "audio");
    /* The name shown, the file played */
    g_assert_cmpstr(label_text(&f, "audio-title"), ==, "Song.ogg");
    /* Video: the audio stopped */
    preview_media_show(f.app, FILE_KIND_VIDEO, "Movie.mkv", v);
    assert_files(&f, "-", "v.mkv");
    g_assert_cmpstr(page(f.app), ==, "video");
    g_assert_cmpstr(label_text(&f, "video-title"), ==, "Movie.mkv");
    /* PDF: the text page shown, both stopped, then the PDF */
    preview_media_show(f.app, FILE_KIND_AUDIO, "a.ogg", a);
    g_string_truncate(calls, 0);
    preview_media_show(f.app, FILE_KIND_PDF, "Doc.pdf", "/x/d.pdf");
    g_assert_cmpstr(calls->str, ==, "pdf Doc.pdf /x/d.pdf@text;");
    assert_files(&f, "-", "-");
    /* Leaving: the text page, both stopped */
    preview_media_show(f.app, FILE_KIND_VIDEO, "v.mkv", v);
    preview_media_leave_players(f.app);
    g_assert_cmpstr(page(f.app), ==, "text");
    assert_files(&f, "-", "-");
    preview_media_show(f.app, FILE_KIND_AUDIO, "a.ogg", a);
    preview_media_leave_players(f.app);
    g_assert_cmpstr(page(f.app), ==, "text");
    assert_files(&f, "-", "-");
    g_assert_cmpstr(calls->str, ==, "pdf Doc.pdf /x/d.pdf@text;");
    /* Without a stack: the players stop all the same */
    preview_media_show(f.app, FILE_KIND_VIDEO, "v.mkv", v);
    GtkWidget* stack = f.app->preview_stack;
    f.app->preview_stack = NULL;
    preview_media_leave_players(f.app);
    f.app->preview_stack = stack;
    assert_files(&f, "-", "-");
    g_assert_cmpstr(page(f.app), ==, "video");
    g_unlink(a);
    g_unlink(v);
    g_rmdir(dir);
    g_free(a);
    g_free(v);
    g_free(dir);
    teardown(&f);
}

static gchar* buffer_text(AppData* app) {
    GtkTextIter a, b;
    gtk_text_buffer_get_bounds(app->buffer, &a, &b);
    return gtk_text_buffer_get_text(app->buffer, &a, &b, FALSE);
}

static void test_image(void) {
    if (no_display()) return;
    Fixture f;
    setup(&f);
    gchar* dir = g_dir_make_tmp("preview_media-XXXXXX", NULL);
    gchar* png = g_build_filename(dir, "pic.png", NULL);
    GdkPixbuf* pb = gdk_pixbuf_new(GDK_COLORSPACE_RGB, FALSE, 8, 30, 20);
    gdk_pixbuf_fill(pb, 0x336699ff);
    g_assert_true(gdk_pixbuf_save(pb, png, "png", NULL, NULL));
    g_object_unref(pb);
    /* The explorer: the image selected between two images, then a text
     * file; the neighbours are pipes (their opening is a decoding ahead) */
    ExplorerTree* tree = explorer_tree_new();
    f.app->tree = tree;
    ExplorerRow* root = explorer_tree_get_root(tree);
    const gchar* names[] = { "up.png", "pic.png", "down.png", "down2.png" };
    gchar* paths[4];
    ExplorerRow* rows[4];
    for (gint i = 0; i < 4; i++) {
        paths[i] = i == 1 ? g_strdup(png) : g_build_filename(dir, names[i], NULL);
        if (i != 1) g_assert_cmpint(mkfifo(paths[i], 0600), ==, 0);
        rows[i] = explorer_row_append(root, "file", names[i], names[i], paths[i]);
    }
    explorer_tree_select(tree, rows[1]);

    /* A PDF: nothing decoded ahead (no neighbour opened in half a second:
     * an absence, so a bounded wait) */
    preview_media_show(f.app, FILE_KIND_PDF, "d.pdf", "/x/d.pdf");
    gint64 quiet = g_get_monotonic_time() + G_USEC_PER_SEC / 2;
    while (g_get_monotonic_time() < quiet) {
        g_main_context_iteration(NULL, FALSE);
        for (gint i = 0; i < 4; i++) {
            if (i == 1) continue;
            int fd = open(paths[i], O_WRONLY | O_NONBLOCK);
            g_assert_cmpint(fd, <, 0);
        }
        g_usleep(2000);
    }
    g_string_truncate(calls, 0);

    gchar* a = g_build_filename(dir, "a.ogg", NULL);
    g_file_set_contents(a, "not audio", -1, NULL);
    preview_media_show(f.app, FILE_KIND_AUDIO, "a.ogg", a);
    g_assert_cmpstr(page(f.app), ==, "audio");
    preview_media_show(f.app, FILE_KIND_IMAGE, "Shown Picture.png", png);
    g_assert_cmpstr(page(f.app), ==, "text");
    assert_files(&f, "-", "-");
    g_assert_cmpstr(calls->str, ==, "");
    g_unlink(a);
    g_free(a);
    /* Each neighbour opened, the image shown with its name */
    GHashTable* opened = g_hash_table_new(g_str_hash, g_str_equal);
    gint64 cap = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    gchar* text = NULL;
    while (g_get_monotonic_time() < cap) {
        while (g_main_context_iteration(NULL, FALSE)) {
        }
        for (gint i = 0; i < 4; i++) {
            if (i == 1) continue;
            int fd = open(paths[i], O_WRONLY | O_NONBLOCK);
            if (fd >= 0) {
                close(fd);
                g_hash_table_add(opened, (gpointer)names[i]);
            }
        }
        g_free(text);
        text = buffer_text(f.app);
        if (g_hash_table_size(opened) == 3 && strstr(text, "Shown Picture.png") != NULL) break;
        g_usleep(2000);
    }
    g_assert_cmpuint(g_hash_table_size(opened), ==, 3);
    g_assert_nonnull(strstr(text, "Shown Picture.png"));
    g_assert_nonnull(strstr(text, "30"));
    g_free(text);
    g_hash_table_destroy(opened);

    for (gint i = 0; i < 4; i++) {
        g_unlink(paths[i]);
        g_free(paths[i]);
    }
    g_object_unref(tree);
    f.app->tree = NULL;
    teardown(&f);
    g_rmdir(dir);
    g_free(png);
    g_free(dir);
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    media_test_init(); /* a silent GStreamer, when there is one */
    g_test_add_func("/preview_media/players", test_players);
    g_test_add_func("/preview_media/image", test_image);
    return g_test_run();
}
