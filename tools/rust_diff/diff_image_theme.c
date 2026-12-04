/* Differential test: old C image_theme (c_*) vs the Rust port */
#include "theme/image_theme.h"

#include <stdio.h>
#include <string.h>

gboolean c_image_theme_derive(const guint8* pixels, gint width, gint height, gint rowstride, gint channels,
                              ImageTheme* out);
gdouble c_image_theme_contrast(const gchar* a, const gchar* b);

static GRand* rnd;
static gint R(gint n) { return g_rand_int_range(rnd, 0, n); }
static gint failures;

static void same(const gchar* what, gchar* c, gchar* r) {
    if (g_strcmp0(c, r) != 0 && failures++ < 5) printf("DIFF %s\n  C:    %s\n  Rust: %s\n", what, c, r);
    g_free(c);
    g_free(r);
}

static gchar* dump(gboolean ok, const ImageTheme* t) {
    GString* s = g_string_new(NULL);
    g_string_append_printf(s, "%d dark=%d", ok, t->dark);
    for (gint i = 0; i < PAL_COUNT; i++) g_string_append_printf(s, " %d:%.8s", i, t->colors[i]);
    return g_string_free(s, FALSE);
}

int main(int argc, char** argv) {
    gint iters = argc > 1 ? atoi(argv[1]) : 3000;
    rnd = g_rand_new_with_seed(argc > 2 ? atoi(argv[2]) : 42);
    gint ok = 0;
    for (gint it = 0; it < iters; it++) {
        gint w = R(4) ? 1 + R(60) : 1 + R(700);
        gint h = R(4) ? 1 + R(60) : 1 + R(500);
        gint ch = R(2) ? 3 : 4;
        gint stride = w * ch + R(3) * R(8);
        if (R(30) == 0) stride = w * ch - 1;
        gsize size = (gsize)stride * h;
        guint8* px = g_malloc(size + 8);
        /* a few base colours with noise, or pure noise */
        gint nbase = 1 + R(6);
        guint8 base[6][4];
        for (gint b = 0; b < nbase; b++)
            for (gint k = 0; k < 4; k++) base[b][k] = (guint8)(R(3) ? R(256) : (R(2) ? 0 : 255));
        gint noise = R(4) == 0 ? 256 : R(40);
        for (gsize i = 0; i + ch <= size; i += ch) {
            guint8* b = base[R(4) ? 0 : R(nbase)];
            for (gint k = 0; k < ch; k++) {
                gint v = b[k] + (noise ? R(noise) - noise / 2 : 0);
                px[i + k] = (guint8)CLAMP(v, 0, 255);
            }
        }
        ImageTheme tc, tr;
        memset(&tc, 0x55, sizeof tc);
        memset(&tr, 0x55, sizeof tr);
        const guint8* p = R(100) ? px : NULL;
        gint wc = R(100) ? w : 0;
        gboolean bc = c_image_theme_derive(p, wc, h, stride, R(100) ? ch : 2, &tc);
        /* same arguments for both: redo the draws */
        (void)bc;
        memset(&tc, 0x55, sizeof tc);
        bc = c_image_theme_derive(p, wc, h, stride, ch, &tc);
        gboolean br = image_theme_derive(p, wc, h, stride, ch, &tr);
        ok += bc;
        same("derive", dump(bc, &tc), dump(br, &tr));
        for (gint k = 0; k < 20; k++) {
            gint a = R(PAL_COUNT), b = R(PAL_COUNT);
            same("contrast", g_strdup_printf("%.17g", c_image_theme_contrast(tc.colors[a], tc.colors[b])),
                 g_strdup_printf("%.17g", image_theme_contrast(tc.colors[a], tc.colors[b])));
        }
        g_free(px);
    }
    static const gchar* C[] = { "#fff", "#FFF", "#123456", "#12345", "red", "", "#abcdeg", "#AbCdEf", NULL };
    for (guint i = 0; i < G_N_ELEMENTS(C); i++)
        for (guint j = 0; j < G_N_ELEMENTS(C); j++)
            same("contrast fixed", g_strdup_printf("%.17g", c_image_theme_contrast(C[i], C[j])),
                 g_strdup_printf("%.17g", image_theme_contrast(C[i], C[j])));
    printf("%d iterations, %d differences (%d themes)\n", iters, failures, ok);
    return failures != 0;
}
