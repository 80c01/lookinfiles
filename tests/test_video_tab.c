/* Unit tests of video_tab (rust/lookin/src/media/video_tab.rs) in a window
 * made by hand with the real editor panel (editor_notebooks): a video
 * opened in a tab of the editor panel (its label: icon, name, path as a
 * tooltip; its bar: the path, the track menu, an error line; the page's
 * file), played once prepared while the preview's player pauses (not when
 * out of sight by then), the focus on its player, the same file shown
 * again; its keys (play / pause, the seeks, the tracks, modifiers and other
 * keys left); a playback error; closed by Ctrl+W (focus, else the preview
 * notebook's page shown and in sight), a middle click, its page destroyed;
 * paused out of sight; a tab put in a notebook paused (video_tab_open_in:
 * not a video, moved); the workspaces (hidden, shown, removed, with the
 * editor panel detached and attached; a tab of another workspace moved
 * here); the API on NULL. Needs a display and GStreamer (silent:
 * media_test_files.h): skipped without them. */
#include "media/video_tab.h"
#include "editor/editor.h"
#include "media/media_player.h"
#include "media/video.h"
#include "preview/preview_state.h"
#include "display_test.h"
#include "media_test_files.h"

static gchar* dir;

typedef struct {
    AppData* app;
    GtkWidget* win;
    GtkWidget* entry;
} Fixture;

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

/* cond(data) within 10 s, the main loop running */
static gboolean poll_until(gboolean (*cond)(gpointer), gpointer data) {
    gint64 end = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    while (!cond(data)) {
        if (g_get_monotonic_time() > end) return FALSE;
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
    return TRUE;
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

static gchar* path_of(const gchar* name) {
    return g_build_filename(dir, name, NULL);
}

static GtkNotebook* notebook_of(GtkWidget* page) {
    GtkWidget* p = gtk_widget_get_parent(page);
    GtkWidget* nb = p != NULL ? gtk_widget_get_ancestor(p, GTK_TYPE_NOTEBOOK) : NULL;
    return nb != NULL && gtk_notebook_page_num(GTK_NOTEBOOK(nb), page) >= 0 ? GTK_NOTEBOOK(nb) : NULL;
}

/* The first notebook of the editor panel shown, or NULL */
static GtkWidget* editor_nb(AppData* app) {
    GPtrArray* nbs = editor_get_all_notebooks(app);
    GtkWidget* nb = nbs->len > 0 ? g_ptr_array_index(nbs, 0) : NULL;
    g_ptr_array_unref(nbs);
    return nb;
}

static gint n_pages(GtkWidget* nb) {
    return nb != NULL ? gtk_notebook_get_n_pages(GTK_NOTEBOOK(nb)) : 0;
}

/* The current page of nb */
static GtkWidget* current(GtkWidget* nb) {
    return gtk_notebook_get_nth_page(GTK_NOTEBOOK(nb), gtk_notebook_get_current_page(GTK_NOTEBOOK(nb)));
}

static GtkMediaStream* stream_of(GtkWidget* root) {
    return gtk_video_get_media_stream(GTK_VIDEO(gtk_widget_get_first_child(root)));
}

static gboolean is_playing(gpointer s) {
    return gtk_media_stream_get_playing(s);
}

static gboolean is_prepared(gpointer s) {
    return gtk_media_stream_is_prepared(s) && !gtk_media_stream_is_seeking(s);
}

static gboolean has_error(gpointer s) {
    return gtk_media_stream_get_error(s) != NULL;
}

static gboolean has_tracks(gpointer s) {
    gchar** labels = media_player_track_labels(s, MEDIA_TRACK_AUDIO);
    gboolean two = labels != NULL && g_strv_length(labels) == 2;
    g_strfreev(labels);
    return two;
}

static gint sub_before;

static gboolean sub_changed(gpointer s) {
    return media_player_get_track(s, MEDIA_TRACK_SUBTITLE) != sub_before;
}

/* The window of the application, by hand: the explorer, the preview box
 * (the preview notebook: the preview's stack) and the editor panel in a
 * paned, an entry; the preview's player set up */
static void fixture_init(Fixture* f) {
    AppData* app = f->app = g_new0(AppData, 1);
    app->num_workspaces = 2;
    GtkWidget* root = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    app->left_vbox = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    app->tree_view = gtk_button_new_with_label("tree");
    gtk_box_append(GTK_BOX(app->left_vbox), app->tree_view);
    gtk_box_append(GTK_BOX(root), app->left_vbox);
    app->editor_paned = gtk_paned_new(GTK_ORIENTATION_HORIZONTAL);
    gtk_widget_set_hexpand(app->editor_paned, TRUE);
    gtk_box_append(GTK_BOX(root), app->editor_paned);
    app->viewer_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    app->notebook = gtk_notebook_new();
    gtk_notebook_set_scrollable(GTK_NOTEBOOK(app->notebook), TRUE);
    gtk_widget_set_vexpand(app->notebook, TRUE);
    app->preview_stack = gtk_stack_new();
    app->text_view = gtk_text_view_new();
    gtk_stack_add_named(GTK_STACK(app->preview_stack), app->text_view, "text");
    app->buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(app->text_view));
    gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), app->preview_stack, gtk_label_new("Preview"));
    gtk_box_append(GTK_BOX(app->viewer_box), app->notebook);
    app->editor_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_widget_set_hexpand(app->editor_box, TRUE);
    gtk_paned_set_start_child(GTK_PANED(app->editor_paned), app->viewer_box);
    gtk_paned_set_end_child(GTK_PANED(app->editor_paned), app->editor_box);
    gtk_paned_set_shrink_start_child(GTK_PANED(app->editor_paned), FALSE);
    gtk_paned_set_shrink_end_child(GTK_PANED(app->editor_paned), FALSE);
    gtk_paned_set_position(GTK_PANED(app->editor_paned), 450);
    f->entry = gtk_entry_new();
    gtk_box_append(GTK_BOX(root), f->entry);
    video_preview_init(app);
    gtk_widget_set_size_request(root, 1000, 400);
    f->win = display_test_window(root);
    app->window = GTK_WINDOW(f->win);
    spin(50);
}

