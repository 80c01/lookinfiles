/* Differential test of odp_text (tools/rust_difftest.sh src/office/odp_text.c):
 * the old C (c_*) and the Rust turn the same OpenDocument text and tables
 * into slide paragraphs and tables.
 *
 * Each round writes a random content.xml (parsed with odp_node_parse_text(),
 * styles read with odp_styles_add()): font faces; text, paragraph,
 * presentation (outline levels), table column, row and cell styles with
 * parents and default styles, their properties drawn from fonts (faces,
 * family lists), sizes (points, percentages, junk), weights (bold, 600,
 * 599), italic and oblique, underline and strike (none or not), text
 * positions (super, sub, signed percentages), colours and the window
 * colour, text transforms, alignments, margins, line heights, indents,
 * column widths, row heights, fills (solid, none, gradient, background
 * colours), vertical alignments, borders (none, with and without a colour,
 * short colours); list styles with bullet, number (every format, prefix,
 * suffix, start) and image levels, label widths, label alignment, bullet
 * fonts (OpenSymbol, StarSymbol, others), sizes and colours; table
 * templates. Text boxes hold paragraphs and headings with spans, text
 * (runs of spaces, tabs, line ends, carriage returns), text:s counts (none, 0, 3, 500),
 * tabs, line breaks, page numbers, footer, date and header fields, notes,
 * annotations, links; nested lists (style names, continue-numbering,
 * continue-list, start values, headers, items of several paragraphs,
 * eleven levels deep). Tables have columns (repeated, in groups, past 64),
 * rows (repeated, in header groups), cells (repeated, spanned past the
 * table, covered), template flags, cell, row and column default styles.
 * Each text box and table is read with random contexts: shape cascades,
 * outline prefix, list style, page number, field texts (or none),
 * background (dark, light), default size. The fixture roadmap.odp (given
 * after the seed) too. Compared: every paragraph (alignment, margins,
 * spacing, bullet, its colour, scale and font, size) and run (text, font,
 * size, weights, baseline, colour), every table (widths, heights, border,
 * cells with fill, spans, merged, anchor and their paragraphs).
 *
 * usage: run <rounds> <seed> [.odp files...] */
#include "office/odp_text.h"
#include "formats/zip_reader.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

void c_odp_text_paragraphs(const OdpTextContext* ctx, const OdpNode* container, GPtrArray* out);
SlideTable* c_odp_text_table(const OdpTextContext* ctx, const OdpNode* table, gdouble width, gdouble height);

static GRand* rnd;
static gint failures;
static glong checks;
static glong seen_paras, seen_tables, seen_bullets;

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

static void dump_paras(GString* s, GPtrArray* paras, gboolean count) {
    for (guint i = 0; i < paras->len; i++) {
        SlideParagraph* p = paras->pdata[i];
        if (count) {
            seen_paras++;
            seen_bullets += p->bullet != NULL;
        }
        g_string_append_printf(s, "para %d %.17g %.17g %.17g %.17g %.17g [%s] %08x %.17g [%s] %.17g\n", p->align,
                               p->left, p->indent, p->space_before, p->space_after, p->line_spacing,
                               p->bullet ? p->bullet : "-", p->bullet_color, p->bullet_scale,
                               p->bullet_font ? p->bullet_font : "-", p->size);
        for (guint k = 0; k < p->runs->len; k++) {
            SlideRun* r = p->runs->pdata[k];
            g_string_append_printf(s, " run [%s] [%s] %.17g %d %d %d %d %d %08x\n", r->text ? r->text : "-",
                                   r->font ? r->font : "-", r->size, r->bold, r->italic, r->underline, r->strike,
                                   r->baseline, r->color);
        }
    }
}

static gchar* paras_text(GPtrArray* paras, gboolean count) {
    GString* s = g_string_new(NULL);
    dump_paras(s, paras, count);
    g_ptr_array_unref(paras);
    return g_string_free(s, FALSE);
}

