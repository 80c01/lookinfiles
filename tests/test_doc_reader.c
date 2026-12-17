/* Unit tests for src/office/doc_reader: Word 97-2003 documents built in
 * memory (FIB, one 8-bit piece, FKPs, style sheet) and read as text. */
#include "office/doc_reader.h"

#include <gio/gio.h>
#include <string.h>

#include "ole_builder.h"

#define FC0 2048

/* Direct formatting over [from, to) characters of the text */
typedef struct {
    guint32 from, to;
    guint16 istd;          /* paragraph runs */
    const guint8* grpprl;
    gsize len;
} Run;

typedef struct {
    const gchar* text;      /* main text */
    const gchar* stories;   /* header document after it */
    const Run* chpx;
    gint n_chpx;
    const Run* papx;
    gint n_papx;
    GByteArray* stsh;       /* style sheet, or NULL */
    guint16 flags;          /* FIB flags (1Table is added) */
    guint16 nfib;
} DocSpec;

/* One FKP page with the runs; gaps get runs without properties */
static void fkp_page(guint8* page, const Run* runs, gint n, gboolean papx, guint32 end) {
    memset(page, 0, 512);
    page[511] = (guint8)n;
    gsize step = papx ? 13 : 1;
    gsize rgb = 4 * ((gsize)n + 1);
    gsize at = 256;
    for (gint i = 0; i < n; i++) {
        ob_put32(page + 4 * i, FC0 + runs[i].from);
        ob_put32(page + 4 * (i + 1), i + 1 < n ? FC0 + runs[i + 1].from : FC0 + MAX(runs[i].to, end));
        page[rgb + i * step] = (guint8)(at / 2);
        if (papx) {
            /* cb (words), istd, then the sprms */
            page[at] = 0;
            page[at + 1] = (guint8)((runs[i].len + 2 + 1) / 2);
            ob_put16(page + at + 2, runs[i].istd);
            memcpy(page + at + 4, runs[i].grpprl, runs[i].len);
            at += 4 + runs[i].len;
        } else {
            page[at] = (guint8)runs[i].len;
            memcpy(page + at + 1, runs[i].grpprl, runs[i].len);
            at += 1 + runs[i].len;
        }
        at = (at + 1) & ~(gsize)1;
    }
}

static GBytes* doc_file(const DocSpec* d) {
    guint32 n_text = (guint32)strlen(d->text);
    guint32 n_hdd = d->stories != NULL ? (guint32)strlen(d->stories) : 0;
    guint8* f = g_malloc0(8 * 512);
    ob_put16(f, 0xA5EC);
    ob_put16(f + 2, d->nfib != 0 ? d->nfib : 0xC1);
    ob_put16(f + 0x0A, d->flags | 0x0200);
    ob_put16(f + 32, 14);
    ob_put16(f + 62, 22);
    ob_put32(f + 64 + 12, n_text);
    ob_put32(f + 64 + 20, n_hdd);
    gsize rg = 64 + 22 * 4 + 2;
    ob_put16(f + rg - 2, 93);
    memcpy(f + FC0, d->text, n_text);
    if (n_hdd > 0) memcpy(f + FC0 + n_text, d->stories, n_hdd);
    /* Word 6 fields */
    ob_put32(f + 0x18, FC0);
    ob_put32(f + 0x1C, FC0 + n_text);

    GByteArray* t = g_byte_array_new();
    guint8 zero[4] = { 0 };
    g_byte_array_append(t, zero, 4);
    guint8 clx[5 + 8 + 8] = { 0x02 };
    ob_put32(clx + 1, 16);
    ob_put32(clx + 9, n_text + n_hdd);
    ob_put32(clx + 13 + 2, (FC0 * 2) | 0x40000000u);
    ob_put32(f + rg + 66 * 4, t->len);
    ob_put32(f + rg + 67 * 4, sizeof clx);
    g_byte_array_append(t, clx, sizeof clx);
    guint8 bte[12];
    ob_put32(bte, FC0);
    ob_put32(bte + 4, FC0 + n_text + n_hdd);
    if (d->n_chpx > 0) {
        fkp_page(f + 6 * 512, d->chpx, d->n_chpx, FALSE, n_text + n_hdd);
        ob_put32(bte + 8, 6);
        ob_put32(f + rg + 24 * 4, t->len);
        ob_put32(f + rg + 25 * 4, 12);
        g_byte_array_append(t, bte, 12);
    }
    if (d->n_papx > 0) {
        fkp_page(f + 7 * 512, d->papx, d->n_papx, TRUE, n_text + n_hdd);
        ob_put32(bte + 8, 7);
        ob_put32(f + rg + 26 * 4, t->len);
        ob_put32(f + rg + 27 * 4, 12);
        g_byte_array_append(t, bte, 12);
    }
    if (d->stsh != NULL) {
        ob_put32(f + rg + 2 * 4, t->len);
        ob_put32(f + rg + 3 * 4, d->stsh->len);
        g_byte_array_append(t, d->stsh->data, d->stsh->len);
    }
    if (n_hdd > 0) {
        /* 6 separators, even / odd header (odd: the first line), even / odd footer, first header / footer */
        const gchar* nl = strchr(d->stories, '\r');
        guint32 cut = nl != NULL ? (guint32)(nl - d->stories) + 1 : n_hdd;
        guint32 hdd[13] = { 0, 0, 0, 0, 0, 0, 0, 0, cut, cut, n_hdd, n_hdd, n_hdd };
        ob_put32(f + rg + 22 * 4, t->len);
        ob_put32(f + rg + 23 * 4, sizeof hdd);
        for (gint i = 0; i < 13; i++) {
            guint8 b[4];
            ob_put32(b, hdd[i]);
            g_byte_array_append(t, b, 4);
        }
    }
    OleBuilder* ob = ole_builder_new();
    ole_builder_add(ob, "WordDocument", f, 8 * 512);
    ole_builder_add(ob, "1Table", t->data, t->len);
    g_free(f);
    g_byte_array_free(t, TRUE);
    return ole_builder_finish(ob);
}

