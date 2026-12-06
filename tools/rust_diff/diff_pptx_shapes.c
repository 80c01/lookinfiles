/* Differential test of pptx_shapes (tools/rust_difftest.sh src/office/pptx_shapes.c):
 * the old C (c_*) and the Rust read the same random PowerPoint parts.
 *
 * Parts: themes (colour schemes with srgbClr / sysClr, good or bad
 * values, fonts with empty faces, twice, out of their scheme) and shape
 * trees of masters, layouts, slides and notes: colour maps, showMasterSp,
 * backgrounds (solid, gradient stops, pictures by relationship, bgRef),
 * master text styles, shapes (sp, pic, cxnSp, graphicFrame) in nested
 * groups with child spaces, placeholders, transforms, preset and custom
 * geometry (paths with moves, lines, curves of 1 to 5 points, closes),
 * fills, outlines, gradients, style references, every colour kind with
 * every modifier (values empty, negative, huge, NaN), body properties,
 * list styles, paragraphs with levels, spacing, bullets, runs, fields,
 * breaks, end properties and text with entities, tables (grids, rows past
 * 512, spans, merges, cell fills and anchors), charts and diagrams;
 * mc:Fallback, extLst and notesStyle content; nesting past 96; broken
 * XML; missing parts. The fixtures' parts too. Compared: every field of
 * the theme and of the trees (shapes, paragraphs, runs, level styles,
 * tables, pictures by checksum), pptx_theme_font(), and pptx_tint(),
 * pptx_ls_merge(), pptx_body_merge() on random values.
 *
 * usage: run <rounds> <seed> [fixtures.pptx...] */
#include "office/pptx_shapes.h"
#include "office/pptx_shapes_private.h"
#include "formats/zip_reader.h"
#include "office/slide_render.h"

#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "../../tests/zip_builder.h"

PptxTheme* c_pptx_theme_read(ZipReader* zip, const gchar* part);
void c_pptx_theme_free(PptxTheme* theme);
const gchar* c_pptx_theme_font(const PptxTheme* theme);
PptxTree* c_pptx_tree_read(ZipReader* zip, const gchar* part, const PptxTheme* theme, const PptxTree* master);
void c_pptx_tree_free(PptxTree* tree);
void c_pptx_ls_clear(LevelStyle* s);
void c_pptx_ls_merge(LevelStyle* d, const LevelStyle* s);
void c_pptx_body_merge(BodyProps* d, const BodyProps* s);
guint32 c_pptx_tint(guint32 rgb, gdouble v);

static GRand* rnd;
static gint failures;
static glong checks, shapes_seen, runs_seen, cells_seen;

static gint pick(gint n) {
    return n <= 1 ? 0 : g_rand_int_range(rnd, 0, n);
}

static gboolean chance(gint n) {
    return pick(n) == 0;
}

#define ANY(v) (v)[pick(G_N_ELEMENTS(v))]

static void same(const gchar* what, gint round, gchar* c, gchar* r) {
    checks++;
    if (g_strcmp0(c, r) != 0 && failures++ < 6) {
        /* The first differing line */
        gsize i = 0;
        while (c[i] && c[i] == r[i]) i++;
        gsize from = i > 300 ? i - 300 : 0;
        fprintf(stderr, "DIFF %s (round %d) at %zu\n--- C:\n%.900s\n--- Rust:\n%.900s\n", what, round, i, c + from, r + from);
    }
    g_free(c);
    g_free(r);
}

/* ---- random parts ---- */

static const gchar* const NUMS[] = { "0", "1", "12700", "-12700", "25000", "50000", "100000", "150000", "381000",
                                     "1e9", "-5", "", "x", "nan", "2.5", "914400", "inf", "60000" };
static const gchar* const BOOLS[] = { "0", "1", "true", "false", "", "on" };

static void attr(GString* s, const gchar* name, const gchar* const* values, gsize n) {
    if (chance(3)) return;
    g_string_append_printf(s, " %s=\"%s\"", name, values[pick((gint)n)]);
}

#define ATTR(s, name, arr) attr(s, name, arr, G_N_ELEMENTS(arr))

/* Modifiers inside hslClr (which the reader skips) change the colour read
 * before it; the old C wrote them into a hidden shape it had freed: a tree
 * has either such modifiers or hidden shapes */
static gboolean hsl_mods;

