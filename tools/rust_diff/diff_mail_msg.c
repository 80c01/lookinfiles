/* Differential test of mail_msg (tools/rust_difftest.sh src/mail/mail_msg.c):
 * the old C (c_*) and the Rust read the same random Outlook messages.
 *
 * Each round builds a compound file (tests/ole_builder.h) with random MAPI
 * property streams: subject, message class (IPM.Note, S/MIME signed or
 * not), body as Unicode or 8-bit (odd lengths, trailing NULs, lone
 * surrogates, blanks only), transport headers, sender name and addresses
 * (with and without "@"), To, Cc, the fixed property table (submit and
 * delivery times, zero, before 1970, a short table), an HTML body (binary
 * or Unicode), a compressed RTF body (LZFu with literals, references, the
 * end marker and random bytes, "MELA" stored, damaged), attachment
 * storages (long, short or display names or none, a MIME type or a guess
 * from the name, data larger than max_part or missing, an attachment
 * storage nested in another); or nothing a message needs. Compared:
 * mail_msg_read() (NULL and the error message, or every field, header and
 * part with a SHA-1 of its data), mail_msg_decompress_rtf() and
 * mail_msg_rtf_part() of random streams, mail_msg_guess_type() of random
 * names, mail_msg_message_new() of random header blocks and NULL,
 * mail_msg_part_new(). The fixture sample.msg (given after the seed) too.
 *
 * usage: run <rounds> <seed> [.msg files...] */
#include "mail/mail_msg.h"

#include "../../tests/ole_builder.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

MailMessage* c_mail_msg_read(OleReader* ole, gsize max_part, GError** error);
MailMessage* c_mail_msg_message_new(const gchar* headers);
MailPart* c_mail_msg_part_new(const gchar* type, const gchar* charset, GBytes* data);
MailPart* c_mail_msg_rtf_part(const guint8* data, gsize len);
gchar* c_mail_msg_guess_type(const gchar* name);
GBytes* c_mail_msg_decompress_rtf(const guint8* data, gsize len);

static GRand* rnd;
static gint failures;
static glong checks;
static gint seen_read, seen_rtf, seen_attach;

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

static gchar* bytes_text(GBytes* b) {
    if (b == NULL) return NULL;
    gchar* sum = g_compute_checksum_for_bytes(G_CHECKSUM_SHA1, b);
    gchar* t = g_strdup_printf("%zu %s", g_bytes_get_size(b), sum);
    g_free(sum);
    g_bytes_unref(b);
    return t;
}

