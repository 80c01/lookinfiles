/* Small media files made by the tests of the video and audio players
 * (media_player, track_menu, video, video_tab, audio) and their
 * differential harnesses, with GStreamer's test sources, and a silent
 * GStreamer: no sound device is opened (the audio sinks get rank none, so
 * playbin plays into a fakesink).
 *
 *     if (!media_test_init()) { g_test_skip(...); return; }
 *     gchar* movie = media_test_make(dir, MEDIA_TEST_MOVIE);
 *
 * Built without GStreamer (HAVE_GSTREAMER unset), media_test_init() is
 * FALSE and no file is made; media_test_mp3() makes its file by hand,
 * with or without GStreamer. */
#ifndef MEDIA_TEST_FILES_H
#define MEDIA_TEST_FILES_H

#include <gdk-pixbuf/gdk-pixbuf.h>
#include <glib.h>
#include <glib/gstdio.h>
#include <string.h>

#ifdef HAVE_GSTREAMER
#include <gst/gst.h>
#endif

typedef enum {
    /* movie.mkv: 4 s of 64x48 video (MJPEG, 10 fps), two audio tracks
     * (English "Main", French "Commentary"), one subtitle track (German);
     * beside it movie.srt and movie.fr.srt */
    MEDIA_TEST_MOVIE,
    /* clip.mkv: 3 s of 80x40 raw video (I420) with a pixel aspect ratio
     * of 2:1, no sound, no subtitle */
    MEDIA_TEST_CLIP,
    /* tone.ogg: 3 s of Vorbis, tagged (title "Tone", artist "Lookin",
     * album "Tests") */
    MEDIA_TEST_TONE,
    /* beep.wav: 3 s of PCM, no tags */
    MEDIA_TEST_BEEP,
} MediaTestKind;

#ifdef HAVE_GSTREAMER
static inline gboolean media_test_run(const gchar* desc) {
    GError* error = NULL;
    GstElement* pipeline = gst_parse_launch(desc, &error);
    if (pipeline == NULL || error != NULL) {
        g_clear_error(&error);
        if (pipeline != NULL) gst_object_unref(pipeline);
        return FALSE;
    }
    gst_element_set_state(pipeline, GST_STATE_PLAYING);
    GstBus* bus = gst_element_get_bus(pipeline);
    GstMessage* msg = gst_bus_timed_pop_filtered(bus, 20 * GST_SECOND, GST_MESSAGE_EOS | GST_MESSAGE_ERROR);
    gboolean ok = msg != NULL && GST_MESSAGE_TYPE(msg) == GST_MESSAGE_EOS;
    if (msg != NULL) gst_message_unref(msg);
    gst_object_unref(bus);
    gst_element_set_state(pipeline, GST_STATE_NULL);
    gst_object_unref(pipeline);
    return ok;
}

static inline void media_test_srt(const gchar* path, const gchar* text) {
    gchar* body = g_strdup_printf("1\n00:00:00,000 --> 00:00:02,000\n%s one\n\n"
                                  "2\n00:00:02,000 --> 00:00:04,000\n%s two\n\n", text, text);
    g_file_set_contents(path, body, -1, NULL);
    g_free(body);
}
#endif

/* TRUE when GStreamer can make and play the files (the plugins are there):
 * sets the environment of a silent GStreamer first */
#ifdef HAVE_GSTREAMER
/* A race inside playbin when a track changes on a loaded machine: GStreamer
 * warns about a pad probe it already removed. Not a failure in the tests:
 * logged as a test message by its own handler (the test framework's default
 * handler would report it as "not ok"), and not fatal */
static inline gboolean media_test_ignored(const gchar* domain, const gchar* message) {
    return g_strcmp0(domain, "GStreamer") == 0 && message != NULL && strstr(message, "has no probe with id") != NULL;
}
static inline gboolean media_test_fatal(const gchar* domain, GLogLevelFlags level, const gchar* message,
                                        gpointer data) {
    (void)level;
    (void)data;
    return !media_test_ignored(domain, message);
}
static inline void media_test_log(const gchar* domain, GLogLevelFlags level, const gchar* message, gpointer data) {
    if (media_test_ignored(domain, message)) {
        g_test_message("ignored: %s", message);
        return;
    }
    ((GLogFunc)data)(domain, level, message, NULL);
}
#endif