static void color(GString* s) {
    static const gchar* const SCHEMES[] = { "tx1", "bg1", "tx2", "bg2", "accent1", "accent3", "accent6", "hlink",
                                            "folHlink", "dk1", "lt2", "phClr", "" };
    static const gchar* const HEX[] = { "FF0000", "00ff00", "123456", "12345", "GGGGGG", "", "0000FF80" };
    static const gchar* const PRESETS[] = { "black", "white", "red", "green", "blue", "yellow", "gray", "orange", "pink" };
    static const gchar* const KINDS[] = { "srgbClr", "schemeClr", "sysClr", "scrgbClr", "prstClr", "hslClr" };
    gint k = pick(G_N_ELEMENTS(KINDS));
    g_string_append_printf(s, "<a:%s", KINDS[k]);
    switch (k) {
    case 0: ATTR(s, "val", HEX); break;
    case 1: ATTR(s, "val", SCHEMES); break;
    case 2: g_string_append(s, " val=\"windowText\""); ATTR(s, "lastClr", HEX); break;
    case 3: ATTR(s, "r", NUMS); ATTR(s, "g", NUMS); ATTR(s, "b", NUMS); break;
    case 4: ATTR(s, "val", PRESETS); break;
    default: g_string_append(s, " hue=\"0\""); break;
    }
    g_string_append(s, ">");
    for (gint i = k == 5 && !hsl_mods ? 0 : pick(3); i > 0; i--) {
        static const gchar* const MODS[] = { "lumMod", "lumOff", "tint", "shade", "alpha", "satMod" };
        g_string_append_printf(s, "<a:%s", ANY(MODS));
        ATTR(s, "val", NUMS);
        g_string_append(s, "/>");
    }
    g_string_append_printf(s, "</a:%s>", KINDS[k]);
}

static void fill(GString* s, gboolean grad_ok) {
    switch (pick(grad_ok ? 4 : 3)) {
    case 0: g_string_append(s, "<a:solidFill>"); color(s); g_string_append(s, "</a:solidFill>"); break;
    case 1: g_string_append(s, "<a:noFill/>"); break;
    case 2: break;
    default:
        g_string_append(s, "<a:gradFill><a:gsLst>");
        for (gint i = pick(4); i > 0; i--) {
            g_string_append(s, "<a:gs pos=\"0\">");
            color(s);
            g_string_append(s, "</a:gs>");
        }
        g_string_append(s, "</a:gsLst>");
        if (chance(2)) {
            g_string_append(s, "<a:lin");
            ATTR(s, "ang", NUMS);
            g_string_append(s, "/>");
        }
        g_string_append(s, "</a:gradFill>");
        break;
    }
}

static void text_props(GString* s, const gchar* tag) {
    static const gchar* const SIZES[] = { "1800", "2400", "4400", "0", "-100", "x", "1200.5" };
    static const gchar* const UNDER[] = { "sng", "none", "dbl" };
    static const gchar* const STRIKE[] = { "sngStrike", "noStrike" };
    static const gchar* const BASE[] = { "30000", "-25000", "0", "x" };
    g_string_append_printf(s, "<a:%s", tag);
    ATTR(s, "sz", SIZES);
    ATTR(s, "b", BOOLS);
    ATTR(s, "i", BOOLS);
    ATTR(s, "u", UNDER);
    ATTR(s, "strike", STRIKE);
    ATTR(s, "baseline", BASE);
    g_string_append(s, ">");
    if (chance(2)) fill(s, FALSE);
    if (chance(2)) {
        static const gchar* const FACES[] = { "+mj-lt", "+mn-lt", "Arial", "", "+mj-ea" };
        g_string_append(s, "<a:latin");
        ATTR(s, "typeface", FACES);
        g_string_append(s, "/>");
    }
    g_string_append_printf(s, "</a:%s>", tag);
}

static void para_props(GString* s, const gchar* tag, gboolean lvl_attr) {
    static const gchar* const ALIGNS[] = { "l", "ctr", "r", "just", "dist", "x" };
    static const gchar* const LVLS[] = { "0", "1", "4", "8", "9", "-1", "x" };
    g_string_append_printf(s, "<a:%s", tag);
    if (lvl_attr) ATTR(s, "lvl", LVLS);
    ATTR(s, "marL", NUMS);
    ATTR(s, "indent", NUMS);
    ATTR(s, "algn", ALIGNS);
    g_string_append(s, ">");
    static const gchar* const SPACES[] = { "lnSpc", "spcBef", "spcAft" };
    for (gint i = pick(3); i > 0; i--) {
        const gchar* sp = ANY(SPACES);
        g_string_append_printf(s, "<a:%s><a:%s", sp, chance(2) ? "spcPts" : "spcPct");
        ATTR(s, "val", NUMS);
        g_string_append_printf(s, "/></a:%s>", sp);
    }
    if (chance(3)) {
        g_string_append(s, "<a:buClr>");
        color(s);
        g_string_append(s, "</a:buClr>");
    }
    if (chance(3)) {
        g_string_append(s, "<a:buSzPct");
        ATTR(s, "val", NUMS);
        g_string_append(s, "/>");
    }
    if (chance(3)) {
        static const gchar* const FACES[] = { "Wingdings", "+mn-lt", "", "Symbol" };
        g_string_append(s, "<a:buFont");
        ATTR(s, "typeface", FACES);
        g_string_append(s, "/>");
    }
    switch (pick(5)) {
    case 0: g_string_append(s, "<a:buNone/>"); break;
    case 1: g_string_append(s, "<a:buChar"); { static const gchar* const C[] = { "\xe2\x80\xa2", "-", "" }; ATTR(s, "char", C); } g_string_append(s, "/>"); break;
    case 2: g_string_append(s, "<a:buAutoNum"); { static const gchar* const T[] = { "arabicPeriod", "alphaUcParenR", "romanLcPeriod" }; ATTR(s, "type", T); } g_string_append(s, "/>"); break;
    default: break;
    }
    if (chance(2)) text_props(s, "defRPr");
    if (chance(8)) g_string_append(s, "<a:latin typeface=\"Ignored\"/>");
    g_string_append_printf(s, "</a:%s>", tag);
}

