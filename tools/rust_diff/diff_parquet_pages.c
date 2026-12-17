/* MIN of a and a random value: MIN() would draw it twice */
/* Differential test of parquet_pages (tools/rust_difftest.sh src/formats/parquet_pages.c):
 * the old C (c_*) and the Rust on the same data.
 *
 * parquet_decompress(): random data compressed with Snappy and LZ4 (raw
 * blocks and Hadoop frames) written here with literals and overlapping
 * copies, GZIP (GIO) and ZSTD (libzstd), whole, cut, changed or garbage,
 * every codec number, output sizes right or off; parquet_codec_supported().
 * parquet_format_value(): random nodes (every physical and logical type,
 * time units, scales, signedness, widths) on random bytes and chosen ones
 * (UTF-8 with control characters, NUL and broken sequences, long strings,
 * float specials, half floats, big-endian decimals, Impala timestamps in
 * and out of range, dates and times far out). parquet_column_read(): a
 * meta built here (one leaf: required, optional or repeated up to 9 list
 * levels, every type) over a file of row groups whose chunks hold data
 * pages v1 and v2 and dictionary pages with Thrift headers written here
 * (index pages, unknown fields, sizes off), levels in RLE / bit-packed
 * runs (cut, past the maximum), values in PLAIN, dictionary indices, RLE
 * booleans, DELTA_BINARY_PACKED, DELTA_LENGTH_BYTE_ARRAY,
 * DELTA_BYTE_ARRAY and BYTE_STREAM_SPLIT, compressed with every codec,
 * then bytes changed; external or broken chunks, max_rows 0 to 300, cells
 * already in the array, a read callback failing. Compared: the result,
 * the error, every cell. The fixtures given after the seed are also read
 * column by column, whole and with page bytes changed.
 *
 * usage: run <rounds> <seed> [files.parquet...] */
#include "formats/parquet_pages.h"

#include <gio/gio.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <zstd.h>

gboolean c_parquet_decompress(gint codec, const guchar* in, gsize in_len, guchar* out, gsize out_len, GError** error);
gboolean c_parquet_codec_supported(gint codec);
gboolean c_parquet_column_read(const ParquetMeta* meta, guint leaf, ParquetReadFunc read, gpointer source,
                               guint64 file_size, guint max_rows, GPtrArray* cells, GError** error);
gchar* c_parquet_format_value(const ParquetNode* node, const guchar* bytes, gsize len);

/* The old C formatted an empty first value of a string column from a NULL
 * pointer (a GByteArray without data) and crashed in g_utf8_make_valid():
 * old.c is built with -Dg_utf8_make_valid=safe_make_valid (the Rust gives
 * "" there) */
gchar* safe_make_valid(const gchar* s, gssize len);
gchar* safe_make_valid(const gchar* s, gssize len) {
    return s == NULL ? g_strdup("") : g_utf8_make_valid(s, len);
}

static GRand* rnd;
static gint failures;
static glong checks, decompress_ok, columns_ok, cells_seen, cells_text;
static GHashTable* outcomes; /* error message (or "ok") -> count, for DIFF_VERBOSE */

static gint pick(gint n) {
    return n <= 1 ? 0 : g_rand_int_range(rnd, 0, n);
}

static gboolean chance(gint n) {
    return pick(n) == 0;
}

/* MIN(a, r) for a random r: the macro would evaluate pick() twice */
static gsize min_z(gsize a, gsize r) {
    return a < r ? a : r;
}

static void same(const gchar* what, gint round, gchar* c, gchar* r) {
    checks++;
    if (g_strcmp0(c, r) != 0 && failures++ < 5) {
        gsize i = 0;
        while (c && r && c[i] && c[i] == r[i]) i++;
        gsize from = i > 300 ? i - 300 : 0;
        fprintf(stderr, "DIFF %s (round %d) at %zu\n--- C:\n%.2000s\n--- Rust:\n%.2000s\n", what, round, i,
                c ? c + from : "(NULL)", r ? r + from : "(NULL)");
    }
    g_free(c);
    g_free(r);
}

static void app(GByteArray* a, guint8 v) {
    g_byte_array_append(a, &v, 1);
}

static void app32(GByteArray* a, guint32 v) {
    for (gint i = 0; i < 4; i++) app(a, (guint8)(v >> (8 * i)));
}

static void rand_bytes(GByteArray* a, gint n) {
    for (gint i = 0; i < n; i++) app(a, (guint8)pick(256));
}

static void uleb(GByteArray* a, guint64 v) {
    do {
        guint8 b = v & 0x7F;
        v >>= 7;
        if (v) b |= 0x80;
        app(a, b);
    } while (v);
}

static void zigzag(GByteArray* a, gint64 v) {
    uleb(a, ((guint64)v << 1) ^ (guint64)(v >> 63));
}

static void damage(GByteArray* a, gint rate) {
    if (a->len > 0 && chance(rate)) {
        for (gint i = pick(3) + 1; i > 0; i--) a->data[pick((gint)a->len)] = (guint8)pick(256);
    }
    if (a->len > 0 && chance(rate * 2)) g_byte_array_set_size(a, (guint)pick((gint)a->len + 1));
}

/* ---- Compressors ---- */

/* Random data with repeats (copies find something) */
static GByteArray* rand_data(gint n) {
    GByteArray* a = g_byte_array_new();
    while ((gint)a->len < n) {
        if (a->len > 4 && chance(2)) {
            gint off = pick((gint)a->len) + 1, len = pick(40) + 1;
            for (gint i = 0; i < len && (gint)a->len < n; i++) app(a, a->data[a->len - off]);
        } else {
            app(a, (guint8)(chance(3) ? 'a' + pick(4) : pick(256)));
        }
    }
    return a;
}

