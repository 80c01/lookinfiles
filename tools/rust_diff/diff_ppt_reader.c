/* Differential test of ppt_reader (tools/rust_difftest.sh src/office/ppt_reader.c):
 * the old C (c_ppt_reader_read) and the Rust on the same presentations.
 *
 * Files: "PowerPoint Document" streams built at random: a Document
 * container (DocumentAtom of any size, Environment with font entities
 * whose names hold surrogates and TxMasterStyle atoms of every text type,
 * slide lists for slides and notes with text headers, 8-bit and UTF-16
 * text with control characters, CR, vertical tabs, surrogates and
 * Windows-1252 bytes, style runs of every paragraph and character property,
 * whole or cut; the BStore of pictures, an encryption atom), main masters
 * (their styles, colour schemes, background and placeholder shapes),
 * slides and notes with SlideAtom flags, colour schemes and drawings
 * (groups nested past the 16 levels, shapes of every type and flag,
 * client and child anchors, OPT properties for fill, line, gradient,
 * rotation, insets, anchor, wrap, pictures, the LibreOffice text box style,
 * placeholders, text boxes with their own text or outline references),
 * user edits and persist directories chained or not, "Current User"
 * short or long; a Pictures stream of PNG, JPEG and DIB blips (palettes,
 * odd instances) and metafiles. Lengths are wrong at random, files cut and
 * bytes changed. The streams of tests/fixtures/preview/roadmap.ppt are also
 * read whole or damaged. Compared: the whole slide model (deck, slides,
 * shapes with every field, paragraphs, runs, pictures by a hash), the
 * error and *encrypted.
 *
 * usage: run <rounds> <seed> [fixture.ppt] */
#include "office/ppt_reader.h"

#include "../../tests/ole_builder.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

SlideDeck* c_ppt_reader_read(OleReader* ole, gboolean* encrypted, GError** error);

static GRand* rnd;
static gint failures;
static glong checks, decks, slides_seen, shapes_seen, runs_seen, pictures_seen, titles, notes_seen;

static gint pick(gint n) {
    return n <= 1 ? 0 : g_rand_int_range(rnd, 0, n);
}

static gboolean chance(gint n) {
    return pick(n) == 0;
}

static void app16(GByteArray* a, guint v) {
    guint8 b[2] = { (guint8)v, (guint8)(v >> 8) };
    g_byte_array_append(a, b, 2);
}

static void app32(GByteArray* a, guint32 v) {
    guint8 b[4] = { (guint8)v, (guint8)(v >> 8), (guint8)(v >> 16), (guint8)(v >> 24) };
    g_byte_array_append(a, b, 4);
}

static void put32(GByteArray* a, gsize at, guint32 v) {
    if (at + 4 <= a->len) ob_put32(a->data + at, v);
}

/* Record header; returns where the body starts */
static gsize open_rec(GByteArray* a, guint ver, guint inst, guint type) {
    app16(a, (ver & 0xF) | (inst << 4));
    app16(a, type);
    app32(a, 0);
    return a->len;
}

/* Sets the length of the record opened at body (now and then wrong) */
static void close_rec(GByteArray* a, gsize body) {
    guint32 len = (guint32)(a->len - body);
    if (chance(150)) len += (guint32)pick(20);
    else if (chance(150) && len > 0) len -= (guint32)pick((gint)len + 1);
    put32(a, body - 4, len);
}

static void atom(GByteArray* a, guint inst, guint type, const void* data, gsize len) {
    gsize b = open_rec(a, 0, inst, type);
    g_byte_array_append(a, data, (guint)len);
    close_rec(a, b);
}

static void rand_bytes(GByteArray* a, gint n) {
    for (gint i = 0; i < n; i++) {
        guint8 v = (guint8)pick(256);
        g_byte_array_append(a, &v, 1);
    }
}

static guint32 text_color_raw(void) {
    static const guint32 IDX[] = { 0, 1, 2, 3, 5, 7, 8, 9, 0x7E, 0xFE, 0x7F };
    return (IDX[pick(G_N_ELEMENTS(IDX))] << 24) | (guint32)pick(0x1000000);
}

static guint32 art_color_raw(void) {
    static const guint32 FLAGS[] = { 0, 0, 0x08, 0x10, 0x18, 0x01, 0x80 };
    guint32 low = chance(3) ? (guint32)pick(12) : (guint32)pick(0x1000000);
    return (FLAGS[pick(G_N_ELEMENTS(FLAGS))] << 24) | low;
}

