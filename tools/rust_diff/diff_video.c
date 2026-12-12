/* Differential test of video (tools/rust_difftest.sh src/media/video.c),
 * on the frame of gtk_side.h, with GStreamer (silent:
 * tests/media_test_files.h).
 *
 * The parent makes the files once: a movie with two audio tracks, an
 * embedded subtitle track and two subtitle files beside it; a clip with
 * no sound; an Ogg tone (audio only); an MP4 header cut short (its
 * container details read by media_tags, no video); a text named .mkv (a
 * DEL in it, mode 01644); a missing file. Each round: an AppData with a
 * preview stack (a "text" page with the viewer's text view) in a window,
 * video_preview_init().
 * Random steps: a file rendered (its name, or another name), the same
 * again; the raw view on or off and the file rendered again; a short play
 * (toggle_play, 200 ms, then toggle_play, pause or stop; from the start);
 * pause, stop; the seek keys (Left / Right, with or without modifiers,
 * with the preview's kind a video or not); the state freed (then a
 * render, then init again); the API on NULL and on an AppData without a
 * stack. Compared after each step, once the details are read and
 * GStreamer is done (prepared or error, then the state still for 300 ms):
 * the stack's visible page, the title, metadata and status labels and the
 * track menu (widget_dump), the GtkVideo's stream and its state
 * (prepared, audio / video, playing, ended, error, file; the timestamp
 * when it is not where a play stopped), the text buffer (raw view; the
 * permissions and date of the missing file masked: the C reads its stat
 * buffer unset there), the seek keys' answers, whether app->video and
 * app->preview_cancellable are set; every message logged (GTK's rendering
 * debug left out).
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "media/video.h"
#include "preview/preview_state.h"
#include "../../tests/media_test_files.h"
#include "gtk_side.h"

void c_video_preview_init(AppData* app);
void c_render_video_preview(AppData* app, const gchar* name, const gchar* full);
void c_video_preview_stop(AppData* app);
void c_video_preview_free(AppData* app);
void c_video_preview_pause(AppData* app);
void c_video_preview_toggle_play(AppData* app);
gboolean c_video_preview_seek_key(AppData* app, guint keyval, GdkModifierType state);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static const gchar* const FILES[] = {"movie.mkv", "clip.mkv", "tone.ogg", "head.mp4", "notes.mkv", "missing.mkv"};
static const gchar* const OTHER_NAMES[] = {"Renamed.AVI", "x.webm", "noext", "a.b.mp4"};

typedef struct {
    GtkWidget* win;
    GtkWidget* stack;
    AppData* app;
    gint file; /* FILES index rendered last, or -1 */
    gboolean ts_known;
} World;

static gchar* path_of(gint i) {
    return g_build_filename(g_getenv("MEDIA_DIR"), FILES[i], NULL);
}