static void snappy_literal(GByteArray* o, const guint8* d, gsize n) {
    gsize m = n - 1;
    if (m < 60 && !chance(4)) {
        app(o, (guint8)(m << 2));
    } else {
        gint nb = m < 256 ? 1 : m < 65536 ? 2 : 3;
        if (chance(5)) nb = 4;
        app(o, (guint8)((59 + nb) << 2));
        for (gint i = 0; i < nb; i++) app(o, (guint8)(m >> (8 * i)));
    }
    g_byte_array_append(o, d, (guint)n);
}

/* Snappy of data: literals and copies (1, 2 and 4-byte offsets) */
static GByteArray* snappy(const GByteArray* d) {
    GByteArray* o = g_byte_array_new();
    if (chance(8)) {
        /* The length padded with empty groups (5 or 6 bytes) */
        gint n = 4 + pick(2);
        for (gint k = 0; k < n; k++) app(o, (guint8)((k == 0 ? d->len & 0x7F : 0) | 0x80));
        app(o, 0);
        if (d->len >= 128) g_byte_array_set_size(o, 0), uleb(o, d->len);
    } else {
        uleb(o, d->len);
    }
    gsize i = 0;
    while (i < d->len) {
        gsize left = d->len - i;
        if (i > 0 && chance(2)) {
            /* A copy of what came before: find a run */
            gsize off = (gsize)pick((gint)MIN(i, 2047)) + 1;
            gsize len = 0;
            while (len < MIN(left, 64) && d->data[i + len] == d->data[i + len - off]) len++;
            if (len >= 4) {
                gint kind = len <= 11 && off < 2048 && !chance(3) ? 1 : chance(4) ? 3 : 2;
                if (kind == 1) {
                    app(o, (guint8)(1 | ((len - 4) << 2) | ((off >> 8) << 5)));
                    app(o, (guint8)off);
                } else if (kind == 2) {
                    app(o, (guint8)(2 | ((len - 1) << 2)));
                    app(o, (guint8)off);
                    app(o, (guint8)(off >> 8));
                } else {
                    app(o, (guint8)(3 | ((len - 1) << 2)));
                    app32(o, (guint32)off);
                }
                i += len;
                continue;
            }
        }
        gsize n = min_z(left, (gsize)pick(80) + 1);
        snappy_literal(o, d->data + i, n);
        i += n;
    }
    return o;
}

static void lz4_len(GByteArray* o, gsize v) {
    while (v >= 255) {
        app(o, 255);
        v -= 255;
    }
    app(o, (guint8)v);
}

/* An LZ4 block of data: sequences of literals and matches */
static GByteArray* lz4(const guint8* d, gsize n) {
    GByteArray* o = g_byte_array_new();
    gsize i = 0;
    while (TRUE) {
        gsize lit = min_z(n - i, (gsize)pick(300));
        gsize at = i + lit;
        gsize off = 0, len = 0;
        if (at > 0 && at < n && n - at >= 5) {
            off = (gsize)pick((gint)MIN(at, 65535)) + 1;
            while (at + len < n && len < 300 && d[at + len] == d[at + len - off]) len++;
        }
        if (len < 4) {
            /* The last sequence: literals only */
            lit = n - i;
            app(o, (guint8)(MIN(lit, 15) << 4));
            if (lit >= 15) lz4_len(o, lit - 15);
            g_byte_array_append(o, d + i, (guint)lit);
            break;
        }
        gsize m = len - 4;
        app(o, (guint8)((MIN(lit, 15) << 4) | MIN(m, 15)));
        if (lit >= 15) lz4_len(o, lit - 15);
        g_byte_array_append(o, d + i, (guint)lit);
        app(o, (guint8)off);
        app(o, (guint8)(off >> 8));
        if (m >= 15) lz4_len(o, m - 15);
        i = at + len;
        if (i == n) {
            app(o, 0); /* an empty last sequence */
            break;
        }
    }
    return o;
}

static void be32(GByteArray* a, guint32 v) {
    for (gint i = 3; i >= 0; i--) app(a, (guint8)(v >> (8 * i)));
}

static GByteArray* lz4_hadoop(const GByteArray* d) {
    if (chance(4)) return lz4(d->data, d->len); /* a bare block */
    GByteArray* o = g_byte_array_new();
    gsize i = 0;
    do {
        gsize n = min_z(d->len - i, (gsize)pick(200) + 1);
        GByteArray* b = lz4(d->data + i, n);
        be32(o, (guint32)n);
        be32(o, b->len);
        g_byte_array_append(o, b->data, b->len);
        g_byte_array_free(b, TRUE);
        i += n;
    } while (i < d->len);
    return o;
}

static GByteArray* gzip(const GByteArray* d) {
    GConverter* conv = G_CONVERTER(g_zlib_compressor_new(G_ZLIB_COMPRESSOR_FORMAT_GZIP, pick(10)));
    GByteArray* o = g_byte_array_new();
    gsize in = 0;
    guint8 buf[4096];
    while (TRUE) {
        gsize r = 0, w = 0;
        GConverterResult res = g_converter_convert(conv, d->data + in, d->len - in, buf, sizeof buf,
                                                   G_CONVERTER_INPUT_AT_END, &r, &w, NULL);
        in += r;
        g_byte_array_append(o, buf, (guint)w);
        if (res == G_CONVERTER_FINISHED || res == G_CONVERTER_ERROR) break;
    }
    g_object_unref(conv);
    if (chance(10)) rand_bytes(o, pick(4)); /* trailing bytes */
    return o;
}

