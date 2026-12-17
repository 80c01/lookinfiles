/* Differential test of doc_reader (tools/rust_difftest.sh src/office/doc_reader.c):
 * the old C (c_doc_reader_preview) and the Rust on the same files.
 *
 * Files: Word 97 WordDocument and table streams built at random: the FIB
 * (csw, cslw, cbRgFcLcb short or right, 0Table or 1Table, encrypted),
 * piece tables (Prc entries, 8-bit and UTF-16 pieces in any order,
 * overlapping or past the stream, Windows-1252 bytes, surrogate pairs
 * whole or broken) whose text holds paragraph, cell, row, page, line and
 * column marks, fields (HYPERLINK with and without quotes, nested, codes
 * with NUL, unclosed), pictures, hyphens; CHPX and PAPX FKPs (crun of any
 * size, offsets out of the page, random sprms of every kind the reader
 * knows and others: flags 0/1/0x80/0x81, sizes, fonts, colours, styles,
 * table marks, list ids and levels, indents, spacing, page breaks,
 * sprmTDefTable, sprmPChgTabs); style sheets (bases, cycles, chains past
 * 16, heading stis, UPXs cut); font tables (names with surrogates, records
 * past the end); header stories (PlcfHdd short or long); section
 * properties. Word 6 files (fcMin/fcMac). Every file is also damaged at
 * random. Parameters: max_text, pages, zoom, encrypted NULL or not.
 * Compared: the whole PreviewDoc (text, spans, images, flags), the error
 * and *encrypted.
 *
 * usage: run <rounds> <seed> */
#include "office/doc_reader.h"

#include "../../tests/ole_builder.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

PreviewDoc* c_doc_reader_preview(OleReader* ole, const gchar* title, const gchar* subtitle, gsize max_text,
                                 gboolean pages, gdouble zoom, gboolean* encrypted, GError** error);

static GRand* rnd;
static gint failures;
static glong checks, docs_ok, spans_seen;

static gint pick(gint n) {
    return n <= 1 ? 0 : g_rand_int_range(rnd, 0, n);
}

static gboolean chance(gint n) {
    return pick(n) == 0;
}

static void put16(GByteArray* a, gsize at, guint v) {
    if (at + 2 <= a->len) ob_put16(a->data + at, v);
}

static void put32(GByteArray* a, gsize at, guint32 v) {
    if (at + 4 <= a->len) ob_put32(a->data + at, v);
}

static void app16(GByteArray* a, guint v) {
    guint8 b[2] = { (guint8)v, (guint8)(v >> 8) };
    g_byte_array_append(a, b, 2);
}

static void app32(GByteArray* a, guint32 v) {
    guint8 b[4];
    ob_put32(b, v);
    g_byte_array_append(a, b, 4);
}

static void app8(GByteArray* a, guint v) {
    guint8 b = (guint8)v;
    g_byte_array_append(a, &b, 1);
}

/* ---- text ---- */

static void text_unit(GArray* t) {
    static const gunichar SPECIAL[] = { 0x0D, 0x0D, 0x07, 0x0C, 0x0B, 0x1E, 0x1F, 0x09, 0x01, 0x08, 0x02, 0x13, 0x14,
                                        0x15, 0x13, 0x15, 0x00, 0xFFFD, 0xD83D, 0xDE00, 0xDC00, 0xE9, 0x93, 0x2022 };
    switch (pick(6)) {
    case 0: {
        gunichar c = SPECIAL[pick(G_N_ELEMENTS(SPECIAL))];
        g_array_append_val(t, c);
        break;
    }
    case 1: {
        static const gchar* const CODES[] = { " HYPERLINK \"https://x.org\" ", "hyperlink \"a\"", "HYPERLINK noquote",
                                              "  HYPERLINK \"open", "PAGE", "HYPERLINKX\"\"" };
        const gchar* code = CODES[pick(G_N_ELEMENTS(CODES))];
        gunichar c = 0x13;
        g_array_append_val(t, c);
        for (const gchar* p = code; *p; p++) {
            c = (guchar)*p;
            if (chance(40)) c = 0;
            g_array_append_val(t, c);
        }
        if (!chance(5)) {
            c = 0x14;
            g_array_append_val(t, c);
        }
        for (gint i = pick(6); i > 0; i--) {
            c = 'a' + pick(26);
            g_array_append_val(t, c);
        }
        if (!chance(5)) {
            c = 0x15;
            g_array_append_val(t, c);
        }
        break;
    }
    default:
        for (gint i = 1 + pick(10); i > 0; i--) {
            gunichar c = chance(8) ? ' ' : chance(20) ? 0x80 + pick(0x20) : chance(30) ? 0x100 + pick(0x400) : 'A' + pick(58);
            g_array_append_val(t, c);
        }
        break;
    }
}

