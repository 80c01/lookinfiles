/* Differential test: old C card_view (c_*) vs the Rust port */
#include "formats/card_view.h"

#include <stdio.h>
#include <string.h>

GArray* c_vformat_parse(const gchar* text, gsize len);
gchar* c_vformat_unescape(const gchar* value);
gchar* c_vformat_param(const gchar* params, const gchar* key);
gint64 c_vformat_parse_time(const gchar* value, gboolean* all_day);
gboolean c_card_view_append_calendar(PreviewDoc* doc, const gchar* text, gsize len);
gboolean c_card_view_append_contacts(PreviewDoc* doc, const gchar* text, gsize len);
gboolean c_card_view_append_desktop(PreviewDoc* doc, const gchar* text, gsize len);

static GRand* rnd;
static gint R(gint n) { return g_rand_int_range(rnd, 0, n); }
static gint failures;

static void same(const gchar* what, const gchar* input, gchar* c, gchar* r) {
    if (g_strcmp0(c, r) != 0 && failures++ < 5) printf("DIFF %s\n  input: %.500s\n  C:    %.800s\n  Rust: %.800s\n", what, input, c, r);
    g_free(c);
    g_free(r);
}

static gchar* dump_lines(GArray* a) {
    GString* s = g_string_new(NULL);
    for (guint i = 0; i < a->len; i++) {
        VLine* l = &g_array_index(a, VLine, i);
        g_string_append_printf(s, "{%s|%s|%s}", l->name, l->params, l->value);
    }
    g_array_free(a, TRUE);
    return g_string_free(s, FALSE);
}

static gchar* dump_doc(gboolean ok, PreviewDoc* d) {
    GString* s = g_string_new(NULL);
    g_string_append_printf(s, "%d: ", ok);
    g_string_append_len(s, d->text->str, (gssize)d->text->len);
    for (guint i = 0; i < d->spans->len; i++) {
        PreviewSpan* sp = &g_array_index(d->spans, PreviewSpan, i);
        g_string_append_printf(s, " [%d-%d %d]", sp->start, sp->end, sp->style);
    }
    for (guint i = 0; i < d->images->len; i++) {
        PreviewImage* im = &g_array_index(d->images, PreviewImage, i);
        gsize n = 0;
        const guint8* b = g_bytes_get_data(im->data, &n);
        g_string_append_printf(s, " <img %d %d %zu %u>", im->offset, im->max_width, n, n ? b[0] + b[n - 1] * 7u : 0u);
    }
    return g_string_free(s, FALSE);
}

static const gchar* CAL[] = {
    "BEGIN:VCALENDAR", "END:VCALENDAR", "BEGIN:VEVENT", "END:VEVENT", "BEGIN:vtodo", "END:VTODO", "begin:VEVENT",
    "X-WR-CALNAME:Team calendar", "SUMMARY:Weekly sync", "SUMMARY:Release\\, day\\nnext", "DTSTART:20261105T090000",
    "DTEND:20261105T093000", "DTSTART;VALUE=DATE:20261102", "DTSTART:20261102", "DTEND:20261106T100000Z",
    "DTSTART;TZID=Europe/Paris:20261105T090000", "DTSTART:20261105T0900Z", "DTSTART:2026110", "DTSTART:20261305",
    "DTSTART:20261105X090000", "DTSTART: 2026 1 5", "DTSTART:-0261105T", "DUE:20261201T120000Z", "DUE:19691231",
    "DTEND:20261104T080000", "DTEND:bad", "LOCATION:Room 4\\, second floor", "LOCATION:", "RRULE:FREQ=WEEKLY;BYDAY=TH;COUNT=10",
    "RRULE:FREQ=daily;INTERVAL=2;UNTIL=20261231", "RRULE:FREQ=MONTHLY;INTERVAL=1", "RRULE:FREQ=HOURLY;BYDAY=MO,WE",
    "RRULE:", "RRULE:INTERVAL=3;FREQ=YEARLY;UNTIL=bad", "ORGANIZER;CN=Ann:mailto:ann@x.org", "ORGANIZER:MAILTO:b@y",
    "ATTENDEE;CN=\"Bob, Jr\";ROLE=REQ:mailto:bob@x", "ATTENDEE:mailto:c@x", "STATUS:CONFIRMED", "STATUS:Tentative",
    "DESCRIPTION:A long text that keeps going on and on with many words to pass the shortening limit of the view; "
    "it goes on and on and on, éèà, with more and more text in it so that it is longer than four hundred characters "
    "once it is repeated a few times, and the cut lands somewhere in the middle of the words of this description, "
    "plus more padding padding padding padding padding padding padding padding padding padding padding padding.",
    "DESCRIPTION:  short  ", "item1.SUMMARY:grouped", "X-FOO;A=\"b:c\":d", ":nocolon", "nocolon", "  folded cont",
    "\tfolded tab", "",
};