static gchar* table_text(SlideTable* t, gboolean count) {
    if (t == NULL) return NULL;
    seen_tables += count;
    GString* s = g_string_new(NULL);
    g_string_append_printf(s, "table %u %u %08x\n", t->rows, t->cols, t->border);
    for (guint c = 0; c < t->cols; c++) g_string_append_printf(s, " w%.17g", t->col_widths[c]);
    for (guint r = 0; r < t->rows; r++) g_string_append_printf(s, " h%.17g", t->row_heights[r]);
    g_string_append_c(s, '\n');
    for (guint r = 0; r < t->rows; r++) {
        for (guint c = 0; c < t->cols; c++) {
            SlideCell* cell = slide_table_cell(t, r, c);
            g_string_append_printf(s, "cell %u %u %08x %u %u %d %d\n", r, c, cell->fill, cell->col_span, cell->row_span,
                                   cell->merged, cell->anchor);
            dump_paras(s, cell->paragraphs, FALSE);
        }
    }
    slide_table_free(t);
    return g_string_free(s, FALSE);
}

/* ---- random documents ---- */

typedef struct {
    const gchar* key;
    const gchar* values[7];
} Prop;

static const Prop PROPS[] = {
    { "style:font-name", { "F1", "F2", "Nope", NULL } },
    { "fo:font-family", { "'Noto Sans', Arial", "Liberation Serif", "", NULL } },
    { "fo:font-size", { "12pt", "150%", "0.5cm", "junk", "80%", NULL } },
    { "fo:font-weight", { "bold", "normal", "700", "600", "599", NULL } },
    { "fo:font-style", { "italic", "oblique", "normal", NULL } },
    { "style:text-underline-style", { "solid", "none", NULL } },
    { "style:text-line-through-style", { "solid", "none", NULL } },
    { "style:text-position", { "super 58%", "sub 58%", "33% 58%", "-33% 58%", "0% 100%", "x", NULL } },
    { "fo:color", { "#ff0000", "#00ff00", "red", "#FFFFFF", NULL } },
    { "style:use-window-font-color", { "true", "false", NULL } },
    { "fo:text-transform", { "uppercase", "lowercase", "capitalize", "none", NULL } },
    { "fo:text-align", { "center", "end", "right", "justify", "start", "left", NULL } },
    { "fo:margin-top", { "0.2cm", "10pt", "-1cm", NULL } },
    { "fo:margin-bottom", { "0.1cm", "0pt", NULL } },
    { "fo:line-height", { "120%", "1cm", "0%", "90%", NULL } },
    { "fo:margin-left", { "1cm", "0cm", "0.5in", NULL } },
    { "fo:text-indent", { "-0.6cm", "0cm", "1cm", NULL } },
    { "style:column-width", { "3cm", "0cm", "x", "2in", NULL } },
    { "style:row-height", { "1cm", "0cm", NULL } },
    { "style:min-row-height", { "0.8cm", NULL } },
    { "draw:fill", { "solid", "none", "gradient", NULL } },
    { "draw:fill-color", { "#336699", "#000000", NULL } },
    { "fo:background-color", { "#eeeeee", "transparent", "#202020", NULL } },
    { "draw:textarea-vertical-align", { "middle", "bottom", "top", NULL } },
    { "style:vertical-align", { "middle", "bottom", NULL } },
    { "fo:border", { "0.03cm solid #000000", "none", "0.5pt solid", "1pt solid #12", "#abcdef", NULL } },
    { "fo:border-bottom", { "0.1cm solid #ff0000", "none", NULL } },
};

static const gchar* prop_value(const Prop* p) {
    gint n = 0;
    while (n < 7 && p->values[n] != NULL) n++;
    return p->values[pick(n)];
}

static void props(GString* x) {
    static const gchar* const KINDS[] = { "style:text-properties", "style:paragraph-properties",
                                          "style:graphic-properties", "style:table-cell-properties" };
    gint groups = pick(3);
    for (gint g = 0; g < groups; g++) {
        g_string_append_printf(x, "<%s", ANY(KINDS));
        gint n = pick(6);
        gboolean used[G_N_ELEMENTS(PROPS)] = { FALSE };
        for (gint i = 0; i < n; i++) {
            gint k = pick(G_N_ELEMENTS(PROPS));
            if (used[k]) continue; /* an attribute given twice is not well-formed */
            used[k] = TRUE;
            const Prop* p = &PROPS[k];
            gchar* v = g_markup_escape_text(prop_value(p), -1);
            g_string_append_printf(x, " %s=\"%s\"", p->key, v);
            g_free(v);
        }
        g_string_append(x, "/>");
    }
}

