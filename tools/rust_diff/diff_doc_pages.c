/* Differential test of doc_pages (tools/rust_difftest.sh src/office/doc_pages.c):
 * the old C (c_doc_pages_*) and the Rust (doc_pages_*) on the same random
 * documents built with doc_writer: a default font (none, empty, DejaVu
 * Serif / Sans, a missing one) and size (0, 8.5, 11, 30); 0 to 12 blocks:
 * paragraphs of 0 to 5 runs (font none, empty or named, size 0 or 5 to
 * 40, bold, italic, underline, strike, link, superscript and subscript,
 * colour and highlight or none; text with words, tabs, long words, UTF-8,
 * empty), pictures (PNG of 1x1 to 300x200 with or without alpha at their
 * own width or a given one, broken data, none at all: the name shown),
 * paragraph layouts (alignments, indents left, right and first line,
 * negative ones, spacing before and after), page breaks (first too),
 * tables of 1 to 4 rows of 0 to 5 cells spanning 0 to 3 columns with 0 to
 * 2 paragraphs each (pictures at most 3 times taller than wide: see
 * random_png()); headers and footers none, empty or with paragraphs
 * and tables; page setups from doc_page_setup_init() with random sizes
 * (zero, negative, tiny, huge), margins (wider than the page) and
 * header / footer distances; zoom 0, 0.3, 1, 1.7, 3, 5; titles, subtitles
 * and notes NULL, empty or set. Compared: doc_pages_count(), and the whole
 * PreviewDoc of doc_pages_preview() and doc_pages_or_text() (pages and
 * text): text, characters, spans, the flags, the image zoom, every image
 * (offset, sizes, stride, its pixels' MD5).
 *
 * usage: run <rounds> <seed> (SHOW=1: print each round's document) */
#include "office/doc_pages.h"

#include <gdk-pixbuf/gdk-pixbuf.h>
#include <string.h>

guint c_doc_pages_count(const DocPageSetup* setup, const DocModel* header, const DocModel* body,
                        const DocModel* footer);
PreviewDoc* c_doc_pages_preview(const gchar* title, const gchar* subtitle, const DocPageSetup* setup,
                                const DocModel* header, const DocModel* body, const DocModel* footer,
                                const gchar* note, gdouble zoom);
PreviewDoc* c_doc_pages_or_text(gboolean pages, const gchar* title, const gchar* subtitle, const DocPageSetup* setup,
                                const DocModel* header, const DocModel* body, const DocModel* footer,
                                const gchar* note, gdouble zoom);

static GRand* rnd;
static guint64 checks, differences;

static gint pick(gint n) {
    return g_rand_int_range(rnd, 0, n);
}

static gdouble pickd(gdouble lo, gdouble hi) {
    return g_rand_double_range(rnd, lo, hi);
}

static void same(const gchar* what, guint round, const gchar* c, const gchar* r) {
    checks++;
    if (g_strcmp0(c, r) != 0) {
        differences++;
        if (differences < 6) {
            /* From a little before the first difference */
            gsize i = 0;
            while (c[i] != '\0' && c[i] == r[i]) i++;
            gsize from = i > 80 ? i - 80 : 0;
            g_print("DIFF %s round %u at %zu\n  C:    %.600s\n  Rust: %.600s\n", what, round, i, c + from, r + from);
        }
    }
}

static const gchar* fonts[] = { NULL, "", "DejaVu Serif", "DejaVu Sans", "No Such Font", "DejaVu Sans Mono" };

static GBytes* random_png(void) {
    /* At most 3 times taller than wide: a thin picture drawn wide made the
     * C write to NULL (a surface over cairo's limits); the Rust shows its
     * name (tests/test_doc_pages.c) */
    gint w = 1 + pick(300), h = 1 + pick(MIN(200, 3 * w));
    gboolean alpha = pick(2);
    GdkPixbuf* pix = gdk_pixbuf_new(GDK_COLORSPACE_RGB, alpha, 8, w, h);
    guint8* p = gdk_pixbuf_get_pixels(pix);
    gint stride = gdk_pixbuf_get_rowstride(pix), n = gdk_pixbuf_get_n_channels(pix);
    guint8 base[4] = { (guint8)pick(256), (guint8)pick(256), (guint8)pick(256), (guint8)pick(256) };
    for (gint y = 0; y < h; y++) {
        for (gint x = 0; x < w; x++) {
            for (gint c = 0; c < n; c++) p[y * stride + x * n + c] = (guint8)(base[c] + x * (c + 1) + y * 3);
        }
    }
    gchar* buf = NULL;
    gsize len = 0;
    gdk_pixbuf_save_to_buffer(pix, &buf, &len, "png", NULL, NULL);
    g_object_unref(pix);
    return g_bytes_new_take(buf, len);
}