/* ---- sprms ---- */

static void rnd_sprm(GByteArray* a) {
    static const guint16 SPRMS[] = { 0x2416, 0x2417, 0x460B, 0x260A, 0x2640, 0x6649, 0x2461, 0x2403, 0x845E, 0x840F,
                                     0x845D, 0x840E, 0x8460, 0x8411, 0xA413, 0xA414, 0x2407, 0x0835, 0x0836, 0x0837,
                                     0x2A53, 0x083A, 0x083B, 0x083C, 0x2A3E, 0x2A48, 0x4A43, 0x4A4F, 0x4A30, 0x2A42,
                                     0x2A0C, 0x6870, 0xD608, 0xD606, 0xC615, 0xC63E, 0x1234, 0xB01F, 0xB020, 0xB021,
                                     0xB022, 0x9023, 0x9024, 0xB017, 0xB018 };
    guint16 s = SPRMS[pick(G_N_ELEMENTS(SPRMS))];
    app16(a, s);
    static const guint8 FLAGS[] = { 0, 1, 0x80, 0x81, 2, 0xFF };
    switch (s >> 13) {
    case 0:
    case 1: app8(a, chance(2) ? FLAGS[pick(G_N_ELEMENTS(FLAGS))] : pick(256)); break;
    case 2:
    case 4:
    case 5: app16(a, chance(3) ? pick(40) : pick(65536)); break;
    case 3: app32(a, chance(3) ? (guint32)pick(0x1000000) : g_rand_int(rnd)); break;
    case 7: app8(a, pick(256)); app16(a, pick(65536)); break;
    default:
        if (s == 0xD608 || s == 0xD606) {
            guint n = pick(8);
            app16(a, n);
            for (guint i = 1; i < n; i++) app8(a, pick(256));
        } else {
            guint n = chance(6) ? 255 : pick(6);
            app8(a, n);
            for (guint i = 0; i < n && i < 8; i++) app8(a, pick(256));
        }
        break;
    }
}

static void rnd_grpprl(GByteArray* a, gint n) {
    for (gint i = 0; i < n; i++) rnd_sprm(a);
    if (chance(8)) g_byte_array_set_size(a, a->len > 0 ? (guint)pick((gint)a->len + 1) : 0);
}

/* An FKP page at word[off]: runs over [fc_from, fc_to) */
static void fkp(GByteArray* w, gsize off, guint32 fc_from, guint32 fc_to, gboolean papx) {
    if (off + 512 > w->len) g_byte_array_set_size(w, (guint)(off + 512));
    guint8* page = w->data + off;
    memset(page, 0, 512);
    guint crun = chance(20) ? pick(256) : 1 + pick(12);
    page[511] = (guint8)crun;
    guint32 fc = fc_from;
    gsize step = papx ? 13 : 1;
    gsize rgb = 4 * ((gsize)crun + 1);
    if (rgb + crun * step > 511) return;
    for (guint k = 0; k <= crun; k++) {
        ob_put32(page + 4 * k, k == crun ? fc_to : fc);
        fc += (guint32)pick(8) * (chance(3) ? 2 : 1);
        if (chance(30)) fc -= 5;
    }
    gsize free_at = (rgb + crun * step + 1) & ~(gsize)1;
    for (guint k = 0; k < crun; k++) {
        GByteArray* g = g_byte_array_new();
        if (papx) app16(g, chance(4) ? pick(30) : pick(4));
        if (papx && chance(4)) {
            /* A list item: ilfo, then a level past 8 or not */
            app16(g, 0x460B);
            app16(g, 1 + pick(3));
            app16(g, 0x260A);
            app8(g, pick(12));
        }
        rnd_grpprl(g, pick(5));
        gsize need = papx ? g->len + 2 : g->len + 1;
        if (chance(8) || free_at + need > 511) {
            page[rgb + k * step] = chance(4) ? (guint8)pick(256) : 0;
        } else {
            page[rgb + k * step] = (guint8)(free_at / 2);
            if (papx) {
                if (g->len % 2 == 1 && !chance(5)) {
                    page[free_at] = (guint8)((g->len + 1) / 2);
                    memcpy(page + free_at + 1, g->data, g->len);
                } else {
                    page[free_at] = 0;
                    page[free_at + 1] = (guint8)((g->len + 1) / 2);
                    memcpy(page + free_at + 2, g->data, g->len);
                }
            } else {
                page[free_at] = (guint8)g->len;
                memcpy(page + free_at + 1, g->data, g->len);
            }
            free_at = (free_at + need + 1) & ~(gsize)1;
        }
        g_byte_array_free(g, TRUE);
    }
}

