/* Unit tests of image_preview (rust/lookin/src/media/image_preview.rs) on
 * the real preview_state, set by the test: a PNG rendered (its title, the
 * format, size and mode line, the picture centred, the tags), a zoomed
 * one ("[200 %, press 0 to fit]"), a missing file's message, a stale preview dropped; the zoom keys
 * (in, out, back to 1, the snap to 1, the bounds of pictures and slides, the
 * top of slides kept, keys of no use, nothing to zoom); "Copy Image" shown
 * only for a previewed picture. The rendering's end is seen on the busy
 * notice (preview_busy): shown before, hidden by the picture shown. Needs a
 * display: skipped without one. */
#include "media/image_preview.h"
#include "core/app_events.h"
#include "core/file_types.h"
#include "preview/preview_busy.h"
#include "preview/preview_state.h"
#include "search/search.h"
#include "display_test.h"

#include <glib/gstdio.h>
#include <string.h>

static GString* calls;
static gdouble seen_zoom; /* the zoom at the last stale (or set by the test) */

/* The zoom set by the test */
static void set_zoom(AppData* app, gdouble zoom) {
    preview_state_set_zoom(app, zoom);
    seen_zoom = zoom;
}

/* The preview made stale; its zoom (the real preview_state) when changed */
static void on_stale(AppData* app) {
    if (preview_state_zoom(app) != seen_zoom) {
        seen_zoom = preview_state_zoom(app);
        g_string_append_printf(calls, " zoom %.4f", seen_zoom);
    }
    g_string_append(calls, " stale");
}

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

typedef struct {
    GtkWidget* win;
    GtkWidget* view;
    AppData* app;
    GtkWidget* notice; /* preview_busy's notice */
    GCancellable* busy; /* its rendering: never cancelled */
    gchar* dir;
} World;

static World world_new(void) {
    World w = {0};
    w.dir = g_dir_make_tmp("test-image-preview-XXXXXX", NULL);
    w.win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(w.win), 800, 600);
    GtkWidget* scroller = gtk_scrolled_window_new();
    w.view = gtk_text_view_new();
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroller), w.view);
    w.app = g_new0(AppData, 1);
    GtkWidget* wrap = preview_busy_wrap(scroller);
    gtk_window_set_child(GTK_WINDOW(w.win), wrap);
    preview_busy_attach(w.app, wrap);
    w.notice = gtk_widget_get_last_child(wrap);
    w.busy = g_cancellable_new();
    w.app->text_view = w.view;
    w.app->buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(w.view));
    app_events_subscribe(w.app, APP_EVENT_PREVIEW_STALE, on_stale);
    gtk_window_present(GTK_WINDOW(w.win));
    spin(100);
    calls = g_string_new(NULL);
    seen_zoom = 1.0;
    return w;
}

static void world_free(World* w) {
    if (w->app->preview_cancellable != NULL) {
        g_cancellable_cancel(w->app->preview_cancellable);
        g_clear_object(&w->app->preview_cancellable);
    }
    gtk_window_destroy(GTK_WINDOW(w->win));
    spin(50);
    g_object_unref(w->busy);
    app_events_free(w->app);
    preview_state_free(w->app);
    g_free(w->app);
    g_string_free(calls, TRUE);
    gchar* cmd = g_strdup_printf("rm -rf '%s'", w->dir);
    g_assert_cmpint(system(cmd), ==, 0);
    g_free(cmd);
    g_free(w->dir);
}

static gchar* write_png(World* w, const gchar* name, gint width, gint height) {
    GdkPixbuf* pix = gdk_pixbuf_new(GDK_COLORSPACE_RGB, FALSE, 8, width, height);
    gdk_pixbuf_fill(pix, 0x336699ff);
    gchar* path = g_build_filename(w->dir, name, NULL);
    g_assert_true(gdk_pixbuf_save(pix, path, "png", NULL, NULL));
    g_object_unref(pix);
    return path;
}

static gboolean no_then(gpointer data) {
    (void)data;
    return G_SOURCE_REMOVE;
}

/* The busy notice shown at once */
static void busy_show(World* w) {
    preview_busy_show_then(w->app, "x", w->busy, no_then, NULL, NULL);
    g_assert_true(gtk_widget_get_visible(w->notice));
}