/* A style sheet of n styles */
static GByteArray* stsh_new(void) {
    GByteArray* st = g_byte_array_new();
    guint8 stshi[2 + 18] = { 18, 0, 0, 0, 10, 0 };
    g_byte_array_append(st, stshi, sizeof stshi);
    return st;
}

static void stsh_add(GByteArray* st, guint sti, guint stk, guint base, const guint8* para, gsize n_para,
                     const guint8* chr, gsize n_chr) {
    GByteArray* s = g_byte_array_new();
    guint8 head[10] = { 0 };
    ob_put16(head, sti);
    ob_put16(head + 2, stk | (base << 4));
    ob_put16(head + 4, stk == 1 ? 2 : 1);
    g_byte_array_append(s, head, 10);
    guint8 name[6] = { 1, 0, 'S', 0, 0, 0 };
    g_byte_array_append(s, name, 6);
    guint8 cb[2];
    if (stk == 1) {
        ob_put16(cb, (guint)n_para + 2);
        g_byte_array_append(s, cb, 2);
        guint8 istd[2] = { 0, 0 };
        g_byte_array_append(s, istd, 2);
        if (n_para > 0) g_byte_array_append(s, para, (guint)n_para);
        if (s->len % 2) g_byte_array_append(s, istd, 1);
    }
    ob_put16(cb, (guint)n_chr);
    g_byte_array_append(s, cb, 2);
    if (n_chr > 0) g_byte_array_append(s, chr, (guint)n_chr);
    ob_put16(cb, s->len);
    g_byte_array_append(st, cb, 2);
    g_byte_array_append(st, s->data, s->len);
    g_byte_array_free(s, TRUE);
    ob_put16(st->data + 2, st->data[2] + 1); /* cstd */
}

static PreviewDoc* read_spec(const DocSpec* d, gsize max_text, gboolean* encrypted, GError** error) {
    GBytes* file = doc_file(d);
    OleReader* ole = ole_reader_new_from_bytes(file, NULL);
    g_assert_nonnull(ole);
    PreviewDoc* doc = doc_reader_preview(ole, "t.doc", "Word", max_text, FALSE, 1.0, encrypted, error);
    ole_reader_free(ole);
    g_bytes_unref(file);
    return doc;
}

/* First span of a style covering the text "what" (NULL if none) */
static const PreviewSpan* span_on(const PreviewDoc* doc, PreviewStyle style, const gchar* what) {
    const gchar* at = strstr(doc->text->str, what);
    g_assert_nonnull(at);
    gint start = (gint)g_utf8_pointer_to_offset(doc->text->str, at);
    gint end = start + (gint)g_utf8_strlen(what, -1);
    for (guint i = 0; i < doc->spans->len; i++) {
        const PreviewSpan* sp = &g_array_index(doc->spans, PreviewSpan, i);
        if (sp->style == style && sp->start <= start && sp->end >= end) return sp;
    }
    return NULL;
}