static void bin_table(GByteArray* t, GByteArray* w, guint32 fc_from, guint32 fc_to, gboolean papx, guint32* fcp,
                      guint32* lcbp) {
    guint n = 1 + pick(3);
    *fcp = t->len;
    guint32 step = (fc_to - fc_from) / n + 1;
    for (guint i = 0; i <= n; i++) app32(t, fc_from + i * step);
    guint first_pn = (guint)((w->len + 511) / 512);
    for (guint i = 0; i < n; i++) {
        guint pn = chance(10) ? 9999 : first_pn + i;
        app32(t, pn);
        if (pn != 9999) fkp(w, (gsize)pn * 512, fc_from + i * step, MIN(fc_from + (i + 1) * step, fc_to), papx);
    }
    *lcbp = t->len - *fcp;
    if (chance(20)) (*lcbp)--;
}

/* ---- style sheet and fonts ---- */

static void style_sheet(GByteArray* t, guint32* fcp, guint32* lcbp) {
    *fcp = t->len;
    gsize start = t->len;
    guint cb_stshi = chance(10) ? pick(20) : 18;
    gboolean chain = chance(5); /* every style based on the next one */
    guint cstd = chain ? 18 + pick(6) : pick(30);
    app16(t, cb_stshi);
    GByteArray* hdr = g_byte_array_new();
    app16(hdr, cstd);
    app16(hdr, chance(10) ? pick(14) : 10); /* cbSTDBaseInFile */
    for (gint i = 0; i < 14; i++) app8(hdr, i == 10 ? pick(5) : 0);
    g_byte_array_set_size(hdr, cb_stshi);
    g_byte_array_append(t, hdr->data, hdr->len);
    g_byte_array_free(hdr, TRUE);
    for (guint i = 0; i < cstd; i++) {
        GByteArray* std = g_byte_array_new();
        if (chance(10)) {
            app16(t, 0);
            g_byte_array_free(std, TRUE);
            continue;
        }
        guint sti = chance(3) ? 1 + pick(9) : pick(0x1000);
        guint stk = chance(3) ? 2 : 1;
        guint base = chance(3) ? 0x0FFF : chance(10) ? (guint)i : (guint)pick(cstd + 20 + 1);
        if (chain || chance(15)) base = i + 1; /* a chain */
        app16(std, sti);
        app16(std, stk | (base << 4));
        guint cupx = chance(10) ? pick(16) : stk == 1 ? 2 : 1;
        app16(std, cupx);
        app16(std, 0);
        app16(std, 0);
        /* name */
        guint nlen = pick(5);
        app16(std, nlen);
        for (guint k = 0; k < nlen; k++) app16(std, 'a' + k);
        app16(std, 0);
        for (guint k = 0; k < cupx; k++) {
            if (std->len % 2) app8(std, 0);
            GByteArray* g = g_byte_array_new();
            if (stk == 1 && k == 0) app16(g, i);
            rnd_grpprl(g, pick(4));
            app16(std, g->len);
            g_byte_array_append(std, g->data, g->len);
            g_byte_array_free(g, TRUE);
        }
        if (chance(15) && std->len > 0) g_byte_array_set_size(std, (guint)pick((gint)std->len));
        app16(t, std->len);
        g_byte_array_append(t, std->data, std->len);
        g_byte_array_free(std, TRUE);
    }
    *lcbp = (guint32)(t->len - start);
    if (chance(15)) *lcbp = (guint32)pick((gint)*lcbp + 1);
}

