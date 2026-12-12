/* Differential test of media_player (tools/rust_difftest.sh
 * src/media/media_player.c), on the frame of gtk_side.h, with GStreamer
 * (silent: tests/media_test_files.h).
 *
 * The parent makes the media files once (tests/media_test_files.h: a movie
 * with two audio tracks, an embedded subtitle track and two subtitle files
 * beside it; a clip with a pixel aspect ratio of 2:1; an Ogg tone; a WAV;
 * the movie copied alone and with other subtitle files (.vtt, .en.srt);
 * a cut movie, a text named .mkv, a missing file, an http URI), both sides
 * play the same files. Each round: a player shown in a GtkPicture of a
 * window, a tracks-changed watcher. Random steps: a file opened
 * (gtk_media_file_set_file()), cleared; a short play (played, maybe an
 * action while playing: next audio track, a subtitle track, a seek;
 * paused), a play to the end (seek near the end, played until ended); a
 * seek (also past the end); an audio or subtitle track set (out of range
 * too), cycled (1 to 3 times, the current track after each); volume and
 * mute; the dispose of the stream and a new one. Most rounds open a file
 * first.
 * Compared after each step, once GStreamer is done (prepared or error
 * after an open, the seek done, a reload with another subtitle file done,
 * then the state still for 400 ms): prepared, audio / video, seekable,
 * duration, playing, ended, seeking, the error, the timestamp (not while
 * playing, nor after a play stopped by a pause), the track labels and
 * current tracks of both kinds, the paintable's intrinsic size and aspect ratio and its current image's
 * size, the tracks-changed emissions; the API on a plain GtkMediaFile and
 * NULL; every message logged.
 *
 * GStreamer deadlocks (C and Rust alike, matroskademux / multiqueue) on a
 * flushing seek after the audio track was changed while paused (until a
 * play to the end or another file, the harness neither seeks nor changes
 * subtitles), and at times on a second subtitle change while paused (its
 * redraw is a flushing seek): left out until the next play.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "media/media_player.h"
#include "../../tests/media_test_files.h"
#include "gtk_side.h"

GtkMediaStream* c_media_player_new(void);
gchar** c_media_player_track_labels(GtkMediaStream* stream, MediaTrackKind kind);
gint c_media_player_get_track(GtkMediaStream* stream, MediaTrackKind kind);
void c_media_player_set_track(GtkMediaStream* stream, MediaTrackKind kind, gint index);
gboolean c_media_player_cycle_track(GtkMediaStream* stream, MediaTrackKind kind);
void c_media_player_connect_tracks_changed(GtkMediaStream* stream, GCallback callback, gpointer object);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

/* The files: path under MEDIA_DIR (or a URI), its subtitle files (a model
 * of which file is loaded, for the waits) */
typedef struct {
    const gchar* name;
    gint n_files; /* subtitle files beside it */
} Media;

static const Media MEDIA[] = {
    {"movie.mkv", 2}, {"clip.mkv", 0},       {"tone.ogg", 0},    {"beep.wav", 0},    {"nosubs/movie.mkv", 0},
    {"other/movie.mkv", 2}, {"cut.mkv", 0}, {"notes.mkv", 0}, {"missing.mkv", 0}, {"http://example.invalid/x.mkv", 0},
};

typedef struct {
    GtkWidget* win;
    GtkWidget* picture;
    GtkMediaStream* s;
    GObject* watcher;
    gint changed;          /* tracks-changed emissions since the last record */
    gint media;            /* MEDIA index open, or -1 */
    gint loaded;           /* subtitle file loaded (model), or -1 */
    gboolean paused_switch; /* audio track changed while paused, not played since */
    gboolean paused_sub;    /* subtitles changed while paused, not played since */
    gint64 pos;            /* where the stream is at most (ms, model) */
    gboolean ts_known;     /* the timestamp is not where a play stopped */
} World;

static void on_tracks_changed(GtkMediaStream* stream, gpointer object) {
    (void)stream;
    World* w = g_object_get_data(object, "world");
    w->changed++;
}

