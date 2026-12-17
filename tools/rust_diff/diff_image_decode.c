/* Differential test of image_decode (tools/rust_difftest.sh
 * src/media/image_decode.c), on the frame of gtk_side.h.
 *
 * Each round, a directory of pictures: PNGs of random sizes (some larger
 * than the box, to be fitted), JPEGs with an EXIF orientation (1 to 8) and
 * a camera make, a camera RAW (.cr2: a TIFF with its EXIF and an embedded
 * JPEG preview), an animated GIF, damaged files, heads of formats with no
 * loader (AVIF, HEIC, JPEG XL, WebP), a missing file. Random steps, each
 * ended by waiting until every request is done:
 * - one to four requests (image_decode_async()) for random files and
 *   sizes (fitted or 1:1, boxes small and large; at most one zoomed per
 *   step, the kept image being shared by the workers), with no
 *   cancellable, a live one, or one cancelled at once; some for the same
 *   file and size (one decoding shared, the last request taking the
 *   animation);
 * - a prefetch of random files (image_decode_prefetch()), then the step
 *   waits for the decodings it started (they fill the cache);
 * - a file rewritten (other pixels: the cache must see the change) or
 *   removed;
 * - image_decode_whole() on a random file.
 * Compared after each step: per request (in the order they were made),
 * whether it was answered, the fields of what it got (message, format,
 * size, sizes, fitted, details, the texture's size and a hash of its
 * pixels, the animation's size), and that its destroy ran once; every
 * message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "media/image_decode.h"
#include "gif_writer.h"
#include "gtk_side.h"

#include <glib/gstdio.h>
#include <string.h>

void c_image_decode_async(const gchar* path, const gchar* name, const ImageDecodeSize* size,
                          GCancellable* cancellable, ImageDecodeReady ready, gpointer user_data,
                          GDestroyNotify destroy);
void c_image_decode_prefetch(const gchar* const* paths, const ImageDecodeSize* size);
GdkTexture* c_image_decode_whole(const gchar* path);
void c_image_decoded_free(ImageDecoded* decoded);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)
#define PICK(list) (list)[gtk_side_pick(G_N_ELEMENTS(list))]

typedef struct {
    gchar* dir;
    GPtrArray* files; /* gchar* paths */
    guint version;    /* rewrites */
} World;

typedef struct {
    guint id;
    gchar* result; /* what the request got, or NULL */
    gint destroyed;
} Request;

static GPtrArray* requests; /* Request*, of the step */
static guint pending;       /* requests not destroyed */

static guint32 hash_bytes(const guchar* data, gsize len) {
    guint32 h = 2166136261u;
    for (gsize i = 0; i < len; i++) h = (h ^ data[i]) * 16777619u;
    return h;
}

static void describe_texture(GString* s, GdkTexture* t) {
    gint w = gdk_texture_get_width(t);
    gint h = gdk_texture_get_height(t);
    guchar* px = g_malloc((gsize)w * h * 4);
    gdk_texture_download(t, px, (gsize)w * 4);
    g_string_append_printf(s, " texture %dx%d hash %08x", w, h, hash_bytes(px, (gsize)w * h * 4));
    g_free(px);
}

static void on_ready(ImageDecoded* d, gpointer data) {
    Request* rq = data;
    GString* s = g_string_new(NULL);
    g_string_append_printf(s, "error [%s] fmt [%s] size [%s] orig %dx%d target %dx%d fitted %d",
                           d->error_msg ? d->error_msg : "-", d->fmt_upper ? d->fmt_upper : "-",
                           d->size_str ? d->size_str : "-", d->orig_w, d->orig_h, d->target_w, d->target_h,
                           d->is_fitted);
    for (gint i = 0; d->details != NULL && d->details[i] != NULL; i++) {
        g_string_append_printf(s, " detail [%s]", d->details[i]);
    }
    if (d->texture != NULL) describe_texture(s, d->texture);
    if (d->animation != NULL) {
        GdkPaintable* p = lookin_animation_new(d->animation); /* takes the frames */
        d->animation = NULL;
        g_string_append_printf(s, " animation %dx%d", gdk_paintable_get_intrinsic_width(p),
                               gdk_paintable_get_intrinsic_height(p));
        g_object_unref(p);
    }
    if (rq->result != NULL) g_string_append(s, " ANSWERED TWICE");
    g_free(rq->result);
    rq->result = g_string_free(s, FALSE);
    CALL(image_decoded_free)(d);
}

