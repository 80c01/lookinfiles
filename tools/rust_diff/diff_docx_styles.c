/* Differential test of docx_styles (tools/rust_difftest.sh src/office/docx_styles.c):
 * the old C (c_*) and the Rust read the same random Word parts.
 *
 * styles.xml: document defaults, styles (paragraph and character, default
 * ones, duplicate ids, names "heading N" in any case, "Title", basedOn
 * chains with cycles and past 16 links, w:outlineLvl in and out of pPr),
 * table properties that are skipped, every run and paragraph property with
 * good and bad values (on/off values, sizes, colours, highlight names,
 * shading, fonts by name and by theme, alignments, indents in every form,
 * spacing, numbering ids and levels out of range, outline levels, NaN);
 * theme1.xml with major and minor fonts (empty, twice, outside a scheme);
 * numbering.xml with abstract lists (ids twice or bad, levels out of range,
 * starts, every number format, level texts with several placeholders,
 * indents, label fonts, w:num inside a level) and lists with overrides.
 * Parts may be missing. Compared: docx_styles_para() and docx_styles_run()
 * of style ids present and not, docx_run_property() and
 * docx_para_property() of random elements with and without styles, the
 * merges and the writer conversions, and sequences of
 * docx_numbering_label() with their paragraph and label properties.
 *
 * usage: run <rounds> <seed> */
#include "office/docx_styles.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "../../tests/zip_builder.h"

void c_docx_run_props_clear(DocxRunProps* p);
void c_docx_run_props_merge(DocxRunProps* dst, const DocxRunProps* src);
void c_docx_para_props_merge(DocxParaProps* dst, const DocxParaProps* src);
void c_docx_run_props_to_run(const DocxRunProps* p, DocRun* run);
void c_docx_para_props_to_para(const DocxParaProps* p, DocPara* para);
DocxStyles* c_docx_styles_read(ZipReader* zip, const gchar* styles_part, const gchar* theme_part);
void c_docx_styles_free(DocxStyles* styles);
gboolean c_docx_run_property(const DocxStyles* styles, DocxRunProps* p, const gchar* name, const gchar** names,
                             const gchar** values);
gboolean c_docx_para_property(DocxParaProps* p, const gchar* name, const gchar** names, const gchar** values);
void c_docx_styles_para(const DocxStyles* styles, const gchar* para_style, DocxParaProps* out);
void c_docx_styles_run(const DocxStyles* styles, const gchar* para_style, const gchar* run_style, DocxRunProps* out);
DocxNumbering* c_docx_numbering_read(ZipReader* zip, const gchar* part, const DocxStyles* styles);
void c_docx_numbering_free(DocxNumbering* num);
gchar* c_docx_numbering_label(DocxNumbering* num, gint num_id, gint ilvl, DocxParaProps* para,
                              DocxRunProps* label_run);

static GRand* rnd;
static gint failures;
static glong checks, labels_seen, fonts_seen, headings_seen;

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

static void dump_run(GString* s, const DocxRunProps* p) {
    g_string_append_printf(s, "run %x %d%d%d%d%d%d %d %a %x %x [%s]\n", p->set, p->bold, p->italic, p->underline,
                           p->strike, p->caps, p->hidden, p->vert, p->size, p->color, p->highlight,
                           p->font ? p->font : "(NULL)");
    if (p->font != NULL) fonts_seen++;
}

static void dump_para(GString* s, const DocxParaProps* p) {
    g_string_append_printf(s, "para %x %d %a %a %a %a %a %d %d %d %d\n", p->set, p->align, p->left, p->right, p->first,
                           p->before, p->after, p->num_id, p->ilvl, p->page_break_before, p->outline);
    if (p->outline > 0) headings_seen++;
}

/* ---- random XML ---- */

static const gchar* const NUMS[] = { "0", "1", "24", "-3", "1.5", "720", "-360", "1e9", "nan", "x", "", "12pt",
                                     "8", "9", "20", "2147483648", " 7" };

