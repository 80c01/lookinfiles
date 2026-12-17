/* Unit tests of audio (rust/lookin/src/media/audio.rs): the card built in
 * the preview stack; an MP3 made by hand (ID3 tags, a cover, no audio):
 * its title, tag line, cover, metadata line; the raw view (details, the
 * header detected, the hex dump; a missing file); stop, free, the API on
 * NULL. With GStreamer, on an Ogg tone made by the test (silent): played,
 * paused, toggled, the playback error of the MP3 without audio. Needs a
 * display: skipped without one. */
#include "media/audio.h"
#include "preview/preview_state.h"
#include "display_test.h"
#include "media_test_files.h"

static gchar* dir;

typedef struct {
    AppData* app;
    GtkWidget* win;
    GtkWidget* stack;
} Fixture;

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

static GtkWidget* find_named(GtkWidget* root, const gchar* name) {
    if (root == NULL) return NULL;
    if (g_strcmp0(gtk_widget_get_name(root), name) == 0) return root;
    for (GtkWidget* c = gtk_widget_get_first_child(root); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = find_named(c, name);
        if (f != NULL) return f;
    }
    return NULL;
}

static void fixture_init(Fixture* f) {
    f->app = g_new0(AppData, 1);
    f->stack = gtk_stack_new();
    GtkWidget* view = gtk_text_view_new();
    gtk_stack_add_named(GTK_STACK(f->stack), view, "text");
    f->app->preview_stack = f->stack;
    f->app->text_view = view;
    f->app->buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(view));
    audio_preview_init(f->app);
    f->win = display_test_window(f->stack);
    f->app->window = GTK_WINDOW(f->win);
    GtkWidget* controls = find_named(f->stack, "audio-controls");
    gtk_media_stream_set_muted(gtk_media_controls_get_media_stream(GTK_MEDIA_CONTROLS(controls)), TRUE);
}

static void fixture_free(Fixture* f) {
    audio_preview_free(f->app);
    if (f->app->preview_cancellable != NULL) g_cancellable_cancel(f->app->preview_cancellable);
    spin(50);
    g_clear_object(&f->app->preview_cancellable);
    preview_state_free(f->app);
    gtk_window_destroy(GTK_WINDOW(f->win));
    spin(20);
    g_free(f->app);
}

static const gchar* label_of(Fixture* f, const gchar* name) {
    return gtk_label_get_label(GTK_LABEL(find_named(f->stack, name)));
}

static GtkMediaStream* stream_of(Fixture* f) {
    GtkWidget* controls = find_named(f->stack, "audio-controls");
    return gtk_media_controls_get_media_stream(GTK_MEDIA_CONTROLS(controls));
}

