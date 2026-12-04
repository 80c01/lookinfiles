/* Differential test: old C media_tags (c_*, tools/rust_diff/media_tags_old.c)
 * vs the Rust port. usage: run <iterations> <seed> [media files...].
 * Synthetic files of every format read (ID3v2.2-2.4 + MPEG frames, ID3v1,
 * FLAC, Ogg Opus / Vorbis / Theora, MP4, WAVE), many damaged, then each
 * file given whole and damaged; every field, the cover, the technical line
 * and media_tags_format_duration() compared. */
#include "media/media_tags.h"

#include <glib/gstdio.h>
#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

MediaTags* c_media_tags_read_file(const gchar* path);
void c_media_tags_free(MediaTags* tags);
gchar* c_media_tags_format_duration(gdouble seconds);
gchar* c_media_tags_technical_line(const MediaTags* tags);

static GRand* rnd;
static gint R(gint n) { return g_rand_int_range(rnd, 0, n); }
static gint failures;
static glong found;
static gchar* file;

static void same(const gchar* what, const gchar* input, gchar* c, gchar* r) {
    if (g_strcmp0(c, r) != 0 && failures++ < 5) {
        printf("DIFF %s (%s)\n  C:    %s\n  Rust: %s\n", what, input, c, r);
        if (failures == 1) {
            gchar* keep = g_strdup_printf("%s.fail", file);
            gchar* data;
            gsize len;
            if (g_file_get_contents(file, &data, &len, NULL)) g_file_set_contents(keep, data, (gssize)len, NULL);
            printf("  kept as %s\n", keep);
        }
    }
    g_free(c);
    g_free(r);
}

static gchar* dump(const MediaTags* t, gchar* (*line)(const MediaTags*)) {
    if (t == NULL) return g_strdup("NULL");
    found++;
    gsize clen = 0;
    const guchar* cover = t->cover ? g_bytes_get_data(t->cover, &clen) : NULL;
    gchar* sum = cover ? g_compute_checksum_for_data(G_CHECKSUM_SHA1, cover, clen) : g_strdup("-");
    gchar* tech = line(t);
    gchar* s = g_strdup_printf("ti=%s|ar=%s|al=%s|aa=%s|y=%s|tr=%s|g=%s|cm=%s|cov=%zu:%s|co=%s|sr=%u|ch=%u|bps=%u|br=%u|"
                               "d=%.17g|w=%u|h=%u|line=%s",
                               t->title, t->artist, t->album, t->album_artist, t->year, t->track, t->genre, t->comment,
                               clen, sum, t->codec, t->sample_rate, t->channels, t->bits_per_sample, t->bitrate,
                               t->duration, t->width, t->height, tech);
    g_free(sum);
    g_free(tech);
    return s;
}

static void check_file(const gchar* label) {
    MediaTags* c = c_media_tags_read_file(file);
    MediaTags* r = media_tags_read_file(file);
    same("read", label, dump(c, c_media_tags_technical_line), dump(r, media_tags_technical_line));
    c_media_tags_free(c);
    media_tags_free(r);
}

static void check_bytes(const gchar* label, const guint8* data, gsize len) {
    g_file_set_contents(file, (const gchar*)data, (gssize)len, NULL);
    check_file(label);
}

/* --- Builders --- */

static void put32be(GByteArray* b, guint32 v) {
    guint8 x[4] = { v >> 24, v >> 16, v >> 8, v };
    g_byte_array_append(b, x, 4);
}
static void put32le(GByteArray* b, guint32 v) {
    guint8 x[4] = { v, v >> 8, v >> 16, v >> 24 };
    g_byte_array_append(b, x, 4);
}
static void put(GByteArray* b, const void* data, gsize len) { g_byte_array_append(b, data, (guint)len); }
static void puts_(GByteArray* b, const gchar* s) { put(b, s, strlen(s)); }
static void put_random(GByteArray* b, gsize n) {
    for (gsize i = 0; i < n; i++) {
        guint8 c = (guint8)R(256);
        g_byte_array_append(b, &c, 1);
    }
}

static const gchar* WORDS[] = { "Title", "  Artist ", "Album", "", "Ünïcode", "2024", "3/12", "Rock", "a\0b", "x\xff",
                                "\xe9t\xe9", "comment" };
static const gchar* word(void) { return WORDS[R(G_N_ELEMENTS(WORDS))]; }

static void put_syncsafe(GByteArray* b, guint32 v) {
    guint8 x[4] = { (v >> 21) & 0x7F, (v >> 14) & 0x7F, (v >> 7) & 0x7F, v & 0x7F };
    g_byte_array_append(b, x, 4);
}

