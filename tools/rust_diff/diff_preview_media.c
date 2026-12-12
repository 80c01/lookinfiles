/* Differential test of preview_media (tools/rust_difftest.sh
 * src/preview/preview_media.c), on the frame of gtk_side.h, with
 * GStreamer (silent: tests/media_test_files.h), linked with
 * -Wl,--wrap=render_pdf_preview: the PDF preview (C) records its calls
 * with the page the preview stack shows at that time.
 *
 * The players, the image preview and the prefetch (Rust on both sides)
 * are seen on their effects: the stack's page, each player's stream (its
 * file, playing), the image's text in the buffer once decoded, and the
 * neighbours decoded ahead seen on the named pipes they open (each row
 * next to the selection is a fresh pipe each step: a decoding thread
 * opening it blocks until the test opens it for writing and closes it).
 *
 * The parent makes the media files once: an Ogg tone, a WAV, a short
 * video. Each round: an AppData with the viewer's text view in a preview
 * stack ("text" page) in a window, the audio and video players made in it
 * (no stack and no players at times), an explorer tree whose selected
 * image has pipes of images around it (no tree at times). Steps:
 * preview_media_show() with a kind (image, PDF, video, audio, others) and
 * a file (the tone, the WAV, the video, a small PNG, a missing file, a
 * text file), preview_media_leave_players(), or a player started. Compared
 * after each step, once the players and the decoding are done: the PDF
 * calls, the stack's page, the players' streams, the buffer's text, the
 * pipes opened, messages.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "preview/preview_media.h"
#include "explorer/explorer_row.h"
#include "explorer/explorer_tree.h"
#include "media/audio.h"
#include "media/video.h"
#include "../../tests/media_test_files.h"
#include "gtk_side.h"
#include "text_dump.h"

#include <errno.h>
#include <fcntl.h>
#include <sys/stat.h>
#include <unistd.h>

void c_preview_media_show(AppData* app, FileKind kind, const gchar* name, const gchar* full);
void c_preview_media_leave_players(AppData* app);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GString* calls;
static AppData* cur;

static const gchar* page(AppData* app) {
    if (app->preview_stack == NULL) return "(no stack)";
    const gchar* n = gtk_stack_get_visible_child_name(GTK_STACK(app->preview_stack));
    return n != NULL ? n : "(none)";
}

static void record(const gchar* what, AppData* app, const gchar* name, const gchar* full) {
    const gchar* base = full != NULL ? strrchr(full, '/') : NULL;
    g_string_append_printf(calls, "%s(%s, %s) on %s%s\n", what, name != NULL ? name : "NULL",
                           base != NULL ? base + 1 : "NULL", page(app), app == cur ? "" : " OTHER APP");
}

void __wrap_render_pdf_preview(AppData* app, const gchar* name, const gchar* full);
void __wrap_render_pdf_preview(AppData* app, const gchar* name, const gchar* full) {
    record("pdf", app, name, full);
}

/* Pipes: path -> row name; opened since the last look */
static GtkWidget* find_named(GtkWidget* root, const gchar* name) {
    if (root == NULL) return NULL;
    if (g_strcmp0(gtk_widget_get_name(root), name) == 0) return root;
    for (GtkWidget* c = gtk_widget_get_first_child(root); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = find_named(c, name);
        if (f != NULL) return f;
    }
    return NULL;
}

static GtkMediaStream* audio_stream(AppData* app) {
    GtkWidget* c = app->preview_stack != NULL ? find_named(app->preview_stack, "audio-controls") : NULL;
    return c != NULL ? gtk_media_controls_get_media_stream(GTK_MEDIA_CONTROLS(c)) : NULL;
}

static GtkMediaStream* video_stream(AppData* app) {
    GtkWidget* v = app->preview_stack != NULL ? find_named(app->preview_stack, "video-player") : NULL;
    return v != NULL ? gtk_video_get_media_stream(GTK_VIDEO(v)) : NULL;
}

static void stream_state(GString* s, const gchar* what, GtkMediaStream* st) {
    if (st == NULL) {
        g_string_append_printf(s, "%s: none\n", what);
        return;
    }
    GFile* f = gtk_media_file_get_file(GTK_MEDIA_FILE(st));
    gchar* base = f != NULL ? g_file_get_basename(f) : NULL;
    g_string_append_printf(s, "%s: file %s playing %d\n", what, base != NULL ? base : "-",
                           gtk_media_stream_get_playing(st));
    g_free(base);
}

/* Until the streams are prepared or failed (or without file), 5 s at most */
static gboolean streams_settled(AppData* app) {
    GtkMediaStream* list[] = { audio_stream(app), video_stream(app) };
    for (guint i = 0; i < 2; i++) {
        GtkMediaStream* st = list[i];
        if (st == NULL || gtk_media_file_get_file(GTK_MEDIA_FILE(st)) == NULL) continue;
        if (!gtk_media_stream_is_prepared(st) && gtk_media_stream_get_error(st) == NULL) return FALSE;
    }
    return TRUE;
}

static GHashTable* pipes;
static GHashTable* opened;
static guint serial;
static gchar* dir;

