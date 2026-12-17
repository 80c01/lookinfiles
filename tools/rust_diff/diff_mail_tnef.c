/* Differential test of mail_tnef (tools/rust_difftest.sh src/mail/mail_tnef.c):
 * the old C (c_*) and the Rust read the same random TNEF streams.
 *
 * A stream is the signature (right or not, cut short) then attributes at
 * the message and attachment levels and others: the OEM code page (1252,
 * 65001, 1251, 932, 0, an unknown one), subject, message class, body
 * (trailing NULs, high bytes), sender (TRP with names and addresses, SMTP:
 * prefixes, no "@", lengths past the attribute), date sent (valid, month
 * 13, year 0, short), MAPI property blocks (counts past their size, every
 * fixed type, strings, Unicode with lone surrogates, binary, objects,
 * multi-valued ones, named properties by number and by name with
 * lengths past the block, unknown types, values cut short; subject,
 * sender, addresses, To, Cc, submit time, message class, plain, HTML
 * (binary or Unicode) and compressed RTF bodies), attachments (rendering
 * data starting a new one, titles, data larger than max_part, attachment
 * property blocks with long and display names, MIME types and data),
 * sizes past the end, a missing checksum. The fixture winmail.dat (given
 * after the seed) too, whole, cut and with bytes changed. Compared:
 * mail_tnef_looks_like(), mail_tnef_read() (NULL and the error message,
 * or every field, header and part with a SHA-1 of its data).
 *
 * usage: run <rounds> <seed> [winmail.dat files...] */
#include "mail/mail_tnef.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

gboolean c_mail_tnef_looks_like(const guint8* data, gsize len);
MailMessage* c_mail_tnef_read(const guint8* data, gsize len, gsize max_part, GError** error);

static GRand* rnd;
static gint failures;
static glong checks;
static GPtrArray* fixtures;
static gint seen_read, seen_attach, seen_html, seen_rtf;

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

static void part_text(GString* s, const MailPart* p, gint depth) {
    if (p == NULL || depth > 20) return;
    g_string_append_printf(s, "part [%s] [%s] [%s] [%s] %d %zu", p->content_type ? p->content_type : "-",
                           p->charset ? p->charset : "-", p->filename ? p->filename : "-",
                           p->content_id ? p->content_id : "-", p->attachment, p->size);
    if (p->data != NULL) {
        gchar* sum = g_compute_checksum_for_bytes(G_CHECKSUM_SHA1, p->data);
        g_string_append_printf(s, " %zu %s", g_bytes_get_size(p->data), sum);
        g_free(sum);
    }
    g_string_append_c(s, '\n');
    for (guint i = 0; p->children != NULL && i < p->children->len; i++) part_text(s, p->children->pdata[i], depth + 1);
}

static gchar* message_text(MailMessage* m, GError* error) {
    if (m == NULL) {
        gchar* t = g_strdup_printf("NULL %s", error != NULL ? error->message : "-");
        g_clear_error(&error);
        return t;
    }
    GString* s = g_string_new(NULL);
    g_string_append_printf(s, "[%s] [%s] [%s] [%s] [%s] %" G_GINT64_FORMAT " [%s] %d\n", m->from ? m->from : "-",
                           m->to ? m->to : "-", m->cc ? m->cc : "-", m->subject ? m->subject : "-",
                           m->date_raw ? m->date_raw : "-", m->date, m->message_id ? m->message_id : "-",
                           m->encrypted);
    for (guint i = 0; m->headers != NULL && i < m->headers->len; i++) {
        g_string_append_printf(s, "h %s\n", (gchar*)m->headers->pdata[i]);
    }
    part_text(s, m->root, 0);
    mail_message_free(m);
    return g_string_free(s, FALSE);
}

/* ---- random streams ---- */

static void put16(GByteArray* b, guint v) {
    guint8 x[2] = { (guint8)v, (guint8)(v >> 8) };
    g_byte_array_append(b, x, 2);
}

static void put32(GByteArray* b, guint32 v) {
    guint8 x[4] = { (guint8)v, (guint8)(v >> 8), (guint8)(v >> 16), (guint8)(v >> 24) };
    g_byte_array_append(b, x, 4);
}

static void pad4(GByteArray* b) {
    while (b->len % 4 != 0) g_byte_array_append(b, (const guint8*)"", 1);
}

static const gchar* const TEXTS[] = { "Weekly report", "  padded  ", "", "   ", "Ann Smith", "ann@example.com",
                                      "SMTP:ann@example.com", "/O=ORG/CN=ANN", "R\xe9union \x80", "IPM.Note",
                                      "IPM.Note.SMIME", "IPM.Note.SMIME.MultipartSigned", "\xc3\xa9t\xc3\xa9" };