static void id3_frame(GByteArray* b, guint version, const gchar* id, const guint8* body, gsize len) {
    put(b, id, version == 2 ? 3 : 4);
    if (version == 2) {
        guint8 x[3] = { len >> 16, len >> 8, len };
        put(b, x, 3);
    } else {
        if (version == 4) put_syncsafe(b, (guint32)len);
        else put32be(b, (guint32)len);
        put(b, "\0\0", 2);
    }
    put(b, body, len);
}

static void picture_body(GByteArray* f, guint8 enc, guint version) {
    g_byte_array_append(f, &enc, 1);
    if (version == 2) puts_(f, "PNG");
    else put(f, "image/png", 10);
    guint8 type = R(2) ? 3 : 0;
    g_byte_array_append(f, &type, 1);
    if (enc == 1 || enc == 2) put(f, "d\0e\0\0\0", 6);
    else put(f, "desc", 5);
    put_random(f, (gsize)R(64));
}

static void build_id3(GByteArray* b) {
    guint version = 2 + (guint)R(3);
    GByteArray* frames = g_byte_array_new();
    static const gchar* V3[] = { "TIT2", "TPE1", "TALB", "TPE2", "TDRC", "TYER", "TRCK", "TCON", "APIC", "TXXX", "TT2\0" };
    static const gchar* V2[] = { "TT2", "TP1", "TAL", "TP2", "TYE", "TRK", "TCO", "PIC", "TXX" };
    for (gint i = R(8); i > 0; i--) {
        const gchar* id = version == 2 ? V2[R(G_N_ELEMENTS(V2))] : V3[R(G_N_ELEMENTS(V3))];
        GByteArray* f = g_byte_array_new();
        guint8 enc = (guint8)R(5);
        if (strcmp(id, "APIC") == 0 || strcmp(id, "PIC") == 0) {
            picture_body(f, enc, version);
        } else {
            g_byte_array_append(f, &enc, 1);
            const gchar* w = word();
            if (enc == 1) {
                put(f, "\xff\xfe", 2);
                for (const gchar* c = w; *c; c++) put(f, (guint8[]){ (guint8)*c, 0 }, 2);
            } else if (enc == 2) {
                for (const gchar* c = w; *c; c++) put(f, (guint8[]){ 0, (guint8)*c }, 2);
            } else {
                put(f, w, strlen(w) + (gsize)R(2));
            }
        }
        id3_frame(frames, version, id, f->data, f->len);
        g_byte_array_unref(f);
    }
    if (R(3) == 0) put(frames, "\0\0\0\0\0\0\0\0\0\0\0\0", 12); /* padding */
    puts_(b, "ID3");
    guint8 head[3] = { (guint8)version, 0, R(4) == 0 ? 0x40 : 0 };
    put(b, head, 3);
    gboolean ext = head[2] & 0x40;
    guint32 size = frames->len + (ext ? 10 : 0);
    put_syncsafe(b, R(10) == 0 ? (guint32)R(1 << 20) : size);
    if (ext) {
        if (version == 4) put_syncsafe(b, 10);
        else put32be(b, 6);
        put(b, "\0\0\0\0\0\0", 6);
    }
    put(b, frames->data, frames->len);
    g_byte_array_unref(frames);
}

static void build_mpeg(GByteArray* b) {
    put_random(b, (gsize)R(8));
    for (gint i = 0; i < 3; i++) {
        guint8 h[4] = { 0xFF, (guint8)(0xE0 | R(32)), (guint8)R(256), (guint8)R(256) };
        if (R(2)) h[1] = 0xFB; /* MPEG-1 layer III */
        put(b, h, 4);
        if (R(3) == 0) {
            put_random(b, h[3] >> 6 == 3 ? 17 : 32);
            puts_(b, R(2) ? "Xing" : "Info");
            put(b, (guint8[]){ 0, 0, 0, (guint8)R(4) }, 4);
            put32be(b, (guint32)R(100000));
        }
        put_random(b, (gsize)R(300));
    }
}

static void build_id3v1(GByteArray* b) {
    guint8 tag[128] = { 0 };
    memcpy(tag, "TAG", 3);
    for (gint f = 0; f < 3; f++) {
        const gchar* w = word();
        memcpy(tag + 3 + 30 * f, w, MIN(strlen(w), 30));
    }
    memcpy(tag + 93, "1999", 4);
    tag[125] = (guint8)(R(2) ? 0 : 1);
    tag[126] = (guint8)R(30);
    put(b, tag, 128);
}