static gchar* new_pipe(const gchar* name) {
    gchar* path = g_strdup_printf("%s/%u-%s", dir, serial++, name);
    if (mkfifo(path, 0600) != 0) g_error("mkfifo %s: %s", path, g_strerror(errno));
    g_hash_table_insert(pipes, g_strdup(path), g_strdup(name));
    return path;
}

static gboolean serve(void) {
    gboolean any = FALSE;
    GHashTableIter it;
    gpointer path, name;
    g_hash_table_iter_init(&it, pipes);
    while (g_hash_table_iter_next(&it, &path, &name)) {
        int fd = open(path, O_WRONLY | O_NONBLOCK);
        if (fd < 0) continue;
        close(fd);
        any = TRUE;
        if (!g_hash_table_contains(opened, path)) g_hash_table_add(opened, g_strdup(path));
    }
    return any;
}

/* Serve the pipes and let the decoding end: until nothing changed for quiet_ms */
static void settle(GtkTextBuffer* buffer, gint quiet_ms) {
    gint64 last = g_get_monotonic_time();
    gint64 cap = last + 5 * G_USEC_PER_SEC;
    gint chars = gtk_text_buffer_get_char_count(buffer);
    while (g_get_monotonic_time() - last < (gint64)quiet_ms * 1000 && g_get_monotonic_time() < cap) {
        while (g_main_context_iteration(NULL, FALSE)) {
        }
        gint now = gtk_text_buffer_get_char_count(buffer);
        if (serve() || now != chars || !streams_settled(cur)) last = g_get_monotonic_time();
        chars = now;
        g_usleep(2000);
    }
}

static gint compare_str(gconstpointer a, gconstpointer b) {
    return strcmp(*(const gchar* const*)a, *(const gchar* const*)b);
}

static gchar* opened_names(void) {
    GPtrArray* names = g_ptr_array_new_with_free_func(g_free);
    GHashTableIter it;
    gpointer path;
    g_hash_table_iter_init(&it, opened);
    while (g_hash_table_iter_next(&it, &path, NULL)) {
        const gchar* base = strrchr(path, '/') + 1;
        g_ptr_array_add(names, g_strdup(strchr(base, '-') + 1));
    }
    g_ptr_array_sort(names, compare_str);
    GString* s = g_string_new("opened:");
    for (guint i = 0; i < names->len; i++) g_string_append_printf(s, " %s", (gchar*)g_ptr_array_index(names, i));
    g_ptr_array_unref(names);
    g_hash_table_remove_all(opened);
    return g_string_free(s, FALSE);
}

