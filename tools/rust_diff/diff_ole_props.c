/* Differential test of ole_props (tools/rust_difftest.sh src/office/ole_props.c):
 * the old C (c_*) and the Rust read the same random property sets.
 *
 * A stream is a property set header (byte order mark right or not, 0 to 5
 * sets, the two known FMTIDs and others, offsets in and out of the stream)
 * then sections (sizes too small, too big, counts past their size) of
 * properties: the code page (1252, 65001, 1200, 10000, 932, 0, 65535, an
 * unknown one, as VT_I2 or another type, given twice), every summary and
 * document summary id, as VT_LPSTR (trailing and inner NULs, blanks, high
 * bytes, an odd length in code page 1200), VT_LPWSTR (lone surrogates,
 * trailing NULs, lengths past the section), VT_I2 and VT_I4 (negative
 * ones), VT_FILETIME (0, before 1970, after 3000, cut), VT_BOOL, vector
 * flags in the high bits; offsets past the section, overlapping values,
 * a value cut at the end. Offsets stay under 2 GiB: in C an offset near
 * 4 GiB wrapped round and read outside the stream. The fixtures' own
 * streams (files given after the seed) too, whole and with bytes changed.
 * Compared: ole_properties_parse() into fresh properties and into
 * properties already filled (every field, the result), the card
 * (ole_properties_card(), the whole PreviewDoc), ole_properties_subtitle()
 * with a kind or NULL and with NULL properties, ole_properties_read() of
 * compound files (tests/ole_builder.h) holding one, both or none of the
 * streams.
 *
 * usage: run <rounds> <seed> [compound files...] */
#include "office/ole_props.h"

#include "../../tests/ole_builder.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

OleProperties* c_ole_properties_read(OleReader* ole);
void c_ole_properties_free(OleProperties* props);
gboolean c_ole_properties_parse(const guint8* data, gsize len, OleProperties* props);
OleProperties* c_ole_properties_new(void);
void c_ole_properties_card(PreviewDoc* doc, const OleProperties* props);
gchar* c_ole_properties_subtitle(const OleProperties* props, const gchar* kind);

static GRand* rnd;
static gint failures;
static glong checks;
static GPtrArray* fixtures; /* GBytes of property set streams */

static gint pick(gint n) {
    return n <= 1 ? 0 : g_rand_int_range(rnd, 0, n);
}

static void same(const gchar* what, gint round, gchar* c, gchar* r) {
    checks++;
    if (g_strcmp0(c, r) != 0 && failures++ < 10) {
        fprintf(stderr, "DIFF %s (round %d)\n--- C:\n%.2000s\n--- Rust:\n%.2000s\n", what, round, c ? c : "(NULL)",
                r ? r : "(NULL)");
    }
    g_free(c);
    g_free(r);
}

static gchar* props_text(const OleProperties* p) {
    if (p == NULL) return NULL;
    const gchar* const s[] = { p->title, p->subject, p->author, p->keywords, p->comments, p->last_author,
                               p->revision, p->app_name, p->category, p->manager, p->company };
    GString* out = g_string_new(NULL);
    for (gsize i = 0; i < G_N_ELEMENTS(s); i++) g_string_append_printf(out, "[%s]", s[i] ? s[i] : "-");
    g_string_append_printf(out, " %" G_GINT64_FORMAT " %" G_GINT64_FORMAT " %d %d %d %d %d %d", p->created,
                           p->modified, p->pages, p->words, p->chars, p->slides, p->notes, p->password);
    return g_string_free(out, FALSE);
}

static gchar* card_text(const OleProperties* p, gboolean rust) {
    PreviewDoc* d = preview_doc_new();
    if (rust) ole_properties_card(d, p);
    else c_ole_properties_card(d, p);
    GString* s = g_string_new(NULL);
    g_string_append_len(s, d->text->str, (gssize)d->text->len);
    for (guint i = 0; i < d->spans->len; i++) {
        PreviewSpan* sp = &g_array_index(d->spans, PreviewSpan, i);
        g_string_append_printf(s, " [%d-%d %d]", sp->start, sp->end, sp->style);
    }
    preview_doc_free(d);
    return g_string_free(s, FALSE);
}

/* ---- random property sets ---- */

static const guint8 FMTID_SUMMARY[16] = { 0xE0, 0x85, 0x9F, 0xF2, 0xF9, 0x4F, 0x68, 0x10,
                                          0xAB, 0x91, 0x08, 0x00, 0x2B, 0x27, 0xB3, 0xD9 };
