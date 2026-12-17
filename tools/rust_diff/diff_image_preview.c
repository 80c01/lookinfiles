/* Differential test of image_preview (tools/rust_difftest.sh
 * src/media/image_preview.c <old> tools/rust_diff/diff_image_preview.c,
 * with EXTRA_LDFLAGS="-Wl,--wrap=preview_state_zoom
 * -Wl,--wrap=preview_state_set_zoom -Wl,--wrap=preview_state_raw
 * -Wl,--wrap=preview_state_kind -Wl,--wrap=preview_state_path
 * -Wl,--wrap=preview_state_slides -Wl,--wrap=search_forget_viewer_match
 * -Wl,--wrap=preview_busy_stop -Wl,--wrap=preview_doc_keep_top"), on the
 * frame of gtk_side.h.
 *
 * The preview state is the harness's (path, kind, raw, zoom, slides), and
 * the C modules the preview calls record their calls. Each round: a
 * directory of pictures (PNGs of random sizes, an animated GIF, a damaged
 * file, a missing one), a text view of a random size in a window, with
 * the zoom and menu attached. Random steps:
 * - a preview rendered (render_image_preview()) with a random state (1:1
 *   or fitted, zoomed), at times a second one at once (the first one
 *   cancelled), then waiting until the shown one is ready;
 * - a prefetch of random files at the view's size;
 * - a zoom key (+ = - 0, keypad ones, others) for a random state (no
 *   path, an image, a PDF, slides, another kind; zooms near the bounds);
 * - Ctrl or no Ctrl with the wheel up or down over the view (xdotool);
 * - "Copy Image" run, or the right click that shows it (its enabled state).
 * Compared after each step: the buffer (its text, each paintable's size,
 * the tags on each run and their properties), the view's wrap mode,
 * monospace, margins and scroll values, the calls made (zoom set, stale
 * previews, busy stopped, match forgotten, top kept), the notice, the
 * clipboard's texture size; every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "media/image_preview.h"
#include "core/app_events.h"
#include "core/file_types.h"
#include "exif_jpeg.h"
#include "gif_writer.h"
#include "gtk_side.h"

#include <glib/gstdio.h>
#include <string.h>

void c_render_image_preview(AppData* app, const gchar* name, const gchar* full);
void c_image_preview_prefetch(AppData* app, const gchar* const* paths);
gboolean c_image_preview_zoom_key(AppData* app, guint keyval);
void c_image_preview_attach_zoom(AppData* app, GtkWidget* text_view);
void c_image_preview_attach_menu(AppData* app, GtkWidget* text_view);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

/* --- The preview state and the C modules around, recorded --- */

static struct {
    gchar* path;
    gint kind;
    gboolean raw;
    gdouble zoom;
    gboolean slides;
} S;

static GString* calls;
static guint busy_stops;

gdouble __wrap_preview_state_zoom(const AppData* app) {
    (void)app;
    return S.zoom;
}

void __wrap_preview_state_set_zoom(AppData* app, gdouble zoom) {
    (void)app;
    g_string_append_printf(calls, " set_zoom %.6f", zoom);
    S.zoom = zoom;
}

gboolean __wrap_preview_state_raw(const AppData* app) {
    (void)app;
    return S.raw;
}

gint __wrap_preview_state_kind(const AppData* app) {
    (void)app;
    return S.kind;
}

const gchar* __wrap_preview_state_path(const AppData* app) {
    (void)app;
    return S.path;
}

gboolean __wrap_preview_state_slides(const AppData* app) {
    (void)app;
    return S.slides;
}

void __wrap_search_forget_viewer_match(AppData* app) {
    (void)app;
    g_string_append(calls, " forget_match");
}

void __wrap_preview_busy_stop(AppData* app) {
    (void)app;
    g_string_append(calls, " busy_stop");
    busy_stops++;
}