static void on_destroy(gpointer data) {
    Request* rq = data;
    rq->destroyed++;
    pending--;
}

static void request_free(gpointer data) {
    Request* rq = data;
    g_free(rq->result);
    g_free(rq);
}

/* --- Pictures --- */

static void write_file(const gchar* path, const guint8* data, gsize len) {
    g_file_set_contents(path, (const gchar*)data, (gssize)len, NULL);
}

static GdkPixbuf* random_pixbuf(gint w, gint h) {
    GdkPixbuf* pix = gdk_pixbuf_new(GDK_COLORSPACE_RGB, gtk_side_pick(3) == 0, 8, w, h);
    gdk_pixbuf_fill(pix, ((guint32)gtk_side_pick(1 << 24) << 8) | 0xff);
    /* A few stripes, so the orientation shows */
    gint rs = gdk_pixbuf_get_rowstride(pix);
    gint nc = gdk_pixbuf_get_n_channels(pix);
    guchar* px = gdk_pixbuf_get_pixels(pix);
    for (gint y = 0; y < h; y++) {
        for (gint x = 0; x < MIN(w, 1 + y % 7); x++) px[y * rs + x * nc] = (guchar)(x * 37 + y);
    }
    return pix;
}

static GByteArray* saved(GdkPixbuf* pix, const gchar* type) {
    gchar* buf = NULL;
    gsize len = 0;
    gdk_pixbuf_save_to_buffer(pix, &buf, &len, type, NULL, NULL);
    GByteArray* a = g_byte_array_new();
    g_byte_array_append(a, (const guint8*)buf, (guint)len);
    g_free(buf);
    return a;
}

static void put16(GByteArray* a, guint v) {
    guint8 b[2] = {(guint8)v, (guint8)(v >> 8)};
    g_byte_array_append(a, b, 2);
}

static void put32(GByteArray* a, guint32 v) {
    guint8 b[4] = {(guint8)v, (guint8)(v >> 8), (guint8)(v >> 16), (guint8)(v >> 24)};
    g_byte_array_append(a, b, 4);
}

static void entry(GByteArray* a, guint tag, guint type, guint32 count, guint32 value) {
    put16(a, tag);
    put16(a, type);
    put32(a, count);
    if (type == 3 && count == 1) {
        put16(a, value);
        put16(a, 0);
    } else {
        put32(a, value);
    }
}

/* A little-endian TIFF: orientation, make, and an embedded JPEG (jpeg_len
 * 0: none) appended after it */
static GByteArray* tiff(gint orientation, const gchar* make, gsize jpeg_len) {
    GByteArray* a = g_byte_array_new();
    g_byte_array_append(a, (const guint8*)"II*\0", 4);
    put32(a, 8);
    guint n = jpeg_len > 0 ? 4 : 2;
    guint32 data_at = 8 + 2 + n * 12 + 4;
    guint32 make_len = (guint32)strlen(make) + 1;
    put16(a, n);
    entry(a, 0x010F, 2, make_len, data_at);
    entry(a, 0x0112, 3, 1, (guint32)orientation);
    if (jpeg_len > 0) {
        entry(a, 0x0201, 4, 1, data_at + make_len);
        entry(a, 0x0202, 4, 1, (guint32)jpeg_len);
    }
    put32(a, 0);
    g_byte_array_append(a, (const guint8*)make, make_len);
    return a;
}

/* A JPEG with an APP1 EXIF segment (orientation, make) */
static GByteArray* jpeg_with_exif(GdkPixbuf* pix, gint orientation) {
    GByteArray* jpeg = saved(pix, "jpeg");
    GByteArray* t = tiff(orientation, GTK_SIDE_SOME(((const gchar*[]){"Canon", "NIKON CORPORATION", "x"})), 0);
    GByteArray* a = g_byte_array_new();
    g_byte_array_append(a, jpeg->data, 2); /* SOI */
    guint8 app1[4] = {0xFF, 0xE1, (guint8)((t->len + 8) >> 8), (guint8)(t->len + 8)};
    g_byte_array_append(a, app1, 4);
    g_byte_array_append(a, (const guint8*)"Exif\0\0", 6);
    g_byte_array_append(a, t->data, t->len);
    g_byte_array_append(a, jpeg->data + 2, jpeg->len - 2);
    g_byte_array_unref(jpeg);
    g_byte_array_unref(t);
    return a;
}

