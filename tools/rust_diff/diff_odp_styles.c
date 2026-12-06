/* Differential test of odp_styles (tools/rust_difftest.sh src/office/odp_styles.c):
 * the old C (c_*) and the Rust read the same random OpenDocument parts.
 *
 * Documents: the four style sections in any order, twice or missing, with
 * font faces (quoted, empty, lists), styles and default styles of several
 * families with parents (cycles, unknown, chains past 16), properties
 * elements (sizes in points and percents, colours, margins, fonts, junk),
 * list styles inside properties, list styles (bullet, number and image
 * levels, levels given twice, out of range or not numbers, every number
 * format, prefixes, suffixes, starts, label positions both ways, bullet
 * fonts by face and family, sizes, colours, window colours), gradients
 * (every angle unit, styles), fill images, page layouts (every unit, bad
 * and missing sizes and margins), master pages, table templates; text with
 * paragraphs, spans, spaces, tabs, line breaks, blank runs and entities;
 * nesting past 256; broken XML. Parts read from text and from a zip
 * (missing, optional, empty). Compared: the trees (names, attributes,
 * text), odp_node_attr/child/find/is/text, the styles of two roots added
 * one after the other (fonts, lists with every level, style lists,
 * gradients, images, page sizes and margins, first master, template
 * parts), cascades of random styles with defaults (get, get_either,
 * get_explicit, font_size, append), odp_list_label() and the value
 * functions of random strings.
 *
 * usage: run <rounds> <seed> */
#include "office/odp_styles.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "../../tests/zip_builder.h"

OdpNode* c_odp_node_parse(ZipReader* zip, const gchar* part, gsize max_size, gboolean optional, GError** error);
OdpNode* c_odp_node_parse_text(const gchar* xml, gssize len, GError** error);
void c_odp_node_free(OdpNode* node);
const gchar* c_odp_node_attr(const OdpNode* node, const gchar* name);
OdpNode* c_odp_node_child(const OdpNode* node, const gchar* name);
OdpNode* c_odp_node_find(const OdpNode* node, const gchar* name);
gboolean c_odp_node_is(const OdpNode* node, const gchar* name);
gchar* c_odp_node_text(const OdpNode* node);
gdouble c_odp_length(const gchar* value, gdouble fallback);
guint32 c_odp_color(const gchar* value, guint32 fallback);
gdouble c_odp_percent(const gchar* value);
gchar* c_odp_first_family(const gchar* families);
OdpStyles* c_odp_styles_new(void);
void c_odp_styles_free(OdpStyles* styles);
void c_odp_styles_add(OdpStyles* styles, const OdpNode* root);
const gchar* c_odp_styles_font(const OdpStyles* styles, const gchar* face);
const OdpList* c_odp_styles_list(const OdpStyles* styles, const gchar* name);
const OdpList* c_odp_styles_style_list(const OdpStyles* styles, const gchar* family, const gchar* name);
gboolean c_odp_styles_page_size(const OdpStyles* styles, const gchar* master, gdouble* width, gdouble* height);
gboolean c_odp_styles_page_margins(const OdpStyles* styles, const gchar* master, gdouble margins[4]);
gchar* c_odp_list_label(const OdpListLevel* level, gint n);
const gchar* c_odp_styles_template_part(const OdpStyles* styles, const gchar* name, const gchar* part);
void c_odp_cascade_add(OdpCascade* c, const OdpStyles* styles, const gchar* family, const gchar* name);
void c_odp_cascade_add_default(OdpCascade* c, const OdpStyles* styles, const gchar* family);
void c_odp_cascade_append(OdpCascade* c, const OdpCascade* other);
const gchar* c_odp_cascade_get(const OdpCascade* c, const gchar* key);
const gchar* c_odp_cascade_get_either(const OdpCascade* c, const gchar* key, const gchar* other, gboolean* second);
const gchar* c_odp_cascade_get_explicit(const OdpCascade* c, const gchar* key);
gdouble c_odp_cascade_font_size(const OdpCascade* c, gdouble fallback);

static GRand* rnd;
static gint failures;
static glong checks, nodes_seen, lists_seen, cascade_hits;

static gint pick(gint n) {
    return n <= 1 ? 0 : g_rand_int_range(rnd, 0, n);
}