static void test_char_flags(void) {
    /* Normal is bold and 12 pt; 0x81 flips it, 0x80 keeps it; hidden text goes */
    GByteArray* st = stsh_new();
    static const guint8 NORMAL[] = { 0x35, 0x08, 1, 0x43, 0x4A, 24, 0 };
    stsh_add(st, 0, 1, 0x0FFF, NULL, 0, NORMAL, sizeof NORMAL);
    static const guint8 FLIP[] = { 0x35, 0x08, 0x81 };
    static const guint8 KEEP[] = { 0x35, 0x08, 0x80, 0x48, 0x2A, 1 };
    static const guint8 HIDE[] = { 0x3C, 0x08, 1 };
    static const guint8 SUB[] = { 0x48, 0x2A, 2, 0x0C, 0x2A, 40, 0x42, 0x2A, 6 };
    static const guint8 RGB[] = { 0x70, 0x68, 1, 2, 3, 0xFF };
    const Run chpx[] = { { 0, 6, 0, FLIP, sizeof FLIP }, { 6, 12, 0, KEEP, sizeof KEEP }, { 12, 18, 0, HIDE, sizeof HIDE },
                         { 18, 24, 0, SUB, sizeof SUB }, { 24, 30, 0, RGB, sizeof RGB } };
    DocSpec d = { "plain bold+ HIDE! lower auto\r", NULL, chpx, 5, NULL, 0, st, 0, 0 };
    GError* error = NULL;
    PreviewDoc* doc = read_spec(&d, 1000, NULL, &error);
    g_assert_no_error(error);
    const gchar* t = doc->text->str;
    g_assert_nonnull(strstr(t, "\n\nplain bold+ lower auto\n"));
    g_assert_null(strstr(t, "HIDE"));
    g_assert_null(span_on(doc, PREVIEW_STYLE_BOLD, "plain"));
    g_assert_nonnull(span_on(doc, PREVIEW_STYLE_BOLD, "bold+"));
    g_assert_nonnull(span_on(doc, PREVIEW_STYLE_SUPERSCRIPT, "bold+"));
    g_assert_nonnull(span_on(doc, PREVIEW_STYLE_SUBSCRIPT, "lower"));
    g_assert_cmpstr(span_on(doc, PREVIEW_STYLE_COLOR, "lower")->arg, ==, "#ff0000");
    /* An ico index past 16 and a colour with 0xFF in its last byte: automatic */
    g_assert_null(span_on(doc, PREVIEW_STYLE_HIGHLIGHT, "lower"));
    g_assert_null(span_on(doc, PREVIEW_STYLE_COLOR, "auto"));
    preview_doc_free(doc);
    g_byte_array_free(st, TRUE);
}

static void test_styles_chain(void) {
    /* Heading 1 without formatting: Word's look (bold, 16 pt); a chain
     * of 20 styles: only the 16 nearest count */
    GByteArray* st = stsh_new();
    stsh_add(st, 0, 1, 0x0FFF, NULL, 0, NULL, 0); /* Normal: 10 pt, no size of its own */
    stsh_add(st, 1, 1, 0, NULL, 0, NULL, 0);
    static const guint8 ITALIC[] = { 0x36, 0x08, 1 };
    for (guint i = 2; i < 22; i++) {
        /* 2 -> 3 -> ... -> 21, and 21 is italic */
        stsh_add(st, 100, 1, i + 1 < 22 ? i + 1 : 0x0FFF, NULL, 0, i == 21 ? ITALIC : NULL, i == 21 ? sizeof ITALIC : 0);
    }
    static const guint8 CENTER[] = { 0x61, 0x24, 1 };
    const Run papx[] = { { 0, 6, 1, CENTER, sizeof CENTER }, { 6, 10, 2, NULL, 0 }, { 10, 15, 6, NULL, 0 } };
    DocSpec d = { "Title\rFar\rNear\r", NULL, NULL, 0, papx, 3, st, 0, 0 };
    PreviewDoc* doc = read_spec(&d, 1000, NULL, NULL);
    g_assert_nonnull(doc);
    g_assert_nonnull(span_on(doc, PREVIEW_STYLE_BOLD, "Title"));
    g_assert_cmpstr(span_on(doc, PREVIEW_STYLE_SCALE, "Title")->arg, ==, "1.600");
    g_assert_nonnull(span_on(doc, PREVIEW_STYLE_OUTLINE1, "Title"));
    PreviewParagraph layout;
    g_assert_true(preview_paragraph_parse(span_on(doc, PREVIEW_STYLE_PARAGRAPH, "Title")->arg, &layout));
    g_assert_cmpint(layout.align, ==, PREVIEW_ALIGN_CENTER);
    g_assert_null(span_on(doc, PREVIEW_STYLE_ITALIC, "Far"));
    g_assert_nonnull(span_on(doc, PREVIEW_STYLE_ITALIC, "Near"));
    preview_doc_free(doc);
    g_byte_array_free(st, TRUE);
}