static void font_table(GByteArray* t, guint32* fcp, guint32* lcbp) {
    *fcp = t->len;
    gsize start = t->len;
    guint n = pick(6);
    app16(t, chance(10) ? n + 3 : n);
    app16(t, 0);
    for (guint i = 0; i < n; i++) {
        static const gunichar2 NAMES[][6] = { { 'A', 'r', 'i', 'a', 'l', 0 }, { 0xD83D, 0xDE00, 'x', 0 },
                                              { 0xE9, 't', 0xDC00, 0 }, { 0 }, { 'S', 'y', 'm', 0 } };
        const gunichar2* name = NAMES[pick(G_N_ELEMENTS(NAMES))];
        guint8 ffn[60] = { 0 };
        gsize len = 0;
        while (len < 6 && name[len]) len++;
        for (gsize k = 0; k < len; k++) ob_put16(ffn + 40 + 2 * k, name[k]);
        gsize size = chance(10) ? (gsize)(1 + pick(59)) : 40 + 2 * (len + 1);
        ffn[0] = (guint8)(size - 1);
        g_byte_array_append(t, ffn, (guint)size);
    }
    *lcbp = (guint32)(t->len - start);
}

/* ---- the file ---- */

static GBytes* word97(void) {
    GArray* text = g_array_new(FALSE, FALSE, sizeof(gunichar));
    for (gint i = pick(40); i > 0; i--) text_unit(text);
    gunichar cr = 0x0D;
    g_array_append_val(text, cr);
    GArray* hdd = g_array_new(FALSE, FALSE, sizeof(gunichar));
    for (gint i = pick(6); i > 0; i--) text_unit(hdd);
    guint32 ccp_text = text->len, ccp_hdd = hdd->len;
    g_array_append_vals(text, hdd->data, hdd->len);

    GByteArray* w = g_byte_array_new();
    g_byte_array_set_size(w, 1024);
    memset(w->data, 0, w->len);
    guint16 flags = 0x0200 * (guint16)chance(2);
    if (chance(30)) flags |= 0x0100;
    put16(w, 0, chance(30) ? 0x1234 : 0xA5EC);
    put16(w, 2, chance(20) ? 0x65 : 0xC1);
    put16(w, 0x0A, flags);
    guint csw = chance(10) ? pick(40) : 14;
    put16(w, 32, csw);
    gsize lw = 34 + csw * 2;
    guint cslw = chance(10) ? pick(8) : 22;
    put16(w, lw, cslw);
    gsize rg_lw = lw + 2;
    put32(w, rg_lw + 12, ccp_text);
    put32(w, rg_lw + 20, chance(10) ? ccp_hdd + 50 : ccp_hdd);
    gsize fclcb = rg_lw + cslw * 4;
    put16(w, fclcb, chance(10) ? 60 : 93);
    gsize rg = fclcb + 2;

    /* The text: pieces at 1024 onwards */
    GByteArray* t = g_byte_array_new();
    app32(t, 0);
    guint npieces = 1 + pick(4);
    guint32 cps[6];
    cps[0] = 0;
    for (guint k = 1; k < npieces; k++) cps[k] = MIN(cps[k - 1] + (guint32)pick((gint)text->len + 1), text->len);
    cps[npieces] = text->len;
    if (chance(20)) cps[npieces] += 10;
    guint32 fcs[6];
    for (guint k = 0; k < npieces; k++) {
        gboolean compressed = chance(2);
        gsize at = (w->len + 1) & ~(gsize)1;
        g_byte_array_set_size(w, (guint)at);
        for (guint32 j = cps[k]; j < cps[k + 1] && j < text->len; j++) {
            gunichar c = g_array_index(text, gunichar, j);
            if (compressed) app8(w, c < 256 ? c : '?');
            else if (c >= 0x10000) { app16(w, 0xD83D); app16(w, 0xDE00); }
            else app16(w, c);
        }
        fcs[k] = compressed ? ((guint32)at * 2) | 0x40000000u : (guint32)at;
        if (chance(30)) fcs[k] += 100000;
    }
    guint32 fc_clx = t->len;
    gint nprc = chance(5) ? 1 + pick(2) : 0;
    for (gint i = 0; i < nprc; i++) {
        app8(t, 0x01);
        guint n = pick(6);
        app16(t, n);
        for (guint k = 0; k < n; k++) app8(t, pick(256));
    }
    app8(t, chance(30) ? 0x03 : 0x02);
    app32(t, 4 * (npieces + 1) + 8 * npieces + (chance(30) ? 3 : 0));
    for (guint k = 0; k <= npieces; k++) app32(t, cps[k]);
    for (guint k = 0; k < npieces; k++) {
        app16(t, 0);
        app32(t, fcs[k]);
        app16(t, 0);
    }
    guint32 lcb_clx = t->len - fc_clx;
    if (chance(30)) lcb_clx = (guint32)pick((gint)lcb_clx + 1);
    put32(w, rg + 66 * 4, fc_clx);
    put32(w, rg + 67 * 4, lcb_clx);
    guint32 fc_end = (guint32)w->len;

    guint32 a, b;
    if (!chance(6)) {
        bin_table(t, w, 1024, fc_end, TRUE, &a, &b);
        put32(w, rg + 26 * 4, a);
        put32(w, rg + 27 * 4, b);
    }
    if (!chance(6)) {
        bin_table(t, w, 1024, fc_end, FALSE, &a, &b);
        put32(w, rg + 24 * 4, a);
        put32(w, rg + 25 * 4, b);
    }
    if (!chance(6)) {
        style_sheet(t, &a, &b);
        put32(w, rg + 2 * 4, a);
        put32(w, rg + 3 * 4, b);
    }
    if (!chance(6)) {
        font_table(t, &a, &b);
        put32(w, rg + 30 * 4, a);
        put32(w, rg + 31 * 4, b);
    }
    if (!chance(4)) {
        /* PlcfHdd */
        guint n = chance(5) ? pick(14) : 13;
        put32(w, rg + 22 * 4, t->len);
        guint32 cut = (guint32)pick((gint)ccp_hdd + 1);
        if (chance(4)) n = 12;
        for (guint i = 0; i < n; i++) {
            app32(t, i < 7 ? 0 : i < 9 ? (n == 12 && chance(2) ? 0 : cut) : i == 10 && chance(2) ? 0 : chance(5) ? 999 : ccp_hdd);
        }
        put32(w, rg + 23 * 4, n * 4);
    }
    if (!chance(4)) {
        /* PlcfSed and the SEPX */
        guint32 at = (guint32)w->len;
        GByteArray* g = g_byte_array_new();
        rnd_grpprl(g, pick(8));
        app16(w, g->len);
        g_byte_array_append(w, g->data, g->len);
        g_byte_array_free(g, TRUE);
        put32(w, rg + 12 * 4, t->len);
        app32(t, 0);
        app32(t, ccp_text);
        app16(t, 0);
        app32(t, chance(10) ? 0xFFFFFFFFu : chance(10) ? at + 100000 : at);
        app16(t, 0);
        app32(t, 0);
        put32(w, rg + 13 * 4, chance(10) ? 12 : 20);
    }
    if (chance(15)) {
        /* Word 6: one piece from fcMin to fcMac */
        put16(w, 2, 0x65);
        put32(w, 0x18, chance(10) ? 5000 : 1024);
        put32(w, 0x1C, chance(10) ? (guint32)w->len + 3 : (guint32)w->len);
    }
    OleBuilder* ob = ole_builder_new();
    gsize wlen = w->len;
    if (chance(15)) wlen = (gsize)pick((gint)wlen + 1);
    if (chance(10) && wlen > 0) w->data[pick((gint)wlen)] = (guint8)pick(256);
    if (!chance(30)) ole_builder_add(ob, "WordDocument", w->data, wlen);
    if (!chance(15)) ole_builder_add(ob, (flags & 0x0200) ? (chance(15) ? "0Table" : "1Table") : "0Table", t->data, t->len);
    g_byte_array_free(w, TRUE);
    g_byte_array_free(t, TRUE);
    g_array_free(text, TRUE);
    g_array_free(hdd, TRUE);
    return ole_builder_finish(ob);
}