static void rpr_elem(GString* s) {
    switch (pick(16)) {
    case 0: g_string_append_printf(s, "<w:b%s/>", ANY(((const gchar*[]){ "", " w:val=\"0\"", " w:val=\"false\"", " w:val=\"off\"", " w:val=\"1\"", " w:val=\"true\"" }))); break;
    case 1: g_string_append_printf(s, "<w:i%s/>", ANY(((const gchar*[]){ "", " w:val=\"0\"", " w:val=\"on\"" }))); break;
    case 2: g_string_append_printf(s, "<w:u%s/>", ANY(((const gchar*[]){ "", " w:val=\"none\"", " w:val=\"single\"" }))); break;
    case 3: g_string_append_printf(s, "<w:%s%s/>", ANY(((const gchar*[]){ "strike", "dstrike", "caps", "smallCaps", "vanish", "webHidden" })), chance(3) ? " w:val=\"0\"" : ""); break;
    case 4: g_string_append_printf(s, "<w:vertAlign%s/>", ANY(((const gchar*[]){ "", " w:val=\"superscript\"", " w:val=\"subscript\"", " w:val=\"baseline\"" }))); break;
    case 5: g_string_append_printf(s, "<w:sz w:val=\"%s\"/>", ANY(NUMS)); break;
    case 6: g_string_append(s, "<w:sz/>"); break;
    case 7: g_string_append_printf(s, "<w:color%s/>", ANY(((const gchar*[]){ "", " w:val=\"FF0000\"", " w:val=\"auto\"", " w:val=\"#00ff00\"", " w:val=\"zz\"", " w:val=\"\"" }))); break;
    case 8: g_string_append_printf(s, "<w:highlight%s/>", ANY(((const gchar*[]){ "", " w:val=\"yellow\"", " w:val=\"darkGray\"", " w:val=\"none\"", " w:val=\"Yellow\"" }))); break;
    case 9: g_string_append_printf(s, "<w:shd%s/>", ANY(((const gchar*[]){ "", " w:fill=\"00FF00\"", " w:fill=\"auto\"", " w:val=\"clear\" w:fill=\"123456\"" }))); break;
    case 10:
    case 11:
        g_string_append_printf(s, "<w:rFonts%s/>", ANY(((const gchar*[]){ "", " w:ascii=\"Arial\"", " w:hAnsi=\"Calibri\"", " w:ascii=\"\" w:hAnsi=\"X\"",
                                                                                " w:asciiTheme=\"majorHAnsi\"", " w:asciiTheme=\"minorHAnsi\"", " w:ascii=\"\"",
                                                                                " w:asciiTheme=\"majorBidi\" w:hAnsi=\"Times\"", " w:eastAsia=\"MS\"" })));
        break;
    case 12: g_string_append(s, "<w:kern w:val=\"2\"/>"); break;
    default: g_string_append_printf(s, "<w:b w:val=\"%s\"/>", ANY(NUMS)); break;
    }
}

static void ppr_elem(GString* s) {
    switch (pick(10)) {
    case 0: g_string_append_printf(s, "<w:jc%s/>", ANY(((const gchar*[]){ "", " w:val=\"center\"", " w:val=\"right\"", " w:val=\"end\"", " w:val=\"both\"", " w:val=\"distribute\"", " w:val=\"justify\"", " w:val=\"left\"", " w:val=\"start\"" }))); break;
    case 1: {
        g_string_append(s, "<w:ind");
        static const gchar* const KEYS[] = { "w:left", "w:start", "w:right", "w:end", "w:hanging", "w:firstLine" };
        for (gint i = 0; i < 6; i++) {
            if (chance(2)) g_string_append_printf(s, " %s=\"%s\"", KEYS[i], ANY(NUMS));
        }
        g_string_append(s, "/>");
        break;
    }
    case 2: g_string_append_printf(s, "<w:spacing w:before=\"%s\"%s/>", ANY(NUMS), chance(2) ? " w:after=\"240\"" : ""); break;
    case 3: g_string_append_printf(s, "<w:numId w:val=\"%s\"/>", ANY(NUMS)); break;
    case 4: g_string_append_printf(s, "<w:ilvl w:val=\"%s\"/>", ANY(NUMS)); break;
    case 5: g_string_append_printf(s, "<w:pageBreakBefore%s/>", chance(2) ? "" : " w:val=\"0\""); break;
    case 6:
    case 7: g_string_append_printf(s, "<w:outlineLvl w:val=\"%s\"/>", ANY(NUMS)); break;
    case 8: g_string_append(s, "<w:outlineLvl/>"); break;
    default: g_string_append(s, "<w:keepNext/>"); break;
    }
}