/* TextPFException fields in the order ppt_reader reads them */
static void pf_bytes(GByteArray* a) {
    static const guint32 BITS[] = { 0x01, 0x02, 0x04, 0x08, 0x10, 0x20, 0x40, 0x80, 0x100, 0x400, 0x800, 0x1000,
                                    0x2000, 0x4000, 0x8000, 0x10000, 0x20000, 0x40000, 0x80000, 0x100000, 0x200000 };
    guint32 m = 0;
    for (gint i = pick(8); i > 0; i--) m |= BITS[pick(G_N_ELEMENTS(BITS))];
    if (chance(30)) m = g_rand_int(rnd);
    app32(a, m);
    static const guint CHARS[] = { 0, 0x2022, 'A', 0xD800, 0xE9, 0x4E00, 0x7F, 0xF0A7 };
    if (m & 0x0F) app16(a, (guint)pick(8));
    if (m & 0x80) app16(a, CHARS[pick(G_N_ELEMENTS(CHARS))]);
    if (m & 0x10) app16(a, (guint)pick(4));
    if (m & 0x40) app16(a, (guint)pick(200) - 100);
    if (m & 0x20) app32(a, chance(5) ? 0 : text_color_raw());
    if (m & 0x800) app16(a, (guint)pick(6));
    if (m & 0x1000) app16(a, (guint)pick(300));
    if (m & 0x2000) app16(a, (guint)pick(300));
    if (m & 0x4000) app16(a, (guint)pick(300));
    if (m & 0x100) app16(a, (guint)(pick(3000) - 500));
    if (m & 0x400) app16(a, (guint)(pick(3000) - 500));
    if (m & 0x8000) app16(a, 0);
    if (m & 0x100000) {
        gint n = pick(4);
        app16(a, (guint)n);
        rand_bytes(a, 4 * n);
    }
    if (m & 0x10000) app16(a, 0);
    if (m & 0xE0000) app16(a, 0);
    if (m & 0x200000) app16(a, 0);
}

static void cf_bytes(GByteArray* a) {
    static const guint32 BITS[] = { 0x01, 0x02, 0x04, 0x10, 0x20, 0x200, 0x10000, 0x20000, 0x40000, 0x80000,
                                    0x100000, 0x200000, 0x400000, 0x800000, 0x1000000, 0x2000000, 0x4000000 };
    guint32 m = 0;
    for (gint i = pick(8); i > 0; i--) m |= BITS[pick(G_N_ELEMENTS(BITS))];
    if (chance(30)) m = g_rand_int(rnd);
    app32(a, m);
    if (m & 0x3EB7) app16(a, (guint)pick(8));
    if (m & 0x10000) app16(a, (guint)pick(5));
    if (m & 0x200000) app16(a, 0);
    if (m & 0x400000) app16(a, 0);
    if (m & 0x800000) app16(a, 0);
    if (m & 0x20000) app16(a, chance(5) ? 0 : (guint)pick(100));
    if (m & 0x40000) app32(a, text_color_raw());
    if (m & 0x80000) app16(a, (guint)pick(200) - 100);
    if (m & 0x100000) app32(a, 0);
    if (m & 0x1000000) app16(a, 0);
    if (m & 0x2000000) app16(a, 0);
    if (m & 0x4000000) app32(a, 0);
}

static void master_style(GByteArray* a) {
    guint inst = chance(10) ? (guint)pick(12) : (guint)pick(9);
    gsize b = open_rec(a, 0, inst, 0x0FA3);
    guint levels = (guint)pick(7);
    app16(a, levels);
    for (guint l = 0; l < levels; l++) {
        if (inst >= 5) app16(a, l);
        pf_bytes(a);
        cf_bytes(a);
    }
    if (chance(8) && a->len > b) g_byte_array_set_size(a, (guint)(a->len - (guint)pick((gint)(a->len - b) + 1)));
    close_rec(a, b);
}

/* Characters of a text atom; n: how many */
static GArray* rand_chars(gint n) {
    static const gunichar POOL[] = { 'a', 'b', 'Z', ' ', '\r', '\r', 0x0B, '\n', '\t', 0x01, 0x1F, 0xE9, 0x20AC,
                                     0xD801, 0xDC00, 0xFFFD, 0x4E2D, '*', 0x85, 0x9F, 0x80 };
    GArray* c = g_array_new(FALSE, FALSE, sizeof(gunichar));
    for (gint i = 0; i < n; i++) {
        gunichar v = POOL[pick(G_N_ELEMENTS(POOL))];
        g_array_append_val(c, v);
    }
    return c;
}