static const guint8 FMTID_DOC_SUMMARY[16] = { 0x02, 0xD5, 0xCD, 0xD5, 0x9C, 0x2E, 0x1B, 0x10,
                                              0x93, 0x97, 0x08, 0x00, 0x2B, 0x2C, 0xF9, 0xAE };

static void put16(GByteArray* b, guint v) {
    guint8 x[2] = { (guint8)v, (guint8)(v >> 8) };
    g_byte_array_append(b, x, 2);
}

static void put32(GByteArray* b, guint32 v) {
    guint8 x[4] = { (guint8)v, (guint8)(v >> 8), (guint8)(v >> 16), (guint8)(v >> 24) };
    g_byte_array_append(b, x, 4);
}

static void set32(GByteArray* b, gsize at, guint32 v) {
    b->data[at] = (guint8)v;
    b->data[at + 1] = (guint8)(v >> 8);
    b->data[at + 2] = (guint8)(v >> 16);
    b->data[at + 3] = (guint8)(v >> 24);
}

static const gchar* const TEXTS[] = { "Quarterly report", "  padded  ", "", "Caf\xe9 cr\xe8me", "\x93quoted\x94",
                                      "\xff\xfe\x80", "UTF-8 \xc3\xa9t\xc3\xa9", "a\0b", "\x82\xa0\x82\xa2",
                                      "LibreOffice/7.6", "Ann" };

/* One property value of a random type */
static void value(GByteArray* v, guint id, gboolean *codepage_1200) {
    guint type;
    switch (pick(12)) {
    case 0: case 1: case 2: case 3: type = 30; break;
    case 4: case 5: type = 31; break;
    case 6: type = 3; break;
    case 7: type = 2; break;
    case 8: type = 64; break;
    case 9: type = 11; break;
    case 10: type = 30 | 0x1000; break;
    default: type = (guint)pick(80); break;
    }
    (void)id;
    put32(v, type | (pick(8) == 0 ? 0x10000u : 0u));
    switch (type & 0xFFFF) {
    case 30: {
        const gchar* t = TEXTS[pick(G_N_ELEMENTS(TEXTS))];
        gsize n = strlen(t) + (strcmp(t, "a") == 0 ? 2 : 0);
        if (*codepage_1200 && pick(2)) { /* UTF-16 in an 8-bit string */
            static const guint8 U[] = { 'T', 0, 'i', 0, 0xe9, 0, 0x3d, 0xd8, 0, 0, 0, 0 };
            gsize un = (gsize)pick(sizeof U + 1);
            put32(v, (guint32)un);
            g_byte_array_append(v, U, (guint)un);
        } else {
            gsize nuls = (gsize)pick(4);
            put32(v, (guint32)(n + nuls + (pick(15) == 0 ? 1000 : 0)));
            g_byte_array_append(v, (const guint8*)t, (guint)n);
            for (gsize k = 0; k < nuls; k++) g_byte_array_append(v, (const guint8*)"", 1);
        }
        break;
    }
    case 31: {
        static const guint16 W[][6] = { { 'T', 'i', 't', 0, 0, 0 }, { 0xd800, 'x', 0, 0, 0, 0 },
                                        { ' ', 0xe9, ' ', 0, 0, 0 }, { 0xdc00, 0, 0, 0, 0, 0 },
                                        { 0xd83d, 0xde00, 0, 0, 0, 0 }, { 0, 'a', 0, 0, 0, 0 } };
        const guint16* w = W[pick(G_N_ELEMENTS(W))];
        guint n = (guint)pick(7);
        put32(v, n + (pick(15) == 0 ? 500u : 0u));
        for (guint k = 0; k < n; k++) put16(v, k < 6 ? w[k] : 0);
        break;
    }
    case 3: {
        static const gint32 I[] = { 0, 1, 12, -1, -5, 100000, G_MAXINT32, G_MININT32, 3 };
        put32(v, (guint32)I[pick(G_N_ELEMENTS(I))]);
        break;
    }
    case 2: {
        static const gint I2[] = { 1252, 65001, 1200, 10000, 932, 0, 65535, 12345, -3, 7, 1251 };
        put16(v, (guint)I2[pick(G_N_ELEMENTS(I2))]);
        put16(v, 0);
        break;
    }
    case 64: {
        static const guint64 FT[] = { 0, 133500000000000000ULL, 116444736000000000ULL, 116444736010000000ULL,
                                      100000000000000000ULL, 0xFFFFFFFFFFFFFFFFULL, 441481536000000000ULL,
                                      441481535990000000ULL };
        guint64 f = FT[pick(G_N_ELEMENTS(FT))];
        put32(v, (guint32)f);
        if (pick(10) != 0) put32(v, (guint32)(f >> 32));
        break;
    }
    default:
        put32(v, (guint32)pick(3));
        break;
    }
    while (v->len % 4 != 0 && pick(5) != 0) g_byte_array_append(v, (const guint8*)"", 1);
}