static void paragraphs(GString* s) {
    for (gint i = pick(4); i > 0; i--) {
        g_string_append(s, "<a:p>");
        if (chance(2)) para_props(s, "pPr", TRUE);
        for (gint k = pick(4); k > 0; k--) {
            switch (pick(5)) {
            case 0: g_string_append(s, "<a:br>"); if (chance(2)) text_props(s, "rPr"); g_string_append(s, "</a:br>"); break;
            case 1: g_string_append(s, "<a:fld id=\"x\" type=\"slidenum\"><a:t>3</a:t></a:fld>"); break;
            default: {
                static const gchar* const TEXTS[] = { "Hello", "  padded  ", "Caf\xc3\xa9", "&amp;&lt;", "", "a\tb" };
                g_string_append(s, "<a:r>");
                if (chance(2)) text_props(s, "rPr");
                g_string_append_printf(s, "<a:t>%s</a:t>", ANY(TEXTS));
                if (chance(10)) g_string_append(s, "<a:t>again</a:t>");
                g_string_append(s, "</a:r>");
                break;
            }
            }
        }
        if (chance(3)) text_props(s, "endParaRPr");
        g_string_append(s, "</a:p>");
    }
}

static void body(GString* s) {
    g_string_append(s, "<p:txBody><a:bodyPr");
    static const gchar* const ANCH[] = { "t", "ctr", "b", "x" };
    ATTR(s, "anchor", ANCH);
    ATTR(s, "lIns", NUMS);
    ATTR(s, "tIns", NUMS);
    ATTR(s, "rIns", NUMS);
    ATTR(s, "bIns", NUMS);
    static const gchar* const WRAP[] = { "none", "square" };
    ATTR(s, "wrap", WRAP);
    g_string_append(s, ">");
    if (chance(3)) {
        g_string_append(s, "<a:normAutofit");
        ATTR(s, "fontScale", NUMS);
        g_string_append(s, "/>");
    }
    g_string_append(s, "</a:bodyPr>");
    if (chance(2)) {
        g_string_append(s, "<a:lstStyle>");
        for (gint i = pick(4); i > 0; i--) {
            gchar* tag = g_strdup_printf("lvl%dpPr", 1 + pick(10));
            para_props(s, tag, FALSE);
            g_free(tag);
        }
        g_string_append(s, "</a:lstStyle>");
    }
    paragraphs(s);
    g_string_append(s, "</p:txBody>");
}

static void xfrm(GString* s, const gchar* tag, gboolean group) {
    g_string_append_printf(s, "<a:%s", tag);
    ATTR(s, "rot", NUMS);
    ATTR(s, "flipH", BOOLS);
    ATTR(s, "flipV", BOOLS);
    g_string_append(s, ">");
    static const gchar* const PARTS[] = { "off", "ext", "chOff", "chExt" };
    for (gint i = 0; i < (group ? 4 : 2); i++) {
        if (chance(6)) continue;
        gboolean off = i == 0 || i == 2;
        g_string_append_printf(s, "<a:%s", PARTS[i]);
        ATTR(s, off ? "x" : "cx", NUMS);
        ATTR(s, off ? "y" : "cy", NUMS);
        g_string_append(s, "/>");
    }
    g_string_append_printf(s, "</a:%s>", tag);
}

static void shape(GString* s, gint depth);

static void table(GString* s) {
    g_string_append(s, "<a:tbl><a:tblPr");
    ATTR(s, "firstRow", BOOLS);
    ATTR(s, "bandRow", BOOLS);
    g_string_append(s, ">");
    if (chance(2)) g_string_append(s, "<a:tableStyleId>{x}</a:tableStyleId>");
    g_string_append(s, "</a:tblPr><a:tblGrid>");
    for (gint i = pick(4); i > 0; i--) {
        g_string_append(s, "<a:gridCol");
        ATTR(s, "w", NUMS);
        g_string_append(s, "/>");
    }
    g_string_append(s, "</a:tblGrid>");
    gint rows = chance(30) ? 520 : pick(4);
    for (gint r = 0; r < rows; r++) {
        g_string_append(s, "<a:tr");
        ATTR(s, "h", NUMS);
        g_string_append(s, ">");
        for (gint c = rows > 100 ? 1 : pick(4); c > 0; c--) {
            static const gchar* const SPANS[] = { "1", "2", "0", "100", "-3", "x", "600" };
            g_string_append(s, "<a:tc");
            ATTR(s, "gridSpan", SPANS);
            ATTR(s, "rowSpan", SPANS);
            ATTR(s, "hMerge", BOOLS);
            ATTR(s, "vMerge", BOOLS);
            g_string_append(s, ">");
            if (rows < 100) body(s);
            if (chance(2)) {
                static const gchar* const ANCH[] = { "t", "ctr", "b" };
                g_string_append(s, "<a:tcPr");
                ATTR(s, "anchor", ANCH);
                g_string_append(s, ">");
                fill(s, FALSE);
                g_string_append(s, "</a:tcPr>");
            }
            g_string_append(s, "</a:tc>");
        }
        g_string_append(s, "</a:tr>");
    }
    g_string_append(s, "</a:tbl>");
}

