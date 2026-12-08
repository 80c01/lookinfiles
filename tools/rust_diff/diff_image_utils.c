/* Differential test of image_utils (tools/rust_difftest.sh
 * src/media/image_utils.c), on the frame of gtk_side.h.
 *
 * Each round: a few random pictures (1 to 60 pixels a side, with or without
 * alpha, random pixels) saved as PNG, JPEG, BMP and TIFF, a GIF, an animated
 * WebP, broken and cut copies, a directory and a missing path. Random steps:
 * pixbuf_from_bytes() and pixbuf_from_file() with a random max width (0,
 * smaller or larger than the picture), pixbuf_from_data_uri() (base64 or
 * not, other prefixes), pixbuf_animated_file(), file_may_be_animated() on
 * the first bytes, image_file_local() with and without a function set,
 * texture_new_for_pixbuf() (its format, size and downloaded pixels),
 * fit_image_new() for a text view of a random width and margins or none:
 * its intrinsic size, aspect ratio and flags, the view resized (the size
 * follows at idle), an animation expected then set (flags, its contents
 * drawn), the paintable drawn into a snapshot (the render node serialized);
 * calls with NULL. Compared after each step: what the calls returned
 * (sizes, channels, a hash of the pixels), every message logged.
 *
 * Build: EXTRA_CFLAGS=-Dlookin_fit_image_get_type=c_lookin_fit_image_get_type
 * (the type G_DECLARE_FINAL_TYPE declares).
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "media/image_utils.h"
#include "gtk_side.h"

#include <glib/gstdio.h>

GdkTexture* c_texture_new_for_pixbuf(GdkPixbuf* pixbuf);
GdkPixbuf* c_pixbuf_from_bytes(const guchar* data, gsize len, gint max_width);
GdkPixbuf* c_pixbuf_from_data_uri(const gchar* uri, gint max_width);
gchar* c_image_file_local(const gchar* path);
void c_image_file_set_func(ImageFileFunc func);
GdkPixbuf* c_pixbuf_from_file(const gchar* path, gint max_width);
const gchar* c_pixbuf_animated_file(GdkPixbuf* pixbuf);
gboolean c_file_may_be_animated(const guint8* head, gsize len);
GdkPaintable* c_fit_image_new(GdkTexture* texture, GtkTextView* view);
void c_fit_image_expect_animation(LookinFitImage* fit);
void c_fit_image_set_animation(LookinFitImage* fit, GdkPaintable* animation);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static const guint8 GIF[] = {'G', 'I', 'F', '8', '9', 'a', 2, 0, 2, 0, 0x80, 0, 0, 0xff, 0, 0, 0, 0, 0xff,
                             '!', 0xf9, 4, 0, 0, 0, 0, 0, ',', 0, 0, 0, 0, 2, 0, 2, 0, 0, 2, 3, 0x44, 0x34,
                             0x05, 0, ';'};

/* Two 2x2 lossless frames (tests/test_webp_decoder.c) */
static const guint8 WEBP[] = {
    0x52, 0x49, 0x46, 0x46, 0x84, 0x00, 0x00, 0x00, 0x57, 0x45, 0x42, 0x50, 0x56, 0x50, 0x38, 0x58, 0x0a, 0x00,
    0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x01, 0x00, 0x00, 0x41, 0x4e, 0x49, 0x4d, 0x06, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x03, 0x00, 0x41, 0x4e, 0x4d, 0x46, 0x28, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x01, 0x00, 0x00, 0x50, 0x00, 0x00, 0x02, 0x56, 0x50, 0x38, 0x4c,
    0x0f, 0x00, 0x00, 0x00, 0x2f, 0x01, 0x40, 0x00, 0x00, 0x07, 0x10, 0xfd, 0x8f, 0xfe, 0x07, 0x22, 0xa2, 0xff,
    0x01, 0x00, 0x41, 0x4e, 0x4d, 0x46, 0x28, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00,
    0x00, 0x01, 0x00, 0x00, 0x78, 0x00, 0x00, 0x00, 0x56, 0x50, 0x38, 0x4c, 0x0f, 0x00, 0x00, 0x00, 0x2f, 0x01,
    0x40, 0x00, 0x00, 0x07, 0x10, 0xd1, 0xff, 0xfe, 0x07, 0x22, 0xa2, 0xff, 0x01, 0x00,
};