static gchar* labels_text(gchar** labels) {
    if (labels == NULL) return g_strdup("(null)");
    gchar* joined = g_strjoinv("|", labels);
    gchar* out = g_strdup_printf("[%s]", joined);
    g_free(joined);
    return out;
}

static gchar* state_text(World* w, gboolean with_count) {
    GString* s = g_string_new(NULL);
    GtkMediaStream* st = w->s;
    gboolean playing = gtk_media_stream_get_playing(st);
    const GError* err = gtk_media_stream_get_error(st);
    g_string_append_printf(s, "prepared %d audio %d video %d seekable %d duration %" G_GINT64_FORMAT
                              " playing %d ended %d seeking %d error %s\n",
                           gtk_media_stream_is_prepared(st), gtk_media_stream_has_audio(st),
                           gtk_media_stream_has_video(st), gtk_media_stream_is_seekable(st),
                           gtk_media_stream_get_duration(st), playing, gtk_media_stream_get_ended(st),
                           gtk_media_stream_is_seeking(st), err != NULL ? err->message : "-");
    if (!playing && w->ts_known) g_string_append_printf(s, "timestamp %" G_GINT64_FORMAT "\n", gtk_media_stream_get_timestamp(st));
    for (gint k = 0; k < 2; k++) {
        gchar** labels = CALL(media_player_track_labels)(st, k);
        gchar* text = labels_text(labels);
        g_string_append_printf(s, "kind %d: %s current %d\n", k, text, CALL(media_player_get_track)(st, k));
        g_free(text);
        g_strfreev(labels);
    }
    GdkPaintable* p = GDK_PAINTABLE(st);
    GdkPaintable* image = gdk_paintable_get_current_image(p);
    g_string_append_printf(s, "size %dx%d ratio %.4f image %dx%d\n", gdk_paintable_get_intrinsic_width(p),
                           gdk_paintable_get_intrinsic_height(p), gdk_paintable_get_intrinsic_aspect_ratio(p),
                           gdk_paintable_get_intrinsic_width(image), gdk_paintable_get_intrinsic_height(image));
    g_object_unref(image);
    if (with_count) g_string_append_printf(s, "tracks-changed %d\n", w->changed);
    return g_string_free(s, FALSE);
}

