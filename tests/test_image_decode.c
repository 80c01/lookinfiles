/* Unit tests of image_decode (rust/lookin/src/media/image_decode.rs): a
 * picture decoded at its size or fitted to a box, zoomed (and again from
 * the kept image), turned upright from its EXIF orientation with its
 * details, a camera RAW's embedded preview, the message for a format with
 * no loader, a cancelled request not answered, two requests sharing one
 * decoding (the last one taking the animation), a rewritten file decoded
 * again, a prefetch, image_decode_whole(). */
#include "media/image_decode.h"
#include "../tools/rust_diff/gif_writer.h"

#include <glib/gstdio.h>
#include <string.h>

static gchar* dir;

typedef struct {
    ImageDecoded* got;
    gint answered;
    gint destroyed;
} Request;

static void on_ready(ImageDecoded* d, gpointer data) {
    Request* rq = data;
    rq->got = d;
    rq->answered++;
}

static void on_destroy(gpointer data) {
    ((Request*)data)->destroyed++;
}

static void wait_for(Request* rq) {
    gint64 end = g_get_monotonic_time() + 20 * G_USEC_PER_SEC;
    while (rq->destroyed == 0 && g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(500);
    }
    g_assert_cmpint(rq->destroyed, ==, 1);
}

static void request_clear(Request* rq) {
    image_decoded_free(rq->got);
    memset(rq, 0, sizeof(*rq));
}

static void decode(const gchar* path, ImageDecodeSize size, Request* rq) {
    gchar* name = g_path_get_basename(path);
    image_decode_async(path, name, &size, NULL, on_ready, rq, on_destroy);
    g_free(name);
    wait_for(rq);
    g_assert_cmpint(rq->answered, ==, 1);
    g_assert_nonnull(rq->got);
}

static gchar* write_file(const gchar* name, const guint8* data, gsize len) {
    gchar* path = g_build_filename(dir, name, NULL);
    g_assert_true(g_file_set_contents(path, (const gchar*)data, (gssize)len, NULL));
    return path;
}

/* w x h, left half red, right half blue */
static GdkPixbuf* halves(gint w, gint h) {
    GdkPixbuf* pix = gdk_pixbuf_new(GDK_COLORSPACE_RGB, FALSE, 8, w, h);
    gint rs = gdk_pixbuf_get_rowstride(pix);
    guchar* px = gdk_pixbuf_get_pixels(pix);
    for (gint y = 0; y < h; y++) {
        for (gint x = 0; x < w; x++) {
            guchar* p = px + y * rs + x * 3;
            p[0] = x < w / 2 ? 255 : 0;
            p[1] = 0;
            p[2] = x < w / 2 ? 0 : 255;
        }
    }
    return pix;
}