static void fixture_free(Fixture* f) {
    for (gint i = 0; i < 2; i++) {
        g_clear_pointer(&f->app->workspaces[i].video_pages, g_ptr_array_unref);
        g_clear_object(&f->app->workspaces[i].editor_panel);
    }
    video_preview_free(f->app);
    spin(50);
    g_clear_object(&f->app->preview_cancellable);
    preview_state_free(f->app);
    gtk_window_destroy(GTK_WINDOW(f->win));
    spin(20);
    /* Every tab gone with its page */
    g_assert_true(f->app->video_pages == NULL || f->app->video_pages->len == 0);
    g_clear_pointer(&f->app->video_pages, g_ptr_array_unref);
    /* app leaks: an idle of the editor panel may still hold it */
}

/* key to the tab (its capture controller); TRUE if taken */
static gboolean key(GtkWidget* root, guint keyval, GdkModifierType state) {
    GListModel* list = gtk_widget_observe_controllers(root);
    gboolean ret = FALSE;
    gint found = 0;
    for (guint i = 0; i < g_list_model_get_n_items(list); i++) {
        GtkEventController* c = g_list_model_get_item(list, i);
        if (GTK_IS_EVENT_CONTROLLER_KEY(c)) {
            g_assert_cmpint(gtk_event_controller_get_propagation_phase(c), ==, GTK_PHASE_CAPTURE);
            g_signal_emit_by_name(c, "key-pressed", keyval, 0u, state, &ret);
            found++;
        }
        g_object_unref(c);
    }
    g_object_unref(list);
    g_assert_cmpint(found, ==, 1);
    return ret;
}

/* The label's gesture of that button */
static GtkGesture* gesture(GtkWidget* label, guint button) {
    GtkGesture* found = NULL;
    GListModel* list = gtk_widget_observe_controllers(label);
    for (guint i = 0; i < g_list_model_get_n_items(list); i++) {
        GtkEventController* c = g_list_model_get_item(list, i);
        if (GTK_IS_GESTURE_CLICK(c) && gtk_gesture_single_get_button(GTK_GESTURE_SINGLE(c)) == button) {
            found = GTK_GESTURE(c);
        }
        g_object_unref(c);
    }
    g_object_unref(list);
    return found;
}