static inline gboolean media_test_init(void) {
#ifdef HAVE_GSTREAMER
    static gint state = -1;
    if (state >= 0) return state;
    g_test_log_set_fatal_handler(media_test_fatal, NULL);
    GLogFunc prev = g_log_set_default_handler(g_log_default_handler, NULL);
    g_log_set_default_handler(prev, NULL);
    g_log_set_handler("GStreamer", G_LOG_LEVEL_WARNING | G_LOG_FLAG_FATAL, media_test_log, (gpointer)prev);
    g_setenv("GST_PLUGIN_FEATURE_RANK",
             "pulsesink:NONE,alsasink:NONE,pipewiresink:NONE,jackaudiosink:NONE,osssink:NONE,oss4sink:NONE,"
             "openalsink:NONE,directsoundsink:NONE,wasapisink:NONE,wasapi2sink:NONE,osxaudiosink:NONE,"
             "sdlaudiosink:NONE",
             TRUE);
    state = gst_init_check(NULL, NULL, NULL);
    static const gchar* const NEEDED[] = {"playbin", "appsink", "videotestsrc", "audiotestsrc", "jpegenc",
                                          "jpegdec", "vorbisenc", "vorbisdec", "matroskamux", "matroskademux",
                                          "oggmux", "oggdemux", "subparse", "wavenc", "wavparse", "taginject",
                                          "fakesink"};
    for (guint i = 0; state && i < G_N_ELEMENTS(NEEDED); i++) {
        GstElementFactory* f = gst_element_factory_find(NEEDED[i]);
        if (f == NULL) state = FALSE;
        else gst_object_unref(f);
    }
    return state;
#else
    return FALSE;
#endif
}

/* The file of kind made in dir (its path, g_free() it), NULL when it could
 * not be made */
static inline gchar* media_test_make(const gchar* dir, MediaTestKind kind) {
#ifdef HAVE_GSTREAMER
    if (!media_test_init()) return NULL;
    static const gchar* const NAMES[] = {"movie.mkv", "clip.mkv", "tone.ogg", "beep.wav"};
    gchar* path = g_build_filename(dir, NAMES[kind], NULL);
    gchar* desc = NULL;
    if (kind == MEDIA_TEST_MOVIE) {
        gchar* embedded = g_build_filename(dir, "embedded.tmp.srt", NULL);
        media_test_srt(embedded, "Untertitel");
        desc = g_strdup_printf(
            "matroskamux name=m ! filesink location=\"%s\" "
            "videotestsrc num-buffers=40 ! video/x-raw,width=64,height=48,framerate=10/1 ! jpegenc ! queue ! m. "
            "audiotestsrc num-buffers=40 samplesperbuffer=4410 ! audio/x-raw,rate=44100,channels=1 ! audioconvert ! "
            "vorbisenc ! taginject tags=\"language-code=en,title=Main\" ! queue ! m. "
            "audiotestsrc num-buffers=40 samplesperbuffer=4410 wave=sine freq=880 ! audio/x-raw,rate=44100,channels=1 ! "
            "audioconvert ! vorbisenc ! taginject tags=\"language-code=fr,title=Commentary\" ! queue ! m. "
            "filesrc location=\"%s\" ! subparse ! taginject tags=\"language-code=de\" ! queue ! m.",
            path, embedded);
        gboolean ok = media_test_run(desc);
        g_unlink(embedded);
        g_free(embedded);
        g_free(desc);
        desc = NULL;
        if (ok) {
            gchar* srt = g_build_filename(dir, "movie.srt", NULL);
            media_test_srt(srt, "Subtitle");
            g_free(srt);
            srt = g_build_filename(dir, "movie.fr.srt", NULL);
            media_test_srt(srt, "Sous-titre");
            g_free(srt);
            return path;
        }
    } else if (kind == MEDIA_TEST_CLIP) {
        desc = g_strdup_printf("videotestsrc num-buffers=30 pattern=ball ! "
                               "video/x-raw,format=I420,width=80,height=40,framerate=10/1,pixel-aspect-ratio=2/1 ! "
                               "matroskamux ! filesink location=\"%s\"", path);
    } else if (kind == MEDIA_TEST_TONE) {
        desc = g_strdup_printf("audiotestsrc num-buffers=30 samplesperbuffer=4410 ! "
                               "audio/x-raw,rate=44100,channels=1 ! audioconvert ! "
                               "taginject tags=\"title=Tone,artist=Lookin,album=Tests\" ! vorbisenc ! oggmux ! "
                               "filesink location=\"%s\"", path);
    } else {
        desc = g_strdup_printf("audiotestsrc num-buffers=30 samplesperbuffer=800 ! "
                               "audio/x-raw,format=S16LE,rate=8000,channels=1 ! wavenc ! filesink location=\"%s\"",
                               path);
    }
    if (desc != NULL) {
        gboolean ok = media_test_run(desc);
        g_free(desc);
        if (ok) return path;
    }
    g_free(path);
    return NULL;
#else
    (void)dir;
    (void)kind;
    return NULL;
#endif
}

