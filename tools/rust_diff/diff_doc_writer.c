/* Differential test: old C doc_writer (c_*, git show <port>~1) vs the Rust port.
 * usage: run <iterations> <seed>. The same random writer calls (text runs
 * with random formatting, control characters, invalid UTF-8 and capitals;
 * pictures; paragraphs with labels and layouts; page breaks; tables with
 * nested tables, spans, header rows and wrapped wide text) go to a C and a
 * Rust writer; then the models, their lengths, contents and text views are
 * compared, and each model is also drawn by the other side. Plus
 * doc_writer_page() and doc_page_setup_fix() on random values. */
#include "office/doc_writer.h"

#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

void c_doc_run_init(DocRun* run);
void c_doc_para_init(DocPara* para);
void c_doc_model_free(DocModel* model);
gboolean c_doc_model_has_content(const DocModel* model);
void c_doc_page_setup_init(DocPageSetup* setup);
void c_doc_page_setup_fix(DocPageSetup* setup);
DocWriter* c_doc_writer_new(const gchar* default_font, gdouble default_size);
void c_doc_writer_free(DocWriter* w);
void c_doc_writer_text(DocWriter* w, const gchar* text, gssize len, const DocRun* run);
void c_doc_writer_image(DocWriter* w, GBytes* data, gdouble width_pt, const gchar* name);
void c_doc_writer_end_paragraph(DocWriter* w, const DocPara* para, const gchar* label, const DocRun* label_run);
void c_doc_writer_page_break(DocWriter* w);
void c_doc_writer_table_start(DocWriter* w);
void c_doc_writer_row_start(DocWriter* w, gboolean header);
void c_doc_writer_cell_start(DocWriter* w, guint span);
void c_doc_writer_cell_end(DocWriter* w);
void c_doc_writer_row_end(DocWriter* w);
void c_doc_writer_table_end(DocWriter* w);
gsize c_doc_writer_length(const DocWriter* w);
PreviewDoc* c_doc_writer_finish(DocWriter* w);
DocModel* c_doc_writer_finish_model(DocWriter* w);
PreviewDoc* c_doc_model_preview(const DocModel* model);
PreviewDoc* c_doc_writer_page(const gchar* title, const gchar* subtitle, const PreviewDoc* header,
                              const PreviewDoc* body, const PreviewDoc* footer, const gchar* note);

static GRand* rnd;
static gint R(gint n) { return g_rand_int_range(rnd, 0, n); }
static gint failures;
static glong compared, tables;

static void same(const gchar* what, gchar* c, gchar* r) {
    compared++;
    if (g_strcmp0(c, r) != 0 && failures++ < 5) {
        gsize i = 0;
        while (c && r && c[i] != '\0' && c[i] == r[i]) i++;
        gsize from = i > 200 ? i - 200 : 0;
        printf("DIFF %s at %zu\n  C:    %.700s\n  Rust: %.700s\n", what, i, c ? c + from : "(null)", r ? r + from : "(null)");
    }
    g_free(c);
    g_free(r);
}

static gchar* doc_dump(PreviewDoc* doc) {
    GString* s = g_string_new(doc->text->str);
    if (strstr(doc->text->str, "\xe2\x94\x8c") != NULL) tables++;
    g_string_append_printf(s, "\n#%d", doc->n_chars);
    for (guint i = 0; i < doc->spans->len; i++) {
        const PreviewSpan* sp = &g_array_index(doc->spans, PreviewSpan, i);
        g_string_append_printf(s, "\n[%d,%d) %d %s", sp->start, sp->end, sp->style, sp->arg ? sp->arg : "-");
    }
    for (guint i = 0; i < doc->images->len; i++) {
        const PreviewImage* im = &g_array_index(doc->images, PreviewImage, i);
        g_string_append_printf(s, "\nimg %d %d %zu", im->offset, im->max_width,
                               im->data ? g_bytes_get_size(im->data) : (gsize)0);
    }
    preview_doc_free(doc);
    return g_string_free(s, FALSE);
}

static void dump_para(GString* s, const DocParagraph* p) {
    const DocPara* l = &p->layout;
    g_string_append_printf(s, "  P %d %g %g %g %g %g %d\n", l->align, l->left, l->right, l->first, l->before, l->after,
                           l->outline);
    for (guint i = 0; i < p->segs->len; i++) {
        const DocSeg* g = g_ptr_array_index(p->segs, i);
        const DocRun* r = &g->run;
        g_string_append_printf(s, "    %s|%s %g %d%d%d%d%d%d %d %x %x|%s %g %zu\n", g->text ? g->text : "(pic)",
                               r->font ? r->font : "-", r->size, r->bold, r->italic, r->underline, r->strike, r->caps,
                               r->link, r->vert, r->color, r->highlight, g->image_name ? g->image_name : "-",
                               g->image_width, g->image ? g_bytes_get_size(g->image) : (gsize)0);
    }
}