typedef struct {
    GBytes* bytes;
    gchar* path;
} Picture;

typedef struct {
    GtkWidget* win;
    GtkWidget* view;
    GPtrArray* pictures; /* Picture* */
    GPtrArray* fits;     /* GdkPaintable*, owned */
    gchar* dir;
} World;

static void picture_free(gpointer data) {
    Picture* p = data;
    if (p->bytes != NULL) g_bytes_unref(p->bytes);
    g_free(p->path);
    g_free(p);
}

static void add_picture(World* w, const guint8* data, gsize len, const gchar* ext) {
    Picture* p = g_new0(Picture, 1);
    p->bytes = g_bytes_new(data, len);
    p->path = g_strdup_printf("%s/p%u.%s", w->dir, w->pictures->len, ext);
    g_file_set_contents(p->path, (const gchar*)data, (gssize)len, NULL);
    g_ptr_array_add(w->pictures, p);
}

static void add_random_pictures(World* w) {
    gint n = 1 + gtk_side_pick(3);
    for (gint i = 0; i < n; i++) {
        gboolean alpha = gtk_side_pick(2);
        gint width = 1 + gtk_side_pick(60);
        gint height = 1 + gtk_side_pick(60);
        GdkPixbuf* pix = gdk_pixbuf_new(GDK_COLORSPACE_RGB, alpha, 8, width, height);
        guchar* px = gdk_pixbuf_get_pixels(pix);
        gint stride = gdk_pixbuf_get_rowstride(pix);
        gint channels = gdk_pixbuf_get_n_channels(pix);
        for (gint y = 0; y < height; y++) {
            for (gint x = 0; x < width * channels; x++) px[y * stride + x] = (guchar)gtk_side_pick(256);
        }
        static const gchar* const TYPES[] = {"png", "jpeg", "bmp", "tiff"};
        const gchar* type = GTK_SIDE_SOME(TYPES);
        gchar* buf = NULL;
        gsize len = 0;
        if (gdk_pixbuf_save_to_buffer(pix, &buf, &len, type, NULL, NULL)) {
            add_picture(w, (const guint8*)buf, len, type);
            /* A cut copy, at times */
            if (gtk_side_pick(4) == 0 && len > 8) add_picture(w, (const guint8*)buf, 8 + gtk_side_pick((gint)len - 8), type);
            g_free(buf);
        }
        g_object_unref(pix);
    }
    add_picture(w, GIF, sizeof(GIF), "gif");
    add_picture(w, WEBP, sizeof(WEBP), "webp");
    if (gtk_side_pick(2)) add_picture(w, WEBP, 20 + gtk_side_pick(sizeof(WEBP) - 20), "webp");
    add_picture(w, (const guint8*)"not a picture at all", 20, "png");
    /* A directory and a missing path */
    Picture* d = g_new0(Picture, 1);
    d->path = g_strdup_printf("%s/sub", w->dir);
    g_mkdir(d->path, 0700);
    g_ptr_array_add(w->pictures, d);
    Picture* m = g_new0(Picture, 1);
    m->path = g_strdup_printf("%s/missing.png", w->dir);
    g_ptr_array_add(w->pictures, m);
}

static guint32 hash_bytes(const guchar* data, gsize len) {
    guint32 h = 2166136261u;
    for (gsize i = 0; i < len; i++) h = (h ^ data[i]) * 16777619u;
    return h;
}