static const gchar* const FAMILIES[] = { "text", "paragraph", "presentation", "table-column", "table-row", "table-cell" };
static const gchar* const NAMES[] = { "N0", "N1", "N2", "N3", "M-outline2", "M-outline3", "M-outline9" };

static void styles(GString* x) {
    g_string_append(x, "<office:font-face-decls><style:font-face style:name=\"F1\" svg:font-family=\"'Noto Sans', Arial\"/>"
                       "<style:font-face style:name=\"F2\" svg:font-family=\"OpenSymbol\"/></office:font-face-decls>");
    g_string_append(x, "<office:styles>");
    for (gsize f = 0; f < G_N_ELEMENTS(FAMILIES); f++) {
        if (pick(3) == 0) {
            g_string_append_printf(x, "<style:default-style style:family=\"%s\">", FAMILIES[f]);
            props(x);
            g_string_append(x, "</style:default-style>");
        }
    }
    if (pick(2)) {
        static const gchar* const PARTS[] = { "first-row", "last-row", "first-column", "last-column", "odd-rows",
                                              "odd-columns", "body" };
        g_string_append(x, "<table:table-template table:name=\"TT\">");
        for (gsize i = 0; i < G_N_ELEMENTS(PARTS); i++) {
            if (pick(2)) g_string_append_printf(x, "<table:%s table:style-name=\"%s\"/>", PARTS[i], NAMES[pick(4)]);
        }
        g_string_append(x, "</table:table-template>");
    }
    g_string_append(x, "</office:styles><office:automatic-styles>");
    gint n = 4 + pick(16);
    for (gint i = 0; i < n; i++) {
        const gchar* family = ANY(FAMILIES);
        g_string_append_printf(x, "<style:style style:name=\"%s\" style:family=\"%s\"", ANY(NAMES), family);
        if (pick(3) == 0) g_string_append_printf(x, " style:parent-style-name=\"%s\"", ANY(NAMES));
        g_string_append(x, ">");
        props(x);
        g_string_append(x, "</style:style>");
    }
    for (gint l = 0; l < 3; l++) {
        if (pick(4) == 0) continue;
        g_string_append_printf(x, "<text:list-style style:name=\"L%d\">", l);
        gint levels = pick(6);
        for (gint k = 0; k < levels; k++) {
            gint level = pick(8) == 0 ? pick(13) : 1 + pick(4);
            gint kind = pick(3);
            const gchar* tag = kind == 0 ? "text:list-level-style-bullet" : kind == 1 ? "text:list-level-style-number"
                                                                                       : "text:list-level-style-image";
            g_string_append_printf(x, "<%s text:level=\"%d\"", tag, level);
            if (kind == 0 && pick(5) != 0) {
                static const gchar* const B[] = { "\xe2\x97\x8f", "-", "", "\xe2\x80\x93" };
                g_string_append_printf(x, " text:bullet-char=\"%s\"", ANY(B));
            }
            if (kind == 1) {
                static const gchar* const F[] = { "1", "a", "A", "i", "I", "" };
                g_string_append_printf(x, " style:num-format=\"%s\"", ANY(F));
                if (pick(2)) g_string_append_printf(x, " text:start-value=\"%d\"", pick(5) - 1);
            }
            if (pick(2)) g_string_append(x, " style:num-suffix=\".\"");
            if (pick(3) == 0) g_string_append(x, " style:num-prefix=\"(\"");
            g_string_append(x, ">");
            if (pick(4) != 0) {
                g_string_append_printf(x, "<style:list-level-properties text:space-before=\"%s\" text:min-label-width=\"%s\"",
                                       pick(2) ? "0.5cm" : "0cm", pick(2) ? "0.6cm" : "0cm");
                if (pick(3) == 0) {
                    g_string_append(x, " text:list-level-position-and-space-mode=\"label-alignment\">"
                                       "<style:list-level-label-alignment fo:margin-left=\"1.2cm\" fo:text-indent=\"-0.6cm\"/>"
                                       "</style:list-level-properties>");
                } else {
                    g_string_append(x, "/>");
                }
            }
            if (pick(2)) {
                static const gchar* const BF[] = { "OpenSymbol", "StarSymbol", "Wingdings", "opensymbol" };
                g_string_append_printf(x, "<style:text-properties fo:font-family=\"%s\" fo:font-size=\"%s\" %s/>", ANY(BF),
                                       pick(2) ? "75%" : "12pt",
                                       pick(2) ? "fo:color=\"#ff0000\"" : "style:use-window-font-color=\"true\"");
            }
            g_string_append_printf(x, "</%s>", tag);
        }
        g_string_append(x, "</text:list-style>");
    }
    g_string_append(x, "</office:automatic-styles>");
}

