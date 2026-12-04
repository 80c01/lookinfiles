/* Differential test: old C exif (c_*) vs the Rust port */
#include "media/exif.h"

#include <locale.h>
#include <stdio.h>
#include <string.h>

ExifInfo* c_exif_parse_tiff(const guchar* data, gsize len);
ExifInfo* c_exif_parse(const guchar* data, gsize len);
ExifInfo* c_exif_read_file(const gchar* path);
void c_exif_info_free(ExifInfo* info);
gboolean c_exif_find_preview(const guchar* data, gsize len, gsize* offset, gsize* length);
gchar** c_exif_summary_lines(const ExifInfo* info);

static GRand* rnd;
static gint R(gint n) { return g_rand_int_range(rnd, 0, n); }
static gint failures;

static void same(const gchar* what, gchar* c, gchar* r) {
    if (g_strcmp0(c, r) != 0 && failures++ < 5) printf("DIFF %s\n  C:    %s\n  Rust: %s\n", what, c, r);
    g_free(c);
    g_free(r);
}

static gchar* dump(ExifInfo* i) {
    if (i == NULL) return g_strdup("NULL");
#define S(x) ((x) ? (x) : "NULL")
    return g_strdup_printf("%s|%s|%s|%s|%s|%s|%s|%d|%.17g|%.17g|%.17g|%d|%d|%d|%d|%.17g|%.17g|%d|%.17g", S(i->make),
                           S(i->model), S(i->lens), S(i->software), S(i->artist), S(i->copyright), S(i->date_taken),
                           i->orientation, i->exposure_time, i->f_number, i->focal_length, i->focal_length_35mm,
                           i->iso, i->flash, i->has_gps, i->latitude, i->longitude, i->has_altitude, i->altitude);
}

static gchar* lines(gchar** l) {
    gchar* s = g_strjoinv("\n", l);
    g_strfreev(l);
    return s;
}

/* A TIFF with random entries pointing near each other */
static GByteArray* random_tiff(void) {
    GByteArray* b = g_byte_array_new();
    gboolean be = R(2);
    static const gchar* HDR[] = { "II*\0", "MM\0*", "IIRO", "IIU\0", "XX\0\0" };
    g_byte_array_append(b, (const guint8*)HDR[R(5) == 0 ? R(5) : be], 4);
    gint size = 8 + R(600);
    g_byte_array_set_size(b, (guint)size);
    for (gint i = 4; i < size; i++) b->data[i] = (guint8)(R(3) ? R(256) : R(16));
#define W16(o, v) do { if ((o) + 2 <= size) { if (be) { b->data[o] = (v) >> 8; b->data[(o)+1] = (v) & 0xff; } else { b->data[o] = (v) & 0xff; b->data[(o)+1] = (v) >> 8; } } } while (0)
#define W32(o, v) do { if ((o) + 4 <= size) { guint32 _v = (v); for (gint _k = 0; _k < 4; _k++) b->data[(o) + (be ? 3 - _k : _k)] = (_v >> (8 * _k)) & 0xff; } } while (0)
    static const guint TAGS[] = { 0x010F, 0x0110, 0x0112, 0x0131, 0x0132, 0x013B, 0x8298, 0x8769, 0x8825, 0x829A,
                                  0x829D, 0x8827, 0x9003, 0x9209, 0x920A, 0xA405, 0xA434, 1, 2, 3, 4, 5, 6,
                                  0x0201, 0x0202, 0x0103, 0x0111, 0x0117, 0x014A };
    gint nifd = 1 + R(4);
    for (gint k = 0; k < nifd; k++) {
        gint off = k == 0 ? 8 : 8 + R(size);
        if (k == 0) W32(4, R(10) ? 8 : R(size + 10));
        gint n = R(14);
        W16(off, n);
        for (gint i = 0; i < n; i++) {
            gint e = off + 2 + i * 12;
            W16(e, TAGS[R(G_N_ELEMENTS(TAGS))]);
            W16(e + 2, R(14));
            W32(e + 4, R(4) ? R(12) : R(3) ? g_rand_int(rnd) : (guint32)R(size));
            W32(e + 8, R(3) ? 8 + R(size) : g_rand_int(rnd));
        }
        W32(off + 2 + n * 12, R(2) ? 8 + R(size) : 0);
    }
    /* a preview IFD: JPEGInterchangeFormat or a JPEG strip, maybe in a SubIFD */
    if (R(2) == 0) {
        gint off = 8 + R(size / 2);
        gint jpg = 8 + R(size - 9);
        gint sub = R(3) == 0;
        if (sub) {
            gint top = 8;
            W32(4, top);
            W16(top, 1);
            W16(top + 2, 0x014A);
            W16(top + 4, R(4) ? 4 : 9);
            W32(top + 6, 1);
            W32(top + 10, off);
        } else {
            W32(4, off);
        }
        gint strip = R(2);
        W16(off, 3);
        W16(off + 2, strip ? 0x0111 : 0x0201);
        W16(off + 4, R(5) ? 4 : R(2) ? 3 : 9);
        W32(off + 6, 1);
        W32(off + 10, R(8) ? jpg : g_rand_int(rnd));
        W16(off + 14, strip ? 0x0117 : 0x0202);
        W16(off + 16, 4);
        W32(off + 18, 1);
        W32(off + 22, R(6) ? (guint32)R(size - jpg + 3) : g_rand_int(rnd));
        W16(off + 26, 0x0103);
        W16(off + 28, 3);
        W32(off + 30, 1);
        W16(off + 34, R(3) ? 6 : 7);
        W32(off + 38, R(3) ? 0 : 8 + R(size));
        if (jpg + 2 <= size) { b->data[jpg] = 0xFF; b->data[jpg + 1] = 0xD8; }
    }
    /* some JPEG starts for previews */
    for (gint i = 0; i < 3; i++) {
        gint o = R(size - 1);
        b->data[o] = 0xFF;
        b->data[o + 1] = 0xD8;
    }
    return b;
}