static void spin_ms(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

/* Until done(w) (NULL: at once) or cap_ms */
static void wait_until(World* w, gboolean (*done)(World*), gint cap_ms) {
    gint64 end = g_get_monotonic_time() + (gint64)cap_ms * 1000;
    while (done != NULL && !done(w) && g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

/* The state still for 400 ms (at most 6 s) */
static void settle(World* w) {
    gint64 cap = g_get_monotonic_time() + 6 * G_USEC_PER_SEC;
    gchar* last = state_text(w, TRUE);
    gint64 since = g_get_monotonic_time();
    spin_ms(50);
    while (g_get_monotonic_time() < cap) {
        spin_ms(20);
        gchar* now = state_text(w, TRUE);
        if (strcmp(now, last) != 0) {
            g_free(last);
            last = now;
            since = g_get_monotonic_time();
        } else {
            g_free(now);
            if (g_get_monotonic_time() - since >= 400000) break;
        }
    }
    g_free(last);
}

static gboolean opened_done(World* w) {
    return gtk_media_stream_is_prepared(w->s) || gtk_media_stream_get_error(w->s) != NULL;
}

static gboolean seek_done(World* w) {
    return !gtk_media_stream_is_seeking(w->s);
}

static gboolean ended_done(World* w) {
    return gtk_media_stream_get_ended(w->s) || gtk_media_stream_get_error(w->s) != NULL ||
           !gtk_media_stream_get_playing(w->s);
}

static gint wait_count;
static gboolean count_done(World* w) {
    return w->changed >= wait_count;
}

static gint64 duration_ms(World* w) {
    return gtk_media_stream_get_duration(w->s) / 1000;
}

static GFile* media_file(gint i) {
    if (g_str_has_prefix(MEDIA[i].name, "http:")) return g_file_new_for_uri(MEDIA[i].name);
    gchar* path = g_build_filename(g_getenv("MEDIA_DIR"), MEDIA[i].name, NULL);
    GFile* f = g_file_new_for_path(path);
    g_free(path);
    return f;
}

static void new_stream(World* w) {
    w->s = CALL(media_player_new)();
    if (gtk_side_pick(2) == 0) gtk_media_stream_set_muted(w->s, TRUE);
    w->watcher = g_object_new(G_TYPE_OBJECT, NULL);
    g_object_set_data(w->watcher, "world", w);
    CALL(media_player_connect_tracks_changed)(w->s, G_CALLBACK(on_tracks_changed), w->watcher);
    gtk_picture_set_paintable(GTK_PICTURE(w->picture), GDK_PAINTABLE(w->s));
    w->media = -1;
    w->loaded = -1;
    w->paused_switch = FALSE;
    w->paused_sub = FALSE;
    w->pos = 0;
    w->ts_known = TRUE;
}

static void free_stream(World* w) {
    gtk_picture_set_paintable(GTK_PICTURE(w->picture), NULL);
    g_clear_object(&w->s);
    g_clear_object(&w->watcher);
}

/* Subtitle track index (in the labels) set by set(): wait for the reload
 * it makes when it is another subtitle file than the loaded one (the
 * model) */
static void set_sub_with(World* w, gint index, GString* s, void (*set)(World*, gint)) {
    gchar** labels = CALL(media_player_track_labels)(w->s, MEDIA_TRACK_SUBTITLE);
    gint n = labels != NULL ? (gint)g_strv_length(labels) : 0;
    g_strfreev(labels);
    gint n_files = w->media >= 0 ? MEDIA[w->media].n_files : 0;
    gint n_embedded = n - n_files;
    gboolean prepared = gtk_media_stream_is_prepared(w->s);
    gboolean paused = prepared && !gtk_media_stream_get_playing(w->s);
    if (paused && w->paused_sub) {
        /* A second change while paused, not played since: its flushing seek
         * may deadlock GStreamer (C and Rust alike), left out */
        g_string_append(s, " (skipped: paused twice)");
        return;
    }
    if (paused) w->paused_sub = TRUE;
    gint before = w->changed;
    set(w, index);
    gint file = index >= n_embedded && index < n ? index - n_embedded : -1;
    if (prepared && file >= 0 && file != w->loaded && w->changed > before) {
        g_string_append(s, " (reload)");
        w->loaded = file;
        wait_count = before + 2;
        wait_until(w, count_done, 6000);
    }
    /* Paused, the frame is decoded again by a flushing seek GTK does not
     * see: given time to end (a reload or a state change during it may
     * deadlock GStreamer under load) */
    if (prepared && !gtk_media_stream_get_playing(w->s)) spin_ms(800);
}

static void set_track_sub(World* w, gint index) {
    CALL(media_player_set_track)(w->s, MEDIA_TRACK_SUBTITLE, index);
}

static gint cycled;
static void cycle_sub(World* w, gint index) {
    (void)index;
    cycled = CALL(media_player_cycle_track)(w->s, MEDIA_TRACK_SUBTITLE);
}

static void set_sub(World* w, gint index, GString* s) {
    set_sub_with(w, index, s, set_track_sub);
}

static void open_media(World* w, GString* s) {
    gint m = gtk_side_pick(G_N_ELEMENTS(MEDIA));
    if (gtk_side_pick(3) == 0) m = 0;
    g_string_append_printf(s, " open %s", MEDIA[m].name);
    GFile* f = media_file(m);
    gtk_media_file_set_file(GTK_MEDIA_FILE(w->s), f);
    g_object_unref(f);
    w->media = m;
    w->loaded = MEDIA[m].n_files > 0 ? 0 : -1;
    w->paused_switch = FALSE;
    w->paused_sub = FALSE;
    w->pos = 0;
    w->ts_known = TRUE;
    wait_until(w, opened_done, 6000);
}

static void do_play_burst(World* w, GString* s) {
    gint64 dur = duration_ms(w);
    if (gtk_media_stream_is_prepared(w->s) && gtk_media_stream_is_seekable(w->s) && w->pos > dur - 2000 &&
        !w->paused_switch) {
        g_string_append(s, " seek 0 first");
        gtk_media_stream_seek(w->s, 0);
        wait_until(w, seek_done, 4000);
        settle(w);
        w->pos = 0;
    }
    gtk_media_stream_play(w->s);
    spin_ms(150);
    gint action = gtk_side_pick(6);
    /* An audio change not played through yet: no flushing seek nor subtitle
     * change (the C deadlock) */
    gboolean pending = w->paused_switch;
    if (pending && action >= 1 && action <= 3) action = 4;
    g_string_append_printf(s, " action %d", action);
    switch (action) {
    case 0: /* next audio track */
        CALL(media_player_cycle_track)(w->s, MEDIA_TRACK_AUDIO);
        break;
    case 1: /* a subtitle track */
        set_sub(w, gtk_side_pick(5) - 1, s);
        break;
    case 2: /* back to the start */
        gtk_media_stream_seek(w->s, 0);
        w->pos = 0;
        break;
    case 3:
        gtk_media_stream_seek(w->s, 1000000);
        w->pos = 1000;
        break;
    default:
        break;
    }
    spin_ms(150);
    gtk_media_stream_pause(w->s);
    wait_until(w, seek_done, 4000);
    w->pos += 1000;
    /* 300 ms of play may not reach the switch: it stays pending */
    w->paused_switch = pending || action == 0;
    w->paused_sub = FALSE;
    w->ts_known = FALSE;
}

static void run(guint rounds) {
    World w = {0};
    w.win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(w.win), 320, 240);
    w.picture = gtk_picture_new();
    gtk_window_set_child(GTK_WINDOW(w.win), w.picture);
    gtk_window_present(GTK_WINDOW(w.win));
    gtk_side_wait(w.win, 100);
    for (guint round = 0; round < rounds; round++) {
        new_stream(&w);
        GString* s = g_string_new(NULL);
        /* The API on what is not a player */
        GtkMediaStream* plain = gtk_media_file_new();
        gchar** labels = CALL(media_player_track_labels)(plain, MEDIA_TRACK_AUDIO);
        g_string_append_printf(s, "plain: labels %s track %d %d cycle %d %d null %d\n", labels ? "set" : "null",
                               CALL(media_player_get_track)(plain, MEDIA_TRACK_AUDIO),
                               CALL(media_player_get_track)(NULL, MEDIA_TRACK_SUBTITLE),
                               CALL(media_player_cycle_track)(plain, MEDIA_TRACK_SUBTITLE),
                               CALL(media_player_cycle_track)(NULL, MEDIA_TRACK_AUDIO),
                               CALL(media_player_track_labels)(NULL, MEDIA_TRACK_SUBTITLE) == NULL);
        g_strfreev(labels);
        CALL(media_player_set_track)(plain, MEDIA_TRACK_AUDIO, 0);
        CALL(media_player_connect_tracks_changed)(plain, G_CALLBACK(on_tracks_changed), w.watcher);
        g_object_unref(plain);
        gchar* st = state_text(&w, TRUE);
        g_string_append(s, st);
        g_free(st);
        gchar* label = g_strdup_printf("round %u new", round);
        gtk_side_record(label, s->str);
        g_free(label);
        w.changed = 0;
        gint steps = 4 + gtk_side_pick(8);
        for (gint i = 0; i < steps; i++) {
            /* Most rounds open a file first */
            gint what = i == 0 && gtk_side_pick(6) != 0 ? 0 : gtk_side_pick(16);
            if (w.paused_switch && (what == 9 || what == 10 || (what >= 11 && what <= 13))) what = 8;
            g_string_truncate(s, 0);
            g_string_append_printf(s, "step %d:", what);
            switch (what) {
            case 0:
            case 1:
            case 2:
            case 3: /* a file opened */
                open_media(&w, s);
                break;
            case 4: /* cleared */
                g_string_append(s, " clear");
                gtk_media_file_clear(GTK_MEDIA_FILE(w.s));
                w.media = -1;
                w.loaded = -1;
                w.paused_switch = FALSE;
                w.paused_sub = FALSE;
                break;
            case 5:
            case 6:
            case 7: /* a short play */
                g_string_append(s, " play");
                do_play_burst(&w, s);
                break;
            case 8: { /* played to the end */
                g_string_append(s, " to the end");
                if (gtk_media_stream_is_prepared(w.s) && gtk_media_stream_is_seekable(w.s) && !w.paused_switch) {
                    gtk_media_stream_seek(w.s, MAX(duration_ms(&w) - 400, 0) * 1000);
                    wait_until(&w, seek_done, 4000);
                    settle(&w);
                }
                gtk_media_stream_play(w.s);
                spin_ms(50);
                wait_until(&w, ended_done, 6000);
                w.pos = 0;
                w.ts_known = gtk_media_stream_get_ended(w.s);
                w.paused_switch = FALSE;
                w.paused_sub = FALSE;
                break;
            }
            case 9: { /* a seek */
                static const gint64 TO[] = {0, 700, 1500, 2600};
                gint64 to = gtk_side_pick(5) == 0 ? duration_ms(&w) + 1000 : TO[gtk_side_pick(4)];
                g_string_append_printf(s, " seek %" G_GINT64_FORMAT, to);
                gtk_media_stream_seek(w.s, to * 1000);
                wait_until(&w, seek_done, 4000);
                w.pos = MIN(to, duration_ms(&w));
                w.ts_known = TRUE;
                break;
            }
            case 10:
            case 11: { /* a subtitle track */
                gint index = gtk_side_pick(6) - 2;
                g_string_append_printf(s, " subtitles %d", index);
                set_sub(&w, index, s);
                break;
            }
            case 12:
            case 13: { /* cycled, 1 to 3 times */
                gint kind = gtk_side_pick(3) == 0 ? MEDIA_TRACK_AUDIO : MEDIA_TRACK_SUBTITLE;
                gint times = 1 + gtk_side_pick(3);
                g_string_append_printf(s, " cycle %d", kind);
                for (gint t = 0; t < times; t++) {
                    if (kind == MEDIA_TRACK_SUBTITLE) {
                        if (w.paused_switch) break;
                        gint cur = CALL(media_player_get_track)(w.s, MEDIA_TRACK_SUBTITLE);
                        gchar** l = CALL(media_player_track_labels)(w.s, MEDIA_TRACK_SUBTITLE);
                        gint n = l != NULL ? (gint)g_strv_length(l) : 0;
                        g_strfreev(l);
                        cycled = -1;
                        /* The index cycle_track sets, for the wait */
                        set_sub_with(&w, cur + 1 < n ? cur + 1 : -1, s, cycle_sub);
                        g_string_append_printf(s, " -> %d current %d", cycled,
                                               CALL(media_player_get_track)(w.s, MEDIA_TRACK_SUBTITLE));
                        wait_until(&w, seek_done, 4000);
                        spin_ms(100);
                    } else {
                        gboolean playing = gtk_media_stream_get_playing(w.s);
                        gint before = w.changed;
                        gboolean cycled_audio = CALL(media_player_cycle_track)(w.s, kind);
                        /* The current track read back later (settled): right
                         * after a set, playbin may still report the old one */
                        g_string_append_printf(s, " -> %d", cycled_audio);
                        spin_ms(100);
                        /* tracks-changed may come later: a cycle is a change */
                        if (!playing && (cycled_audio || w.changed > before)) w.paused_switch = TRUE;
                    }
                }
                break;
            }
            case 14: { /* an audio track */
                gint index = gtk_side_pick(4) - 1;
                g_string_append_printf(s, " audio %d", index);
                gint before = w.changed;
                gint n_audio = 0;
                gchar** al = CALL(media_player_track_labels)(w.s, MEDIA_TRACK_AUDIO);
                if (al != NULL) n_audio = (gint)g_strv_length(al);
                g_strfreev(al);
                gint old_audio = CALL(media_player_get_track)(w.s, MEDIA_TRACK_AUDIO);
                CALL(media_player_set_track)(w.s, MEDIA_TRACK_AUDIO, index);
                /* tracks-changed may come later: another valid track is a change */
                if (!gtk_media_stream_get_playing(w.s) &&
                    (w.changed > before || (index >= 0 && index < n_audio && index != old_audio)))
                    w.paused_switch = TRUE;
                break;
            }
            case 15: /* volume, mute, or a new stream */
                if (gtk_side_pick(4) == 0) {
                    g_string_append(s, " new stream");
                    free_stream(&w);
                    new_stream(&w);
                } else {
                    gdouble volume = gtk_side_pick(5) / 4.0;
                    gboolean muted = gtk_side_pick(2);
                    g_string_append_printf(s, " volume %.2f muted %d", volume, muted);
                    gtk_media_stream_set_volume(w.s, volume);
                    gtk_media_stream_set_muted(w.s, muted);
                }
                break;
            }
            settle(&w);
            g_string_append_c(s, '\n');
            gchar* now = state_text(&w, TRUE);
            g_string_append(s, now);
            g_free(now);
            w.changed = 0;
            label = g_strdup_printf("round %u step %d", round, i);
            gtk_side_record(label, s->str);
            g_free(label);
        }
        free_stream(&w);
        g_string_free(s, TRUE);
    }
    gtk_window_destroy(GTK_WINDOW(w.win));
}

/* The media files, made once for both sides */
static gchar* make_media(void) {
    gchar* dir = g_dir_make_tmp("diff-media-XXXXXX", NULL);
    gchar* registry = g_build_filename(dir, "registry.bin", NULL);
    g_setenv("GST_REGISTRY", registry, TRUE);
    g_free(registry);
    if (!media_test_init()) {
        g_printerr("GStreamer cannot make the media files (plugins missing)\n");
        exit(2);
    }
    for (gint k = 0; k <= MEDIA_TEST_BEEP; k++) {
        gchar* path = media_test_make(dir, k);
        if (path == NULL) {
            g_printerr("media file %d not made\n", k);
            exit(2);
        }
        g_free(path);
    }
    gchar* movie = g_build_filename(dir, "movie.mkv", NULL);
    gchar* data = NULL;
    gsize len = 0;
    g_file_get_contents(movie, &data, &len, NULL);
    static const gchar* const SUBDIRS[] = {"nosubs", "other"};
    for (guint i = 0; i < G_N_ELEMENTS(SUBDIRS); i++) {
        gchar* sub = g_build_filename(dir, SUBDIRS[i], NULL);
        g_mkdir(sub, 0700);
        gchar* copy = g_build_filename(sub, "movie.mkv", NULL);
        g_file_set_contents(copy, data, (gssize)len, NULL);
        g_free(copy);
        g_free(sub);
    }
    gchar* p = g_build_filename(dir, "other", "movie.vtt", NULL);
    g_file_set_contents(p, "WEBVTT\n\n00:00.000 --> 00:02.000\nVTT one\n\n00:02.000 --> 00:04.000\nVTT two\n", -1, NULL);
    g_free(p);
    p = g_build_filename(dir, "other", "movie.en.srt", NULL);
    media_test_srt(p, "English");
    g_free(p);
    p = g_build_filename(dir, "other", "movie.txt", NULL);
    g_file_set_contents(p, "not a subtitle", -1, NULL);
    g_free(p);
    p = g_build_filename(dir, "cut.mkv", NULL);
    g_file_set_contents(p, data, (gssize)MIN(len, 2500), NULL);
    g_free(p);
    p = g_build_filename(dir, "notes.mkv", NULL);
    g_file_set_contents(p, "These are notes, not a video.\n", -1, NULL);
    g_free(p);
    g_free(data);
    g_free(movie);
    return dir;
}

int main(int argc, char** argv) {
    gchar* dir = NULL;
    /* A side run alone (DIFF_SIDE) makes them too, without removing them */
    if (g_getenv("MEDIA_DIR") == NULL && argc >= 3 && atoi(argv[1]) > 0) {
        dir = make_media();
        g_setenv("MEDIA_DIR", dir, TRUE);
    } else {
        media_test_init(); /* the environment of a silent GStreamer */
    }
    int rc = gtk_side_main(argc, argv, "media_player", run);
    if (dir != NULL) gtk_side_remove_tree(dir);
    return rc;
}
