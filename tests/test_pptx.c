/* Unit tests for src/office/pptx.c and src/office/pptx_shapes.c: presentations as slides. */
#include "office/pptx.h"
#include "office/pptx_shapes.h"
#include "office/pptx_shapes_private.h"

#include <math.h>
#include <string.h>

#include "zip_builder.h"

/* First shape of a slide whose text starts with prefix (NULL if none) */
static const SlideShape* shape_with_text(const Slide* slide, const gchar* prefix) {
    for (guint i = 0; i < slide->shapes->len; i++) {
        const SlideShape* s = g_ptr_array_index(slide->shapes, i);
        gchar* text = slide_shape_text(s);
        gboolean match = g_str_has_prefix(text, prefix);
        g_free(text);
        if (match) {
            return s;
        }
    }
    return NULL;
}

static const SlideRun* first_run(const SlideShape* s, guint para) {
    const SlideParagraph* p = g_ptr_array_index(s->paragraphs, para);
    return g_ptr_array_index(p->runs, 0);
}

static void test_minimal(void) {
    /* No master, layout, theme or positions: the Office defaults */
    GError* error = NULL;
    g_autoptr(SlideDeck) deck = pptx_read_deck("tests/fixtures/preview/roadmap.pptx", &error);
    g_assert_no_error(error);
    g_assert_cmpuint(deck->slides->len, ==, 2);
    const Slide* s1 = g_ptr_array_index(deck->slides, 0);
    g_assert_cmpstr(s1->title, ==, "Lookin roadmap");
    const SlideShape* title = shape_with_text(s1, "Lookin roadmap");
    g_assert_cmpfloat(first_run(title, 0)->size, ==, 54);
    g_assert_cmpint(((SlideParagraph*)g_ptr_array_index(title->paragraphs, 0))->align, ==, SLIDE_ALIGN_CENTER);
    const SlideShape* sub = shape_with_text(s1, "Autumn 2026");
    g_assert_null(((SlideParagraph*)g_ptr_array_index(sub->paragraphs, 0))->bullet);

    const Slide* s2 = g_ptr_array_index(deck->slides, 1);
    g_assert_cmpstr(s2->notes, ==, "Secret speaker notes");
    const SlideShape* body = shape_with_text(s2, "Archives");
    g_assert_cmpstr(((SlideParagraph*)g_ptr_array_index(body->paragraphs, 0))->bullet, ==, "•");
    g_assert_true(first_run(body, 0)->bold);
    g_assert_cmpfloat(first_run(body, 1)->size, <, first_run(body, 0)->size);
    /* The table and picture, unpositioned, share the body's area */
    const SlideShape* table = shape_with_text(s2, "Format");
    g_assert_nonnull(table->table);
    g_assert_cmpuint(table->table->rows, ==, 2);
    g_assert_cmpfloat(table->x, >, body->x + body->w);
    gboolean picture = FALSE;
    for (guint i = 0; i < s2->shapes->len; i++) {
        picture |= ((SlideShape*)g_ptr_array_index(s2->shapes, i))->picture != NULL;
    }
    g_assert_true(picture);
}