static GByteArray* compress(gint codec, const GByteArray* d) {
    GByteArray* o;
    switch (codec) {
    case PARQUET_SNAPPY: return snappy(d);
    case PARQUET_GZIP: return gzip(d);
    case PARQUET_LZ4: return lz4_hadoop(d);
    case PARQUET_LZ4_RAW: return lz4(d->data, d->len);
    case PARQUET_ZSTD: {
        o = g_byte_array_sized_new((guint)ZSTD_compressBound(d->len));
        g_byte_array_set_size(o, (guint)ZSTD_compressBound(d->len));
        gsize n = ZSTD_compress(o->data, o->len, d->data, d->len, 1 + pick(5));
        g_byte_array_set_size(o, ZSTD_isError(n) ? 0 : (guint)n);
        return o;
    }
    default:
        o = g_byte_array_new();
        g_byte_array_append(o, d->data, d->len);
        return o;
    }
}

static gchar* err_text(GError* e) {
    return g_strdup_printf("%s %d [%s]", e ? g_quark_to_string(e->domain) : "-", e ? e->code : -1,
                           e ? e->message : "-");
}

static void test_decompress(gint round) {
    gint codec = chance(10) ? pick(10) - 1 : (gint[]){ 0, 1, 2, 5, 6, 7 }[pick(6)];
    GByteArray* d = rand_data(chance(10) ? 0 : pick(chance(5) ? 3000 : 300));
    GByteArray* in = chance(15) ? g_byte_array_new() : compress(codec < 0 ? 0 : codec, d);
    if (chance(15)) rand_bytes(in, pick(50));
    damage(in, 6);
    gsize out_len = d->len;
    if (chance(8)) out_len = (gsize)pick((gint)d->len + 10);
    guchar* oc = g_malloc0(out_len + 1);
    guchar* orr = g_malloc0(out_len + 1);
    GError *ec = NULL, *er = NULL;
    gboolean with_err = !chance(5);
    gboolean bc = c_parquet_decompress(codec, in->data, in->len, oc, out_len, with_err ? &ec : NULL);
    gboolean br = parquet_decompress(codec, in->data, in->len, orr, out_len, with_err ? &er : NULL);
    if (bc) decompress_ok++;
    gchar* hc = bc ? g_compute_checksum_for_data(G_CHECKSUM_SHA1, oc, out_len) : g_strdup("-");
    gchar* hr = br ? g_compute_checksum_for_data(G_CHECKSUM_SHA1, orr, out_len) : g_strdup("-");
    gchar* ec_t = err_text(ec);
    gchar* er_t = err_text(er);
    same("decompress", round, g_strdup_printf("%d %d %s %s", codec, bc, hc, ec_t),
         g_strdup_printf("%d %d %s %s", codec, br, hr, er_t));
    g_free(hc);
    g_free(hr);
    g_free(ec_t);
    g_free(er_t);
    g_clear_error(&ec);
    g_clear_error(&er);
    g_free(oc);
    g_free(orr);
    g_byte_array_free(in, TRUE);
    g_byte_array_free(d, TRUE);
    for (gint c = -2; c < 10; c++) {
        checks++;
        if (c_parquet_codec_supported(c) != parquet_codec_supported(c) && failures++ < 5) {
            fprintf(stderr, "DIFF codec_supported %d\n", c);
        }
    }
}

/* ---- Values ---- */

static void rand_node(ParquetNode* n) {
    memset(n, 0, sizeof *n);
    static const gint LOGICAL[] = { 0, 0, 1, 4, 5, 6, 7, 8, 10, 11, 12, 13, 14, 15, 16, 2, 3 };
    n->type = pick(9) - (chance(20) ? 1 : 0);
    n->logical = LOGICAL[pick(G_N_ELEMENTS(LOGICAL))];
    n->unit = pick(4);
    n->scale = chance(5) ? pick(8) - 4 : pick(25);
    n->int_signed = chance(2);
    n->type_length = chance(5) ? pick(3) - 1 : pick(20) + 1;
    n->converted = -1;
}

static void value_bytes(GByteArray* a, const ParquetNode* n) {
    switch (pick(9)) {
    case 0: { /* text */
        static const gchar* const TEXTS[] = { "hello", "caf\xc3\xa9 \xe2\x82\xac", "a\tb\nc\x7f", "\xff\xfe bad",
                                              "nul\0x", "\xe2\x82", "{\"k\": 1}", "" };
        const gchar* t = TEXTS[pick(G_N_ELEMENTS(TEXTS))];
        g_byte_array_append(a, (const guint8*)t, t[0] == 'n' ? 5 : (guint)strlen(t));
        if (chance(4)) {
            for (gint i = pick(1200); i > 0; i--) app(a, chance(30) ? 0xC3 : 'x');
        } else if (chance(4)) {
            /* 4-byte characters: 200 of them fill the 800 bytes read */
            for (gint i = 195 + pick(10); i > 0; i--) g_byte_array_append(a, (const guint8*)"\xf0\x9f\x98\x80", 4);
        }
        break;
    }
    case 1: { /* special numbers */
        static const guint64 D[] = { 0x7FF8000000000000ull, 0xFFF0000000000000ull, 0x7FF0000000000000ull,
                                     0x3FB999999999999Aull, 0x0000000000000001ull, 0xC08F400000000000ull };
        guint64 v = D[pick(G_N_ELEMENTS(D))];
        if (n->type == PARQUET_FLOAT) {
            static const guint32 F[] = { 0x7FC00000, 0xFF800000, 0x3DCCCCCD, 0x00000001, 0x4479C000 };
            app32(a, F[pick(G_N_ELEMENTS(F))]);
        } else {
            for (gint i = 0; i < 8; i++) app(a, (guint8)(v >> (8 * i)));
        }
        break;
    }
    case 2: { /* half floats */
        static const guint16 H[] = { 0x3C00, 0x7C00, 0xFC00, 0x7E00, 0x0001, 0x3555, 0xC000, 0x7BFF };
        guint16 h = H[pick(G_N_ELEMENTS(H))];
        app(a, (guint8)h);
        app(a, (guint8)(h >> 8));
        break;
    }
    case 3: { /* Impala timestamps */
        gint64 nanos = chance(5) ? -1 : (gint64)pick(86400) * 1000000000 + pick(1000000000);
        guint32 day = 2440588 + (guint32)(pick(200000) - 100000);
        if (chance(6)) day = (guint32)g_rand_int(rnd);
        for (gint i = 0; i < 8; i++) app(a, (guint8)((guint64)nanos >> (8 * i)));
        app32(a, day);
        break;
    }
    case 4: { /* integers far out and near */
        static const gint64 V[] = { 0, 1, -1, 86400, -86400, G_MAXINT64, G_MININT64, 1000000000000000LL,
                                    253402300800LL, -62135596801LL, 1700000000123LL, 4294967295LL };
        gint64 v = V[pick(G_N_ELEMENTS(V))] + (chance(2) ? pick(1000) : 0);
        for (gint i = 0; i < 8; i++) app(a, (guint8)((guint64)v >> (8 * i)));
        break;
    }
    case 5: { /* big-endian decimals with sign bytes */
        gint lead = pick(12);
        guint8 sign = chance(2) ? 0xFF : 0;
        for (gint i = 0; i < lead; i++) app(a, sign);
        rand_bytes(a, pick(10));
        break;
    }
    default:
        rand_bytes(a, chance(10) ? 0 : pick(40));
        break;
    }
}

