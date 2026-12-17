/* Differential test of preview_show (tools/rust_difftest.sh
 * src/preview/preview_show.c), on the frame of gtk_side.h, linked with
 * -Wl,--wrap=dir_preview_show,--wrap=load_file_content,
 * --wrap=viewer_show_preview_page: those C modules record their calls with
 * the preview stack's page and the preview state at that time; the load is
 * then made as the viewer does for the line asked for (the sync, Rust:
 * the line the sync mark goes to compared). The preview state (C) is real
 * on both sides; the
 * players (Rust) are seen on their streams (the file they hold), the file
 * watch (Rust) on its effect: the file shown is changed after the call,
 * and what the watch does (file_dirty, events) is compared.
 *
 * Each round: an AppData (a buffer, or none at times), a preview stack
 * ("text" page) with the audio and video players made in it, or none, the preview state set to a file
 * (the same name as the next one at times) with raw on and a zoom of 2.
 * Steps: preview_show_path() of a file, another file, a folder, a missing
 * path or NULL, at a line (-1 too), or preview_show_requested() with a
 * request path set (or none), a player given a file first at times; then the file shown changed. Compared after
 * each step: the calls recorded, the events emitted (layout, status, files,
 * git, preview stale), the request left, the preview state (path, name,
 * raw, zoom, from the editor), file_dirty, the stack's page, the players'
 * files; then after the
 * change, the events and file_dirty again; messages.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "preview/preview_show.h"
#include "preview/preview_state.h"
#include "preview/preview_sync.h"
#include "core/app_events.h"
#include "explorer/fs_watch.h"
#include "media/audio.h"
#include "media/video.h"
#include "gtk_side.h"

void c_preview_show_path(AppData* app, const gchar* path, gint line);
void c_preview_show_requested(AppData* app);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GString* calls;
static GString* events;
static gchar* dir;

/* A path without the side's folder */
static const gchar* rel(const gchar* path) {
    if (path == NULL) return "NULL";
    if (g_str_has_prefix(path, dir)) return path + strlen(dir);
    return path;
}

static const gchar* page(AppData* app) {
    if (app->preview_stack == NULL) return "-";
    return gtk_stack_get_visible_child_name(GTK_STACK(app->preview_stack));
}

static void record(const gchar* what, AppData* app, const gchar* a, const gchar* b, gint line) {
    g_string_append_printf(calls, "%s(%s, %s, %d) on %s state %s/%s raw %d zoom %.2f dirty %d\n", what,
                           a != NULL ? a : "NULL", rel(b), line, page(app), rel(preview_state_path(app)),
                           preview_state_name(app) != NULL ? preview_state_name(app) : "NULL",
                           preview_state_raw(app), preview_state_zoom(app), app->file_dirty);
}