static GByteArray* saved(GdkPixbuf* pix, const gchar* type) {
    gchar* buf = NULL;
    gsize len = 0;
    g_assert_true(gdk_pixbuf_save_to_buffer(pix, &buf, &len, type, NULL, NULL));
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

/* A little-endian TIFF: make "Canon", orientation, and the offset and
 * length of a JPEG appended after it (jpeg_len 0: none) */
static GByteArray* tiff(gint orientation, gsize jpeg_len) {
    GByteArray* a = g_byte_array_new();
    g_byte_array_append(a, (const guint8*)"II*\0", 4);
    put32(a, 8);
    guint n = jpeg_len > 0 ? 4 : 2;
    guint32 data_at = 8 + 2 + n * 12 + 4;
    put16(a, n);
    put16(a, 0x010F); /* make */
    put16(a, 2);
    put32(a, 6);
    put32(a, data_at);
    put16(a, 0x0112); /* orientation */
    put16(a, 3);
    put32(a, 1);
    put16(a, (guint)orientation);
    put16(a, 0);
    if (jpeg_len > 0) {
        put16(a, 0x0201);
        put16(a, 4);
        put32(a, 1);
        put32(a, data_at + 6);
        put16(a, 0x0202);
        put16(a, 4);
        put32(a, 1);
        put32(a, (guint32)jpeg_len);
    }
    put32(a, 0);
    g_byte_array_append(a, (const guint8*)"Canon", 6);
    return a;
}

/* The pixel at x, y of a texture: 'r', 'b' or '?' */
static gchar color_at(GdkTexture* t, gint x, gint y) {
    gint w = gdk_texture_get_width(t);
    guchar* px = g_malloc((gsize)w * gdk_texture_get_height(t) * 4);
    gdk_texture_download(t, px, (gsize)w * 4);
    guchar* p = px + ((gsize)y * w + x) * 4; /* BGRA */
    gchar c = p[2] > 200 && p[0] < 60 ? 'r' : p[0] > 200 && p[2] < 60 ? 'b' : '?';
    g_free(px);
    return c;
}

static void test_png(void) {
    GdkPixbuf* pix = halves(40, 20);
    GByteArray* a = saved(pix, "png");
    gchar* path = write_file("a.png", a->data, a->len);
    Request rq = {0};
    /* Smaller than the box: as it is */
    decode(path, (ImageDecodeSize){FALSE, 1.0, 800, 600}, &rq);
    g_assert_null(rq.got->error_msg);
    g_assert_cmpstr(rq.got->fmt_upper, ==, "PNG");
    g_assert_cmpint(rq.got->orig_w, ==, 40);
    g_assert_cmpint(rq.got->target_w, ==, 40);
    g_assert_false(rq.got->is_fitted);
    g_assert_null(rq.got->details);
    g_assert_cmpint(gdk_texture_get_width(rq.got->texture), ==, 40);
    g_assert_cmpint(color_at(rq.got->texture, 2, 2), ==, 'r');
    request_clear(&rq);
    /* 400 x 200 in a box of 240 x 170: at most 200 x 50 (the box less 40
     * and 120), so a quarter: 100 x 50 */
    GdkPixbuf* big_pix = halves(400, 200);
    GByteArray* big_png = saved(big_pix, "png");
    gchar* big = write_file("big.png", big_png->data, big_png->len);
    decode(big, (ImageDecodeSize){FALSE, 1.0, 240, 170}, &rq);
    g_assert_true(rq.got->is_fitted);
    g_assert_cmpint(rq.got->target_w, ==, 100);
    g_assert_cmpint(rq.got->target_h, ==, 50);
    request_clear(&rq);
    /* A narrow box (100 and less) is taken as 700 wide: 40 x 20 is as it is */
    decode(path, (ImageDecodeSize){FALSE, 1.0, 60, 150}, &rq);
    g_assert_false(rq.got->is_fitted);
    request_clear(&rq);
    g_free(big);
    g_byte_array_unref(big_png);
    g_object_unref(big_pix);
    /* A small box (100 and less): fitted to 700 x 500, so 1:1 here */
    decode(path, (ImageDecodeSize){FALSE, 1.0, 100, 100}, &rq);
    g_assert_false(rq.got->is_fitted);
    request_clear(&rq);
    /* Zoomed twice: decoded whole and kept, then scaled from it */
    decode(path, (ImageDecodeSize){TRUE, 2.0, 60, 150}, &rq);
    g_assert_cmpint(rq.got->target_w, ==, 80);
    g_assert_cmpint(rq.got->target_h, ==, 40);
    g_assert_cmpint(color_at(rq.got->texture, 70, 5), ==, 'b');
    request_clear(&rq);
    decode(path, (ImageDecodeSize){TRUE, 0.5, 60, 150}, &rq);
    g_assert_cmpint(rq.got->target_w, ==, 20);
    request_clear(&rq);
    /* Rewritten: blue on the left now, the cache sees the change */
    g_object_unref(pix);
    pix = halves(40, 20);
    GdkPixbuf* flipped = gdk_pixbuf_flip(pix, TRUE);
    GByteArray* b = saved(flipped, "png");
    g_free(write_file("a.png", b->data, b->len));
    decode(path, (ImageDecodeSize){FALSE, 1.0, 800, 600}, &rq);
    g_assert_cmpint(color_at(rq.got->texture, 2, 2), ==, 'b');
    request_clear(&rq);
    g_byte_array_unref(b);
    g_object_unref(flipped);
    g_object_unref(pix);
    g_byte_array_unref(a);
    g_free(path);
}

static void test_orientation(void) {
    /* A JPEG of 40 x 20, red on the left, orientation 6 (turn clockwise):
     * 20 x 40 upright, red on top */
    GdkPixbuf* pix = halves(40, 20);
    GByteArray* jpeg = saved(pix, "jpeg");
    GByteArray* t = tiff(6, 0);
    GByteArray* a = g_byte_array_new();
    g_byte_array_append(a, jpeg->data, 2);
    guint8 app1[4] = {0xFF, 0xE1, (guint8)((t->len + 8) >> 8), (guint8)(t->len + 8)};
    g_byte_array_append(a, app1, 4);
    g_byte_array_append(a, (const guint8*)"Exif\0\0", 6);
    g_byte_array_append(a, t->data, t->len);
    g_byte_array_append(a, jpeg->data + 2, jpeg->len - 2);
    gchar* path = write_file("o.jpg", a->data, a->len);
    Request rq = {0};
    decode(path, (ImageDecodeSize){FALSE, 1.0, 800, 600}, &rq);
    g_assert_cmpstr(rq.got->fmt_upper, ==, "JPEG");
    g_assert_cmpint(rq.got->orig_w, ==, 20);
    g_assert_cmpint(rq.got->orig_h, ==, 40);
    g_assert_cmpint(gdk_texture_get_width(rq.got->texture), ==, 20);
    g_assert_cmpint(color_at(rq.got->texture, 10, 3), ==, 'r');
    g_assert_cmpint(color_at(rq.got->texture, 10, 36), ==, 'b');
    g_assert_nonnull(rq.got->details);
    g_assert_nonnull(strstr(rq.got->details[0], "Canon"));
    request_clear(&rq);
    /* Fitted to the upright size: a box of 50 x 141 gives at most 700 x 21
     * (a narrow box is taken as 700 wide), so 20 x 40 times 21/40: 11 x 21 */
    decode(path, (ImageDecodeSize){FALSE, 1.0, 50, 141}, &rq);
    g_assert_true(rq.got->is_fitted);
    g_assert_cmpint(rq.got->target_w, ==, 11);
    g_assert_cmpint(rq.got->target_h, ==, 21);
    request_clear(&rq);
    GdkTexture* whole = image_decode_whole(path);
    g_assert_cmpint(gdk_texture_get_width(whole), ==, 20);
    g_assert_cmpint(color_at(whole, 10, 3), ==, 'r');
    g_object_unref(whole);

    /* A camera RAW: its embedded preview, turned upright */
    GByteArray* raw = tiff(6, jpeg->len);
    g_byte_array_append(raw, jpeg->data, jpeg->len);
    gchar* raw_path = write_file("r.cr2", raw->data, raw->len);
    decode(raw_path, (ImageDecodeSize){FALSE, 1.0, 800, 600}, &rq);
    g_assert_cmpstr(rq.got->fmt_upper, ==, "CR2 RAW (embedded preview)");
    g_assert_cmpint(rq.got->orig_w, ==, 20);
    g_assert_cmpint(color_at(rq.got->texture, 10, 3), ==, 'r');
    request_clear(&rq);
    whole = image_decode_whole(raw_path);
    g_assert_cmpint(gdk_texture_get_height(whole), ==, 40);
    g_object_unref(whole);

    g_byte_array_unref(raw);
    g_byte_array_unref(a);
    g_byte_array_unref(t);
    g_byte_array_unref(jpeg);
    g_object_unref(pix);
    g_free(path);
    g_free(raw_path);
}

static void test_errors(void) {
    static const guint8 AVIF[32] = {0, 0, 0, 0x1c, 'f', 't', 'y', 'p', 'a', 'v', 'i', 'f'};
    gchar* path = write_file("x.avif", AVIF, sizeof(AVIF));
    Request rq = {0};
    decode(path, (ImageDecodeSize){FALSE, 1.0, 800, 600}, &rq);
    g_assert_cmpstr(rq.got->error_msg, ==,
                    "[ x.avif: no image loader for AVIF is installed (package libavif-gdk-pixbuf) ]");
    g_assert_null(rq.got->texture);
    request_clear(&rq);
    g_free(path);
    path = write_file("t.png", (const guint8*)"plain text", 10);
    decode(path, (ImageDecodeSize){FALSE, 1.0, 800, 600}, &rq);
    g_assert_cmpstr(rq.got->error_msg, ==, "[ Cannot decode image: t.png ]");
    request_clear(&rq);
    g_assert_null(image_decode_whole(path));
    g_free(path);
}

static void test_requests(void) {
    /* An animated GIF: two requests share the decoding, the last one takes
     * the animation; a cancelled one is not answered */
    GByteArray* gif = gif_begin(6, 4, 0);
    for (guint k = 0; k < 2; k++) {
        guint8 idx[24];
        memset(idx, (gint)(1 + k), sizeof(idx));
        gif_frame(gif, 0, 0, 6, 4, idx, 0, -1, 2);
    }
    GBytes* bytes = gif_finish(gif);
    gsize len = 0;
    const guint8* data = g_bytes_get_data(bytes, &len);
    gchar* path = write_file("a.gif", data, len);
    g_bytes_unref(bytes);
    ImageDecodeSize size = {FALSE, 1.0, 800, 600};
    Request first = {0}, second = {0}, cancelled = {0};
    GCancellable* cancellable = g_cancellable_new();
    g_cancellable_cancel(cancellable);
    image_decode_async(path, "a.gif", &size, NULL, on_ready, &first, on_destroy);
    image_decode_async(path, "a.gif", &size, cancellable, on_ready, &cancelled, on_destroy);
    image_decode_async(path, "a.gif", &size, NULL, on_ready, &second, on_destroy);
    wait_for(&first);
    wait_for(&second);
    wait_for(&cancelled);
    g_assert_cmpint(cancelled.answered, ==, 0);
    g_assert_null(first.got->animation);
    g_assert_nonnull(second.got->animation);
    g_assert_cmpstr(first.got->fmt_upper, ==, "GIF");
    request_clear(&first);
    request_clear(&second);
    request_clear(&cancelled);
    g_object_unref(cancellable);

    /* A prefetch, then the same image asked for */
    GdkPixbuf* pix = halves(30, 10);
    GByteArray* a = saved(pix, "png");
    gchar* png = write_file("b.png", a->data, a->len);
    const gchar* paths[] = {png, NULL};
    image_decode_prefetch(paths, &size);
    decode(png, size, &first);
    g_assert_cmpint(first.got->target_w, ==, 30);
    request_clear(&first);
    image_decode_prefetch(NULL, &size);
    g_byte_array_unref(a);
    g_object_unref(pix);
    g_free(png);
    g_free(path);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    dir = g_dir_make_tmp("image-decode-XXXXXX", NULL);
    g_test_add_func("/image_decode/png", test_png);
    g_test_add_func("/image_decode/orientation", test_orientation);
    g_test_add_func("/image_decode/errors", test_errors);
    g_test_add_func("/image_decode/requests", test_requests);
    gint ret = g_test_run();
    GDir* d = g_dir_open(dir, 0, NULL);
    const gchar* name;
    while (d != NULL && (name = g_dir_read_name(d)) != NULL) {
        gchar* p = g_build_filename(dir, name, NULL);
        g_remove(p);
        g_free(p);
    }
    if (d != NULL) g_dir_close(d);
    g_rmdir(dir);
    g_free(dir);
    return ret;
}