static void props(GString* s, gboolean run) {
    gint n = pick(5);
    for (gint i = 0; i < n; i++) run ? rpr_elem(s) : ppr_elem(s);
}

static gchar* rnd_styles(gint n_styles) {
    GString* s = g_string_new("<?xml version=\"1.0\"?><w:styles xmlns:w=\"urn:w\">");
    if (!chance(4)) {
        g_string_append(s, "<w:docDefaults>");
        if (chance(3) == 0 || TRUE) {
            g_string_append(s, "<w:rPrDefault><w:rPr>");
            props(s, TRUE);
            g_string_append(s, "</w:rPr></w:rPrDefault>");
        }
        if (!chance(3)) {
            g_string_append(s, "<w:pPrDefault><w:pPr>");
            props(s, FALSE);
            g_string_append(s, "</w:pPr></w:pPrDefault>");
        }
        g_string_append(s, "</w:docDefaults>");
    }
    if (chance(8)) {
        /* Properties outside any style or default */
        g_string_append(s, "<w:rPr>");
        props(s, TRUE);
        g_string_append(s, "</w:rPr><w:pPr>");
        props(s, FALSE);
        g_string_append(s, "</w:pPr>");
    }
    for (gint i = 0; i < n_styles; i++) {
        g_string_append_printf(s, "<w:style w:type=\"%s\"%s", chance(3) ? "character" : "paragraph",
                               chance(4) ? " w:default=\"1\"" : "");
        if (!chance(12)) g_string_append_printf(s, " w:styleId=\"S%d\"", chance(8) ? pick(n_styles) : i);
        g_string_append(s, ">");
        if (!chance(3)) {
            static const gchar* const NAMES[] = { "Normal", "heading 1", "heading 2", "Heading 3", "HEADING 9", "heading 0",
                                                  "heading x", "heading ", "Title", "TITLE", "Subtitle", "heading 12" };
            if (chance(10)) g_string_append(s, "<w:name/>");
            else g_string_append_printf(s, "<w:name w:val=\"%s\"/>", ANY(NAMES));
        }
        if (!chance(3)) {
            if (chance(10)) g_string_append(s, "<w:basedOn/>");
            else g_string_append_printf(s, "<w:basedOn w:val=\"S%d\"/>", chance(4) ? i - 1 : pick(n_styles + 2));
        }
        if (chance(10)) g_string_append_printf(s, "<w:outlineLvl w:val=\"%d\"/>", pick(10));
        if (!chance(3)) {
            g_string_append(s, "<w:pPr>");
            props(s, FALSE);
            g_string_append(s, "</w:pPr>");
        }
        if (!chance(3)) {
            g_string_append(s, "<w:rPr>");
            props(s, TRUE);
            g_string_append(s, "</w:rPr>");
        }
        if (chance(6)) {
            g_string_append_printf(s, "<w:%s><w:rPr><w:b/><w:sz w:val=\"60\"/></w:rPr><w:pPr><w:jc w:val=\"center\"/></w:pPr></w:%s>",
                                   ANY(((const gchar*[]){ "tblStylePr", "tblPr", "trPr", "tcPr" })), "tblStylePr");
        }
        g_string_append(s, "</w:style>");
    }
    if (chance(5)) {
        /* A chain longer than 16 */
        for (gint i = 0; i < 20; i++) {
            /* Only L16, the 17th link, sets italic: past the limit */
            g_string_append_printf(s, "<w:style w:styleId=\"L%d\"><w:basedOn w:val=\"L%d\"/><w:rPr><w:sz w:val=\"%d\"/>%s</w:rPr></w:style>",
                                   i, i + 1, 10 + i, i == 16 ? "<w:i/>" : i == 15 ? "<w:b/>" : "");
        }
    }
    g_string_append(s, "</w:styles>");
    return g_string_free(s, FALSE);
}

