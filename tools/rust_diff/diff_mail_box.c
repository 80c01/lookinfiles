/* Differential test of mail_box (tools/rust_difftest.sh src/mail/mail_box.c):
 * the old C (c_*) and the Rust scan the same random mailboxes.
 *
 * A mailbox is random messages: "From " separators (with and without a
 * digit, longer than 512 bytes, with no blank line before, without a
 * sender), headers (Date or none, so the date of the From line; Content-Type
 * multipart/mixed in any case or cut short; Content-Length right, wrong,
 * negative, huge, with blanks or letters; folded lines), headers without
 * their blank line, a header block over 64 KiB, bodies with "From " lines
 * after a blank line or not, ">From " and ">>From " lines, CRLF ends, NUL
 * bytes, empty bodies; the whole cut at a random place or not; every few
 * rounds a mailbox of more than MAIL_BOX_FULL_SCAN (head and tail scans,
 * messages across the cut) or of more than 20,000 messages. Compared:
 * mail_box_looks_like() of the mailbox and of random prefixes, NULL or
 * not, complete, head_count, every entry, then mail_box_message() of
 * random indices (out of range too, with a shorter len): NULL or not,
 * from, to, cc, subject, date, every header, the body parts.
 *
 * usage: run <rounds> <seed> */
#include "mail/mail_box.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

gboolean c_mail_box_looks_like(const gchar* data, gsize len);
MailBox* c_mail_box_scan(const gchar* data, gsize len);
void c_mail_box_free(MailBox* box);
MailMessage* c_mail_box_message(const MailBox* box, guint i, const gchar* data, gsize len, gsize max_part);

static GRand* rnd;
static gint failures;
static glong checks;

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

static gchar* box_text(MailBox* b) {
    if (b == NULL) return NULL;
    GString* s = g_string_new(NULL);
    g_string_append_printf(s, "complete %d head %u n %u\n", b->complete, b->head_count, b->entries->len);
    for (guint i = 0; i < b->entries->len; i++) {
        MailBoxEntry* e = b->entries->pdata[i];
        g_string_append_printf(s, "%zu %zu [%s] [%s] %" G_GINT64_FORMAT " %d\n", e->offset, e->length,
                               e->from ? e->from : "-", e->subject ? e->subject : "-", e->date, e->attachments);
    }
    return g_string_free(s, FALSE);
}