static void str8(GByteArray* b, const gchar* t) {
    g_byte_array_append(b, (const guint8*)t, (guint)strlen(t));
    if (pick(2)) g_byte_array_append(b, (const guint8*)"\0\0", 1 + (guint)pick(2));
}

static void utf16(GByteArray* b, const gchar* t) {
    glong n = 0;
    gunichar2* w = g_utf8_to_utf16(t, -1, NULL, &n, NULL);
    if (w == NULL) w = g_utf8_to_utf16("bad", -1, NULL, &n, NULL);
    for (glong i = 0; i < n; i++) put16(b, w[i]);
    g_free(w);
    switch (pick(6)) {
    case 0: put16(b, 0xD800); break;
    case 1: put16(b, 0); put16(b, 0); break;
    case 2: g_byte_array_append(b, (const guint8*)"x", 1); break;
    default: break;
    }
}

/* A compressed RTF stream ("MELA" stored or LZFu literals) */
static void rtf(GByteArray* b) {
    const gchar* body = "{\\rtf1 Hi}";
    guint n = (guint)strlen(body);
    if (pick(2)) {
        put32(b, n + 12);
        put32(b, n);
        put32(b, 0x414C454D);
        put32(b, 0);
        g_byte_array_append(b, (const guint8*)body, n);
    } else {
        put32(b, n + 2 + 12);
        put32(b, n);
        put32(b, pick(5) == 0 ? 0x1234 : 0x75465A4C);
        put32(b, 0);
        g_byte_array_append(b, (const guint8*)"", 1);
        g_byte_array_append(b, (const guint8*)body, 8);
        g_byte_array_append(b, (const guint8*)"", 1);
        g_byte_array_append(b, (const guint8*)body + 8, n - 8);
    }
}

/* One property: tag, value */
static void prop(GByteArray* b, guint16 id, gboolean attachment) {
    static const guint16 FIXED[] = { 0x0002, 0x0003, 0x0004, 0x0005, 0x0006, 0x0007, 0x000A, 0x000B, 0x0014, 0x0040,
                                     0x0048, 0x0001 };
    guint16 type;
    switch (pick(10)) {
    case 0: case 1: case 2: type = 0x001F; break;
    case 3: case 4: type = 0x001E; break;
    case 5: type = 0x0102; break;
    case 6: type = 0x000D; break;
    case 7: type = FIXED[pick(G_N_ELEMENTS(FIXED))]; break;
    case 8: type = (guint16)(pick(2) ? 0x101F : 0x1003); break;
    default: type = (guint16)(pick(25) == 0 ? 0x0099 : 0x0040); break;
    }
    if (id == 0x1013 && pick(2)) type = 0x0102;
    if ((id == 0x1009 || id == 0x3701) && pick(3) != 0) type = 0x0102;
    if (id == 0x0039 && pick(2)) type = 0x0040;
    put16(b, type);
    put16(b, id);
    if (id >= 0x8000) {
        for (gint i = 0; i < 16; i++) g_byte_array_append(b, (const guint8*)"G", 1);
        guint32 kind = (guint32)pick(2);
        put32(b, kind);
        if (kind == 0) {
            put32(b, 7);
        } else {
            guint32 nl = pick(10) == 0 ? 5000 : (guint32)pick(12);
            put32(b, nl);
            for (guint32 i = 0; i < nl && i < 12; i++) g_byte_array_append(b, (const guint8*)"n", 1);
            pad4(b);
        }
    }
    guint16 base = type & ~0x1000;
    gboolean multi = (type & 0x1000) != 0;
    gboolean variable = base == 0x001E || base == 0x001F || base == 0x0102 || base == 0x000D;
    guint32 values = multi ? (guint32)pick(3) : 1;
    if (multi || variable) put32(b, pick(30) == 0 ? 0 : values);
    for (guint32 v = 0; v < values; v++) {
        if (variable) {
            GByteArray* val = g_byte_array_new();
            const gchar* t = TEXTS[pick(G_N_ELEMENTS(TEXTS))];
            if (id == 0x3707 || id == 0x3001) t = pick(2) ? "report.pdf" : "photo.JPG";
            if (id == 0x370E) t = pick(2) ? "image/png" : " ";
            if (id == 0x1013) t = "<p>Hi</p>";
            if (base == 0x001F) utf16(val, t);
            else if (base == 0x001E) str8(val, t);
            else if (id == 0x1009) rtf(val);
            else {
                gint n = pick(3) * 600 + pick(10);
                for (gint i = 0; i < n; i++) g_byte_array_append(val, (const guint8*)&"ABCDEF"[pick(6)], 1);
            }
            put32(b, pick(30) == 0 ? val->len + 100000 : val->len);
            g_byte_array_append(b, val->data, val->len);
            g_byte_array_free(val, TRUE);
            if (pick(10) != 0) pad4(b);
        } else {
            static const guint64 FT[] = { 0, 133500000000000000ULL, 116444736000000000ULL, 100000000000000000ULL };
            guint64 f = FT[pick(G_N_ELEMENTS(FT))];
            gsize size = base == 0x0048 ? 16 : base == 0x0005 || base == 0x0006 || base == 0x0007 || base == 0x0014 || base == 0x0040 ? 8 : 4;
            put32(b, (guint32)f);
            if (size >= 8) put32(b, (guint32)(f >> 32));
            for (gsize k = 8; k < size; k++) g_byte_array_append(b, (const guint8*)"c", 1);
        }
    }
    (void)attachment;
}