/* Spin until the label name is text (at most 10 s) */
static void poll_label(Fixture* f, const gchar* name, const gchar* text) {
    gint64 end = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    while (g_strcmp0(label_of(f, name), text) != 0 && g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
    g_assert_cmpstr(label_of(f, name), ==, text);
}

static gchar* path_of(const gchar* name) {
    return g_build_filename(dir, name, NULL);
}

static gchar* buffer_text(Fixture* f) {
    GtkTextIter a, b;
    gtk_text_buffer_get_bounds(f->app->buffer, &a, &b);
    return gtk_text_buffer_get_text(f->app->buffer, &a, &b, FALSE);
}

static void test_card(void) {
    if (no_display()) return;
    Fixture f;
    fixture_init(&f);
    g_assert_nonnull(f.app->audio);
    GtkWidget* card = find_named(f.stack, "audio-card");
    g_assert_nonnull(card);
    g_assert_cmpstr(label_of(&f, "audio-title"), ==, "Audio Preview");
    g_assert_false(gtk_widget_get_visible(find_named(f.stack, "audio-status")));
    g_assert_false(gtk_widget_get_visible(find_named(f.stack, "audio-tags")));
    g_assert_cmpint(gtk_image_get_pixel_size(GTK_IMAGE(find_named(f.stack, "audio-icon"))), ==, 64);
    g_assert_true(GTK_IS_MEDIA_FILE(stream_of(&f)));

    /* Tags and cover read in a thread */
    gchar* song = path_of("song.mp3");
    render_audio_preview(f.app, "song.mp3", song);
    g_assert_cmpstr(gtk_stack_get_visible_child_name(GTK_STACK(f.stack)), ==, "audio");
    g_assert_nonnull(f.app->preview_cancellable);
    g_assert_cmpstr(label_of(&f, "audio-title"), ==, "song.mp3");
    poll_label(&f, "audio-title", "Band — Song");
    GtkWidget* tags = find_named(f.stack, "audio-tags");
    g_assert_true(gtk_widget_get_visible(tags));
    g_assert_cmpstr(gtk_label_get_label(GTK_LABEL(tags)), ==, "Record · 2024 · Track 3/12 · Jazz");
    GtkWidget* icon = find_named(f.stack, "audio-icon");
    GtkWidget* cover = gtk_widget_get_next_sibling(icon);
    g_assert_false(gtk_widget_get_visible(icon));
    g_assert_true(gtk_widget_get_visible(cover));
    GdkPaintable* p = gtk_image_get_paintable(GTK_IMAGE(cover));
    g_assert_cmpint(gdk_paintable_get_intrinsic_width(p), ==, 30);
    g_assert_cmpint(gdk_paintable_get_intrinsic_height(p), ==, 20);
    const gchar* meta = label_of(&f, "audio-meta");
    g_assert_true(g_str_has_suffix(meta, "  •  [press m for details]"));
    GFile* file = gtk_media_file_get_file(GTK_MEDIA_FILE(stream_of(&f)));
    gchar* got = g_file_get_path(file);
    g_assert_cmpstr(got, ==, song);
    g_free(got);
    /* Rendered again: nothing changes */
    render_audio_preview(f.app, "other name", song);
    g_assert_cmpstr(label_of(&f, "audio-title"), ==, "Band — Song");

    /* No album, no cover: the icon back */
    gchar* plain = path_of("plain.mp3");
    render_audio_preview(f.app, "plain.mp3", plain);
    g_assert_true(gtk_widget_get_visible(icon));
    g_assert_false(gtk_widget_get_visible(cover));
    g_assert_false(gtk_widget_get_visible(tags));
    poll_label(&f, "audio-tags", "2024 · Track 3/12 · Jazz");
    g_assert_true(gtk_widget_get_visible(icon));

    /* Stopped: no file */
    audio_preview_stop(f.app);
    g_assert_null(gtk_media_file_get_file(GTK_MEDIA_FILE(stream_of(&f))));
    audio_preview_toggle_play(f.app);
    g_assert_false(gtk_media_stream_get_playing(stream_of(&f)));

    /* Freed: the API does nothing */
    audio_preview_free(f.app);
    g_assert_null(f.app->audio);
    audio_preview_free(f.app);
    audio_preview_stop(f.app);
    audio_preview_pause(f.app);
    audio_preview_toggle_play(f.app);
    render_audio_preview(f.app, "song.mp3", song);
    render_audio_preview(NULL, "song.mp3", song);
    render_audio_preview(f.app, NULL, song);
    render_audio_preview(f.app, "song.mp3", NULL);
    audio_preview_init(NULL);
    AppData* bare = g_new0(AppData, 1);
    audio_preview_init(bare);
    g_assert_null(bare->audio);
    g_free(bare);
    g_free(song);
    g_free(plain);
    fixture_free(&f);
}

static void test_raw(void) {
    if (no_display()) return;
    Fixture f;
    fixture_init(&f);
    gchar* song = path_of("song.mp3");
    render_audio_preview(f.app, "song.mp3", song);
    preview_state_set_raw(f.app, TRUE);
    render_audio_preview(f.app, "Song.MP3", song);
    /* The player stopped, the text page shown */
    g_assert_null(gtk_media_file_get_file(GTK_MEDIA_FILE(stream_of(&f))));
    g_assert_cmpstr(gtk_stack_get_visible_child_name(GTK_STACK(f.stack)), ==, "text");
    g_assert_false(gtk_text_view_get_wrap_mode(GTK_TEXT_VIEW(f.app->text_view)));
    g_assert_true(gtk_text_view_get_monospace(GTK_TEXT_VIEW(f.app->text_view)));
    gchar* text = buffer_text(&f);
    g_assert_true(g_str_has_prefix(text, "Song.MP3\n═══"));
    gchar* line = g_strdup_printf("Path:         %s\n", song);
    g_assert_nonnull(strstr(text, line));
    g_free(line);
    g_assert_nonnull(strstr(text, "\nFile:         Song.MP3\n"));
    g_assert_nonnull(strstr(text, "\nFormat:       MP3\n"));
    GStatBuf st;
    g_assert_cmpint(g_stat(song, &st), ==, 0);
    gchar* size = g_format_size((guint64)st.st_size);
    line = g_strdup_printf("\nSize:         %s (%" G_GINT64_FORMAT " bytes)\n", size, (gint64)st.st_size);
    g_assert_nonnull(strstr(text, line));
    g_free(line);
    g_free(size);
    line = g_strdup_printf("\nPermissions:  0%o\n", (unsigned)(st.st_mode & 0777));
    g_assert_nonnull(strstr(text, line));
    g_free(line);
    g_assert_nonnull(strstr(text, "\nModified:     "));
    g_assert_nonnull(strstr(text, "\nMode:         Text / Raw mode active\n"
                                  "              Press 'm' to switch to interactive audio player\n"));
    g_assert_nonnull(strstr(text, "Detected Header: ID3v2 header (MP3 audio)\n\n"));
    g_assert_nonnull(strstr(text, "=== File Header Dump (first 512 bytes) ===\n"
                                  "00000000  49 44 33 03 00 00 00 00  "));
    /* The last line: 512 = 32 lines of 16 */
    g_assert_nonnull(strstr(text, "\n000001f0  "));
    g_assert_null(strstr(text, "\n00000200  "));
    g_free(text);
    /* A short file: the last line padded */
    gchar* notes = path_of("notes.mp3");
    render_audio_preview(f.app, "notes.mp3", notes);
    text = buffer_text(&f);
    g_assert_null(strstr(text, "Detected Header"));
    g_assert_nonnull(strstr(text, "(first 30 bytes) ===\n"
                                  "00000000  54 68 65 73 65 20 61 72  65 20 6e 6f 74 65 73 2c  |These are notes,|\n"
                                  "00000010  7f 20 6e 6f 74 20 61 20  73 6f 6e 67 2e 0a        |. not a song..|\n"));
    /* Its sticky bit is not a permission */
    g_assert_nonnull(strstr(text, "\nPermissions:  0644\n"));
    g_free(text);
    /* A WAVE header */
    gchar* wave = path_of("head.wav");
    g_file_set_contents(wave, "RIFF\x24\0\0\0WAVEfmt ", 16, NULL);
    render_audio_preview(f.app, "head.wav", wave);
    text = buffer_text(&f);
    g_assert_nonnull(strstr(text, "\nDetected Header: RIFF WAVE container\n\n"));
    g_free(text);
    g_free(wave);
    /* A missing file */
    gchar* missing = path_of("missing.mp3");
    render_audio_preview(f.app, "missing.mp3", missing);
    text = buffer_text(&f);
    g_assert_true(g_str_has_suffix(text, "[ Cannot open file for reading ]\n"));
    g_assert_nonnull(strstr(text, "\nSize:         0 bytes (0 bytes)\n"));
    g_free(text);
    /* Back to the player */
    preview_state_set_raw(f.app, FALSE);
    render_audio_preview(f.app, "song.mp3", song);
    g_assert_cmpstr(gtk_stack_get_visible_child_name(GTK_STACK(f.stack)), ==, "audio");
    g_assert_nonnull(gtk_media_file_get_file(GTK_MEDIA_FILE(stream_of(&f))));
    g_free(song);
    g_free(notes);
    g_free(missing);
    fixture_free(&f);
}

static gboolean is_prepared(GtkMediaStream* s) {
    return gtk_media_stream_is_prepared(s);
}

static gboolean poll_for(GtkMediaStream* s, gboolean (*cond)(GtkMediaStream*)) {
    gint64 end = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    while (!cond(s) && g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
    return cond(s);
}

static void test_play(void) {
    if (no_display()) return;
    if (!media_test_init()) {
        g_test_skip("no GStreamer or no plugins to make the media files");
        return;
    }
    gchar* tone = media_test_make(dir, MEDIA_TEST_TONE);
    if (tone == NULL) {
        g_test_skip("the media files could not be made");
        return;
    }
    Fixture f;
    fixture_init(&f);
    render_audio_preview(f.app, "tone.ogg", tone);
    GtkMediaStream* s = stream_of(&f);
    g_assert_true(poll_for(s, is_prepared));
    poll_label(&f, "audio-title", "Lookin — Tone");
    poll_label(&f, "audio-tags", "Tests");
    g_assert_true(g_str_has_prefix(label_of(&f, "audio-meta"), "Vorbis"));
    audio_preview_toggle_play(f.app);
    g_assert_true(gtk_media_stream_get_playing(s));
    audio_preview_pause(f.app);
    g_assert_false(gtk_media_stream_get_playing(s));
    audio_preview_toggle_play(f.app);
    g_assert_true(gtk_media_stream_get_playing(s));
    audio_preview_toggle_play(f.app);
    g_assert_false(gtk_media_stream_get_playing(s));
    audio_preview_pause(f.app);
    g_assert_false(gtk_media_stream_get_playing(s));

    /* No audio in it: the warning */
    gchar* song = path_of("song.mp3");
    render_audio_preview(f.app, "song.mp3", song);
    GtkWidget* status = find_named(f.stack, "audio-status");
    g_assert_false(gtk_widget_get_visible(status));
    gint64 end = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    while (!gtk_widget_get_visible(status) && g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
    g_assert_true(gtk_widget_get_visible(status));
    g_assert_true(g_str_has_prefix(label_of(&f, "audio-status"), "Media playback warning: "));
    g_assert_true(g_str_has_suffix(label_of(&f, "audio-status"), " (press 'm' to inspect raw file details)"));
    /* Another file: the warning hidden */
    render_audio_preview(f.app, "tone.ogg", tone);
    g_assert_false(gtk_widget_get_visible(status));
    g_free(song);
    g_free(tone);
    fixture_free(&f);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    media_test_init(); /* a silent GStreamer, when there is one */
    dir = g_dir_make_tmp("test-audio-XXXXXX", NULL);
    gchar* p = g_build_filename(dir, "song.mp3", NULL);
    media_test_mp3(p, TRUE);
    g_free(p);
    p = g_build_filename(dir, "plain.mp3", NULL);
    media_test_mp3(p, FALSE);
    g_free(p);
    p = g_build_filename(dir, "notes.mp3", NULL);
    g_file_set_contents(p, "These are notes,\177 not a song.\n", -1, NULL);
    g_chmod(p, 01644);
    g_free(p);
    g_test_add_func("/audio/card", test_card);
    g_test_add_func("/audio/raw", test_raw);
    g_test_add_func("/audio/play", test_play);
    int rc = g_test_run();
    gchar* cmd = g_strdup_printf("rm -rf '%s'", dir);
    if (system(cmd) != 0) g_printerr("%s not removed\n", dir);
    g_free(cmd);
    g_free(dir);
    return rc;
}
