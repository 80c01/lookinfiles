/* Differential test of mail_message (tools/rust_difftest.sh src/mail/mail_message.c):
 * the old C (c_*) and the Rust parse and query the same random messages.
 *
 * A message: an emlx byte count line or not; headers (From, To, Cc,
 * Subject, Date, Message-ID, others) with RFC 2047 encoded words (base64,
 * quoted-printable, RFC 2231 languages, unknown charsets, broken and
 * unterminated ones, white space between them), raw 8-bit text, folded
 * lines, names with spaces or 8-bit bytes (not headers), CRLF or LF, no
 * blank line; Content-Type (text, html in capitals, multipart mixed,
 * alternative, related, encrypted, message/rfc822, pkcs7, empty, junk)
 * with charsets, names and boundaries quoted, escaped, RFC 2231 encoded
 * (with and without charset and language, %00, bad escapes) and continued;
 * Content-Transfer-Encoding (base64 with junk, quoted-printable with soft
 * breaks, others); Content-Disposition; Content-ID; bodies (8-bit, UTF-8,
 * NULs, empty); multiparts nested ten levels and more with preambles,
 * epilogues, CRLF delimiters, delimiters as prefixes, a missing closing
 * delimiter, over 500 parts; messages inside messages. The mail fixtures
 * (given after the seed) too, whole, cut and with bytes changed.
 * Compared: the whole tree (fields, raw headers, every part with its
 * data), mail_message_header() of names present and not, the body (plain
 * and HTML), the attachments and mail_message_find_cid() (as paths in the
 * tree), mail_part_text() of every part (also empty ones), and alone
 * mail_decode_header(), mail_parse_date() of random dates and
 * mail_to_utf8() of random bytes in random charsets.
 *
 * usage: run <rounds> <seed> [messages...] */
#include "mail/mail_message.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

MailMessage* c_mail_message_parse(const gchar* data, gsize len, gsize max_part);
void c_mail_message_free(MailMessage* msg);
const gchar* c_mail_message_header(const MailMessage* msg, const gchar* name);
gchar* c_mail_decode_header(const gchar* raw);
gint64 c_mail_parse_date(const gchar* text);
const MailPart* c_mail_message_body(const MailMessage* msg, gboolean html);
GPtrArray* c_mail_message_attachments(const MailMessage* msg);
const MailPart* c_mail_message_find_cid(const MailMessage* msg, const gchar* cid);
gchar* c_mail_part_text(const MailPart* part);
gchar* c_mail_to_utf8(const gchar* data, gsize len, const gchar* charset);

static GRand* rnd;
static gint failures;
static glong checks;
static GPtrArray* fixtures;
static glong seen_parts, seen_attach, seen_bodies;

static gint pick(gint n) {
    return n <= 1 ? 0 : g_rand_int_range(rnd, 0, n);
}

#define ANY(v) (v)[pick(G_N_ELEMENTS(v))]

static void same(const gchar* what, gint round, gchar* c, gchar* r) {
    checks++;
    if (g_strcmp0(c, r) != 0 && failures++ < 10) {
        fprintf(stderr, "DIFF %s (round %d)\n--- C:\n%.3000s\n--- Rust:\n%.3000s\n", what, round, c ? c : "(NULL)",
                r ? r : "(NULL)");
    }
    g_free(c);
    g_free(r);
}

/* ---- dump ---- */

typedef gchar* (*TextFn)(const MailPart*);

static void message_dump(GString* s, const MailMessage* m, TextFn text, gint depth);

static void part_dump(GString* s, const MailPart* p, TextFn text, gint depth) {
    g_string_append_printf(s, "%*spart [%s] [%s] [%s] [%s] %d %zu", depth, "", p->content_type,
                           p->charset ? p->charset : "-", p->filename ? p->filename : "-",
                           p->content_id ? p->content_id : "-", p->attachment, p->size);
    if (p->data != NULL) {
        gchar* sum = g_compute_checksum_for_bytes(G_CHECKSUM_SHA1, p->data);
        g_string_append_printf(s, " %zu %s", g_bytes_get_size(p->data), sum);
        g_free(sum);
    }
    gchar* t = text(p);
    g_string_append_printf(s, " text[%s]\n", t != NULL ? t : "(NULL)");
    g_free(t);
    for (guint i = 0; p->children != NULL && i < p->children->len; i++) part_dump(s, p->children->pdata[i], text, depth + 1);
    if (p->message != NULL) message_dump(s, p->message, text, depth + 1);
}