static void text_atom(GByteArray* a, gint n) {
    GArray* c = rand_chars(n);
    gboolean bytes = chance(3);
    gsize b = open_rec(a, 0, 0, bytes ? 0x0FA8 : 0x0FA0);
    for (guint i = 0; i < c->len; i++) {
        gunichar v = g_array_index(c, gunichar, i);
        if (bytes) {
            guint8 x = (guint8)v;
            g_byte_array_append(a, &x, 1);
        } else {
            app16(a, v);
        }
    }
    if (!bytes && chance(20)) rand_bytes(a, 1); /* odd length */
    close_rec(a, b);
    g_array_free(c, TRUE);
}

static void style_text(GByteArray* a, gint n) {
    gsize b = open_rec(a, 0, 0, 0x0FA1);
    gint left = n + 1;
    while (left > 0 && !chance(8)) {
        guint32 cnt = chance(10) ? 0 : chance(10) ? (guint32)pick(1000) : (guint32)pick(left + 2) + 1;
        app32(a, cnt);
        app16(a, (guint)pick(7));
        pf_bytes(a);
        left -= (gint)MIN(cnt, (guint32)left + 1);
        if (cnt == 0) break;
    }
    left = n + 1;
    while (left > 0 && !chance(8)) {
        guint32 cnt = chance(10) ? 0 : (guint32)pick(left + 2) + 1;
        app32(a, cnt);
        cf_bytes(a);
        left -= (gint)MIN(cnt, (guint32)left + 1);
        if (cnt == 0) break;
    }
    if (chance(8) && a->len > b) g_byte_array_set_size(a, (guint)(a->len - (guint)pick((gint)(a->len - b) + 1)));
    close_rec(a, b);
}

static void text_header(GByteArray* a) {
    guint8 th[4] = { (guint8)(chance(10) ? pick(256) : pick(9)), 0, 0, (guint8)(chance(30) ? 0x80 : 0) };
    atom(a, 0, 0x0F9F, th, 4);
}

static gint n_blips, n_blocks;

/* OPT record of a shape */
static void opt(GByteArray* a, gboolean background) {
    static const guint IDS[] = { 0x0004, 0x0081, 0x0082, 0x0083, 0x0084, 0x0085, 0x0087, 0x0104, 0x0180, 0x0181,
                                 0x0183, 0x0186, 0x01BF, 0x01C0, 0x01CB, 0x01FF, 0x03FF, 0x0400, 0x4181, 0x8104 };
    gint n = pick(10);
    GByteArray* props = g_byte_array_new();
    for (gint i = 0; i < n; i++) {
        guint id = IDS[pick(G_N_ELEMENTS(IDS))];
        if (background && chance(3)) id = chance(2) ? 0x0181 : 0x0186;
        guint32 v;
        switch (id & 0x3FFF) {
        case 0x0004: v = (guint32)(pick(720) - 360) * 65536u + (guint32)pick(65536); break;
        case 0x0085: case 0x0087: v = (guint32)pick(10); break;
        case 0x0104: case 0x0186: v = (guint32)pick(n_blips + 2); break;
        case 0x0180: v = (guint32)pick(9); break;
        case 0x0181: case 0x0183: case 0x01C0:
            v = chance(15) ? (id == 0x01C0 ? 0x00A46534 : 0x00CF9F72) : art_color_raw();
            break;
        case 0x01BF: v = (chance(2) ? 0x100000u : 0) | (chance(2) ? 0x10u : 0) | (guint32)pick(16); break;
        case 0x01FF: v = (chance(2) ? 0x80000u : 0) | (chance(2) ? 0x08u : 0) | (guint32)pick(8); break;
        default: v = chance(2) ? (guint32)pick(200000) : g_rand_int(rnd); break;
        }
        app16(props, id);
        app32(props, v);
    }
    gsize b = open_rec(a, 3, chance(10) ? (guint)pick(16) : (guint)n, chance(10) ? 0xF122 : 0xF00B);
    g_byte_array_append(a, props->data, props->len);
    close_rec(a, b);
    g_byte_array_free(props, TRUE);
}

static void anchor(GByteArray* a, gboolean child) {
    gint32 l = pick(6000) - 500, t = pick(4000) - 500, r = l + pick(3000) - 100, bt = t + pick(3000) - 100;
    if (!child && chance(3)) {
        gsize b = open_rec(a, 0, 0, 0xF010);
        app16(a, (guint)t);
        app16(a, (guint)l);
        app16(a, (guint)r);
        app16(a, (guint)bt);
        close_rec(a, b);
        return;
    }
    gsize b = open_rec(a, 0, 0, child ? 0xF00F : 0xF010);
    if (child) {
        app32(a, (guint32)l);
        app32(a, (guint32)t);
        app32(a, (guint32)r);
        app32(a, (guint32)bt);
    } else {
        app32(a, (guint32)t);
        app32(a, (guint32)l);
        app32(a, (guint32)r);
        app32(a, (guint32)bt);
    }
    if (chance(15)) rand_bytes(a, pick(6));
    close_rec(a, b);
}