static gchar* rnd_theme(void) {
    GString* s = g_string_new("<a:theme xmlns:a=\"urn:a\"><a:themeElements><a:fontScheme>");
    static const gchar* const FACES[] = { "Calibri Light", "Calibri", "", "Cambria" };
    if (chance(5)) g_string_append(s, "<a:latin typeface=\"Outside\"/>");
    if (!chance(4)) {
        g_string_append_printf(s, "<a:majorFont><a:latin typeface=\"%s\"/>", ANY(FACES));
        if (chance(3)) g_string_append(s, "<a:latin typeface=\"Second\"/>");
        g_string_append(s, "</a:majorFont>");
    }
    if (!chance(4)) {
        g_string_append_printf(s, "<a:minorFont>%s<a:latin typeface=\"%s\"/></a:minorFont>",
                               chance(4) ? "<a:latin/>" : "", ANY(FACES));
    }
    if (chance(6)) g_string_append(s, "<latin typeface=\"NoPrefix\"/>");
    g_string_append(s, "</a:fontScheme></a:themeElements></a:theme>");
    return g_string_free(s, FALSE);
}

static gchar* rnd_numbering(void) {
    GString* s = g_string_new("<w:numbering xmlns:w=\"urn:w\">");
    gint n = pick(4);
    for (gint a = 0; a < n; a++) {
        if (chance(10)) g_string_append(s, "<w:abstractNum>");
        else g_string_append_printf(s, "<w:abstractNum w:abstractNumId=\"%s\">", chance(8) ? ANY(NUMS) : (const gchar*[]){ "0", "1", "2", "3" }[a]);
        gint levels = pick(6);
        for (gint l = 0; l < levels; l++) {
            gint ilvl = chance(8) ? pick(12) - 1 : l;
            g_string_append_printf(s, "<w:lvl w:ilvl=\"%d\">", ilvl);
            if (!chance(3)) g_string_append_printf(s, "<w:start w:val=\"%s\"/>", ANY(((const gchar*[]){ "1", "0", "3", "-2", "27", "3999", "x" })));
            static const gchar* const FMTS[] = { "decimal", "bullet", "lowerLetter", "upperLetter", "lowerRoman",
                                                 "upperRoman", "decimalZero", "none", "ordinal" };
            if (!chance(4)) g_string_append_printf(s, "<w:numFmt w:val=\"%s\"/>", ANY(FMTS));
            static const gchar* const TEXTS[] = { "%1.", "%1.%2.", "(%2)", "\xe2\x80\xa2", "\xef\x82\xb7", "", "%0", "%%1",
                                                  "%9-%1", "o", "%" };
            if (!chance(4)) g_string_append_printf(s, "<w:lvlText w:val=\"%s\"/>", ANY(TEXTS));
            if (chance(2)) {
                g_string_append(s, "<w:pPr>");
                props(s, FALSE);
                g_string_append(s, "</w:pPr>");
            }
            if (chance(2)) {
                g_string_append(s, "<w:rPr>");
                if (chance(2)) g_string_append_printf(s, "<w:rFonts w:ascii=\"%s\"/>", ANY(((const gchar*[]){ "Symbol", "Wingdings", "Courier New" })));
                props(s, TRUE);
                g_string_append(s, "</w:rPr>");
            }
            if (chance(15)) g_string_append(s, "<w:num w:numId=\"9\"/>");
            g_string_append(s, "</w:lvl>");
        }
        g_string_append(s, "</w:abstractNum>");
    }
    gint nn = pick(5);
    for (gint i = 0; i < nn; i++) {
        g_string_append_printf(s, "<w:num w:numId=\"%d\">", chance(8) ? pick(3) : i + 1);
        if (!chance(6)) g_string_append_printf(s, "<w:abstractNumId w:val=\"%d\"/>", pick(5) - 1);
        if (chance(3)) {
            g_string_append_printf(s, "<w:lvlOverride w:ilvl=\"%d\"><w:startOverride w:val=\"%s\"/></w:lvlOverride>",
                                   pick(11) - 1, ANY(((const gchar*[]){ "1", "5", "0", "-4", "x" })));
        }
        if (chance(10)) g_string_append(s, "<w:startOverride w:val=\"7\"/>");
        g_string_append(s, "</w:num>");
    }
    g_string_append(s, "</w:numbering>");
    return g_string_free(s, FALSE);
}

