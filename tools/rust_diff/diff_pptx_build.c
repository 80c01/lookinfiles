/* Differential test of pptx_build (tools/rust_difftest.sh src/office/pptx_build.c):
 * the old C (c_*) and the Rust build slides from the same shape trees.
 *
 * Random trees (built here as pptx_shapes.c builds them): themes with
 * random colours and fonts (or none), slides, layouts and masters with
 * 0 to 6 shapes: placeholders of every type (title, ctrTitle, body,
 * subTitle, obj, dt, pic, none given), indices matching or not, positioned
 * or not, fills and outlines set on the shape, its layout or master
 * placeholder or only from the style, gradients, pictures, custom paths,
 * body properties set or not, list styles on every level, paragraphs on
 * levels 0 to 8 with runs (line breaks, empty text, blanks) and every
 * property flag, bullets (automatic numbers of every scheme past 26 and
 * 20 in lists of 30, symbols in Wingdings and Symbol, none), negative and positive
 * spacing; tables (column widths given, zero or missing, rows longer than
 * the grid, header and banded rows, cell fills, over 4096 cells); chart
 * labels; master text styles; colour maps; backgrounds on the slide,
 * layout or master; show_master_sp on and off; no layout or master.
 * The trees of the fixtures deck.pptx and roadmap.pptx (read with
 * pptx_tree_read()), every slide with every layout and master, too.
 * Compared: the whole Slide (every field of every shape, paragraph, run,
 * table and cell, with a SHA-1 of pictures) and pptx_tree_notes().
 *
 * usage: run <rounds> <seed> [.pptx files...] */
#include "office/pptx_shapes.h"
#include "office/pptx_shapes_private.h"
#include "formats/zip_reader.h"
#include "office/slide_render.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

Slide* c_pptx_build_slide(const PptxTree* slide, const PptxTree* layout, const PptxTree* master,
                          const PptxTheme* theme, gdouble width, gdouble height);
gchar* c_pptx_tree_notes(const PptxTree* notes);

static GRand* rnd;
static gint failures;
static glong checks;

static gint pick(gint n) {
    return n <= 1 ? 0 : g_rand_int_range(rnd, 0, n);
}

static gdouble num(void) {
    static const gdouble V[] = { 0, 1, -1, 12.5, 18, 44, -0.2, 0.9, 1.5, 300, 720, -36, 0.25 };
    return V[pick(G_N_ELEMENTS(V))];
}

static guint32 color(void) {
    static const guint32 C[] = { 0x000000, 0xFFFFFF, 0x4472C4, 0xED7D31, 0x123456, SLIDE_NO_COLOR, 0x7F7F7F };
    return C[pick(G_N_ELEMENTS(C))];
}

static const gchar* str(const gchar* const* v, gsize n) {
    return v[pick((gint)n)];
}
#define STR(v) str(v, G_N_ELEMENTS(v))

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

static void dump_paras(GString* s, GPtrArray* paras) {
    for (guint i = 0; paras != NULL && i < paras->len; i++) {
        SlideParagraph* p = paras->pdata[i];
        g_string_append_printf(s, "  para %d %.17g %.17g %.17g %.17g %.17g [%s] %08x %.17g [%s] %.17g\n", p->align,
                               p->left, p->indent, p->space_before, p->space_after, p->line_spacing,
                               p->bullet ? p->bullet : "-", p->bullet_color, p->bullet_scale,
                               p->bullet_font ? p->bullet_font : "-", p->size);
        for (guint k = 0; k < p->runs->len; k++) {
            SlideRun* r = p->runs->pdata[k];
            g_string_append_printf(s, "   run [%s] [%s] %.17g %d %d %d %d %d %08x\n", r->text ? r->text : "-",
                                   r->font ? r->font : "-", r->size, r->bold, r->italic, r->underline, r->strike,
                                   r->baseline, r->color);
        }
    }
}