/* One SpContainer */
static void shape(GByteArray* a, gboolean group_first, gboolean background) {
    static const guint TYPES[] = { 0, 1, 2, 3, 4, 5, 6, 7, 9, 13, 15, 20, 32, 55, 66, 67, 68, 75, 202, 202, 1, 100 };
    gsize b = open_rec(a, 0xF, 0, 0xF004);
    if (!chance(20)) {
        gsize f = open_rec(a, 2, TYPES[pick(G_N_ELEMENTS(TYPES))], 0xF00A);
        app32(a, (guint32)pick(5000));
        guint32 flags = (guint32)pick(2) * 0x40 | (guint32)pick(2) * 0x80 | (chance(15) ? 0x08u : 0) |
                        (background ? 0x400u : chance(25) ? 0x400u : 0) | (group_first ? 0x05u : 0);
        app32(a, flags);
        close_rec(a, f);
    }
    if (group_first || chance(25)) {
        gsize g = open_rec(a, 1, 0, 0xF009);
        gint32 x0 = pick(2000) - 200, y0 = pick(2000) - 200;
        app32(a, (guint32)x0);
        app32(a, (guint32)y0);
        app32(a, (guint32)(x0 + pick(4000) - 300));
        app32(a, (guint32)(y0 + pick(4000) - 300));
        close_rec(a, g);
    }
    if (!chance(5)) opt(a, background);
    if (!background && !chance(10)) anchor(a, chance(3));
    if (chance(4)) {
        gsize c = open_rec(a, 0xF, 0, 0xF011);
        guint8 ph[8] = { 0 };
        atom(a, 0, chance(2) ? 0x0BC3 : 0x0BC4, ph, 8);
        close_rec(a, c);
    }
    if (!group_first && !background && chance(2)) {
        gsize t = open_rec(a, 0xF, 0, 0xF00D);
        gint n = pick(25);
        if (!chance(4)) text_header(a);
        if (chance(4) && n_blocks > 0) {
            guint8 ref[4] = { (guint8)pick(n_blocks + 2), 0, 0, 0 };
            atom(a, 0, 0x0F9E, ref, 4);
        }
        if (!chance(4)) text_atom(a, n);
        if (chance(2)) style_text(a, n);
        if (chance(10)) text_atom(a, pick(5));
        close_rec(a, t);
    }
    close_rec(a, b);
}

static void group(GByteArray* a, gint depth) {
    gsize b = open_rec(a, 0xF, 0, 0xF003);
    shape(a, depth > 0 || chance(3), FALSE);
    for (gint i = pick(4); i > 0; i--) {
        if (chance(4) && depth < 20) group(a, depth + 1);
        else shape(a, FALSE, FALSE);
    }
    if (depth < 20 && chance(depth < 3 ? 20 : 2)) group(a, depth + 1); /* deep chains */
    close_rec(a, b);
}

static void drawing(GByteArray* a, gboolean master) {
    gsize b = open_rec(a, 0xF, 0, 0x040C);
    gsize g = open_rec(a, 0xF, 0, 0xF002);
    guint8 dg[8] = { 0 };
    atom(a, 0, 0xF008, dg, 8);
    if (!chance(10)) group(a, 0);
    if (master || chance(3)) shape(a, FALSE, TRUE);
    if (chance(5)) shape(a, FALSE, FALSE);
    close_rec(a, g);
    close_rec(a, b);
}

static void scheme(GByteArray* a) {
    gsize b = open_rec(a, 0, chance(6) ? 0 : 1, 0x07F0);
    rand_bytes(a, chance(8) ? pick(40) : 32);
    close_rec(a, b);
}

static gsize slide_container(GByteArray* a, guint type) {
    gsize at = a->len;
    gsize b = open_rec(a, 0xF, 0, type);
    if (!chance(6)) {
        gsize s = open_rec(a, 2, 0, type == 0x03F8 ? 0x03EF : type == 0x03F0 ? 0x03F1 : 0x03EF);
        rand_bytes(a, 20);
        app16(a, (guint)pick(8));
        app16(a, 0);
        if (chance(10)) g_byte_array_set_size(a, a->len - 4);
        close_rec(a, s);
    }
    if (type == 0x03F8) {
        for (gint i = pick(5); i > 0; i--) master_style(a);
    }
    if (chance(2)) scheme(a);
    if (chance(5)) scheme(a);
    if (!chance(8)) drawing(a, type == 0x03F8);
    close_rec(a, b);
    return at;
}