static void test_inheritance(void) {
    GError* error = NULL;
    g_autoptr(SlideDeck) deck = pptx_read_deck("tests/fixtures/preview/deck.pptx", &error);
    g_assert_no_error(error);
    g_assert_cmpfloat(deck->width, ==, 960);
    g_assert_cmpfloat(deck->height, ==, 540);
    g_assert_cmpstr(deck->font, ==, "DejaVu Sans");
    g_assert_cmpuint(deck->slides->len, ==, 3);

    /* Title slide: the layout's gradient, no master shapes, its placeholders */
    const Slide* s1 = g_ptr_array_index(deck->slides, 0);
    g_assert_cmphex(s1->background, ==, 0x1F2A44);
    g_assert_cmphex(s1->background_end, ==, 0x2E6BD6);
    g_assert_cmpuint(s1->shapes->len, ==, 2);
    const SlideShape* title = shape_with_text(s1, "Previews that look right");
    g_assert_cmpfloat(title->x, ==, 72);
    g_assert_cmpfloat(title->w, ==, 816);
    g_assert_cmpint(title->anchor, ==, SLIDE_ANCHOR_BOTTOM);
    const SlideRun* r = first_run(title, 0);
    g_assert_cmpfloat(r->size, ==, 54);
    g_assert_true(r->bold);                       /* master title style */
    g_assert_cmpstr(r->font, ==, "DejaVu Serif"); /* +mj-lt */
    g_assert_cmphex(r->color, ==, 0xFFFFFF);      /* layout list style: bg1 */
    const SlideShape* sub = shape_with_text(s1, "Autumn");
    g_assert_cmphex(first_run(sub, 0)->color, ==, 0xD9D9D9); /* bg1, lumMod 85% */

    /* Content slide: master band, layout footer, master background */
    const Slide* s2 = g_ptr_array_index(deck->slides, 1);
    g_assert_cmphex(s2->background, ==, 0xEEF1F6);
    g_assert_cmpstr(s2->notes, ==, "Mention the colour fixes.");
    const SlideShape* band = g_ptr_array_index(s2->shapes, 0);
    g_assert_cmphex(band->fill, ==, 0x2E6BD6);
    g_assert_nonnull(shape_with_text(s2, "Lookin · preview deck"));
    const SlideShape* body = shape_with_text(s2, "Word documents");
    g_assert_cmpfloat(body->w, ==, 420);           /* layout placeholder */
    g_assert_cmpfloat(body->font_scale, ==, 0.925);
    const SlideParagraph* p0 = g_ptr_array_index(body->paragraphs, 0);
    g_assert_cmpstr(p0->bullet, ==, "•");
    g_assert_cmphex(p0->bullet_color, ==, 0xE8833A);
    g_assert_cmpfloat(p0->left, ==, 18);
    g_assert_cmpfloat(p0->indent, ==, -18);
    g_assert_cmphex(first_run(body, 0)->color, ==, 0x404040); /* tx1 lumMod 75% lumOff 25% */
    const SlideRun* red = g_ptr_array_index(p0->runs, 1);
    g_assert_true(red->italic);
    g_assert_cmphex(red->color, ==, 0xC0392B);
    const SlideParagraph* p1 = g_ptr_array_index(body->paragraphs, 1);
    g_assert_cmpstr(p1->bullet, ==, "–");
    g_assert_cmpfloat(first_run(body, 1)->size, ==, 20);
    g_assert_cmpstr(((SlideParagraph*)g_ptr_array_index(body->paragraphs, 3))->bullet, ==, "1.");
    g_assert_cmpstr(((SlideParagraph*)g_ptr_array_index(body->paragraphs, 4))->bullet, ==, "2.");
    /* Group: child coordinates scaled into the group's box; style references */
    const SlideShape* circle = shape_with_text(s2, "3×");
    g_assert_cmpfloat(circle->x, ==, 500);
    g_assert_cmpfloat(circle->w, ==, 90);
    g_assert_cmpint(circle->geometry, ==, SLIDE_GEOM_ELLIPSE);
    g_assert_cmphex(circle->fill, ==, 0x4FB0A5);
    g_assert_cmphex(circle->line, ==, 0x285853); /* accent5, shade 50% */
    g_assert_cmphex(first_run(circle, 0)->color, ==, 0xFFFFFF);
    gboolean star = FALSE;
    for (guint i = 0; i < s2->shapes->len; i++) {
        const SlideShape* s = g_ptr_array_index(s2->shapes, i);
        if (s->geometry == SLIDE_GEOM_PATH) {
            star = TRUE;
            g_assert_cmpfloat(s->rotation, ==, 15);
            g_assert_cmpuint(s->path->len, ==, 11);
            g_assert_cmphex(s->line, ==, 0xE8833A);
            g_assert_cmpfloat(s->line_width, ==, 1.5);
        }
    }
    g_assert_true(star);

    /* Table style: header row, banded rows */
    const Slide* s3 = g_ptr_array_index(deck->slides, 2);
    const SlideShape* table = shape_with_text(s3, "Format");
    g_assert_cmpuint(table->table->cols, ==, 3);
    g_assert_cmpfloat(table->table->col_widths[0], ==, 400);
    const SlideCell* head = slide_table_cell(table->table, 0, 0);
    g_assert_cmphex(head->fill, ==, 0x2E6BD6);
    const SlideRun* hr = g_ptr_array_index(((SlideParagraph*)g_ptr_array_index(head->paragraphs, 0))->runs, 0);
    g_assert_true(hr->bold);
    g_assert_cmphex(hr->color, ==, 0xFFFFFF);
    g_assert_cmphex(slide_table_cell(table->table, 1, 0)->fill, !=, slide_table_cell(table->table, 2, 0)->fill);
}