static GByteArray* wrap(GByteArray* t) {
    GByteArray* b = g_byte_array_new();
    guint8 len[4];
    switch (R(5)) {
    case 0: /* JPEG */
        g_byte_array_append(b, (const guint8*)"\xFF\xD8\xFF\xE0\x00\x04ab", 8);
        if (R(4) == 0) g_byte_array_append(b, (const guint8*)"\xFF\xFF", 2);
        len[0] = (guint8)((t->len + 8) >> 8);
        len[1] = (guint8)(t->len + 8);
        g_byte_array_append(b, (const guint8*)"\xFF\xE1", 2);
        g_byte_array_append(b, len, 2);
        g_byte_array_append(b, (const guint8*)"Exif\0\0", 6);
        g_byte_array_append(b, t->data, t->len);
        break;
    case 1: /* PNG */
        g_byte_array_append(b, (const guint8*)"\x89PNG\r\n\x1a\n\0\0\0\x01tEXtx1234", 21);
        len[0] = (guint8)(t->len >> 24);
        len[1] = (guint8)(t->len >> 16);
        len[2] = (guint8)(t->len >> 8);
        len[3] = (guint8)t->len;
        g_byte_array_append(b, len, 4);
        g_byte_array_append(b, (const guint8*)"eXIf", 4);
        g_byte_array_append(b, t->data, t->len);
        break;
    case 2: { /* WebP */
        g_byte_array_append(b, (const guint8*)"RIFF\0\0\0\0WEBPVP8 \x03\0\0\0abc\0", 24);
        guint32 n = t->len + (R(2) ? 6 : 0);
        for (gint k = 0; k < 4; k++) len[k] = (guint8)(n >> (8 * k));
        g_byte_array_append(b, (const guint8*)"EXIF", 4);
        g_byte_array_append(b, len, 4);
        if (n != t->len) g_byte_array_append(b, (const guint8*)"Exif\0\0", 6);
        g_byte_array_append(b, t->data, t->len);
        break;
    }
    case 3: { /* RAF */
        g_byte_array_append(b, (const guint8*)"FUJIFILMCCD-RAW ", 16);
        g_byte_array_set_size(b, 92);
        memset(b->data + 16, 0, 76);
        guint32 off = R(3) ? 92 + (guint32)R((gint)t->len + 1) : g_rand_int(rnd);
        guint32 n = (guint32)R((gint)t->len + 5);
        for (gint k = 0; k < 4; k++) {
            b->data[84 + k] = (guint8)(off >> (24 - 8 * k));
            b->data[88 + k] = (guint8)(n >> (24 - 8 * k));
        }
        g_byte_array_append(b, t->data, t->len);
        break;
    }
    default:
        g_byte_array_append(b, t->data, t->len);
    }
    if (R(6) == 0 && b->len > 0) g_byte_array_set_size(b, (guint)R((gint)b->len)); /* truncated */
    return b;
}