static const gchar* VCF[] = {
    "BEGIN:VCARD", "END:VCARD", "begin:vcard", "VERSION:3.0", "FN:Ann Smith", "FN:", "N:Smith;Ann;;Dr.;",
    "N:;;;;", "N:Doe\\;x;John", "ORG:Acme;R&D", "TITLE:Engineer", "EMAIL;TYPE=work,pref:ann@acme.org",
    "EMAIL;TYPE=INTERNET:x@y", "item1.EMAIL;TYPE=\"home\":h@x", "TEL;CELL;WORK:+33 1", "TEL;TYPE=voice,cell:555",
    "TEL;TYPE=pref:1", "TEL:2", "ADR;TYPE=home:;;1 Main St;Town;;12345;France", "ADR:;;;;;;", "URL:https://x.org",
    "BDAY:1990-01-02", "NOTE:Met at the conference\\nCall back", "NOTE: a note that is long enough to be cut; "
    "it goes on and on with words and words and words, more words, many words, éé, until it is longer than three "
    "hundred characters so that the note gets shortened with an ellipsis at the end of it, here and there.",
    "PHOTO;ENCODING=b;TYPE=PNG:iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==",
    "PHOTO;ENCODING=BASE64:QUJD", "PHOTO:data:image/png;base64,QUJDRA==", "PHOTO:data:image/png,QUJD",
    "PHOTO:data:;base64", "PHOTO;ENCODING=b:", "PHOTO;ENCODING=b:!!!!", "PHOTO:http://x/y.png", "X-A:1", "",
};

static const gchar* DESK[] = {
    "[Desktop Entry]", "[Desktop Action new]", "[Desktop Action]", "[Other]", "Name=Files", "Name[fr]=Fichiers",
    "GenericName=File Manager", "Comment=Browse files", "Type=Application", "Exec=lookinfiles %U", "Exec=a;",
    "TryExec=lookinfiles", "Path=/opt", "Icon=folder", "Terminal=false", "StartupWMClass=Look", "NoDisplay=true",
    "OnlyShowIn=GNOME;KDE;", "NotShowIn=X;", "URL=https://x", "Categories=Utility;FileManager;", "Categories=",
    "Keywords=files;browse;", "Keywords[de]=Dateien;", "MimeType=inode/directory;a/1;a/2;a/3;a/4;a/5;a/6;a/7;a/8;a/9;",
    "MimeType=text/plain", "# comment", "", "bad line", "Name=Action", "Exec=x --new", "Version=1.0",
};

static gchar* random_text(const gchar** pieces, gsize n, gint lines) {
    GString* s = g_string_new(NULL);
    gint k = R(lines);
    for (gint i = 0; i < k; i++) {
        g_string_append(s, pieces[R((gint)n)]);
        g_string_append(s, R(8) ? "\r\n" : "\n");
    }
    return g_string_free(s, FALSE);
}

int main(int argc, char** argv) {
    gint iters = argc > 1 ? atoi(argv[1]) : 20000;
    rnd = g_rand_new_with_seed(argc > 2 ? atoi(argv[2]) : 42);
    gint ok[3] = { 0, 0, 0 };
    for (gint it = 0; it < iters; it++) {
        gint kind = R(3);
        gchar* text = kind == 0   ? random_text(CAL, G_N_ELEMENTS(CAL), 40)
                      : kind == 1 ? random_text(VCF, G_N_ELEMENTS(VCF), 40)
                                  : random_text(DESK, G_N_ELEMENTS(DESK), 25);
        gsize len = strlen(text);
        if (R(15) == 0 && len > 0) len = (gsize)R((gint)len);
        /* A cut in a multi-byte character would be invalid UTF-8 (C's
         * g_utf8_strlen() reads past it): back to a character start */
        while (len > 0 && len < strlen(text) && ((guchar)text[len] & 0xc0) == 0x80) len--;
        same("parse", text, dump_lines(c_vformat_parse(text, len)), dump_lines(vformat_parse(text, len)));
        PreviewDoc* dc = preview_doc_new();
        PreviewDoc* dr = preview_doc_new();
        if (R(4) == 0) {
            preview_doc_append(dc, PREVIEW_STYLE_BOLD, "Before\n");
            preview_doc_append(dr, PREVIEW_STYLE_BOLD, "Before\n");
        }
        gboolean bc, br;
        if (kind == 0) {
            bc = c_card_view_append_calendar(dc, text, len);
            br = card_view_append_calendar(dr, text, len);
        } else if (kind == 1) {
            bc = c_card_view_append_contacts(dc, text, len);
            br = card_view_append_contacts(dr, text, len);
        } else {
            bc = c_card_view_append_desktop(dc, text, len);
            br = card_view_append_desktop(dr, text, len);
        }
        ok[kind] += bc;
        same("append", text, dump_doc(bc, dc), dump_doc(br, dr));
        preview_doc_free(dc);
        preview_doc_free(dr);
        GArray* lines = c_vformat_parse(text, len);
        static const gchar* KEYS[] = { "TYPE", "CN", "TZID", "ENCODING", "type", "ROLE" };
        for (guint i = 0; i < lines->len; i++) {
            VLine* l = &g_array_index(lines, VLine, i);
            same("unescape", l->value, c_vformat_unescape(l->value), vformat_unescape(l->value));
            const gchar* key = KEYS[R(G_N_ELEMENTS(KEYS))];
            same("param", l->params, c_vformat_param(l->params, key), vformat_param(l->params, key));
            gboolean ac = 7, ar = 7;
            gint64 tc = c_vformat_parse_time(l->value, &ac);
            gint64 tr = vformat_parse_time(l->value, &ar);
            same("time", l->value, g_strdup_printf("%" G_GINT64_FORMAT " %d", tc, ac), g_strdup_printf("%" G_GINT64_FORMAT " %d", tr, ar));
        }
        g_array_free(lines, TRUE);
        g_free(text);
    }
    printf("%d iterations, %d differences (cal %d, vcf %d, desktop %d)\n", iters, failures, ok[0], ok[1], ok[2]);
    return failures != 0;
}