/* The page "video" (the last one of that name) */
static GtkWidget* video_page(World* w) {
    GtkWidget* found = NULL;
    for (GtkWidget* c = gtk_widget_get_first_child(w->stack); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (g_strcmp0(gtk_stack_page_get_name(gtk_stack_get_page(GTK_STACK(w->stack), c)), "video") == 0) found = c;
    }
    return found;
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

static GtkMediaStream* stream_of(World* w) {
    GtkWidget* video = find_named(video_page(w), "video-player");
    return video != NULL ? gtk_video_get_media_stream(GTK_VIDEO(video)) : NULL;
}

static gchar* state_text(World* w) {
    GString* s = g_string_new(NULL);
    const gchar* visible = gtk_stack_get_visible_child_name(GTK_STACK(w->stack));
    g_string_append_printf(s, "visible %s video %d cancellable %d\n", visible ? visible : "-", w->app->video != NULL,
                           w->app->preview_cancellable != NULL);
    GtkWidget* title = find_named(video_page(w), "video-title");
    GtkWidget* header = title != NULL ? gtk_widget_get_parent(title) : NULL;
    for (GtkWidget* c = header != NULL ? gtk_widget_get_first_child(header) : NULL; c != NULL;
         c = gtk_widget_get_next_sibling(c)) {
        gchar* dump = widget_dump(c);
        g_string_append(s, dump);
        g_free(dump);
    }
    GtkWidget* video = find_named(video_page(w), "video-player");
    if (video != NULL) {
        g_string_append_printf(s, "video: autoplay %d loop %d size %d\n", gtk_video_get_autoplay(GTK_VIDEO(video)),
                               gtk_video_get_loop(GTK_VIDEO(video)), gtk_widget_get_vexpand(video));
    }
    GtkMediaStream* st = stream_of(w);
    if (st != NULL) {
        GFile* f = gtk_media_file_get_file(GTK_MEDIA_FILE(st));
        gchar* base = f != NULL ? g_file_get_basename(f) : NULL;
        const GError* err = gtk_media_stream_get_error(st);
        g_string_append_printf(s, "stream: %s file %s prepared %d audio %d video %d playing %d ended %d error %s",
                               G_OBJECT_TYPE_NAME(st), base ? base : "-", gtk_media_stream_is_prepared(st),
                               gtk_media_stream_has_audio(st), gtk_media_stream_has_video(st),
                               gtk_media_stream_get_playing(st), gtk_media_stream_get_ended(st),
                               err != NULL ? err->message : "-");
        if (w->ts_known && !gtk_media_stream_get_playing(st)) {
            g_string_append_printf(s, " timestamp %" G_GINT64_FORMAT, gtk_media_stream_get_timestamp(st));
        }
        g_string_append_c(s, '\n');
        g_free(base);
    }
    GtkTextIter a, b;
    gtk_text_buffer_get_bounds(w->app->buffer, &a, &b);
    gchar* text = gtk_text_buffer_get_text(w->app->buffer, &a, &b, FALSE);
    if (strstr(text, "/missing.mkv\n") != NULL) {
        /* The C reads its stat buffer when g_stat() failed (not set): the
         * permissions and the date of a missing file masked */
        gchar** lines = g_strsplit(text, "\n", -1);
        for (gint i = 0; lines[i] != NULL; i++) {
            if (g_str_has_prefix(lines[i], "Permissions:") || g_str_has_prefix(lines[i], "Modified:")) {
                g_free(lines[i]);
                lines[i] = g_strdup("(masked: no stat)");
            }
        }
        g_free(text);
        text = g_strjoinv("\n", lines);
        g_strfreev(lines);
    }
    g_string_append_printf(s, "text:\n%s\n", text);
    g_free(text);
    return g_string_free(s, FALSE);
}

/* GTK's rendering debug, as many as frames drawn: left out */
static void quiet_log(void) {
    g_string_replace(gtk_side_log, "[log 128 snapshot symbolic icon using mask]", "", 0);
}

static void spin_ms(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

/* GStreamer done (prepared or error, no seek) when a file is set, then the
 * state still for 300 ms (at most 6 s) */
static void settle(World* w) {
    gint64 cap = g_get_monotonic_time() + 6 * G_USEC_PER_SEC;
    GtkMediaStream* st = stream_of(w);
    while (st != NULL && gtk_media_file_get_file(GTK_MEDIA_FILE(st)) != NULL &&
           ((!gtk_media_stream_is_prepared(st) && gtk_media_stream_get_error(st) == NULL) ||
            gtk_media_stream_is_seeking(st)) &&
           g_get_monotonic_time() < cap) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
    gchar* last = state_text(w);
    gint64 since = g_get_monotonic_time();
    while (g_get_monotonic_time() < cap) {
        spin_ms(20);
        gchar* now = state_text(w);
        if (strcmp(now, last) != 0) {
            g_free(last);
            last = now;
            since = g_get_monotonic_time();
        } else {
            g_free(now);
            if (g_get_monotonic_time() - since >= 300000) break;
        }
    }
    g_free(last);
}

static void render(World* w, gint i, GString* s) {
    gchar* full = path_of(i);
    const gchar* name = gtk_side_pick(4) == 0 ? GTK_SIDE_SOME(OTHER_NAMES) : FILES[i];
    g_string_append_printf(s, " render %s as %s", FILES[i], name);
    gboolean same = w->file == i;
    CALL(render_video_preview)(w->app, name, full);
    g_free(full);
    if (!same || preview_state_raw(w->app)) w->ts_known = TRUE;
    w->file = i;
}

static void init(World* w) {
    CALL(video_preview_init)(w->app);
    GtkMediaStream* st = stream_of(w);
    if (st != NULL) gtk_media_stream_set_muted(st, TRUE);
}

static void run(guint rounds) {
    for (guint round = 0; round < rounds; round++) {
        World w = {0};
        w.file = -1;
        w.ts_known = TRUE;
        w.app = g_new0(AppData, 1);
        w.win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(w.win), 600, 500);
        w.stack = gtk_stack_new();
        GtkWidget* view = gtk_text_view_new();
        GtkWidget* scroll = gtk_scrolled_window_new();
        gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), view);
        gtk_stack_add_named(GTK_STACK(w.stack), scroll, "text");
        gtk_window_set_child(GTK_WINDOW(w.win), w.stack);
        w.app->window = GTK_WINDOW(w.win);
        w.app->preview_stack = w.stack;
        w.app->text_view = view;
        w.app->buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(view));
        preview_state_set_raw(w.app, gtk_side_pick(5) == 0);
        init(&w);
        gtk_window_present(GTK_WINDOW(w.win));
        gtk_side_wait(w.win, 50);
        GString* s = g_string_new("init\n");
        gchar* st = state_text(&w);
        g_string_append(s, st);
        g_free(st);
        gchar* label = g_strdup_printf("round %u init", round);
        quiet_log();
        gtk_side_record(label, s->str);
        g_free(label);
        gint steps = 3 + gtk_side_pick(7);
        for (gint i = 0; i < steps; i++) {
            gint what = i == 0 && gtk_side_pick(5) != 0 ? 0 : gtk_side_pick(15);
            g_string_truncate(s, 0);
            g_string_append_printf(s, "step %d:", what);
            switch (what) {
            case 0:
            case 1:
            case 2:
            case 3: /* a file */
                render(&w, gtk_side_pick(G_N_ELEMENTS(FILES)), s);
                break;
            case 4: /* the same again */
                if (w.file >= 0) render(&w, w.file, s);
                break;
            case 5: { /* raw on / off, the file again */
                gboolean raw = !preview_state_raw(w.app);
                g_string_append_printf(s, " raw %d", raw);
                preview_state_set_raw(w.app, raw);
                if (w.file >= 0) {
                    w.file = -1 - w.file; /* rendered anew */
                    render(&w, -1 - w.file, s);
                }
                break;
            }
            case 6:
            case 7: { /* a short play */
                GtkMediaStream* stream = stream_of(&w);
                if (stream != NULL && gtk_media_stream_is_seekable(stream)) {
                    gtk_media_stream_seek(stream, 0);
                    spin_ms(100);
                }
                CALL(video_preview_toggle_play)(w.app);
                spin_ms(200);
                gint how = gtk_side_pick(3);
                g_string_append_printf(s, " play then %d", how);
                if (how == 0) CALL(video_preview_toggle_play)(w.app);
                else if (how == 1) CALL(video_preview_pause)(w.app);
                else CALL(video_preview_stop)(w.app);
                w.ts_known = FALSE;
                break;
            }
            case 8:
                g_string_append(s, " pause");
                CALL(video_preview_pause)(w.app);
                break;
            case 9:
                g_string_append(s, " stop");
                CALL(video_preview_stop)(w.app);
                break;
            case 10:
            case 11: { /* the seek keys */
                static const guint KEYS[] = {GDK_KEY_Left, GDK_KEY_Right, GDK_KEY_Up, GDK_KEY_space};
                static const GdkModifierType MODS[] = {0, GDK_CONTROL_MASK, GDK_ALT_MASK, GDK_SHIFT_MASK,
                                                       GDK_SUPER_MASK, GDK_BUTTON1_MASK, GDK_LOCK_MASK};
                guint key = gtk_side_pick(4) < 3 ? KEYS[gtk_side_pick(2)] : KEYS[gtk_side_pick(4)];
                GdkModifierType mods = gtk_side_pick(3) == 0 ? MODS[gtk_side_pick(G_N_ELEMENTS(MODS))] : 0;
                FileKind kind = gtk_side_pick(4) == 0 ? FILE_KIND_IMAGE : FILE_KIND_VIDEO;
                preview_state_set_detected(w.app, kind, NULL, NULL);
                gboolean used = CALL(video_preview_seek_key)(w.app, key, mods);
                g_string_append_printf(s, " key %x mods %x kind %d -> %d", key, mods, kind, used);
                /* The files last 4 s at most: Right goes to the end, Left
                 * to the start, wherever the play stopped */
                if (used && (key == GDK_KEY_Left || key == GDK_KEY_Right)) w.ts_known = TRUE;
                break;
            }
            case 12: { /* freed, a render, init again */
                g_string_append(s, " free");
                CALL(video_preview_free)(w.app);
                CALL(video_preview_free)(w.app);
                CALL(video_preview_stop)(w.app);
                CALL(video_preview_toggle_play)(w.app);
                CALL(video_preview_pause)(w.app);
                g_string_append_printf(s, " key %d", CALL(video_preview_seek_key)(w.app, GDK_KEY_Right, 0));
                if (gtk_side_pick(2) == 0) render(&w, gtk_side_pick(G_N_ELEMENTS(FILES)), s);
                spin_ms(50);
                GtkWidget* old = video_page(&w);
                if (old != NULL) {
                    /* The stream outlives the state (the GtkVideo holds it):
                     * cleared with the page */
                    GtkMediaStream* stream = stream_of(&w);
                    if (stream != NULL) gtk_media_file_clear(GTK_MEDIA_FILE(stream));
                    gtk_stack_remove(GTK_STACK(w.stack), old);
                }
                if (gtk_side_pick(4) != 0) {
                    g_string_append(s, " init");
                    init(&w);
                }
                w.file = -1;
                w.ts_known = TRUE;
                break;
            }
            case 13: { /* NULL, no stack */
                g_string_append(s, " null");
                CALL(render_video_preview)(NULL, "a.mkv", "/a.mkv");
                CALL(render_video_preview)(w.app, NULL, "/a.mkv");
                CALL(render_video_preview)(w.app, "a.mkv", NULL);
                CALL(video_preview_stop)(NULL);
                CALL(video_preview_pause)(NULL);
                CALL(video_preview_toggle_play)(NULL);
                CALL(video_preview_free)(NULL);
                CALL(video_preview_init)(NULL);
                g_string_append_printf(s, " key %d", CALL(video_preview_seek_key)(NULL, GDK_KEY_Left, 0));
                AppData* bare = g_new0(AppData, 1);
                CALL(video_preview_init)(bare);
                g_string_append_printf(s, " bare video %d", bare->video != NULL);
                g_free(bare);
                break;
            }
            default: /* toggle_play alone (paused at once) */
                g_string_append(s, " toggle");
                CALL(video_preview_toggle_play)(w.app);
                spin_ms(50);
                CALL(video_preview_pause)(w.app);
                w.ts_known = FALSE;
                break;
            }
            settle(&w);
            g_string_append_c(s, '\n');
            gchar* now = state_text(&w);
            g_string_append(s, now);
            g_free(now);
            label = g_strdup_printf("round %u step %d", round, i);
            quiet_log();
            gtk_side_record(label, s->str);
            g_free(label);
        }
        CALL(video_preview_free)(w.app);
        GtkMediaStream* stream = stream_of(&w);
        if (stream != NULL) gtk_media_file_clear(GTK_MEDIA_FILE(stream));
        if (w.app->preview_cancellable != NULL) g_cancellable_cancel(w.app->preview_cancellable);
        spin_ms(50);
        g_clear_object(&w.app->preview_cancellable);
        preview_state_free(w.app);
        gtk_window_destroy(GTK_WINDOW(w.win));
        spin_ms(20);
        g_free(w.app);
        g_string_free(s, TRUE);
    }
}