/* A pixbuf in words: size, channels, alpha, a hash of its rows */
static void describe_pixbuf(GString* s, GdkPixbuf* pix) {
    if (pix == NULL) {
        g_string_append(s, " (null)");
        return;
    }
    gint w = gdk_pixbuf_get_width(pix);
    gint h = gdk_pixbuf_get_height(pix);
    gint n = gdk_pixbuf_get_n_channels(pix);
    gint stride = gdk_pixbuf_get_rowstride(pix);
    const guchar* px = gdk_pixbuf_read_pixels(pix);
    guint32 hash = 0;
    for (gint y = 0; y < h; y++) hash = hash * 31 + hash_bytes(px + (gsize)y * stride, (gsize)w * n);
    g_string_append_printf(s, " %dx%d n%d a%d bits%d stride%d hash %08x", w, h, n, gdk_pixbuf_get_has_alpha(pix),
                           gdk_pixbuf_get_bits_per_sample(pix), stride, hash);
}

static void describe_texture(GString* s, GdkTexture* t) {
    if (t == NULL) {
        g_string_append(s, " (null)");
        return;
    }
    gint w = gdk_texture_get_width(t);
    gint h = gdk_texture_get_height(t);
    guchar* data = g_malloc((gsize)w * h * 4);
    gdk_texture_download(t, data, (gsize)w * 4);
    g_string_append_printf(s, " texture %s %dx%d format %d hash %08x", G_OBJECT_TYPE_NAME(t), w, h,
                           gdk_texture_get_format(t), hash_bytes(data, (gsize)w * h * 4));
    g_free(data);
}

static void describe_paintable(GString* s, GdkPaintable* p) {
    if (p == NULL) {
        g_string_append(s, " (null)");
        return;
    }
    g_string_append_printf(s, " %s w %d h %d ratio %.6f flags %d", G_OBJECT_TYPE_NAME(p),
                           gdk_paintable_get_intrinsic_width(p), gdk_paintable_get_intrinsic_height(p),
                           gdk_paintable_get_intrinsic_aspect_ratio(p), gdk_paintable_get_flags(p));
}

static void describe_render(GString* s, GdkPaintable* p, gdouble width, gdouble height) {
    GtkSnapshot* snap = gtk_snapshot_new();
    gdk_paintable_snapshot(p, snap, width, height);
    GskRenderNode* node = gtk_snapshot_free_to_node(snap);
    if (node == NULL) {
        g_string_append(s, " render (none)");
        return;
    }
    GBytes* bytes = gsk_render_node_serialize(node);
    gsize len = 0;
    const gchar* text = g_bytes_get_data(bytes, &len);
    graphene_rect_t r;
    gsk_render_node_get_bounds(node, &r);
    g_string_append_printf(s, " render type %d bounds %.1f,%.1f %.1fx%.1f bytes %zu hash %08x",
                           gsk_render_node_get_node_type(node), r.origin.x, r.origin.y, r.size.width,
                           r.size.height, len, hash_bytes((const guchar*)text, len));
    g_bytes_unref(bytes);
    gsk_render_node_unref(node);
}

static gchar* remote_copy(const gchar* path) {
    return g_str_has_suffix(path, ".gif") ? NULL : g_strconcat(path, ".copy", NULL);
}

static const gint WIDTHS[] = {0, 0, 1, 5, 20, 40, 100, -3};