/* ---- comparisons ---- */

typedef struct {
    DocxStyles* c;
    DocxStyles* r;
} Pair;

static gchar* query_styles(DocxStyles* st, gboolean rust, gint n_styles, gint round_seed) {
    GRand* q = g_rand_new_with_seed((guint32)round_seed);
    GString* s = g_string_new(NULL);
    for (gint i = 0; i < 6; i++) {
        gint k = g_rand_int_range(q, -2, n_styles + 2);
        gchar* id = k == -2 ? NULL : k == -1 ? g_strdup_printf("L%d", g_rand_int_range(q, 0, 3)) : g_strdup_printf("S%d", k);
        gint rk = g_rand_int_range(q, -1, n_styles + 1);
        gchar* rid = rk < 0 ? NULL : g_strdup_printf("S%d", rk);
        DocxParaProps pp;
        memset(&pp, 0x55, sizeof pp);
        rust ? docx_styles_para(st, id, &pp) : c_docx_styles_para(st, id, &pp);
        g_string_append_printf(s, "[%s] ", id ? id : "-");
        dump_para(s, &pp);
        DocxRunProps rp;
        memset(&rp, 0, sizeof rp);
        rust ? docx_styles_run(st, id, rid, &rp) : c_docx_styles_run(st, id, rid, &rp);
        g_string_append_printf(s, "[%s/%s] ", id ? id : "-", rid ? rid : "-");
        dump_run(s, &rp);
        rust ? docx_run_props_clear(&rp) : c_docx_run_props_clear(&rp);
        g_free(id);
        g_free(rid);
    }
    g_rand_free(q);
    return g_string_free(s, FALSE);
}

static gchar* query_labels(DocxNumbering* num, gboolean rust, gint round_seed) {
    GRand* q = g_rand_new_with_seed((guint32)round_seed);
    GString* s = g_string_new(NULL);
    gint calls = g_rand_int_range(q, 0, 25);
    for (gint i = 0; i < calls; i++) {
        gint id = g_rand_int_range(q, -1, 6);
        gint lvl = g_rand_int_range(q, -2, 11);
        DocxParaProps pp = { 0 };
        DocxRunProps rp = { 0 };
        if (g_rand_int_range(q, 0, 3) == 0) {
            pp.set = DOCX_PP_LEFT;
            pp.left = 5;
        }
        rust ? docx_run_props_clear(&rp) : c_docx_run_props_clear(&rp);
        gchar* label = rust ? docx_numbering_label(num, id, lvl, &pp, &rp) : c_docx_numbering_label(num, id, lvl, &pp, &rp);
        if (label != NULL && !rust) labels_seen++;
        g_string_append_printf(s, "%d/%d [%s]\n", id, lvl, label ? label : "(NULL)");
        dump_para(s, &pp);
        dump_run(s, &rp);
        g_free(label);
        rust ? docx_run_props_clear(&rp) : c_docx_run_props_clear(&rp);
    }
    g_rand_free(q);
    return g_string_free(s, FALSE);
}