static void dump_doc(GString* s, PreviewDoc* doc) {
    if (doc == NULL) {
        g_string_append(s, "NULL");
        return;
    }
    docs_ok++;
    gchar* e = g_strescape(doc->text->str, NULL);
    g_string_append_printf(s, "format=%d chars=%d mono=%d wrap=%d label=%d end=%d pages=%u paged=%d drawn=%u parts=%u zoom=%g\n%s\n",
                           doc->format, doc->n_chars, doc->monospace, doc->wrap, doc->label_width, doc->scroll_to_end,
                           doc->pages, doc->paged, doc->parts_drawn, doc->parts, doc->image_zoom, e);
    g_free(e);
    for (guint i = 0; i < doc->spans->len; i++) {
        PreviewSpan* sp = &g_array_index(doc->spans, PreviewSpan, i);
        g_string_append_printf(s, "[%d %d %d %s]", sp->start, sp->end, sp->style, sp->arg != NULL ? sp->arg : "-");
        spans_seen++;
    }
    for (guint i = 0; i < doc->images->len; i++) {
        PreviewImage* im = &g_array_index(doc->images, PreviewImage, i);
        gchar* sum = im->data != NULL ? g_compute_checksum_for_bytes(G_CHECKSUM_SHA1, im->data) : g_strdup("-");
        g_string_append_printf(s, "\nimage %d %d %d %d %d %s", im->offset, im->max_width, im->width, im->height,
                               im->stride, sum);
        g_free(sum);
    }
}