static void run(guint rounds) {
    dir = g_strdup_printf("%s/media-%d", gtk_side_dir, gtk_side_me);
    g_mkdir_with_parents(dir, 0700);
    pipes = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, g_free);
    opened = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, NULL);
    calls = g_string_new(NULL);
    /* The files shown */
    gchar* png = g_build_filename(dir, "shown.png", NULL);
    GdkPixbuf* pb = gdk_pixbuf_new(GDK_COLORSPACE_RGB, FALSE, 8, 30, 20);
    gdk_pixbuf_fill(pb, 0x336699ff);
    gdk_pixbuf_save(pb, png, "png", NULL, NULL);
    g_object_unref(pb);
    gchar* txt = g_build_filename(dir, "notes.txt", NULL);
    g_file_set_contents(txt, "not an image\n", -1, NULL);
    gchar* missing = g_build_filename(dir, "missing.jpg", NULL);
    const gchar* media = g_getenv("MEDIA_DIR");
    gchar* tone = g_build_filename(media, "tone.ogg", NULL);
    gchar* beep = g_build_filename(media, "beep.wav", NULL);
    gchar* clip = g_build_filename(media, "clip.mkv", NULL);
    const gchar* fulls[] = { png, png, missing, txt, tone, beep, clip, NULL };
    const gchar* names[] = { "shown.png", "Other Name.png", "missing.jpg", "notes.txt", "tone.ogg", "beep.wav",
                             "clip.mkv", NULL };

    GtkWidget* win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(win), 500, 400);
    GtkWidget* box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_window_set_child(GTK_WINDOW(win), box);
    gtk_window_present(GTK_WINDOW(win));
    gtk_side_wait(win, 100);
    for (guint round = 0; round < rounds; round++) {
        AppData* app = g_new0(AppData, 1);
        cur = app;
        GtkWidget* view = gtk_text_view_new();
        gtk_widget_set_vexpand(view, TRUE);
        app->text_view = view;
        app->buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(view));
        GtkWidget* stack = NULL;
        if (gtk_side_pick(4) > 0) {
            stack = gtk_stack_new();
            gtk_stack_add_named(GTK_STACK(stack), view, "text");
            gtk_box_append(GTK_BOX(box), stack);
            app->preview_stack = stack;
            app->window = GTK_WINDOW(win);
            audio_preview_init(app);
            video_preview_init(app);
            GtkMediaStream* a = audio_stream(app);
            if (a != NULL) gtk_media_stream_set_muted(a, TRUE);
            GtkMediaStream* v = video_stream(app);
            if (v != NULL) gtk_media_stream_set_muted(v, TRUE);
        } else {
            gtk_box_append(GTK_BOX(box), view);
        }
        ExplorerTree* tree = NULL;
        GPtrArray* rows = g_ptr_array_new();
        if (gtk_side_pick(4) > 0) {
            tree = explorer_tree_new();
            app->tree = tree;
            ExplorerRow* root = explorer_tree_get_root(tree);
            static const gchar* const ROWS[] = { "a.png", "b.jpg", "s.png", "c.webp", "d.bmp", "e.txt" };
            for (guint i = 0; i < G_N_ELEMENTS(ROWS); i++) {
                g_ptr_array_add(rows, explorer_row_append(root, "file", ROWS[i], ROWS[i], "pending"));
            }
        }
        gint steps = 2 + gtk_side_pick(6);
        GString* s = g_string_new(NULL);
        for (gint i = 0; i < steps; i++) {
            g_string_truncate(s, 0);
            g_string_truncate(calls, 0);

            if (tree != NULL) {
                /* Fresh pipes for the neighbours; the selection moved at times */
                for (guint r = 0; r < rows->len; r++) {
                    ExplorerRow* row = g_ptr_array_index(rows, r);
                    gchar* path = new_pipe(row->name);
                    g_free(row->path);
                    row->path = path;
                }
                explorer_tree_select(tree, g_ptr_array_index(rows, gtk_side_pick(3) ? 2 : gtk_side_pick(rows->len)));
            }
            g_string_append_printf(s, "before on %s\n", page(app));
            gint what = gtk_side_pick(8);
            if (what == 0) {
                g_string_append(s, "leave players\n");
                CALL(preview_media_leave_players)(app);
            } else if (what == 1) {
                g_string_append(s, "players toggled\n");
                audio_preview_toggle_play(app);
                video_preview_toggle_play(app);
            } else {
                static const FileKind KINDS[] = { FILE_KIND_IMAGE, FILE_KIND_IMAGE, FILE_KIND_PDF, FILE_KIND_VIDEO,
                                                  FILE_KIND_AUDIO, FILE_KIND_TEXT, FILE_KIND_BINARY };
                FileKind kind = KINDS[gtk_side_pick(G_N_ELEMENTS(KINDS))];
                gint f = gtk_side_pick(7);
                g_string_append_printf(s, "show kind %d %s\n", kind, names[f]);
                CALL(preview_media_show)(app, kind, names[f], fulls[f]);
            }
            g_string_append_printf(s, "calls:\n%safter on %s\n", calls->str, page(app));
            settle(app->buffer, 300);
            gchar* names_opened = opened_names();
            g_string_append_printf(s, "%s\npage %s\n", names_opened, page(app));
            stream_state(s, "audio", audio_stream(app));
            stream_state(s, "video", video_stream(app));
            g_string_append(s, "text ");
            text_dump_text(s, app->buffer);
            g_free(names_opened);
            gchar* label = g_strdup_printf("round %u step %d", round, i);
            gtk_side_record(label, s->str);
            g_free(label);
        }
        g_string_free(s, TRUE);
        /* Cancel what is left, then drop the round */
        if (app->preview_cancellable != NULL) {
            g_cancellable_cancel(app->preview_cancellable);
            settle(app->buffer, 100);
            g_clear_object(&app->preview_cancellable);
        }
        audio_preview_free(app);
        video_preview_free(app);
        gtk_box_remove(GTK_BOX(box), stack != NULL ? stack : view);
        if (tree != NULL) g_object_unref(tree);
        g_ptr_array_free(rows, TRUE);
        cur = NULL;
        g_free(app);
    }
    gtk_window_destroy(GTK_WINDOW(win));
}

/* The media files, made once for both sides */
static gchar* make_media(void) {
    gchar* d = g_dir_make_tmp("diff-preview-media-XXXXXX", NULL);
    gchar* registry = g_build_filename(d, "registry.bin", NULL);
    g_setenv("GST_REGISTRY", registry, TRUE);
    g_free(registry);
    if (!media_test_init()) {
        g_printerr("GStreamer cannot make the media files (plugins missing)\n");
        exit(2);
    }
    static const MediaTestKind KINDS[] = { MEDIA_TEST_TONE, MEDIA_TEST_BEEP, MEDIA_TEST_CLIP };
    for (guint k = 0; k < G_N_ELEMENTS(KINDS); k++) {
        gchar* path = media_test_make(d, KINDS[k]);
        if (path == NULL) {
            g_printerr("media file %u not made\n", k);
            exit(2);
        }
        g_free(path);
    }
    return d;
}

int main(int argc, char** argv) {
    gchar* media = NULL;
    /* A side run alone (DIFF_SIDE) makes them too, without removing them */
    if (g_getenv("MEDIA_DIR") == NULL && argc >= 3 && atoi(argv[1]) > 0) {
        media = make_media();
        g_setenv("MEDIA_DIR", media, TRUE);
    } else {
        media_test_init(); /* the environment of a silent GStreamer */
    }
    int rc = gtk_side_main(argc, argv, "preview_media", run);
    if (media != NULL) gtk_side_remove_tree(media);
    return rc;
}
