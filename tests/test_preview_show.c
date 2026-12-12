/* Unit tests of preview_show (rust/lookin/src/preview/preview_show.rs): a
 * file previewed on its line (raw and zoom reset for another name, kept
 * for the same one, file_dirty cleared, the state set from the editor, the
 * file watched), a folder previewed with the players stopped after the
 * text page is shown and no file watched, the layout and status events, a
 * request taken and shown with the Preview page in front, nothing without
 * a buffer, a path or a request. The viewer, the folder preview and the
 * sync (C modules) are wrapped: their calls are recorded; the players are
 * seen on their streams (the file they hold). Waits poll. Needs a
 * display: skipped without one. */
#include "preview/preview_show.h"
#include "preview/preview_state.h"
#include "core/app_events.h"
#include "explorer/fs_watch.h"
#include "media/audio.h"
#include "media/video.h"
#include "media_test_files.h"
#include "display_test.h"

#include <glib/gstdio.h>
#include <string.h>

static GString* calls;
static GString* events;

static const gchar* page(AppData* app) {
    return app->preview_stack != NULL ? gtk_stack_get_visible_child_name(GTK_STACK(app->preview_stack)) : "-";
}

static void record(const gchar* what, AppData* app, const gchar* a, gint line) {
    g_string_append_printf(calls, "%s %s %d @%s;", what, a != NULL ? a : "NULL", line, page(app));
}

void __wrap_dir_preview_show(AppData* app, const gchar* name, const gchar* full);
void __wrap_dir_preview_show(AppData* app, const gchar* name, const gchar* full) {
    (void)full;
    record("dir", app, name, 0);
}
void __wrap_preview_sync_goto_line(AppData* app, const gchar* path, gint line);
void __wrap_preview_sync_goto_line(AppData* app, const gchar* path, gint line) {
    record("goto", app, strrchr(path, '/') + 1, line);
}
void __wrap_load_file_content(AppData* app, const gchar* name, const gchar* full);
static gchar* load_state; /* the preview state's file at the last load */
void __wrap_load_file_content(AppData* app, const gchar* name, const gchar* full) {
    (void)full;
    record("load", app, name, 0);
    g_free(load_state);
    load_state = g_strdup(preview_state_path(app));
}
void __wrap_viewer_show_preview_page(AppData* app);
void __wrap_viewer_show_preview_page(AppData* app) { record("page", app, "", 0); }

static void on_layout(AppData* app) { (void)app; g_string_append(events, "layout;"); }
static void on_status(AppData* app) { (void)app; g_string_append(events, "status;"); }

static gchar* dir;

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
static gchar* player_file(AppData* app, gboolean video) {
    GtkWidget* w = find_named(app->preview_stack, video ? "video-player" : "audio-controls");
    GtkMediaStream* st = video ? gtk_video_get_media_stream(GTK_VIDEO(w))
                               : gtk_media_controls_get_media_stream(GTK_MEDIA_CONTROLS(w));
    GFile* file = st != NULL ? gtk_media_file_get_file(GTK_MEDIA_FILE(st)) : NULL;
    return file != NULL ? g_file_get_basename(file) : g_strdup("-");
}

static void assert_players(AppData* app, const gchar* audio, const gchar* video) {
    gchar* a = player_file(app, FALSE);
    gchar* v = player_file(app, TRUE);
    g_assert_cmpstr(a, ==, audio);
    g_assert_cmpstr(v, ==, video);
    g_free(a);
    g_free(v);
}

typedef struct {
    AppData* app;
    GtkTextBuffer* buffer;
    GtkWidget* stack;
} Fixture;

static void setup(Fixture* f) {
    f->app = g_new0(AppData, 1);
    f->stack = g_object_ref_sink(gtk_stack_new());
    GtkWidget* view = gtk_text_view_new();
    gtk_stack_add_named(GTK_STACK(f->stack), view, "text");
    f->app->text_view = view;
    f->buffer = g_object_ref(gtk_text_view_get_buffer(GTK_TEXT_VIEW(view)));
    f->app->buffer = f->buffer;
    f->app->preview_stack = f->stack;
    audio_preview_init(f->app);
    video_preview_init(f->app);
    app_events_subscribe(f->app, APP_EVENT_LAYOUT_CHANGED, on_layout);
    app_events_subscribe(f->app, APP_EVENT_STATUS_CHANGED, on_status);
    calls = g_string_new(NULL);
    events = g_string_new(NULL);
}

static void teardown(Fixture* f) {
    monitor_file(f->app, NULL);
    audio_preview_free(f->app);
    video_preview_free(f->app);
    preview_state_free(f->app);
    g_object_unref(f->stack);
    g_object_unref(f->buffer);
    app_events_free(f->app);
    g_string_free(calls, TRUE);
    g_string_free(events, TRUE);
    /* The AppData kept: a watch's source may still hold it */
}

static void clear(void) {
    g_string_truncate(calls, 0);
    g_string_truncate(events, 0);
}

/* TRUE once the watched file's change set file_dirty (5 s at most) */
static gboolean watched(Fixture* f, const gchar* path) {
    f->app->file_dirty = FALSE;
    g_file_set_contents(path, "changed\n", -1, NULL);
    gint64 cap = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    while (!f->app->file_dirty && g_get_monotonic_time() < cap) {
        g_main_context_iteration(NULL, FALSE);
        g_usleep(2000);
    }
    return f->app->file_dirty;
}