static void test_format(gint round) {
    ParquetNode n;
    rand_node(&n);
    GByteArray* a = g_byte_array_new();
    if (chance(10)) {
        /* A string past the 800 bytes read, in 4-byte characters */
        n.type = PARQUET_BYTE_ARRAY;
        n.logical = chance(2) ? PARQUET_LOGICAL_STRING : PARQUET_LOGICAL_NONE;
        for (gint i = 198 + pick(6); i > 0; i--) g_byte_array_append(a, (const guint8*)"\xf0\x9f\x98\x80", 4);
    } else {
        value_bytes(a, &n);
    }
    const guint8* b = a->data != NULL ? a->data : (const guint8*)"";
    same("format_value", round, c_parquet_format_value(&n, b, a->len), parquet_format_value(&n, b, a->len));
    g_byte_array_free(a, TRUE);
}

/* ---- Pages ---- */

/* Thrift compact field: header then value */
static void t_field(GByteArray* a, gint* last, gint id, gint type) {
    if (id > *last && id - *last <= 15) {
        app(a, (guint8)(((id - *last) << 4) | type));
    } else {
        app(a, (guint8)type);
        zigzag(a, id);
    }
    *last = id;
}

static void t_i32(GByteArray* a, gint* last, gint id, gint32 v) {
    t_field(a, last, id, 5);
    zigzag(a, v);
}

typedef struct {
    gint type, encoding, def_enc, rep_enc;
    gint32 uncompressed, compressed, num_values, def_len, rep_len, num_nulls, num_rows;
    gboolean is_compressed, has_compressed_flag;
} PageSpec;

static void page_header(GByteArray* a, const PageSpec* p) {
    gint last = 0;
    t_i32(a, &last, 1, p->type);
    t_i32(a, &last, 2, p->uncompressed);
    t_i32(a, &last, 3, p->compressed);
    if (chance(6)) t_i32(a, &last, 4, (gint32)g_rand_int(rnd)); /* crc */
    gint sub = p->type == PARQUET_PAGE_DICTIONARY ? 7 : p->type == PARQUET_PAGE_DATA_V2 ? 8 : 5;
    if (p->type == PARQUET_PAGE_INDEX) sub = 6;
    t_field(a, &last, sub, 12);
    gint l2 = 0;
    if (sub == 5) {
        t_i32(a, &l2, 1, p->num_values);
        t_i32(a, &l2, 2, p->encoding);
        t_i32(a, &l2, 3, p->def_enc);
        t_i32(a, &l2, 4, p->rep_enc);
        if (chance(5)) {
            t_field(a, &l2, 5, 12); /* statistics: a binary */
            gint l3 = 0;
            t_field(a, &l3, 1, 8);
            gint n = chance(20) ? 70000 : pick(20);
            uleb(a, (guint64)n);
            rand_bytes(a, n);
            app(a, 0);
        }
    } else if (sub == 7) {
        t_i32(a, &l2, 1, p->num_values);
        t_i32(a, &l2, 2, p->encoding);
        if (chance(3)) t_field(a, &l2, 3, chance(2) ? 1 : 2);
    } else if (sub == 8) {
        t_i32(a, &l2, 1, p->num_values);
        t_i32(a, &l2, 2, p->num_nulls);
        t_i32(a, &l2, 3, p->num_rows);
        t_i32(a, &l2, 4, p->encoding);
        t_i32(a, &l2, 5, p->def_len);
        t_i32(a, &l2, 6, p->rep_len);
        if (p->has_compressed_flag) t_field(a, &l2, 7, p->is_compressed ? 1 : 2);
    }
    app(a, 0);
    app(a, 0);
}

/* RLE / bit-packed hybrid of values of width bits */
static void hybrid(GByteArray* a, const guint32* v, gsize n, guint width) {
    gsize i = 0;
    while (i < n) {
        if (chance(2)) {
            gsize run = 1;
            while (i + run < n && v[i + run] == v[i] && run < 300) run++;
            uleb(a, (guint64)run << 1);
            for (guint b = 0; b < (width + 7) / 8; b++) app(a, (guint8)(v[i] >> (8 * b)));
            i += run;
        } else {
            gsize groups = min_z((n - i + 7) / 8, (gsize)pick(4) + 1);
            uleb(a, (guint64)(groups << 1 | 1));
            guint64 acc = 0;
            guint bits = 0;
            for (gsize k = 0; k < groups * 8; k++) {
                guint64 x = i + k < n ? v[i + k] : 0;
                acc |= (x & ((width < 64 ? (1ull << width) : 0) - 1)) << bits;
                bits += width;
                while (bits >= 8) {
                    app(a, (guint8)acc);
                    acc >>= 8;
                    bits -= 8;
                }
            }
            if (bits > 0) app(a, (guint8)acc);
            i += groups * 8;
        }
    }
}