static void add(World* w, const gchar* name, GByteArray* a) {
    gchar* path = g_build_filename(w->dir, name, NULL);
    if (a != NULL) write_file(path, a->data, a->len);
    g_ptr_array_add(w->files, path);
}

static gint SIZES[] = {1, 3, 40, 120, 333, 700, 900, 1500};

static void make_files(World* w) {
    gint n = 1 + gtk_side_pick(3);
    for (gint i = 0; i < n; i++) {
        GdkPixbuf* pix = random_pixbuf(PICK(SIZES), PICK(SIZES));
        GByteArray* a = saved(pix, "png");
        gchar* name = g_strdup_printf("p%d.png", i);
        add(w, name, a);
        g_free(name);
        g_byte_array_unref(a);
        g_object_unref(pix);
    }
    n = 1 + gtk_side_pick(3);
    for (gint i = 0; i < n; i++) {
        GdkPixbuf* pix = random_pixbuf(PICK(SIZES), PICK(SIZES));
        GByteArray* a = jpeg_with_exif(pix, 1 + gtk_side_pick(8));
        gchar* name = g_strdup_printf("j%d.jpg", i);
        add(w, name, a);
        g_free(name);
        g_byte_array_unref(a);
        g_object_unref(pix);
    }
    { /* A camera RAW with its preview */
        GdkPixbuf* pix = random_pixbuf(PICK(SIZES), PICK(SIZES));
        GByteArray* jpeg = saved(pix, "jpeg");
        GByteArray* a = tiff(1 + gtk_side_pick(8), "Canon", jpeg->len);
        g_byte_array_append(a, jpeg->data, jpeg->len);
        add(w, gtk_side_pick(4) == 0 ? "r.png" : "r.cr2", a);
        g_byte_array_unref(a);
        g_byte_array_unref(jpeg);
        g_object_unref(pix);
    }
    { /* An animated GIF (or a still one) */
        guint gw = 1 + gtk_side_pick(60), gh = 1 + gtk_side_pick(60);
        GByteArray* a = gif_begin(gw, gh, gtk_side_pick(2) ? 0 : -1);
        guint frames = 1 + gtk_side_pick(3);
        for (guint k = 0; k < frames; k++) {
            guint8* idx = g_malloc((gsize)gw * gh);
            for (guint i = 0; i < gw * gh; i++) idx[i] = (guint8)gtk_side_pick(4);
            gif_frame(a, 0, 0, gw, gh, idx, 0, -1, 2);
            g_free(idx);
        }
        GBytes* b = gif_finish(a);
        gsize len = 0;
        const guint8* data = g_bytes_get_data(b, &len);
        GByteArray* copy = g_byte_array_new();
        g_byte_array_append(copy, data, (guint)len);
        add(w, "a.gif", copy);
        g_byte_array_unref(copy);
        g_bytes_unref(b);
    }
    { /* A damaged PNG, a cut JPEG, heads with no loader, a raw with no preview */
        GByteArray* a = g_byte_array_new();
        g_byte_array_append(a, (const guint8*)"\x89PNG\r\n\x1a\nxxxxxxxx", 16);
        add(w, "bad.png", a);
        g_byte_array_unref(a);
        GdkPixbuf* pix = random_pixbuf(40, 30);
        a = saved(pix, "jpeg");
        g_byte_array_set_size(a, a->len / 2);
        add(w, "cut.jpg", a);
        g_byte_array_unref(a);
        g_object_unref(pix);
        static const gchar* const HEADS[] = {"\0\0\0\x1c" "ftypavif" "xxxxxxxxxxxxxxxx",
                                             "\0\0\0\x1c" "ftypheic" "xxxxxxxxxxxxxxxx",
                                             "\xff\x0a" "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxx",
                                             "RIFF\x10\0\0\0WEBPVP8 xxxxxxxxxxxxxxxx",
                                             "just text, not a picture at all"};
        gint k = gtk_side_pick(G_N_ELEMENTS(HEADS));
        a = g_byte_array_new();
        g_byte_array_append(a, (const guint8*)HEADS[k], 32);
        add(w, k == 4 ? "t.png" : "h.img", a);
        g_byte_array_unref(a);
        a = tiff(6, "Sony", 0);
        add(w, "n.nef", a);
        g_byte_array_unref(a);
    }
    add(w, "missing.png", NULL);
}