static void test_lists_fields_tables(void) {
    /* A list item past level 8, a nested field, an unclosed one, a table of two cells and a row mark */
    static const guint8 LIST[] = { 0x0B, 0x46, 1, 0, 0x0A, 0x26, 11 };
    static const guint8 CELL[] = { 0x16, 0x24, 1 };
    static const guint8 ROW[] = { 0x16, 0x24, 1, 0x17, 0x24, 1 };
    static const gchar TEXT[] = "Item\r"
                                "\x13 HYPERLINK \"u\" \x14go \x13PAGE\x14" "3\x15!\x15 after\r"
                                "A\x07" "B\x07" "\x07"
                                "Out\x0bline\x1e" "x\x1f" "y\x01\r";
    guint32 a = (guint32)(strchr(TEXT, '\r') - TEXT) + 1;
    guint32 b = (guint32)(strchr(TEXT + a, '\r') - TEXT) + 1;
    guint32 c = b + 4, e = c + 1; /* "A\aB\a", then the row mark */
    const Run papx[] = { { 0, a, 0, LIST, sizeof LIST }, { a, b, 0, NULL, 0 }, { b, c, 0, CELL, sizeof CELL },
                         { c, e, 0, ROW, sizeof ROW }, { e, e + 14, 0, NULL, 0 } };
    DocSpec d = { TEXT, NULL, NULL, 0, papx, 5, NULL, 0, 0 };
    PreviewDoc* doc = read_spec(&d, 1000, NULL, NULL);
    g_assert_nonnull(doc);
    const gchar* t = doc->text->str;
    g_assert_nonnull(strstr(t, "•"));
    g_assert_nonnull(strstr(t, "Item"));
    g_assert_nonnull(strstr(t, "go 3! after"));
    g_assert_nonnull(span_on(doc, PREVIEW_STYLE_LINK, "go 3!"));
    g_assert_null(span_on(doc, PREVIEW_STYLE_LINK, " after"));
    g_assert_null(strstr(t, "PAGE"));
    g_assert_nonnull(strstr(t, "Out\xe2\x80\xa8line-xy\n")); /* line break, non-breaking hyphen; the rest dropped */
    PreviewParagraph layout;
    g_assert_true(preview_paragraph_parse(span_on(doc, PREVIEW_STYLE_PARAGRAPH, "Item")->arg, &layout));
    g_assert_cmpint(layout.left, ==, 9 * 18 * 4 / 3); /* points to pixels */
    g_assert_cmpint(layout.indent, ==, -18 * 4 / 3);
    g_assert_nonnull(strstr(t, "A"));
    g_assert_nonnull(strstr(t, "B"));
    preview_doc_free(doc);
}

static void test_truncated_and_stories(void) {
    GString* s = g_string_new(NULL);
    for (gint i = 0; i < 50; i++) g_string_append_printf(s, "Paragraph %d\r", i);
    DocSpec d = { s->str, "Head\rFoot\r\r", NULL, 0, NULL, 0, NULL, 0, 0 };
    PreviewDoc* doc = read_spec(&d, 60, NULL, NULL);
    const gchar* t = doc->text->str;
    g_assert_nonnull(strstr(t, "Paragraph 3\n"));
    g_assert_null(strstr(t, "Paragraph 30"));
    g_assert_nonnull(strstr(t, "The document continues"));
    g_assert_nonnull(span_on(doc, PREVIEW_STYLE_DIM, "Head"));
    g_assert_nonnull(span_on(doc, PREVIEW_STYLE_DIM, "Foot"));
    preview_doc_free(doc);
    g_string_free(s, TRUE);
}