static guint bits_of(guint64 m) {
    guint b = 0;
    while (m) {
        b++;
        m >>= 1;
    }
    return b;
}

/* DELTA_BINARY_PACKED of n values */
static void delta(GByteArray* a, const gint64* v, gsize n) {
    guint64 minis = (guint64[]){ 1, 2, 4 }[pick(3)], per = 8 * (guint64)(pick(4) + 1);
    if (chance(25)) per = (guint64[]){ 4, 12, 20 }[pick(3)]; /* not a multiple of 8 */
    uleb(a, minis * per);
    uleb(a, minis);
    uleb(a, n);
    zigzag(a, n > 0 ? v[0] : (gint64)pick(100));
    gsize i = 1;
    while (i < n) {
        gsize block = MIN(n - i, minis * per);
        gint64 min = G_MAXINT64;
        for (gsize k = 0; k < block; k++) min = MIN(min, (gint64)((guint64)v[i + k] - (guint64)v[i + k - 1]));
        zigzag(a, min);
        guint8 widths[4] = { 0 };
        for (guint64 m = 0; m < minis; m++) {
            guint64 mx = 0;
            for (gsize k = m * per; k < MIN(block, (m + 1) * per); k++) {
                guint64 dlt = (guint64)v[i + k] - (guint64)v[i + k - 1] - (guint64)min;
                mx = MAX(mx, dlt);
            }
            widths[m] = (guint8)bits_of(mx);
            if (chance(40)) widths[m] = (guint8)(65 + pick(3));
            app(a, widths[m]);
        }
        for (guint64 m = 0; m < minis && m * per < block; m++) {
            guint w = MIN(widths[m], 64);
            guint64 acc = 0;
            guint bits = 0;
            for (guint64 k = 0; k < per; k++) {
                gsize at = (gsize)(m * per + k);
                guint64 dlt = at < block ? (guint64)v[i + at] - (guint64)v[i + at - 1] - (guint64)min : 0;
                for (guint b = 0; b < w; b++) {
                    acc |= ((dlt >> b) & 1) << bits;
                    if (++bits == 8) {
                        app(a, (guint8)acc);
                        acc = 0;
                        bits = 0;
                    }
                }
            }
        }
        i += block;
    }
}

typedef struct {
    ParquetNode node;
    ParquetLeaf leaf;
} Col;

/* A value in the PLAIN layout of the node */
static void plain_value(GByteArray* a, const ParquetNode* n, gboolean with_len) {
    GByteArray* b = g_byte_array_new();
    gsize w = n->type == PARQUET_INT32 || n->type == PARQUET_FLOAT ? 4 : n->type == PARQUET_INT96 ? 12
            : n->type == PARQUET_FIXED_LEN_BYTE_ARRAY ? (gsize)MAX(n->type_length, 0) : 8;
    if (n->type == PARQUET_BYTE_ARRAY) {
        value_bytes(b, n);
        if (b->len > 300 && chance(2)) g_byte_array_set_size(b, 300);
        if (with_len) app32(a, b->len);
    } else {
        value_bytes(b, n);
        while (b->len < w) app(b, (guint8)pick(256));
        g_byte_array_set_size(b, (guint)w);
    }
    g_byte_array_append(a, b->data, b->len);
    g_byte_array_free(b, TRUE);
}