/* --- Steps --- */

static gdouble ZOOMS[] = {1.0, 1.0, 1.0, 0.5, 1.25, 1.5625, 3.0, 8.0};
static gint BOXES[] = {0, 50, 101, 141, 300, 640, 1000, 2400};

static ImageDecodeSize random_size(gboolean zoom_ok) {
    ImageDecodeSize size = {
        .render_raw = gtk_side_pick(4) == 0,
        .zoom = zoom_ok ? PICK(ZOOMS) : 1.0,
        .box_w = PICK(BOXES),
        .box_h = PICK(BOXES),
    };
    return size;
}

static const gchar* random_file(World* w) {
    return w->files->pdata[gtk_side_pick((gint)w->files->len)];
}

/* Until every request is done, and the prefetch's decodings with them */
static void settle(void) {
    gint64 end = g_get_monotonic_time() + 30 * G_USEC_PER_SEC;
    while (pending > 0 && g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(500);
    }
    /* The prefetch's: answered to nobody; a little time for them */
    gtk_side_wait(NULL, 0);
}

/* The last request answered from a file, and the last zoomed one: a
 * rewrite step may rewrite that file and ask again (the cache's stamp, the
 * kept image's size) */
static gchar* last_path[2];
static ImageDecodeSize last_size[2];

static void request(const gchar* path, const ImageDecodeSize* size, gint how, GString* s) {
    Request* rq = g_new0(Request, 1);
    rq->id = requests->len;
    g_ptr_array_add(requests, rq);
    GCancellable* cancellable = NULL;
    if (how >= 1) cancellable = g_cancellable_new();
    if (how == 3) g_cancellable_cancel(cancellable);
    gchar* name = g_path_get_basename(path);
    pending++;
    CALL(image_decode_async)(path, name, size, cancellable, on_ready, rq, on_destroy);
    g_string_append_printf(s, " [request %u %s raw %d zoom %.4f box %dx%d cancel %d]", rq->id, name,
                           size->render_raw, size->zoom, size->box_w, size->box_h, how);
    g_free(name);
    if (cancellable != NULL) g_object_unref(cancellable);
    if (how != 3) {
        gint k = size->zoom != 1.0;
        if (last_path[k] != path) {
            g_free(last_path[k]);
            last_path[k] = g_strdup(path);
        }
        last_size[k] = *size;
    }
}

static void requests_step(World* w, GString* s) {
    gint n = 1 + gtk_side_pick(4);
    gboolean zoomed = FALSE;
    const gchar* path = NULL;
    ImageDecodeSize size = {0};
    for (gint i = 0; i < n; i++) {
        if (path == NULL || gtk_side_pick(3) != 0) {
            path = random_file(w);
            size = random_size(!zoomed);
            if (size.zoom != 1.0) zoomed = TRUE;
        }
        request(path, &size, gtk_side_pick(4), s);
    }
    settle();
}

static void prefetch_step(World* w, GString* s) {
    gint n = gtk_side_pick(4);
    const gchar** paths = g_new0(const gchar*, n + 1);
    g_string_append(s, " [prefetch");
    for (gint i = 0; i < n; i++) {
        paths[i] = random_file(w);
        gchar* base = g_path_get_basename(paths[i]);
        g_string_append_printf(s, " %s", base);
        g_free(base);
    }
    ImageDecodeSize size = random_size(FALSE);
    gboolean none = gtk_side_pick(5) == 0;
    CALL(image_decode_prefetch)(none ? NULL : paths, &size);
    g_string_append_printf(s, "%s raw %d box %dx%d]", none ? " (none)" : "", size.render_raw, size.box_w, size.box_h);
    /* The decodings ahead run while the step waits */
    gtk_side_wait(NULL, 300);
    /* Then some of the same images asked for: from the cache, or joining
     * their decoding */
    for (gint i = 0; i < n; i++) {
        if (gtk_side_pick(2) == 0) continue;
        Request* rq = g_new0(Request, 1);
        rq->id = requests->len;
        g_ptr_array_add(requests, rq);
        gchar* name = g_path_get_basename(paths[i]);
        pending++;
        CALL(image_decode_async)(paths[i], name, &size, NULL, on_ready, rq, on_destroy);
        g_string_append_printf(s, " [request %u %s]", rq->id, name);
        g_free(name);
    }
    g_free(paths);
    settle();
}

