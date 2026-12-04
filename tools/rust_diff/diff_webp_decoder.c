/* Differential test: old C webp_decoder (c_*, git show <port>~1) vs the Rust
 * port. usage: run <variants> <seed> <file.webp>...: each file (still,
 * animated, lossy, lossless, alpha; see docs/rust-port-status.md for how
 * they are made) and <variants> random copies of it (cut, random bytes
 * damaged, frame durations, loop counts and canvas sizes overwritten, sizes
 * past WEBP_MAX_PIXELS) decoded by both: detection, decoder made or not,
 * size, frame and play counts, then every frame (made or not, delay, with
 * or without a delay pointer, checksum of the RGBA canvas); then random
 * 12-byte heads (some one byte off the magic) and empty bytes. Needs a build with WebP. */
#include "media/webp_decoder.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

gboolean c_webp_is_webp(const guint8* head, gsize len);
WebpDecoder* c_webp_decoder_new(GBytes* data);
void c_webp_decoder_free(WebpDecoder* webp);
gint c_webp_decoder_get_width(WebpDecoder* webp);
gint c_webp_decoder_get_height(WebpDecoder* webp);
guint c_webp_decoder_get_frame_count(WebpDecoder* webp);
guint c_webp_decoder_get_play_count(WebpDecoder* webp);
gboolean c_webp_decoder_next_frame(WebpDecoder* webp, guint* delay_ms);
const guint8* c_webp_decoder_get_canvas(WebpDecoder* webp);

static gint failures;
static glong compared, decoders, frames;

static void same(const gchar* what, const gchar* ctx, gchar* c, gchar* r) {
    compared++;
    if (g_strcmp0(c, r) != 0 && failures++ < 5) printf("DIFF %s %s\n  C:    %.600s\n  Rust: %.600s\n", what, ctx, c, r);
    g_free(c);
    g_free(r);
}

typedef struct {
    WebpDecoder* (*new_)(GBytes*);
    void (*free_)(WebpDecoder*);
    gint (*width)(WebpDecoder*);
    gint (*height)(WebpDecoder*);
    guint (*frame_count)(WebpDecoder*);
    guint (*play_count)(WebpDecoder*);
    gboolean (*next)(WebpDecoder*, guint*);
    const guint8* (*canvas)(WebpDecoder*);
} Api;

static const Api C_API = { c_webp_decoder_new, c_webp_decoder_free, c_webp_decoder_get_width,
                           c_webp_decoder_get_height, c_webp_decoder_get_frame_count, c_webp_decoder_get_play_count,
                           c_webp_decoder_next_frame, c_webp_decoder_get_canvas };
static const Api R_API = { webp_decoder_new, webp_decoder_free, webp_decoder_get_width, webp_decoder_get_height,
                           webp_decoder_get_frame_count, webp_decoder_get_play_count, webp_decoder_next_frame,
                           webp_decoder_get_canvas };

/* Everything one implementation says of the bytes; the delay pointer is
 * left out on the frames of `no_delay` (a bit mask) */
static gchar* run(const Api* api, GBytes* bytes, guint no_delay) {
    WebpDecoder* webp = api->new_(bytes);
    if (webp == NULL) return g_strdup("none");
    if (api == &R_API) decoders++;
    gint w = api->width(webp), h = api->height(webp);
    GString* s = g_string_new(NULL);
    g_string_append_printf(s, "%dx%d frames %u plays %u", w, h, api->frame_count(webp), api->play_count(webp));
    for (guint i = 0; i < 400; i++) {
        guint delay = 4242;
        gboolean ok = api->next(webp, (no_delay >> (i % 32)) & 1 ? NULL : &delay);
        g_string_append_printf(s, "\n%u: %d %u", i, ok, delay);
        if (!ok) break;
        if (api == &R_API) frames++;
        const guint8* canvas = api->canvas(webp);
        gchar* sum = canvas ? g_compute_checksum_for_data(G_CHECKSUM_SHA1, canvas, (gsize)w * (gsize)h * 4) : NULL;
        g_string_append_printf(s, " %s", sum ? sum : "no canvas");
        g_free(sum);
    }
    api->free_(webp);
    return g_string_free(s, FALSE);
}

static void one(const gchar* ctx, const guint8* data, gsize len, guint no_delay) {
    same("is_webp", ctx, g_strdup_printf("%d", c_webp_is_webp(data, len)), g_strdup_printf("%d", webp_is_webp(data, len)));
    GBytes* bytes = g_bytes_new(data, len);
    same("decode", ctx, run(&C_API, bytes, no_delay), run(&R_API, bytes, no_delay));
    g_bytes_unref(bytes);
}

static void put32(guint8* p, guint32 v) {
    for (gint i = 0; i < 4; i++) p[i] = (guint8)(v >> (8 * i));
}

static void put24(guint8* p, guint32 v) {
    for (gint i = 0; i < 3; i++) p[i] = (guint8)(v >> (8 * i));
}