static void vorbis_comments(GByteArray* b) {
    put32le(b, 6);
    puts_(b, "vendor");
    static const gchar* KEYS[] = { "TITLE", "artist", "ALBUM", "ALBUMARTIST", "DATE", "YEAR", "TRACKNUMBER", "GENRE",
                                   "COMMENT", "DESCRIPTION", "OTHER", "METADATA_BLOCK_PICTURE", "NOEQUALS" };
    gint n = R(8);
    put32le(b, (guint32)(R(10) ? n : n + 5));
    for (gint i = 0; i < n; i++) {
        const gchar* k = KEYS[R(G_N_ELEMENTS(KEYS))];
        GByteArray* c = g_byte_array_new();
        puts_(c, k);
        if (strcmp(k, "NOEQUALS") != 0) puts_(c, "=");
        if (strcmp(k, "METADATA_BLOCK_PICTURE") == 0) {
            GByteArray* pic = g_byte_array_new();
            put32be(pic, R(2) ? 3 : 0);
            put32be(pic, 9);
            puts_(pic, "image/png");
            put32be(pic, 0);
            put_random(pic, 16);
            guint32 dlen = (guint32)R(80);
            put32be(pic, R(10) ? dlen : dlen + 100);
            put_random(pic, dlen);
            gchar* b64 = g_base64_encode(pic->data, pic->len);
            puts_(c, b64);
            g_free(b64);
            g_byte_array_unref(pic);
        } else {
            const gchar* w = word();
            put(c, w, strlen(w) + (gsize)R(2));
        }
        put32le(b, c->len);
        put(b, c->data, c->len);
        g_byte_array_unref(c);
    }
}

static void build_flac(GByteArray* b) {
    puts_(b, "fLaC");
    gint blocks = 1 + R(4);
    for (gint i = 0; i < blocks; i++) {
        GByteArray* body = g_byte_array_new();
        guint8 type = (guint8)(i == 0 ? 0 : (guint8[]){ 4, 6, 1, 3 }[R(4)]);
        if (type == 0) put_random(body, 18 + (gsize)R(20));
        else if (type == 4) vorbis_comments(body);
        else if (type == 6) {
            put32be(body, R(2) ? 3 : 4);
            put32be(body, 3);
            puts_(body, "img");
            put32be(body, 0);
            put_random(body, 16);
            guint32 n = (guint32)R(100);
            put32be(body, n);
            put_random(body, n);
        } else put_random(body, (gsize)R(30));
        guint8 h[4] = { (guint8)(type | (i == blocks - 1 ? 0x80 : 0)), body->len >> 16, body->len >> 8, body->len };
        put(b, h, 4);
        put(b, body->data, body->len);
        g_byte_array_unref(body);
    }
    put_random(b, (gsize)R(200));
}

static void ogg_page(GByteArray* b, const guint8* data, gsize len, guint64 granule) {
    puts_(b, "OggS");
    put(b, "\0\0", 2);
    put32le(b, (guint32)granule);
    put32le(b, (guint32)(granule >> 32));
    put_random(b, 12);
    guint8 segments = (guint8)((len + 254) / 255);
    if (len % 255 == 0) segments++;
    g_byte_array_append(b, &segments, 1);
    gsize left = len;
    for (guint i = 0; i < segments; i++) {
        guint8 s = (guint8)MIN(left, 255);
        g_byte_array_append(b, &s, 1);
        left -= s;
    }
    put(b, data, len);
}

static void build_ogg(GByteArray* b) {
    gint kind = R(3);
    GByteArray* head = g_byte_array_new();
    GByteArray* tags = g_byte_array_new();
    if (kind == 0) {
        puts_(head, "OpusHead");
        put_random(head, 11);
        puts_(tags, "OpusTags");
    } else if (kind == 1) {
        put(head, "\x01vorbis", 7);
        put_random(head, 23);
        put(tags, "\x03vorbis", 7);
    } else {
        put(head, "\x80theora", 7);
        put_random(head, 30);
    }
    vorbis_comments(tags);
    ogg_page(b, head->data, MIN(head->len, 255 * 20), 0);
    ogg_page(b, tags->data, MIN(tags->len, 255 * 20), 0);
    put_random(b, (gsize)R(500));
    guint8 last[10];
    for (gint i = 0; i < 10; i++) last[i] = (guint8)R(256);
    ogg_page(b, last, 10, R(5) == 0 ? G_MAXUINT64 : (guint64)R(1 << 30));
    g_byte_array_unref(head);
    g_byte_array_unref(tags);
}