/* A section at the end of b */
static void section(GByteArray* b) {
    gsize start = b->len;
    guint count = (guint)pick(14);
    put32(b, 0); /* size, set below */
    put32(b, count + (pick(25) == 0 ? 100u : 0u));
    GByteArray* values = g_byte_array_new();
    gsize table = b->len;
    for (guint i = 0; i < count; i++) {
        put32(b, 0);
        put32(b, 0);
    }
    gboolean cp1200 = FALSE;
    for (guint i = 0; i < count; i++) {
        guint id = i == 0 && pick(3) != 0 ? 1 : (guint)pick(21);
        gsize off = 8 + count * 8 + values->len;
        if (id == 1) {
            static const gint CP[] = { 1252, 65001, 1200, 10000, 932, 0, 65535, 12345, 37 };
            gint cp = CP[pick(G_N_ELEMENTS(CP))];
            cp1200 = cp == 1200;
            put32(values, pick(8) == 0 ? 3 : 2);
            put16(values, (guint)cp);
            put16(values, 0);
        } else {
            value(values, id, &cp1200);
        }
        guint32 o = (guint32)off;
        switch (pick(25)) {
        case 0: o = (guint32)pick(1 << 20); break;     /* anywhere, maybe past the section */
        case 1: o = (guint32)(off > 4 ? off - 4 : 0); break; /* overlaps */
        case 2: o += 1; break;
        default: break;
        }
        set32(b, table + i * 8, id);
        set32(b, table + i * 8 + 4, o);
    }
    g_byte_array_append(b, values->data, values->len);
    g_byte_array_free(values, TRUE);
    guint32 size = (guint32)(b->len - start);
    switch (pick(12)) {
    case 0: size = (guint32)pick(16); break;
    case 1: size += 1000; break;
    case 2: size = size > 6 ? size - (guint32)pick(6) : size; break;
    default: break;
    }
    set32(b, start, size);
}

static GBytes* random_stream(void) {
    if (fixtures->len > 0 && pick(4) == 0) {
        GBytes* f = fixtures->pdata[pick((gint)fixtures->len)];
        gsize n = 0;
        const guint8* d = g_bytes_get_data(f, &n);
        guint8* copy = g_memdup2(d, n);
        for (gint k = pick(3) == 0 ? 0 : pick(6); k > 0 && n > 0; k--) copy[pick((gint)n)] = (guint8)pick(256);
        if (pick(5) == 0) n = (gsize)pick((gint)n + 1);
        return g_bytes_new_take(copy, n);
    }
    GByteArray* b = g_byte_array_new();
    put16(b, pick(20) == 0 ? 0xFEFF : 0xFFFE);
    put16(b, 0);
    put32(b, 0x00020006);
    for (gint i = 0; i < 16; i++) g_byte_array_append(b, (const guint8*)"", 1);
    guint n_sets = pick(10) == 0 ? (guint)pick(7) : 1 + (guint)pick(2);
    put32(b, n_sets);
    gsize table = b->len;
    guint shown = MIN(n_sets, 5);
    for (guint i = 0; i < shown; i++) {
        const guint8* id = pick(6) == 0 ? (const guint8*)"0123456789abcdef" : i == 0 ? FMTID_SUMMARY
                                                                                  : FMTID_DOC_SUMMARY;
        if (pick(5) == 0) id = i == 0 ? FMTID_DOC_SUMMARY : FMTID_SUMMARY;
        g_byte_array_append(b, id, 16);
        put32(b, 0);
    }
    for (guint i = 0; i < shown; i++) {
        guint32 off = (guint32)b->len;
        if (pick(15) == 0) off = (guint32)pick(100000);
        set32(b, table + i * 20 + 16, off);
        section(b);
    }
    if (pick(6) == 0 && b->len > 0) g_byte_array_set_size(b, (guint)pick((gint)b->len));
    return g_byte_array_free_to_bytes(b);
}