static void message_dump(GString* s, const MailMessage* m, TextFn text, gint depth) {
    g_string_append_printf(s, "%*smsg [%s] [%s] [%s] [%s] [%s] %" G_GINT64_FORMAT " [%s] %d\n", depth, "",
                           m->from ? m->from : "-", m->to ? m->to : "-", m->cc ? m->cc : "-",
                           m->subject ? m->subject : "-", m->date_raw ? m->date_raw : "-", m->date,
                           m->message_id ? m->message_id : "-", m->encrypted);
    for (guint i = 0; i < m->headers->len; i++) g_string_append_printf(s, "%*sh %s\n", depth, "", (gchar*)m->headers->pdata[i]);
    part_dump(s, m->root, text, depth);
}

/* Path of a part in the tree ("0.2.1"), NULL when not found */
static gboolean path_of(const MailPart* p, const MailPart* want, GString* path) {
    if (p == want) return TRUE;
    for (guint i = 0; p->children != NULL && i < p->children->len; i++) {
        gsize len = path->len;
        g_string_append_printf(path, ".%u", i);
        if (path_of(p->children->pdata[i], want, path)) return TRUE;
        g_string_truncate(path, len);
    }
    if (p->message != NULL) {
        gsize len = path->len;
        g_string_append(path, ".m");
        if (path_of(p->message->root, want, path)) return TRUE;
        g_string_truncate(path, len);
    }
    return FALSE;
}

static gchar* where(const MailMessage* m, const MailPart* p) {
    if (p == NULL) return g_strdup("(none)");
    GString* path = g_string_new("r");
    if (!path_of(m->root, p, path)) g_string_assign(path, "(outside)");
    return g_string_free(path, FALSE);
}

static gchar* queries(const MailMessage* m, gboolean rust, const gchar* const* names, const gchar* cid) {
    GString* s = g_string_new(NULL);
    for (gint i = 0; names[i] != NULL; i++) {
        const gchar* h = rust ? mail_message_header(m, names[i]) : c_mail_message_header(m, names[i]);
        g_string_append_printf(s, "header %s [%s]\n", names[i], h != NULL ? h : "(NULL)");
    }
    for (gint html = 0; html < 2; html++) {
        const MailPart* b = rust ? mail_message_body(m, html) : c_mail_message_body(m, html);
        if (!rust) seen_bodies += b != NULL;
        gchar* w = where(m, b);
        g_string_append_printf(s, "body %d %s\n", html, w);
        g_free(w);
    }
    GPtrArray* a = rust ? mail_message_attachments(m) : c_mail_message_attachments(m);
    if (!rust) seen_attach += a->len;
    for (guint i = 0; i < a->len; i++) {
        gchar* w = where(m, a->pdata[i]);
        g_string_append_printf(s, "attachment %s\n", w);
        g_free(w);
    }
    g_ptr_array_unref(a);
    const MailPart* c = rust ? mail_message_find_cid(m, cid) : c_mail_message_find_cid(m, cid);
    gchar* w = where(m, c);
    g_string_append_printf(s, "cid [%s] %s\n", cid ? cid : "(NULL)", w);
    g_free(w);
    if (m->root->message != NULL) {
        gchar* sub = queries(m->root->message, rust, names, cid);
        g_string_append(s, sub);
        g_free(sub);
    }
    return g_string_free(s, FALSE);
}

static void count_parts(const MailPart* p) {
    seen_parts++;
    for (guint i = 0; p->children != NULL && i < p->children->len; i++) count_parts(p->children->pdata[i]);
    if (p->message != NULL) count_parts(p->message->root);
}

/* ---- random messages ---- */