static void document(GByteArray* a, gint n_slides, gint n_notes, gboolean encrypted, guint32* slide_ids,
                     guint32* notes_ids) {
    gsize b = open_rec(a, 0xF, 0, 0x03E8);
    if (!chance(6)) {
        gsize d = open_rec(a, 1, 0, 0x03E9);
        gint32 w = chance(5) ? pick(10) - 5 : 4000 + pick(4000), h = chance(5) ? 0 : 3000 + pick(3000);
        app32(a, (guint32)w);
        app32(a, (guint32)h);
        if (!chance(5)) rand_bytes(a, 32);
        close_rec(a, d);
    }
    if (!chance(5)) {
        gsize e = open_rec(a, 0xF, 0, 0x03F2);
        if (!chance(4)) {
            gsize f = open_rec(a, 0xF, 0, 0x07D5);
            static const gunichar NAMES[][6] = { { 'A', 'r', 'i', 'a', 'l', 0 }, { 0xD800, 'x', 0xE9, 0 },
                                                 { 'T', 'i', 'm', 'e', 's', 's' } };
            for (gint i = pick(4); i > 0; i--) {
                gsize fe = open_rec(a, 0, (guint)i, chance(10) ? 0x0FB8 : 0x0FB7);
                const gunichar* nm = NAMES[pick(G_N_ELEMENTS(NAMES))];
                gint k = 0;
                for (; k < 6 && nm[k] != 0; k++) app16(a, nm[k]);
                if (chance(5)) {
                    for (; k < 32; k++) app16(a, 'q');
                }
                for (; k < 32; k++) app16(a, 0);
                if (!chance(10)) rand_bytes(a, 4);
                if (chance(10)) g_byte_array_set_size(a, a->len - 10);
                close_rec(a, fe);
            }
            close_rec(a, f);
        }
        for (gint i = pick(4); i > 0; i--) master_style(a);
        close_rec(a, e);
    }
    if (encrypted) {
        guint8 x[4] = { 0 };
        atom(a, 0, 0x2F14, x, 4);
    }
    /* Pictures */
    if (n_blips > 0 || chance(5)) {
        gsize g = open_rec(a, 0xF, 0, 0x040B);
        gsize dgg = open_rec(a, 0xF, 0, 0xF000);
        gsize bs = open_rec(a, 0xF, (guint)n_blips, 0xF001);
        for (gint i = 0; i < n_blips; i++) {
            gsize e = open_rec(a, 2, 0, chance(15) ? 0xF008 : 0xF007);
            rand_bytes(a, 28);
            app32(a, (guint32)(i * 1000 + (chance(15) ? pick(2000) : 0)));
            if (!chance(10)) rand_bytes(a, 8);
            close_rec(a, e);
        }
        close_rec(a, bs);
        close_rec(a, dgg);
        close_rec(a, g);
    }
    /* Slide lists */
    for (gint inst = 0; inst <= 2; inst += 2) {
        gint n = inst == 0 ? n_slides : n_notes;
        if (chance(8)) continue;
        gsize l = open_rec(a, 0xF, (guint)(chance(30) ? 1 : inst), 0x0FF0);
        if (inst == 0 && chance(5)) text_atom(a, 3); /* before any slide */
        for (gint i = 0; i < n; i++) {
            gsize p = open_rec(a, 0, 0, 0x03F3);
            app32(a, inst == 0 ? slide_ids[i] : notes_ids[i]);
            if (!chance(10)) rand_bytes(a, 16);
            else g_byte_array_set_size(a, a->len - (guint)pick(4));
            close_rec(a, p);
            if (inst != 0 && !chance(3)) continue;
            for (gint t = pick(4); t > 0; t--) {
                gint nc = pick(30);
                if (!chance(5)) text_header(a);
                text_atom(a, nc);
                if (chance(2)) style_text(a, nc);
            }
        }
        close_rec(a, l);
    }
    if (chance(3)) {
        guint8 x[8] = { 0 };
        atom(a, 0, 0x03FA, x, 8); /* another record */
    }
    close_rec(a, b);
}