static void step(World* w, guint round, guint k) {
    GString* s = g_string_new(NULL);
    Picture* p = w->pictures->pdata[gtk_side_pick((gint)w->pictures->len)];
    gint max = WIDTHS[gtk_side_pick(G_N_ELEMENTS(WIDTHS))];
    /* Half the time a width next to the picture's (scaled or not) */
    gint pw = 0;
    gint ph = 0;
    if (p->bytes != NULL && gdk_pixbuf_get_file_info(p->path, &pw, &ph) != NULL && pw > 0 && gtk_side_pick(2)) {
        max = MAX(1, pw - 1 + gtk_side_pick(3));
    }
    switch (gtk_side_pick(10)) {
    case 0: { /* from bytes */
        gsize len = 0;
        const guchar* data = p->bytes != NULL ? g_bytes_get_data(p->bytes, &len) : NULL;
        if (gtk_side_pick(8) == 0) len = 0;
        GdkPixbuf* pix = CALL(pixbuf_from_bytes)(data, len, max);
        g_string_append_printf(s, "from_bytes %s %zu max %d:", p->path, len, max);
        describe_pixbuf(s, pix);
        if (pix != NULL) g_object_unref(pix);
        break;
    }
    case 1:
    case 2: { /* from file */
        GdkPixbuf* pix = CALL(pixbuf_from_file)(gtk_side_pick(20) == 0 ? NULL : p->path, max);
        g_string_append_printf(s, "from_file %s max %d:", p->path, max);
        describe_pixbuf(s, pix);
        if (pix != NULL) {
            const gchar* anim = CALL(pixbuf_animated_file)(pix);
            g_string_append_printf(s, " animated %s", anim != NULL ? anim : "(null)");
            g_object_unref(pix);
        }
        break;
    }
    case 3: { /* data URI */
        gsize len = 0;
        const guchar* data = p->bytes != NULL ? g_bytes_get_data(p->bytes, &len) : (const guchar*)"";
        gchar* b64 = g_base64_encode(data, len);
        static const gchar* const PREFIX[] = {"data:image/png;base64,", "data:image/x;charset=x;base64,",
                                              "data:image/png,", "data:text/plain;base64,", "data:image/png;base64",
                                              "DATA:image/png;base64,"};
        const gchar* prefix = GTK_SIDE_SOME(PREFIX);
        gchar* uri = g_strconcat(prefix, b64, NULL);
        GdkPixbuf* pix = CALL(pixbuf_from_data_uri)(gtk_side_pick(20) == 0 ? NULL : uri, max);
        g_string_append_printf(s, "data_uri %s%s max %d:", prefix, p->path, max);
        describe_pixbuf(s, pix);
        if (pix != NULL) g_object_unref(pix);
        g_free(uri);
        g_free(b64);
        break;
    }
    case 4: { /* first bytes */
        gsize len = 0;
        const guint8* data = p->bytes != NULL ? g_bytes_get_data(p->bytes, &len) : (const guint8*)"";
        gsize n = MIN(len, (gsize)(gtk_side_pick(2) ? 5 + gtk_side_pick(3) : gtk_side_pick(14)));
        g_string_append_printf(s, "may_be_animated %s %zu: %d", p->path, n, CALL(file_may_be_animated)(data, n));
        for (gsize g = 5; g <= 7; g++) g_string_append_printf(s, " gif %zu: %d", g, CALL(file_may_be_animated)(GIF, g));
        break;
    }
    case 5: { /* local file */
        gboolean func = gtk_side_pick(2);
        CALL(image_file_set_func)(func ? remote_copy : NULL);
        gchar* local = CALL(image_file_local)(gtk_side_pick(10) == 0 ? NULL : p->path);
        g_string_append_printf(s, "local func %d %s: %s", func, p->path, local != NULL ? local : "(null)");
        g_free(local);
        CALL(image_file_set_func)(NULL);
        break;
    }
    case 6:
    case 7: { /* a texture, a fit image */
        GdkPixbuf* pix = CALL(pixbuf_from_file)(p->path, gtk_side_pick(2) ? 0 : 30);
        g_string_append_printf(s, "fit %s:", p->path);
        if (pix == NULL) {
            g_string_append(s, " no picture");
            GdkTexture* t = CALL(texture_new_for_pixbuf)(NULL);
            describe_texture(s, t);
            break;
        }
        GdkTexture* t = CALL(texture_new_for_pixbuf)(pix);
        describe_texture(s, t);
        gboolean with_view = gtk_side_pick(3) != 0;
        if (with_view) {
            gtk_text_view_set_left_margin(GTK_TEXT_VIEW(w->view), gtk_side_pick(20));
            gtk_text_view_set_right_margin(GTK_TEXT_VIEW(w->view), gtk_side_pick(20));
        }
        GdkPaintable* fit = CALL(fit_image_new)(t, with_view ? GTK_TEXT_VIEW(w->view) : NULL);
        g_string_append_printf(s, " view %d", with_view);
        describe_paintable(s, fit);
        if (fit != NULL) g_ptr_array_add(w->fits, fit);
        g_object_unref(t);
        g_object_unref(pix);
        break;
    }
    case 8: { /* the view resized */
        gint width = 10 + gtk_side_pick(80);
        gtk_widget_set_size_request(w->view, width, 40);
        gtk_side_settle(w->win);
        g_string_append_printf(s, "resized %d:", width);
        for (guint i = 0; i < w->fits->len; i++) describe_paintable(s, w->fits->pdata[i]);
        break;
    }
    default: { /* an animation, a render */
        if (w->fits->len == 0) {
            g_string_append(s, "no fit");
            break;
        }
        GdkPaintable* fit = w->fits->pdata[gtk_side_pick((gint)w->fits->len)];
        switch (gtk_side_pick(3)) {
        case 0:
            CALL(fit_image_expect_animation)((LookinFitImage*)fit);
            g_string_append(s, "expect");
            break;
        case 1: {
            GdkPixbuf* pix = gdk_pixbuf_new(GDK_COLORSPACE_RGB, FALSE, 8, 3, 3);
            gdk_pixbuf_fill(pix, 0x336699ff);
            GdkTexture* t = CALL(texture_new_for_pixbuf)(pix);
            CALL(fit_image_set_animation)((LookinFitImage*)fit, GDK_PAINTABLE(t));
            g_string_append(s, "animation");
            g_object_unref(t);
            g_object_unref(pix);
            break;
        }
        default:
            g_string_append(s, "render");
            break;
        }
        describe_paintable(s, fit);
        describe_render(s, fit, 1 + gtk_side_pick(50), 1 + gtk_side_pick(50));
        break;
    }
    }
    /* Each side has its own directory */
    gchar** parts = g_strsplit(s->str, w->dir, -1);
    gchar* text = g_strjoinv("DIR", parts);
    g_strfreev(parts);
    /* The old C's functions are renamed c_<name> */
    g_string_replace(gtk_side_log, " c_", " ", 0);
    gchar* label = g_strdup_printf("round %u step %u", round, k);
    gtk_side_record(label, text);
    g_free(text);
    g_free(label);
    g_string_free(s, TRUE);
}

static void run(guint rounds) {
    for (guint round = 0; round < rounds; round++) {
        World w = {0};
        w.dir = g_dir_make_tmp("image-utils-XXXXXX", NULL);
        w.pictures = g_ptr_array_new_with_free_func(picture_free);
        w.fits = g_ptr_array_new_with_free_func(g_object_unref);
        add_random_pictures(&w);
        w.win = gtk_window_new();
        w.view = gtk_text_view_new();
        gtk_widget_set_size_request(w.view, 10 + gtk_side_pick(80), 40);
        gtk_window_set_child(GTK_WINDOW(w.win), w.view);
        gtk_window_present(GTK_WINDOW(w.win));
        gtk_side_settle(w.win);
        guint steps = 4 + gtk_side_pick(14);
        for (guint k = 0; k < steps; k++) step(&w, round, k);
        g_ptr_array_unref(w.fits);
        gtk_window_destroy(GTK_WINDOW(w.win));
        gtk_side_settle_for(NULL, 0);
        g_ptr_array_unref(w.pictures);
        gtk_side_remove_tree(w.dir);
        g_free(w.dir);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "image_utils", run);
}
