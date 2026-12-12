/* Differential test of audio (tools/rust_difftest.sh src/media/audio.c),
 * on the frame of gtk_side.h, with GStreamer (silent:
 * tests/media_test_files.h).
 *
 * The parent makes the files once: an Ogg tone tagged (title, artist,
 * album), a WAV, an MP3 made by hand with ID3v2.3 tags (title, artist,
 * album, year "2024-05-01", track "3/12", genre) and a PNG cover but no
 * audio, the same MP3 without a cover nor album, a text named .mp3 (a DEL
 * in it, mode 01644), a missing file. Each round: an AppData with a
 * preview stack (a "text" page with the viewer's text view) in a window,
 * audio_preview_init(). Random
 * steps: a file rendered (its name, or another name with another
 * extension), the same again; the raw view on or off and the file rendered
 * again; a short play (toggle_play, 200 ms, then toggle_play, pause or
 * stop; from the start), pause, toggle_play with no file, stop; the state
 * freed (then a render, raw or not, then init again); the API on NULL and
 * on an AppData without a stack. Compared after each step, once the tags
 * are read and GStreamer is done (prepared or error, then the state still
 * for 300 ms): the stack's visible page, the audio card's labels and
 * images (widget_dump: texts, visibility; the cover's size), the
 * controls' stream and its state (prepared, playing, error, file), the
 * text buffer (raw view), whether app->audio and app->preview_cancellable
 * are set; every message logged (GTK's rendering debug left out). The
 * raw view of the missing file has its permissions and date masked: the
 * C reads its stat buffer unset there.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "media/audio.h"
#include "preview/preview_state.h"
#include "../../tests/media_test_files.h"
#include "gtk_side.h"

void c_audio_preview_init(AppData* app);
void c_render_audio_preview(AppData* app, const gchar* name, const gchar* full);
void c_audio_preview_stop(AppData* app);
void c_audio_preview_free(AppData* app);
void c_audio_preview_pause(AppData* app);
void c_audio_preview_toggle_play(AppData* app);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static const gchar* const FILES[] = {"tone.ogg", "beep.wav", "song.mp3", "plain.mp3", "notes.mp3", "missing.mp3"};
static const gchar* const OTHER_NAMES[] = {"Renamed.MP3", "x.flac", "noext", "a.b.wav"};

typedef struct {
    GtkWidget* win;
    GtkWidget* stack;
    AppData* app;
    gint file; /* FILES index rendered last, or -1 */
} World;

static gchar* path_of(gint i) {
    return g_build_filename(g_getenv("MEDIA_DIR"), FILES[i], NULL);
}