static GBytes* pictures_stream(void) {
    GByteArray* a = g_byte_array_new();
    for (gint i = 0; i < n_blips; i++) {
        g_byte_array_set_size(a, (guint)(i * 1000));
        static const guint TYPES[] = { 0xF01D, 0xF01E, 0xF029, 0xF02A, 0xF01F, 0xF01F, 0xF01A, 0xF01B };
        guint type = TYPES[pick(G_N_ELEMENTS(TYPES))];
        guint inst = (guint)pick(4);
        gsize b = open_rec(a, 0, inst, type);
        gint uid = (inst & 1) ? 32 : 16;
        if (chance(10)) {
            rand_bytes(a, pick(uid + 2));
        } else if (type == 0xF01F) {
            rand_bytes(a, uid + 1);
            static const guint BITS[] = { 1, 4, 8, 16, 24, 32 };
            guint8 h[40] = { 40, 0 };
            ob_put32(h + 4, (guint32)pick(20) + 1);
            ob_put32(h + 8, (guint32)pick(20) + 1);
            h[12] = 1;
            h[14] = (guint8)BITS[pick(G_N_ELEMENTS(BITS))];
            ob_put32(h + 32, chance(2) ? 0 : (guint32)pick(300));
            if (chance(10)) ob_put32(h, g_rand_int(rnd));
            g_byte_array_append(a, h, 40);
            rand_bytes(a, chance(10) ? 0 : pick(200));
        } else {
            rand_bytes(a, uid + 1);
            rand_bytes(a, pick(60));
        }
        close_rec(a, b);
    }
    return g_byte_array_free_to_bytes(a);
}

static GBytes* damaged(const guint8* d, gsize len) {
    GByteArray* a = g_byte_array_new();
    g_byte_array_append(a, d, (guint)len);
    if (chance(12) && a->len > 0) g_byte_array_set_size(a, (guint)pick((gint)a->len + 1));
    if (chance(6)) {
        for (gint i = pick(4) + 1; i > 0 && a->len > 0; i--) a->data[pick((gint)a->len)] = (guint8)pick(256);
    }
    return g_byte_array_free_to_bytes(a);
}

static GBytes* random_ppt(void) {
    gint n_slides = chance(10) ? 0 : pick(5) + 1, n_notes = pick(n_slides + 2);
    n_blips = chance(3) ? 0 : pick(5) + 1;
    n_blocks = pick(5);
    guint32 slide_ids[8], notes_ids[8];
    for (gint i = 0; i < 8; i++) {
        slide_ids[i] = (guint32)(chance(15) ? pick(40) : 256 + i);
        notes_ids[i] = (guint32)(chance(15) ? pick(40) : 512 + i);
    }
    GByteArray* s = g_byte_array_new();
    if (chance(30)) rand_bytes(s, pick(12)); /* junk first */
    gboolean encrypted = chance(25);
    if (!chance(20)) document(s, n_slides, n_notes, encrypted, slide_ids, notes_ids);
    gsize masters[2] = { 0, 0 };
    for (gint i = 0; i < (chance(10) ? 2 : 1); i++) {
        if (!chance(6)) masters[i] = slide_container(s, 0x03F8);
    }
    gsize slide_off[8] = { 0 }, notes_off[8] = { 0 };
    gint extra = pick(3);
    for (gint i = 0; i < n_slides + extra && i < 8; i++) {
        slide_off[i] = slide_container(s, 0x03EE);
        if (i < n_notes && !chance(4)) notes_off[i] = slide_container(s, 0x03F0);
    }
    if (chance(20)) {
        guint8 x[4] = { 0 };
        atom(s, 0, 0x2F14, x, 4);
    }
    /* Persist directory: an older edit and the last one */
    gsize edits[2] = { 0, 0 };
    gint n_edits = chance(4) ? 2 : 1;
    for (gint e = 0; e < n_edits; e++) {
        gsize dir = s->len;
        gsize pd = open_rec(s, 0, 0, chance(20) ? 0x1773 : 0x1772);
        gboolean last = e == n_edits - 1;
        /* Slides in one run, notes in another */
        guint n = (guint)MIN(n_slides + extra, 8);
        app32(s, 256u | (n << 20));
        for (guint i = 0; i < n; i++) app32(s, (guint32)(chance(15) ? pick((gint)s->len + 10) : slide_off[i]));
        if (last || chance(2)) {
            app32(s, 512u | (8u << 20));
            for (guint i = 0; i < 8; i++) app32(s, (guint32)(notes_off[i] ? notes_off[i] : (gsize)pick(50)));
        }
        if (chance(10)) app32(s, (guint32)(1 | (3u << 20))); /* cut run */
        app32(s, (guint32)masters[0]);
        close_rec(s, pd);
        edits[e] = s->len;
        gsize ue = open_rec(s, 0, 0, chance(20) ? 0x0FF6 : 0x0FF5);
        app32(s, 0);
        app32(s, 0);
        app32(s, (guint32)(e > 0 ? edits[e - 1] : chance(10) ? edits[0] + 0 : 0));
        app32(s, (guint32)(chance(15) ? (gsize)pick((gint)s->len) : dir));
        if (!chance(5)) rand_bytes(s, 12);
        close_rec(s, ue);
    }
    OleBuilder* ob = ole_builder_new();
    GBytes* ds = damaged(s->data, s->len);
    if (!chance(25)) ole_builder_add(ob, "PowerPoint Document", g_bytes_get_data(ds, NULL), g_bytes_get_size(ds));
    g_bytes_unref(ds);
    if (!chance(8)) {
        GByteArray* cu = g_byte_array_new();
        rand_bytes(cu, 16);
        app32(cu, (guint32)(chance(10) ? (gsize)pick((gint)s->len + 30) : edits[n_edits - 1]));
        rand_bytes(cu, pick(30));
        if (chance(8)) g_byte_array_set_size(cu, (guint)pick(20));
        ole_builder_add(ob, "Current User", cu->data, cu->len);
        g_byte_array_free(cu, TRUE);
    }
    if (n_blips > 0 && !chance(8)) {
        GBytes* p = pictures_stream();
        GBytes* pd = damaged(g_bytes_get_data(p, NULL), g_bytes_get_size(p));
        ole_builder_add(ob, "Pictures", g_bytes_get_data(pd, NULL), g_bytes_get_size(pd));
        g_bytes_unref(pd);
        g_bytes_unref(p);
    }
    g_byte_array_free(s, TRUE);
    return ole_builder_finish(ob);
}