static void random_text(GString* s) {
    static const gchar* words[] = { "Lorem", "ipsum", "dolor", "sit", "amet,", "élan", "naïve", "\t", "tab\tstop",
                                    "Supercalifragilisticexpialidocious", "x", "—", "日本語", "1.5", "(paren)", " ",
                                    "wordwordwordwordwordwordwordwordwordwordwordwordwordwordwordword" };
    for (gint i = pick(4) == 0 ? 0 : pick(40) + 1; i > 0; i--) {
        if (s->len > 0) g_string_append_c(s, ' ');
        g_string_append(s, words[pick(G_N_ELEMENTS(words))]);
    }
}

static void random_run(DocRun* r) {
    doc_run_init(r);
    if (pick(3) == 0) r->font = fonts[pick(G_N_ELEMENTS(fonts))];
    if (pick(3) == 0) r->size = pick(4) == 0 ? 0 : pickd(5, 40);
    r->bold = pick(4) == 0;
    r->italic = pick(4) == 0;
    r->underline = pick(6) == 0;
    r->strike = pick(8) == 0;
    r->link = pick(8) == 0;
    r->vert = pick(8) == 0 ? (pick(2) ? 1 : -1) : 0;
    if (pick(4) == 0) r->color = (guint32)g_rand_int(rnd) & 0xFFFFFF;
    if (pick(6) == 0) r->highlight = (guint32)g_rand_int(rnd) & 0xFFFFFF;
}

static void random_paragraph(DocWriter* w) {
    for (gint k = pick(6); k > 0; k--) {
        if (pick(8) == 0) {
            static const gchar* names[] = { NULL, "", "photo.png", "a [b]" };
            GBytes* img = pick(4) == 0 ? (pick(2) ? g_bytes_new_static("not a picture", 13) : NULL) : random_png();
            doc_writer_image(w, img, pick(2) ? 0 : pickd(-10, 600), names[pick(G_N_ELEMENTS(names))]);
            if (img != NULL) g_bytes_unref(img);
            continue;
        }
        DocRun r;
        random_run(&r);
        GString* s = g_string_new(NULL);
        random_text(s);
        doc_writer_text(w, s->str, -1, &r);
        g_string_free(s, TRUE);
    }
    DocPara p;
    doc_para_init(&p);
    p.align = pick(4);
    if (pick(3) == 0) {
        p.left = pickd(-50, 200);
        p.right = pickd(-50, 200);
        p.first = pickd(-100, 100);
    }
    if (pick(3) == 0) {
        p.before = pickd(-10, 40);
        p.after = pickd(-10, 40);
    }
    doc_writer_end_paragraph(w, pick(4) == 0 ? &p : (pick(2) ? NULL : &p), NULL, NULL);
}

static void random_table(DocWriter* w) {
    doc_writer_table_start(w);
    for (gint r = pick(4) + 1; r > 0; r--) {
        doc_writer_row_start(w, pick(3) == 0);
        for (gint c = pick(6); c > 0; c--) {
            doc_writer_cell_start(w, (guint)pick(4));
            for (gint p = pick(3); p > 0; p--) random_paragraph(w);
            doc_writer_cell_end(w);
        }
        doc_writer_row_end(w);
    }
    doc_writer_table_end(w);
}

static DocModel* random_model(gint max_blocks) {
    DocWriter* w = doc_writer_new(fonts[pick(G_N_ELEMENTS(fonts))], (gdouble[]){ 0, 8.5, 11, 11, 30 }[pick(5)]);
    for (gint b = pick(max_blocks + 1); b > 0; b--) {
        gint k = pick(10);
        if (k < 6) random_paragraph(w);
        else if (k < 8) random_table(w);
        else doc_writer_page_break(w);
    }
    return doc_writer_finish_model(w);
}