static void mp4_box(GByteArray* b, const gchar* type, const guint8* body, gsize len) {
    put32be(b, (guint32)(len + 8));
    put(b, type, 4);
    put(b, body, len);
}

static void mp4_wrap(GByteArray* outer, const gchar* type, GByteArray* inner) {
    mp4_box(outer, type, inner->data, inner->len);
    g_byte_array_unref(inner);
}

static GByteArray* mp4_ilst(void) {
    GByteArray* ilst = g_byte_array_new();
    static const gchar* ITEMS[] = { "\xA9nam", "\xA9" "ART", "\xA9" "alb", "aART", "\xA9" "day", "\xA9gen", "\xA9" "cmt",
                                    "trkn", "covr", "xxxx" };
    for (gint i = R(6); i > 0; i--) {
        const gchar* type = ITEMS[R(G_N_ELEMENTS(ITEMS))];
        GByteArray* data = g_byte_array_new();
        put32be(data, 1);
        put32be(data, 0);
        if (strcmp(type, "trkn") == 0) put(data, (guint8[]){ 0, 0, 0, (guint8)R(20), 0, (guint8)R(3), 0, 0 }, 8);
        else if (strcmp(type, "covr") == 0) put_random(data, (gsize)R(60));
        else puts_(data, word());
        GByteArray* item = g_byte_array_new();
        put32be(item, R(10) ? data->len + 8 : data->len + 20);
        puts_(item, "data");
        put(item, data->data, data->len);
        g_byte_array_unref(data);
        mp4_wrap(ilst, type, item);
    }
    return ilst;
}

static void build_mp4(GByteArray* b) {
    mp4_box(b, "ftyp", (const guint8*)"M4A \0\0\0\0", 8);
    if (R(2)) {
        GByteArray* mdat = g_byte_array_new();
        put_random(mdat, (gsize)R(2000));
        mp4_wrap(b, "mdat", mdat);
    }
    if (R(15) == 0) {
        put32be(b, 1); /* 64-bit size */
        puts_(b, "free");
        put32be(b, R(2) ? 0x80000000u : 0);
        put32be(b, 16);
    }
    GByteArray* moov = g_byte_array_new();
    GByteArray* mvhd = g_byte_array_new();
    gboolean v1 = R(2);
    put(mvhd, (guint8[]){ v1, 0, 0, 0 }, 4);
    put_random(mvhd, v1 ? (gsize)(16 + R(20)) : 8);
    put32be(mvhd, 1000);
    put32be(mvhd, (guint32)R(1000000));
    if (R(3) == 0) g_byte_array_set_size(mvhd, (guint)(20 + R(8)));
    mp4_wrap(moov, "mvhd", mvhd);
    for (gint k = 1 + R(2); k > 0; k--) {
        GByteArray* trak = g_byte_array_new();
        GByteArray* tkhd = g_byte_array_new();
        put(tkhd, (guint8[]){ (guint8)R(2), 0, 0, 0 }, 4);
        put_random(tkhd, 72 + (gsize)R(24));
        put32be(tkhd, (guint32)R(2000) << 16);
        put32be(tkhd, (guint32)R(2000) << 16);
        mp4_wrap(trak, "tkhd", tkhd);
        GByteArray* stsd = g_byte_array_new();
        put_random(stsd, 12);
        static const gchar* FMTS[] = { "mp4a", "alac", "avc1", "avc3", "hvc1", "hev1", "av01", "vp09", "Opus", "xxxx" };
        puts_(stsd, FMTS[R(G_N_ELEMENTS(FMTS))]);
        put_random(stsd, (gsize)R(40));
        GByteArray* stbl = g_byte_array_new();
        mp4_wrap(stbl, "stsd", stsd);
        GByteArray* minf = g_byte_array_new();
        mp4_wrap(minf, "stbl", stbl);
        GByteArray* mdia = g_byte_array_new();
        mp4_wrap(mdia, "minf", minf);
        mp4_wrap(trak, "mdia", mdia);
        mp4_wrap(moov, "trak", trak);
    }
    GByteArray* meta = g_byte_array_new();
    if (R(2)) put(meta, "\0\0\0\0", 4); /* iTunes full box */
    mp4_box(meta, "hdlr", (const guint8*)"\0\0\0\0mdirappl", 12);
    mp4_wrap(meta, "ilst", mp4_ilst());
    GByteArray* udta = g_byte_array_new();
    mp4_wrap(udta, "meta", meta);
    mp4_wrap(moov, "udta", udta);
    mp4_wrap(b, "moov", moov);
}