static gchar* slide_text(Slide* sl) {
    GString* s = g_string_new(NULL);
    g_string_append_printf(s, "slide [%s] %08x %08x %d %.17g %.17g [%s]\n", sl->title ? sl->title : "-", sl->background,
                           sl->background_end, sl->background_picture != NULL, sl->background_tile_w,
                           sl->background_tile_h, sl->notes ? sl->notes : "-");
    for (guint i = 0; i < sl->shapes->len; i++) {
        SlideShape* h = sl->shapes->pdata[i];
        g_string_append_printf(s,
                               "shape %.17g %.17g %.17g %.17g %.17g %d %d %d path %u %.17g %.17g fill %08x %08x %.17g "
                               "line %08x %.17g %.17g %.17g %d shadow %08x %.17g %.17g %.17g pic %d %.17g %.17g anchor %d "
                               "%.17g %.17g %.17g %.17g %d %.17g %d\n",
                               h->x, h->y, h->w, h->h, h->rotation, h->flip_h, h->flip_v, h->geometry,
                               h->path ? h->path->len : 9999, h->path_w, h->path_h, h->fill, h->fill_end,
                               h->gradient_angle, h->line, h->line_width, h->fill_opacity, h->line_opacity,
                               h->line_dashed, h->shadow, h->shadow_dx, h->shadow_dy, h->shadow_opacity,
                               h->picture != NULL, h->picture_tile_w, h->picture_tile_h, h->anchor, h->inset_left,
                               h->inset_top, h->inset_right, h->inset_bottom, h->no_wrap, h->font_scale,
                               h->shrink_to_fit);
        if (h->picture != NULL) {
            gchar* sum = g_compute_checksum_for_bytes(G_CHECKSUM_SHA1, h->picture);
            g_string_append_printf(s, " picture %s\n", sum);
            g_free(sum);
        }
        for (guint k = 0; h->path != NULL && k < h->path->len; k++) {
            SlidePathStep* st = &g_array_index(h->path, SlidePathStep, k);
            g_string_append_printf(s, " step %d %g %g\n", st->op, st->x[0], st->y[0]);
        }
        dump_paras(s, h->paragraphs);
        SlideTable* t = h->table;
        if (t != NULL) {
            g_string_append_printf(s, " table %u %u %08x\n", t->rows, t->cols, t->border);
            for (guint c = 0; c < t->cols; c++) g_string_append_printf(s, " w%.17g", t->col_widths[c]);
            for (guint r = 0; r < t->rows; r++) g_string_append_printf(s, " h%.17g", t->row_heights[r]);
            g_string_append_c(s, '\n');
            for (guint r = 0; r < t->rows; r++) {
                for (guint c = 0; c < t->cols; c++) {
                    SlideCell* cell = slide_table_cell(t, r, c);
                    g_string_append_printf(s, " cell %u %u %08x %u %u %d %d\n", r, c, cell->fill, cell->col_span,
                                           cell->row_span, cell->merged, cell->anchor);
                    dump_paras(s, cell->paragraphs);
                }
            }
        }
    }
    slide_free(sl);
    return g_string_free(s, FALSE);
}

/* ---- random trees ---- */

static const gchar* const FONTS[] = { NULL, "Calibri", "Calibri Light", "Wingdings", "Symbol", "" };
static const gchar* const BULLETS[] = { "•", "#arabicPeriod", "#alphaUcParenR", "#alphaLcParenBoth", "#romanLcPeriod",
                                        "#romanUcParenBoth", "#arabicPlain", "\xef\x82\xa7", "\xef\x83\x98", "-", "",
                                        NULL };
static const gchar* const TEXTS[] = { NULL, "", "Hello", "  padded  ", "Caf\xc3\xa9", "\t", "x y", "Title text" };
static const gchar* const PH_TYPES[] = { NULL, "title", "ctrTitle", "body", "subTitle", "obj", "dt", "pic", "sldNum" };

static void random_ls(LevelStyle* ls, gboolean rich) {
    memset(ls, 0, sizeof *ls);
    if (!rich && pick(3) != 0) return;
    ls->set = (guint)g_rand_int(rnd) & ((1u << 18) - 1) & (pick(2) ? 0x3FFFF : (guint)g_rand_int(rnd));
    ls->marl = num();
    ls->indent = num();
    ls->align = pick(4);
    ls->size = num();
    ls->bold = pick(2);
    ls->italic = pick(2);
    ls->underline = pick(2);
    ls->strike = pick(2);
    ls->baseline = pick(3) - 1;
    ls->color = color();
    ls->font = g_strdup(STR(FONTS));
    ls->bullet = g_strdup(STR(BULLETS));
    ls->bullet_font = g_strdup(STR(FONTS));
    ls->bullet_color = color();
    ls->bullet_scale = num();
    ls->before = num();
    ls->after = num();
    ls->line = num();
}