void __wrap_dir_preview_show(AppData* app, const gchar* name, const gchar* full);
void __wrap_dir_preview_show(AppData* app, const gchar* name, const gchar* full) {
    record("dir_preview", app, name, full, 0);
}
void __wrap_load_file_content(AppData* app, const gchar* name, const gchar* full);
void __wrap_load_file_content(AppData* app, const gchar* name, const gchar* full) {
    record("load", app, name, full, 0);
    /* As the viewer: the sync told, a text of 200 lines shown line by line */
    if (app->buffer == NULL) return;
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

/* The line the sync mark is on (the line the last load opened on), -1:
 * none */
static gint goto_seen(AppData* app) {
    GtkTextMark* mark = app->buffer != NULL ? gtk_text_buffer_get_mark(app->buffer, "preview-sync") : NULL;
    if (mark == NULL) return -1;
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_mark(app->buffer, &it, mark);
    return gtk_text_iter_get_line(&it);
}
void __wrap_viewer_show_preview_page(AppData* app);
void __wrap_viewer_show_preview_page(AppData* app) { record("preview_page", app, "", NULL, 0); }

static GtkWidget* find_named(GtkWidget* root, const gchar* name) {
    if (root == NULL) return NULL;
    if (g_strcmp0(gtk_widget_get_name(root), name) == 0) return root;
    for (GtkWidget* c = gtk_widget_get_first_child(root); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = find_named(c, name);
        if (f != NULL) return f;
    }
    return NULL;
}

/* The file a player's stream holds ("-": none, "no player") */
static gchar* player_file(AppData* app, gboolean video) {
    GtkWidget* w = app->preview_stack != NULL
                       ? find_named(app->preview_stack, video ? "video-player" : "audio-controls")
                       : NULL;
    if (w == NULL) return g_strdup("no player");
    GtkMediaStream* st = video ? gtk_video_get_media_stream(GTK_VIDEO(w))
                               : gtk_media_controls_get_media_stream(GTK_MEDIA_CONTROLS(w));
    GFile* file = st != NULL ? gtk_media_file_get_file(GTK_MEDIA_FILE(st)) : NULL;
    return file != NULL ? g_file_get_basename(file) : g_strdup("-");
}

static void on_layout(AppData* app) { (void)app; g_string_append(events, " layout"); }
static void on_status(AppData* app) { (void)app; g_string_append(events, " status"); }
static void on_files(AppData* app) { (void)app; g_string_append(events, " files"); }
static void on_git(AppData* app) { (void)app; g_string_append(events, " git"); }
static void on_stale(AppData* app) { (void)app; g_string_append(events, " stale"); }

static void state(GString* s, AppData* app) {
    gchar* pa = player_file(app, FALSE);
    gchar* pv = player_file(app, TRUE);
    g_string_append_printf(s, "players %s %s goto seen %d\n", pa, pv, goto_seen(app));
    g_free(pa);
    g_free(pv);
    g_string_append_printf(s, "events%s\nrequest %s line %d\nstate %s/%s raw %d zoom %.2f editor %d dirty %d page %s\n",
                           events->str, rel(app->preview_request_path), app->preview_request_line,
                           rel(preview_state_path(app)),
                           preview_state_name(app) != NULL ? preview_state_name(app) : "NULL", preview_state_raw(app),
                           preview_state_zoom(app), preview_state_from_editor(app), app->file_dirty, page(app));
    g_string_truncate(events, 0);
}

static void spin_ms(gint ms) {
    gint64 end = g_get_monotonic_time() + ms * 1000;
    while (g_get_monotonic_time() < end) {
        while (g_main_context_iteration(NULL, FALSE)) {
        }
        g_usleep(2000);
    }
}

static void run(guint rounds) {
    dir = g_strdup_printf("%s/show-%d", gtk_side_dir, gtk_side_me);
    g_mkdir_with_parents(dir, 0700);
    gchar* sub = g_build_filename(dir, "folder", NULL);
    g_mkdir_with_parents(sub, 0700);
    gchar* a = g_build_filename(dir, "a.txt", NULL);
    gchar* b = g_build_filename(sub, "b.md", NULL);
    gchar* missing = g_build_filename(dir, "gone.txt", NULL);
    const gchar* paths[] = { a, a, b, sub, missing, NULL };
    gchar* song = g_build_filename(dir, "song.ogg", NULL);
    gchar* movie = g_build_filename(dir, "movie.mkv", NULL);
    g_file_set_contents(song, "not audio", -1, NULL);
    g_file_set_contents(movie, "not video", -1, NULL);
    calls = g_string_new(NULL);
    events = g_string_new(NULL);
    for (guint round = 0; round < rounds; round++) {
        g_file_set_contents(a, "a\n", -1, NULL);
        g_file_set_contents(b, "b\n", -1, NULL);
        AppData* app = g_new0(AppData, 1);
        app_events_subscribe(app, APP_EVENT_LAYOUT_CHANGED, on_layout);
        app_events_subscribe(app, APP_EVENT_STATUS_CHANGED, on_status);
        app_events_subscribe(app, APP_EVENT_FILES_CHANGED, on_files);
        app_events_subscribe(app, APP_EVENT_GIT_STATUS_CHANGED, on_git);
        app_events_subscribe(app, APP_EVENT_PREVIEW_STALE, on_stale);
        GtkWidget* view = g_object_ref_sink(gtk_text_view_new());
        GtkTextBuffer* buffer = g_object_ref(gtk_text_view_get_buffer(GTK_TEXT_VIEW(view)));
        app->text_view = view;
        if (gtk_side_pick(6) > 0) app->buffer = buffer;
        GtkWidget* stack = NULL;
        if (gtk_side_pick(3) > 0) {
            stack = g_object_ref_sink(gtk_stack_new());
            gtk_stack_add_named(GTK_STACK(stack), view, "text");
            app->preview_stack = stack;
            audio_preview_init(app);
            video_preview_init(app);
        }
        gint start = gtk_side_pick(3);
        if (start > 0) {
            preview_state_set_file(app, start == 1 ? a : "/elsewhere/b.md", start == 1 ? "a.txt" : "b.md");
            preview_state_set_raw(app, TRUE);
            preview_state_set_zoom(app, 2.0);
        }
        gint steps = 1 + gtk_side_pick(5);
        GString* s = g_string_new(NULL);
        for (gint i = 0; i < steps; i++) {
            g_string_truncate(s, 0);
            g_string_truncate(calls, 0);
            g_string_truncate(events, 0);
            if (stack != NULL && gtk_side_pick(2)) {
                /* A player holding a file, its page shown */
                if (gtk_side_pick(2)) render_audio_preview(app, "song.ogg", song);
                else render_video_preview(app, "movie.mkv", movie);
                g_string_truncate(calls, 0);
                g_string_truncate(events, 0);
            }
            app->file_dirty = gtk_side_pick(2);
            gint k = gtk_side_pick(G_N_ELEMENTS(paths));
            const gchar* path = paths[k];
            gint line = gtk_side_pick(4) - 1;
            if (gtk_side_pick(3) == 0) {
                g_free(app->preview_request_path);
                app->preview_request_path = g_strdup(path);
                app->preview_request_line = line;
                g_string_append_printf(s, "requested %s line %d\n", rel(path), line);
                CALL(preview_show_requested)(app);
            } else {
                g_string_append_printf(s, "show %s line %d\n", rel(path), line);
                CALL(preview_show_path)(app, path, line);
            }
            spin_ms(20); /* the sync's idle */
            g_string_append_printf(s, "calls:\n%s", calls->str);
            state(s, app);
            /* The files changed: what the watch sees */
            g_string_truncate(calls, 0);
            spin_ms(50);
            g_file_set_contents(a, "a changed\n", -1, NULL);
            g_file_set_contents(b, "b changed\n", -1, NULL);
            spin_ms(600);
            g_string_append(s, "after the change: ");
            state(s, app);
            if (calls->len > 0) g_string_append_printf(s, "calls:\n%s", calls->str);
            gchar* label = g_strdup_printf("round %u step %d", round, i);
            gtk_side_record(label, s->str);
            g_free(label);
        }
        g_string_free(s, TRUE);
        /* Stop watching before the AppData goes */
        preview_sync_free(app);
        monitor_file(app, NULL);
        audio_preview_free(app);
        video_preview_free(app);
        spin_ms(200);
        g_free(app->preview_request_path);
        preview_state_free(app);
        if (stack != NULL) g_object_unref(stack);
        g_object_unref(buffer);
        g_object_unref(view);
        app_events_free(app); /* the AppData itself kept: the watch's sources may hold it */
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "preview_show", run);
}