/* One random element's attributes */
typedef struct {
    gchar* name;
    gchar* names[8];
    gchar* values[8];
} Elem;

static void rnd_elem(Elem* e) {
    memset(e, 0, sizeof *e);
    GString* s = g_string_new(NULL);
    chance(2) ? rpr_elem(s) : ppr_elem(s);
    /* Parse the element back: <name attr="v" ...> */
    const gchar* p = s->str + 1;
    const gchar* end = p + strcspn(p, " />");
    e->name = g_strndup(p, (gsize)(end - p));
    p = end;
    gint n = 0;
    while (n < 7 && (p = strchr(p, ' ')) != NULL) {
        p++;
        const gchar* eq = strchr(p, '=');
        if (eq == NULL) break;
        e->names[n] = g_strndup(p, (gsize)(eq - p));
        const gchar* v = eq + 2;
        const gchar* q = strchr(v, '"');
        e->values[n] = g_strndup(v, (gsize)(q - v));
        n++;
        p = q;
    }
    g_string_free(s, TRUE);
}

static void elem_free(Elem* e) {
    g_free(e->name);
    for (gint i = 0; i < 8; i++) {
        g_free(e->names[i]);
        g_free(e->values[i]);
    }
}

static void compare_properties(gint round, Pair* st) {
    DocxRunProps rc, rr;
    DocxParaProps pc = { 0 }, pr = { 0 };
    memset(&rc, 0, sizeof rc);
    memset(&rr, 0, sizeof rr);
    c_docx_run_props_clear(&rc);
    docx_run_props_clear(&rr);
    GString* sc = g_string_new(NULL);
    GString* sr = g_string_new(NULL);
    gboolean with = chance(2);
    gint n = 1 + pick(6);
    for (gint i = 0; i < n; i++) {
        Elem e;
        rnd_elem(&e);
        gboolean a = c_docx_run_property(with ? st->c : NULL, &rc, e.name, (const gchar**)e.names, (const gchar**)e.values);
        gboolean b = docx_run_property(with ? st->r : NULL, &rr, e.name, (const gchar**)e.names, (const gchar**)e.values);
        g_string_append_printf(sc, "%s %d ", e.name, a);
        g_string_append_printf(sr, "%s %d ", e.name, b);
        a = c_docx_para_property(&pc, e.name, (const gchar**)e.names, (const gchar**)e.values);
        b = docx_para_property(&pr, e.name, (const gchar**)e.names, (const gchar**)e.values);
        g_string_append_printf(sc, "%d\n", a);
        g_string_append_printf(sr, "%d\n", b);
        elem_free(&e);
    }
    dump_run(sc, &rc);
    dump_run(sr, &rr);
    dump_para(sc, &pc);
    dump_para(sr, &pr);
    /* Merges over other properties, then the writer conversions */
    DocxRunProps mc, mr;
    memset(&mc, 0, sizeof mc);
    memset(&mr, 0, sizeof mr);
    c_docx_run_props_clear(&mc);
    docx_run_props_clear(&mr);
    mc.set = mr.set = DOCX_RP_FONT | DOCX_RP_SIZE;
    mc.font = g_strdup("Base");
    mr.font = g_strdup("Base");
    mc.size = mr.size = 9;
    c_docx_run_props_merge(&mc, &rc);
    docx_run_props_merge(&mr, &rr);
    dump_run(sc, &mc);
    dump_run(sr, &mr);
    DocxParaProps qc = { .set = DOCX_PP_RIGHT, .right = 3 }, qr = qc;
    c_docx_para_props_merge(&qc, &pc);
    docx_para_props_merge(&qr, &pr);
    dump_para(sc, &qc);
    dump_para(sr, &qr);
    DocRun runc, runr;
    memset(&runc, 0x33, sizeof runc);
    memset(&runr, 0x33, sizeof runr);
    c_docx_run_props_to_run(&mc, &runc);
    docx_run_props_to_run(&mc, &runr);
    g_string_append_printf(sc, "to_run %d\n", memcmp(&runc, &runr, sizeof runc) == 0);
    g_string_append(sr, "to_run 1\n");
    DocPara parc, parr;
    memset(&parc, 0x33, sizeof parc);
    memset(&parr, 0x33, sizeof parr);
    c_docx_para_props_to_para(&qc, &parc);
    docx_para_props_to_para(&qc, &parr);
    g_string_append_printf(sc, "to_para %d\n", memcmp(&parc, &parr, sizeof parc) == 0);
    g_string_append(sr, "to_para 1\n");
    same("properties", round, g_string_free(sc, FALSE), g_string_free(sr, FALSE));
    c_docx_run_props_clear(&rc);
    docx_run_props_clear(&rr);
    c_docx_run_props_clear(&mc);
    docx_run_props_clear(&mr);
}