static GByteArray* props_block(gboolean attachment) {
    static const guint16 MSG[] = { 0x0037, 0x0C1A, 0x5D01, 0x0C1F, 0x0E04, 0x0E03, 0x0039, 0x001A, 0x1000, 0x1013,
                                   0x1009, 0x8001, 0x3007, 0x0037 };
    static const guint16 ATT[] = { 0x3707, 0x3001, 0x370E, 0x3701, 0x3704, 0x8005, 0x3707 };
    GByteArray* b = g_byte_array_new();
    gint n = pick(8);
    put32(b, pick(15) == 0 ? (guint32)n + 50 : (guint32)n);
    for (gint i = 0; i < n; i++) {
        guint16 id = attachment ? ATT[pick(G_N_ELEMENTS(ATT))] : MSG[pick(G_N_ELEMENTS(MSG))];
        prop(b, id, attachment);
    }
    if (pick(8) == 0) g_byte_array_set_size(b, (guint)pick((gint)b->len + 1));
    return b;
}

static void attribute(GByteArray* b, guint8 level, guint16 id, GByteArray* d) {
    g_byte_array_append(b, &level, 1);
    put32(b, (guint32)id | (pick(2) ? 0x00010000u : 0x00060000u));
    put32(b, pick(40) == 0 ? d->len + 1000 : d->len);
    g_byte_array_append(b, d->data, d->len);
    guint16 sum = 0;
    for (guint i = 0; i < d->len; i++) sum = (guint16)(sum + d->data[i]);
    put16(b, sum);
}

static GBytes* random_stream(void) {
    if (fixtures->len > 0 && pick(5) == 0) {
        GBytes* f = fixtures->pdata[pick((gint)fixtures->len)];
        gsize n = 0;
        const guint8* d = g_bytes_get_data(f, &n);
        guint8* copy = g_memdup2(d, n);
        for (gint k = pick(3) == 0 ? 0 : pick(6); k > 0 && n > 0; k--) copy[pick((gint)n)] = (guint8)pick(256);
        if (pick(4) == 0) n = (gsize)pick((gint)n + 1);
        return g_bytes_new_take(copy, n);
    }
    GByteArray* b = g_byte_array_new();
    put32(b, pick(25) == 0 ? 0x12345678 : 0x223E9F78);
    put16(b, (guint)pick(65536));
    gint n = pick(12);
    for (gint i = 0; i < n; i++) {
        GByteArray* d = g_byte_array_new();
        guint8 level = pick(10) == 0 ? (guint8)pick(4) : pick(2) ? 1 : 2;
        guint16 id;
        if (level == 1) {
            static const guint16 IDS[] = { 0x9007, 0x8004, 0x8000, 0x8005, 0x8008, 0x800C, 0x9003, 0x9003, 0x9003, 0x8009 };
            id = IDS[pick(G_N_ELEMENTS(IDS))];
        } else {
            static const guint16 IDS[] = { 0x9002, 0x8010, 0x800F, 0x9005, 0x9005, 0x8013 };
            id = IDS[pick(G_N_ELEMENTS(IDS))];
        }
        switch (id) {
        case 0x9007: {
            static const guint32 CP[] = { 1252, 65001, 1251, 932, 0, 12345, 437 };
            put32(d, CP[pick(G_N_ELEMENTS(CP))]);
            if (pick(5) == 0) g_byte_array_set_size(d, 2);
            break;
        }
        case 0x8004: case 0x8008: case 0x800C: case 0x8010:
            str8(d, TEXTS[pick(G_N_ELEMENTS(TEXTS))]);
            break;
        case 0x8000: {
            const gchar* name = TEXTS[pick(6)];
            const gchar* addr = TEXTS[4 + pick(4)];
            put16(d, 4);
            put16(d, 0);
            put16(d, pick(10) == 0 ? 300 : (guint)strlen(name) + 1);
            put16(d, pick(10) == 0 ? 300 : pick(8) == 0 ? 0 : (guint)strlen(addr) + 1);
            g_byte_array_append(d, (const guint8*)name, (guint)strlen(name) + 1);
            pad4(d);
            g_byte_array_append(d, (const guint8*)addr, (guint)strlen(addr) + 1);
            if (pick(6) == 0) g_byte_array_set_size(d, (guint)pick((gint)d->len + 1));
            break;
        }
        case 0x8005: {
            guint v[7] = { 2026, 3, 14, 9, 30, 15, 6 };
            if (pick(6) == 0) v[1] = 13;
            if (pick(8) == 0) v[0] = 0;
            for (gint k = 0; k < 7; k++) put16(d, v[k]);
            if (pick(8) == 0) g_byte_array_set_size(d, 10);
            break;
        }
        case 0x9003: case 0x9005: {
            GByteArray* p = props_block(id == 0x9005);
            g_byte_array_append(d, p->data, p->len);
            g_byte_array_free(p, TRUE);
            break;
        }
        case 0x800F: {
            gint m = pick(4) * 500;
            for (gint k = 0; k < m; k++) g_byte_array_append(d, (const guint8*)&"xyz"[pick(3)], 1);
            break;
        }
        default:
            put32(d, (guint32)pick(100));
            break;
        }
        attribute(b, level, id, d);
        g_byte_array_free(d, TRUE);
    }
    if (pick(10) == 0 && b->len > 6) g_byte_array_set_size(b, (guint)(b->len - (guint)pick(3)));
    if (pick(20) == 0) g_byte_array_set_size(b, (guint)pick((gint)b->len + 1));
    return g_byte_array_free_to_bytes(b);
}