static void raw_run_free(gpointer p) {
    RawRun* r = p;
    g_free(r->text);
    pptx_ls_clear(&r->rpr);
    g_free(r);
}

static void raw_para_free(gpointer p) {
    RawPara* r = p;
    pptx_ls_clear(&r->ppr);
    pptx_ls_clear(&r->end);
    g_ptr_array_free(r->runs, TRUE);
    g_free(r);
}

static GPtrArray* random_paras(gint max) {
    GPtrArray* a = g_ptr_array_new_with_free_func(raw_para_free);
    gint n = pick(max + 1);
    for (gint i = 0; i < n; i++) {
        RawPara* p = g_new0(RawPara, 1);
        p->lvl = pick(4) == 0 ? pick(MAX_LEVELS) : pick(3);
        random_ls(&p->ppr, FALSE);
        random_ls(&p->end, FALSE);
        p->runs = g_ptr_array_new_with_free_func(raw_run_free);
        gint nr = pick(4);
        for (gint k = 0; k < nr; k++) {
            RawRun* r = g_new0(RawRun, 1);
            r->text = g_strdup(STR(TEXTS));
            random_ls(&r->rpr, FALSE);
            g_ptr_array_add(p->runs, r);
        }
        g_ptr_array_add(a, p);
    }
    return a;
}

static void raw_cell_free(gpointer p) {
    RawCell* c = p;
    g_ptr_array_free(c->paras, TRUE);
    g_free(c);
}

static void pshape_free(gpointer p) {
    PShape* s = p;
    slide_shape_free(s->shape);
    g_free(s->ph_type);
    for (gint i = 0; i < MAX_LEVELS; i++) pptx_ls_clear(&s->lst[i]);
    g_ptr_array_free(s->paras, TRUE);
    if (s->grid != NULL) g_array_free(s->grid, TRUE);
    if (s->heights != NULL) g_array_free(s->heights, TRUE);
    if (s->rows != NULL) g_ptr_array_free(s->rows, TRUE);
    g_free(s);
}

