/* Unit tests of video (rust/lookin/src/media/video.rs): the page built in
 * the preview stack (title, metadata line, status, track menu, a GtkVideo
 * over the session's stream); a file rendered: its name, its metadata line,
 * the same file again; the raw view (details, the hex dump; a missing
 * file); stop, free, the API on NULL; the seek keys refused without a
 * file. With GStreamer, on files made by the test (silent): a movie, a
 * clip without sound, a tone (what the stream has), played, paused,
 * toggled; the tone's tags (title, technical line); the seek keys (5 s,
 * held to the start and the end; refused with a modifier, another key,
 * another kind, the raw view); the playback warning of a text named .mkv
 * (a seek key taken on it). Needs a display: skipped without one. */
#include "media/video.h"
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

static GtkMediaStream* stream_of(Fixture* f) {
    return gtk_video_get_media_stream(GTK_VIDEO(find_named(f->stack, "video-player")));
}

static void fixture_init(Fixture* f) {
    f->app = g_new0(AppData, 1);
    f->stack = gtk_stack_new();
    GtkWidget* view = gtk_text_view_new();
    gtk_stack_add_named(GTK_STACK(f->stack), view, "text");
    f->app->preview_stack = f->stack;
    f->app->text_view = view;
    f->app->buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(view));
    video_preview_init(f->app);
    f->win = display_test_window(f->stack);
    f->app->window = GTK_WINDOW(f->win);
    gtk_media_stream_set_muted(stream_of(f), TRUE);
}