static void check_info(const gchar* what, ExifInfo* c, ExifInfo* r) {
    same(what, dump(c), dump(r));
    if (c != NULL && r != NULL) same("summary", lines(c_exif_summary_lines(c)), lines(exif_summary_lines(r)));
    c_exif_info_free(c);
    exif_info_free(r);
}

static gchar* str_field(void) {
    static const gchar* V[] = { "Canon", "Canon EOS R5", "canon eos", "NIKON", "©Ada", "Ada", "GIMP 2.10",
                                "2026:10:29 10:00:00", "2026:1:2 3:4", "bad date", "", "é\xff" };
    return R(3) ? NULL : g_strdup(V[R(G_N_ELEMENTS(V))]);
}

int main(int argc, char** argv) {
    gint iters = argc > 1 ? atoi(argv[1]) : 20000;
    rnd = g_rand_new_with_seed(argc > 2 ? atoi(argv[2]) : 42);
    if (argc > 3) setlocale(LC_ALL, argv[3]);
    gint infos = 0, previews = 0;
    for (gint it = 0; it < iters; it++) {
        GByteArray* t = random_tiff();
        GByteArray* b = wrap(t);
        ExifInfo* ic = c_exif_parse(b->data, b->len);
        infos += ic != NULL;
        check_info("parse", ic, exif_parse(b->data, b->len));
        check_info("parse_tiff", c_exif_parse_tiff(t->data, t->len), exif_parse_tiff(t->data, t->len));
        gsize oc = 7, lc = 7, orr = 7, lr = 7;
        gboolean fc = c_exif_find_preview(b->data, b->len, &oc, &lc);
        gboolean fr = exif_find_preview(b->data, b->len, &orr, &lr);
        previews += fc;
        same("preview", g_strdup_printf("%d %zu %zu", fc, oc, lc), g_strdup_printf("%d %zu %zu", fr, orr, lr));
        g_byte_array_unref(t);
        g_byte_array_unref(b);

        /* Summary lines of random details */
        ExifInfo e = { 0 };
        e.make = str_field();
        e.model = str_field();
        e.lens = str_field();
        e.software = str_field();
        e.artist = str_field();
        e.copyright = str_field();
        e.date_taken = str_field();
        static const gdouble D[] = { 0, -1, 0.004, 1.0 / 250, 0.5, 1, 2.5, 30, 4.0, 2.8, 5.6000001, 50, 24.36, 1e9, -3 };
        e.exposure_time = D[R(G_N_ELEMENTS(D))];
        e.f_number = D[R(G_N_ELEMENTS(D))];
        e.focal_length = D[R(G_N_ELEMENTS(D))];
        e.focal_length_35mm = R(3) ? 0 : R(200) - 10;
        e.iso = R(3) ? 0 : R(6400) - 10;
        e.flash = R(4) - 1;
        e.has_gps = R(2);
        e.latitude = (g_rand_double(rnd) - 0.5) * 180;
        e.longitude = (g_rand_double(rnd) - 0.5) * 360;
        e.has_altitude = R(2);
        e.altitude = (g_rand_double(rnd) - 0.3) * 3000;
        same("summary_random", lines(c_exif_summary_lines(&e)), lines(exif_summary_lines(&e)));
        g_free(e.make);
        g_free(e.model);
        g_free(e.lens);
        g_free(e.software);
        g_free(e.artist);
        g_free(e.copyright);
        g_free(e.date_taken);
    }
    same("read_missing", dump(c_exif_read_file("/nonexistent")), dump(exif_read_file("/nonexistent")));
    same("read_dir", dump(c_exif_read_file("/")), dump(exif_read_file("/")));
    printf("%d iterations, %d differences (%d infos, %d previews)\n", iters, failures, infos, previews);
    return failures != 0;
}