static PShape* random_shape(void) {
    PShape* s = g_new0(PShape, 1);
    SlideShape* h = slide_shape_new();
    s->shape = h;
    h->x = num() * 10;
    h->y = num() * 10;
    h->w = pick(4) == 0 ? 0 : 100 + num();
    h->h = 50 + num();
    h->rotation = num();
    h->flip_h = pick(2);
    h->flip_v = pick(2);
    h->geometry = pick(16);
    if (pick(6) == 0) {
        h->path = g_array_new(FALSE, TRUE, sizeof(SlidePathStep));
        gint n = pick(4);
        for (gint i = 0; i < n; i++) {
            SlidePathStep st = { (SlidePathOp)pick(4), { num(), 0, 0 }, { num(), 0, 0 } };
            g_array_append_val(h->path, st);
        }
        h->path_w = num();
        h->path_h = num();
    }
    h->fill = color();
    h->fill_end = color();
    h->gradient_angle = num();
    h->line = color();
    h->line_width = num();
    h->fill_opacity = 0.5;
    h->shadow = color();
    if (pick(8) == 0) h->picture = g_bytes_new(pick(2) ? "PNGDATA" : "JPEG", 4 + (gsize)pick(3));
    s->has_xfrm = pick(2);
    s->fill_set = pick(3) == 0;
    s->line_set = pick(3) == 0;
    s->ref_fill = color();
    s->ref_line = color();
    s->ref_font = color();
    s->is_ph = pick(3) != 0;
    s->ph_type = g_strdup(STR(PH_TYPES));
    s->ph_idx = pick(5) - 1;
    s->body.set = (guint)pick(128);
    s->body.anchor = pick(3);
    s->body.left = num();
    s->body.top = num();
    s->body.right = num();
    s->body.bottom = num();
    s->body.no_wrap = pick(2);
    s->body.font_scale = pick(3) == 0 ? 0 : pick(2) ? 0.8 : -1;
    for (gint i = 0; i < MAX_LEVELS; i++) random_ls(&s->lst[i], FALSE);
    s->paras = random_paras(4);
    if (pick(8) == 0) { /* a long numbered list: numbers past 20 and 26 */
        static const gchar* const SCHEMES[] = { "#alphaUcPeriod", "#alphaLcParenR", "#romanUcParenBoth",
                                                "#romanLcPeriod", "#arabicPeriod" };
        const gchar* scheme = STR(SCHEMES);
        for (gint i = 0; i < 30; i++) {
            RawPara* p = g_new0(RawPara, 1);
            p->lvl = pick(6) == 0 ? 1 : 0;
            p->ppr.set = LS_BULLET;
            p->ppr.bullet = g_strdup(scheme);
            p->runs = g_ptr_array_new_with_free_func(raw_run_free);
            RawRun* r = g_new0(RawRun, 1);
            r->text = g_strdup("Item");
            g_ptr_array_add(p->runs, r);
            g_ptr_array_add(s->paras, p);
        }
    }
    if (pick(6) == 0) {
        s->grid = g_array_new(FALSE, TRUE, sizeof(gdouble));
        s->heights = g_array_new(FALSE, TRUE, sizeof(gdouble));
        gint cols = pick(4), rows = pick(4);
        if (pick(15) == 0) cols = rows = 70;
        for (gint c = 0; c < cols; c++) {
            gdouble w = pick(3) == 0 ? 0 : 80 + num();
            g_array_append_val(s->grid, w);
        }
        for (gint r = 0; r < rows; r++) {
            if (pick(3) == 0) continue;
            gdouble v = 20 + num();
            g_array_append_val(s->heights, v);
        }
        s->rows = g_ptr_array_new_with_free_func((GDestroyNotify)g_ptr_array_unref);
        for (gint r = 0; r < rows; r++) {
            GPtrArray* row = g_ptr_array_new_with_free_func(raw_cell_free);
            gint n = cols > 10 ? cols : MAX(0, cols + pick(3) - 1);
            for (gint c = 0; c < n; c++) {
                RawCell* cell = g_new0(RawCell, 1);
                cell->paras = cols > 10 ? g_ptr_array_new_with_free_func(raw_para_free) : random_paras(2);
                cell->fill = pick(2) ? SLIDE_NO_COLOR : color();
                cell->col_span = (guint)pick(3);
                cell->row_span = (guint)pick(3);
                cell->merged = pick(4) == 0;
                cell->anchor = pick(3);
                g_ptr_array_add(row, cell);
            }
            g_ptr_array_add(s->rows, row);
        }
        s->table_styled = pick(2);
        s->first_row = pick(2);
        s->band_rows = pick(2);
    }
    if (pick(8) == 0) s->label = pick(2) ? "Chart" : "Diagram";
    return s;
}

static PptxTree* random_tree(gboolean master) {
    PptxTree* t = g_new0(PptxTree, 1);
    t->shapes = g_ptr_array_new_with_free_func(pshape_free);
    gint n = pick(7);
    for (gint i = 0; i < n; i++) g_ptr_array_add(t->shapes, random_shape());
    for (gint i = 0; i < C_COUNT; i++) t->clr_map[i] = pick(4) == 0 ? pick(C_COUNT) : i;
    t->has_bg = pick(3) == 0;
    t->bg = color();
    t->bg_end = color();
    if (pick(6) == 0) t->bg_picture = g_bytes_new("BG", 2);
    if (master) {
        for (gint k = 0; k < 3; k++) {
            for (gint i = 0; i < MAX_LEVELS; i++) random_ls(&t->styles[k][i], pick(3) == 0);
        }
    }
    t->show_master_sp = pick(4) != 0;
    return t;
}

static PptxTheme* random_theme(void) {
    PptxTheme* th = g_new0(PptxTheme, 1);
    for (gint i = 0; i < C_COUNT; i++) th->colors[i] = color();
    th->major = g_strdup(STR(FONTS));
    th->minor = g_strdup(STR(FONTS));
    return th;
}