static const gchar* const WORDS[] = {
    "=?utf-8?B?Q2Fmw6k=?=", "=?iso-8859-1?Q?Caf=E9_cr=E8me?=", "=?UTF-8*fr?q?x_y?=", "=?x-unknown?Q?abc?=",
    "=?utf-8?Z?bad?=", "=?utf-8?B?broken", "=?utf-8?b?", "=?windows-1252?Q?=93q=94?=", "=?utf-8?B?AAEC?=",
    "Ann Smith", "<ann@example.com>", "\xe9t\xe9", "\xc3\xa9t\xc3\xa9", "\"Quoted, Name\"", "", "=?", "?=",
    "=??Q?x?=", "=?utf-8?Q?a=", "=?gb2312?B?xOO6ww==?=", "=?koi8-r*ru?Q?=C1=C2?=",
};

static void header_value(GString* m) {
    gint n = 1 + pick(4);
    for (gint i = 0; i < n; i++) {
        if (i > 0) g_string_append(m, ANY(((const gchar*[]){ " ", "  ", "\t", "\r\n ", "\n\t", "" })));
        g_string_append(m, ANY(WORDS));
    }
}

static const gchar* const DATES[] = {
    "Tue, 3 Mar 2026 10:00:00 +0200", "3 Mar 26 10:00 -0500", "Mon, 31 Feb 2026 25:61:00 GMT", "Jan 1 1970 00:00:00",
    "Sat, 05 Dec 2026 23:59:59 PST", "05 dec 99 1:2:3 EDT", "Thu, 1 Jan 2000 12:00 +1x00", "1 Foo 2020 10:00",
    "garbage", "", "2026-12-05T10:00:00Z", "12 Mar 2026 :30", "12 Mar 2026 10:30:99999999999 cst",
    "Wed, 2 Jun 2049 01:02:03 +9999", "7 JUL 49 7:07", "1 Jan 50 10:00", "2 Feb 99 3:04", "13 Aug 2026 08:00:00 MDT mst", "1, 2, 3 Sep 4:5",
};

static const gchar* const CTYPES[] = {
    "text/plain", "text/plain; charset=\"utf-8\"", "text/plain; charset=iso-8859-1", "TEXT/HTML; CHARSET=UTF8",
    "text/plain; charset*=utf-8''%C3%A9", "text/html; charset=\"us-ascii\"; name=page.html",
    "application/pdf; name=\"report.pdf\"", "application/octet-stream; name*0=\"lo\"; name*1=\"ng.bin\"",
    "image/png; name*0*=utf-8'en'%41%42; name*1*=%43%zz; name*2=D", "image/jpeg; name*=''%00x",
    "application/pkcs7-mime; smime-type=enveloped-data", "application/x-pkcs7-mime", "", ";", "junk",
    "text/plain; charset=\"a\\\"b\"; format=flowed", "text/plain;charset=;name", "text/plain; =x; name = \" spaced \" ",
    "text/x-unknown; charset=gb2312", "text/plain; charset=windows-1251", "text/plain; name*=utf-8''%E2%82%AC%2",
    "application/zip; name*01*=koi8-r''%C1", "application/zip; name*0*=koi8-r''%C1; name*01*=koi8-r''%C2",
};

static const gchar* const BODIES[] = {
    "Hello,\r\nsee attached.\r\n", "", "\xe9t\xe9 \x80", "\xc3\xa9t\xc3\xa9 \xe2\x82\xac\n", "a\0b", "Q2Fmw6k=\r\nISE=",
    "Caf=E9 cr=\r\n=E8me =3D =\nsoft=XY=4", "<p>Hi <img src=\"cid:img1\"></p>", "SGVsbG8*gd29y!bGQ= = =", "\n\n\n",
};

static void part(GString* m, gint depth, gint* budget);