static void build_wave(GByteArray* b) {
    puts_(b, "RIFF");
    put32le(b, 0);
    puts_(b, "WAVE");
    if (R(3) == 0) {
        puts_(b, "LIST");
        put32le(b, 5);
        put_random(b, 6);
    }
    puts_(b, "fmt ");
    put32le(b, 16);
    static const guint16 FMT[] = { 1, 3, 0x55, 0xFFFE, 7 };
    guint16 f = FMT[R(G_N_ELEMENTS(FMT))];
    put(b, (guint8[]){ f, f >> 8, (guint8)R(9), 0 }, 4);
    put32le(b, (guint32)R(200000));
    put32le(b, (guint32)R(2000000));
    put(b, (guint8[]){ 4, 0, (guint8)R(33), 0 }, 4);
    puts_(b, "data");
    put32le(b, (guint32)R(1 << 30));
    put_random(b, (gsize)R(100));
}

static void damage(GByteArray* b) {
    for (gint k = 1 + R(4); k > 0 && b->len > 0; k--) {
        guint at = (guint)R((gint)b->len);
        gint op = R(5);
        if (op == 0) g_byte_array_remove_index(b, at);
        else if (op == 1) g_byte_array_set_size(b, at);
        else b->data[at] = R(2) ? (guint8)R(256) : b->data[at] ^ (guint8)(1 << R(8));
    }
}

int main(int argc, char** argv) {
    gint iters = argc > 1 ? atoi(argv[1]) : 3000;
    rnd = g_rand_new_with_seed(argc > 2 ? atoi(argv[2]) : 1);
    gchar* dir = g_dir_make_tmp("difftest-media-XXXXXX", NULL);
    file = g_build_filename(dir, "f", NULL);

    for (gint i = 0; i < 2000; i++) {
        gdouble d = R(3) == 0 ? g_rand_double_range(rnd, -1e6, 1e6) : R(4) == 0 ? (gdouble)R(100000) : g_rand_double_range(rnd, 0, 1e5);
        if (i < 6) d = (gdouble[]){ NAN, INFINITY, -INFINITY, 1e300, -0.5, 3599.5 }[i];
        same("duration", "", c_media_tags_format_duration(d), media_tags_format_duration(d));
    }
    for (gint it = 0; it < iters; it++) {
        GByteArray* b = g_byte_array_new();
        gint kind = R(6);
        if (kind == 0) {
            build_id3(b);
            if (R(4) == 0) build_flac(b);
            else build_mpeg(b);
            if (R(3) == 0) build_id3v1(b);
        } else if (kind == 1) {
            build_mpeg(b);
            if (R(2)) build_id3v1(b);
        } else if (kind == 2) {
            build_flac(b);
        } else if (kind == 3) {
            build_ogg(b);
        } else if (kind == 4) {
            build_mp4(b);
        } else {
            build_wave(b);
        }
        if (R(3) == 0) damage(b);
        gchar* label = g_strdup_printf("synthetic %d kind %d", it, kind);
        check_bytes(label, b->data, b->len);
        g_free(label);
        g_byte_array_unref(b);
    }
    gint files = 0;
    for (gint a = 3; a < argc; a++) {
        gchar* data;
        gsize len;
        if (!g_file_get_contents(argv[a], &data, &len, NULL)) continue;
        files++;
        check_bytes(argv[a], (const guint8*)data, len);
        for (gint d = 0; d < 40 && len > 0; d++) {
            GByteArray* b = g_byte_array_new();
            /* Mostly in the headers, where the tags are */
            put(b, data, len);
            for (gint k = 1 + R(4); k > 0; k--) {
                guint at = R(4) ? (guint)R((gint)MIN(len, 4096)) : (guint)R((gint)len);
                b->data[at] = R(2) ? (guint8)R(256) : b->data[at] ^ (guint8)(1 << R(8));
            }
            if (R(5) == 0) g_byte_array_set_size(b, (guint)R((gint)len));
            check_bytes(argv[a], b->data, b->len);
            g_byte_array_unref(b);
        }
        g_free(data);
    }
    check_bytes("empty", (const guint8*)"", 0);
    g_free(file);
    file = g_strdup(dir); /* a folder */
    check_file("folder");
    g_free(file);
    file = g_strdup("/nonexistent/x.mp3");
    check_file("missing");
    printf("%d iterations, %d files, %ld results with tags, %d differences\n", iters, files, found / 2, failures);
    gchar* f = g_build_filename(dir, "f", NULL);
    g_remove(f);
    g_free(f);
    g_rmdir(dir);
    return failures != 0;
}