static gboolean chance(gint n) {
    return pick(n) == 0;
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

static const gchar* nz(const gchar* s) {
    return s != NULL ? s : "(NULL)";
}

/* ---- random documents ---- */

static const gchar* const FAMILIES[] = { "paragraph", "text", "graphic", "presentation", "table-cell" };
static const gchar* const LENGTHS[] = { "12pt", "2.54cm", "10mm", "1in", "16px", "2pc", "3", " 4 pt", "x", "", "-1cm",
                                        "0", "1e400cm", "5em", "120%", "50%", "0%", "-20%", "%", "nan" };
static const gchar* const COLORS[] = { "#ff0000", "#00FF00", "#12345", "#1234567", "red", "", "# 12345", "#0x1234",
                                       "#-00001", "#gggggg" };

static void attr_pick(GString* s, const gchar* name, const gchar* const* values, gint n) {
    if (chance(3)) return;
    g_string_append_printf(s, " %s=\"%s\"", name, values[pick(n)]);
}

#define ATTR(s, name, arr) attr_pick(s, name, arr, G_N_ELEMENTS(arr))

static void list_style(GString* s, gint k) {
    g_string_append(s, "<text:list-style");
    if (!chance(10)) g_string_append_printf(s, " style:name=\"L%d\"", k);
    g_string_append(s, ">");
    gint n = pick(5);
    for (gint i = 0; i < n; i++) {
        static const gchar* const KINDS[] = { "text:list-level-style-bullet", "text:list-level-style-number",
                                              "text:list-level-style-image", "text:other" };
        const gchar* kind = ANY(KINDS);
        g_string_append_printf(s, "<%s", kind);
        static const gchar* const LEVELS[] = { "1", "2", "3", "10", "0", "11", "x", "2", "1", " 3" };
        ATTR(s, "text:level", LEVELS);
        static const gchar* const BULLETS[] = { "\xe2\x80\xa2", "-", "", "\xe2\x9e\xa2" };
        ATTR(s, "text:bullet-char", BULLETS);
        static const gchar* const FORMATS[] = { "1", "a", "A", "i", "I", "", "x", "alpha" };
        ATTR(s, "style:num-format", FORMATS);
        static const gchar* const AFFIX[] = { "(", ")", ".", "" };
        ATTR(s, "style:num-prefix", AFFIX);
        ATTR(s, "style:num-suffix", AFFIX);
        static const gchar* const STARTS[] = { "1", "3", "0", "-2", "x", "27" };
        ATTR(s, "text:start-value", STARTS);
        g_string_append(s, ">");
        if (!chance(3)) {
            g_string_append(s, "<style:list-level-properties");
            ATTR(s, "text:space-before", LENGTHS);
            ATTR(s, "text:min-label-width", LENGTHS);
            if (chance(2)) g_string_append(s, " text:list-level-position-and-space-mode=\"label-alignment\"");
            g_string_append(s, ">");
            if (chance(2)) {
                g_string_append(s, "<style:list-level-label-alignment");
                ATTR(s, "fo:margin-left", LENGTHS);
                ATTR(s, "fo:text-indent", LENGTHS);
                g_string_append(s, "/>");
            }
            g_string_append(s, "</style:list-level-properties>");
        }
        if (!chance(3)) {
            g_string_append(s, "<style:text-properties");
            static const gchar* const FACES[] = { "F0", "F1", "F2", "Nope" };
            ATTR(s, "style:font-name", FACES);
            static const gchar* const FAMS[] = { "'Open Sans', Arial", "Symbol", "", "\"Q\"" };
            ATTR(s, "fo:font-family", FAMS);
            ATTR(s, "fo:font-size", LENGTHS);
            static const gchar* const WIN[] = { "true", "false" };
            ATTR(s, "style:use-window-font-color", WIN);
            ATTR(s, "fo:color", COLORS);
            g_string_append(s, "/>");
        }
        g_string_append_printf(s, "</%s>", kind);
    }
    g_string_append(s, "</text:list-style>");
}

static void props_elem(GString* s, gint k) {
    static const gchar* const PROPS[] = { "style:text-properties", "style:paragraph-properties", "style:graphic-properties",
                                          "loext:graphic-properties", "style:other" };
    const gchar* name = ANY(PROPS);
    g_string_append_printf(s, "<%s", name);
    ATTR(s, "fo:font-size", LENGTHS);
    ATTR(s, "fo:color", COLORS);
    ATTR(s, "fo:margin-left", LENGTHS);
    static const gchar* const FACES[] = { "F0", "F1", "Nope" };
    ATTR(s, "style:font-name", FACES);
    static const gchar* const FILLS[] = { "none", "solid", "gradient" };
    ATTR(s, "draw:fill", FILLS);
    ATTR(s, "style:font-size-asian", LENGTHS);
    g_string_append(s, ">");
    if (chance(4)) list_style(s, 10 + k);
    g_string_append_printf(s, "</%s>", name);
}

static void entry(GString* s, gint k, gint n) {
    switch (pick(10)) {
    case 0: {
        static const gchar* const FAMS[] = { "'Noto Sans', Arial", "\"Q\"", "", " , y", "'a'", "Liberation Serif", "'", "\"\"" };
        g_string_append(s, "<style:font-face");
        if (!chance(8)) g_string_append_printf(s, " style:name=\"F%d\"", pick(3));
        ATTR(s, "svg:font-family", FAMS);
        g_string_append(s, "/>");
        break;
    }
    case 1:
    case 2:
    case 3: {
        gboolean def = chance(5);
        g_string_append_printf(s, "<style:%s", def ? "default-style" : "style");
        if (!chance(10)) g_string_append_printf(s, " style:family=\"%s\"", ANY(FAMILIES));
        if (!chance(10)) g_string_append_printf(s, " style:name=\"S%d\"", pick(n));
        if (chance(2)) g_string_append_printf(s, " style:parent-style-name=\"S%d\"", pick(n + 1));
        g_string_append(s, ">");
        gint np = pick(3);
        for (gint i = 0; i < np; i++) props_elem(s, k);
        if (chance(10)) g_string_append(s, "text inside");
        g_string_append_printf(s, "</style:%s>", def ? "default-style" : "style");
        break;
    }
    case 4: list_style(s, pick(n)); break;
    case 5: {
        g_string_append(s, "<draw:gradient");
        if (!chance(8)) g_string_append_printf(s, " draw:name=\"G%d\"", pick(3));
        ATTR(s, "draw:start-color", COLORS);
        ATTR(s, "draw:end-color", COLORS);
        static const gchar* const ANGLES[] = { "450", "45deg", "1rad", "50grad", "x", "", "-90", "30 deg", "1.5" };
        ATTR(s, "draw:angle", ANGLES);
        static const gchar* const STYLES[] = { "linear", "axial", "radial", "ellipsoid", "" };
        ATTR(s, "draw:style", STYLES);
        g_string_append(s, "/>");
        break;
    }
    case 6:
        g_string_append_printf(s, "<draw:fill-image%s%s/>", chance(5) ? "" : " draw:name=\"I0\"",
                               chance(5) ? "" : " xlink:href=\"Pictures/a.png\"");
        break;
    case 7: {
        g_string_append(s, "<style:page-layout");
        if (!chance(8)) g_string_append_printf(s, " style:name=\"P%d\"", pick(3));
        g_string_append(s, "><style:page-layout-properties");
        ATTR(s, "fo:page-width", LENGTHS);
        ATTR(s, "fo:page-height", LENGTHS);
        ATTR(s, "fo:margin-top", LENGTHS);
        ATTR(s, "fo:margin-bottom", LENGTHS);
        ATTR(s, "fo:margin-left", LENGTHS);
        ATTR(s, "fo:margin-right", LENGTHS);
        g_string_append(s, "/></style:page-layout>");
        break;
    }
    case 8:
        g_string_append(s, "<style:master-page");
        if (!chance(8)) g_string_append_printf(s, " style:name=\"M%d\"", pick(3));
        if (!chance(4)) g_string_append_printf(s, " style:page-layout-name=\"P%d\"", pick(4));
        g_string_append(s, "><draw:frame/></style:master-page>");
        break;
    default: {
        g_string_append(s, "<table:table-template");
        if (chance(2)) g_string_append_printf(s, " table:name=\"T%d\"", pick(2));
        else if (chance(2)) g_string_append_printf(s, " text:style-name=\"T%d\"", pick(2));
        g_string_append(s, ">");
        static const gchar* const PARTS[] = { "table:first-row", "table:body", "loext:last-column", "table:odd-rows" };
        gint np = pick(4);
        for (gint i = 0; i < np; i++) {
            g_string_append_printf(s, "<%s%s/>", ANY(PARTS),
                                   chance(3) ? " text:style-name=\"C1\"" : chance(2) ? " table:style-name=\"C2\"" : "");
            if (chance(5)) g_string_append(s, " words ");
        }
        g_string_append(s, "</table:table-template>");
        break;
    }
    }
}

static void text_content(GString* s, gint depth) {
    gint n = pick(5);
    for (gint i = 0; i < n; i++) {
        switch (pick(9)) {
        case 0: g_string_append(s, "Hello"); break;
        case 1: g_string_append(s, "  "); break;
        case 2: g_string_append(s, "<text:s/>"); break;
        case 3: g_string_append(s, "<text:tab/>"); break;
        case 4: g_string_append(s, "<text:line-break/>"); break;
        case 5: g_string_append(s, "&amp;&lt;x&gt; caf\xc3\xa9"); break;
        case 6:
            if (depth < 4) {
                g_string_append_printf(s, "<text:%s>", chance(2) ? "span" : "p");
                text_content(s, depth + 1);
                g_string_append_printf(s, "</text:%s>", "p");
            }
            break;
        case 7: g_string_append(s, "\n\t"); break;
        default: g_string_append(s, "<text:h text:outline-level=\"1\">Title</text:h>"); break;
        }
    }
}

static gchar* rnd_document(gboolean content) {
    GString* s = g_string_new("<?xml version=\"1.0\"?>");
    g_string_append_printf(s, "<office:%s>\n", content ? "document-content" : "document-styles");
    static const gchar* const SECTIONS[] = { "office:font-face-decls", "office:styles", "office:automatic-styles",
                                             "office:master-styles", "office:body" };
    gint ns = 1 + pick(5);
    gint n_names = 2 + pick(5);
    for (gint i = 0; i < ns; i++) {
        const gchar* sec = ANY(SECTIONS);
        g_string_append_printf(s, "<%s>\n", sec);
        if (strcmp(sec, "office:body") == 0) {
            g_string_append(s, "<office:text><text:p>");
            text_content(s, 0);
            g_string_append(s, "</text:p>  </office:text>");
        } else {
            gint n = pick(8);
            for (gint k = 0; k < n; k++) {
                entry(s, k, n_names);
                if (chance(4)) g_string_append(s, "\n  ");
            }
        }
        g_string_append_printf(s, "</%s>", sec);
    }
    if (chance(20)) {
        /* A chain of parents longer than 16 */
        g_string_append(s, "<office:styles>");
        for (gint i = 0; i < 20; i++) {
            g_string_append_printf(s, "<style:style style:family=\"text\" style:name=\"S%d\" style:parent-style-name=\"S%d\">"
                                   "<style:text-properties fo:font-size=\"%s\"/></style:style>",
                                   i, i + 1, i == 16 ? "20pt" : "110%");
        }
        g_string_append(s, "</office:styles>");
    }
    g_string_append_printf(s, "</office:%s>", content ? "document-content" : "document-styles");
    if (chance(30)) {
        GString* deep = g_string_new("<a>");
        for (gint i = 0; i < 300; i++) g_string_append(deep, "<b>");
        g_string_free(s, TRUE);
        return g_string_free(deep, FALSE);
    }
    if (chance(30)) g_string_truncate(s, (gsize)pick((gint)s->len));
    return g_string_free(s, FALSE);
}

/* ---- dumps ---- */

static void dump_tree(GString* s, const OdpNode* n, gint depth) {
    nodes_seen++;
    if (n->name == NULL) {
        g_string_append_printf(s, "%*s\"%s\"\n", depth, "", n->text);
        return;
    }
    g_string_append_printf(s, "%*s<%s", depth, "", n->name);
    for (gint i = 0; n->attr_names != NULL && n->attr_names[i] != NULL; i++) {
        g_string_append_printf(s, " %s=%s", n->attr_names[i], n->attr_values[i]);
    }
    g_string_append_printf(s, "> %s\n", n->text != NULL ? n->text : "");
    for (guint i = 0; i < n->children->len; i++) dump_tree(s, g_ptr_array_index(n->children, i), depth + 1);
}

static gchar* tree_string(const OdpNode* n, GError* e) {
    if (n == NULL) return g_strdup_printf("NULL %s %d [%s]", e ? g_quark_to_string(e->domain) : "-", e ? e->code : -1,
                                          e ? e->message : "-");
    GString* s = g_string_new(NULL);
    dump_tree(s, n, 0);
    return g_string_free(s, FALSE);
}

typedef gchar* (*LabelFn)(const OdpListLevel*, gint);

static void dump_list(GString* s, const OdpList* l, LabelFn label) {
    if (l == NULL) {
        g_string_append(s, "(no list)\n");
        return;
    }
    lists_seen++;
    for (gint i = 0; i < ODP_LIST_LEVELS; i++) {
        const OdpListLevel* v = &l->levels[i];
        if (!v->set && v->bullet == NULL && v->num_format == NULL) continue;
        g_string_append_printf(s, " %d: %d %d [%s] [%s] [%s] [%s] %d %a %a %d %a %a [%s] %a %x", i, v->set, v->numbered,
                               nz(v->bullet), nz(v->num_format), nz(v->num_prefix), nz(v->num_suffix), v->start,
                               v->space_before, v->min_label_width, v->label_alignment, v->margin_left, v->text_indent,
                               nz(v->font), v->size_percent, v->color);
        static const gint NS[] = { -1, 0, 1, 6, 13, 26, 27, 52, 702, 703, 3999, 4000 };
        for (gsize k = 0; k < G_N_ELEMENTS(NS); k++) {
            gchar* t = label(v, NS[k]);
            g_string_append_printf(s, " {%s}", t);
            g_free(t);
        }
        g_string_append_c(s, '\n');
    }
}

typedef struct {
    gboolean rust;
} Impl;

#define CALL(r, name, ...) ((r) ? name(__VA_ARGS__) : c_##name(__VA_ARGS__))

static gint cmp_str(gconstpointer a, gconstpointer b) {
    return strcmp(*(const gchar* const*)a, *(const gchar* const*)b);
}

static GPtrArray* sorted_keys(GHashTable* t) {
    GPtrArray* keys = g_ptr_array_new();
    GHashTableIter it;
    gpointer k;
    g_hash_table_iter_init(&it, t);
    while (g_hash_table_iter_next(&it, &k, NULL)) g_ptr_array_add(keys, k);
    g_ptr_array_sort(keys, cmp_str);
    return keys;
}

static gchar* query_styles(OdpStyles* st, gboolean r, guint32 qseed) {
    GRand* q = g_rand_new_with_seed(qseed);
    GString* s = g_string_new(NULL);
    g_string_append_printf(s, "first master [%s]\n", nz(st->first_master));
    for (gint i = 0; i < 4; i++) {
        gchar* face = g_strdup_printf("F%d", i);
        g_string_append_printf(s, "font %s [%s]\n", face, nz(CALL(r, odp_styles_font, st, face)));
        g_free(face);
    }
    g_string_append_printf(s, "font NULL [%s]\n", nz(CALL(r, odp_styles_font, st, NULL)));
    LabelFn label = r ? odp_list_label : c_odp_list_label;
    for (gint i = 0; i < 16; i++) {
        gchar* name = g_strdup_printf("L%d", i < 8 ? i : i + 2);
        g_string_append_printf(s, "list %s", name);
        dump_list(s, CALL(r, odp_styles_list, st, name), label);
        g_free(name);
    }
    for (gint i = 0; i < 8; i++) {
        gchar* name = g_strdup_printf("S%d", g_rand_int_range(q, 0, 8));
        const gchar* fam = FAMILIES[g_rand_int_range(q, 0, G_N_ELEMENTS(FAMILIES))];
        g_string_append_printf(s, "style list %s/%s", fam, name);
        dump_list(s, CALL(r, odp_styles_style_list, st, fam, name), label);
        g_free(name);
    }
    GPtrArray* keys = sorted_keys(st->gradients);
    for (guint i = 0; i < keys->len; i++) {
        const OdpGradient* g = g_hash_table_lookup(st->gradients, keys->pdata[i]);
        g_string_append_printf(s, "gradient %s %x %x %a %d %d\n", (gchar*)keys->pdata[i], g->start, g->end, g->angle,
                               g->axial, g->radial);
    }
    g_ptr_array_free(keys, TRUE);
    keys = sorted_keys(st->images);
    for (guint i = 0; i < keys->len; i++) {
        g_string_append_printf(s, "image %s %s\n", (gchar*)keys->pdata[i], (gchar*)g_hash_table_lookup(st->images, keys->pdata[i]));
    }
    g_ptr_array_free(keys, TRUE);
    keys = sorted_keys(st->masters);
    for (guint i = 0; i < keys->len; i++) g_string_append_printf(s, "master %s\n", (gchar*)keys->pdata[i]);
    g_ptr_array_free(keys, TRUE);
    for (gint i = -1; i < 4; i++) {
        gchar* m = i < 0 ? NULL : g_strdup_printf("M%d", i);
        gdouble w = -7, h = -7, mg[4] = { -7, -7, -7, -7 };
        gboolean a = CALL(r, odp_styles_page_size, st, m, &w, &h);
        gboolean b = CALL(r, odp_styles_page_margins, st, m, mg);
        g_string_append_printf(s, "page %s %d %a %a %d %a %a %a %a\n", nz(m), a, w, h, b, mg[0], mg[1], mg[2], mg[3]);
        g_free(m);
    }
    static const gchar* const PARTS[] = { "first-row", "body", "last-column", "odd-rows", "none" };
    for (gint t = -1; t < 3; t++) {
        gchar* name = t < 0 ? NULL : g_strdup_printf("T%d", t);
        for (gsize p = 0; p < G_N_ELEMENTS(PARTS); p++) {
            g_string_append_printf(s, "template %s %s [%s]\n", nz(name), PARTS[p],
                                   nz(CALL(r, odp_styles_template_part, st, name, PARTS[p])));
        }
        g_free(name);
    }
    /* Cascades */
    static const gchar* const KEYS[] = { "fo:font-size", "fo:color", "fo:margin-left", "style:font-name", "draw:fill",
                                         "style:font-size-asian", "none" };
    for (gint i = 0; i < 6; i++) {
        OdpCascade c = { { 0 }, 0 }, d = { { 0 }, 0 };
        gint adds = g_rand_int_range(q, 0, 4);
        for (gint k = 0; k < adds; k++) {
            const gchar* fam = FAMILIES[g_rand_int_range(q, 0, G_N_ELEMENTS(FAMILIES))];
            gint idx = g_rand_int_range(q, -1, 20);
            gchar* name = idx < 0 ? NULL : g_strdup_printf("S%d", idx);
            CALL(r, odp_cascade_add, &c, st, fam, name);
            if (g_rand_int_range(q, 0, 3) == 0) CALL(r, odp_cascade_add_default, &c, st, fam);
            g_free(name);
        }
        if (g_rand_int_range(q, 0, 3) == 0) {
            CALL(r, odp_cascade_add, &d, st, "text", "S1");
            CALL(r, odp_cascade_append, &c, &d);
        }
        if (g_rand_int_range(q, 0, 8) == 0) {
            /* Past the cascade's capacity */
            for (gint k = 0; k < 20; k++) CALL(r, odp_cascade_add, &c, st, "text", "S0");
        }
        g_string_append_printf(s, "cascade %u:", c.n);
        cascade_hits += c.n;
        for (gsize k = 0; k < G_N_ELEMENTS(KEYS); k++) {
            const gchar* other = KEYS[(k + 1) % G_N_ELEMENTS(KEYS)];
            gboolean second = 7;
            const gchar* e = CALL(r, odp_cascade_get_either, &c, KEYS[k], other, &second);
            g_string_append_printf(s, " %s=[%s] [%s] either [%s] %d;", KEYS[k], nz(CALL(r, odp_cascade_get, &c, KEYS[k])),
                                   nz(CALL(r, odp_cascade_get_explicit, &c, KEYS[k])), nz(e), second);
        }
        g_string_append_printf(s, " size %a\n", CALL(r, odp_cascade_font_size, &c, 10));
    }
    g_rand_free(q);
    return g_string_free(s, FALSE);
}

static gchar* query_nodes(const OdpNode* root, gboolean r) {
    GString* s = g_string_new(NULL);
    static const gchar* const NAMES[] = { "office:styles", "style:style", "text:p", "text:span", "draw:frame",
                                          "office:body", "nope", "style:name", "style:family", "text:list-style" };
    for (gsize i = 0; i < G_N_ELEMENTS(NAMES); i++) {
        const OdpNode* c = CALL(r, odp_node_child, root, NAMES[i]);
        const OdpNode* f = CALL(r, odp_node_find, root, NAMES[i]);
        g_string_append_printf(s, "%s: child %s find %s is %d attr [%s] [%s]\n", NAMES[i],
                               c ? nz(c->name) : "-", f ? nz(f->name) : "-", CALL(r, odp_node_is, root, NAMES[i]),
                               nz(CALL(r, odp_node_attr, root, NAMES[i])), nz(CALL(r, odp_node_attr, f, "style:name")));
        gchar* t = CALL(r, odp_node_text, f);
        g_string_append_printf(s, "  text [%s]\n", t);
        g_free(t);
    }
    gchar* t = CALL(r, odp_node_text, root);
    g_string_append_printf(s, "root text [%s]\n", t);
    g_free(t);
    return g_string_free(s, FALSE);
}

static gchar* values(gboolean r, const gchar* v) {
    gchar* fam = CALL(r, odp_first_family, v);
    gchar* out = g_strdup_printf("%a %x %a [%s]", CALL(r, odp_length, v, -3), CALL(r, odp_color, v, 0xABCDEF),
                                 CALL(r, odp_percent, v), nz(fam));
    g_free(fam);
    return out;
}

int main(int argc, char** argv) {
    if (argc < 3) {
        fprintf(stderr, "usage: %s <rounds> <seed>\n", argv[0]);
        return 2;
    }
    gint rounds = atoi(argv[1]);
    rnd = g_rand_new_with_seed((guint32)strtoul(argv[2], NULL, 10));
    for (gint round = 0; round < rounds; round++) {
        gchar* doc1 = rnd_document(FALSE);
        gchar* doc2 = rnd_document(TRUE);
        GError* ec = NULL;
        GError* er = NULL;
        gssize len = chance(5) ? -1 : (gssize)strlen(doc1);
        OdpNode* c1 = c_odp_node_parse_text(doc1, len, &ec);
        OdpNode* r1 = odp_node_parse_text(doc1, len, &er);
        same("tree text", round, tree_string(c1, ec), tree_string(r1, er));
        g_clear_error(&ec);
        g_clear_error(&er);
        /* The second part from a zip */
        ZipBuilder* zb = zip_builder_new(FALSE);
        if (!chance(8)) zip_builder_add(zb, "content.xml", doc2, chance(2));
        if (chance(10)) zip_builder_add(zb, "empty.xml", "", FALSE);
        GBytes* bytes = zip_builder_finish(zb);
        ZipReader* zip = zip_reader_new_from_bytes(bytes, NULL);
        g_bytes_unref(bytes);
        const gchar* part = chance(10) ? "empty.xml" : "content.xml";
        gboolean optional = chance(2);
        gsize max = chance(20) ? 64 : 1 << 20;
        OdpNode* c2 = c_odp_node_parse(zip, part, max, optional, &ec);
        OdpNode* r2 = odp_node_parse(zip, part, max, optional, &er);
        same("tree zip", round, tree_string(c2, ec), tree_string(r2, er));
        g_clear_error(&ec);
        g_clear_error(&er);
        if (c1 != NULL && r1 != NULL) same("nodes", round, query_nodes(c1, FALSE), query_nodes(r1, TRUE));
        OdpStyles* sc = c_odp_styles_new();
        OdpStyles* sr = odp_styles_new();
        c_odp_styles_add(sc, c1);
        odp_styles_add(sr, r1);
        c_odp_styles_add(sc, c2);
        odp_styles_add(sr, r2);
        guint32 qseed = g_rand_int(rnd);
        same("styles", round, query_styles(sc, FALSE, qseed), query_styles(sr, TRUE, qseed));
        c_odp_styles_free(sc);
        odp_styles_free(sr);
        c_odp_node_free(c1);
        odp_node_free(r1);
        c_odp_node_free(c2);
        odp_node_free(r2);
        zip_reader_free(zip);
        g_free(doc1);
        g_free(doc2);
        const gchar* v = chance(10) ? NULL : chance(2) ? ANY(LENGTHS) : chance(2) ? ANY(COLORS)
                         : ANY(((const gchar*[]){ "'Noto Sans', Arial", "\"Q\"", "", " , y", "'a'", "'", " x ,", "45%" }));
        same("values", round, values(FALSE, v), values(TRUE, v));
    }
    printf("%d rounds, %ld checks, %d differences\n", rounds, checks, failures);
    if (g_getenv("DIFF_VERBOSE") != NULL) printf("nodes %ld, lists %ld, cascade entries %ld\n", nodes_seen, lists_seen, cascade_hits);
    return failures == 0 ? 0 : 1;
}