static void inline_content(GString* x, gint depth) {
    gint n = pick(6);
    for (gint i = 0; i < n; i++) {
        switch (depth > 3 ? 0 : pick(14)) {
        case 0: case 1: case 2: {
            static const gchar* const T[] = { "Hello", "  two  spaces ", "tab\there", "line\nend", "Caf\xc3\xa9",
                                              "&amp; &lt;x&gt;", " ", "\xc3\x9f\xc3\xa9", "cr&#13;here&#13;" };
            g_string_append(x, ANY(T));
            break;
        }
        case 3: case 4:
            g_string_append_printf(x, "<text:span text:style-name=\"%s\">", ANY(NAMES));
            inline_content(x, depth + 1);
            g_string_append(x, "</text:span>");
            break;
        case 5: {
            static const gchar* const C[] = { "", " text:c=\"3\"", " text:c=\"0\"", " text:c=\"500\"", " text:c=\"x\"" };
            g_string_append_printf(x, "<text:s%s/>", ANY(C));
            break;
        }
        case 6: g_string_append(x, "<text:tab/>"); break;
        case 7: g_string_append(x, "<text:line-break/>"); break;
        case 8: g_string_append(x, "<text:page-number>9</text:page-number>"); break;
        case 9: {
            static const gchar* const F[] = { "<presentation:footer/>", "<presentation:date-time/>", "<presentation:header/>" };
            g_string_append(x, ANY(F));
            break;
        }
        case 10: {
            static const gchar* const S[] = { "<text:note><text:p>note</text:p></text:note>",
                                              "<office:annotation><text:p>c</text:p></office:annotation>",
                                              "<office:annotation-end/>", "<text:bookmark-ref>ref</text:bookmark-ref>" };
            g_string_append(x, ANY(S));
            break;
        }
        default:
            g_string_append(x, "<text:a xlink:href=\"x\">");
            inline_content(x, depth + 1);
            g_string_append(x, "</text:a>");
            break;
        }
    }
}

static void block(GString* x, gint depth);

static void paragraph(GString* x) {
    const gchar* tag = pick(5) == 0 ? "text:h" : "text:p";
    g_string_append_printf(x, "<%s", tag);
    if (pick(3) != 0) g_string_append_printf(x, " text:style-name=\"%s\"", ANY(NAMES));
    g_string_append(x, ">");
    inline_content(x, 0);
    g_string_append_printf(x, "</%s>", tag);
}

static void list(GString* x, gint depth) {
    g_string_append(x, "<text:list");
    if (pick(2)) g_string_append_printf(x, " text:style-name=\"L%d\"", pick(4));
    if (pick(5) == 0) g_string_append(x, " text:continue-numbering=\"true\"");
    if (pick(8) == 0) g_string_append(x, " text:continue-list=\"x\"");
    g_string_append(x, ">");
    gint n = pick(5);
    for (gint i = 0; i < n; i++) {
        gint k = pick(10);
        const gchar* tag = k == 0 ? "text:list-header" : k == 1 ? "text:junk" : "text:list-item";
        g_string_append_printf(x, "<%s", tag);
        if (pick(6) == 0) g_string_append_printf(x, " text:start-value=\"%d\"", pick(12) - 1);
        g_string_append(x, ">");
        block(x, depth + 1);
        g_string_append_printf(x, "</%s>", tag);
    }
    g_string_append(x, "</text:list>");
}

static void block(GString* x, gint depth) {
    gint n = 1 + pick(3);
    for (gint i = 0; i < n; i++) {
        if (depth < 11 && pick(depth < 3 ? 3 : 5) == 0) list(x, depth);
        else paragraph(x);
    }
}