static void fixture_free(Fixture* f) {
    video_preview_free(f->app);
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

static gchar* path_of(const gchar* name) {
    return g_build_filename(dir, name, NULL);
}

static gchar* buffer_text(Fixture* f) {
    GtkTextIter a, b;
    gtk_text_buffer_get_bounds(f->app->buffer, &a, &b);
    return gtk_text_buffer_get_text(f->app->buffer, &a, &b, FALSE);
}

static gchar* file_of(Fixture* f) {
    GFile* file = gtk_media_file_get_file(GTK_MEDIA_FILE(stream_of(f)));
    return file != NULL ? g_file_get_basename(file) : NULL;
}

static void test_page(void) {
    if (no_display()) return;
    Fixture f;
    fixture_init(&f);
    g_assert_nonnull(f.app->video);
    g_assert_cmpstr(label_of(&f, "video-title"), ==, "Video Preview");
    g_assert_false(gtk_widget_get_visible(find_named(f.stack, "video-status")));
    GtkWidget* video = find_named(f.stack, "video-player");
    g_assert_false(gtk_video_get_autoplay(GTK_VIDEO(video)));
    g_assert_false(gtk_video_get_loop(GTK_VIDEO(video)));
    g_assert_true(GTK_IS_MEDIA_FILE(stream_of(&f)));
    /* No file: nothing to seek */
    preview_state_set_detected(f.app, FILE_KIND_VIDEO, NULL, NULL);
    g_assert_false(video_preview_seek_key(f.app, GDK_KEY_Right, 0));

    gchar* notes = path_of("notes.mkv");
    render_video_preview(f.app, "notes.mkv", notes);
    g_assert_cmpstr(gtk_stack_get_visible_child_name(GTK_STACK(f.stack)), ==, "video");
    g_assert_nonnull(f.app->preview_cancellable);
    g_assert_cmpstr(label_of(&f, "video-title"), ==, "notes.mkv");
    g_assert_true(g_str_has_prefix(label_of(&f, "video-meta"), "MKV  •  "));
    g_assert_true(g_str_has_suffix(label_of(&f, "video-meta"), "  •  [press m for details]"));
    gchar* base = file_of(&f);
    g_assert_cmpstr(base, ==, "notes.mkv");
    g_free(base);
    /* The same file again, by another name: kept as it is */
    render_video_preview(f.app, "Other", notes);
    g_assert_cmpstr(label_of(&f, "video-title"), ==, "notes.mkv");

    /* Stopped: no file; freed: the API does nothing */
    video_preview_stop(f.app);
    g_assert_null(gtk_media_file_get_file(GTK_MEDIA_FILE(stream_of(&f))));
    g_assert_false(video_preview_seek_key(f.app, GDK_KEY_Right, 0));
    video_preview_free(f.app);
    g_assert_null(f.app->video);
    video_preview_free(f.app);
    video_preview_stop(f.app);
    video_preview_pause(f.app);
    video_preview_toggle_play(f.app);
    g_assert_false(video_preview_seek_key(f.app, GDK_KEY_Left, 0));
    render_video_preview(f.app, "notes.mkv", notes);
    render_video_preview(NULL, "notes.mkv", notes);
    render_video_preview(f.app, NULL, notes);
    render_video_preview(f.app, "notes.mkv", NULL);
    video_preview_init(NULL);
    g_assert_false(video_preview_seek_key(NULL, GDK_KEY_Left, 0));
    AppData* bare = g_new0(AppData, 1);
    video_preview_init(bare);
    g_assert_null(bare->video);
    g_free(bare);
    g_free(notes);
    fixture_free(&f);
}

static void test_raw(void) {
    if (no_display()) return;
    Fixture f;
    fixture_init(&f);
    gchar* notes = path_of("notes.mkv");
    render_video_preview(f.app, "notes.mkv", notes);
    preview_state_set_raw(f.app, TRUE);
    render_video_preview(f.app, "Notes.MKV", notes);
    g_assert_null(gtk_media_file_get_file(GTK_MEDIA_FILE(stream_of(&f))));
    g_assert_cmpstr(gtk_stack_get_visible_child_name(GTK_STACK(f.stack)), ==, "text");
    g_assert_true(gtk_text_view_get_monospace(GTK_TEXT_VIEW(f.app->text_view)));
    gchar* text = buffer_text(&f);
    g_assert_true(g_str_has_prefix(text, "Notes.MKV\n═══"));
    gchar* line = g_strdup_printf("\nPath:         %s\n", notes);
    g_assert_nonnull(strstr(text, line));
    g_free(line);
    g_assert_nonnull(strstr(text, "\nContainer:    MKV\n"));
    g_assert_nonnull(strstr(text, "\nPermissions:  0644\n")); /* not its sticky bit */
    g_assert_nonnull(strstr(text, "\nModified:     "));
    g_assert_nonnull(strstr(text, "\n              Press 'm' to switch to interactive video player\n"));
    g_assert_null(strstr(text, "Detected Header"));
    g_assert_nonnull(strstr(text, "=== File Header Dump (first 31 bytes) ===\n"
                                  "00000000  54 68 65 73 65 20 61 72  65 20 6e 6f 74 65 73 2c  |These are notes,|\n"
                                  "00000010  7f 20 6e 6f 74 20 61 20  76 69 64 65 6f 2e 0a     |. not a video..|\n"));
    g_free(text);
    gchar* missing = path_of("missing.mkv");
    render_video_preview(f.app, "missing.mkv", missing);
    text = buffer_text(&f);
    g_assert_true(g_str_has_suffix(text, "[ Cannot open file for reading ]\n"));
    g_free(text);
    /* No seek in the raw view */
    preview_state_set_detected(f.app, FILE_KIND_VIDEO, NULL, NULL);
    g_assert_false(video_preview_seek_key(f.app, GDK_KEY_Right, 0));
    preview_state_set_raw(f.app, FALSE);
    render_video_preview(f.app, "notes.mkv", notes);
    g_assert_cmpstr(gtk_stack_get_visible_child_name(GTK_STACK(f.stack)), ==, "video");
    g_assert_nonnull(gtk_media_file_get_file(GTK_MEDIA_FILE(stream_of(&f))));
    g_free(notes);
    g_free(missing);
    fixture_free(&f);
}

static gboolean poll_until(gboolean (*cond)(Fixture*), Fixture* f) {
    gint64 end = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    while (!cond(f) && g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
    return cond(f);
}

static gboolean prepared(Fixture* f) {
    return gtk_media_stream_is_prepared(stream_of(f));
}

static gboolean not_seeking(Fixture* f) {
    return !gtk_media_stream_is_seeking(stream_of(f));
}

static gboolean status_shown(Fixture* f) {
    return gtk_widget_get_visible(find_named(f->stack, "video-status"));
}

static gboolean meta_says(Fixture* f, const gchar* what) {
    return strstr(label_of(f, "video-meta"), what) != NULL;
}

static const gchar* wanted;
static gboolean meta_wanted(Fixture* f) {
    return meta_says(f, wanted);
}

static void render_wait(Fixture* f, const gchar* name, const gchar* what) {
    gchar* p = path_of(name);
    render_video_preview(f->app, name, p);
    g_free(p);
    g_assert_true(poll_until(prepared, f));
    wanted = what;
    g_assert_true(poll_until(meta_wanted, f));
}

static gboolean title_tagged(Fixture* f) {
    return g_strcmp0(label_of(f, "video-title"), "Tone") == 0 && g_str_has_prefix(label_of(f, "video-meta"), "Vorbis");
}

static void test_play(void) {
    if (no_display()) return;
    if (!media_test_init()) {
        g_test_skip("no GStreamer or no plugins to make the media files");
        return;
    }
    static const MediaTestKind KINDS[] = {MEDIA_TEST_MOVIE, MEDIA_TEST_CLIP, MEDIA_TEST_TONE};
    for (guint k = 0; k < G_N_ELEMENTS(KINDS); k++) {
        gchar* p = media_test_make(dir, KINDS[k]);
        if (p == NULL) {
            g_test_skip("the media files could not be made");
            return;
        }
        g_free(p);
    }
    Fixture f;
    fixture_init(&f);
    GtkMediaStream* s = stream_of(&f);
    render_wait(&f, "clip.mkv", "  •  Video only  •  ");
    render_wait(&f, "tone.ogg", "  •  Audio only  •  ");
    /* Its tags: the title, the technical line holding the duration (not
     * added again) */
    g_assert_true(poll_until(title_tagged, &f));
    g_assert_true(g_str_has_prefix(label_of(&f, "video-meta"), "Vorbis"));
    g_assert_null(strstr(label_of(&f, "video-meta"), "  •  00:03"));
    render_wait(&f, "movie.mkv", "  •  Video / Audio  •  ");
    g_assert_cmpint(gtk_media_stream_get_duration(s), ==, 4000000);

    video_preview_toggle_play(f.app);
    g_assert_true(gtk_media_stream_get_playing(s));
    video_preview_pause(f.app);
    g_assert_false(gtk_media_stream_get_playing(s));
    video_preview_toggle_play(f.app);
    video_preview_toggle_play(f.app);
    g_assert_false(gtk_media_stream_get_playing(s));
    g_assert_true(poll_until(not_seeking, &f));

    /* The seek keys: 5 s, held to the end and the start */
    preview_state_set_detected(f.app, FILE_KIND_VIDEO, NULL, NULL);
    g_assert_true(video_preview_seek_key(f.app, GDK_KEY_Right, 0));
    g_assert_true(poll_until(not_seeking, &f));
    g_assert_cmpint(gtk_media_stream_get_timestamp(s), ==, 4000000);
    g_assert_true(video_preview_seek_key(f.app, GDK_KEY_Left, GDK_BUTTON1_MASK));
    g_assert_true(poll_until(not_seeking, &f));
    g_assert_cmpint(gtk_media_stream_get_timestamp(s), ==, 0);
    /* Refused: modifiers, other keys, another kind */
    g_assert_false(video_preview_seek_key(f.app, GDK_KEY_Right, GDK_CONTROL_MASK));
    g_assert_false(video_preview_seek_key(f.app, GDK_KEY_Right, GDK_ALT_MASK));
    g_assert_false(video_preview_seek_key(f.app, GDK_KEY_Right, GDK_SHIFT_MASK));
    g_assert_false(video_preview_seek_key(f.app, GDK_KEY_Right, GDK_SUPER_MASK));
    g_assert_false(video_preview_seek_key(f.app, GDK_KEY_Up, 0));
    preview_state_set_detected(f.app, FILE_KIND_IMAGE, NULL, NULL);
    g_assert_false(video_preview_seek_key(f.app, GDK_KEY_Right, 0));

    /* Not a video: the warning, hidden with the next file */
    gchar* notes = path_of("notes.mkv");
    render_video_preview(f.app, "notes.mkv", notes);
    g_free(notes);
    g_assert_true(poll_until(status_shown, &f));
    g_assert_true(g_str_has_prefix(label_of(&f, "video-status"), "Media playback warning: "));
    g_assert_true(g_str_has_suffix(label_of(&f, "video-status"), " (press 'm' to inspect raw file details)"));
    /* A seek key on it (cannot seek): taken all the same */
    preview_state_set_detected(f.app, FILE_KIND_VIDEO, NULL, NULL);
    g_assert_true(video_preview_seek_key(f.app, GDK_KEY_Right, 0));
    gchar* clip = path_of("clip.mkv");
    render_video_preview(f.app, "clip.mkv", clip);
    g_free(clip);
    g_assert_false(gtk_widget_get_visible(find_named(f.stack, "video-status")));
    fixture_free(&f);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    media_test_init(); /* a silent GStreamer, when there is one */
    dir = g_dir_make_tmp("test-video-XXXXXX", NULL);
    gchar* p = g_build_filename(dir, "notes.mkv", NULL);
    g_file_set_contents(p, "These are notes,\177 not a video.\n", -1, NULL);
    g_chmod(p, 01644);
    g_free(p);
    g_test_add_func("/video/page", test_page);
    g_test_add_func("/video/raw", test_raw);
    g_test_add_func("/video/play", test_play);
    int rc = g_test_run();
    gchar* cmd = g_strdup_printf("rm -rf '%s'", dir);
    if (system(cmd) != 0) g_printerr("%s not removed\n", dir);
    g_free(cmd);
    g_free(dir);
    return rc;
}
