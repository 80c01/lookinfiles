/* Differential test of mail_view (tools/rust_difftest.sh src/mail/mail_view.c):
 * the old C (c_*) and the Rust preview the same random messages.
 *
 * A message is random headers (From, To, Cc, Subject empty or with markup
 * characters, Date readable, unreadable or missing), then a body: plain
 * text (quoted lines, indented quotes, "-- " and "--" signatures, CRLF,
 * invalid UTF-8, long enough for the 256 KiB stop), HTML alone (<body> or
 * <BODY> or none, </body> or not, cid: references to image parts, to
 * other parts and to missing ones, quoted with " ' ( or bare, over 1 MiB),
 * both as alternatives, multipart/mixed with attachments (named, unnamed,
 * forwarded messages with or without a subject, nested up to 5 deep),
 * multipart/encrypted; parsed with mail_message_parse() (C, the same for
 * both). Compared: the whole PreviewDoc (format, monospace, text, spans)
 * for a NULL subtitle and one with markup characters; mail_view_format_date()
 * of random times (-1, 0, out of range).
 *
 * usage: run <rounds> <seed> */
#include "mail/mail_view.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

PreviewDoc* c_mail_view_message(const MailMessage* msg, const gchar* subtitle);
gchar* c_mail_view_format_date(gint64 t);

static GRand* rnd;
static gint failures;
static glong checks;
static gint seen_html, seen_cut, seen_note, seen_forward, seen_cid;

static gint pick(gint n) {
    return n <= 1 ? 0 : g_rand_int_range(rnd, 0, n);
}

static void same(const gchar* what, gint round, gchar* c, gchar* r) {
    checks++;
    if (g_strcmp0(c, r) != 0 && failures++ < 10) {
        gsize i = 0;
        while (c && r && c[i] && c[i] == r[i]) i++;
        fprintf(stderr, "DIFF %s (round %d) at %zu\n--- C:\n%.600s\n--- Rust:\n%.600s\n", what, round, i,
                c ? c + (i > 100 ? i - 100 : 0) : "(NULL)", r ? r + (i > 100 ? i - 100 : 0) : "(NULL)");
    }
    g_free(c);
    g_free(r);
}

static gchar* dump_doc(PreviewDoc* d) {
    GString* s = g_string_new(NULL);
    g_string_append_printf(s, "format %d mono %d wrap %d label %d chars %d\n", d->format, d->monospace, d->wrap,
                           d->label_width, d->n_chars);
    g_string_append_len(s, d->text->str, (gssize)d->text->len);
    for (guint i = 0; i < d->spans->len; i++) {
        PreviewSpan* sp = &g_array_index(d->spans, PreviewSpan, i);
        g_string_append_printf(s, " [%d-%d %d %s]", sp->start, sp->end, sp->style, sp->arg ? sp->arg : "-");
    }
    if (d->format == PREVIEW_DOC_HTML) {
        seen_html++;
        seen_cid += strstr(d->text->str, ";base64,") != NULL;
    }
    seen_note += strstr(d->text->str, "preview stops here") != NULL;
    seen_forward += strstr(d->text->str, "Forwarded message") != NULL;
    preview_doc_free(d);
    return g_string_free(s, FALSE);
}

static const gchar* nl;

static void header(GString* s, const gchar* name, const gchar* value) {
    g_string_append_printf(s, "%s: %s%s", name, value, nl);
}

static void plain_text(GString* s) {
    gint lines = pick(4) == 0 ? 0 : pick(12);
    if (pick(40) == 0) lines = 30000; /* past the 256 KiB stop */
    if (pick(30) == 0) { /* one line ending at the stop exactly, or one byte either side */
        gint n = 256 * 1024 - 1 + pick(3) - 1;
        for (gint i = 0; i < n; i++) g_string_append_c(s, 'x');
        g_string_append(s, "\nafter\n");
    }
    for (gint i = 0; i < lines; i++) {
        switch (pick(11)) {
        case 0: g_string_append(s, "> quoted"); break;
        case 1: g_string_append(s, "   > indented quote"); break;
        case 2: g_string_append(s, "-- "); break;
        case 3: g_string_append(s, "--"); break;
        case 4: g_string_append(s, ""); break;
        case 5: g_string_append(s, "inv\xff\xfe" "alid"); break;
        case 6: g_string_append(s, " "); break;
        case 7: g_string_append(s, ">"); break;
        default: g_string_append_printf(s, "Line %d with some text, éà, <b>tags</b> & more", i); break;
        }
        g_string_append(s, i % 3 == 0 ? "\r\n" : "\n");
    }
}