static void part_text(GString* s, const MailPart* p, gint depth) {
    if (p == NULL || depth > 20) return;
    g_string_append_printf(s, "part %s %s %s %d %zu", p->content_type, p->charset ? p->charset : "-",
                           p->filename ? p->filename : "-", p->attachment, p->size);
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

static gchar* message_text(MailMessage* m) {
    if (m == NULL) return NULL;
    GString* s = g_string_new(NULL);
    g_string_append_printf(s, "[%s] [%s] [%s] [%s] [%s] %" G_GINT64_FORMAT " %d\n", m->from ? m->from : "-",
                           m->to ? m->to : "-", m->cc ? m->cc : "-", m->subject ? m->subject : "-",
                           m->date_raw ? m->date_raw : "-", m->date, m->encrypted);
    for (guint i = 0; m->headers != NULL && i < m->headers->len; i++) {
        g_string_append_printf(s, "h %s\n", (gchar*)m->headers->pdata[i]);
    }
    part_text(s, m->root, 0);
    mail_message_free(m);
    return g_string_free(s, FALSE);
}

/* ---- random mailboxes ---- */

static const gchar* const SEPARATORS[] = {
    "From a@b.example Mon Nov  2 08:00:00 2026", "From MAILER-DAEMON Fri Jul  8 12:08:34 2011",
    "From bob@x Thu Jan  1 00:00:00 1970", "From x", "From  2026", "From nobody Sat, 3 Jan 2026 10:00:00 +0100",
    "From a@b Mon Nov 31 25:61:61 2026", "From a@b garbage 7", "From ",
};

static void append_separator(GString* s) {
    if (pick(20) == 0) { /* a line of 505 to 520 bytes, its newline aside */
        gsize start = s->len;
        gsize total = 505 + (gsize)pick(16);
        g_string_append(s, "From a@b 2026 ");
        while (s->len - start < total) g_string_append_c(s, 'x');
    } else {
        g_string_append(s, SEPARATORS[pick(G_N_ELEMENTS(SEPARATORS))]);
    }
}

static const gchar* nl(gboolean crlf) {
    return crlf ? "\r\n" : "\n";
}

static void append_body(GString* s, gboolean crlf, gint lines) {
    for (gint i = 0; i < lines; i++) {
        switch (pick(12)) {
        case 0: g_string_append(s, "From the start of a line"); break;
        case 1: g_string_append(s, ">From quoted 2026"); break;
        case 2: g_string_append(s, ">>From twice"); break;
        case 3: g_string_append(s, ""); break;
        case 4: g_string_append(s, "From x@y Mon Nov  2 08:00:00 2026"); break;
        case 8: g_string_append_printf(s, "%sFrom x@y Mon Nov  2 08:00:00 2026", nl(crlf)); break;
        case 5: g_string_append_len(s, "nul\0byte", 8); break;
        case 6: g_string_append(s, ">"); break;
        case 7: g_string_append(s, "Header: like"); break;
        default: g_string_append_printf(s, "body line %d", pick(1000)); break;
        }
        g_string_append(s, nl(crlf && pick(4) != 0));
    }
}

/* One message, separator included; body_len receives the body's length */
static void append_message(GString* s, gboolean crlf) {
    append_separator(s);
    g_string_append(s, nl(crlf));
    if (pick(6) == 0) { /* a first header line that looks_like() may refuse */
        static const gchar* const ODD[] = { "X Y: z", "X\tY: z", " Subject: x", "Subj\x7f: x", ":x", "Subject : x",
                                            "N\xc3\xa9: x", "~: x", "!: x", "no colon here at all" };
        g_string_append_printf(s, "%s%s", ODD[pick(G_N_ELEMENTS(ODD))], nl(crlf));
    }
    if (pick(3) != 0) g_string_append_printf(s, "From: =?utf-8?q?J=C3=B6?= <j%d@x>%s", pick(9), nl(crlf));
    if (pick(3) != 0) g_string_append_printf(s, "Subject: s%d%s", pick(99), nl(crlf));
    if (pick(3) == 0) g_string_append_printf(s, "Date: Tue, %d Mar 2026 10:00:00 +0200%s", 1 + pick(28), nl(crlf));
    if (pick(4) == 0) {
        static const gchar* const CT[] = { "multipart/mixed; boundary=b", "MULTIPART/MIXED", "multipart/mixe",
                                           "text/plain", "multipart/alternative; boundary=b", "" };
        g_string_append_printf(s, "Content-Type: %s%s", CT[pick(G_N_ELEMENTS(CT))], nl(crlf));
    }
    if (pick(20) == 0) {
        g_string_append(s, "X-Big: ");
        for (gint i = 0; i < 66000; i++) g_string_append_c(s, 'b');
        g_string_append(s, nl(crlf));
    }
    if (pick(5) == 0) g_string_append_printf(s, "Received: from a%s\tby b%s", nl(crlf), nl(crlf));
    gint lines = pick(4) == 0 ? 0 : pick(8);
    GString* body = g_string_new(NULL);
    append_body(body, crlf, lines);
    if (pick(2) == 0) {
        gint64 cl = (gint64)body->len;
        switch (pick(12)) {
        case 0: cl += pick(9) - 4; break;
        case 1: cl = -1 - pick(5); break;
        case 2: cl = G_MAXINT64; break;
        default: break;
        }
        static const gchar* const PAD[] = { "", " ", "  +", "x", "0" };
        g_string_append_printf(s, "Content-Length: %s%" G_GINT64_FORMAT "%s", PAD[pick(G_N_ELEMENTS(PAD))], cl,
                               nl(crlf));
    }
    if (pick(15) != 0) g_string_append(s, nl(crlf)); /* the blank line after the headers */
    g_string_append_len(s, body->str, (gssize)body->len);
    g_string_free(body, TRUE);
    if (pick(6) != 0) g_string_append(s, nl(crlf)); /* the blank line before the next one */
}

static GString* make_box(gint round) {
    GString* s = g_string_new(NULL);
    gboolean crlf = pick(5) == 0;
    if (pick(15) == 0) g_string_append(s, pick(2) ? "Not a mailbox\n" : "From x\nheader\n");
    gint kind = round % 25;
    if (kind == 7) { /* more than MAIL_BOX_FULL_SCAN */
        while (s->len < MAIL_BOX_FULL_SCAN + (gsize)pick(MAIL_BOX_PART_SCAN * 2)) {
            append_message(s, crlf);
            if (pick(50) == 0) {
                gsize n = (gsize)pick(3 * 1024 * 1024);
                gsize at = s->len;
                g_string_set_size(s, at + n);
                memset(s->str + at, pick(2) ? 'f' : '\n', n);
            }
        }
    } else if (kind == 13) { /* more than 20,000 messages */
        gint n = 19990 + pick(30);
        for (gint i = 0; i < n; i++) g_string_append(s, "From a@b Mon Nov  2 08:00:00 2026\nSubject: t\n\nb\n\n");
    } else {
        gint n = 1 + pick(10);
        for (gint i = 0; i < n; i++) append_message(s, crlf);
    }
    if (pick(8) == 0) { /* mboxcl: the last message ends at the end of the file, a separator in its body */
        static const gchar BODY[] = "text\n\nFrom x@y Mon Nov  2 08:00:00 2026\nmore\n";
        g_string_append_printf(s, "From a@b Mon Nov  2 08:00:00 2026\nContent-Length: %zu\n\n%s",
                               sizeof BODY - 1 - (gsize)pick(2), BODY);
    } else if (pick(8) == 0) {
        g_string_append(s, pick(2) ? ">From " : ">>From ");
    }
    if (pick(5) == 0 && s->len > 0) g_string_truncate(s, (gsize)pick((gint)MIN(s->len, G_MAXINT32)));
    return s;
}

int main(int argc, char** argv) {
    if (argc < 3) {
        fprintf(stderr, "usage: %s <rounds> <seed>\n", argv[0]);
        return 2;
    }
    gint rounds = atoi(argv[1]);
    rnd = g_rand_new_with_seed((guint32)strtoul(argv[2], NULL, 10));
    gint scanned = 0, big = 0, messages = 0;
    for (gint round = 0; round < rounds; round++) {
        GString* s = make_box(round);
        for (gint k = 0; k < 4; k++) {
            gsize len = k == 0 ? s->len : (gsize)pick((gint)MIN(s->len + 1, 400));
            same("looks_like", round, g_strdup_printf("%d", c_mail_box_looks_like(s->str, len)),
                 g_strdup_printf("%d", mail_box_looks_like(s->str, len)));
        }
        MailBox* bc = c_mail_box_scan(s->str, s->len);
        MailBox* br = mail_box_scan(s->str, s->len);
        scanned += bc != NULL;
        big += bc != NULL && !bc->complete;
        same("scan", round, box_text(bc), box_text(br));
        guint n = bc != NULL ? bc->entries->len : 0;
        for (gint k = 0; k < 6; k++) {
            guint i = k < 5 && n > 0 ? (guint)pick((gint)n) : n + (guint)pick(2);
            gsize len = pick(6) == 0 ? (gsize)pick((gint)MIN(s->len + 1, G_MAXINT32)) : s->len;
            gsize max_part = pick(3) == 0 ? (gsize)pick(100) : 1 << 20;
            MailMessage* mc = c_mail_box_message(bc, i, s->str, len, max_part);
            messages += mc != NULL;
            same("message", round, message_text(mc), message_text(mail_box_message(br, i, s->str, len, max_part)));
        }
        same("looks_like NULL", round, g_strdup_printf("%d", c_mail_box_looks_like(NULL, 5)),
             g_strdup_printf("%d", mail_box_looks_like(NULL, 5)));
        c_mail_box_free(bc);
        mail_box_free(br);
        g_string_free(s, TRUE);
    }
    mail_box_free(NULL);
    printf("%d rounds, %ld checks, %d differences\n", rounds, checks, failures);
    if (g_getenv("DIFF_VERBOSE") != NULL) printf("mailboxes %d, partial %d, messages %d\n", scanned, big, messages);
    return failures == 0 ? 0 : 1;
}