void __wrap_preview_doc_keep_top(GtkTextView* view, const gchar* path) {
    (void)view;
    gchar* base = path != NULL ? g_path_get_basename(path) : g_strdup("(null)");
    g_string_append_printf(calls, " keep_top %s", base);
    g_free(base);
}

static void on_stale(AppData* app) {
    (void)app;
    g_string_append(calls, " stale");
}

/* --- World --- */

typedef struct {
    gchar* dir;
    GPtrArray* files; /* gchar* paths */
    GtkWidget* win;
    GtkWidget* view;
    AppData* app;
} World;

static void add_file(World* w, const gchar* name, const guint8* data, gsize len) {
    gchar* path = g_build_filename(w->dir, name, NULL);
    g_file_set_contents(path, (const gchar*)data, (gssize)len, NULL);
    g_ptr_array_add(w->files, path);
}

static void add_png(World* w, guint i) {
    static const gint SIZES[] = {1, 7, 40, 120, 333, 700, 1500};
    gint width = SIZES[gtk_side_pick(G_N_ELEMENTS(SIZES))];
    gint height = SIZES[gtk_side_pick(G_N_ELEMENTS(SIZES))];
    GdkPixbuf* pix = gdk_pixbuf_new(GDK_COLORSPACE_RGB, gtk_side_pick(2), 8, width, height);
    gdk_pixbuf_fill(pix, (guint32)gtk_side_pick(1 << 30) << 2);
    gchar* buf = NULL;
    gsize len = 0;
    gdk_pixbuf_save_to_buffer(pix, &buf, &len, "png", NULL, NULL);
    gchar* name = g_strdup_printf("p%u.png", i);
    add_file(w, name, (const guint8*)buf, len);
    g_free(name);
    g_free(buf);
    g_object_unref(pix);
}

static void add_gif(World* w) {
    guint width = 1 + gtk_side_pick(60);
    guint height = 1 + gtk_side_pick(60);
    GByteArray* a = gif_begin(width, height, gtk_side_pick(3));
    for (guint k = 0; k < 2; k++) {
        guint8* idx = g_malloc((gsize)width * height);
        for (guint i = 0; i < width * height; i++) idx[i] = (guint8)gtk_side_pick(4);
        gif_frame(a, 0, 0, width, height, idx, 0, -1, 2 + gtk_side_pick(3));
        g_free(idx);
    }
    GBytes* bytes = gif_finish(a);
    gsize len = 0;
    const guint8* data = g_bytes_get_data(bytes, &len);
    add_file(w, "a.gif", data, len);
    g_bytes_unref(bytes);
}

static void add_jpeg(World* w) {
    static const gint SIZES[] = {5, 40, 300, 1400};
    GdkPixbuf* pix = gdk_pixbuf_new(GDK_COLORSPACE_RGB, FALSE, 8, SIZES[gtk_side_pick(4)], SIZES[gtk_side_pick(4)]);
    gdk_pixbuf_fill(pix, (guint32)gtk_side_pick(1 << 30) << 2);
    static const gchar* const MAKES[] = {"Canon", "NIKON CORPORATION", "x"};
    GByteArray* a = exif_jpeg(pix, 1 + gtk_side_pick(8), GTK_SIDE_SOME(MAKES));
    add_file(w, "photo.jpg", a->data, a->len);
    g_byte_array_unref(a);
    g_object_unref(pix);
}

static const gchar* random_file(World* w) {
    return w->files->pdata[gtk_side_pick((gint)w->files->len)];
}

/* Some land within 1 % of 1 after * 1.25 or / 1.25 (snapped to 1), or
 * just out of it */
static const gdouble ZOOMS[] = {1.0,   1.0,  1.25,  0.8,    2.0,    0.5,   7.9,    8.0,    0.11, 0.1,
                                2.9,   3.0,  1.005, 0.995,  0.7992, 0.802, 1.2575, 1.2445, 0.7915, 1.2640};