typedef PreviewDoc* (*PreviewFn)(OleReader*, const gchar*, const gchar*, gsize, gboolean, gdouble, gboolean*, GError**);

static gchar* run(PreviewFn fn, GBytes* file, gsize max_text, gboolean pages, gdouble zoom, gboolean with_enc,
                  gboolean with_err) {
    GString* s = g_string_new(NULL);
    OleReader* ole = ole_reader_new_from_bytes(file, NULL);
    if (ole == NULL) {
        g_string_append(s, "no ole");
        return g_string_free(s, FALSE);
    }
    gboolean enc = 7;
    GError* err = NULL;
    PreviewDoc* doc = fn(ole, "title.doc", "Word · 1 kB", max_text, pages, zoom, with_enc ? &enc : NULL,
                         with_err ? &err : NULL);
    dump_doc(s, doc);
    g_string_append_printf(s, "\nenc=%d err=%s %d [%s]", enc, err ? g_quark_to_string(err->domain) : "-",
                           err ? err->code : -1, err ? err->message : "-");
    if (doc != NULL) preview_doc_free(doc);
    g_clear_error(&err);
    ole_reader_free(ole);
    return g_string_free(s, FALSE);
}

int main(int argc, char** argv) {
    if (argc < 3) {
        fprintf(stderr, "usage: %s <rounds> <seed>\n", argv[0]);
        return 2;
    }
    gint rounds = atoi(argv[1]);
    rnd = g_rand_new_with_seed((guint32)strtoul(argv[2], NULL, 10));
    for (gint round = 0; round < rounds; round++) {
        GBytes* file = word97();
        static const gsize MAX[] = { 0, 1, 5, 20, 100, 65536 };
        gsize max_text = MAX[pick(G_N_ELEMENTS(MAX))];
        gboolean pages = chance(3);
        gdouble zoom = chance(2) ? 1.0 : 0.5;
        gboolean with_enc = !chance(4), with_err = !chance(4);
        gchar* c = run(c_doc_reader_preview, file, max_text, pages, zoom, with_enc, with_err);
        gchar* r = run(doc_reader_preview, file, max_text, pages, zoom, with_enc, with_err);
        checks++;
        if (strcmp(c, r) != 0 && failures++ < 5) {
            fprintf(stderr, "DIFF round %d (max %zu pages %d)\n--- C:\n%.4000s\n--- Rust:\n%.4000s\n", round, max_text,
                    pages, c, r);
        }
        g_free(c);
        g_free(r);
        g_bytes_unref(file);
    }
    printf("%d rounds, %ld checks, %d differences\n", rounds, checks, failures);
    if (g_getenv("DIFF_VERBOSE") != NULL) printf("documents %ld, spans %ld\n", docs_ok, spans_seen);
    return failures == 0 ? 0 : 1;
}