static void compare(gint round, const PptxTree* tree, const PptxTree* layout, const PptxTree* master,
                    const PptxTheme* theme, gdouble w, gdouble h) {
    same("slide", round, slide_text(c_pptx_build_slide(tree, layout, master, theme, w, h)),
         slide_text(pptx_build_slide(tree, layout, master, theme, w, h)));
    same("notes", round, c_pptx_tree_notes(tree), pptx_tree_notes(tree));
}

static void fixture(const gchar* path) {
    ZipReader* zip = zip_reader_open(path, NULL);
    if (zip == NULL) return;
    PptxTheme* theme = pptx_theme_read(zip, "ppt/theme/theme1.xml");
    GPtrArray* masters = g_ptr_array_new_with_free_func((GDestroyNotify)pptx_tree_free);
    GPtrArray* layouts = g_ptr_array_new_with_free_func((GDestroyNotify)pptx_tree_free);
    GPtrArray* slides = g_ptr_array_new_with_free_func((GDestroyNotify)pptx_tree_free);
    for (guint i = 0; i < zip_reader_get_n_entries(zip); i++) {
        const gchar* n = zip_reader_get_name(zip, i);
        if (g_str_has_prefix(n, "ppt/slideMasters/slideMaster") && g_str_has_suffix(n, ".xml")) {
            g_ptr_array_add(masters, pptx_tree_read(zip, n, theme, NULL));
        }
    }
    const PptxTree* m0 = masters->len > 0 ? masters->pdata[0] : NULL;
    for (guint i = 0; i < zip_reader_get_n_entries(zip); i++) {
        const gchar* n = zip_reader_get_name(zip, i);
        if (!g_str_has_suffix(n, ".xml")) continue;
        if (g_str_has_prefix(n, "ppt/slideLayouts/slideLayout")) g_ptr_array_add(layouts, pptx_tree_read(zip, n, theme, m0));
        if (g_str_has_prefix(n, "ppt/slides/slide") || g_str_has_prefix(n, "ppt/notesSlides/notesSlide")) {
            g_ptr_array_add(slides, pptx_tree_read(zip, n, theme, m0));
        }
    }
    for (guint s = 0; s < slides->len; s++) {
        for (guint l = 0; l <= layouts->len; l++) {
            for (guint m = 0; m <= masters->len; m++) {
                compare(-1, slides->pdata[s], l < layouts->len ? layouts->pdata[l] : NULL,
                        m < masters->len ? masters->pdata[m] : NULL, theme, 720, 540);
            }
        }
    }
    printf("%s: %u slides, %u layouts, %u masters\n", path, slides->len, layouts->len, masters->len);
    g_ptr_array_unref(slides);
    g_ptr_array_unref(layouts);
    g_ptr_array_unref(masters);
    pptx_theme_free(theme);
    zip_reader_free(zip);
}

int main(int argc, char** argv) {
    if (argc < 3) {
        fprintf(stderr, "usage: %s <rounds> <seed> [.pptx files...]\n", argv[0]);
        return 2;
    }
    gint rounds = atoi(argv[1]);
    rnd = g_rand_new_with_seed((guint32)strtoul(argv[2], NULL, 10));
    for (gint i = 3; i < argc; i++) fixture(argv[i]);
    for (gint round = 0; round < rounds; round++) {
        PptxTheme* theme = random_theme();
        PptxTree* master = pick(5) == 0 ? NULL : random_tree(TRUE);
        PptxTree* layout = pick(4) == 0 ? NULL : random_tree(FALSE);
        PptxTree* tree = random_tree(FALSE);
        gdouble w = pick(2) ? 720 : 960, h = pick(2) ? 540 : 405;
        compare(round, tree, layout, master, theme, w, h);
        pptx_tree_free(tree);
        pptx_tree_free(layout);
        pptx_tree_free(master);
        pptx_theme_free(theme);
    }
    printf("%d rounds, %ld checks, %d differences\n", rounds, checks, failures);
    return failures == 0 ? 0 : 1;
}
