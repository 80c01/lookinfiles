/* Unit tests of media_player (rust/lookin/src/media/media_player.rs): the
 * stream without a file and on what is not a player; with GStreamer, on
 * small files made by the test (media_test_files.h, silent): a movie's
 * audio tracks and subtitles (embedded, the files beside it) listed, set,
 * cycled, with a reload for another subtitle file; a seek, a play, a play
 * to the end; the frames and their size (pixel aspect ratio applied); the
 * errors of a file that is not a video and of a file that is not local;
 * the file cleared. Needs a display: skipped without one; the GStreamer
 * part skipped without GStreamer or its plugins. */
#include "media/media_player.h"
#include "display_test.h"
#include "media_test_files.h"

static gint changed;

static void on_changed(GtkMediaStream* stream, gpointer object) {
    (void)stream;
    (void)object;
    changed++;
}

#ifdef HAVE_GSTREAMER /* the helpers of the tests that play media files */
static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

/* Spin until cond(stream) (at most 10 s) */
static gboolean poll_for(GtkMediaStream* s, gboolean (*cond)(GtkMediaStream*)) {
    gint64 end = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    while (!cond(s) && g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
    return cond(s);
}

static gboolean is_prepared(GtkMediaStream* s) {
    return gtk_media_stream_is_prepared(s);
}

static gboolean has_frame(GtkMediaStream* s) {
    return gdk_paintable_get_intrinsic_width(GDK_PAINTABLE(s)) > 0;
}

static gboolean not_seeking(GtkMediaStream* s) {
    return !gtk_media_stream_is_seeking(s);
}

static gboolean has_error(GtkMediaStream* s) {
    return gtk_media_stream_get_error(s) != NULL;
}

static gboolean is_ended(GtkMediaStream* s) {
    return gtk_media_stream_get_ended(s);
}

static gboolean has_played(GtkMediaStream* s) {
    return gtk_media_stream_get_timestamp(s) > 200000;
}

static gint wanted;
static gboolean changed_enough(GtkMediaStream* s) {
    (void)s;
    return changed >= wanted;
}
#endif

static gchar* joined(GtkMediaStream* s, MediaTrackKind kind) {
    gchar** labels = media_player_track_labels(s, kind);
    gchar* text = labels != NULL ? g_strjoinv("|", labels) : g_strdup("(null)");
    g_strfreev(labels);
    return text;
}

static void assert_labels(GtkMediaStream* s, MediaTrackKind kind, const gchar* expected) {
    gchar* text = joined(s, kind);
    g_assert_cmpstr(text, ==, expected);
    g_free(text);
}

static void test_no_file(void) {
    if (no_display()) return;
    GtkMediaStream* s = media_player_new();
    g_assert_true(GTK_IS_MEDIA_FILE(s));
    g_assert_null(gtk_media_file_get_file(GTK_MEDIA_FILE(s)));
#ifdef HAVE_GSTREAMER
    assert_labels(s, MEDIA_TRACK_AUDIO, "");
    assert_labels(s, MEDIA_TRACK_SUBTITLE, "");
#else
    assert_labels(s, MEDIA_TRACK_AUDIO, "(null)");
#endif
    g_assert_cmpint(media_player_get_track(s, MEDIA_TRACK_AUDIO), ==, -1);
    g_assert_cmpint(media_player_get_track(s, MEDIA_TRACK_SUBTITLE), ==, -1);
    g_assert_false(media_player_cycle_track(s, MEDIA_TRACK_AUDIO));
    g_assert_false(media_player_cycle_track(s, MEDIA_TRACK_SUBTITLE));
    media_player_set_track(s, MEDIA_TRACK_AUDIO, 0);
#ifdef HAVE_GSTREAMER /* GTK's own streams assert when played with no file */
    gtk_media_stream_play(s);
#endif
    g_assert_false(gtk_media_stream_get_playing(s));
    g_assert_cmpint(gdk_paintable_get_intrinsic_width(GDK_PAINTABLE(s)), ==, 0);
    /* What is not a player: no choice of tracks, nothing connected */
    GtkMediaStream* plain = gtk_media_file_new();
    GObject* object = g_object_new(G_TYPE_OBJECT, NULL);
    g_assert_null(media_player_track_labels(plain, MEDIA_TRACK_AUDIO));
    g_assert_null(media_player_track_labels(NULL, MEDIA_TRACK_SUBTITLE));
    g_assert_cmpint(media_player_get_track(plain, MEDIA_TRACK_SUBTITLE), ==, -1);
    g_assert_cmpint(media_player_get_track(NULL, MEDIA_TRACK_AUDIO), ==, -1);
    g_assert_false(media_player_cycle_track(plain, MEDIA_TRACK_AUDIO));
    g_assert_false(media_player_cycle_track(NULL, MEDIA_TRACK_SUBTITLE));
    media_player_set_track(plain, MEDIA_TRACK_SUBTITLE, 0);
    media_player_set_track(NULL, MEDIA_TRACK_SUBTITLE, 0);
    media_player_connect_tracks_changed(plain, G_CALLBACK(on_changed), object);
    media_player_connect_tracks_changed(NULL, G_CALLBACK(on_changed), object);
    g_object_unref(object);
    g_object_unref(plain);
    g_object_unref(s);
}

#ifdef HAVE_GSTREAMER
static gchar* dir;

static GtkMediaStream* open_new(const gchar* name, GObject* watcher) {
    GtkMediaStream* s = media_player_new();
    gtk_media_stream_set_muted(s, TRUE);
    if (watcher != NULL) media_player_connect_tracks_changed(s, G_CALLBACK(on_changed), watcher);
    gchar* path = g_build_filename(dir, name, NULL);
    gtk_media_file_set_filename(GTK_MEDIA_FILE(s), path);
    g_free(path);
    return s;
}
#endif

static gboolean media_ready(void) {
#ifdef HAVE_GSTREAMER
    if (dir != NULL) return TRUE;
    if (!media_test_init()) return FALSE;
    dir = g_dir_make_tmp("test-media-player-XXXXXX", NULL);
    for (gint k = 0; k <= MEDIA_TEST_BEEP; k++) {
        gchar* path = media_test_make(dir, k);
        if (path == NULL) return FALSE;
        g_free(path);
    }
    gchar* notes = g_build_filename(dir, "notes.mkv", NULL);
    g_file_set_contents(notes, "These are notes, not a video.\n", -1, NULL);
    g_free(notes);
    return TRUE;
#else
    return FALSE;
#endif
}

static void test_tracks(void) {
    if (no_display()) return;
    if (!media_ready()) {
        g_test_skip("no GStreamer or no plugins to make the media files");
        return;
    }
#ifdef HAVE_GSTREAMER
    GObject* watcher = g_object_new(G_TYPE_OBJECT, NULL);
    changed = 0;
    GtkMediaStream* s = open_new("movie.mkv", watcher);
    g_assert_true(poll_for(s, is_prepared));
    g_assert_cmpint(changed, ==, 1);
    g_assert_true(gtk_media_stream_has_audio(s));
    g_assert_true(gtk_media_stream_has_video(s));
    g_assert_true(gtk_media_stream_is_seekable(s));
    g_assert_cmpint(gtk_media_stream_get_duration(s), ==, 4 * G_USEC_PER_SEC);
    assert_labels(s, MEDIA_TRACK_AUDIO, "English - Main|French - Commentary");
    /* The embedded track, then the files beside: "<base>.srt" first, the
     * first file shown from the start */
    assert_labels(s, MEDIA_TRACK_SUBTITLE, "German|movie.srt|movie.fr.srt");
    g_assert_cmpint(media_player_get_track(s, MEDIA_TRACK_AUDIO), ==, 0);
    g_assert_cmpint(media_player_get_track(s, MEDIA_TRACK_SUBTITLE), ==, 1);
    g_assert_true(poll_for(s, has_frame));
    g_assert_cmpint(gdk_paintable_get_intrinsic_width(GDK_PAINTABLE(s)), ==, 64);
    g_assert_cmpint(gdk_paintable_get_intrinsic_height(GDK_PAINTABLE(s)), ==, 48);
    g_assert_cmpfloat_with_epsilon(gdk_paintable_get_intrinsic_aspect_ratio(GDK_PAINTABLE(s)), 64.0 / 48.0, 1e-9);
    GdkPaintable* image = gdk_paintable_get_current_image(GDK_PAINTABLE(s));
    g_assert_true(GDK_IS_TEXTURE(image));
    g_assert_cmpint(gdk_texture_get_width(GDK_TEXTURE(image)), ==, 64);
    g_object_unref(image);

    /* A seek while paused */
    gtk_media_stream_seek(s, 1500000);
    g_assert_true(gtk_media_stream_is_seeking(s));
    g_assert_true(poll_for(s, not_seeking));
    g_assert_cmpint(gtk_media_stream_get_timestamp(s), ==, 1500000);

    /* Subtitles: the embedded track, off, another file (a reload) */
    media_player_set_track(s, MEDIA_TRACK_SUBTITLE, 0);
    g_assert_cmpint(changed, ==, 2);
    g_assert_cmpint(media_player_get_track(s, MEDIA_TRACK_SUBTITLE), ==, 0);
    media_player_set_track(s, MEDIA_TRACK_SUBTITLE, -1);
    g_assert_cmpint(media_player_get_track(s, MEDIA_TRACK_SUBTITLE), ==, -1);
    g_assert_cmpint(changed, ==, 3);
    g_assert_true(poll_for(s, not_seeking));
    spin(200);
    /* (From off, another file reloads with no text stream at all: the
     * embedded track goes from the list, the file is not shown. The C did
     * the same.) */
    media_player_set_track(s, MEDIA_TRACK_SUBTITLE, 0);
    g_assert_true(poll_for(s, not_seeking));
    spin(200);
    wanted = changed + 2; /* set, then the reload done */
    media_player_set_track(s, MEDIA_TRACK_SUBTITLE, 2);
    g_assert_true(poll_for(s, changed_enough));
    spin(300);
    g_assert_cmpint(gtk_media_stream_get_timestamp(s), ==, 1500000);
    assert_labels(s, MEDIA_TRACK_SUBTITLE, "German|movie.srt|movie.fr.srt");
    g_assert_cmpint(media_player_get_track(s, MEDIA_TRACK_SUBTITLE), ==, 2);
    /* Out of range: nothing */
    gint before = changed;
    media_player_set_track(s, MEDIA_TRACK_SUBTITLE, 3);
    media_player_set_track(s, MEDIA_TRACK_AUDIO, 2);
    media_player_set_track(s, MEDIA_TRACK_AUDIO, -1);
    g_assert_cmpint(changed, ==, before);
    g_assert_cmpint(media_player_get_track(s, MEDIA_TRACK_SUBTITLE), ==, 2);
    /* Cycled: after the last, off, then the first */
    g_assert_true(media_player_cycle_track(s, MEDIA_TRACK_SUBTITLE));
    g_assert_cmpint(media_player_get_track(s, MEDIA_TRACK_SUBTITLE), ==, -1);
    g_assert_true(media_player_cycle_track(s, MEDIA_TRACK_SUBTITLE));
    g_assert_cmpint(media_player_get_track(s, MEDIA_TRACK_SUBTITLE), ==, 0);
    g_assert_true(poll_for(s, not_seeking));
    spin(200);

    /* A play: the timestamp moves, then paused */
    gtk_media_stream_play(s);
    g_assert_true(gtk_media_stream_get_playing(s));
    gtk_media_stream_seek(s, 0);
    g_assert_true(poll_for(s, has_played));
    gtk_media_stream_pause(s);
    g_assert_false(gtk_media_stream_get_playing(s));

    /* The audio tracks (the next seek after a play: GStreamer deadlocks on
     * a seek after a change of audio track while paused) */
    gtk_media_stream_play(s);
    media_player_set_track(s, MEDIA_TRACK_AUDIO, 1);
    g_assert_cmpint(media_player_get_track(s, MEDIA_TRACK_AUDIO), ==, 1);
    g_assert_true(media_player_cycle_track(s, MEDIA_TRACK_AUDIO));
    g_assert_cmpint(media_player_get_track(s, MEDIA_TRACK_AUDIO), ==, 0);

    /* To the end */
    gtk_media_stream_seek(s, 3600000);
    g_assert_true(poll_for(s, is_ended));
    g_assert_false(gtk_media_stream_get_playing(s));
    g_assert_cmpint(gtk_media_stream_get_timestamp(s), ==, 4 * G_USEC_PER_SEC);

    /* Cleared: no tracks, no frame */
    before = changed;
    gtk_media_file_clear(GTK_MEDIA_FILE(s));
    g_assert_cmpint(changed, ==, before + 1);
    g_assert_false(gtk_media_stream_is_prepared(s));
    assert_labels(s, MEDIA_TRACK_AUDIO, "");
    assert_labels(s, MEDIA_TRACK_SUBTITLE, "");
    g_assert_cmpint(media_player_get_track(s, MEDIA_TRACK_SUBTITLE), ==, -1);
    g_assert_cmpint(gdk_paintable_get_intrinsic_width(GDK_PAINTABLE(s)), ==, 0);
    gtk_media_stream_play(s);
    g_assert_false(gtk_media_stream_get_playing(s));
    g_object_unref(s);

    /* The watcher gone: not called any more */
    s = open_new("movie.mkv", watcher);
    g_object_unref(watcher);
    before = changed;
    g_assert_true(poll_for(s, is_prepared));
    g_assert_cmpint(changed, ==, before);
    g_object_unref(s);
#endif
}

static void test_files(void) {
    if (no_display()) return;
    if (!media_ready()) {
        g_test_skip("no GStreamer or no plugins to make the media files");
        return;
    }
#ifdef HAVE_GSTREAMER
    /* Pixel aspect ratio 2:1: shown twice as wide */
    GtkMediaStream* s = open_new("clip.mkv", NULL);
    g_assert_true(poll_for(s, is_prepared));
    g_assert_false(gtk_media_stream_has_audio(s));
    g_assert_true(gtk_media_stream_has_video(s));
    assert_labels(s, MEDIA_TRACK_AUDIO, "");
    assert_labels(s, MEDIA_TRACK_SUBTITLE, "");
    g_assert_cmpint(media_player_get_track(s, MEDIA_TRACK_AUDIO), ==, -1);
    g_assert_false(media_player_cycle_track(s, MEDIA_TRACK_SUBTITLE));
    g_assert_true(poll_for(s, has_frame));
    g_assert_cmpint(gdk_paintable_get_intrinsic_width(GDK_PAINTABLE(s)), ==, 160);
    g_assert_cmpint(gdk_paintable_get_intrinsic_height(GDK_PAINTABLE(s)), ==, 40);
    g_assert_cmpfloat_with_epsilon(gdk_paintable_get_intrinsic_aspect_ratio(GDK_PAINTABLE(s)), 4.0, 1e-9);
    /* Another file in the same stream: the size goes with the old one */
    gchar* path = g_build_filename(dir, "tone.ogg", NULL);
    gtk_media_file_set_filename(GTK_MEDIA_FILE(s), path);
    g_free(path);
    g_assert_cmpint(gdk_paintable_get_intrinsic_width(GDK_PAINTABLE(s)), ==, 0);
    g_assert_true(poll_for(s, is_prepared));
    g_assert_true(gtk_media_stream_has_audio(s));
    g_assert_false(gtk_media_stream_has_video(s));
    /* The track named by its title tag */
    assert_labels(s, MEDIA_TRACK_AUDIO, "Tone");
    g_assert_cmpint(media_player_get_track(s, MEDIA_TRACK_AUDIO), ==, 0);
    g_assert_false(media_player_cycle_track(s, MEDIA_TRACK_AUDIO));
    GdkPaintable* image = gdk_paintable_get_current_image(GDK_PAINTABLE(s));
    g_assert_cmpint(gdk_paintable_get_intrinsic_width(image), ==, 0);
    g_object_unref(image);
    g_object_unref(s);

    /* No tags: the track by its number */
    s = open_new("beep.wav", NULL);
    g_assert_true(poll_for(s, is_prepared));
    assert_labels(s, MEDIA_TRACK_AUDIO, "Track 1");
    g_object_unref(s);

    /* Not a video */
    s = open_new("notes.mkv", NULL);
    g_assert_true(poll_for(s, has_error));
    g_object_unref(s);

    /* Not a local file */
    s = media_player_new();
    GFile* remote = g_file_new_for_uri("http://example.invalid/movie.mkv");
    gtk_media_file_set_file(GTK_MEDIA_FILE(s), remote);
    g_object_unref(remote);
    g_assert_nonnull(gtk_media_stream_get_error(s));
    g_assert_cmpstr(gtk_media_stream_get_error(s)->message, ==, "Only local files can be played");
    g_object_unref(s);
#endif
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/media_player/no_file", test_no_file);
    g_test_add_func("/media_player/tracks", test_tracks);
    g_test_add_func("/media_player/files", test_files);
    int rc = g_test_run();
#ifdef HAVE_GSTREAMER
    if (dir != NULL) {
        gchar* cmd = g_strdup_printf("rm -rf '%s'", dir);
        if (system(cmd) != 0) g_printerr("%s not removed\n", dir);
        g_free(cmd);
    }
#endif
    return rc;
}