static void test_file(void) {
    if (no_display()) return;
    Fixture f;
    setup(&f);
    gchar* path = g_build_filename(dir, "a.txt", NULL);
    g_file_set_contents(path, "a\n", -1, NULL);
    gchar* song = g_build_filename(dir, "song.ogg", NULL);
    g_file_set_contents(song, "not audio", -1, NULL);
    render_audio_preview(f.app, "song.ogg", song);
    preview_state_set_file(f.app, "/x/b.txt", "b.txt");
    preview_state_set_raw(f.app, TRUE);
    preview_state_set_zoom(f.app, 2.0);
    f.app->file_dirty = TRUE;
    clear();
    preview_show_path(f.app, path, 7);
    /* The page left as it was, the players untouched */
    g_assert_cmpstr(calls->str, ==, "goto a.txt 7 @audio;load a.txt 0 @audio;");
    assert_players(f.app, "song.ogg", "-");
    /* Loaded before the state names the new file */
    g_assert_cmpstr(load_state, ==, "/x/b.txt");
    g_assert_cmpstr(events->str, ==, "layout;status;");
    g_assert_cmpstr(preview_state_path(f.app), ==, path);
    g_assert_cmpstr(preview_state_name(f.app), ==, "a.txt");
    g_assert_false(preview_state_raw(f.app));
    g_assert_cmpfloat(preview_state_zoom(f.app), ==, 1.0);
    g_assert_true(preview_state_from_editor(f.app));
    g_assert_false(f.app->file_dirty);
    g_assert_true(watched(&f, path));
    /* The same name again: raw and zoom kept */
    preview_state_set_raw(f.app, TRUE);
    preview_state_set_zoom(f.app, 2.0);
    clear();
    preview_show_path(f.app, path, -1);
    g_assert_cmpstr(calls->str, ==, "goto a.txt -1 @audio;load a.txt 0 @audio;");
    g_assert_true(preview_state_raw(f.app));
    g_assert_cmpfloat(preview_state_zoom(f.app), ==, 2.0);
    /* Nothing: no buffer, no path, no app */
    clear();
    f.app->buffer = NULL;
    preview_show_path(f.app, path, 1);
    f.app->buffer = f.buffer;
    preview_show_path(f.app, NULL, 1);
    preview_show_path(NULL, path, 1);
    preview_show_requested(NULL);
    preview_show_requested(f.app);
    g_assert_cmpstr(calls->str, ==, "");
    g_assert_cmpstr(events->str, ==, "");
    teardown(&f);
    g_unlink(song);
    g_free(song);
    g_unlink(path);
    g_free(path);
}

static void test_folder(void) {
    if (no_display()) return;
    Fixture f;
    setup(&f);
    gchar* path = g_build_filename(dir, "a.txt", NULL);
    g_file_set_contents(path, "a\n", -1, NULL);
    preview_show_path(f.app, path, 0);
    gchar* movie = g_build_filename(dir, "movie.mkv", NULL);
    g_file_set_contents(movie, "not video", -1, NULL);
    render_video_preview(f.app, "movie.mkv", movie);
    assert_players(f.app, "-", "movie.mkv");
    clear();
    preview_show_path(f.app, dir, 3);
    /* The text page shown, the players stopped, then the folder */
    gchar* base = g_path_get_basename(dir);
    gchar* want = g_strdup_printf("dir %s 0 @text;", base);
    assert_players(f.app, "-", "-");
    g_assert_cmpstr(calls->str, ==, want);
    g_assert_cmpstr(events->str, ==, "layout;status;");
    g_assert_null(preview_state_path(f.app));
    g_assert_true(preview_state_from_editor(f.app));
    /* The file is no longer watched (even shown again by another way) */
    preview_state_set_file(f.app, path, "a.txt");
    f.app->file_dirty = FALSE;
    g_file_set_contents(path, "again\n", -1, NULL);
    /* An absence: a bounded wait, file_dirty looked at each turn (the
     * refresh that follows a change clears it) */
    gint64 end = g_get_monotonic_time() + G_USEC_PER_SEC;
    while (g_get_monotonic_time() < end) {
        g_main_context_iteration(NULL, FALSE);
        g_assert_false(f.app->file_dirty);
        g_usleep(2000);
    }
    /* Without a stack: the players stop all the same */
    render_audio_preview(f.app, "movie.mkv", movie);
    assert_players(f.app, "movie.mkv", "-");
    f.app->preview_stack = NULL;
    clear();
    preview_show_path(f.app, dir, 3);
    g_assert_true(g_str_has_prefix(calls->str, "dir "));
    f.app->preview_stack = f.stack;
    assert_players(f.app, "-", "-");
    g_unlink(movie);
    g_free(movie);
    g_free(want);
    g_free(base);
    teardown(&f);
    g_unlink(path);
    g_free(path);
}

static void test_requested(void) {
    if (no_display()) return;
    Fixture f;
    setup(&f);
    gchar* path = g_build_filename(dir, "r.txt", NULL);
    g_file_set_contents(path, "r\n", -1, NULL);
    f.app->preview_request_path = g_strdup(path);
    f.app->preview_request_line = 4;
    preview_show_requested(f.app);
    g_assert_null(f.app->preview_request_path);
    g_assert_cmpstr(calls->str, ==, "goto r.txt 4 @text;load r.txt 0 @text;page  0 @text;");
    g_assert_cmpstr(preview_state_path(f.app), ==, path);
    teardown(&f);
    g_unlink(path);
    g_free(path);
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    media_test_init(); /* a silent GStreamer, when there is one */
    dir = g_dir_make_tmp("preview_show-XXXXXX", NULL);
    g_test_add_func("/preview_show/file", test_file);
    g_test_add_func("/preview_show/folder", test_folder);
    g_test_add_func("/preview_show/requested", test_requested);
    int status = g_test_run();
    g_rmdir(dir);
    g_free(dir);
    return status;
}