/* A random change of a copy */
static void mutate(GRand* rnd, guint8* d, gsize* len) {
    gsize n = *len;
    switch (g_rand_int_range(rnd, 0, 6)) {
    case 0: /* cut */
        *len = (gsize)g_rand_int_range(rnd, 0, (gint)n + 1);
        break;
    case 1: /* random bytes past the RIFF header */
        for (gint k = g_rand_int_range(rnd, 1, 12); k > 0 && n > 12; k--) {
            d[g_rand_int_range(rnd, 12, (gint)n)] = (guint8)g_rand_int_range(rnd, 0, 256);
        }
        break;
    default: { /* a chunk field: VP8X canvas, ANIM loop count, ANMF duration and size */
        for (gsize p = 12; p + 8 <= n;) {
            guint32 size = d[p + 4] | d[p + 5] << 8 | d[p + 6] << 16 | (guint32)d[p + 7] << 24;
            gboolean hit = g_rand_int_range(rnd, 0, 2) == 0;
            if (hit && memcmp(d + p, "VP8X", 4) == 0 && p + 18 <= n) {
                guint32 big = g_rand_boolean(rnd) ? 8191 + (guint32)g_rand_int_range(rnd, 0, 8000) : (guint32)g_rand_int_range(rnd, 0, 40);
                put24(d + p + 12 + 3 * g_rand_int_range(rnd, 0, 2), big);
            } else if (hit && memcmp(d + p, "ANIM", 4) == 0 && p + 14 <= n) {
                d[p + 12] = (guint8)g_rand_int_range(rnd, 0, 256);
                d[p + 13] = (guint8)g_rand_int_range(rnd, 0, 3);
            } else if (hit && memcmp(d + p, "ANMF", 4) == 0 && p + 24 <= n) {
                if (g_rand_boolean(rnd)) put24(d + p + 20, (guint32)g_rand_int_range(rnd, 0, 40));
                else put24(d + p + 8 + 3 * g_rand_int_range(rnd, 0, 4), (guint32)g_rand_int_range(rnd, 0, 20));
            }
            if (size > n) break;
            p += 8 + size + (size & 1);
        }
        if (g_rand_int_range(rnd, 0, 4) == 0 && n >= 8) put32(d + 4, (guint32)g_rand_int_range(rnd, 0, (gint)n * 2));
        break;
    }
    }
}

int main(int argc, char** argv) {
    if (argc < 4) {
        fprintf(stderr, "usage: %s <variants> <seed> <file.webp>...\n", argv[0]);
        return 2;
    }
    gint variants = atoi(argv[1]);
    GRand* rnd = g_rand_new_with_seed((guint32)atoi(argv[2]));
    for (gint f = 3; f < argc; f++) {
        gchar* data = NULL;
        gsize len = 0;
        if (!g_file_get_contents(argv[f], &data, &len, NULL)) {
            fprintf(stderr, "cannot read %s\n", argv[f]);
            return 2;
        }
        one(argv[f], (const guint8*)data, len, 0);
        one(argv[f], (const guint8*)data, len, ~0u);
        /* fewer copies of a large file */
        gint n = len > 100000 ? variants / 50 + 1 : variants;
        for (gint v = 0; v < n; v++) {
            guint8* copy = g_memdup2(data, len);
            gsize copy_len = len;
            for (gint k = g_rand_int_range(rnd, 1, 4); k > 0; k--) mutate(rnd, copy, &copy_len);
            gchar* ctx = g_strdup_printf("%s variant %d", argv[f], v);
            one(ctx, copy, copy_len, g_rand_int(rnd));
            g_free(ctx);
            g_free(copy);
        }
        g_free(data);
    }
    one("empty", (const guint8*)"", 0, 0);
    for (gint i = 0; i < 20000; i++) {
        guint8 h[16];
        for (gsize k = 0; k < sizeof h; k++) h[k] = (guint8)g_rand_int_range(rnd, 0, 256);
        if (g_rand_boolean(rnd)) memcpy(h, "RIFF", 4);
        if (g_rand_boolean(rnd)) memcpy(h + 8, "WEBP", 4);
        if (g_rand_int_range(rnd, 0, 3) == 0) { /* one byte off the magic */
            gint at = g_rand_int_range(rnd, 0, 8);
            h[at < 4 ? at : at + 4] ^= (guint8)(1 << g_rand_int_range(rnd, 0, 8));
        }
        gsize len = (gsize)g_rand_int_range(rnd, 0, 17);
        same("is_webp", "random head", g_strdup_printf("%d", c_webp_is_webp(h, len)),
             g_strdup_printf("%d", webp_is_webp(h, len)));
    }
    printf("%d files, %ld decoders, %ld frames, %ld comparisons, %d differences\n", argc - 3, decoders, frames,
           compared, failures);
    return failures != 0;
}