static void test_preview(void) {
    GError* error = NULL;
    guint n = 0;
    g_autoptr(PreviewDoc) doc = pptx_file_preview("tests/fixtures/preview/deck.pptx", "deck.pptx", "8 kB", &n, 1.0, PPTX_MAX_DRAWN, &error);
    g_assert_no_error(error);
    g_assert_cmpuint(n, ==, 3);
    g_assert_true(g_str_has_prefix(doc->text->str, "deck.pptx\nPowerPoint presentation · 3 slides · 8 kB\n"));
    g_assert_nonnull(strstr(doc->text->str, "Slide 2 · What changed\n" PREVIEW_DOC_IMAGE_CHAR "\nMention the colour fixes."));
    g_assert_cmpuint(doc->images->len, ==, 3);
    /* Slides come as pixels, opaque, the size of the drawn width */
    const PreviewImage* image = &g_array_index(doc->images, PreviewImage, 0);
    g_assert_cmpint(image->width, ==, image->max_width);
    g_assert_cmpint(image->height, >, 0);
    g_assert_cmpint(image->stride, >=, image->width * 4);
    gsize len = 0;
    const guint32* px = g_bytes_get_data(image->data, &len);
    g_assert_cmpuint(len, >=, (gsize)image->stride * image->height);
    g_assert_cmphex(px[0] >> 24, ==, 0xFF);
}

static void test_not_a_presentation(void) {
    GError* error = NULL;
    g_assert_null(pptx_file_preview("tests/fixtures/preview/budget.xlsx", "x", NULL, NULL, 1.0, PPTX_MAX_DRAWN, &error));
    g_assert_nonnull(error);
    g_clear_error(&error);
    g_assert_null(pptx_read_deck("/nonexistent.pptx", &error));
    g_assert_nonnull(error);
    g_error_free(error);
}

/* ---- pptx_shapes: themes and shape trees read from parts ---- */

#define PNS "xmlns:p=\"p\" xmlns:a=\"a\" xmlns:r=\"r\" xmlns:mc=\"mc\""

static ZipReader* parts_zip(const gchar* theme, const gchar* slide) {
    ZipBuilder* zb = zip_builder_new(FALSE);
    if (theme != NULL) zip_builder_add(zb, "ppt/theme/theme1.xml", theme, FALSE);
    zip_builder_add(zb, "ppt/slides/slide1.xml", slide, FALSE);
    GBytes* bytes = zip_builder_finish(zb);
    ZipReader* zip = zip_reader_new_from_bytes(bytes, NULL);
    g_bytes_unref(bytes);
    g_assert_nonnull(zip);
    return zip;
}