static void custom_path(GString* s) {
    g_string_append(s, "<a:custGeom><a:pathLst>");
    for (gint k = pick(3); k > 0; k--) {
        g_string_append(s, "<a:path");
        ATTR(s, "w", NUMS);
        ATTR(s, "h", NUMS);
        g_string_append(s, ">");
        for (gint i = pick(6); i > 0; i--) {
            static const gchar* const OPS[] = { "moveTo", "lnTo", "cubicBezTo", "close", "arcTo" };
            const gchar* op = ANY(OPS);
            if (strcmp(op, "close") == 0) {
                g_string_append(s, "<a:close/>");
                continue;
            }
            g_string_append_printf(s, "<a:%s>", op);
            for (gint n = strcmp(op, "cubicBezTo") == 0 ? 1 + pick(5) : 1; n > 0; n--) {
                g_string_append(s, "<a:pt");
                ATTR(s, "x", NUMS);
                ATTR(s, "y", NUMS);
                g_string_append(s, "/>");
            }
            g_string_append_printf(s, "</a:%s>", op);
        }
        g_string_append(s, "</a:path>");
    }
    g_string_append(s, "</a:pathLst></a:custGeom>");
}

static void shape(GString* s, gint depth) {
    static const gchar* const KINDS[] = { "sp", "sp", "pic", "cxnSp", "graphicFrame", "grpSp" };
    const gchar* kind = ANY(KINDS);
    if (depth > 3 && strcmp(kind, "grpSp") == 0) kind = "sp";
    g_string_append_printf(s, "<p:%s>", kind);
    if (strcmp(kind, "grpSp") == 0) {
        g_string_append(s, "<p:nvGrpSpPr/><p:grpSpPr>");
        xfrm(s, "xfrm", TRUE);
        g_string_append(s, "</p:grpSpPr>");
        for (gint i = pick(4); i > 0; i--) shape(s, depth + 1);
        g_string_append(s, "</p:grpSp>");
        return;
    }
    g_string_append(s, "<p:nvSpPr><p:cNvPr id=\"2\" name=\"x\"");
    if (!hsl_mods && chance(8)) g_string_append(s, " hidden=\"1\"");
    g_string_append(s, "/><p:nvPr>");
    if (chance(2)) {
        static const gchar* const TYPES[] = { "title", "ctrTitle", "body", "subTitle", "obj", "dt", "pic", "sldNum" };
        static const gchar* const IDX[] = { "0", "1", "2", "10", "-1", "x", "1e12" };
        g_string_append(s, "<p:ph");
        ATTR(s, "type", TYPES);
        ATTR(s, "idx", IDX);
        g_string_append(s, "/>");
    }
    g_string_append(s, "</p:nvPr></p:nvSpPr>");
    if (strcmp(kind, "graphicFrame") == 0) {
        xfrm(s, "xfrm", FALSE);
        static const gchar* const URIS[] = { "http://schemas.openxmlformats.org/drawingml/2006/table",
                                             "http://schemas.openxmlformats.org/drawingml/2006/chart",
                                             "http://schemas.openxmlformats.org/drawingml/2006/diagram", "" };
        g_string_append(s, "<a:graphic><a:graphicData");
        ATTR(s, "uri", URIS);
        g_string_append(s, ">");
        if (chance(2)) table(s);
        g_string_append(s, "</a:graphicData></a:graphic>");
    } else {
        if (strcmp(kind, "pic") == 0) {
            static const gchar* const RIDS[] = { "rId1", "rId2", "rId3", "rId9" };
            g_string_append(s, "<p:blipFill><a:blip");
            ATTR(s, "r:embed", RIDS);
            g_string_append(s, "/></p:blipFill>");
        }
        g_string_append(s, "<p:spPr>");
        if (chance(4) == FALSE) xfrm(s, "xfrm", FALSE);
        if (chance(3)) custom_path(s);
        else if (chance(2)) {
            static const gchar* const PRST[] = { "rect", "roundRect", "ellipse", "line", "rightArrow", "homePlate",
                                                 "flowChartDecision", "cloud", "" };
            g_string_append(s, "<a:prstGeom");
            ATTR(s, "prst", PRST);
            g_string_append(s, "/>");
        }
        fill(s, TRUE);
        if (chance(2)) {
            g_string_append(s, "<a:ln");
            ATTR(s, "w", NUMS);
            g_string_append(s, ">");
            fill(s, FALSE);
            g_string_append(s, "</a:ln>");
        }
        g_string_append(s, "</p:spPr>");
        if (chance(3)) {
            g_string_append(s, "<p:style>");
            static const gchar* const REFS[] = { "lnRef", "fillRef", "effectRef", "fontRef" };
            for (gsize i = 0; i < G_N_ELEMENTS(REFS); i++) {
                if (chance(3)) continue;
                g_string_append_printf(s, "<a:%s idx=\"1\">", REFS[i]);
                color(s);
                g_string_append_printf(s, "</a:%s>", REFS[i]);
            }
            g_string_append(s, "</p:style>");
        }
        if (strcmp(kind, "sp") == 0 && chance(4) != 0) body(s);
    }
    if (chance(10)) g_string_append(s, "<p:extLst><p:ext><a:solidFill><a:srgbClr val=\"FF00FF\"/></a:solidFill></p:ext></p:extLst>");
    g_string_append_printf(s, "</p:%s>", kind);
}