static gchar* model_dump(const DocModel* m) {
    GString* s = g_string_new(NULL);
    g_string_append_printf(s, "%s %g\n", m->default_font ? m->default_font : "-", m->default_size);
    for (guint i = 0; i < m->blocks->len; i++) {
        const DocBlock* b = g_ptr_array_index(m->blocks, i);
        g_string_append_printf(s, "B%d %d %d\n", b->kind, b->para != NULL, b->table != NULL);
        if (b->para) dump_para(s, b->para);
        for (guint r = 0; b->table && r < b->table->rows->len; r++) {
            const DocRow* row = g_ptr_array_index(b->table->rows, r);
            g_string_append_printf(s, " R%d\n", row->header);
            for (guint c = 0; c < row->cells->len; c++) {
                const DocCell* cell = g_ptr_array_index(row->cells, c);
                g_string_append_printf(s, " C%u\n", cell->span);
                for (guint k = 0; k < cell->paras->len; k++) dump_para(s, g_ptr_array_index(cell->paras, k));
            }
        }
    }
    return g_string_free(s, FALSE);
}

static GBytes* picture;
static const gchar* FONTS[] = { NULL, "Liberation Serif", "DejaVu Sans", "" };
static const gchar* TEXTS[] = { "Hello", " world", "été à l'ouest", "\tTab", "a\x01" "b", "\xff\xfe bad", "straße",
                                "ǆ ﬁ", "日本語のテキスト", "   ", "e\xcc\x81", "word another word longer still",
                                "averyveryverylongwordwithoutanyspaceatallthatmustbebroken", "\xe2\x80\x82gap", "x\n" "y",
                                "", "\xef\xbc\xa1\xe3\x80\x80wide" };

static void random_run(DocRun* r) {
    doc_run_init(r);
    if (R(3)) return;
    r->font = FONTS[R(4)];
    r->size = (gdouble[]){ 0, 11, 24, 6, 100, -3, 11.05 }[R(7)];
    r->bold = R(2);
    r->italic = R(3) == 0;
    r->underline = R(4) == 0;
    r->strike = R(6) == 0;
    r->caps = R(5) == 0;
    r->link = R(5) == 0;
    r->vert = R(5) - 2 > 0 ? 1 : (R(5) == 0 ? -1 : 0);
    r->color = R(2) ? DOC_COLOR_NONE : (guint32)R(0x1000000);
    r->highlight = R(3) ? DOC_COLOR_NONE : 0xFFFF00;
}

static void random_para(DocPara* p) {
    doc_para_init(p);
    if (R(2)) return;
    static const gdouble V[] = { 0, 12, 36, -18, 400, -1000, 1e9, 0.3, -0.3, INFINITY };
    p->align = R(4);
    p->left = V[R(10)];
    p->right = V[R(10)];
    p->first = V[R(10)];
    p->before = V[R(10)];
    p->after = V[R(10)];
    p->outline = R(12) - 1;
}

/* One random writer call on both */
static void step(DocWriter* c, DocWriter* r) {
    switch (R(14)) {
    case 0: case 1: case 2: case 3: {
        DocRun run;
        random_run(&run);
        const gchar* t = TEXTS[R(G_N_ELEMENTS(TEXTS))];
        gssize len = R(4) ? -1 : (gssize)R((gint)strlen(t) + 1);
        c_doc_writer_text(c, t, len, &run);
        doc_writer_text(r, t, len, &run);
        if (R(20) == 0) {
            c_doc_writer_text(c, NULL, -1, &run);
            doc_writer_text(r, NULL, -1, &run);
        }
        break;
    }
    case 4: {
        gdouble wd = (gdouble[]){ 0, 100, -5, 5000 }[R(4)];
        GBytes* data = R(2) ? picture : NULL;
        const gchar* name = (const gchar*[]){ NULL, "chart.emf", "été.wmf" }[R(3)];
        c_doc_writer_image(c, data, wd, name);
        doc_writer_image(r, data, wd, name);
        break;
    }
    case 5: case 6: case 7: {
        DocPara para;
        random_para(&para);
        DocRun lr;
        random_run(&lr);
        const gchar* label = (const gchar*[]){ NULL, "", "•", "2.", "iv)", "A." }[R(6)];
        gboolean has_para = R(4) != 0, has_lr = R(2);
        c_doc_writer_end_paragraph(c, has_para ? &para : NULL, label, has_lr ? &lr : NULL);
        doc_writer_end_paragraph(r, has_para ? &para : NULL, label, has_lr ? &lr : NULL);
        break;
    }
    case 8: c_doc_writer_page_break(c); doc_writer_page_break(r); break;
    case 9: c_doc_writer_table_start(c); doc_writer_table_start(r); break;
    case 10: { gboolean h = R(3) == 0; c_doc_writer_row_start(c, h); doc_writer_row_start(r, h); break; }
    case 11: { guint span = (guint[]){ 1, 1, 1, 2, 3, 0, 40 }[R(7)]; c_doc_writer_cell_start(c, span); doc_writer_cell_start(r, span); break; }
    case 12: switch (R(3)) {
        case 0: c_doc_writer_cell_end(c); doc_writer_cell_end(r); break;
        case 1: c_doc_writer_row_end(c); doc_writer_row_end(r); break;
        default: c_doc_writer_table_end(c); doc_writer_table_end(r); break;
        }
        break;
    default: {
        DocRun run;
        random_run(&run);
        c_doc_writer_text(c, "cell text", -1, &run);
        doc_writer_text(r, "cell text", -1, &run);
        break;
    }
    }
    same("length", g_strdup_printf("%zu", c_doc_writer_length(c)), g_strdup_printf("%zu", doc_writer_length(r)));
}