/* ID3v2.3 text frame id = text */
static inline void media_test_id3_text(GByteArray* tag, const gchar* id, const gchar* text) {
    guint32 size = (guint32)strlen(text) + 1;
    guint8 head[10] = {(guint8)id[0], (guint8)id[1], (guint8)id[2], (guint8)id[3], (guint8)(size >> 24),
                       (guint8)(size >> 16), (guint8)(size >> 8), (guint8)size, 0, 0};
    g_byte_array_append(tag, head, 10);
    guint8 enc = 0;
    g_byte_array_append(tag, &enc, 1);
    g_byte_array_append(tag, (const guint8*)text, (guint)strlen(text));
}

/* An MP3 at path made of ID3v2.3 tags and no audio: title "Song", artist
 * "Band", year "2024-05-01", track "3/12", genre "Jazz"; with cover, also
 * album "Record" and a 30x20 PNG front cover */
static inline void media_test_mp3(const gchar* path, gboolean cover) {
    GByteArray* frames = g_byte_array_new();
    media_test_id3_text(frames, "TIT2", "Song");
    media_test_id3_text(frames, "TPE1", "Band");
    if (cover) media_test_id3_text(frames, "TALB", "Record");
    media_test_id3_text(frames, "TYER", "2024-05-01");
    media_test_id3_text(frames, "TRCK", "3/12");
    media_test_id3_text(frames, "TCON", "Jazz");
    if (cover) {
        GdkPixbuf* pix = gdk_pixbuf_new(GDK_COLORSPACE_RGB, FALSE, 8, 30, 20);
        gdk_pixbuf_fill(pix, 0x336699ff);
        gchar* png = NULL;
        gsize len = 0;
        gdk_pixbuf_save_to_buffer(pix, &png, &len, "png", NULL, NULL);
        g_object_unref(pix);
        static const guint8 pre[] = "\0image/png\0\3\0";
        guint32 size = (guint32)(sizeof(pre) - 1 + len);
        guint8 head[10] = {'A', 'P', 'I', 'C', (guint8)(size >> 24), (guint8)(size >> 16), (guint8)(size >> 8),
                           (guint8)size, 0, 0};
        g_byte_array_append(frames, head, 10);
        g_byte_array_append(frames, pre, sizeof(pre) - 1);
        g_byte_array_append(frames, (const guint8*)png, (guint)len);
        g_free(png);
    }
    guint32 n = frames->len;
    guint8 header[10] = {'I', 'D', '3', 3, 0, 0, (guint8)((n >> 21) & 0x7f), (guint8)((n >> 14) & 0x7f),
                         (guint8)((n >> 7) & 0x7f), (guint8)(n & 0x7f)};
    GByteArray* file = g_byte_array_new();
    g_byte_array_append(file, header, 10);
    g_byte_array_append(file, frames->data, frames->len);
    static const gchar junk[] = "no audio frames here, only tags and words.";
    for (gint i = 0; i < 20; i++) g_byte_array_append(file, (const guint8*)junk, sizeof(junk) - 1);
    g_file_set_contents(path, (const gchar*)file->data, file->len, NULL);
    g_byte_array_unref(file);
    g_byte_array_unref(frames);
}

#endif /* MEDIA_TEST_FILES_H */