/* The fixture's streams, whole or damaged, in a new compound file */
static GBytes* from_fixture(OleReader* fx) {
    OleBuilder* ob = ole_builder_new();
    static const gchar* const NAMES[] = { "PowerPoint Document", "Current User", "Pictures" };
    gboolean whole = chance(4);
    for (guint i = 0; i < G_N_ELEMENTS(NAMES); i++) {
        GBytes* b = ole_reader_read(fx, NAMES[i], 64 * 1024 * 1024, NULL);
        if (b == NULL) continue;
        GBytes* d = whole ? g_bytes_ref(b) : damaged(g_bytes_get_data(b, NULL), g_bytes_get_size(b));
        if (whole || !chance(15)) ole_builder_add(ob, NAMES[i], g_bytes_get_data(d, NULL), g_bytes_get_size(d));
        g_bytes_unref(d);
        g_bytes_unref(b);
    }
    return ole_builder_finish(ob);
}

static void bytes_hash(GString* s, GBytes* b) {
    if (b != NULL) pictures_seen++;
    gchar* sum = b != NULL ? g_compute_checksum_for_bytes(G_CHECKSUM_SHA1, b) : g_strdup("-");
    g_string_append_printf(s, " pic %zu %s", b ? g_bytes_get_size(b) : (gsize)0, sum);
    g_free(sum);
}

static void paragraphs(GString* s, GPtrArray* paras) {
    for (guint i = 0; paras != NULL && i < paras->len; i++) {
        const SlideParagraph* p = g_ptr_array_index(paras, i);
        g_string_append_printf(s, "\n   P %d %a %a %a %a %a %s %x %a %s %a", p->align, p->left, p->indent,
                               p->space_before, p->space_after, p->line_spacing, p->bullet ? p->bullet : "-",
                               p->bullet_color, p->bullet_scale, p->bullet_font ? p->bullet_font : "-", p->size);
        for (guint k = 0; k < p->runs->len; k++) {
            const SlideRun* r = g_ptr_array_index(p->runs, k);
            runs_seen++;
            gchar* e = g_strescape(r->text, NULL);
            g_string_append_printf(s, "\n    R [%s] %s %a %d%d%d%d %d %x", e, r->font ? r->font : "-", r->size, r->bold,
                                   r->italic, r->underline, r->strike, r->baseline, r->color);
            g_free(e);
        }
    }
}

static gchar* esc(const gchar* t) {
    return t != NULL ? g_strescape(t, NULL) : g_strdup("(null)");
}