static void test_theme(void) {
    ZipReader* zip = parts_zip("<a:theme " PNS "><a:clrScheme><a:dk2><a:srgbClr val=\"102030\"/></a:dk2>"
                               "<a:accent1><a:sysClr val=\"x\" lastClr=\"0A0B0C\"/></a:accent1>"
                               "<a:accent2><a:srgbClr val=\"bad\"/></a:accent2></a:clrScheme>"
                               "<a:srgbClr val=\"FFFFFF\"/>"
                               "<a:majorFont><a:latin typeface=\"\"/><a:latin typeface=\"Georgia\"/>"
                               "<a:latin typeface=\"Second\"/></a:majorFont><a:latin typeface=\"Outside\"/></a:theme>",
                               "<p:sld " PNS "/>");
    PptxTheme* t = pptx_theme_read(zip, "ppt/theme/theme1.xml");
    g_assert_cmphex(t->colors[C_DK2], ==, 0x102030);
    g_assert_cmphex(t->colors[C_ACCENT1], ==, 0x0A0B0C);
    g_assert_cmphex(t->colors[C_ACCENT2], ==, 0xED7D31); /* the Office colour stays */
    g_assert_cmphex(t->colors[C_DK1], ==, 0x000000);
    g_assert_cmpstr(t->major, ==, "Georgia");
    g_assert_cmpstr(pptx_theme_font(t), ==, "Calibri");
    pptx_theme_free(t);
    t = pptx_theme_read(zip, NULL);
    g_assert_cmpstr(t->major, ==, "Calibri Light");
    pptx_theme_free(t);
    g_assert_null(pptx_theme_font(NULL));
    zip_reader_free(zip);

    g_assert_cmphex(pptx_tint(0x000000, 0.5), ==, 0x808080);
    g_assert_cmphex(pptx_tint(0x4472C4, 1), ==, 0x4472C4);
    g_assert_cmphex(pptx_tint(0x4472C4, 0), ==, 0xFFFFFF);
    g_assert_cmphex(pptx_tint(0x123456, NAN), ==, 0);
}

static PptxTree* read_tree(const gchar* slide, PptxTheme** theme) {
    ZipReader* zip = parts_zip(NULL, slide);
    *theme = pptx_theme_read(zip, NULL);
    PptxTree* tree = pptx_tree_read(zip, "ppt/slides/slide1.xml", *theme, NULL);
    zip_reader_free(zip);
    return tree;
}