int main(int argc, char** argv) {
    if (argc < 3) {
        fprintf(stderr, "usage: %s <rounds> <seed>\n", argv[0]);
        return 2;
    }
    gint rounds = atoi(argv[1]);
    rnd = g_rand_new_with_seed((guint32)strtoul(argv[2], NULL, 10));
    for (gint round = 0; round < rounds; round++) {
        gint n_styles = pick(8);
        ZipBuilder* zb = zip_builder_new(FALSE);
        gchar* styles = rnd_styles(n_styles);
        gchar* theme = rnd_theme();
        gchar* numbering = rnd_numbering();
        if (!chance(10)) zip_builder_add(zb, "word/styles.xml", styles, chance(2));
        if (!chance(5)) zip_builder_add(zb, "word/theme/theme1.xml", theme, FALSE);
        if (!chance(8)) zip_builder_add(zb, "word/numbering.xml", numbering, FALSE);
        GBytes* bytes = zip_builder_finish(zb);
        ZipReader* zip = zip_reader_new_from_bytes(bytes, NULL);
        g_bytes_unref(bytes);
        const gchar* sp = chance(15) ? NULL : "word/styles.xml";
        const gchar* tp = chance(10) ? NULL : "word/theme/theme1.xml";
        Pair st = { c_docx_styles_read(zip, sp, tp), docx_styles_read(zip, sp, tp) };
        gint qseed = (gint)g_rand_int(rnd);
        same("styles", round, query_styles(st.c, FALSE, n_styles, qseed), query_styles(st.r, TRUE, n_styles, qseed));
        compare_properties(round, &st);
        const gchar* np = chance(15) ? NULL : "word/numbering.xml";
        gboolean with = !chance(4);
        DocxNumbering* nc = c_docx_numbering_read(zip, np, with ? st.c : NULL);
        DocxNumbering* nr = docx_numbering_read(zip, np, with ? st.r : NULL);
        same("labels", round, query_labels(nc, FALSE, qseed), query_labels(nr, TRUE, qseed));
        c_docx_numbering_free(nc);
        docx_numbering_free(nr);
        c_docx_styles_free(st.c);
        docx_styles_free(st.r);
        zip_reader_free(zip);
        g_free(styles);
        g_free(theme);
        g_free(numbering);
        if (round % 1000 == 0) {
            same("NULL label", round, c_docx_numbering_label(NULL, 1, 0, NULL, NULL), docx_numbering_label(NULL, 1, 0, NULL, NULL));
            c_docx_styles_free(NULL);
            docx_styles_free(NULL);
            c_docx_numbering_free(NULL);
            docx_numbering_free(NULL);
        }
    }
    printf("%d rounds, %ld checks, %d differences\n", rounds, checks, failures);
    if (g_getenv("DIFF_VERBOSE") != NULL) {
        printf("labels %ld, fonts %ld, headings %ld\n", labels_seen, fonts_seen, headings_seen);
    }
    return failures == 0 ? 0 : 1;
}