static PreviewDoc* small_doc(gint kind) {
    if (kind == 0) return NULL;
    PreviewDoc* d = preview_doc_new();
    preview_doc_append(d, PREVIEW_STYLE_BOLD, kind == 1 ? " \n\t" : "Header text");
    return d;
}

static void pages(void) {
    gint hk = R(3), bk = R(3), fk = R(3);
    const gchar* note = R(2) ? NULL : "Truncated";
    PreviewDoc *h = small_doc(hk), *b = small_doc(bk), *f = small_doc(fk);
    const gchar* sub = R(2) ? "sub" : NULL;
    same("page", doc_dump(c_doc_writer_page("Title", sub, h, b, f, note)), doc_dump(doc_writer_page("Title", sub, h, b, f, note)));
    if (h) preview_doc_free(h);
    if (b) preview_doc_free(b);
    if (f) preview_doc_free(f);
}

static void page_setups(void) {
    static const gdouble V[] = { 0, 10, 36, 72, 100, 595.3, 841.9, 2000, 5000, -1, NAN, INFINITY };
    DocPageSetup a;
    if (R(4) == 0) c_doc_page_setup_init(&a);
    else {
        gdouble* f = &a.width;
        for (gint i = 0; i < 8; i++) f[i] = V[R(G_N_ELEMENTS(V))];
    }
    DocPageSetup b = a, init;
    c_doc_page_setup_fix(&a);
    doc_page_setup_fix(&b);
    doc_page_setup_init(&init);
    same("setup", g_strdup_printf("%g %g %g %g %g %g %g %g", a.width, a.height, a.top, a.bottom, a.left, a.right, a.header, a.footer),
         g_strdup_printf("%g %g %g %g %g %g %g %g", b.width, b.height, b.top, b.bottom, b.left, b.right, b.header, b.footer));
    c_doc_page_setup_init(&a);
    same("setup init", g_strdup_printf("%g %g %g %g", a.width, a.height, a.top, a.header),
         g_strdup_printf("%g %g %g %g", init.width, init.height, init.top, init.header));
    DocRun rc, rr;
    DocPara pc, pr;
    memset(&rc, 7, sizeof rc);
    memset(&rr, 7, sizeof rr);
    memset(&pc, 7, sizeof pc);
    memset(&pr, 7, sizeof pr);
    c_doc_run_init(&rc);
    doc_run_init(&rr);
    c_doc_para_init(&pc);
    doc_para_init(&pr);
    same("init", g_strdup_printf("%d %d", memcmp(&rc, &rr, sizeof rc), memcmp(&pc, &pr, sizeof pc)), g_strdup("0 0"));
}

int main(int argc, char** argv) {
    gint iters = argc > 1 ? atoi(argv[1]) : 2000;
    rnd = g_rand_new_with_seed(argc > 2 ? atoi(argv[2]) : 1);
    picture = g_bytes_new_static("\x89PNG not really", 15);
    glong blocks = 0;
    for (gint it = 0; it < iters; it++) {
        const gchar* font = FONTS[R(4)];
        gdouble size = (gdouble[]){ 0, 11, 12, -1, 10.5 }[R(5)];
        DocWriter* c = c_doc_writer_new(font, size);
        DocWriter* r = doc_writer_new(font, size);
        for (gint n = R(80); n > 0; n--) step(c, r);
        gint finish = R(4);
        if (finish == 0) {
            same("finish", doc_dump(c_doc_writer_finish(c)), doc_dump(doc_writer_finish(r)));
        } else if (finish == 1) {
            c_doc_writer_free(c);
            doc_writer_free(r);
        } else {
            DocModel* mc = c_doc_writer_finish_model(c);
            DocModel* mr = doc_writer_finish_model(r);
            blocks += mc->blocks->len;
            same("model", model_dump(mc), model_dump(mr));
            same("has content", g_strdup_printf("%d", c_doc_model_has_content(mc)), g_strdup_printf("%d", doc_model_has_content(mr)));
            same("preview", doc_dump(c_doc_model_preview(mc)), doc_dump(doc_model_preview(mr)));
            /* Each side draws the other's model */
            same("cross", doc_dump(c_doc_model_preview(mr)), doc_dump(doc_model_preview(mc)));
            c_doc_model_free(mr);
            doc_model_free(mc);
        }
        if (it % 5 == 0) {
            pages();
            page_setups();
        }
    }
    same("null model", g_strdup_printf("%d", c_doc_model_has_content(NULL)), g_strdup_printf("%d", doc_model_has_content(NULL)));
    printf("%d writers, %ld blocks, %ld text views with tables, %ld comparisons, %d differences\n", iters, blocks, tables,
           compared, failures);
    return failures != 0;
}