static void test_tree_shapes(void) {
    /* A group mapping its child space (offset 10 pt, scale 2), a hidden
     * shape, a colour modifier inside a skipped hslClr after it, a curve of
     * five points, a shape past the 96 levels kept */
    GString* x = g_string_new("<p:sld " PNS "><p:cSld><p:spTree>"
        "<p:grpSp><p:grpSpPr><a:xfrm><a:off x=\"127000\" y=\"0\"/><a:ext cx=\"1270000\" cy=\"1270000\"/>"
        "<a:chOff x=\"0\" y=\"0\"/><a:chExt cx=\"635000\" cy=\"1270000\"/></a:xfrm></p:grpSpPr>"
        "<p:sp><p:spPr><a:xfrm rot=\"5400000\" flipV=\"1\"><a:off x=\"63500\" y=\"12700\"/><a:ext cx=\"127000\" cy=\"127000\"/></a:xfrm>"
        "<a:prstGeom prst=\"homePlate\"/><a:solidFill><a:schemeClr val=\"accent1\"><a:lumMod val=\"50000\"/></a:schemeClr></a:solidFill>"
        "</p:spPr></p:sp></p:grpSp>"
        "<p:sp><p:nvSpPr><p:cNvPr id=\"3\" name=\"h\" hidden=\"1\"/></p:nvSpPr><p:style><a:fillRef idx=\"1\">"
        "<a:srgbClr val=\"FF0000\"/></a:fillRef></p:style></p:sp>"
        "<p:cxnSp><p:spPr><a:solidFill><a:hslClr hue=\"0\"><a:lumMod val=\"50000\"/></a:hslClr></a:solidFill>"
        "<a:custGeom><a:pathLst><a:path w=\"100\" h=\"50\"><a:moveTo><a:pt x=\"0\" y=\"0\"/></a:moveTo>"
        "<a:cubicBezTo><a:pt x=\"1\" y=\"1\"/><a:pt x=\"2\" y=\"2\"/></a:cubicBezTo>"
        "<a:cubicBezTo><a:pt x=\"3\" y=\"3\"/><a:pt x=\"4\" y=\"4\"/><a:pt x=\"5\" y=\"5\"/><a:pt x=\"6\" y=\"6\"/></a:cubicBezTo>"
        "<a:close/></a:path><a:path w=\"9\" h=\"9\"/></a:pathLst></a:custGeom></p:spPr></p:cxnSp>");
    for (gint i = 0; i < 95; i++) g_string_append(x, "<p:x>");
    g_string_append(x, "<p:sp><p:spPr><a:prstGeom prst=\"ellipse\"/></p:spPr></p:sp>");
    for (gint i = 0; i < 95; i++) g_string_append(x, "</p:x>");
    g_string_append(x, "</p:spTree></p:cSld></p:sld>");
    PptxTheme* theme = NULL;
    PptxTree* tree = read_tree(x->str, &theme);
    g_string_free(x, TRUE);
    g_assert_cmpuint(tree->shapes->len, ==, 2);
    const PShape* a = tree->shapes->pdata[0];
    const SlideShape* s = a->shape;
    g_assert_true(a->has_xfrm);
    g_assert_cmpfloat_with_epsilon(s->x, 20, 1e-9);
    g_assert_cmpfloat_with_epsilon(s->y, 1, 1e-9);
    g_assert_cmpfloat_with_epsilon(s->w, 20, 1e-9);
    g_assert_cmpfloat_with_epsilon(s->h, 10, 1e-9);
    g_assert_cmpfloat(s->rotation, ==, 90);
    g_assert_true(s->flip_v && !s->flip_h);
    g_assert_cmpint(s->geometry, ==, SLIDE_GEOM_PENTAGON);
    g_assert_cmphex(s->fill, ==, 0x203864); /* accent1 at half its luminance */
    g_assert_true(a->fill_set);

    const PShape* c = tree->shapes->pdata[1];
    g_assert_false(c->fill_set); /* hslClr is skipped */
    g_assert_cmpint(c->shape->geometry, ==, SLIDE_GEOM_PATH);
    g_assert_cmpfloat(c->shape->path_w, ==, 100);
    GArray* path = c->shape->path;
    g_assert_cmpuint(path->len, ==, 4);
    const SlidePathStep* c1 = &g_array_index(path, SlidePathStep, 1);
    const SlidePathStep* c2 = &g_array_index(path, SlidePathStep, 2);
    g_assert_cmpint(c1->op, ==, SLIDE_PATH_CURVE);
    g_assert_cmpfloat(c1->x[1], ==, 2);
    g_assert_cmpfloat(c1->x[2], ==, 3); /* the next curve's first point completes it */
    g_assert_cmpfloat(c2->x[0], ==, 4);
    g_assert_cmpfloat(c2->x[2], ==, 6);
    g_assert_cmpint(g_array_index(path, SlidePathStep, 3).op, ==, SLIDE_PATH_CLOSE);
    pptx_tree_free(tree);
    pptx_theme_free(theme);
}