static gchar* tree_xml(void) {
    GString* s = g_string_new("<?xml version=\"1.0\"?>");
    static const gchar* const ROOTS[] = { "sldMaster", "sldLayout", "sld", "notes" };
    const gchar* root = ANY(ROOTS);
    hsl_mods = chance(2);
    g_string_append_printf(s, "<p:%s xmlns:p=\"p\" xmlns:a=\"a\" xmlns:r=\"r\" xmlns:mc=\"mc\"", root);
    ATTR(s, "showMasterSp", BOOLS);
    g_string_append(s, "><p:cSld>");
    if (chance(2)) {
        g_string_append(s, "<p:bg>");
        if (chance(3)) {
            g_string_append(s, "<p:bgRef idx=\"1001\">");
            color(s);
            g_string_append(s, "</p:bgRef>");
        } else {
            g_string_append(s, "<p:bgPr>");
            if (chance(3)) {
                static const gchar* const RIDS[] = { "rId1", "rId2", "rId9" };
                g_string_append(s, "<a:blipFill><a:blip");
                ATTR(s, "r:embed", RIDS);
                g_string_append(s, "/></a:blipFill>");
            } else {
                fill(s, TRUE);
            }
            g_string_append(s, "</p:bgPr>");
        }
        g_string_append(s, "</p:bg>");
    }
    g_string_append(s, "<p:spTree>");
    for (gint i = pick(6); i > 0; i--) {
        shape(s, 0);
        if (chance(10)) {
            g_string_append(s, "<mc:AlternateContent><mc:Choice>");
            shape(s, 3);
            g_string_append(s, "</mc:Choice><mc:Fallback>");
            shape(s, 3);
            g_string_append(s, "</mc:Fallback></mc:AlternateContent>");
        }
    }
    g_string_append(s, "</p:spTree></p:cSld>");
    if (chance(2)) {
        g_string_append(s, "<p:clrMap");
        static const gchar* const MAPS[] = { "tx1", "bg1", "tx2", "bg2" };
        static const gchar* const TARGETS[] = { "dk1", "lt1", "dk2", "lt2", "accent2", "bogus" };
        for (gsize i = 0; i < G_N_ELEMENTS(MAPS); i++) {
            if (chance(4)) continue;
            g_string_append_printf(s, " %s=\"%s\"", MAPS[i], ANY(TARGETS));
        }
        g_string_append(s, "/>");
    }
    if (chance(2)) {
        g_string_append(s, "<p:txStyles>");
        static const gchar* const STYLES[] = { "titleStyle", "bodyStyle", "otherStyle" };
        for (gsize k = 0; k < 3; k++) {
            if (chance(3)) continue;
            g_string_append_printf(s, "<p:%s>", STYLES[k]);
            for (gint i = pick(4); i > 0; i--) {
                gchar* tag = g_strdup_printf("lvl%dpPr", 1 + pick(9));
                para_props(s, tag, FALSE);
                g_free(tag);
            }
            g_string_append_printf(s, "</p:%s>", STYLES[k]);
        }
        g_string_append(s, "</p:txStyles>");
    }
    if (chance(10)) {
        g_string_append(s, "<p:notesStyle>");
        para_props(s, "lvl1pPr", FALSE);
        g_string_append(s, "</p:notesStyle>");
    }
    if (chance(10)) {
        /* A shape around the 96 levels kept */
        gint n = 88 + pick(12);
        for (gint i = 0; i < n; i++) g_string_append(s, "<p:x>");
        shape(s, 3);
        for (gint i = 0; i < n; i++) g_string_append(s, "</p:x>");
    }
    g_string_append_printf(s, "</p:%s>", root);
    if (chance(30)) g_string_truncate(s, (gsize)pick((gint)s->len));
    return g_string_free(s, FALSE);
}

static gchar* theme_xml(void) {
    GString* s = g_string_new("<a:theme xmlns:a=\"a\"><a:themeElements><a:clrScheme name=\"x\">");
    static const gchar* const NAMES[] = { "dk1", "lt1", "dk2", "lt2", "accent1", "accent2", "accent3", "accent4",
                                          "accent5", "accent6", "hlink", "folHlink", "other" };
    static const gchar* const HEX[] = { "FF0000", "00ff00", "123456", "12345", "" };
    for (gint i = pick(14); i > 0; i--) {
        const gchar* n = ANY(NAMES);
        g_string_append_printf(s, "<a:%s>", n);
        if (chance(2)) g_string_append_printf(s, "<a:srgbClr val=\"%s\"/>", ANY(HEX));
        else g_string_append_printf(s, "<a:sysClr val=\"window\" lastClr=\"%s\"/>", ANY(HEX));
        g_string_append_printf(s, "</a:%s>", n);
    }
    if (chance(4)) g_string_append(s, "<a:srgbClr val=\"ABCDEF\"/>");
    g_string_append(s, "</a:clrScheme><a:fontScheme>");
    static const gchar* const FACES[] = { "Aptos", "", "Georgia", "Arial Black" };
    for (gint i = pick(4); i > 0; i--) {
        const gchar* f = chance(2) ? "majorFont" : "minorFont";
        g_string_append_printf(s, "<a:%s><a:latin typeface=\"%s\"/><a:latin typeface=\"%s\"/></a:%s>", f, ANY(FACES), ANY(FACES), f);
    }
    if (chance(4)) g_string_append(s, "<a:latin typeface=\"Outside\"/>");
    g_string_append(s, "</a:fontScheme></a:themeElements></a:theme>");
    if (chance(20)) g_string_truncate(s, (gsize)pick((gint)s->len));
    return g_string_free(s, FALSE);
}