static gchar* doc_text(PreviewDoc* doc) {
    GString* s = g_string_new(NULL);
    gchar* text = g_strescape(doc->text->str, NULL);
    g_string_append_printf(s, "text[%s] n %d spans", text, doc->n_chars);
    g_free(text);
    for (guint i = 0; i < doc->spans->len; i++) {
        const PreviewSpan* sp = &g_array_index(doc->spans, PreviewSpan, i);
        g_string_append_printf(s, " %d-%d:%d:%s", sp->start, sp->end, sp->style, sp->arg != NULL ? sp->arg : "-");
    }
    g_string_append_printf(s, "\npaged %d zoom %g fmt %d mono %d wrap %d parts %u/%u\n", doc->paged, doc->image_zoom,
                           doc->format, doc->monospace, doc->wrap, doc->parts_drawn, doc->parts);
    for (guint i = 0; i < doc->images->len; i++) {
        const PreviewImage* img = &g_array_index(doc->images, PreviewImage, i);
        gsize n = 0;
        const guchar* d = img->data != NULL ? g_bytes_get_data(img->data, &n) : NULL;
        gchar* sum = d != NULL ? g_compute_checksum_for_data(G_CHECKSUM_MD5, d, n) : g_strdup("-");
        g_string_append_printf(s, "img %d %dx%d stride %d max %d %zu %s\n", img->offset, img->width, img->height,
                               img->stride, img->max_width, n, sum);
        g_free(sum);
    }
    return g_string_free(s, FALSE);
}

static void compare_docs(const gchar* what, guint round, PreviewDoc* a, PreviewDoc* b) {
    gchar* ta = doc_text(a);
    gchar* tb = doc_text(b);
    if (g_getenv("SHOW") != NULL) g_print("---- round %u %s\n%.400s\n", round, what, tb);
    same(what, round, ta, tb);
    g_free(ta);
    g_free(tb);
    preview_doc_free(a);
    preview_doc_free(b);
}

static void test_one(guint round) {
    DocPageSetup setup;
    doc_page_setup_init(&setup);
    if (pick(3) == 0) {
        setup.width = pick(5) == 0 ? (pick(2) ? 0 : -50) : pickd(30, 1200);
        setup.height = pick(5) == 0 ? (pick(2) ? 0 : 20) : pickd(30, 1600);
    }
    if (pick(3) == 0) {
        setup.top = pickd(-20, 500);
        setup.bottom = pickd(-20, 500);
        setup.left = pickd(-20, 400);
        setup.right = pickd(-20, 400);
    }
    if (pick(3) == 0) {
        setup.header = pickd(-10, 200);
        setup.footer = pickd(-10, 200);
    }
    DocModel* body = random_model(12);
    DocModel* header = pick(3) == 0 ? NULL : random_model(pick(3) == 0 ? 0 : 3);
    DocModel* footer = pick(3) == 0 ? NULL : random_model(pick(3) == 0 ? 0 : 3);
    static const gdouble zooms[] = { 0, 0.3, 1, 1, 1, 1.7, 3, 5, -1 };
    gdouble zoom = zooms[pick(G_N_ELEMENTS(zooms))];
    static const gchar* titles[] = { NULL, "", "Report", "Tëst \"x\"" };
    const gchar* title = titles[pick(G_N_ELEMENTS(titles))];
    const gchar* subtitle = titles[pick(G_N_ELEMENTS(titles))];
    const gchar* note = pick(3) == 0 ? "A note." : pick(4) == 0 ? "" : NULL;

    gchar* ca = g_strdup_printf("%u", c_doc_pages_count(&setup, header, body, footer));
    gchar* cb = g_strdup_printf("%u", doc_pages_count(&setup, header, body, footer));
    same("count", round, ca, cb);
    g_free(ca);
    g_free(cb);
    if (pick(2) == 0) {
        compare_docs("preview", round, c_doc_pages_preview(title, subtitle, &setup, header, body, footer, note, zoom),
                     doc_pages_preview(title, subtitle, &setup, header, body, footer, note, zoom));
    } else {
        gboolean pages = pick(3) > 0;
        compare_docs("or_text", round, c_doc_pages_or_text(pages, title, subtitle, &setup, header, body, footer, note, zoom),
                     doc_pages_or_text(pages, title, subtitle, &setup, header, body, footer, note, zoom));
    }
    doc_model_free(body);
    if (header != NULL) doc_model_free(header);
    if (footer != NULL) doc_model_free(footer);
}

int main(int argc, char** argv) {
    if (argc < 3) {
        g_printerr("usage: run <rounds> <seed>\n");
        return 2;
    }
    guint rounds = (guint)atoi(argv[1]);
    rnd = g_rand_new_with_seed((guint32)atoi(argv[2]));
    for (guint round = 0; round < rounds; round++) test_one(round);
    g_print("%u rounds, %" G_GUINT64_FORMAT " checks, %" G_GUINT64_FORMAT " differences\n", rounds, checks, differences);
    g_rand_free(rnd);
    return differences == 0 ? 0 : 1;
}
