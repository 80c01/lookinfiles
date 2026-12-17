/* JPEGs with an EXIF segment for the differential tests (an orientation and
 * a camera make): little-endian TIFF entries in an APP1 segment. */
#ifndef EXIF_JPEG_H
#define EXIF_JPEG_H

#include <gdk-pixbuf/gdk-pixbuf.h>
#include <string.h>

static inline GByteArray* exif_jpeg_saved(GdkPixbuf* pix, const gchar* type) {
    gchar* buf = NULL;
    gsize len = 0;
    gdk_pixbuf_save_to_buffer(pix, &buf, &len, type, NULL, NULL);
    GByteArray* a = g_byte_array_new();
    g_byte_array_append(a, (const guint8*)buf, (guint)len);
    g_free(buf);
    return a;
}

static inline void exif_put16(GByteArray* a, guint v) {
    guint8 b[2] = {(guint8)v, (guint8)(v >> 8)};
    g_byte_array_append(a, b, 2);
}

static inline void exif_put32(GByteArray* a, guint32 v) {
    guint8 b[4] = {(guint8)v, (guint8)(v >> 8), (guint8)(v >> 16), (guint8)(v >> 24)};
    g_byte_array_append(a, b, 4);
}

static inline void exif_entry(GByteArray* a, guint tag, guint type, guint32 count, guint32 value) {
    exif_put16(a, tag);
    exif_put16(a, type);
    exif_put32(a, count);
    if (type == 3 && count == 1) {
        exif_put16(a, value);
        exif_put16(a, 0);
    } else {
        exif_put32(a, value);
    }
}

/* A little-endian TIFF: orientation, make, and an embedded JPEG (jpeg_len
 * 0: none) appended after it */
static inline GByteArray* exif_tiff(gint orientation, const gchar* make, gsize jpeg_len) {
    GByteArray* a = g_byte_array_new();
    g_byte_array_append(a, (const guint8*)"II*\0", 4);
    exif_put32(a, 8);
    guint n = jpeg_len > 0 ? 4 : 2;
    guint32 data_at = 8 + 2 + n * 12 + 4;
    guint32 make_len = (guint32)strlen(make) + 1;
    exif_put16(a, n);
    exif_entry(a, 0x010F, 2, make_len, data_at);
    exif_entry(a, 0x0112, 3, 1, (guint32)orientation);
    if (jpeg_len > 0) {
        exif_entry(a, 0x0201, 4, 1, data_at + make_len);
        exif_entry(a, 0x0202, 4, 1, (guint32)jpeg_len);
    }
    exif_put32(a, 0);
    g_byte_array_append(a, (const guint8*)make, make_len);
    return a;
}

/* A JPEG with an APP1 EXIF segment (orientation, make) */
static inline GByteArray* exif_jpeg(GdkPixbuf* pix, gint orientation, const gchar* make) {
    GByteArray* jpeg = exif_jpeg_saved(pix, "jpeg");
    GByteArray* t = exif_tiff(orientation, make, 0);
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


#endif /* EXIF_JPEG_H */