/* ---- dumps ---- */

static void dump_ls(GString* s, const LevelStyle* l) {
    g_string_append_printf(s, "{%x %a %a %d %a %d%d%d%d %d %x [%s] [%s] [%s] %x %a %a %a %a}", l->set, l->marl, l->indent,
                           l->align, l->size, l->bold, l->italic, l->underline, l->strike, l->baseline, l->color,
                           l->font ? l->font : "-", l->bullet ? l->bullet : "-", l->bullet_font ? l->bullet_font : "-",
                           l->bullet_color, l->bullet_scale, l->before, l->after, l->line);
}

static void dump_paras(GString* s, GPtrArray* paras) {
    for (guint i = 0; paras != NULL && i < paras->len; i++) {
        RawPara* p = paras->pdata[i];
        g_string_append_printf(s, "  para %d ", p->lvl);
        dump_ls(s, &p->ppr);
        dump_ls(s, &p->end);
        g_string_append_c(s, '\n');
        for (guint k = 0; k < p->runs->len; k++) {
            RawRun* r = p->runs->pdata[k];
            runs_seen++;
            g_string_append_printf(s, "   run [%s] ", r->text ? r->text : "(br)");
            dump_ls(s, &r->rpr);
            g_string_append_c(s, '\n');
        }
    }
}

static gchar* bytes_sum(GBytes* b) {
    return b != NULL ? g_compute_checksum_for_bytes(G_CHECKSUM_SHA1, b) : g_strdup("-");
}

static gchar* tree_string(const PptxTree* t) {
    GString* s = g_string_new(NULL);
    g_string_append_printf(s, "bg %d %x %x show %d map", t->has_bg, t->bg, t->bg_end, t->show_master_sp);
    for (gint i = 0; i < C_COUNT; i++) g_string_append_printf(s, " %d", t->clr_map[i]);
    gchar* sum = bytes_sum(t->bg_picture);
    g_string_append_printf(s, " pic %s\n", sum);
    g_free(sum);
    for (gint k = 0; k < 3; k++) {
        for (gint i = 0; i < MAX_LEVELS; i++) {
            if (t->styles[k][i].set == 0 && t->styles[k][i].font == NULL && t->styles[k][i].bullet == NULL &&
                t->styles[k][i].bullet_font == NULL) continue;
            g_string_append_printf(s, "style %d %d ", k, i);
            dump_ls(s, &t->styles[k][i]);
            g_string_append_c(s, '\n');
        }
    }
    for (guint i = 0; i < t->shapes->len; i++) {
        PShape* p = t->shapes->pdata[i];
        SlideShape* sh = p->shape;
        shapes_seen++;
        g_string_append_printf(s, "shape xfrm %d fill %d line %d refs %x %x %x ph %d [%s] %d hidden %d label %s\n",
                               p->has_xfrm, p->fill_set, p->line_set, p->ref_fill, p->ref_line, p->ref_font, p->is_ph,
                               p->ph_type ? p->ph_type : "-", p->ph_idx, p->hidden, p->label ? p->label : "-");
        sum = bytes_sum(sh->picture);
        g_string_append_printf(s, " geo %a %a %a %a rot %a flip %d %d g %d pw %a %a fill %x %x ang %a line %x %a pic %s\n",
                               sh->x, sh->y, sh->w, sh->h, sh->rotation, sh->flip_h, sh->flip_v, sh->geometry,
                               sh->path_w, sh->path_h, sh->fill, sh->fill_end, sh->gradient_angle, sh->line,
                               sh->line_width, sum);
        g_free(sum);
        for (guint k = 0; sh->path != NULL && k < sh->path->len; k++) {
            SlidePathStep* st = &g_array_index(sh->path, SlidePathStep, k);
            g_string_append_printf(s, " step %d %a,%a %a,%a %a,%a\n", st->op, st->x[0], st->y[0], st->x[1], st->y[1],
                                   st->x[2], st->y[2]);
        }
        const BodyProps* b = &p->body;
        g_string_append_printf(s, " body %x %d %a %a %a %a %d %a\n", b->set, b->anchor, b->left, b->top, b->right,
                               b->bottom, b->no_wrap, b->font_scale);
        for (gint l = 0; l < MAX_LEVELS; l++) {
            if (p->lst[l].set == 0 && p->lst[l].font == NULL) continue;
            g_string_append_printf(s, " lst %d ", l);
            dump_ls(s, &p->lst[l]);
            g_string_append_c(s, '\n');
        }
        dump_paras(s, p->paras);
        if (p->grid != NULL) {
            g_string_append_printf(s, " table %d %d %d grid", p->table_styled, p->first_row, p->band_rows);
            for (guint k = 0; k < p->grid->len; k++) g_string_append_printf(s, " %a", g_array_index(p->grid, gdouble, k));
            g_string_append(s, " heights");
            for (guint k = 0; k < p->heights->len; k++) g_string_append_printf(s, " %a", g_array_index(p->heights, gdouble, k));
            g_string_append_c(s, '\n');
            for (guint r = 0; r < p->rows->len; r++) {
                GPtrArray* row = p->rows->pdata[r];
                g_string_append_printf(s, " row %u:", r);
                for (guint c = 0; c < row->len; c++) {
                    RawCell* cell = row->pdata[c];
                    cells_seen++;
                    g_string_append_printf(s, " [%x %u %u %d %d]", cell->fill, cell->col_span, cell->row_span,
                                           cell->merged, cell->anchor);
                    dump_paras(s, cell->paras);
                }
                g_string_append_c(s, '\n');
            }
        }
    }
    return g_string_free(s, FALSE);
}