static void headers_and_body(GString* m, gint depth, gint* budget, gboolean top) {
    const gchar* nl = pick(3) == 0 ? "\n" : "\r\n";
    if (top) {
        static const gchar* const NAMES[] = { "From", "To", "Cc", "Subject", "Message-ID", "X-Mailer", "from", "SUBJECT" };
        gint n = pick(7);
        for (gint i = 0; i < n; i++) {
            g_string_append_printf(m, "%s: ", ANY(NAMES));
            header_value(m);
            g_string_append(m, nl);
        }
        if (pick(3) != 0) g_string_append_printf(m, "Date: %s%s", ANY(DATES), nl);
        if (pick(10) == 0) g_string_append_printf(m, " continued without a header%s", nl);
        if (pick(15) == 0) g_string_append_printf(m, "Bad Name: x%s", nl);
        if (pick(15) == 0) g_string_append_printf(m, "N\xe9: x%s", nl);
    }
    if (top && depth == 0 && pick(40) == 0) { /* over MAX_PARTS parts */
        g_string_append_printf(m, "Content-Type: multipart/mixed; boundary=flat%s%s", nl, nl);
        for (gint i = 0; i < 520; i++) g_string_append_printf(m, "--flat%sContent-Type: text/plain%s%spart %d%s", nl, nl, nl, i, nl);
        g_string_append_printf(m, "--flat--%s", nl);
        return;
    }
    gint kind = depth > 12 ? pick(3) : pick(9);
    gchar* boundary = g_strdup_printf("b%d_%d", depth, pick(3));
    if (kind == 3 || kind == 4) {
        static const gchar* const MP[] = { "multipart/mixed", "multipart/alternative", "multipart/related",
                                           "multipart/encrypted", "MULTIPART/Mixed" };
        static const gchar* const BQ[] = { "boundary=\"%s\"", "boundary=%s", "BOUNDARY=\"%s\"", "boundary*=''%s",
                                           "boundary=\"\"", "x=y" };
        gchar* b = g_strdup_printf(ANY(BQ), boundary);
        g_string_append_printf(m, "Content-Type: %s; %s%s", ANY(MP), b, nl);
        g_free(b);
    } else if (kind == 5) {
        g_string_append_printf(m, "Content-Type: message/rfc822%s", nl);
    } else if (pick(4) != 0) {
        g_string_append_printf(m, "Content-Type: %s%s", ANY(CTYPES), nl);
    }
    gboolean b64 = FALSE;
    if (kind != 3 && kind != 4 && pick(3) == 0) {
        static const gchar* const CTE[] = { "base64", "quoted-printable", "7bit", "BASE64; x", "8bit" };
        const gchar* cte = ANY(CTE);
        b64 = g_ascii_strncasecmp(cte, "base64", 6) == 0;
        g_string_append_printf(m, "Content-Transfer-Encoding: %s%s", cte, nl);
    }
    if (pick(4) == 0) {
        static const gchar* const CD[] = { "attachment", "attachment; filename=\"x.pdf\"", "inline",
                                           "inline; filename*=utf-8''%E2%82%AC.txt", "ATTACHMENT ; size=3", "" };
        g_string_append_printf(m, "Content-Disposition: %s%s", ANY(CD), nl);
    }
    if (pick(5) == 0) g_string_append_printf(m, "Content-ID: %s%s", ANY(((const gchar*[]){ "<img1>", "img1", "<>", " <a@b> ", "<x" })), nl);
    if (pick(20) != 0) g_string_append(m, nl); /* the blank line */
    if (kind == 3 || kind == 4) {
        if (pick(2)) g_string_append_printf(m, "preamble%s", nl);
        gint n = pick(4);
        for (gint i = 0; i < n && *budget > 0; i++) {
            g_string_append_printf(m, "--%s%s%s", boundary, pick(10) == 0 ? "x" : "", nl);
            part(m, depth + 1, budget);
            g_string_append(m, nl);
        }
        if (pick(5) != 0) g_string_append_printf(m, "--%s--%s", boundary, nl);
        if (pick(3) == 0) g_string_append_printf(m, "epilogue%s", nl);
    } else if (kind == 5) {
        headers_and_body(m, depth + 1, budget, TRUE);
    } else {
        const gchar* body = ANY(BODIES);
        gsize blen = body[0] == 'a' && body[1] == '\0' ? 3 : strlen(body);
        if (b64 && pick(2)) {
            gchar* e = g_base64_encode((const guchar*)body, blen);
            g_string_append(m, e);
            g_free(e);
        } else {
            g_string_append_len(m, body, (gssize)blen);
        }
        if (pick(8) == 0) for (gint i = 0; i < 40; i++) g_string_append(m, "long line of body text ");
    }
    g_free(boundary);
}

static void part(GString* m, gint depth, gint* budget) {
    (*budget)--;
    headers_and_body(m, depth, budget, FALSE);
}