/* An MP4 header: ftyp and a moov with mvhd (duration 125 s) and a video
 * track header (tkhd 320x240), no media data */
static void make_mp4(const gchar* path) {
    static const guint8 ftyp[] = {0, 0, 0, 20, 'f', 't', 'y', 'p', 'i', 's', 'o', 'm', 0, 0, 2, 0,
                                  'i', 's', 'o', 'm'};
    guint8 mvhd[108] = {0, 0, 0, 108, 'm', 'v', 'h', 'd'};
    /* version 0: flags, times, timescale 1000, duration 125000 */
    mvhd[20] = 0x00;
    mvhd[21] = 0x00;
    mvhd[22] = 0x03;
    mvhd[23] = 0xe8;
    mvhd[24] = 0x00;
    mvhd[25] = 0x01;
    mvhd[26] = 0xe8;
    mvhd[27] = 0x48;
    guint8 tkhd[92] = {0, 0, 0, 92, 't', 'k', 'h', 'd'};
    tkhd[84] = 0x01;
    tkhd[85] = 0x40; /* width 320.0 (16.16) */
    tkhd[88] = 0x00;
    tkhd[89] = 0xf0; /* height 240.0 */
    guint32 trak_len = 8 + sizeof(tkhd);
    guint32 moov_len = 8 + sizeof(mvhd) + trak_len;
    GByteArray* b = g_byte_array_new();
    g_byte_array_append(b, ftyp, sizeof(ftyp));
    guint8 moov[8] = {(guint8)(moov_len >> 24), (guint8)(moov_len >> 16), (guint8)(moov_len >> 8), (guint8)moov_len,
                      'm', 'o', 'o', 'v'};
    g_byte_array_append(b, moov, 8);
    g_byte_array_append(b, mvhd, sizeof(mvhd));
    guint8 trak[8] = {(guint8)(trak_len >> 24), (guint8)(trak_len >> 16), (guint8)(trak_len >> 8), (guint8)trak_len,
                      't', 'r', 'a', 'k'};
    g_byte_array_append(b, trak, 8);
    g_byte_array_append(b, tkhd, sizeof(tkhd));
    g_file_set_contents(path, (const gchar*)b->data, b->len, NULL);
    g_byte_array_unref(b);
}

