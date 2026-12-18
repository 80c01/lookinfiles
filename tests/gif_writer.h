/* Minimal GIF writer for the unit tests (palette of 4 colours,
 * literal LZW codes), from rust/lookin/tests/unit/media/gif_decoder.rs */
#ifndef GIF_WRITER_H
#define GIF_WRITER_H
#include <glib.h>

static G_GNUC_UNUSED const guint8 PALETTE[4 * 3] = {
    0, 0, 0,       /* 0 black */
    255, 0, 0,     /* 1 red */
    0, 255, 0,     /* 2 green */
    0, 0, 255,     /* 3 blue */
};

typedef struct {
    GByteArray* out;
    guint32 bits;
    guint nbits;
    GByteArray* block;
} BitWriter;

static G_GNUC_UNUSED void put_code(BitWriter* w, guint code, guint size) {
    w->bits |= (guint32)code << w->nbits;
    w->nbits += size;
    while (w->nbits >= 8) {
        guint8 b = (guint8)(w->bits & 0xFF);
        g_byte_array_append(w->block, &b, 1);
        w->bits >>= 8;
        w->nbits -= 8;
    }
}

/* LZW stream of indices using literal codes only, mirroring the decoder's
 * table growth so the code size stays in step */
static G_GNUC_UNUSED GByteArray* lzw_literals(const guint8* idx, gsize n, guint min_size) {
    BitWriter w = { NULL, 0, 0, g_byte_array_new() };
    guint clear = 1u << min_size;
    guint size = min_size + 1;
    guint next = clear + 2;
    gboolean have_old = FALSE;
    put_code(&w, clear, size);
    for (gsize i = 0; i < n; i++) {
        if (next >= 4000) {
            put_code(&w, clear, size);
            size = min_size + 1;
            next = clear + 2;
            have_old = FALSE;
        }
        put_code(&w, idx[i], size);
        if (have_old && next < 4096) {
            next++;
            if (next == (1u << size) && size < 12) {
                size++;
            }
        }
        have_old = TRUE;
    }
    put_code(&w, clear + 1, size);
    if (w.nbits > 0) {
        guint8 b = (guint8)w.bits;
        g_byte_array_append(w.block, &b, 1);
    }
    return w.block;
}

static G_GNUC_UNUSED void put_u16(GByteArray* a, guint v) {
    guint8 b[2] = { (guint8)(v & 0xFF), (guint8)(v >> 8) };
    g_byte_array_append(a, b, 2);
}

static G_GNUC_UNUSED void put_byte(GByteArray* a, guint v) {
    guint8 b = (guint8)v;
    g_byte_array_append(a, &b, 1);
}

static G_GNUC_UNUSED GByteArray* gif_begin(guint width, guint height, gint loops) {
    GByteArray* a = g_byte_array_new();
    g_byte_array_append(a, (const guint8*)"GIF89a", 6);
    put_u16(a, width);
    put_u16(a, height);
    put_byte(a, 0x80 | 0x01); /* global table of 4 colours */
    put_byte(a, 0);
    put_byte(a, 0);
    g_byte_array_append(a, PALETTE, sizeof(PALETTE));
    if (loops >= 0) {
        put_byte(a, 0x21);
        put_byte(a, 0xFF);
        put_byte(a, 11);
        g_byte_array_append(a, (const guint8*)"NETSCAPE2.0", 11);
        put_byte(a, 3);
        put_byte(a, 1);
        put_u16(a, (guint)loops);
        put_byte(a, 0);
    }
    return a;
}

/* One frame: Graphic Control Extension + image of w x h indices at x, y */
static G_GNUC_UNUSED void gif_frame(GByteArray* a, guint x, guint y, guint w, guint h, const guint8* idx,
                      guint dispose, gint transparent, guint delay_cs) {
    put_byte(a, 0x21);
    put_byte(a, 0xF9);
    put_byte(a, 4);
    put_byte(a, (dispose << 2) | (transparent >= 0 ? 1 : 0));
    put_u16(a, delay_cs);
    put_byte(a, transparent >= 0 ? (guint)transparent : 0);
    put_byte(a, 0);

    put_byte(a, 0x2C);
    put_u16(a, x);
    put_u16(a, y);
    put_u16(a, w);
    put_u16(a, h);
    put_byte(a, 0);
    put_byte(a, 2); /* minimum code size */
    GByteArray* lzw = lzw_literals(idx, (gsize)w * h, 2);
    for (guint off = 0; off < lzw->len; off += 255) {
        guint n = MIN(255u, lzw->len - off);
        put_byte(a, n);
        g_byte_array_append(a, lzw->data + off, n);
    }
    put_byte(a, 0);
    g_byte_array_unref(lzw);
}

/* The GIF written: its bytes */
static G_GNUC_UNUSED GBytes* gif_finish(GByteArray* a) {
    put_byte(a, 0x3B);
    return g_byte_array_free_to_bytes(a);
}

#endif /* GIF_WRITER_H */