static GBytes* random_message(void) {
    if (fixtures->len > 0 && pick(5) == 0) {
        GBytes* f = fixtures->pdata[pick((gint)fixtures->len)];
        gsize n = 0;
        const guint8* d = g_bytes_get_data(f, &n);
        guint8* copy = g_memdup2(d, n);
        for (gint k = pick(3) == 0 ? 0 : pick(6); k > 0 && n > 0; k--) copy[pick((gint)n)] = (guint8)pick(256);
        if (pick(4) == 0) n = (gsize)pick((gint)n + 1);
        return g_bytes_new_take(copy, n);
    }
    GString* m = g_string_new(NULL);
    if (pick(10) == 0) g_string_append(m, ANY(((const gchar*[]){ "123\n", "45 \n", "9\n", "0\n", "123456789012\n", "77 x\n" })));
    gint budget = pick(15) == 0 ? 600 : 30;
    headers_and_body(m, 0, &budget, TRUE);
    gsize len = m->len;
    return g_bytes_new_take(g_string_free(m, FALSE), len);
}

static void compare(gint round, GBytes* b) {
    gsize n = 0;
    const gchar* d = g_bytes_get_data(b, &n);
    gsize max_part = pick(4) == 0 ? (gsize)pick(60) : 1 << 20;
    MailMessage* mc = c_mail_message_parse(d, n, max_part);
    MailMessage* mr = mail_message_parse(d, n, max_part);
    count_parts(mc->root);
    GString* sc = g_string_new(NULL);
    GString* sr = g_string_new(NULL);
    message_dump(sc, mc, c_mail_part_text, 0);
    message_dump(sr, mr, mail_part_text, 0);
    same("message", round, g_string_free(sc, FALSE), g_string_free(sr, FALSE));
    static const gchar* const NAMES[] = { "From", "subject", "Content-Type", "X-None", "Date", "", "Fro", NULL };
    static const gchar* const CIDS[] = { "img1", "a@b", "", "x", NULL };
    const gchar* cid = ANY(CIDS);
    same("queries", round, queries(mc, FALSE, NAMES, cid), queries(mr, TRUE, NAMES, cid));
    c_mail_message_free(mc);
    mail_message_free(mr);
}

int main(int argc, char** argv) {
    if (argc < 3) {
        fprintf(stderr, "usage: %s <rounds> <seed> [messages...]\n", argv[0]);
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
        GBytes* b = random_message();
        compare(round, b);
        g_bytes_unref(b);
        GString* h = g_string_new(NULL);
        header_value(h);
        same("decode_header", round, c_mail_decode_header(h->str), mail_decode_header(h->str));
        g_string_free(h, TRUE);
        const gchar* date = ANY(DATES);
        same("parse_date", round, g_strdup_printf("%" G_GINT64_FORMAT, c_mail_parse_date(date)),
             g_strdup_printf("%" G_GINT64_FORMAT, mail_parse_date(date)));
        static const gchar* const CS[] = { NULL, "utf-8", " UTF8 ", "ISO-8859-1", "latin1", "us-ascii", "koi8-r",
                                           "x-bogus", "", "windows-1252", "shift_jis", "UTF-16" };
        static const gchar* const DATA[] = { "plain", "\xe9t\xe9", "\xc3\xa9", "a\0b\xff", "", "\x82\xa0" };
        const gchar* data = ANY(DATA);
        gsize dl = data[0] == 'a' ? 4 : strlen(data);
        const gchar* cs = ANY(CS);
        same("to_utf8", round, c_mail_to_utf8(data, dl, cs), mail_to_utf8(data, dl, cs));
        if (round % 50 == 0) {
            same("to_utf8 NULL", round, c_mail_to_utf8(NULL, 0, cs), mail_to_utf8(NULL, 0, cs));
            same("decode NULL", round, c_mail_decode_header(NULL), mail_decode_header(NULL));
            same("date NULL", round, g_strdup_printf("%" G_GINT64_FORMAT, c_mail_parse_date(NULL)),
                 g_strdup_printf("%" G_GINT64_FORMAT, mail_parse_date(NULL)));
        }
    }
    printf("%d rounds, %ld checks, %d differences\n", rounds, checks, failures);
    if (g_getenv("DIFF_VERBOSE") != NULL) {
        printf("parts %ld, bodies %ld, attachments %ld\n", seen_parts, seen_bodies, seen_attach);
    }
    g_ptr_array_unref(fixtures);
    return failures == 0 ? 0 : 1;
}