static void test_errors(void) {
    gboolean enc = TRUE;
    GError* error = NULL;
    DocSpec d = { "secret\r", NULL, NULL, 0, NULL, 0, NULL, 0x0100, 0 };
    g_assert_null(read_spec(&d, 100, &enc, &error));
    g_assert_true(enc);
    g_assert_error(error, G_IO_ERROR, G_IO_ERROR_PERMISSION_DENIED);
    g_clear_error(&error);

    /* Word 6: the text from fcMin to fcMac */
    DocSpec w6 = { "Old\x96text\r", NULL, NULL, 0, NULL, 0, NULL, 0, 0x65 };
    PreviewDoc* doc = read_spec(&w6, 100, &enc, &error);
    g_assert_no_error(error);
    g_assert_false(enc);
    g_assert_nonnull(strstr(doc->text->str, "Old\xe2\x80\x93text\n"));
    preview_doc_free(doc);

    /* Not Word, truncated, no stream */
    static const struct {
        guint8 byte0;
        gsize len;
        gint code;
        const gchar* message;
    } BAD[] = {
        { 0x00, 4096, G_IO_ERROR_INVALID_DATA, "not a Word document" },
        { 0xEC, 16, G_IO_ERROR_INVALID_DATA, "the document header is truncated" },
        { 0xEC, 40, G_IO_ERROR_INVALID_DATA, "the text of the document cannot be found" },
    };
    for (gsize i = 0; i < G_N_ELEMENTS(BAD); i++) {
        guint8 w[4096] = { 0 };
        w[0] = BAD[i].byte0;
        w[1] = 0xA5;
        ob_put16(w + 2, 0xC1);
        OleBuilder* ob = ole_builder_new();
        ole_builder_add(ob, "WordDocument", w, BAD[i].len);
        GBytes* file = ole_builder_finish(ob);
        OleReader* ole = ole_reader_new_from_bytes(file, NULL);
        g_assert_null(doc_reader_preview(ole, "t", "s", 100, FALSE, 1, NULL, &error));
        g_assert_error(error, G_IO_ERROR, BAD[i].code);
        g_assert_cmpstr(error->message, ==, BAD[i].message);
        g_clear_error(&error);
        ole_reader_free(ole);
        g_bytes_unref(file);
    }
    /* A header without its fibRgFcLcb */
    guint8 w[4096] = { 0 };
    ob_put16(w, 0xA5EC);
    ob_put16(w + 2, 0xC1);
    ob_put16(w + 32, 14);
    OleBuilder* ob = ole_builder_new();
    ole_builder_add(ob, "WordDocument", w, sizeof w);
    GBytes* file = ole_builder_finish(ob);
    OleReader* ole = ole_reader_new_from_bytes(file, NULL);
    g_assert_null(doc_reader_preview(ole, "t", "s", 100, FALSE, 1, NULL, &error));
    g_assert_cmpstr(error->message, ==, "the document header is damaged");
    g_clear_error(&error);
    /* No table stream */
    ob_put16(w + 62, 22);
    ob_put16(w + 64 + 88, 93);
    ole_reader_free(ole);
    g_bytes_unref(file);
    ob = ole_builder_new();
    ole_builder_add(ob, "WordDocument", w, sizeof w);
    file = ole_builder_finish(ob);
    ole = ole_reader_new_from_bytes(file, NULL);
    g_assert_null(doc_reader_preview(ole, "t", "s", 100, FALSE, 1, NULL, &error));
    g_assert_error(error, G_IO_ERROR, G_IO_ERROR_NOT_FOUND);
    g_clear_error(&error);
    ole_reader_free(ole);
    g_bytes_unref(file);
    /* A piece table that is not one */
    ob = ole_builder_new();
    ole_builder_add(ob, "WordDocument", w, sizeof w);
    ole_builder_add(ob, "0Table", "\x03\x00\x00\x00\x00", 5);
    file = ole_builder_finish(ob);
    ole = ole_reader_new_from_bytes(file, NULL);
    g_assert_null(doc_reader_preview(ole, "t", "s", 100, FALSE, 1, NULL, &error));
    g_assert_cmpstr(error->message, ==, "damaged piece table");
    g_clear_error(&error);
    ole_reader_free(ole);
    g_bytes_unref(file);
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/doc_reader/char_flags", test_char_flags);
    g_test_add_func("/doc_reader/styles_chain", test_styles_chain);
    g_test_add_func("/doc_reader/lists_fields_tables", test_lists_fields_tables);
    g_test_add_func("/doc_reader/truncated_and_stories", test_truncated_and_stories);
    g_test_add_func("/doc_reader/errors", test_errors);
    return g_test_run();
}