/* The values section of a data page with n present values */
static gint values_section(GByteArray* a, const Col* c, gsize n, gboolean dict, gint dict_len) {
    const ParquetNode* nd = &c->node;
    if (dict) {
        guint w = (guint)pick(6) + bits_of((guint64)MAX(dict_len, 1));
        if (chance(20)) w = 40;
        app(a, (guint8)w);
        guint32* ix = g_new(guint32, MAX(n, 1));
        for (gsize i = 0; i < n; i++) ix[i] = (guint32)pick(dict_len + (chance(20) ? 3 : 0)) & ((1u << MIN(w, 31)) - 1);
        hybrid(a, ix, n, MIN(w, 32));
        g_free(ix);
        return chance(2) ? PARQUET_RLE_DICTIONARY : PARQUET_PLAIN_DICTIONARY;
    }
    gint enc = PARQUET_PLAIN;
    gint k = pick(10);
    if (nd->type == PARQUET_BOOLEAN && k < 4) enc = PARQUET_RLE;
    else if ((nd->type == PARQUET_INT32 || nd->type == PARQUET_INT64) && k < 4) enc = PARQUET_DELTA_BINARY_PACKED;
    else if (nd->type == PARQUET_BYTE_ARRAY && k < 2) enc = PARQUET_DELTA_LENGTH_BYTE_ARRAY;
    else if (nd->type == PARQUET_BYTE_ARRAY && k < 4) enc = PARQUET_DELTA_BYTE_ARRAY;
    else if (k < 6 && nd->type != PARQUET_BYTE_ARRAY) enc = PARQUET_BYTE_STREAM_SPLIT;
    if (chance(30)) enc = pick(11);
    switch (enc) {
    case PARQUET_RLE: {
        guint32* bits = g_new(guint32, MAX(n, 1));
        for (gsize i = 0; i < n; i++) bits[i] = (guint32)pick(2);
        GByteArray* h = g_byte_array_new();
        hybrid(h, bits, n, 1);
        app32(a, chance(15) ? h->len + 5 : h->len);
        g_byte_array_append(a, h->data, h->len);
        g_byte_array_free(h, TRUE);
        g_free(bits);
        break;
    }
    case PARQUET_DELTA_BINARY_PACKED: {
        gint64* v = g_new(gint64, MAX(n, 1));
        gint64 x = pick(1000) - 500;
        for (gsize i = 0; i < n; i++) {
            x += chance(10) ? (gint64)g_rand_int(rnd) * (chance(2) ? 1 : -1) : pick(50) - 20;
            v[i] = nd->type == PARQUET_INT32 ? (gint32)x : x;
        }
        delta(a, v, n + (chance(15) ? (gsize)pick(3) : 0) - (n > 0 && chance(15) ? 1 : 0));
        g_free(v);
        break;
    }
    case PARQUET_DELTA_LENGTH_BYTE_ARRAY: case PARQUET_DELTA_BYTE_ARRAY: {
        GPtrArray* strs = g_ptr_array_new_with_free_func((GDestroyNotify)g_bytes_unref);
        for (gsize i = 0; i < n; i++) {
            GByteArray* b = g_byte_array_new();
            if (i > 0 && chance(2)) {
                GBytes* prev = g_ptr_array_index(strs, i - 1);
                g_byte_array_append(b, g_bytes_get_data(prev, NULL), (guint)min_z(g_bytes_get_size(prev), (gsize)pick(6)));
            }
            plain_value(b, nd, FALSE);
            g_ptr_array_add(strs, g_byte_array_free_to_bytes(b));
        }
        gint64* lens = g_new(gint64, MAX(n, 1));
        gint64* pre = g_new(gint64, MAX(n, 1));
        GByteArray* data = g_byte_array_new();
        for (gsize i = 0; i < n; i++) {
            gsize len = 0;
            const guint8* s = g_bytes_get_data(g_ptr_array_index(strs, i), &len);
            gsize p = 0;
            if (enc == PARQUET_DELTA_BYTE_ARRAY && i > 0) {
                gsize pl = 0;
                const guint8* q = g_bytes_get_data(g_ptr_array_index(strs, i - 1), &pl);
                while (p < MIN(pl, len) && q[p] == s[p]) p++;
            }
            pre[i] = (gint64)p;
            lens[i] = (gint64)(len - p);
            g_byte_array_append(data, s + p, (guint)(len - p));
        }
        if (n > 0 && chance(20)) lens[pick((gint)n)] = -1;
        if (enc == PARQUET_DELTA_BYTE_ARRAY) delta(a, pre, n);
        delta(a, lens, n);
        g_byte_array_append(a, data->data, data->len);
        g_byte_array_free(data, TRUE);
        g_free(lens);
        g_free(pre);
        g_ptr_array_unref(strs);
        break;
    }
    case PARQUET_BYTE_STREAM_SPLIT: {
        GByteArray* flat = g_byte_array_new();
        for (gsize i = 0; i < n; i++) plain_value(flat, nd, FALSE);
        gsize w = n > 0 ? flat->len / n : 0;
        for (gsize b = 0; b < w; b++) {
            for (gsize i = 0; i < n; i++) app(a, flat->data[i * w + b]);
        }
        g_byte_array_free(flat, TRUE);
        break;
    }
    default:
        if (nd->type == PARQUET_BOOLEAN) {
            for (gsize i = 0; i < (n + 7) / 8; i++) app(a, (guint8)pick(256));
        } else {
            for (gsize i = 0; i < n; i++) plain_value(a, nd, TRUE);
        }
        break;
    }
    return enc;
}

/* Level entries of one page: a list of (rep, def) for some rows */
static gsize levels(const Col* c, gsize rows, guint32** rep, guint32** def, gsize* present) {
    GArray* r = g_array_new(FALSE, FALSE, sizeof(guint32));
    GArray* d = g_array_new(FALSE, FALSE, sizeof(guint32));
    gint mr = c->leaf.max_rep, md = c->leaf.max_def;
    *present = 0;
    gboolean bad = chance(15); /* one level past the maximum somewhere */
    for (gsize row = 0; row < rows; row++) {
        gint n = mr == 0 ? 1 : pick(5);
        if (n == 0) n = 1;
        for (gint e = 0; e < n; e++) {
            guint32 rv = e == 0 ? 0 : (guint32)(pick(mr) + 1);
            guint32 dv = chance(4) ? (guint32)pick(md + 1) : (guint32)md;
            if (bad && chance(20)) {
                bad = FALSE;
                if (chance(2)) dv = (guint32)md + 1;
                else if (mr > 0) rv = (guint32)mr + 1;
            }
            g_array_append_val(r, rv);
            g_array_append_val(d, dv);
            if ((gint)dv == md) (*present)++;
        }
    }
    gsize n = r->len;
    *rep = (guint32*)g_array_free(r, FALSE);
    *def = (guint32*)g_array_free(d, FALSE);
    return n;
}

static void level_section(GByteArray* a, const guint32* v, gsize n, gint max, gboolean prefixed) {
    if (max == 0) return;
    GByteArray* h = g_byte_array_new();
    hybrid(h, v, n, bits_of((guint64)max));
    if (chance(20) && h->len > 0) g_byte_array_set_size(h, (guint)pick((gint)h->len));
    if (prefixed) app32(a, chance(30) ? h->len + 9 : h->len);
    g_byte_array_append(a, h->data, h->len);
    g_byte_array_free(h, TRUE);
}