static void compare_parse(gint round, GBytes* s) {
    gsize n = 0;
    const guint8* d = g_bytes_get_data(s, &n);
    OleProperties* pc = c_ole_properties_new();
    OleProperties* pr = ole_properties_new();
    same("new", round, props_text(pc), props_text(pr));
    if (pick(3) == 0) { /* already filled: kept unless the stream has them */
        GBytes* first = random_stream();
        gsize fn = 0;
        const guint8* fd = g_bytes_get_data(first, &fn);
        c_ole_properties_parse(fd, fn, pc);
        ole_properties_parse(fd, fn, pr);
        g_bytes_unref(first);
    }
    gboolean oc = c_ole_properties_parse(d, n, pc), orr = ole_properties_parse(d, n, pr);
    same("parse", round, g_strdup_printf("%d %s", oc, props_text(pc)), g_strdup_printf("%d %s", orr, props_text(pr)));
    same("card", round, card_text(pc, FALSE), card_text(pr, TRUE));
    const gchar* kind = pick(3) == 0 ? NULL : "Word 97-2003 document";
    same("subtitle", round, c_ole_properties_subtitle(pc, kind), ole_properties_subtitle(pr, kind));
    c_ole_properties_free(pc);
    ole_properties_free(pr);
}

static void compare_read(gint round) {
    OleBuilder* ob = ole_builder_new();
    GBytes* keep[2] = { NULL, NULL };
    static const gchar* const NAMES[] = { "\005SummaryInformation", "\005DocumentSummaryInformation" };
    for (gint i = 0; i < 2; i++) {
        if (pick(3) == 0) continue;
        keep[i] = random_stream();
        gsize n = 0;
        const guint8* d = g_bytes_get_data(keep[i], &n);
        ole_builder_add(ob, NAMES[i], d, n);
    }
    ole_builder_add(ob, "WordDocument", "x", 1);
    GBytes* file = ole_builder_finish(ob);
    OleReader* ole = ole_reader_new_from_bytes(file, NULL);
    if (ole != NULL) {
        OleProperties* pc = c_ole_properties_read(ole);
        OleProperties* pr = ole_properties_read(ole);
        same("read", round, props_text(pc), props_text(pr));
        c_ole_properties_free(pc);
        ole_properties_free(pr);
        ole_reader_free(ole);
    }
    g_bytes_unref(file);
    for (gint i = 0; i < 2; i++) {
        if (keep[i] != NULL) g_bytes_unref(keep[i]);
    }
}

int main(int argc, char** argv) {
    if (argc < 3) {
        fprintf(stderr, "usage: %s <rounds> <seed> [compound files...]\n", argv[0]);
        return 2;
    }
    gint rounds = atoi(argv[1]);
    rnd = g_rand_new_with_seed((guint32)strtoul(argv[2], NULL, 10));
    g_setenv("TZ", "Asia/Kolkata", TRUE);
    fixtures = g_ptr_array_new_with_free_func((GDestroyNotify)g_bytes_unref);
    for (gint i = 3; i < argc; i++) {
        OleReader* ole = ole_reader_open(argv[i], NULL);
        if (ole == NULL) continue;
        for (gint k = 0; k < 2; k++) {
            GBytes* b = ole_reader_read(ole, k == 0 ? "\005SummaryInformation" : "\005DocumentSummaryInformation",
                                        1 << 20, NULL);
            if (b != NULL) g_ptr_array_add(fixtures, b);
        }
        ole_reader_free(ole);
    }
    gint parsed = 0;
    for (gint round = 0; round < rounds; round++) {
        GBytes* s = random_stream();
        gsize n = 0;
        const guint8* d = g_bytes_get_data(s, &n);
        OleProperties* probe = c_ole_properties_new();
        parsed += c_ole_properties_parse(d, n, probe);
        c_ole_properties_free(probe);
        compare_parse(round, s);
        g_bytes_unref(s);
        if (round % 4 == 0) compare_read(round);
    }
    same("parse NULL", 0, g_strdup_printf("%d", c_ole_properties_parse(NULL, 100, NULL)),
         g_strdup_printf("%d", ole_properties_parse(NULL, 100, NULL)));
    same("subtitle NULL", 0, c_ole_properties_subtitle(NULL, NULL), ole_properties_subtitle(NULL, NULL));
    same("card NULL", 0, card_text(NULL, FALSE), card_text(NULL, TRUE));
    printf("%d rounds, %ld checks, %d differences\n", rounds, checks, failures);
    if (g_getenv("DIFF_VERBOSE") != NULL) printf("fixture streams %u, property sets read %d\n", fixtures->len, parsed);
    g_ptr_array_unref(fixtures);
    return failures == 0 ? 0 : 1;
}