static gboolean setup(void) {
    if (no_display()) return FALSE;
    if (!media_test_init()) {
        g_test_skip("no GStreamer or no plugins to make the media files");
        return FALSE;
    }
    static gboolean made = FALSE;
    if (made) return TRUE;
    static const MediaTestKind KINDS[] = {MEDIA_TEST_MOVIE, MEDIA_TEST_CLIP};
    for (guint k = 0; k < G_N_ELEMENTS(KINDS); k++) {
        gchar* p = media_test_make(dir, KINDS[k]);
        if (p == NULL) {
            g_test_skip("the media files could not be made");
            return FALSE;
        }
        g_free(p);
    }
    made = TRUE;
    return TRUE;
}

static void test_open(void) {
    if (!setup()) return;
    Fixture f;
    fixture_init(&f);
    /* The preview's player playing: paused by the tab */
    gchar* clip = path_of("clip.mkv");
    render_video_preview(f.app, "clip.mkv", clip);
    GtkMediaStream* pv = gtk_video_get_media_stream(GTK_VIDEO(find_named(f.app->preview_stack, "video-player")));
    g_assert_true(poll_until(is_prepared, pv));
    video_preview_toggle_play(f.app);
    g_assert_true(gtk_media_stream_get_playing(pv));

    gchar* movie = path_of("movie.mkv");
    video_tab_open(f.app, "a long name for the movie file.mkv", movie);
    GtkWidget* nb = editor_nb(f.app);
    g_assert_nonnull(nb);
    g_assert_cmpint(n_pages(nb), ==, 1);
    g_assert_cmpint(n_pages(f.app->notebook), ==, 1);
    GtkWidget* root = current(nb);
    g_assert_cmpstr(editor_page_file(root), ==, movie);
    g_assert_true(gtk_widget_has_css_class(root, "video-tab"));
    g_assert_true(gtk_widget_get_hexpand(root) && gtk_widget_get_vexpand(root));
    g_assert_cmpuint(f.app->video_pages->len, ==, 1);
    g_assert_true(g_ptr_array_index(f.app->video_pages, 0) == root);
    g_assert_true(gtk_notebook_get_tab_reorderable(GTK_NOTEBOOK(nb), root));
    /* Its player: the focus, its own stream (the preview keeps its file),
     * no autoplay of its own */
    GtkWidget* video = gtk_widget_get_first_child(root);
    g_assert_true(GTK_IS_VIDEO(video));
    g_assert_false(gtk_video_get_autoplay(GTK_VIDEO(video)));
    g_assert_true(gtk_widget_get_focusable(video));
    GtkWidget* focus = gtk_window_get_focus(GTK_WINDOW(f.win));
    g_assert_true(focus == video || gtk_widget_is_ancestor(focus, video));
    GtkMediaStream* s = stream_of(root);
    g_assert_true(s != pv);
    g_assert_cmpstr(G_OBJECT_TYPE_NAME(s), ==, "MediaPlayer");
    gchar* base = g_file_get_basename(gtk_media_file_get_file(GTK_MEDIA_FILE(s)));
    g_assert_cmpstr(base, ==, "movie.mkv");
    g_free(base);
    /* The label: the icon, the name (24 characters at most), the path */
    GtkWidget* label = gtk_notebook_get_tab_label(GTK_NOTEBOOK(nb), root);
    g_assert_cmpstr(gtk_widget_get_tooltip_text(label), ==, movie);
    GtkWidget* icon = gtk_widget_get_first_child(label);
    g_assert_true(GTK_IS_IMAGE(icon));
    GtkWidget* text = gtk_widget_get_next_sibling(icon);
    g_assert_cmpstr(gtk_label_get_label(GTK_LABEL(text)), ==, "a long name for the movie file.mkv");
    g_assert_cmpint(gtk_label_get_width_chars(GTK_LABEL(text)), ==, 24);
    g_assert_cmpint(gtk_label_get_max_width_chars(GTK_LABEL(text)), ==, 24);
    g_assert_cmpint(gtk_label_get_ellipsize(GTK_LABEL(text)), ==, PANGO_ELLIPSIZE_END);
    g_assert_nonnull(gesture(label, GDK_BUTTON_MIDDLE));
    g_assert_nonnull(gesture(label, GDK_BUTTON_SECONDARY));
    /* The bar: the path, the track menu, the error line hidden */
    GtkWidget* bar = gtk_widget_get_next_sibling(video);
    g_assert_true(gtk_widget_has_css_class(bar, "video-tab-bar"));
    GtkWidget* where = gtk_widget_get_first_child(bar);
    g_assert_cmpstr(gtk_label_get_label(GTK_LABEL(where)), ==, movie);
    g_assert_cmpint(gtk_label_get_ellipsize(GTK_LABEL(where)), ==, PANGO_ELLIPSIZE_START);
    g_assert_cmpstr(gtk_widget_get_tooltip_text(where), ==,
                    "Space: play / pause; Left / Right: 5 s back / forward; Home: start; a: next audio track; "
                    "s: next subtitles");
    GtkWidget* status = gtk_widget_get_last_child(bar);
    g_assert_true(GTK_IS_LABEL(status));
    g_assert_false(gtk_widget_get_visible(status));
    g_assert_true(gtk_widget_get_prev_sibling(status) != where); /* the track menu between */

    /* The preview's player paused; the tab played once prepared */
    g_assert_false(gtk_media_stream_get_playing(pv));
    g_assert_true(poll_until(is_playing, s));
    g_assert_false(gtk_widget_get_visible(status));

    /* Another file: a tab of its own (a short name keeps its width); the
     * first one out of sight: paused */
    gtk_widget_grab_focus(f.entry);
    video_tab_open(f.app, "clip.mkv", clip);
    GtkWidget* root2 = current(nb);
    g_assert_true(root2 != root);
    GtkWidget* text2 =
        gtk_widget_get_next_sibling(gtk_widget_get_first_child(gtk_notebook_get_tab_label(GTK_NOTEBOOK(nb), root2)));
    g_assert_cmpint(gtk_label_get_width_chars(GTK_LABEL(text2)), ==, 8);
    g_assert_true(poll_until(is_playing, stream_of(root2)));
    g_assert_false(gtk_media_stream_get_playing(s));
    /* The same file again: shown (another name), not opened again nor
     * played */
    video_tab_open(f.app, "other name.mkv", movie);
    g_assert_true(current(nb) == root);
    g_assert_cmpint(n_pages(nb), ==, 2);
    g_assert_cmpuint(f.app->video_pages->len, ==, 2);
    g_assert_cmpstr(gtk_label_get_label(GTK_LABEL(text)), ==, "a long name for the movie file.mkv");
    focus = gtk_window_get_focus(GTK_WINDOW(f.win));
    g_assert_true(focus == video || gtk_widget_is_ancestor(focus, video));
    spin(200);
    g_assert_false(gtk_media_stream_get_playing(s));
    /* Two opened at once: the first out of sight before it is ready, not
     * played once ready */
    gchar* notes = path_of("notes.mkv");
    while (f.app->video_pages->len > 0) { /* each closed, its player focused */
        gtk_widget_grab_focus(gtk_widget_get_first_child(g_ptr_array_index(f.app->video_pages, 0)));
        g_assert_true(video_tab_close_shown(f.app));
    }
    video_tab_open(f.app, "movie.mkv", movie);
    nb = editor_nb(f.app);
    GtkWidget* first = current(nb);
    video_tab_open(f.app, "notes.mkv", notes);
    GtkMediaStream* s1 = stream_of(first);
    g_assert_true(poll_until(is_prepared, s1));
    spin(200);
    g_assert_false(gtk_media_stream_get_playing(s1));
    g_free(notes);
    g_free(movie);
    g_free(clip);
    fixture_free(&f);
}