static void random_state(World* w, gboolean image) {
    g_free(S.path);
    S.path = image || gtk_side_pick(5) != 0 ? g_strdup(random_file(w)) : NULL;
    static const gint KINDS[] = {FILE_KIND_IMAGE, FILE_KIND_IMAGE, FILE_KIND_PDF, FILE_KIND_TEXT, FILE_KIND_BINARY};
    S.kind = image ? FILE_KIND_IMAGE : KINDS[gtk_side_pick(G_N_ELEMENTS(KINDS))];
    S.raw = gtk_side_pick(3) == 0;
    static const gdouble NEAR[] = {0.7992, 0.802, 1.2575, 1.2445};
    S.zoom = gtk_side_pick(2) == 0 ? 1.0 : ZOOMS[gtk_side_pick(G_N_ELEMENTS(ZOOMS))];
    if (!image && gtk_side_pick(3) == 0) S.zoom = NEAR[gtk_side_pick(G_N_ELEMENTS(NEAR))];
    S.slides = !image && gtk_side_pick(4) == 0;
}

/* --- What is compared --- */

static guint32 hash_bytes(const guchar* data, gsize len) {
    guint32 h = 2166136261u;
    for (gsize i = 0; i < len; i++) h = (h ^ data[i]) * 16777619u;
    return h;
}

static void describe_tag(GString* s, GtkTextTag* tag) {
    gchar* name = NULL;
    GtkJustification just;
    gint weight, below;
    gdouble scale;
    gboolean just_set, weight_set, scale_set, fg_set, below_set;
    GdkRGBA* fg = NULL;
    g_object_get(tag, "name", &name, "justification", &just, "justification-set", &just_set, "weight", &weight,
                 "weight-set", &weight_set, "scale", &scale, "scale-set", &scale_set, "foreground-rgba", &fg,
                 "foreground-set", &fg_set, "pixels-below-lines", &below, "pixels-below-lines-set", &below_set, NULL);
    g_string_append_printf(s, " <%s", name);
    if (just_set) g_string_append_printf(s, " just %d", just);
    if (weight_set) g_string_append_printf(s, " weight %d", weight);
    if (scale_set) g_string_append_printf(s, " scale %.3f", scale);
    if (fg_set && fg != NULL) g_string_append_printf(s, " fg %.3f,%.3f,%.3f", fg->red, fg->green, fg->blue);
    if (below_set) g_string_append_printf(s, " below %d", below);
    g_string_append(s, ">");
    if (fg != NULL) gdk_rgba_free(fg);
    g_free(name);
}

static void describe_paintable(GString* s, GdkPaintable* p) {
    g_string_append_printf(s, "[%s %dx%d", G_OBJECT_TYPE_NAME(p), gdk_paintable_get_intrinsic_width(p),
                           gdk_paintable_get_intrinsic_height(p));
    if (GDK_IS_TEXTURE(p)) {
        GdkTexture* t = GDK_TEXTURE(p);
        gint tw = gdk_texture_get_width(t), th = gdk_texture_get_height(t);
        guchar* data = g_malloc((gsize)tw * th * 4);
        gdk_texture_download(t, data, (gsize)tw * 4);
        g_string_append_printf(s, " hash %08x", hash_bytes(data, (gsize)tw * th * 4));
        g_free(data);
    }
    g_string_append(s, "]");
}