/* One chunk of pages; its ParquetChunk */
static void chunk(GByteArray* file, const Col* c, gint64 rows, ParquetChunk* ch) {
    memset(ch, 0, sizeof *ch);
    ch->codec = chance(3) ? 0 : (gint[]){ 1, 2, 5, 6, 7, 7, 4 }[pick(7)];
    ch->type = c->node.type;
    gint64 start = file->len;
    gboolean use_dict = chance(3);
    gint dict_len = 0;
    gint pages = pick(4) + 1;
    gsize left = (gsize)MAX(rows, 0);
    for (gint pg = -1; pg < pages; pg++) {
        PageSpec ps = { 0 };
        GByteArray* body = g_byte_array_new();
        gsize levels_len = 0;
        if (pg == -1) {
            if (!use_dict) {
                g_byte_array_free(body, TRUE);
                continue;
            }
            ps.type = PARQUET_PAGE_DICTIONARY;
            dict_len = pick(12) + (chance(10) ? 0 : 1);
            ps.num_values = dict_len + (chance(20) ? 3 : 0);
            ps.encoding = chance(15) ? PARQUET_RLE : chance(2) ? PARQUET_PLAIN : PARQUET_PLAIN_DICTIONARY;
            if (c->node.type == PARQUET_BOOLEAN) {
                for (gint i = 0; i < (dict_len + 7) / 8; i++) app(body, (guint8)pick(256));
            } else {
                for (gint i = 0; i < dict_len; i++) plain_value(body, &c->node, TRUE);
            }
        } else {
            if (chance(15)) {
                ps.type = PARQUET_PAGE_INDEX;
                rand_bytes(body, pick(20));
            } else {
                gsize rows_here = pg == pages - 1 ? left : min_z(left, (gsize)pick(60));
                left -= rows_here;
                guint32 *rep, *def;
                gsize present = 0;
                gsize n = levels(c, rows_here, &rep, &def, &present);
                ps.type = chance(3) ? PARQUET_PAGE_DATA_V2 : PARQUET_PAGE_DATA;
                ps.num_values = (gint32)n + (chance(20) ? pick(5) - 2 : 0);
                if (ps.num_values < 0) ps.num_values = 0;
                ps.def_enc = chance(30) ? PARQUET_BIT_PACKED : PARQUET_RLE;
                ps.rep_enc = chance(30) ? PARQUET_BIT_PACKED : PARQUET_RLE;
                gboolean v2 = ps.type == PARQUET_PAGE_DATA_V2;
                level_section(body, rep, n, c->leaf.max_rep, !v2);
                gsize after_rep = body->len;
                level_section(body, def, n, c->leaf.max_def, !v2);
                ps.rep_len = (gint32)after_rep + (chance(30) ? pick(3) - 1 : 0);
                ps.def_len = (gint32)(body->len - after_rep) + (chance(30) ? pick(3) - 1 : 0);
                if (ps.rep_len < 0) ps.rep_len = 0;
                if (ps.def_len < 0) ps.def_len = 0;
                levels_len = v2 ? MIN(body->len, (gsize)ps.rep_len + (gsize)ps.def_len) : 0;
                ps.encoding = values_section(body, c, present, use_dict && !chance(10), dict_len);
                ps.num_nulls = (gint32)(n - present);
                ps.num_rows = (gint32)rows_here;
                ps.has_compressed_flag = chance(2);
                ps.is_compressed = chance(4) ? FALSE : TRUE;
                g_free(rep);
                g_free(def);
            }
        }
        damage(body, 30);
        /* Compression after the v2 levels */
        gboolean compressed = ch->codec != 0 && (ps.type != PARQUET_PAGE_DATA_V2 || !ps.has_compressed_flag || ps.is_compressed);
        GByteArray* stored = g_byte_array_new();
        if (compressed) {
            GByteArray* rest = g_byte_array_new();
            levels_len = MIN(levels_len, body->len);
            g_byte_array_append(rest, body->data + levels_len, body->len - (guint)levels_len);
            GByteArray* z = compress(ch->codec, rest);
            g_byte_array_append(stored, body->data, (guint)levels_len);
            g_byte_array_append(stored, z->data, z->len);
            g_byte_array_free(z, TRUE);
            g_byte_array_free(rest, TRUE);
        } else {
            g_byte_array_append(stored, body->data, body->len);
        }
        damage(stored, 50);
        ps.uncompressed = (gint32)body->len + (chance(25) ? pick(5) - 2 : 0);
        ps.compressed = (gint32)stored->len + (chance(40) ? pick(5) - 2 : 0);
        if (ps.uncompressed < 0) ps.uncompressed = 0;
        if (ps.compressed < 0) ps.compressed = 0;
        if (pg == -1) ch->dictionary_page_offset = file->len;
        else if (ch->data_page_offset == 0) ch->data_page_offset = file->len;
        page_header(file, &ps);
        g_byte_array_append(file, stored->data, stored->len);
        g_byte_array_free(stored, TRUE);
        g_byte_array_free(body, TRUE);
    }
    if (ch->data_page_offset == 0) ch->data_page_offset = file->len;
    ch->compressed_size = (gint64)file->len - start + (chance(15) ? pick(40) - 20 : 0);
    if (chance(30)) ch->data_page_offset = chance(2) ? 2 : (gint64)file->len + 100;
    if (chance(15)) ch->dictionary_page_offset = -1;
    ch->external = chance(60);
}

static gboolean read_mem(gpointer source, guint64 offset, guchar* buf, gsize len) {
    GByteArray* a = source;
    if (a->len > 0 && a->data[0] == 'X') return FALSE; /* a failing read */
    if (offset > a->len || len > a->len - offset) return FALSE;
    if (len > 0) memcpy(buf, a->data + offset, len);
    return TRUE;
}

static gchar* run_column(gboolean rust, const ParquetMeta* meta, guint leaf, GByteArray* file, guint64 size,
                         guint max_rows, guint pre) {
    GPtrArray* cells = g_ptr_array_new_with_free_func(g_free);
    for (guint i = 0; i < pre; i++) g_ptr_array_add(cells, i % 2 ? NULL : g_strdup("pre"));
    GError* e = NULL;
    gboolean ok = rust ? parquet_column_read(meta, leaf, read_mem, file, size, max_rows, cells, &e)
                       : c_parquet_column_read(meta, leaf, read_mem, file, size, max_rows, cells, &e);
    GString* s = g_string_new(NULL);
    gchar* et = err_text(e);
    g_string_append_printf(s, "%d %s %u", ok, et, cells->len);
    g_free(et);
    if (!rust && ok) columns_ok++;
    if (!rust) {
        const gchar* k = ok ? "ok" : e != NULL ? e->message : "no error";
        g_hash_table_replace(outcomes, g_strdup(k), GINT_TO_POINTER(GPOINTER_TO_INT(g_hash_table_lookup(outcomes, k)) + 1));
    }
    for (guint i = 0; i < cells->len; i++) {
        const gchar* t = g_ptr_array_index(cells, i);
        if (!rust) {
            cells_seen++;
            if (t != NULL) cells_text++;
        }
        g_string_append_printf(s, "\n%s", t ? t : "(null)");
    }
    g_clear_error(&e);
    g_ptr_array_unref(cells);
    return g_string_free(s, FALSE);
}