/* The media files, made once for both sides */
static gchar* make_media(void) {
    gchar* dir = g_dir_make_tmp("diff-video-XXXXXX", NULL);
    gchar* registry = g_build_filename(dir, "registry.bin", NULL);
    g_setenv("GST_REGISTRY", registry, TRUE);
    g_free(registry);
    if (!media_test_init()) {
        g_printerr("GStreamer cannot make the media files (plugins missing)\n");
        exit(2);
    }
    static const MediaTestKind KINDS[] = {MEDIA_TEST_MOVIE, MEDIA_TEST_CLIP, MEDIA_TEST_TONE};
    for (guint k = 0; k < G_N_ELEMENTS(KINDS); k++) {
        gchar* path = media_test_make(dir, KINDS[k]);
        if (path == NULL) {
            g_printerr("media file %u not made\n", k);
            exit(2);
        }
        g_free(path);
    }
    gchar* p = g_build_filename(dir, "head.mp4", NULL);
    make_mp4(p);
    g_free(p);
    p = g_build_filename(dir, "notes.mkv", NULL);
    g_file_set_contents(p, "These are notes,\177 not a video.\n", -1, NULL);
    g_chmod(p, 01644); /* a sticky bit, a DEL in the dump */
    g_free(p);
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
    int rc = gtk_side_main(argc, argv, "video", run);
    if (dir != NULL) gtk_side_remove_tree(dir);
    return rc;
}