static void part_text(GString* s, const MailPart* p, gint depth) {
    if (p == NULL || depth > 20) return;
    g_string_append_printf(s, "part [%s] [%s] [%s] [%s] %d %zu", p->content_type ? p->content_type : "-",
                           p->charset ? p->charset : "-", p->filename ? p->filename : "-",
                           p->content_id ? p->content_id : "-", p->attachment, p->size);
    if (p->data != NULL) {
        gchar* sum = g_compute_checksum_for_bytes(G_CHECKSUM_SHA1, p->data);
        g_string_append_printf(s, " %s", sum);
        g_free(sum);
    }
    g_string_append_c(s, '\n');
    if (p->children != NULL) {
        for (guint i = 0; i < p->children->len; i++) part_text(s, p->children->pdata[i], depth + 1);
    }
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

static GByteArray* utf16(const gchar* utf8) {
    GByteArray* b = g_byte_array_new();
    glong n = 0;
    gunichar2* w = g_utf8_to_utf16(utf8, -1, NULL, &n, NULL);
    for (glong i = 0; w != NULL && i < n; i++) {
        guint8 x[2] = { (guint8)w[i], (guint8)(w[i] >> 8) };
        g_byte_array_append(b, x, 2);
    }
    g_free(w);
    return b;
}

static const gchar* const STRINGS[] = { "Weekly report", "  padded  ", "", "   ", "Ann Smith", "ann@example.com",
                                        "/O=ORG/OU=EXCHANGE/CN=RECIPIENTS/CN=ANN", "b@x; c@y", "R\xc3\xa9union \xe2\x82\xac",
                                        "IPM.Note", "IPM.Note.SMIME", "IPM.Note.SMIME.MultipartSigned", "IPM.Appointment" };

/* A string property as Unicode or 8-bit, sometimes damaged */
static void add_string(OleBuilder* ob, const gchar* prefix, guint id, const gchar* text) {
    gboolean unicode = pick(3) != 0;
    gchar* path = g_strdup_printf("%s__substg1.0_%04X%04X", prefix, id, unicode ? 0x001F : 0x001E);
    GByteArray* b;
    if (unicode) {
        b = utf16(text);
        switch (pick(8)) {
        case 0: g_byte_array_append(b, (const guint8*)"\0\0\0\0", 4); break;
        case 1: g_byte_array_append(b, (const guint8*)"\x00\xd8", 2); break; /* lone surrogate */
        case 2: g_byte_array_append(b, (const guint8*)"x", 1); break;     /* odd length */
        case 3: g_byte_array_prepend(b, (const guint8*)"a\0\0\0", 4); break; /* a NUL unit inside */
        default: break;
        }
    } else {
        b = g_byte_array_new();
        g_byte_array_append(b, (const guint8*)text, (guint)strlen(text));
        if (pick(3) == 0) g_byte_array_append(b, (const guint8*)"\0\0", 1 + (guint)pick(2));
        if (pick(8) == 0) g_byte_array_append(b, (const guint8*)"\x93\xff", 2);
    }
    ole_builder_add(ob, path, b->data, b->len);
    g_byte_array_free(b, TRUE);
    g_free(path);
}

static void put32(GByteArray* b, guint32 v) {
    guint8 x[4] = { (guint8)v, (guint8)(v >> 8), (guint8)(v >> 16), (guint8)(v >> 24) };
    g_byte_array_append(b, x, 4);
}

/* A compressed RTF stream */
static GByteArray* rtf_stream(void) {
    GByteArray* body = g_byte_array_new();
    guint write = 207; /* the length of the dictionary's prefix */
    static const gchar* const RTF[] = { "{\\rtf1\\ansi ", "Hello ", "\\par ", "\\b bold\\b0 ", "{\\*\\htmltag <p>}",
                                        "\\'e9t\\'e9 ", "}" };
    if (pick(3) != 0) { /* a literal start, so the result is RTF */
        g_byte_array_append(body, (const guint8*)"\0{\\rtf1 Hi", 9);
        write += 8;
    }
    gint chunks = pick(12);
    for (gint c = 0; c < chunks; c++) {
        guint8 control = (guint8)(pick(3) == 0 ? pick(256) : 0);
        g_byte_array_append(body, &control, 1);
        for (gint bit = 0; bit < 8; bit++) {
            if (control & (1 << bit)) {
                guint offset = pick(8) == 0 ? write : (guint)pick(4096);
                guint ref = (offset << 4) | (guint)pick(16);
                guint8 x[2] = { (guint8)(ref >> 8), (guint8)ref };
                g_byte_array_append(body, x, 2);
                write = (write + (ref & 0xF) + 2) % 4096;
            } else {
                const gchar* t = RTF[pick(G_N_ELEMENTS(RTF))];
                guint8 ch = (guint8)t[pick((gint)strlen(t))];
                g_byte_array_append(body, &ch, 1);
                write = (write + 1) % 4096;
            }
        }
    }
    GByteArray* b = g_byte_array_new();
    guint32 kind = pick(8) == 0 ? 0x414C454D : pick(15) == 0 ? 0x12345678 : 0x75465A4C;
    put32(b, (guint32)body->len + 12 + (pick(6) == 0 ? (guint32)pick(40) - 20 : 0));
    put32(b, pick(10) == 0 ? (guint32)pick(100) : pick(20) == 0 ? 0x7FFFFFFF : (guint32)(body->len * 3 + 50));
    put32(b, kind);
    put32(b, 0);
    g_byte_array_append(b, body->data, body->len);
    g_byte_array_free(body, TRUE);
    if (pick(8) == 0) g_byte_array_set_size(b, (guint)pick((gint)b->len + 1));
    return b;
}

static void add_time_table(OleBuilder* ob, const gchar* prefix) {
    GByteArray* b = g_byte_array_new();
    for (gint i = 0; i < 16; i++) g_byte_array_append(b, (const guint8*)"", 1);
    if (pick(4) == 0) { /* header bytes that look like a time entry: skipped */
        put32(b, (pick(2) ? 0x0E06u : 0x0039u) << 16 | 0x0040);
        put32(b, 6);
        put32(b, 0x5E2D2000);
        put32(b, 0x01DA0000);
    } else {
        for (gint i = 0; i < 16; i++) g_byte_array_append(b, (const guint8*)"", 1);
    }
    gint n = pick(5);
    for (gint i = 0; i < n; i++) {
        static const guint ids[] = { 0x0039, 0x0E06, 0x3007, 0x0039 };
        guint id = ids[pick(G_N_ELEMENTS(ids))];
        put32(b, (id << 16) | (pick(5) == 0 ? 0x0003 : 0x0040));
        put32(b, 6);
        static const guint64 FT[] = { 0, 133500000000000000ULL, 116444736000000000ULL, 100000000000000000ULL,
                                      133600000000000000ULL };
        guint64 f = FT[pick(G_N_ELEMENTS(FT))];
        put32(b, (guint32)f);
        put32(b, (guint32)(f >> 32));
    }
    if (pick(6) == 0) g_byte_array_set_size(b, (guint)pick((gint)b->len + 1));
    gchar* path = g_strdup_printf("%s__properties_version1.0", prefix);
    ole_builder_add(ob, path, b->data, b->len);
    g_free(path);
    g_byte_array_free(b, TRUE);
}

static void add_attachment(OleBuilder* ob, const gchar* prefix, gint k) {
    gchar* storage = g_strdup_printf("%s__attach_version1.0_#%08X/", prefix, k);
    static const gchar* const NAMES[] = { "report.pdf", "photo.JPG", "notes", "data.csv", "   ", "\xc3\xa9t\xc3\xa9.docx" };
    if (pick(3) != 0) add_string(ob, storage, 0x3707, NAMES[pick(G_N_ELEMENTS(NAMES))]);
    if (pick(3) == 0) add_string(ob, storage, 0x3704, "SHORT~1.TXT");
    if (pick(3) == 0) add_string(ob, storage, 0x3001, "Display name");
    if (pick(3) == 0) add_string(ob, storage, 0x370E, pick(2) ? "image/png" : "");
    if (pick(5) != 0) {
        gsize n = (gsize)pick(4) * 700;
        guint8* d = g_malloc(n + 1);
        for (gsize i = 0; i < n; i++) d[i] = (guint8)pick(256);
        gchar* path = g_strdup_printf("%s__substg1.0_37010102", storage);
        ole_builder_add(ob, path, d, n);
        g_free(path);
        g_free(d);
    } else {
        gchar* path = g_strdup_printf("%s__substg1.0_3001001F", storage); /* a stream so the storage exists */
        if (pick(2)) ole_builder_add(ob, path, "x\0", 2);
        g_free(path);
    }
    if (pick(10) == 0) add_attachment(ob, storage, 0); /* nested: not at depth 0 */
    g_free(storage);
}

static GBytes* random_msg(void) {
    OleBuilder* ob = ole_builder_new();
    if (pick(4) != 0) add_string(ob, "", 0x0037, STRINGS[pick(G_N_ELEMENTS(STRINGS))]);
    if (pick(3) != 0) add_string(ob, "", 0x001A, STRINGS[9 + pick(4)]);
    gint body = pick(6);
    if (body <= 2) {
        static const gchar* const B[] = { "Hello,\r\nsee attached.\r\n", "", "\xc3\xa9t\xc3\xa9 \xe2\x82\xac" };
        add_string(ob, "", 0x1000, B[pick(G_N_ELEMENTS(B))]);
    }
    if (pick(3) == 0) {
        add_string(ob, "", 0x007D,
                   pick(2) ? "From: Hdr <h@x>\r\nTo: t@x\r\nDate: Tue, 3 Mar 2026 10:00:00 +0200\r\nSubject: hdr\r\n"
                           : "Message-ID: <m@x>\r\nX-Junk: y\r\n");
    }
    if (pick(2)) add_string(ob, "", 0x0C1A, STRINGS[pick(5)]);
    if (pick(2)) add_string(ob, "", 0x5D01, STRINGS[4 + pick(3)]);
    if (pick(3) == 0) add_string(ob, "", 0x0C1F, STRINGS[5 + pick(2)]);
    if (pick(2)) add_string(ob, "", 0x0E04, STRINGS[pick(9)]);
    if (pick(3) == 0) add_string(ob, "", 0x0E03, STRINGS[pick(9)]);
    if (pick(3) != 0) add_time_table(ob, "");
    if (pick(3) == 0) {
        const gchar* h = "<html><body><p>Hi</p></body></html>";
        if (pick(2)) ole_builder_add(ob, "__substg1.0_10130102", h, strlen(h));
        else add_string(ob, "", 0x1013, h);
    }
    if (pick(2)) {
        GByteArray* r = rtf_stream();
        ole_builder_add(ob, "__substg1.0_10090102", r->data, r->len);
        g_byte_array_free(r, TRUE);
    }
    gint n = pick(4);
    for (gint k = 0; k < n; k++) add_attachment(ob, "", k);
    if (pick(10) == 0) ole_builder_add(ob, "__attach_version1.0_#NOTASTORAGE", "x", 1);
    ole_builder_add(ob, "__nameid_version1.0/__substg1.0_00020102", "", 0);
    return ole_builder_finish(ob);
}

static void compare_read(gint round, GBytes* file) {
    OleReader* ole = ole_reader_new_from_bytes(file, NULL);
    if (ole == NULL) return;
    gsize max_part = pick(4) == 0 ? (gsize)pick(2000) : 1 << 20;
    GError* ec = NULL;
    GError* er = NULL;
    MailMessage* mc = c_mail_msg_read(ole, max_part, &ec);
    seen_read += mc != NULL;
    if (mc != NULL && mc->root != NULL && mc->root->children != NULL) {
        for (guint i = 0; i < mc->root->children->len; i++) {
            MailPart* p = mc->root->children->pdata[i];
            seen_attach += p->attachment;
            seen_rtf += !p->attachment && g_strcmp0(p->content_type, "text/html") == 0 && g_strcmp0(p->charset, "utf-8") == 0;
        }
    }
    MailMessage* mr = mail_msg_read(ole, max_part, &er);
    same("read", round, message_text(mc, ec), message_text(mr, er));
    ole_reader_free(ole);
}

static gchar* part_dump(MailPart* p) {
    if (p == NULL) return NULL;
    GString* s = g_string_new(NULL);
    part_text(s, p, 0);
    if (p->data != NULL) g_bytes_unref(p->data);
    g_free(p->content_type);
    g_free(p->charset);
    g_free(p);
    return g_string_free(s, FALSE);
}

int main(int argc, char** argv) {
    if (argc < 3) {
        fprintf(stderr, "usage: %s <rounds> <seed> [.msg files...]\n", argv[0]);
        return 2;
    }
    gint rounds = atoi(argv[1]);
    rnd = g_rand_new_with_seed((guint32)strtoul(argv[2], NULL, 10));
    for (gint i = 3; i < argc; i++) {
        gchar* data = NULL;
        gsize len = 0;
        if (g_file_get_contents(argv[i], &data, &len, NULL)) {
            GBytes* f = g_bytes_new_take(data, len);
            compare_read(-1, f);
            g_bytes_unref(f);
        }
    }
    for (gint round = 0; round < rounds; round++) {
        GBytes* file = random_msg();
        compare_read(round, file);
        g_bytes_unref(file);
        GByteArray* r = rtf_stream();
        same("decompress", round, bytes_text(c_mail_msg_decompress_rtf(r->data, r->len)),
             bytes_text(mail_msg_decompress_rtf(r->data, r->len)));
        if (round % 5 == 0) {
            same("rtf_part", round, part_dump(c_mail_msg_rtf_part(r->data, r->len)),
                 part_dump(mail_msg_rtf_part(r->data, r->len)));
        }
        g_byte_array_free(r, TRUE);
        if (round % 20 == 0) {
            static const gchar* const N[] = { "a.pdf", "b.PNG", "file", "x.tar.gz", "", "noext.", ".hidden", "c.eml" };
            const gchar* n = N[pick(G_N_ELEMENTS(N))];
            same("guess", round, c_mail_msg_guess_type(n), mail_msg_guess_type(n));
            static const gchar* const H[] = { NULL, "", "Subject: s\nFrom: f@x\n", "garbage", "To: a@b\r\n\r\nbody" };
            const gchar* h = H[pick(G_N_ELEMENTS(H))];
            same("message_new", round, message_text(c_mail_msg_message_new(h), NULL),
                 message_text(mail_msg_message_new(h), NULL));
            GBytes* d = pick(2) ? g_bytes_new("abc", 3) : NULL;
            const gchar* t = pick(3) == 0 ? NULL : "text/plain";
            const gchar* cs = pick(2) ? "utf-8" : NULL;
            same("part_new", round, part_dump(c_mail_msg_part_new(t, cs, d ? g_bytes_ref(d) : NULL)),
                 part_dump(mail_msg_part_new(t, cs, d ? g_bytes_ref(d) : NULL)));
            if (d != NULL) g_bytes_unref(d);
        }
    }
    same("decompress NULL", 0, bytes_text(c_mail_msg_decompress_rtf(NULL, 50)), bytes_text(mail_msg_decompress_rtf(NULL, 50)));
    printf("%d rounds, %ld checks, %d differences\n", rounds, checks, failures);
    if (g_getenv("DIFF_VERBOSE") != NULL) {
        printf("messages read %d, RTF bodies %d, attachments %d\n", seen_read, seen_rtf, seen_attach);
    }
    return failures == 0 ? 0 : 1;
}