static void html_text(GString* s) {
    static const gchar* const OPEN[] = { "<html><head><title>t</title></head><body bgcolor=x>", "<BODY>", "",
                                         "<body", "<p>before body</p><body>" };
    static const gchar* const CLOSE[] = { "</body></html>", "</BODY>", "", "</body>trailing</body>" };
    g_string_append(s, OPEN[pick(G_N_ELEMENTS(OPEN))]);
    gint n = pick(8);
    for (gint i = 0; i < n; i++) {
        switch (pick(9)) {
        case 0: g_string_append(s, "<img src=\"cid:img1@x\">"); break;
        case 1: g_string_append(s, "<img src='cid:img2'>"); break;
        case 2: g_string_append(s, "<div style=\"background:url(cid:img1@x)\">"); break;
        case 3: g_string_append(s, "<img src=cid:doc1 alt=x>"); break;
        case 4: g_string_append(s, "<img src=\"cid:missing\">"); break;
        case 5: g_string_append(s, "text cid:"); break;
        case 6: g_string_append(s, "<p>Para &amp; <i>it</i> \xc3\xa9</p>"); break;
        case 7: g_string_append(s, "x > y < z"); break;
        default: g_string_append(s, "<br>"); break;
        }
    }
    if (pick(40) == 0) {
        for (gint i = 0; i < 70000; i++) g_string_append(s, "<b>x</b>wxyz"); /* past 1 MiB */
        seen_cut++;
    }
    g_string_append(s, CLOSE[pick(G_N_ELEMENTS(CLOSE))]);
}

static void message(GString* s, gint depth);

static void part(GString* s, gint depth) {
    switch (pick(depth < 5 ? 9 : 6)) {
    case 0:
        header(s, "Content-Type", "image/png");
        header(s, "Content-ID", pick(2) ? "<img1@x>" : "<img2>");
        header(s, "Content-Transfer-Encoding", "base64");
        g_string_append_printf(s, "%siVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk%s", nl, nl);
        break;
    case 1:
        header(s, "Content-Type", "application/pdf; name=\"doc.pdf\"");
        header(s, "Content-ID", "<doc1>");
        header(s, "Content-Disposition", "attachment; filename=\"r\xc3\xa9port <1>.pdf\"");
        g_string_append_printf(s, "%s%%PDF-1.4 data%s", nl, nl);
        break;
    case 2:
        header(s, "Content-Type", "application/octet-stream");
        header(s, "Content-Disposition", "attachment");
        g_string_append_printf(s, "%sbinary%s", nl, nl);
        break;
    case 3:
        header(s, "Content-Type", "text/plain; charset=utf-8");
        g_string_append(s, nl);
        plain_text(s);
        break;
    case 4:
        header(s, "Content-Type", "text/html; charset=iso-8859-1");
        g_string_append(s, nl);
        html_text(s);
        break;
    case 5:
        header(s, "Content-Type", "text/plain");
        header(s, "Content-Disposition", "attachment; filename=notes.txt");
        g_string_append_printf(s, "%snotes%s", nl, nl);
        break;
    default:
        header(s, "Content-Type", "message/rfc822");
        g_string_append(s, nl);
        message(s, depth + 1);
        break;
    }
}