/* The page "audio" (the last one of that name) */
static GtkWidget* audio_page(World* w) {
    GtkWidget* found = NULL;
    for (GtkWidget* c = gtk_widget_get_first_child(w->stack); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (g_strcmp0(gtk_stack_page_get_name(gtk_stack_get_page(GTK_STACK(w->stack), c)), "audio") == 0) found = c;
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

static gchar* state_text(World* w) {
    GString* s = g_string_new(NULL);
    const gchar* visible = w->stack != NULL ? gtk_stack_get_visible_child_name(GTK_STACK(w->stack)) : NULL;
    g_string_append_printf(s, "visible %s audio %d cancellable %d\n", visible ? visible : "-", w->app->audio != NULL,
                           w->app->preview_cancellable != NULL);
    GtkWidget* page = audio_page(w);
    GtkWidget* card = find_named(page, "audio-card");
    for (GtkWidget* c = card != NULL ? gtk_widget_get_first_child(card) : NULL; c != NULL;
         c = gtk_widget_get_next_sibling(c)) {
        if (GTK_IS_MEDIA_CONTROLS(c)) {
            GtkMediaStream* st = gtk_media_controls_get_media_stream(GTK_MEDIA_CONTROLS(c));
            if (st == NULL) {
                g_string_append(s, "controls: no stream\n");
                continue;
            }
            GFile* f = gtk_media_file_get_file(GTK_MEDIA_FILE(st));
            gchar* base = f != NULL ? g_file_get_basename(f) : NULL;
            const GError* err = gtk_media_stream_get_error(st);
            g_string_append_printf(s, "controls: %s file %s prepared %d audio %d playing %d ended %d error %s\n",
                                   G_OBJECT_TYPE_NAME(st), base ? base : "-", gtk_media_stream_is_prepared(st),
                                   gtk_media_stream_has_audio(st), gtk_media_stream_get_playing(st),
                                   gtk_media_stream_get_ended(st), err != NULL ? err->message : "-");
            g_free(base);
            continue;
        }
        gchar* dump = widget_dump(c);
        g_string_append(s, dump);
        g_free(dump);
        if (GTK_IS_IMAGE(c) && gtk_image_get_storage_type(GTK_IMAGE(c)) == GTK_IMAGE_PAINTABLE) {
            GdkPaintable* p = gtk_image_get_paintable(GTK_IMAGE(c));
            g_string_append_printf(s, "  paintable %dx%d\n", gdk_paintable_get_intrinsic_width(p),
                                   gdk_paintable_get_intrinsic_height(p));
        }
    }
    if (w->app->buffer != NULL) {
        GtkTextIter a, b;
        gtk_text_buffer_get_bounds(w->app->buffer, &a, &b);
        gchar* text = gtk_text_buffer_get_text(w->app->buffer, &a, &b, FALSE);
        if (strstr(text, "/missing.mp3\n") != NULL) {
            /* The C reads its stat buffer when g_stat() failed (not set):
             * the permissions and the date of a missing file masked */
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
    }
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

static GtkMediaStream* stream_of(World* w) {
    GtkWidget* controls = find_named(audio_page(w), "audio-controls");
    return controls != NULL ? gtk_media_controls_get_media_stream(GTK_MEDIA_CONTROLS(controls)) : NULL;
}

/* GStreamer done (prepared or error) when a file is set, then the state
 * still for 300 ms (at most 6 s) */
static void settle(World* w) {
    gint64 cap = g_get_monotonic_time() + 6 * G_USEC_PER_SEC;
    GtkMediaStream* st = stream_of(w);
    while (st != NULL && gtk_media_file_get_file(GTK_MEDIA_FILE(st)) != NULL && !gtk_media_stream_is_prepared(st) &&
           gtk_media_stream_get_error(st) == NULL && g_get_monotonic_time() < cap) {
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
    CALL(render_audio_preview)(w->app, name, full);
    g_free(full);
    w->file = i;
}

static void init(World* w) {
    CALL(audio_preview_init)(w->app);
    GtkMediaStream* st = stream_of(w);
    if (st != NULL) gtk_media_stream_set_muted(st, TRUE);
}

static void run(guint rounds) {
    for (guint round = 0; round < rounds; round++) {
        World w = {0};
        w.file = -1;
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
            gint what = i == 0 && gtk_side_pick(5) != 0 ? 0 : gtk_side_pick(14);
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
                if (w.file >= 0) render(&w, w.file, s);
                break;
            }
            case 6:
            case 7: { /* a short play */
                GtkMediaStream* stream = stream_of(&w);
                if (stream != NULL && gtk_media_stream_is_seekable(stream)) {
                    gtk_media_stream_seek(stream, 0);
                    spin_ms(100);
                }
                CALL(audio_preview_toggle_play)(w.app);
                spin_ms(200);
                gint how = gtk_side_pick(3);
                g_string_append_printf(s, " play then %d", how);
                if (how == 0) CALL(audio_preview_toggle_play)(w.app);
                else if (how == 1) CALL(audio_preview_pause)(w.app);
                else CALL(audio_preview_stop)(w.app);
                break;
            }
            case 8:
                g_string_append(s, " pause");
                CALL(audio_preview_pause)(w.app);
                break;
            case 9:
                g_string_append(s, " stop");
                CALL(audio_preview_stop)(w.app);
                break;
            case 10: { /* freed, a render, init again */
                g_string_append(s, " free");
                CALL(audio_preview_free)(w.app);
                CALL(audio_preview_free)(w.app);
                CALL(audio_preview_stop)(w.app);
                CALL(audio_preview_toggle_play)(w.app);
                CALL(audio_preview_pause)(w.app);
                if (gtk_side_pick(2) == 0) render(&w, gtk_side_pick(G_N_ELEMENTS(FILES)), s);
                spin_ms(50);
                GtkWidget* old = audio_page(&w);
                if (old != NULL) gtk_stack_remove(GTK_STACK(w.stack), old);
                if (gtk_side_pick(4) != 0) {
                    g_string_append(s, " init");
                    init(&w);
                }
                w.file = -1;
                break;
            }
            case 11: { /* NULL, no stack */
                g_string_append(s, " null");
                CALL(render_audio_preview)(NULL, "a.ogg", "/a.ogg");
                CALL(render_audio_preview)(w.app, NULL, "/a.ogg");
                CALL(render_audio_preview)(w.app, "a.ogg", NULL);
                CALL(audio_preview_stop)(NULL);
                CALL(audio_preview_pause)(NULL);
                CALL(audio_preview_toggle_play)(NULL);
                CALL(audio_preview_free)(NULL);
                CALL(audio_preview_init)(NULL);
                AppData* bare = g_new0(AppData, 1);
                CALL(audio_preview_init)(bare);
                g_string_append_printf(s, " bare audio %d", bare->audio != NULL);
                g_free(bare);
                break;
            }
            default: /* toggle_play alone (paused at once) */
                g_string_append(s, " toggle");
                CALL(audio_preview_toggle_play)(w.app);
                spin_ms(50);
                CALL(audio_preview_pause)(w.app);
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
        CALL(audio_preview_free)(w.app);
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

/* The media files, made once for both sides */
static gchar* make_media(void) {
    gchar* dir = g_dir_make_tmp("diff-audio-XXXXXX", NULL);
    gchar* registry = g_build_filename(dir, "registry.bin", NULL);
    g_setenv("GST_REGISTRY", registry, TRUE);
    g_free(registry);
    if (!media_test_init()) {
        g_printerr("GStreamer cannot make the media files (plugins missing)\n");
        exit(2);
    }
    static const MediaTestKind KINDS[] = {MEDIA_TEST_TONE, MEDIA_TEST_BEEP};
    for (guint k = 0; k < G_N_ELEMENTS(KINDS); k++) {
        gchar* path = media_test_make(dir, KINDS[k]);
        if (path == NULL) {
            g_printerr("media file %u not made\n", k);
            exit(2);
        }
        g_free(path);
    }
    gchar* p = g_build_filename(dir, "song.mp3", NULL);
    media_test_mp3(p, TRUE);
    g_free(p);
    p = g_build_filename(dir, "plain.mp3", NULL);
    media_test_mp3(p, FALSE);
    g_free(p);
    p = g_build_filename(dir, "notes.mp3", NULL);
    g_file_set_contents(p, "These are notes,\177 not a song.\n", -1, NULL);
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
    int rc = gtk_side_main(argc, argv, "audio", run);
    if (dir != NULL) gtk_side_remove_tree(dir);
    return rc;
}