static void compare(gint round, GBytes* s) {
    gsize n = 0;
    const guint8* d = g_bytes_get_data(s, &n);
    same("looks_like", round, g_strdup_printf("%d", c_mail_tnef_looks_like(d, n)),
         g_strdup_printf("%d", mail_tnef_looks_like(d, n)));
    gsize max_part = pick(3) == 0 ? (gsize)pick(1500) : 1 << 20;
    GError* ec = NULL;
    GError* er = NULL;
    MailMessage* mc = c_mail_tnef_read(d, n, max_part, &ec);
    if (mc != NULL) {
        seen_read++;
        for (guint i = 0; mc->root->children != NULL && i < mc->root->children->len; i++) {
            MailPart* p = mc->root->children->pdata[i];
            seen_attach += p->attachment;
            seen_html += !p->attachment && g_strcmp0(p->content_type, "text/html") == 0;
            seen_rtf += !p->attachment && g_strcmp0(p->content_type, "text/html") == 0 && g_strcmp0(p->charset, "utf-8") == 0;
        }
    }
    MailMessage* mr = mail_tnef_read(d, n, max_part, &er);
    same("read", round, message_text(mc, ec), message_text(mr, er));
}

int main(int argc, char** argv) {
    if (argc < 3) {
        fprintf(stderr, "usage: %s <rounds> <seed> [winmail.dat files...]\n", argv[0]);
        return 2;
    }
    gint rounds = atoi(argv[1]);
    rnd = g_rand_new_with_seed((guint32)strtoul(argv[2], NULL, 10));
    fixtures = g_ptr_array_new_with_free_func((GDestroyNotify)g_bytes_unref);
    for (gint i = 3; i < argc; i++) {
        gchar* data = NULL;
        gsize len = 0;
        if (g_file_get_contents(argv[i], &data, &len, NULL)) {
            GBytes* f = g_bytes_new_take(data, len);
            compare(-1, f);
            g_ptr_array_add(fixtures, f);
        }
    }
    for (gint round = 0; round < rounds; round++) {
        GBytes* s = random_stream();
        compare(round, s);
        g_bytes_unref(s);
    }
    same("looks_like NULL", 0, g_strdup_printf("%d", c_mail_tnef_looks_like(NULL, 10)),
         g_strdup_printf("%d", mail_tnef_looks_like(NULL, 10)));
    printf("%d rounds, %ld checks, %d differences\n", rounds, checks, failures);
    if (g_getenv("DIFF_VERBOSE") != NULL) {
        printf("messages read %d, attachments %d, HTML bodies %d (utf-8 or RTF %d)\n", seen_read, seen_attach, seen_html,
               seen_rtf);
    }
    g_ptr_array_unref(fixtures);
    return failures == 0 ? 0 : 1;
}