static void message(GString* s, gint depth) {
    if (pick(5) != 0) header(s, "From", pick(2) ? "=?utf-8?q?J=C3=B6_<j@x>?= <j@x>" : "Ann <a&b@x>");
    if (pick(3) != 0) header(s, "To", "b@x, \"C, D\" <c@x>");
    if (pick(3) == 0) header(s, "Cc", "e@x");
    if (pick(5) != 0) {
        static const gchar* const SUBJ[] = { "Hello", "", "<b>&amp; \"q\"</b>", "=?utf-8?b?w6k=?=", "  " };
        header(s, "Subject", SUBJ[pick(G_N_ELEMENTS(SUBJ))]);
    }
    if (pick(4) != 0) {
        static const gchar* const DATES[] = { "Tue, 3 Mar 2026 10:00:00 +0200", "garbage date",
                                              "Mon, 1 Jan 1900 00:00:00 +0000", "Fri, 31 Dec 9999 23:59:59 -1200" };
        header(s, "Date", DATES[pick(G_N_ELEMENTS(DATES))]);
    }
    switch (pick(7)) {
    case 0:
        header(s, "Content-Type", "text/html");
        g_string_append(s, nl);
        html_text(s);
        break;
    case 1:
        header(s, "Content-Type", "multipart/alternative; boundary=\"alt\"");
        g_string_append_printf(s, "%s--alt%s", nl, nl);
        if (pick(3) != 0) {
            header(s, "Content-Type", "text/plain");
            g_string_append(s, nl);
            plain_text(s);
            g_string_append_printf(s, "%s--alt%s", nl, nl);
        }
        header(s, "Content-Type", "text/html");
        g_string_append(s, nl);
        html_text(s);
        g_string_append_printf(s, "%s--alt--%s", nl, nl);
        break;
    case 2:
    case 3: {
        gchar* b = g_strdup_printf("mix%d", depth);
        g_string_append_printf(s, "Content-Type: multipart/%s; boundary=\"%s\"%s%s",
                               pick(3) == 0 ? "related" : "mixed", b, nl, nl);
        gint n = 1 + pick(5);
        for (gint i = 0; i < n; i++) {
            g_string_append_printf(s, "--%s%s", b, nl);
            part(s, depth);
            g_string_append(s, nl);
        }
        g_string_append_printf(s, "--%s--%s", b, nl);
        g_free(b);
        break;
    }
    case 5: { /* related: an HTML body and the parts its cid: references name */
        g_string_append_printf(s, "Content-Type: multipart/related; boundary=rel%s%s--rel%s", nl, nl, nl);
        header(s, "Content-Type", "text/html");
        g_string_append(s, nl);
        html_text(s);
        for (gint i = 0; i < 3; i++) {
            g_string_append_printf(s, "%s--rel%s", nl, nl);
            part(s, 5);
        }
        g_string_append_printf(s, "%s--rel--%s", nl, nl);
        break;
    }
    case 4:
        header(s, "Content-Type", "multipart/encrypted; protocol=\"application/pgp-encrypted\"; boundary=e");
        g_string_append_printf(s, "%s--e%sContent-Type: application/octet-stream%s%s-----BEGIN PGP-----%s--e--%s",
                               nl, nl, nl, nl, nl, nl);
        break;
    case 6:
        if (pick(2)) header(s, "Content-Type", "text/plain; charset=windows-1252");
        g_string_append(s, nl);
        plain_text(s);
        break;
    default: break;
    }
}

int main(int argc, char** argv) {
    if (argc < 3) {
        fprintf(stderr, "usage: %s <rounds> <seed>\n", argv[0]);
        return 2;
    }
    gint rounds = atoi(argv[1]);
    rnd = g_rand_new_with_seed((guint32)strtoul(argv[2], NULL, 10));
    g_setenv("TZ", "Europe/Paris", TRUE);
    for (gint round = 0; round < rounds; round++) {
        nl = pick(4) == 0 ? "\r\n" : "\n";
        GString* s = g_string_new(NULL);
        message(s, 0);
        MailMessage* m = mail_message_parse(s->str, s->len, pick(10) == 0 ? (gsize)pick(200) : MAIL_VIEW_MAX_PART);
        const gchar* subtitle = pick(2) ? NULL : pick(2) ? "Mail message \xc2\xb7 4 kB" : "<x> & \"y\"";
        same("message", round, dump_doc(c_mail_view_message(m, subtitle)), dump_doc(mail_view_message(m, subtitle)));
        mail_message_free(m);
        g_string_free(s, TRUE);
        gint64 t;
        switch (pick(5)) {
        case 0: t = -1 - pick(3); break;
        case 1: t = 0; break;
        case 2: t = G_MAXINT64 - pick(3); break;
        case 3: t = 253402300799LL + pick(3) - 1; break;
        default: t = (gint64)g_rand_int(rnd) * 3; break;
        }
        same("format_date", round, c_mail_view_format_date(t), mail_view_format_date(t));
    }
    printf("%d rounds, %ld checks, %d differences\n", rounds, checks, failures);
    if (g_getenv("DIFF_VERBOSE") != NULL) {
        printf("html %d (cid data %d, over 1 MiB %d), stop notes %d, forwarded %d\n", seen_html / 2, seen_cid / 2,
               seen_cut, seen_note / 2, seen_forward / 2);
    }
    return failures == 0 ? 0 : 1;
}