static void rewrite_step(World* w, GString* s) {
    gint again = gtk_side_pick(3); /* 0, 1: the last (zoomed) request's file, asked again */
    if (again < 2 && last_path[again] == NULL) again = 2;
    const gchar* path = again < 2 ? last_path[again] : random_file(w);
    gchar* base = g_path_get_basename(path);
    if (again == 2 && gtk_side_pick(4) == 0) {
        g_remove(path);
        g_string_append_printf(s, " [removed %s]", base);
    } else {
        GdkPixbuf* pix = random_pixbuf(PICK(SIZES), PICK(SIZES));
        GByteArray* a = g_str_has_suffix(base, ".jpg") ? jpeg_with_exif(pix, 1 + gtk_side_pick(8)) : saved(pix, "png");
        write_file(path, a->data, a->len);
        g_byte_array_unref(a);
        g_object_unref(pix);
        g_string_append_printf(s, " [rewritten %s]", base);
        if (again < 2) {
            gchar* p = g_strdup(path);
            ImageDecodeSize size = last_size[again];
            request(p, &size, 0, s);
            settle();
            g_free(p);
        }
    }
    w->version++;
    g_free(base);
}

static void whole_step(World* w, GString* s) {
    const gchar* path = random_file(w);
    gchar* base = g_path_get_basename(path);
    GdkTexture* t = CALL(image_decode_whole)(path);
    g_string_append_printf(s, " [whole %s:", base);
    if (t != NULL) {
        describe_texture(s, t);
        g_object_unref(t);
    } else {
        g_string_append(s, " none");
    }
    g_string_append(s, "]");
    g_free(base);
}

static void step(World* w, guint round, guint k) {
    requests = g_ptr_array_new_with_free_func(request_free);
    GString* s = g_string_new(NULL);
    switch (gtk_side_pick(8)) {
    case 0:
    case 1:
    case 2:
    case 3: requests_step(w, s); break;
    case 4:
    case 5: prefetch_step(w, s); break;
    case 6: rewrite_step(w, s); break;
    default: whole_step(w, s); break;
    }
    for (guint i = 0; i < requests->len; i++) {
        Request* rq = requests->pdata[i];
        g_string_append_printf(s, "\n  %u: %s destroyed %d", rq->id, rq->result ? rq->result : "(not answered)",
                               rq->destroyed);
    }
    g_string_replace(gtk_side_log, " c_", " ", 0);
    gchar* label = g_strdup_printf("round %u step %u", round, k);
    gtk_side_record(label, s->str);
    g_free(label);
    g_string_free(s, TRUE);
    g_ptr_array_unref(requests);
    requests = NULL;
}

static void run(guint rounds) {
    for (guint round = 0; round < rounds; round++) {
        World w = {0};
        w.dir = g_dir_make_tmp("image-decode-XXXXXX", NULL);
        w.files = g_ptr_array_new_with_free_func(g_free);
        make_files(&w);
        guint steps = 4 + gtk_side_pick(10);
        for (guint k = 0; k < steps; k++) step(&w, round, k);
        /* The prefetch's decodings end before the files go */
        ImageDecodeSize size = random_size(FALSE);
        CALL(image_decode_prefetch)(NULL, &size);
        gtk_side_wait(NULL, 200);
        g_ptr_array_unref(w.files);
        g_clear_pointer(&last_path[0], g_free);
        g_clear_pointer(&last_path[1], g_free);
        gtk_side_remove_tree(w.dir);
        g_free(w.dir);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "image_decode", run);
}
