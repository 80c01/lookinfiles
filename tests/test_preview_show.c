/* Unit tests of preview_show (rust/lookin/src/preview/preview_show.rs): a
 * file previewed on its line (raw and zoom reset for another name, kept
 * for the same one, file_dirty cleared, the state set from the editor, the
 * file watched), a folder previewed with the players stopped after the
 * text page is shown and no file watched, the layout and status events, a
 * request taken and shown with the Preview page in front, nothing without
 * a buffer, a path or a request. The viewer (C) is wrapped: its calls are
 * recorded, its load made as the viewer does for the line asked for (the
 * sync, Rust); the folder preview is real (its overview polled); the players are
 * seen on their streams (the file they hold). Waits poll. Needs a
 * display: skipped without one. */
#include "preview/preview_show.h"
#include "preview/preview_state.h"
#include "preview/preview_sync.h"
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

void __wrap_load_file_content(AppData* app, const gchar* name, const gchar* full);
/* The load as the viewer makes it, for the line asked for
 * (preview_sync_goto_line(), Rust): the sync told, a text of 200 lines
 * shown line by line; the line asked for is then where the sync mark goes
 * (goto_seen()) */
static void viewer_load(AppData* app, const gchar* full) {
    GtkTextMark* mark = gtk_text_buffer_get_mark(app->buffer, "preview-sync");
    if (mark != NULL) gtk_text_buffer_delete_mark(app->buffer, mark);
    preview_sync_loading(app, full);
    GString* text = g_string_new(NULL);
    for (gint i = 0; i < 200; i++) g_string_append_printf(text, "line %d\n", i);
    gtk_text_buffer_set_text(app->buffer, text->str, -1);
    g_string_free(text, TRUE);
    preview_sync_showing(app, full, NULL, TRUE);
    preview_sync_text_lines(app, 0);
}

/* The line the last load opened on, -1: its top (no line asked for) */
static gint goto_seen(AppData* app) {
    while (g_main_context_iteration(NULL, FALSE)) {
    }
    GtkTextMark* mark = gtk_text_buffer_get_mark(app->buffer, "preview-sync");
    if (mark == NULL) return -1;
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_mark(app->buffer, &it, mark);
    return gtk_text_iter_get_line(&it);
}

static gchar* load_state; /* the preview state's file at the last load */
void __wrap_load_file_content(AppData* app, const gchar* name, const gchar* full) {
    record("load", app, name, 0);
    viewer_load(app, full);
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
    if (f->app->preview_cancellable != NULL) { /* a folder preview's job: told to stop */
        g_cancellable_cancel(f->app->preview_cancellable);
        g_clear_object(&f->app->preview_cancellable);
    }
    preview_sync_free(f->app);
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

/* The folder preview's overview of name in the buffer, its job done (5 s
 * at most) */
static gboolean overview_of(Fixture* f, const gchar* name) {
    gchar* title = g_strdup_printf("%s\n", name);
    gboolean found = FALSE;
    gint64 cap = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    while (!found && g_get_monotonic_time() < cap) {
        g_main_context_iteration(NULL, FALSE);
        GCancellable* c = f->app->preview_cancellable;
        if (c != NULL && G_OBJECT(c)->ref_count > 1) continue; /* its job running */
        GtkTextIter a, b;
        gtk_text_buffer_get_bounds(f->buffer, &a, &b);
        gchar* text = gtk_text_buffer_get_text(f->buffer, &a, &b, TRUE);
        found = strstr(text, title) != NULL;
        g_free(text);
    }
    g_free(title);
    return found;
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
    g_assert_cmpstr(calls->str, ==, "load a.txt 0 @audio;");
    g_assert_cmpint(goto_seen(f.app), ==, 7);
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
    g_assert_cmpstr(calls->str, ==, "load a.txt 0 @audio;");
    g_assert_cmpint(goto_seen(f.app), ==, -1);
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
    /* The text page shown, the players stopped, the folder's overview */
    gchar* base = g_path_get_basename(dir);
    assert_players(f.app, "-", "-");
    g_assert_cmpstr(page(f.app), ==, "text");
    g_assert_cmpstr(calls->str, ==, "");
    g_assert_true(overview_of(&f, base));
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
    gtk_text_buffer_set_text(f.buffer, "", 0);
    preview_show_path(f.app, dir, 3);
    g_assert_true(overview_of(&f, base));
    f.app->preview_stack = f.stack;
    assert_players(f.app, "-", "-");
    g_unlink(movie);
    g_free(movie);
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
    g_assert_cmpstr(calls->str, ==, "load r.txt 0 @text;page  0 @text;");
    g_assert_cmpint(goto_seen(f.app), ==, 4);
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