static gchar* theme_string(const PptxTheme* t, const gchar* font) {
    GString* s = g_string_new(NULL);
    for (gint i = 0; i < C_COUNT; i++) g_string_append_printf(s, "%06x ", t->colors[i]);
    g_string_append_printf(s, "[%s] [%s] font [%s]", t->major, t->minor, font ? font : "-");
    return g_string_free(s, FALSE);
}

/* ---- the trees of a zip, both ways ---- */

static void compare_zip(gint round, ZipReader* zip, const gchar* theme_part, const gchar* const* parts, gint n) {
    PptxTheme* tc = c_pptx_theme_read(zip, theme_part);
    PptxTheme* tr = pptx_theme_read(zip, theme_part);
    same("theme", round, theme_string(tc, c_pptx_theme_font(tc)), theme_string(tr, pptx_theme_font(tr)));
    PptxTree* mc = NULL;
    PptxTree* mr = NULL;
    for (gint i = 0; i < n; i++) {
        /* The first part is the master of the others */
        PptxTree* c = c_pptx_tree_read(zip, parts[i], tc, mc);
        PptxTree* r = pptx_tree_read(zip, parts[i], tr, mr);
        gchar* what = g_strdup_printf("tree %s", parts[i]);
        same(what, round, tree_string(c), tree_string(r));
        g_free(what);
        if (i == 0) {
            mc = c;
            mr = r;
        } else {
            c_pptx_tree_free(c);
            pptx_tree_free(r);
        }
    }
    c_pptx_tree_free(mc);
    pptx_tree_free(mr);
    c_pptx_theme_free(tc);
    pptx_theme_free(tr);
}

static void random_ls(LevelStyle* l) {
    static const gchar* const STRS[] = { NULL, "Calibri", "#arabicPeriod", "" };
    l->set = g_rand_int(rnd) & 0x3FFFF;
    l->marl = pick(100);
    l->indent = -pick(50);
    l->align = pick(4);
    l->size = pick(60);
    l->bold = pick(2);
    l->italic = pick(2);
    l->underline = pick(2);
    l->strike = pick(2);
    l->baseline = pick(3) - 1;
    l->color = g_rand_int(rnd) & 0xFFFFFF;
    l->font = g_strdup(ANY(STRS));
    l->bullet = g_strdup(ANY(STRS));
    l->bullet_font = g_strdup(ANY(STRS));
    l->bullet_color = g_rand_int(rnd);
    l->bullet_scale = pick(200) / 100.0;
    l->before = pick(20);
    l->after = -pick(20) / 10.0;
    l->line = pick(30) / 10.0;
}

static void compare_helpers(gint round) {
    static const gdouble VS[] = { 0, 0.25, 0.5, 1, 1.5, -1, 1e300 };
    guint32 rgb = g_rand_int(rnd) & 0xFFFFFF;
    gdouble v = chance(8) ? NAN : chance(2) ? VS[pick(G_N_ELEMENTS(VS))] : g_rand_double(rnd);
    same("tint", round, g_strdup_printf("%x", c_pptx_tint(rgb, v)), g_strdup_printf("%x", pptx_tint(rgb, v)));
    LevelStyle src = { 0 }, dc = { 0 }, dr = { 0 };
    random_ls(&src);
    random_ls(&dc);
    dr = dc;
    dr.font = g_strdup(dc.font);
    dr.bullet = g_strdup(dc.bullet);
    dr.bullet_font = g_strdup(dc.bullet_font);
    c_pptx_ls_merge(&dc, &src);
    pptx_ls_merge(&dr, &src);
    GString* a = g_string_new(NULL);
    GString* b = g_string_new(NULL);
    dump_ls(a, &dc);
    dump_ls(b, &dr);
    same("ls_merge", round, g_string_free(a, FALSE), g_string_free(b, FALSE));
    c_pptx_ls_clear(&dc);
    pptx_ls_clear(&dr);
    same("ls_clear", round, g_strdup_printf("%x %p %a", dc.set, (void*)dc.font, dc.size),
         g_strdup_printf("%x %p %a", dr.set, (void*)dr.font, dr.size));
    c_pptx_ls_clear(&src);
    BodyProps bs = { g_rand_int(rnd) & 0x7F, pick(3), 1, 2, 3, 4, pick(2), 0.5 };
    BodyProps bc = { g_rand_int(rnd) & 0x7F, pick(3), 9, 8, 7, 6, pick(2), 0.9 };
    BodyProps br = bc;
    c_pptx_body_merge(&bc, &bs);
    pptx_body_merge(&br, &bs);
    same("body_merge", round, g_strdup_printf("%x %d %a %a %a %a %d %a", bc.set, bc.anchor, bc.left, bc.top, bc.right, bc.bottom, bc.no_wrap, bc.font_scale),
         g_strdup_printf("%x %d %a %a %a %a %d %a", br.set, br.anchor, br.left, br.top, br.right, br.bottom, br.no_wrap, br.font_scale));
}