static void describe_buffer(GString* s, GtkTextBuffer* b) {
    GtkTextIter it;
    gtk_text_buffer_get_start_iter(b, &it);
    g_string_append(s, " buffer:");
    while (!gtk_text_iter_is_end(&it)) {
        if (gtk_text_iter_starts_tag(&it, NULL) || gtk_text_iter_ends_tag(&it, NULL) ||
            gtk_text_iter_is_start(&it)) {
            GSList* tags = gtk_text_iter_get_tags(&it);
            g_string_append(s, " {");
            for (GSList* l = tags; l != NULL; l = l->next) {
                gchar* name = NULL;
                g_object_get(l->data, "name", &name, NULL);
                g_string_append_printf(s, "%s%s", l == tags ? "" : ",", name != NULL ? name : "(anon)");
                g_free(name);
            }
            g_string_append(s, "}");
            g_slist_free(tags);
        }
        GdkPaintable* p = gtk_text_iter_get_paintable(&it);
        if (p != NULL) {
            describe_paintable(s, p);
        } else {
            g_string_append_unichar(s, gtk_text_iter_get_char(&it));
        }
        gtk_text_iter_forward_char(&it);
    }
    GtkTextTagTable* table = gtk_text_buffer_get_tag_table(b);
    static const gchar* const NAMES[] = {"img_center", "img_header", "img_sub", "img_details"};
    g_string_append(s, " tags:");
    for (guint i = 0; i < G_N_ELEMENTS(NAMES); i++) {
        GtkTextTag* tag = gtk_text_tag_table_lookup(table, NAMES[i]);
        if (tag != NULL) describe_tag(s, tag);
    }
}

static void describe_view(GString* s, World* w) {
    GtkTextView* v = GTK_TEXT_VIEW(w->view);
    GtkAdjustment* h = gtk_scrollable_get_hadjustment(GTK_SCROLLABLE(v));
    GtkAdjustment* vv = gtk_scrollable_get_vadjustment(GTK_SCROLLABLE(v));
    g_string_append_printf(s, " view wrap %d mono %d margins %d %d scroll %.0f %.0f", gtk_text_view_get_wrap_mode(v),
                           gtk_text_view_get_monospace(v), gtk_text_view_get_left_margin(v),
                           gtk_text_view_get_right_margin(v), h != NULL ? gtk_adjustment_get_value(h) : -1.0,
                           vv != NULL ? gtk_adjustment_get_value(vv) : -1.0);
}

/* --- Steps --- */

static void wait_ready(World* w, guint stops) {
    gint64 end = g_get_monotonic_time() + 20 * G_USEC_PER_SEC;
    while (busy_stops == stops && g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(500);
    }
    gtk_side_wait(w->win, 0);
}

static void render_step(World* w, GString* s) {
    guint stops = busy_stops;
    gint n = gtk_side_pick(4) == 0 ? 2 : 1;
    for (gint i = 0; i < n; i++) {
        random_state(w, TRUE);
        if (gtk_side_pick(5) == 0) {
            g_free(S.path);
            S.path = g_build_filename(w->dir, "missing.png", NULL);
        }
        gchar* name = g_path_get_basename(S.path);
        g_string_append_printf(s, " [render %s raw %d zoom %.4f]", name, S.raw, S.zoom);
        CALL(render_image_preview)(w->app, name, S.path);
        g_free(name);
    }
    if (gtk_side_pick(5) == 0) {
        /* Another kind of preview takes over (its own cancellable, the
         * image's not cancelled): the picture must not be shown */
        g_clear_object(&w->app->preview_cancellable);
        w->app->preview_cancellable = g_cancellable_new();
        g_string_append(s, " [another preview]");
        gtk_side_wait(w->win, 1500);
        return;
    }
    wait_ready(w, stops);
}

static void prefetch_step(World* w, GString* s) {
    gint n = gtk_side_pick(4);
    const gchar** paths = g_new0(const gchar*, n + 1);
    for (gint i = 0; i < n; i++) paths[i] = random_file(w);
    g_string_append_printf(s, " [prefetch %d]", n);
    CALL(image_preview_prefetch)(w->app, n == 0 && gtk_side_pick(2) ? NULL : paths);
    g_free(paths);
    gtk_side_wait(w->win, 100);
}

static void key_step(World* w, GString* s) {
    static const guint KEYS[] = {GDK_KEY_plus, GDK_KEY_equal, GDK_KEY_KP_Add, GDK_KEY_minus, GDK_KEY_KP_Subtract,
                                 GDK_KEY_0, GDK_KEY_KP_0, GDK_KEY_1, GDK_KEY_m, GDK_KEY_underscore};
    random_state(w, FALSE);
    guint key = KEYS[gtk_side_pick(G_N_ELEMENTS(KEYS))];
    gboolean used = CALL(image_preview_zoom_key)(w->app, key);
    g_string_append_printf(s, " [key %s path %d kind %d slides %d zoom %.4f] used %d", gdk_keyval_name(key),
                           S.path != NULL, S.kind, S.slides, S.zoom, used);
}