static void table(GString* x) {
    static const gchar* const FLAGS[] = { "first-row", "last-row", "first-column", "last-column", "banding-rows",
                                          "banding-columns" };
    g_string_append(x, "<table:table");
    if (pick(2)) g_string_append(x, " table:template-name=\"TT\"");
    for (gsize i = 0; i < G_N_ELEMENTS(FLAGS); i++) {
        if (pick(2)) g_string_append_printf(x, " table:use-%s-styles=\"true\"", FLAGS[i]);
    }
    g_string_append(x, ">");
    gboolean group = pick(3) == 0;
    if (group) g_string_append(x, "<table:table-columns>");
    gint cols = pick(5);
    for (gint c = 0; c < cols; c++) {
        g_string_append(x, "<table:table-column");
        if (pick(2)) g_string_append_printf(x, " table:style-name=\"%s\"", ANY(NAMES));
        if (pick(4) == 0) g_string_append_printf(x, " table:number-columns-repeated=\"%d\"", pick(8) == 0 ? 100 : pick(4));
        if (pick(4) == 0) g_string_append_printf(x, " table:default-cell-style-name=\"%s\"", ANY(NAMES));
        g_string_append(x, "/>");
    }
    if (group) g_string_append(x, "</table:table-columns>");
    gint rows = pick(5);
    for (gint r = 0; r < rows; r++) {
        const gchar* group_tag = pick(5) != 0 ? NULL : pick(2) ? "table:table-header-rows" : "table:table-rows";
        if (group_tag != NULL) g_string_append_printf(x, "<%s>", group_tag);
        g_string_append(x, "<table:table-row");
        if (pick(2)) g_string_append_printf(x, " table:style-name=\"%s\"", ANY(NAMES));
        if (pick(5) == 0) g_string_append_printf(x, " table:number-rows-repeated=\"%d\"", pick(10) == 0 ? 300 : pick(4));
        if (pick(4) == 0) g_string_append_printf(x, " table:default-cell-style-name=\"%s\"", ANY(NAMES));
        g_string_append(x, ">");
        gint cells = pick(6);
        for (gint c = 0; c < cells; c++) {
            if (pick(5) == 0) {
                g_string_append(x, "<table:covered-table-cell/>");
                continue;
            }
            if (pick(12) == 0) {
                g_string_append(x, "<text:p>stray</text:p>");
                continue;
            }
            g_string_append(x, "<table:table-cell");
            if (pick(2)) g_string_append_printf(x, " table:style-name=\"%s\"", ANY(NAMES));
            if (pick(5) == 0) g_string_append_printf(x, " table:number-columns-repeated=\"%d\"", pick(10) == 0 ? 70 : pick(3));
            if (pick(4) == 0) g_string_append_printf(x, " table:number-columns-spanned=\"%d\"", pick(5));
            if (pick(4) == 0) g_string_append_printf(x, " table:number-rows-spanned=\"%d\"", pick(5));
            g_string_append(x, ">");
            if (pick(3) != 0) block(x, 8);
            g_string_append(x, "</table:table-cell>");
        }
        g_string_append(x, "</table:table-row>");
        if (group_tag != NULL) g_string_append_printf(x, "</%s>", group_tag);
    }
    g_string_append(x, "</table:table>");
}

static gchar* random_document(void) {
    GString* x = g_string_new("<office:document-content>");
    styles(x);
    g_string_append(x, "<office:body><office:presentation><draw:page>");
    gint frames = 1 + pick(4);
    for (gint f = 0; f < frames; f++) {
        g_string_append(x, "<draw:frame>");
        if (pick(3) == 0) {
            table(x);
        } else {
            g_string_append(x, "<draw:text-box>");
            block(x, 0);
            g_string_append(x, "</draw:text-box>");
        }
        g_string_append(x, "</draw:frame>");
    }
    g_string_append(x, "</draw:page></office:presentation></office:body></office:document-content>");
    return g_string_free(x, FALSE);
}

/* ---- comparison ---- */