static const guint8 PNG[] = { 0x89, 'P', 'N', 'G', 13, 10, 26, 10, 0, 0, 0, 13, 'I', 'H', 'D', 'R', 0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0 };

int main(int argc, char** argv) {
    if (argc < 3) {
        fprintf(stderr, "usage: %s <rounds> <seed> [fixtures...]\n", argv[0]);
        return 2;
    }
    gint rounds = atoi(argv[1]);
    rnd = g_rand_new_with_seed((guint32)strtoul(argv[2], NULL, 10));
    for (gint f = 3; f < argc; f++) {
        ZipReader* zip = zip_reader_open(argv[f], NULL);
        if (zip == NULL) continue;
        GPtrArray* parts = g_ptr_array_new_with_free_func(g_free);
        const gchar* theme = NULL;
        static const gchar* const DIRS[] = { "ppt/slideMasters/", "ppt/slideLayouts/", "ppt/slides/", "ppt/notesSlides/", "ppt/notesMasters/" };
        for (gsize d = 0; d < G_N_ELEMENTS(DIRS); d++) {
            for (guint i = 0; i < zip_reader_get_n_entries(zip); i++) {
                const gchar* name = zip_reader_get_name(zip, i);
                if (g_str_has_prefix(name, DIRS[d]) && g_str_has_suffix(name, ".xml") && strchr(name + strlen(DIRS[d]), '/') == NULL) {
                    g_ptr_array_add(parts, g_strdup(name));
                }
            }
        }
        for (guint i = 0; i < zip_reader_get_n_entries(zip); i++) {
            if (g_str_has_prefix(zip_reader_get_name(zip, i), "ppt/theme/theme")) theme = zip_reader_get_name(zip, i);
        }
        compare_zip(-1 - f, zip, theme, (const gchar* const*)parts->pdata, (gint)parts->len);
        g_ptr_array_free(parts, TRUE);
        zip_reader_free(zip);
    }
    for (gint round = 0; round < rounds; round++) {
        ZipBuilder* zb = zip_builder_new(FALSE);
        gchar* theme = theme_xml();
        if (!chance(10)) zip_builder_add(zb, "ppt/theme/theme1.xml", theme, chance(2));
        const gchar* parts[3] = { "ppt/slideMasters/slideMaster1.xml", "ppt/slideLayouts/slideLayout1.xml", "ppt/slides/slide1.xml" };
        for (gint i = 0; i < 3; i++) {
            gchar* x = tree_xml();
            if (!chance(15)) zip_builder_add(zb, parts[i], x, chance(2));
            g_free(x);
        }
        static const gchar* const RELS[] = { "ppt/slideMasters/_rels/slideMaster1.xml.rels", "ppt/slideLayouts/_rels/slideLayout1.xml.rels", "ppt/slides/_rels/slide1.xml.rels" };
        for (gint i = 0; i < 3; i++) {
            zip_builder_add(zb, RELS[i],
                            "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">"
                            "<Relationship Id=\"rId1\" Type=\"image\" Target=\"../media/a.png\"/>"
                            "<Relationship Id=\"rId2\" Type=\"image\" Target=\"../media/b.EMF\"/>"
                            "<Relationship Id=\"rId3\" Type=\"image\" Target=\"../media/missing.jpg\"/></Relationships>",
                            FALSE);
        }
        zip_builder_add_full(zb, "ppt/media/a.png", PNG, sizeof PNG, FALSE, 0);
        zip_builder_add_full(zb, "ppt/media/b.EMF", PNG, sizeof PNG, FALSE, 0);
        GBytes* bytes = zip_builder_finish(zb);
        ZipReader* zip = zip_reader_new_from_bytes(bytes, NULL);
        g_bytes_unref(bytes);
        compare_zip(round, zip, chance(10) ? NULL : "ppt/theme/theme1.xml", parts, 3);
        zip_reader_free(zip);
        g_free(theme);
        compare_helpers(round);
    }
    printf("%d rounds, %ld checks, %d differences\n", rounds, checks, failures);
    if (g_getenv("DIFF_VERBOSE") != NULL) printf("shapes %ld, runs %ld, cells %ld\n", shapes_seen, runs_seen, cells_seen);
    return failures == 0 ? 0 : 1;
}