static void wheel_step(World* w, GString* s) {
    random_state(w, FALSE);
    gboolean ctrl = gtk_side_pick(3) != 0;
    gboolean up = gtk_side_pick(2);
    gint wx = 0, wy = 0;
    g_string_append_printf(s, " [wheel %s ctrl %d path %d kind %d slides %d zoom %.4f]", up ? "up" : "down", ctrl,
                           S.path != NULL, S.kind, S.slides, S.zoom);
    if (!gtk_side_window_point(w->view, 10, 10, &wx, &wy)) {
        g_string_append(s, " no point");
        return;
    }
    gchar* x = g_strdup_printf("%d", wx);
    gchar* y = g_strdup_printf("%d", wy);
    const gchar* move[] = {"mousemove", "--window", "%w", x, y, NULL};
    gtk_side_xdotool(w->win, move);
    if (ctrl) {
        const gchar* down[] = {"keydown", "ctrl", NULL};
        gtk_side_xdotool(w->win, down);
    }
    const gchar* click[] = {"click", up ? "4" : "5", NULL};
    gtk_side_xdotool(w->win, click);
    if (ctrl) {
        const gchar* release[] = {"keyup", "ctrl", NULL};
        gtk_side_xdotool(w->win, release);
    }
    gtk_side_wait(w->win, 60);
    g_free(x);
    g_free(y);
}

static void copy_step(World* w, GString* s) {
    random_state(w, gtk_side_pick(3) != 0);
    GtkWidget* view = w->view;
    gboolean enabled = FALSE;
    if (gtk_side_pick(2) == 0) {
        /* The right click's gesture (capture phase): run its handler */
        GListModel* controllers = gtk_widget_observe_controllers(view);
        for (guint i = 0; i < g_list_model_get_n_items(controllers); i++) {
            GObject* c = g_list_model_get_item(controllers, i);
            if (GTK_IS_GESTURE_CLICK(c) && gtk_gesture_single_get_button(GTK_GESTURE_SINGLE(c)) == GDK_BUTTON_SECONDARY &&
                gtk_event_controller_get_propagation_phase(GTK_EVENT_CONTROLLER(c)) == GTK_PHASE_CAPTURE) {
                g_signal_emit_by_name(c, "pressed", 1, 5.0, 5.0);
            }
            g_object_unref(c);
        }
        g_object_unref(controllers);
        g_string_append_printf(s, " [right click, kind %d path %d]", S.kind, S.path != NULL);
        if (gtk_side_pick(2) == 0) {
            /* An image previewed since: the item keeps the state of the click */
            if (S.path == NULL) S.path = g_strdup(random_file(w));
            S.kind = FILE_KIND_IMAGE;
            g_string_append(s, " [now an image]");
        }
        enabled = gtk_widget_activate_action(view, "image.copy-image", NULL);
        g_string_append_printf(s, " ran %d", enabled);
    } else {
        gtk_widget_activate_action(view, "image.copy-image", NULL);
        g_string_append_printf(s, " [copy kind %d path %d]", S.kind, S.path != NULL);
    }
    /* The worker decodes the whole picture, then the clipboard is set */
    gint64 end = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    const gchar* before = app_notice_get(w->app, NULL, NULL);
    guint serial0 = 0, serial = 0;
    app_notice_get(w->app, NULL, &serial0);
    (void)before;
    if (S.path != NULL && S.kind == FILE_KIND_IMAGE) {
        while (g_get_monotonic_time() < end) {
            app_notice_get(w->app, NULL, &serial);
            if (serial != serial0) break;
            if (!g_main_context_iteration(NULL, FALSE)) g_usleep(500);
        }
    }
    gtk_side_wait(w->win, 20);
    GdkClipboard* cb = gtk_widget_get_clipboard(view);
    GdkContentProvider* content = gdk_clipboard_get_content(cb);
    if (content != NULL) {
        GValue v = G_VALUE_INIT;
        g_value_init(&v, GDK_TYPE_TEXTURE);
        if (gdk_content_provider_get_value(content, &v, NULL)) {
            GdkTexture* t = g_value_get_object(&v);
            if (t != NULL) g_string_append_printf(s, " clipboard %dx%d", gdk_texture_get_width(t), gdk_texture_get_height(t));
        }
        g_value_unset(&v);
    }
}