static void render_wait(World* w, const gchar* path) {
    busy_show(w);
    gchar* name = g_path_get_basename(path);
    render_image_preview(w->app, name, path);
    g_free(name);
    /* The picture shown hides the notice */
    gint64 end = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    while (gtk_widget_get_visible(w->notice) && g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
    g_assert_false(gtk_widget_get_visible(w->notice));
}

static gchar* buffer_text(World* w) {
    GtkTextIter a, b;
    gtk_text_buffer_get_bounds(w->app->buffer, &a, &b);
    return gtk_text_buffer_get_slice(w->app->buffer, &a, &b, TRUE);
}

static GdkPaintable* first_paintable(World* w, GtkTextIter* at) {
    gtk_text_buffer_get_start_iter(w->app->buffer, at);
    for (; !gtk_text_iter_is_end(at); gtk_text_iter_forward_char(at)) {
        GdkPaintable* p = gtk_text_iter_get_paintable(at);
        if (p != NULL && GDK_IS_TEXTURE(p)) return p;
    }
    return NULL;
}

static void test_render(void) {
    if (no_display()) return;
    World w = world_new();
    gchar* png = write_png(&w, "p.png", 40, 20);
    preview_state_set_file(w.app, png, png);
    preview_state_set_detected(w.app, FILE_KIND_IMAGE, NULL, NULL);
    /* A viewer search left its match at "p" (offset 2) */
    search_init(w.app);
    GtkWidget* bar = g_object_ref_sink(search_bar_new(w.app, TRUE));
    gtk_text_buffer_set_text(w.app->buffer, "abp", -1);
    show_search(w.app, TRUE, FALSE);
    GtkWidget* entry = gtk_widget_get_first_child(gtk_widget_get_first_child(bar));
    while (entry != NULL && !GTK_IS_ENTRY(entry)) entry = gtk_widget_get_next_sibling(entry);
    gtk_editable_set_text(GTK_EDITABLE(entry), "p");
    hide_search(w.app);
    render_wait(&w, png);
    /* The render forgot it: the next "p" is the first of the text, not the
     * one after offset 2. Offsets count the text without the picture (the
     * search reads gtk_text_buffer_get_text()) */
    do_viewer_search(w.app, +1);
    GtkTextIter ms, me, first, last;
    gtk_text_buffer_get_selection_bounds(w.app->buffer, &ms, &me);
    gtk_text_buffer_get_bounds(w.app->buffer, &first, &last);
    gchar* plain = gtk_text_buffer_get_text(w.app->buffer, &first, &last, FALSE);
    glong p_at = g_utf8_pointer_to_offset(plain, strchr(plain, 'p'));
    g_free(plain);
    g_assert_cmpint(gtk_text_iter_get_offset(&ms), ==, p_at);
    g_assert_cmpint(gtk_text_iter_get_offset(&me), ==, p_at + 1);
    search_free(w.app);
    g_object_unref(bar);
    gtk_text_buffer_select_range(w.app->buffer, &ms, &ms);
    gchar* text = buffer_text(&w);
    g_assert_nonnull(strstr(text, "p.png\n"));
    g_assert_nonnull(strstr(text, "PNG  •  40 × 20 px  •  "));
    g_assert_nonnull(strstr(text, "  [1:1 scale]\n\n"));
    g_free(text);
    GtkTextIter at;
    GdkPaintable* p = first_paintable(&w, &at);
    g_assert_nonnull(p);
    g_assert_cmpint(gdk_paintable_get_intrinsic_width(p), ==, 40);
    GtkTextTagTable* tags = gtk_text_buffer_get_tag_table(w.app->buffer);
    GtkTextTag* center = gtk_text_tag_table_lookup(tags, "img_center");
    g_assert_true(gtk_text_iter_has_tag(&at, center));
    GtkTextTag* sub = gtk_text_tag_table_lookup(tags, "img_sub");
    gdouble scale = 0;
    g_object_get(sub, "scale", &scale, NULL);
    g_assert_cmpfloat_with_epsilon(scale, 0.85, 1e-6);
    GtkTextTag* header = gtk_text_tag_table_lookup(tags, "img_header");
    gint weight = 0;
    g_object_get(header, "weight", &weight, NULL);
    g_assert_cmpint(weight, ==, PANGO_WEIGHT_BOLD);
    g_assert_cmpint(gtk_text_view_get_wrap_mode(GTK_TEXT_VIEW(w.view)), ==, GTK_WRAP_NONE);

    /* Zoomed twice: the share of the picture and how to fit it again */
    set_zoom(w.app, 2.0);
    render_wait(&w, png);
    text = buffer_text(&w);
    g_assert_nonnull(strstr(text, "  [200 %, press 0 to fit]"));
    g_free(text);
    set_zoom(w.app, 1.0);

    /* Larger than the view: fitted */
    gchar* big = write_png(&w, "big.png", 3000, 2000);
    render_wait(&w, big);
    text = buffer_text(&w);
    g_assert_nonnull(strstr(text, "  [fitted, press m for 1:1, + / - to zoom]"));
    g_free(text);
    /* 1:1 asked (m), shown smaller than the file: how to fit it again */
    preview_state_set_raw(w.app, TRUE);
    render_wait(&w, big);
    text = buffer_text(&w);
    g_assert_nonnull(strstr(text, "3000 × 2000 px"));
    g_free(text);
    preview_state_set_raw(w.app, FALSE);

    /* A missing file: its message alone */
    gchar* missing = g_build_filename(w.dir, "none.png", NULL);
    render_wait(&w, missing);
    text = buffer_text(&w);
    g_assert_null(strstr(text, "px"));
    g_assert_cmpuint(strlen(text), >, 0);
    g_free(text);

    /* A preview replaced at once: only the last one is shown */
    render_image_preview(w.app, "big.png", big);
    render_wait(&w, png);
    busy_show(&w);
    spin(300);
    g_assert_true(gtk_widget_get_visible(w.notice));
    text = buffer_text(&w);
    g_assert_nonnull(strstr(text, "p.png\n"));
    g_free(text);

    /* Another kind of preview took over (the picture's request not
     * cancelled): the picture is not shown */
    busy_show(&w);
    render_image_preview(w.app, "big.png", big);
    g_clear_object(&w.app->preview_cancellable);
    w.app->preview_cancellable = g_cancellable_new();
    gtk_text_buffer_set_text(w.app->buffer, "other", -1);
    spin(1500);
    g_assert_true(gtk_widget_get_visible(w.notice));
    text = buffer_text(&w);
    g_assert_cmpstr(text, ==, "other");
    g_free(text);

    g_free(missing);
    g_free(big);
    g_free(png);
    world_free(&w);
}

static void test_zoom_keys(void) {
    if (no_display()) return;
    World w = world_new();
    /* Nothing previewed, or not a picture: the keys are not used */
    preview_state_set_detected(w.app, FILE_KIND_IMAGE, NULL, NULL);
    g_assert_false(image_preview_zoom_key(w.app, GDK_KEY_plus));
    preview_state_set_file(w.app, "/x.txt", "/x.txt");
    preview_state_set_detected(w.app, FILE_KIND_TEXT, NULL, NULL);
    g_assert_false(image_preview_zoom_key(w.app, GDK_KEY_plus));
    g_assert_cmpstr(calls->str, ==, "");

    preview_state_set_file(w.app, "/x.png", "/x.png");
    preview_state_set_detected(w.app, FILE_KIND_IMAGE, NULL, NULL);
    g_assert_false(image_preview_zoom_key(w.app, GDK_KEY_m));
    g_assert_true(image_preview_zoom_key(w.app, GDK_KEY_plus));
    g_assert_cmpstr(calls->str, ==, " zoom 1.2500 stale");
    g_assert_true(image_preview_zoom_key(w.app, GDK_KEY_KP_Subtract));
    g_assert_cmpfloat(preview_state_zoom(w.app), ==, 1.0);
    g_string_truncate(calls, 0);
    set_zoom(w.app, 0.995);
    g_assert_true(image_preview_zoom_key(w.app, GDK_KEY_equal));
    g_assert_cmpstr(calls->str, ==, " zoom 1.2437 stale");
    g_string_truncate(calls, 0);
    /* Back to 1 (snapped near it); already 1: nothing done */
    set_zoom(w.app, 1.005);
    g_assert_true(image_preview_zoom_key(w.app, GDK_KEY_KP_0));
    g_assert_cmpstr(calls->str, ==, " zoom 1.0000 stale");
    g_string_truncate(calls, 0);
    g_assert_true(image_preview_zoom_key(w.app, GDK_KEY_0));
    g_assert_cmpstr(calls->str, ==, "");
    /* Within 1 % of 1 after a step: 1 */
    set_zoom(w.app, 0.7992);
    g_assert_true(image_preview_zoom_key(w.app, GDK_KEY_plus));
    g_assert_cmpstr(calls->str, ==, " zoom 1.0000 stale");
    g_string_truncate(calls, 0);
    /* The bounds of pictures */
    set_zoom(w.app, 7.5);
    g_assert_true(image_preview_zoom_key(w.app, GDK_KEY_KP_Add));
    g_assert_cmpfloat(preview_state_zoom(w.app), ==, PREVIEW_ZOOM_MAX);
    g_string_truncate(calls, 0);
    g_assert_true(image_preview_zoom_key(w.app, GDK_KEY_plus));
    g_assert_cmpstr(calls->str, ==, "");
    set_zoom(w.app, 0.11);
    g_assert_true(image_preview_zoom_key(w.app, GDK_KEY_minus));
    g_assert_cmpfloat(preview_state_zoom(w.app), ==, PREVIEW_ZOOM_MIN);
    g_string_truncate(calls, 0);

    /* A PDF zooms too; slides up to 3, their top kept */
    preview_state_set_detected(w.app, FILE_KIND_PDF, NULL, NULL);
    set_zoom(w.app, 1.0);
    g_assert_true(image_preview_zoom_key(w.app, GDK_KEY_plus));
    g_assert_cmpstr(calls->str, ==, " zoom 1.2500 stale");
    g_string_truncate(calls, 0);
    preview_state_set_detected(w.app, FILE_KIND_DOCUMENT, NULL, NULL);
    preview_state_set_slides(w.app, TRUE);
    set_zoom(w.app, 2.9);
    preview_state_set_file(w.app, "/s.pptx", "/s.pptx");
    GObject* buffer = G_OBJECT(gtk_text_view_get_buffer(GTK_TEXT_VIEW(w.view)));
    g_assert_null(g_object_get_data(buffer, "kept_top_path"));
    g_assert_true(image_preview_zoom_key(w.app, GDK_KEY_plus));
    g_assert_cmpstr(calls->str, ==, " zoom 3.0000 stale");
    /* The top of the slides kept for their next drawing (preview_doc_keep_top()) */
    g_assert_cmpstr(g_object_get_data(buffer, "kept_top_path"), ==, "/s.pptx");
    world_free(&w);
}

static void test_copy_menu(void) {
    if (no_display()) return;
    World w = world_new();
    image_preview_attach_menu(w.app, w.view);
    image_preview_attach_zoom(w.app, w.view);
    GtkGesture* right = NULL;
    GListModel* controllers = gtk_widget_observe_controllers(w.view);
    for (guint i = 0; i < g_list_model_get_n_items(controllers); i++) {
        GObject* c = g_list_model_get_item(controllers, i);
        if (GTK_IS_GESTURE_CLICK(c) && gtk_gesture_single_get_button(GTK_GESTURE_SINGLE(c)) == GDK_BUTTON_SECONDARY) {
            right = GTK_GESTURE(c);
        }
        g_object_unref(c);
    }
    g_object_unref(controllers);
    g_assert_nonnull(right);
    g_assert_cmpint(gtk_event_controller_get_propagation_phase(GTK_EVENT_CONTROLLER(right)), ==, GTK_PHASE_CAPTURE);
    /* Disabled at first, and while a text file is shown: nothing copied
     * (the path is a picture's, so an enabled action would copy it) */
    gchar* png = write_png(&w, "c.png", 12, 7);
    preview_state_set_file(w.app, png, png);
    preview_state_set_detected(w.app, FILE_KIND_IMAGE, NULL, NULL);
    gtk_widget_activate_action(w.view, "image.copy-image", NULL);
    spin(300);
    g_assert_null(app_notice_get(w.app, NULL, NULL));
    preview_state_set_detected(w.app, FILE_KIND_TEXT, NULL, NULL);
    g_signal_emit_by_name(right, "pressed", 1, 1.0, 1.0);
    preview_state_set_detected(w.app, FILE_KIND_IMAGE, NULL, NULL);
    gtk_widget_activate_action(w.view, "image.copy-image", NULL);
    spin(300);
    g_assert_null(app_notice_get(w.app, NULL, NULL));
    /* A picture: copied to the clipboard */
    preview_state_set_file(w.app, png, png);
    preview_state_set_detected(w.app, FILE_KIND_IMAGE, NULL, NULL);
    g_signal_emit_by_name(right, "pressed", 1, 1.0, 1.0);
    guint serial0 = 0, serial = 0;
    app_notice_get(w.app, NULL, &serial0);
    gtk_widget_activate_action(w.view, "image.copy-image", NULL);
    gint64 end = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    while (g_get_monotonic_time() < end) {
        app_notice_get(w.app, NULL, &serial);
        if (serial != serial0) break;
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
    g_assert_cmpstr(app_notice_get(w.app, NULL, NULL), ==, "Copied image “c.png”");
    /* A file that is not a picture after all */
    gchar* bad = g_build_filename(w.dir, "bad.png", NULL);
    g_assert_true(g_file_set_contents(bad, "no", 2, NULL));
    preview_state_set_file(w.app, bad, bad);
    app_notice_get(w.app, NULL, &serial0);
    gtk_widget_activate_action(w.view, "image.copy-image", NULL);
    end = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    while (g_get_monotonic_time() < end) {
        app_notice_get(w.app, NULL, &serial);
        if (serial != serial0) break;
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
    g_assert_cmpstr(app_notice_get(w.app, NULL, NULL), ==, "Cannot copy image “bad.png”");
    g_free(bad);
    g_free(png);
    world_free(&w);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/image_preview/render", test_render);
    g_test_add_func("/image_preview/zoom_keys", test_zoom_keys);
    g_test_add_func("/image_preview/copy_menu", test_copy_menu);
    return g_test_run();
}