static void test_column(gint round) {
    Col c;
    rand_node(&c.node);
    if (c.node.type < 0) c.node.type = 6;
    if (c.node.type > 7) c.node.type = 1;
    if (c.node.type == PARQUET_FIXED_LEN_BYTE_ARRAY && chance(2)) c.node.type_length = 16;
    memset(&c.leaf, 0, sizeof c.leaf);
    c.leaf.node = 0;
    gint kind = pick(4);
    if (kind == 0) {
        c.leaf.max_def = 0;
    } else if (kind == 1) {
        c.leaf.max_def = 1;
    } else {
        c.leaf.max_rep = chance(10) ? 9 : pick(3) + 1;
        gint d = 0;
        for (gint k = 0; k < MIN(c.leaf.max_rep, PARQUET_MAX_REP); k++) {
            d += pick(2) + 1;
            c.leaf.rep_def[k] = d;
        }
        c.leaf.max_def = d + pick(2);
    }
    ParquetMeta meta = { 0 };
    meta.n_nodes = 1;
    meta.nodes = &c.node;
    meta.n_leaves = 1;
    meta.leaves = &c.leaf;
    GByteArray* file = g_byte_array_new();
    g_byte_array_append(file, (const guint8*)"PAR1", 4);
    gint groups = pick(4);
    ParquetRowGroup rg[4];
    ParquetChunk chunks[4];
    for (gint g = 0; g < groups; g++) {
        memset(&rg[g], 0, sizeof rg[g]);
        rg[g].num_rows = chance(15) ? 0 : pick(80) + 1;
        chunk(file, &c, rg[g].num_rows + (chance(10) ? pick(10) - 5 : 0), &chunks[g]);
        if (chance(10)) rg[g].num_rows += pick(20);
        if (chance(60)) rg[g].num_rows = -1;
        rg[g].n_chunks = 1;
        rg[g].chunks = chance(40) ? NULL : &chunks[g];
    }
    meta.n_row_groups = (guint)groups;
    meta.row_groups = rg;
    if (chance(60)) file->data[0] = 'X';
    guint64 size = file->len - (chance(20) ? (guint)pick((gint)MIN(file->len, 30)) : 0);
    guint max_rows = chance(10) ? 0 : (guint)pick(300) + 1;
    guint pre = chance(5) ? (guint)pick(5) : 0;
    same("column_read", round, run_column(FALSE, &meta, 0, file, size, max_rows, pre),
         run_column(TRUE, &meta, 0, file, size, max_rows, pre));
    g_byte_array_free(file, TRUE);
}

/* ---- Fixtures ---- */

static void test_fixture(gint round, const gchar* path) {
    gchar* data = NULL;
    gsize len = 0;
    if (!g_file_get_contents(path, &data, &len, NULL) || len < 12) return;
    guint32 flen = (guint32)(guchar)data[len - 8] | (guint32)(guchar)data[len - 7] << 8 |
                   (guint32)(guchar)data[len - 6] << 16 | (guint32)(guchar)data[len - 5] << 24;
    ParquetMeta* meta = flen + 8 <= len ? parquet_meta_parse((const guchar*)data + len - 8 - flen, flen, NULL) : NULL;
    if (meta == NULL) {
        g_free(data);
        return;
    }
    GByteArray* file = g_byte_array_new();
    g_byte_array_append(file, (const guint8*)data, (guint)len);
    if (!chance(3)) {
        gsize page_area = len - 8 - flen;
        for (gint i = pick(4) + 1; i > 0 && page_area > 4; i--) file->data[4 + pick((gint)page_area - 4)] = (guint8)pick(256);
    }
    guint max_rows = (guint)pick(300) + 1;
    for (guint l = 0; l < meta->n_leaves; l++) {
        same(path, round, run_column(FALSE, meta, l, file, file->len, max_rows, 0),
             run_column(TRUE, meta, l, file, file->len, max_rows, 0));
    }
    parquet_meta_free(meta);
    g_byte_array_free(file, TRUE);
    g_free(data);
}

int main(int argc, char** argv) {
    if (argc < 3) {
        fprintf(stderr, "usage: %s <rounds> <seed> [files.parquet...]\n", argv[0]);
        return 2;
    }
    gint rounds = atoi(argv[1]);
    rnd = g_rand_new_with_seed((guint32)strtoul(argv[2], NULL, 10));
    outcomes = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, NULL);
    for (gint round = 0; round < rounds; round++) {
        test_decompress(round);
        test_format(round);
        test_format(round);
        test_column(round);
        if (argc > 3 && round % 10 == 0) test_fixture(round, argv[3 + pick(argc - 3)]);
    }
    printf("%d rounds, %ld checks, %d differences\n", rounds, checks, failures);
    if (g_getenv("DIFF_VERBOSE") != NULL) {
        printf("decompressed %ld, columns read %ld, cells %ld (%ld with text)\n", decompress_ok, columns_ok, cells_seen,
               cells_text);
        GHashTableIter it;
        gpointer k, v;
        g_hash_table_iter_init(&it, outcomes);
        while (g_hash_table_iter_next(&it, &k, &v)) printf("  %6d %s\n", GPOINTER_TO_INT(v), (const gchar*)k);
    }
    return failures == 0 ? 0 : 1;
}