static void step(World* w, guint round, guint k) {
    GString* s = g_string_new(NULL);
    g_string_truncate(calls, 0);
    switch (gtk_side_pick(10)) {
    case 0:
    case 1:
    case 2: render_step(w, s); break;
    case 3: prefetch_step(w, s); break;
    case 4:
    case 5:
    case 6: key_step(w, s); break;
    case 7: wheel_step(w, s); break;
    default: copy_step(w, s); break;
    }
    g_string_append_printf(s, " calls:%s", calls->str);
    const gchar* notice = app_notice_get(w->app, NULL, NULL);
    g_string_append_printf(s, " notice %s", notice != NULL ? notice : "(none)");
    describe_buffer(s, w->app->buffer);
    describe_view(s, w);
    gchar** parts = g_strsplit(s->str, w->dir, -1);
    gchar* text = g_strjoinv("DIR", parts);
    g_strfreev(parts);
    g_string_replace(gtk_side_log, " c_", " ", 0);
    gchar* label = g_strdup_printf("round %u step %u", round, k);
    gtk_side_record(label, text);
    g_free(label);
    g_free(text);
    g_string_free(s, TRUE);
}

static void run(guint rounds) {
    calls = g_string_new(NULL);
    for (guint round = 0; round < rounds; round++) {
        World w = {0};
        w.dir = g_dir_make_tmp("image-preview-XXXXXX", NULL);
        w.files = g_ptr_array_new_with_free_func(g_free);
        gint pngs = 1 + gtk_side_pick(3);
        for (gint i = 0; i < pngs; i++) add_png(&w, (guint)i);
        add_gif(&w);
        add_jpeg(&w);
        add_file(&w, "broken.png", (const guint8*)"\x89PNG\r\n\x1a\nnot really", 18);
        w.win = gtk_window_new();
        GtkWidget* scroller = gtk_scrolled_window_new();
        w.view = gtk_text_view_new();
        gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroller), w.view);
        gtk_window_set_child(GTK_WINDOW(w.win), scroller);
        gtk_window_set_default_size(GTK_WINDOW(w.win), 80 + gtk_side_pick(900), 80 + gtk_side_pick(700));
        w.app = g_new0(AppData, 1);
        w.app->text_view = w.view;
        w.app->buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(w.view));
        app_events_subscribe(w.app, APP_EVENT_PREVIEW_STALE, on_stale);
        CALL(image_preview_attach_zoom)(w.app, w.view);
        CALL(image_preview_attach_menu)(w.app, w.view);
        gtk_window_present(GTK_WINDOW(w.win));
        gtk_side_wait(w.win, 80);
        memset(&S, 0, sizeof(S));
        S.zoom = 1.0;
        guint steps = 4 + gtk_side_pick(10);
        for (guint k = 0; k < steps; k++) step(&w, round, k);
        if (w.app->preview_cancellable != NULL) {
            g_cancellable_cancel(w.app->preview_cancellable);
            g_clear_object(&w.app->preview_cancellable);
        }
        gtk_window_destroy(GTK_WINDOW(w.win));
        gtk_side_wait(NULL, 50);
        app_events_free(w.app);
        g_free(w.app);
        g_clear_pointer(&S.path, g_free);
        g_ptr_array_unref(w.files);
        gtk_side_remove_tree(w.dir);
        g_free(w.dir);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "image_preview", run);
}