static void test_tree_text_tables(void) {
    GString* x = g_string_new("<p:sld " PNS " showMasterSp=\"false\"><p:cSld><p:spTree>"
        "<p:sp><p:nvSpPr><p:nvPr><p:ph type=\"body\" idx=\"x\"/></p:nvPr></p:nvSpPr>"
        "<p:txBody><a:bodyPr anchor=\"ctr\" lIns=\"12700\" wrap=\"none\"><a:normAutofit fontScale=\"80000\"/></a:bodyPr>"
        "<a:lstStyle><a:lvl2pPr marL=\"254000\"><a:buAutoNum/><a:defRPr sz=\"2000\"/></a:lvl2pPr></a:lstStyle>"
        "<a:p><a:pPr lvl=\"12\" algn=\"dist\"><a:spcBef><a:spcPct val=\"50000\"/></a:spcBef>"
        "<a:lnSpc><a:spcPts val=\"900\"/></a:lnSpc></a:pPr>"
        "<a:r><a:rPr b=\"1\" u=\"none\" baseline=\"-25000\"><a:latin typeface=\"+mj-lt\"/></a:rPr>"
        "<a:t>a&amp;b</a:t><a:t>c</a:t></a:r><a:br/><a:fld id=\"f\"><a:t>7</a:t></a:fld></a:p></p:txBody></p:sp>"
        "<p:graphicFrame><a:graphic><a:graphicData uri=\"x/chart\"><a:tbl><a:tblPr firstRow=\"1\"/>"
        "<a:tblGrid><a:gridCol w=\"127000\"/></a:tblGrid>");
    for (gint r = 0; r < 520; r++) {
        g_string_append(x, r == 0 ? "<a:tr h=\"254000\"><a:tc gridSpan=\"100\" rowSpan=\"0\" hMerge=\"1\">"
                                    "<a:tcPr anchor=\"b\"><a:solidFill><a:srgbClr val=\"00FF00\"/></a:solidFill></a:tcPr></a:tc></a:tr>"
                                  : "<a:tr h=\"1\"><a:tc/></a:tr>");
    }
    g_string_append(x, "</a:tbl></a:graphicData></a:graphic></p:graphicFrame></p:spTree></p:cSld></p:sld>");
    PptxTheme* theme = NULL;
    PptxTree* tree = read_tree(x->str, &theme);
    g_string_free(x, TRUE);
    g_assert_false(tree->show_master_sp);
    g_assert_cmpuint(tree->shapes->len, ==, 2);
    const PShape* b = tree->shapes->pdata[0];
    g_assert_true(b->is_ph);
    g_assert_cmpstr(b->ph_type, ==, "body");
    g_assert_cmpint(b->ph_idx, ==, 0); /* "x" reads as 0 */
    g_assert_cmpint(b->body.anchor, ==, SLIDE_ANCHOR_MIDDLE);
    g_assert_cmpfloat(b->body.left, ==, 1);
    g_assert_true(b->body.no_wrap);
    g_assert_cmpfloat(b->body.font_scale, ==, 0.8);
    g_assert_cmpstr(b->lst[1].bullet, ==, "#arabicPeriod");
    g_assert_cmpfloat(b->lst[1].marl, ==, 20);
    g_assert_cmpfloat(b->lst[1].size, ==, 20);
    const RawPara* p = b->paras->pdata[0];
    g_assert_cmpint(p->lvl, ==, MAX_LEVELS - 1);
    g_assert_cmpint(p->ppr.align, ==, SLIDE_ALIGN_JUSTIFY);
    g_assert_cmpfloat(p->ppr.before, ==, -0.5);
    g_assert_false(p->ppr.set & LS_LINE); /* points do not set the line spacing */
    g_assert_cmpuint(p->runs->len, ==, 3);
    const RawRun* r = p->runs->pdata[0];
    g_assert_cmpstr(r->text, ==, "a&bc");
    g_assert_true(r->rpr.bold && !r->rpr.underline);
    g_assert_cmpint(r->rpr.baseline, ==, -1);
    g_assert_cmpstr(r->rpr.font, ==, "Calibri Light");
    g_assert_null(((RawRun*)p->runs->pdata[1])->text);
    g_assert_cmpstr(((RawRun*)p->runs->pdata[2])->text, ==, "7");

    const PShape* t = tree->shapes->pdata[1];
    g_assert_cmpstr(t->label, ==, "Chart");
    g_assert_true(t->first_row && !t->band_rows);
    g_assert_cmpuint(t->rows->len, ==, 512);
    g_assert_cmpuint(t->heights->len, ==, 512);
    g_assert_cmpfloat(g_array_index(t->heights, gdouble, 0), ==, 20);
    const RawCell* cell = ((GPtrArray*)t->rows->pdata[0])->pdata[0];
    g_assert_cmpuint(cell->col_span, ==, 64);
    g_assert_cmpuint(cell->row_span, ==, 1);
    g_assert_true(cell->merged);
    g_assert_cmpint(cell->anchor, ==, SLIDE_ANCHOR_BOTTOM);
    g_assert_cmphex(cell->fill, ==, 0x00FF00);
    pptx_tree_free(tree);
    pptx_theme_free(theme);
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/pptx/minimal", test_minimal);
    g_test_add_func("/pptx/inheritance", test_inheritance);
    g_test_add_func("/pptx/preview", test_preview);
    g_test_add_func("/pptx/not_a_presentation", test_not_a_presentation);
    g_test_add_func("/pptx/theme", test_theme);
    g_test_add_func("/pptx/tree_shapes", test_tree_shapes);
    g_test_add_func("/pptx/tree_text_tables", test_tree_text_tables);
    return g_test_run();
}