static void deck_dump(GString* s, SlideDeck* deck) {
    if (deck == NULL) {
        g_string_append(s, "NULL");
        return;
    }
    decks++;
    g_string_append_printf(s, "deck %a %a %s %u", deck->width, deck->height, deck->font ? deck->font : "-",
                           deck->slides->len);
    for (guint i = 0; i < deck->slides->len; i++) {
        const Slide* sl = g_ptr_array_index(deck->slides, i);
        slides_seen++;
        if (sl->title != NULL) titles++;
        if (sl->notes != NULL) notes_seen++;
        gchar* t = esc(sl->title);
        gchar* n = esc(sl->notes);
        g_string_append_printf(s, "\nslide [%s] [%s] %x %x %a %a", t, n, sl->background, sl->background_end,
                               sl->background_tile_w, sl->background_tile_h);
        g_free(t);
        g_free(n);
        bytes_hash(s, sl->background_picture);
        for (guint k = 0; k < sl->shapes->len; k++) {
            const SlideShape* sh = g_ptr_array_index(sl->shapes, k);
            shapes_seen++;
            g_string_append_printf(s, "\n  shape %a %a %a %a r%a f%d%d g%d %a %a fill %x %x %a line %x %a %a %a %d "
                                      "shadow %x %a %a %a tile %a %a a%d in %a %a %a %a nw%d fs%a stf%d path%d tbl%d",
                                   sh->x, sh->y, sh->w, sh->h, sh->rotation, sh->flip_h, sh->flip_v, sh->geometry,
                                   sh->path_w, sh->path_h, sh->fill, sh->fill_end, sh->gradient_angle, sh->line,
                                   sh->line_width, sh->fill_opacity, sh->line_opacity, sh->line_dashed, sh->shadow,
                                   sh->shadow_dx, sh->shadow_dy, sh->shadow_opacity, sh->picture_tile_w,
                                   sh->picture_tile_h, sh->anchor, sh->inset_left, sh->inset_top, sh->inset_right,
                                   sh->inset_bottom, sh->no_wrap, sh->font_scale, sh->shrink_to_fit, sh->path != NULL,
                                   sh->table != NULL);
            bytes_hash(s, sh->picture);
            paragraphs(s, sh->paragraphs);
        }
    }
}

typedef SlideDeck* (*ReadFn)(OleReader*, gboolean*, GError**);

static gchar* run(ReadFn fn, GBytes* file, gboolean with_enc, gboolean with_err) {
    GString* s = g_string_new(NULL);
    OleReader* ole = ole_reader_new_from_bytes(file, NULL);
    if (ole == NULL) {
        g_string_append(s, "no ole");
        return g_string_free(s, FALSE);
    }
    gboolean enc = 7;
    GError* err = NULL;
    SlideDeck* deck = fn(ole, with_enc ? &enc : NULL, with_err ? &err : NULL);
    deck_dump(s, deck);
    g_string_append_printf(s, "\nenc=%d err=%s %d [%s]", enc, err ? g_quark_to_string(err->domain) : "-",
                           err ? err->code : -1, err ? err->message : "-");
    if (deck != NULL) slide_deck_free(deck);
    g_clear_error(&err);
    ole_reader_free(ole);
    return g_string_free(s, FALSE);
}

int main(int argc, char** argv) {
    if (argc < 3) {
        fprintf(stderr, "usage: %s <rounds> <seed> [fixture.ppt]\n", argv[0]);
        return 2;
    }
    gint rounds = atoi(argv[1]);
    rnd = g_rand_new_with_seed((guint32)strtoul(argv[2], NULL, 10));
    OleReader* fx = argc > 3 ? ole_reader_open(argv[3], NULL) : NULL;
    if (argc > 3 && fx == NULL) {
        fprintf(stderr, "cannot open %s\n", argv[3]);
        return 2;
    }
    for (gint round = 0; round < rounds; round++) {
        GBytes* file = fx != NULL && chance(6) ? from_fixture(fx) : random_ppt();
        gboolean with_enc = !chance(4), with_err = !chance(4);
        gchar* c = run(c_ppt_reader_read, file, with_enc, with_err);
        gchar* r = run(ppt_reader_read, file, with_enc, with_err);
        checks++;
        if (strcmp(c, r) != 0 && failures++ < 3) {
            gsize i = 0;
            while (c[i] != '\0' && c[i] == r[i]) i++;
            gsize from = i > 600 ? i - 600 : 0;
            fprintf(stderr, "DIFF round %d at %zu\n--- C:\n%.1500s\n--- Rust:\n%.1500s\n", round, i, c + from, r + from);
        }
        g_free(c);
        g_free(r);
        g_bytes_unref(file);
    }
    if (fx != NULL) ole_reader_free(fx);
    printf("%d rounds, %ld checks, %d differences\n", rounds, checks, failures);
    if (g_getenv("DIFF_VERBOSE") != NULL) {
        printf("decks %ld, slides %ld, shapes %ld, runs %ld, pictures %ld, titles %ld, notes %ld\n", decks, slides_seen,
               shapes_seen, runs_seen, pictures_seen, titles, notes_seen);
    }
    return failures == 0 ? 0 : 1;
}