/* The stream's timestamp once a seek lands on it (at most 10 s): the seek
 * runs on, and prepared stays TRUE through it */
static gint64 timestamp_after_seek(GtkMediaStream* s, gint64 want) {
    gint64 end = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    while ((gtk_media_stream_is_seeking(s) || gtk_media_stream_get_timestamp(s) != want) &&
           g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
    return gtk_media_stream_get_timestamp(s);
}

static void test_keys(void) {
    if (!setup()) return;
    Fixture f;
    fixture_init(&f);
    gchar* movie = path_of("movie.mkv");
    video_tab_open(f.app, "movie.mkv", movie);
    GtkWidget* root = current(editor_nb(f.app));
    GtkMediaStream* s = stream_of(root);
    g_assert_true(poll_until(is_playing, s));
    /* Space and k: pause, play (other state bits allowed) */
    g_assert_true(key(root, GDK_KEY_space, 0));
    g_assert_false(gtk_media_stream_get_playing(s));
    g_assert_true(key(root, GDK_KEY_k, GDK_BUTTON1_MASK | GDK_LOCK_MASK));
    g_assert_true(gtk_media_stream_get_playing(s));
    g_assert_true(key(root, GDK_KEY_k, 0));
    g_assert_false(gtk_media_stream_get_playing(s));
    /* Seeks: 5 s held to the end, back to the start, Home */
    g_assert_true(poll_until(is_prepared, s));
    g_assert_true(key(root, GDK_KEY_Right, 0));
    g_assert_cmpint(timestamp_after_seek(s, 4000000), ==, 4000000);
    g_assert_true(key(root, GDK_KEY_Left, 0));
    g_assert_cmpint(timestamp_after_seek(s, 0), ==, 0);
    g_assert_true(key(root, GDK_KEY_Right, 0));
    g_assert_true(poll_until(is_prepared, s));
    g_assert_true(key(root, GDK_KEY_Home, 0));
    g_assert_cmpint(timestamp_after_seek(s, 0), ==, 0);
    /* Ended: Space plays from the start */
    gtk_media_stream_seek(s, 3800000);
    g_assert_true(poll_until(is_prepared, s));
    gtk_media_stream_play(s);
    gint64 end = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    while (!gtk_media_stream_get_ended(s) && g_get_monotonic_time() < end) g_main_context_iteration(NULL, FALSE);
    g_assert_true(gtk_media_stream_get_ended(s));
    g_assert_true(key(root, GDK_KEY_space, 0));
    g_assert_true(gtk_media_stream_get_playing(s));
    g_assert_false(gtk_media_stream_get_ended(s));
    /* The tracks (while playing): the next audio track, the subtitles */
    g_assert_true(poll_until(has_tracks, s));
    gint audio = media_player_get_track(s, MEDIA_TRACK_AUDIO);
    g_assert_true(key(root, GDK_KEY_a, 0));
    g_assert_cmpint(media_player_get_track(s, MEDIA_TRACK_AUDIO), ==, (audio + 1) % 2);
    sub_before = media_player_get_track(s, MEDIA_TRACK_SUBTITLE);
    g_assert_true(key(root, GDK_KEY_s, 0));
    g_assert_true(poll_until(sub_changed, s));
    spin(800);
    /* Left to the window: modifiers, other keys. Not stopped by them nor by
     * the tracks (the 4 s may have ended by themselves under load) */
    g_assert_true(gtk_media_stream_get_playing(s) || gtk_media_stream_get_ended(s));
    g_assert_false(key(root, GDK_KEY_space, GDK_CONTROL_MASK));
    g_assert_false(key(root, GDK_KEY_space, GDK_ALT_MASK));
    g_assert_false(key(root, GDK_KEY_space, GDK_SHIFT_MASK));
    g_assert_false(key(root, GDK_KEY_space, GDK_SUPER_MASK));
    g_assert_false(key(root, GDK_KEY_w, 0));
    g_assert_false(key(root, GDK_KEY_Up, 0));
    g_assert_true(gtk_media_stream_get_playing(s) || gtk_media_stream_get_ended(s));
    gtk_media_stream_pause(s);
    g_free(movie);
    fixture_free(&f);
}

static void test_error(void) {
    if (!setup()) return;
    Fixture f;
    fixture_init(&f);
    gchar* notes = path_of("notes.mkv");
    video_tab_open(f.app, "notes.mkv", notes);
    GtkWidget* root = current(editor_nb(f.app));
    GtkMediaStream* s = stream_of(root);
    g_assert_true(poll_until(has_error, s));
    spin(50);
    GtkWidget* status = gtk_widget_get_last_child(gtk_widget_get_last_child(root));
    g_assert_true(gtk_widget_get_visible(status));
    g_assert_true(g_str_has_prefix(gtk_label_get_label(GTK_LABEL(status)), "Playback error: "));
    g_assert_cmpstr(gtk_label_get_label(GTK_LABEL(status)) + strlen("Playback error: "), ==,
                    gtk_media_stream_get_error(s)->message);
    g_assert_false(gtk_media_stream_get_playing(s));
    /* Keys on a stream that cannot seek: taken, nothing moves */
    g_assert_true(key(root, GDK_KEY_Right, 0));
    g_assert_true(key(root, GDK_KEY_Home, 0));
    g_assert_cmpint(gtk_media_stream_get_timestamp(s), ==, 0);
    g_free(notes);
    fixture_free(&f);
}

static void on_gone(gpointer data, GObject* was) {
    (void)was;
    *(gboolean*)data = TRUE;
}

static void test_close(void) {
    gboolean gone = FALSE;
    if (!setup()) return;
    Fixture f;
    fixture_init(&f);
    gchar* movie = path_of("movie.mkv");
    gchar* clip = path_of("clip.mkv");
    /* Nothing to close */
    g_assert_false(video_tab_close_shown(f.app));
    /* The tab with the focus: stopped (the pipeline gone), forgotten */
    video_tab_open(f.app, "movie.mkv", movie);
    GtkWidget* nb = editor_nb(f.app);
    GtkWidget* root = current(nb);
    GtkMediaStream* s = g_object_ref(stream_of(root));
    g_assert_true(poll_until(is_playing, s));
    g_assert_true(video_tab_close_shown(f.app));
    g_assert_false(gtk_media_stream_get_playing(s));
    g_assert_null(gtk_media_file_get_file(GTK_MEDIA_FILE(s)));
    g_object_unref(s);
    g_assert_cmpuint(f.app->video_pages->len, ==, 0);
    g_assert_cmpint(n_pages(editor_nb(f.app)), ==, 0);
    g_assert_false(video_tab_close_shown(f.app));
    /* Without the focus: not the editor panel's; the preview notebook's
     * page shown */
    video_tab_open(f.app, "movie.mkv", movie);
    nb = editor_nb(f.app);
    root = current(nb);
    gtk_widget_grab_focus(f.entry);
    g_assert_false(video_tab_close_shown(f.app));
    GtkWidget* in_preview = video_tab_open_in(f.app, clip, GTK_NOTEBOOK(f.app->notebook));
    g_assert_true(notebook_of(in_preview) == GTK_NOTEBOOK(f.app->notebook));
    g_assert_cmpint(gtk_notebook_get_current_page(GTK_NOTEBOOK(f.app->notebook)), ==, 1);
    gtk_notebook_set_current_page(GTK_NOTEBOOK(f.app->notebook), 0);
    spin(50);
    g_assert_false(video_tab_close_shown(f.app)); /* not the page shown */
    gtk_notebook_set_current_page(GTK_NOTEBOOK(f.app->notebook), 1);
    gtk_widget_set_visible(f.app->viewer_box, FALSE);
    g_assert_false(video_tab_close_shown(f.app)); /* shown, but out of sight */
    gtk_widget_set_visible(f.app->viewer_box, TRUE);
    spin(50);
    g_assert_true(video_tab_close_shown(f.app));
    g_assert_cmpint(n_pages(f.app->notebook), ==, 1);
    g_assert_cmpint(n_pages(nb), ==, 1);
    g_assert_cmpuint(f.app->video_pages->len, ==, 1);
    /* A middle click on its label */
    GtkWidget* label = gtk_notebook_get_tab_label(GTK_NOTEBOOK(nb), root);
    g_signal_emit_by_name(gesture(label, GDK_BUTTON_MIDDLE), "released", 1, 2.0, 2.0);
    g_assert_cmpuint(f.app->video_pages->len, ==, 0);
    g_assert_cmpint(n_pages(editor_nb(f.app)), ==, 0);
    /* Its page taken out of the notebook (destroyed): forgotten, stopped */
    root = video_tab_open_in(f.app, clip, GTK_NOTEBOOK(f.app->notebook));
    s = g_object_ref(stream_of(root));
    g_assert_true(poll_until(is_prepared, s));
    gtk_media_stream_play(s);
    g_assert_cmpuint(f.app->video_pages->len, ==, 1);
    g_object_weak_ref(G_OBJECT(root), on_gone, &gone);
    gtk_notebook_remove_page(GTK_NOTEBOOK(f.app->notebook), 1);
    g_assert_true(gone);
    g_assert_cmpuint(f.app->video_pages->len, ==, 0);
    g_assert_false(gtk_media_stream_get_playing(s));
    g_assert_null(gtk_media_file_get_file(GTK_MEDIA_FILE(s)));
    g_object_unref(s);
    g_free(movie);
    g_free(clip);
    fixture_free(&f);
}

/* The other workspace shown, as workspace.c does */
static void switch_ws(Fixture* f) {
    AppData* app = f->app;
    gint cur = app->current_ws;
    video_tab_workspace_hidden(app, &app->workspaces[cur]);
    app->workspaces[cur].editor_panel = editor_detach_tabs(app);
    app->current_ws = 1 - cur;
    GtkWidget* panel = app->workspaces[1 - cur].editor_panel;
    app->workspaces[1 - cur].editor_panel = NULL;
    editor_attach_tabs(app, NULL, panel);
    video_tab_workspace_shown(app, &app->workspaces[1 - cur]);
}

static void test_workspaces(void) {
    if (!setup()) return;
    Fixture f;
    fixture_init(&f);
    gchar* movie = path_of("movie.mkv");
    gchar* clip = path_of("clip.mkv");
    gchar* notes = path_of("notes.mkv");
    GtkNotebook* pnb = GTK_NOTEBOOK(f.app->notebook);
    /* open_in: not a video, no notebook; a tab paused, movable */
    g_assert_null(video_tab_open_in(f.app, dir, pnb));
    g_assert_null(video_tab_open_in(f.app, movie, NULL));
    g_assert_null(f.app->video_pages);
    GtkWidget* a = video_tab_open_in(f.app, movie, pnb);
    g_assert_nonnull(a);
    g_assert_true(notebook_of(a) == pnb);
    g_assert_cmpstr(editor_page_file(a), ==, movie);
    g_assert_true(gtk_notebook_get_tab_reorderable(pnb, a));
    GtkWidget* b = video_tab_open_in(f.app, clip, pnb);
    GtkMediaStream* sa = stream_of(a);
    gtk_notebook_set_current_page(pnb, 1);
    g_assert_true(poll_until(is_prepared, sa));
    spin(100);
    g_assert_false(gtk_media_stream_get_playing(sa));
    /* Again: the same tab, moved to the notebook asked */
    g_assert_true(video_tab_open_in(f.app, movie, pnb) == a);
    g_assert_cmpint(gtk_notebook_get_n_pages(pnb), ==, 3);
    video_tab_open(f.app, "notes.mkv", notes); /* the editor panel's notebook */
    GtkWidget* enb = editor_nb(f.app);
    g_assert_cmpstr(editor_page_file(current(enb)), ==, notes);
    g_assert_true(video_tab_open_in(f.app, movie, GTK_NOTEBOOK(enb)) == a);
    g_assert_true(notebook_of(a) == GTK_NOTEBOOK(enb));
    g_assert_cmpint(gtk_notebook_get_n_pages(pnb), ==, 2);
    g_assert_true(video_tab_open_in(f.app, movie, pnb) == a);
    g_assert_true(notebook_of(a) == pnb);
    g_assert_cmpuint(f.app->video_pages->len, ==, 3);
    /* Hidden with the workspace: out of the notebook (paused), kept in
     * order; the editor panel's go with the panel */
    gtk_notebook_set_current_page(pnb, 2);
    spin(50);
    gtk_media_stream_play(sa);
    g_assert_true(gtk_media_stream_get_playing(sa));
    switch_ws(&f);
    g_assert_false(gtk_media_stream_get_playing(sa));
    g_assert_cmpint(gtk_notebook_get_n_pages(pnb), ==, 1);
    GPtrArray* kept = f.app->workspaces[0].video_pages;
    g_assert_cmpuint(kept->len, ==, 2);
    g_assert_true(g_ptr_array_index(kept, 0) == b);
    g_assert_true(g_ptr_array_index(kept, 1) == a);
    g_assert_nonnull(f.app->workspaces[0].editor_panel);
    g_assert_null(editor_nb(f.app));
    g_assert_cmpuint(f.app->video_pages->len, ==, 3);
    /* Opened while its workspace is hidden: a new tab here, the kept one
     * closed */
    GtkWidget* c = video_tab_open_in(f.app, clip, pnb);
    g_assert_true(notebook_of(c) == pnb); /* (b freed: c may take its address) */
    g_assert_cmpuint(kept->len, ==, 1);
    g_assert_cmpuint(f.app->video_pages->len, ==, 3);
    /* A tab of a hidden editor panel: video_tab_open closes it there and
     * opens it here */
    video_tab_open(f.app, "notes.mkv", notes);
    GtkWidget* d2 = current(editor_nb(f.app));
    g_assert_true(notebook_of(d2) == GTK_NOTEBOOK(editor_nb(f.app)));
    g_assert_cmpint(n_pages(enb), ==, 0);
    g_assert_cmpuint(f.app->video_pages->len, ==, 3); /* a, c, d2 */
    /* Shown again: the kept tabs appended, movable */
    switch_ws(&f);
    g_assert_null(f.app->workspaces[0].video_pages);
    g_assert_cmpint(gtk_notebook_get_n_pages(pnb), ==, 2);
    g_assert_true(gtk_notebook_get_nth_page(pnb, 1) == a);
    g_assert_true(gtk_notebook_get_tab_reorderable(pnb, a));
    g_assert_true(gtk_notebook_get_tab_detachable(pnb, a));
    g_assert_nonnull(gtk_notebook_get_tab_label(pnb, a));
    g_assert_cmpuint(f.app->workspaces[1].video_pages->len, ==, 1); /* c */
    /* Removed: the shown workspace's preview tabs closed with it */
    video_tab_workspace_removed(f.app, &f.app->workspaces[0]);
    g_assert_null(f.app->workspaces[0].video_pages);
    g_assert_cmpint(gtk_notebook_get_n_pages(pnb), ==, 1);
    g_assert_cmpuint(f.app->video_pages->len, ==, 2); /* c, d2 */
    /* Another one's: its kept tabs dropped */
    video_tab_workspace_removed(f.app, &f.app->workspaces[1]);
    g_assert_null(f.app->workspaces[1].video_pages);
    g_assert_cmpuint(f.app->video_pages->len, ==, 1); /* d2, in its panel */
    video_tab_workspace_removed(f.app, &f.app->workspaces[1]);
    g_clear_object(&f.app->workspaces[1].editor_panel);
    g_assert_cmpuint(f.app->video_pages->len, ==, 0);
    g_free(movie);
    g_free(clip);
    g_free(notes);
    fixture_free(&f);
}

static void test_null(void) {
    if (no_display()) return;
    video_tab_open(NULL, "a.mkv", "/a.mkv");
    g_assert_null(video_tab_open_in(NULL, "/a.mkv", NULL));
    g_assert_false(video_tab_close_shown(NULL));
    video_tab_workspace_hidden(NULL, NULL);
    video_tab_workspace_shown(NULL, NULL);
    video_tab_workspace_removed(NULL, NULL);
    /* No notebook: nothing opened */
    AppData* bare = g_new0(AppData, 1);
    video_tab_open(bare, "a.mkv", "/a.mkv");
    g_assert_null(bare->video_pages);
    g_assert_false(video_tab_close_shown(bare));
    video_tab_workspace_hidden(bare, &bare->workspaces[0]);
    video_tab_workspace_shown(bare, &bare->workspaces[0]);
    video_tab_workspace_removed(bare, &bare->workspaces[0]);
    g_assert_null(bare->workspaces[0].video_pages);
    bare->notebook = g_object_ref_sink(gtk_notebook_new());
    video_tab_open(bare, NULL, "/a.mkv");
    video_tab_open(bare, "a.mkv", NULL);
    g_assert_null(bare->video_pages);
    g_assert_null(video_tab_open_in(bare, NULL, GTK_NOTEBOOK(bare->notebook)));
    g_object_unref(bare->notebook);
    g_free(bare);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    media_test_init(); /* a silent GStreamer, when there is one */
    dir = g_dir_make_tmp("test-video-tab-XXXXXX", NULL);
    gchar* p = g_build_filename(dir, "notes.mkv", NULL);
    g_file_set_contents(p, "These are notes, not a video.\n", -1, NULL);
    g_free(p);
    g_test_add_func("/video_tab/open", test_open);
    g_test_add_func("/video_tab/keys", test_keys);
    g_test_add_func("/video_tab/error", test_error);
    g_test_add_func("/video_tab/close", test_close);
    g_test_add_func("/video_tab/workspaces", test_workspaces);
    g_test_add_func("/video_tab/null", test_null);
    int rc = g_test_run();
    gchar* cmd = g_strdup_printf("rm -rf '%s'", dir);
    if (system(cmd) != 0) g_printerr("%s not removed\n", dir);
    g_free(cmd);
    return rc;
}