static void random_context(OdpTextContext* ctx, const OdpStyles* styles) {
    memset(ctx, 0, sizeof *ctx);
    ctx->styles = styles;
    static const gchar* const BASE_FAMILIES[] = { "presentation", "paragraph", "graphic" };
    gint n = pick(3);
    for (gint i = 0; i < n; i++) odp_cascade_add(&ctx->base, styles, ANY(BASE_FAMILIES), ANY(NAMES));
    if (pick(3) == 0) odp_cascade_add_default(&ctx->base, styles, "presentation");
    ctx->outline_prefix = pick(3) == 0 ? "M-outline" : NULL;
    static const gchar* const L[] = { "L0", "L1", "L2", "L3" };
    ctx->list = pick(2) ? odp_styles_list(styles, ANY(L)) : NULL;
    ctx->page_number = (guint)pick(30);
    static const gchar* const FIELDS[] = { NULL, "", "Footer  text", "12/05/2026" };
    ctx->footer = ANY(FIELDS);
    ctx->date_time = ANY(FIELDS);
    ctx->header = ANY(FIELDS);
    static const guint32 BG[] = { 0xFFFFFF, 0x000000, 0x336699, 0x808080, 0x7F7F7F };
    ctx->background = ANY(BG);
    ctx->default_size = pick(3) == 0 ? 24 : 0;
}

static void walk(gint round, const OdpNode* n, const OdpStyles* styles) {
    if (n->name == NULL) return;
    if (odp_node_is(n, "draw:text-box") || odp_node_is(n, "text:list-item") || pick(30) == 0) {
        OdpTextContext ctx;
        random_context(&ctx, styles);
        GPtrArray* pc = g_ptr_array_new_with_free_func((GDestroyNotify)slide_paragraph_free);
        GPtrArray* pr = g_ptr_array_new_with_free_func((GDestroyNotify)slide_paragraph_free);
        c_odp_text_paragraphs(&ctx, n, pc);
        odp_text_paragraphs(&ctx, n, pr);
        same("paragraphs", round, paras_text(pc, TRUE), paras_text(pr, FALSE));
    }
    if (odp_node_is(n, "table:table")) {
        OdpTextContext ctx;
        random_context(&ctx, styles);
        gdouble w = pick(2) ? 400 : 0, h = pick(2) ? 300 : 120;
        same("table", round, table_text(c_odp_text_table(&ctx, n, w, h), TRUE), table_text(odp_text_table(&ctx, n, w, h), FALSE));
    }
    for (guint i = 0; i < n->children->len; i++) walk(round, n->children->pdata[i], styles);
}

static void fixture(const gchar* path) {
    ZipReader* zip = zip_reader_open(path, NULL);
    if (zip == NULL) return;
    OdpNode* st = odp_node_parse(zip, "styles.xml", 64 << 20, TRUE, NULL);
    OdpNode* content = odp_node_parse(zip, "content.xml", 64 << 20, FALSE, NULL);
    OdpStyles* styles = odp_styles_new();
    odp_styles_add(styles, st);
    odp_styles_add(styles, content);
    for (gint k = 0; k < 20 && content != NULL; k++) walk(-1, content, styles);
    odp_styles_free(styles);
    if (st != NULL) odp_node_free(st);
    if (content != NULL) odp_node_free(content);
    zip_reader_free(zip);
}

int main(int argc, char** argv) {
    if (argc < 3) {
        fprintf(stderr, "usage: %s <rounds> <seed> [.odp files...]\n", argv[0]);
        return 2;
    }
    gint rounds = atoi(argv[1]);
    rnd = g_rand_new_with_seed((guint32)strtoul(argv[2], NULL, 10));
    for (gint i = 3; i < argc; i++) fixture(argv[i]);
    gint bad = 0;
    for (gint round = 0; round < rounds; round++) {
        gchar* xml = random_document();
        GError* error = NULL;
        OdpNode* root = odp_node_parse_text(xml, -1, &error);
        if (root == NULL) {
            if (bad++ < 3) fprintf(stderr, "not parsed (round %d): %s\n", round, error != NULL ? error->message : "?");
            g_clear_error(&error);
            g_free(xml);
            continue;
        }
        OdpStyles* styles = odp_styles_new();
        odp_styles_add(styles, root);
        walk(round, root, styles);
        odp_styles_free(styles);
        odp_node_free(root);
        g_free(xml);
    }
    printf("%d rounds, %ld checks, %d differences\n", rounds, checks, failures);
    if (g_getenv("DIFF_VERBOSE") != NULL) {
        printf("documents not parsed %d, paragraphs %ld (with a label %ld), tables %ld\n", bad, seen_paras, seen_bullets,
               seen_tables);
    }
    return failures == 0 ? 0 : 1;
}
