/* Differential test of odp_geometry (tools/rust_difftest.sh src/office/odp_geometry.c):
 * the old C (c_*) and the Rust read the same random shape outlines.
 *
 * Inputs: viewBoxes (separators, junk, zero or negative sizes, inf, hex);
 * SVG paths with every command, absolute and relative, implicit repeats,
 * numbers glued ("1-2.5.5e1"), arc flags without separators, degenerate
 * arcs (zero radius, same end point, radii too small), smooth curves after
 * other commands, junk and truncation; point lists, open and closed;
 * enhanced geometries with every command (M L C Q T U A B W V X Y G Z N F
 * S), parameters as numbers, ?equations and $modifiers, equations calling
 * each other (cycles, unknown names, NULL names and formulas), every
 * function and constant, deep nesting, divisions by zero; formulas alone.
 * Compared: every step, its doubles bit for bit, and the formula values.
 * Arc angles of T and U stay small: a huge one loops for ever in both.
 *
 * usage: run <rounds> <seed> */
#include "office/odp_geometry.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

gboolean c_odp_geometry_viewbox(const gchar* value, gdouble box[4]);
GArray* c_odp_geometry_svg_path(const gchar* d, gdouble min_x, gdouble min_y);
GArray* c_odp_geometry_points(const gchar* points, gdouble min_x, gdouble min_y, gboolean close);
GArray* c_odp_geometry_enhanced(const OdpEnhanced* g);
gdouble c_odp_geometry_formula(const OdpEnhanced* g, const gchar* formula);

static GRand* rnd;
static gint failures;
static glong checks, steps_seen, null_paths;

static gint pick(gint n) {
    return n <= 1 ? 0 : g_rand_int_range(rnd, 0, n);
}

static gboolean chance(gint n) {
    return pick(n) == 0;
}

#define ANY(v) (v)[pick(G_N_ELEMENTS(v))]

static void same(const gchar* what, gint round, const gchar* input, gchar* c, gchar* r) {
    checks++;
    if (g_strcmp0(c, r) != 0 && failures++ < 10) {
        fprintf(stderr, "DIFF %s (round %d)\ninput: %.2000s\n--- C:\n%.3000s\n--- Rust:\n%.3000s\n", what, round, input,
                c ? c : "(NULL)", r ? r : "(NULL)");
    }
    g_free(c);
    g_free(r);
}

static gchar* dump(GArray* a) {
    if (a == NULL) {
        null_paths++;
        return g_strdup("(NULL)");
    }
    GString* s = g_string_new(NULL);
    steps_seen += a->len;
    for (guint i = 0; i < a->len; i++) {
        SlidePathStep* st = &g_array_index(a, SlidePathStep, i);
        g_string_append_printf(s, "%d", st->op);
        for (gint k = 0; k < 3; k++) g_string_append_printf(s, " %a,%a", st->x[k], st->y[k]);
        g_string_append_c(s, '\n');
    }
    g_array_free(a, TRUE);
    return g_string_free(s, FALSE);
}

static void number(GString* s) {
    static const gchar* const NUMS[] = { "0", "1", "-1", "2.5", ".5", "-.5", "1e2", "1E-1", "+3", "100", "-0",
                                         "1e400", "0x10", "3.", "-", ".", "1e", "nan", "inf", "12345.678" };
    if (chance(3)) g_string_append(s, ANY(NUMS));
    else g_string_append_printf(s, "%d", pick(2000) - 1000);
}

static void sep(GString* s) {
    static const gchar* const SEPS[] = { " ", ",", "  ", "\t", "\n", "\r\n", ", ", "" };
    g_string_append(s, chance(4) ? ANY(SEPS) : " ");
}

static gchar* rnd_svg(void) {
    GString* s = g_string_new(NULL);
    static const gchar CMDS[] = "MmLlHhVvCcSsQqTtAaZz";
    gint n = pick(12);
    if (chance(5)) g_string_append(s, "  ");
    for (gint i = 0; i < n; i++) {
        gchar c = chance(25) ? ANY(((const gchar[]){ 'X', 'b', '!', '1' })) : CMDS[pick(20)];
        g_string_append_c(s, c);
        gint args = strchr("Mm", c) ? 2 : strchr("LlTt", c) ? 2 : strchr("HhVv", c) ? 1 : strchr("Cc", c) ? 6
                    : strchr("SsQq", c) ? 4 : strchr("Aa", c) ? 7 : 0;
        gint reps = chance(4) ? 2 + pick(2) : 1;
        if (chance(15)) args -= 1;
        for (gint r = 0; r < reps && args > 0; r++) {
            for (gint k = 0; k < args; k++) {
                sep(s);
                if (strchr("Aa", c) && (k == 3 || k == 4)) {
                    g_string_append(s, chance(10) ? "2" : pick(2) ? "1" : "0");
                } else if (strchr("Aa", c) && k < 2 && chance(6)) {
                    g_string_append(s, chance(2) ? "0" : "0.1");
                } else {
                    number(s);
                }
            }
        }
        sep(s);
    }
    if (chance(10)) g_string_truncate(s, (gsize)pick((gint)s->len + 1));
    return g_string_free(s, FALSE);
}

static gchar* rnd_points(void) {
    GString* s = g_string_new(NULL);
    gint n = pick(8);
    for (gint i = 0; i < n * 2 + (chance(5) ? 1 : 0); i++) {
        if (i > 0) g_string_append(s, chance(2) ? "," : " ");
        number(s);
    }
    if (chance(10)) g_string_append(s, " junk 1,2");
    return g_string_free(s, FALSE);
}

/* ---- formulas ---- */

static const gchar* const FUNCS[] = { "abs", "sqrt", "sin", "cos", "tan", "atan", "atan2", "min", "max", "if", "foo" };
static const gchar* const CONSTS[] = { "pi", "left", "top", "right", "bottom", "width", "height", "logwidth",
                                       "logheight", "hasstroke", "hasfill", "xstretch", "unknown" };
static const gchar* const NAMES[] = { "f0", "f1", "f2", "f3", "f_4", "nope", "" };

static void formula(GString* s, gint depth) {
    if (depth > 6 && chance(2)) {
        number(s);
        return;
    }
    switch (pick(12)) {
    case 0: number(s); break;
    case 1: g_string_append_printf(s, "?%s", ANY(NAMES)); break;
    case 2: g_string_append_printf(s, "$%d", pick(5) - (chance(10) ? 1 : 0)); break;
    case 3: g_string_append(s, ANY(CONSTS)); break;
    case 4: {
        g_string_append_printf(s, "%s%s(", ANY(FUNCS), chance(5) ? " " : "");
        gint n = pick(4);
        for (gint i = 0; i < n; i++) {
            if (i > 0) g_string_append(s, chance(5) ? " , " : ",");
            formula(s, depth + 1);
        }
        if (!chance(10)) g_string_append_c(s, ')');
        break;
    }
    case 5:
        g_string_append_c(s, '(');
        formula(s, depth + 1);
        if (!chance(10)) g_string_append_c(s, ')');
        break;
    case 6: g_string_append(s, ANY(((const gchar*[]){ "-", "+", "- ", "--" }))); formula(s, depth + 1); break;
    case 7: g_string_append(s, ANY(((const gchar*[]){ "#", "&", "", ")", ".", "$x" }))); break;
    default:
        formula(s, depth + 1);
        g_string_append(s, ANY(((const gchar*[]){ "+", "-", "*", "/", " * ", " / ", " + " })));
        formula(s, depth + 1);
        break;
    }
}

static gchar* deep_formula(void) {
    GString* s = g_string_new(NULL);
    gint n = 50 + pick(40);
    for (gint i = 0; i < n; i++) g_string_append(s, chance(2) ? "(" : "-");
    g_string_append(s, "1");
    for (gint i = 0; i < n; i++) g_string_append(s, ")");
    return g_string_free(s, FALSE);
}

static void param(GString* s, gboolean angle) {
    sep(s);
    if (angle) {
        if (chance(4)) g_string_append_printf(s, "$%d", pick(4));
        else g_string_append_printf(s, "%d", pick(1440) - 720);
        return;
    }
    switch (pick(5)) {
    case 0: g_string_append_printf(s, "?%s", ANY(NAMES)); break;
    case 1: g_string_append_printf(s, "$%d", pick(5)); break;
    default: number(s); break;
    }
}

static gchar* rnd_enhanced(void) {
    GString* s = g_string_new(NULL);
    static const gchar CMDS[] = "MLCQTUABWVXYGZNFS";
    gint n = pick(10);
    for (gint i = 0; i < n; i++) {
        gchar c = chance(20) ? ANY(((const gchar[]){ 'm', 'K', '1', '?' })) : CMDS[pick(17)];
        g_string_append_c(s, c);
        gint args = strchr("MLXY", c) ? 2 : strchr("CTU", c) ? 6 : strchr("QG", c) ? 4 : strchr("ABWV", c) ? 8 : 0;
        gint reps = chance(4) ? 2 : 1;
        if (chance(15)) args -= 1;
        for (gint r = 0; r < reps && args > 0; r++) {
            for (gint k = 0; k < args; k++) param(s, (c == 'T' || c == 'U') && k >= 4);
        }
        sep(s);
    }
    return g_string_free(s, FALSE);
}

typedef struct {
    OdpEnhanced g;
    gchar* path;
    gchar* modifiers;
    gchar* names[6];
    gchar* formulas[6];
} Geo;

static void rnd_geo(Geo* geo) {
    memset(geo, 0, sizeof *geo);
    geo->path = chance(30) ? NULL : rnd_enhanced();
    if (!chance(3)) {
        GString* m = g_string_new(NULL);
        gint n = pick(6);
        for (gint i = 0; i < n; i++) {
            if (i > 0) sep(m);
            number(m);
        }
        geo->modifiers = g_string_free(m, FALSE);
    }
    guint n = (guint)pick(7);
    for (guint i = 0; i < n; i++) {
        geo->names[i] = chance(15) ? NULL : g_strdup(i < 5 && !chance(6) ? NAMES[i] : ANY(NAMES));
        GString* f = g_string_new(NULL);
        if (chance(15)) {
            g_string_free(f, TRUE);
            geo->formulas[i] = NULL;
        } else {
            formula(f, 0);
            geo->formulas[i] = g_string_free(f, FALSE);
        }
    }
    geo->g.path = geo->path;
    geo->g.modifiers = geo->modifiers;
    geo->g.eq_names = (const gchar* const*)geo->names;
    geo->g.eq_formulas = (const gchar* const*)geo->formulas;
    geo->g.n_equations = n;
    for (gint i = 0; i < 4; i++) geo->g.box[i] = chance(5) ? 0 : pick(43200) - (i < 2 ? 1000 : 0);
    geo->g.width = pick(800);
    geo->g.height = pick(600);
}

static void geo_free(Geo* geo) {
    g_free(geo->path);
    g_free(geo->modifiers);
    for (gint i = 0; i < 6; i++) {
        g_free(geo->names[i]);
        g_free(geo->formulas[i]);
    }
}

static gchar* vbox(gboolean ok, const gdouble* b) {
    return g_strdup_printf("%d %a %a %a %a", ok, b[0], b[1], b[2], b[3]);
}

int main(int argc, char** argv) {
    if (argc < 3) {
        fprintf(stderr, "usage: %s <rounds> <seed>\n", argv[0]);
        return 2;
    }
    gint rounds = atoi(argv[1]);
    rnd = g_rand_new_with_seed((guint32)strtoul(argv[2], NULL, 10));
    for (gint round = 0; round < rounds; round++) {
        /* viewBox */
        GString* v = g_string_new(NULL);
        gint nv = 2 + pick(4);
        for (gint i = 0; i < nv; i++) {
            if (i > 0) g_string_append(v, ANY(((const gchar*[]){ " ", ",", " , ", "  ", "\t" })));
            number(v);
        }
        gdouble bc[4] = { 7, 7, 7, 7 }, br[4] = { 7, 7, 7, 7 };
        gboolean oc = c_odp_geometry_viewbox(v->str, bc), orr = odp_geometry_viewbox(v->str, br);
        same("viewbox", round, v->str, vbox(oc, bc), vbox(orr, br));
        g_string_free(v, TRUE);

        gdouble mx = chance(3) ? 0 : pick(200) - 100, my = chance(3) ? 0 : pick(200) - 100;
        gchar* d = rnd_svg();
        same("svg", round, d, dump(c_odp_geometry_svg_path(d, mx, my)), dump(odp_geometry_svg_path(d, mx, my)));
        g_free(d);

        gchar* pts = rnd_points();
        gboolean close = chance(2);
        same("points", round, pts, dump(c_odp_geometry_points(pts, mx, my, close)),
             dump(odp_geometry_points(pts, mx, my, close)));
        g_free(pts);

        Geo geo;
        rnd_geo(&geo);
        same("enhanced", round, geo.path ? geo.path : "(NULL)", dump(c_odp_geometry_enhanced(&geo.g)),
             dump(odp_geometry_enhanced(&geo.g)));
        GString* f = g_string_new(NULL);
        formula(f, 0);
        gchar* deep = chance(20) ? deep_formula() : NULL;
        const gchar* fs = deep != NULL ? deep : chance(30) ? NULL : f->str;
        same("formula", round, fs ? fs : "(NULL)", g_strdup_printf("%a", c_odp_geometry_formula(&geo.g, fs)),
             g_strdup_printf("%a", odp_geometry_formula(&geo.g, fs)));
        for (guint i = 0; i < geo.g.n_equations; i++) {
            gchar* q = g_strdup_printf("?%s*2+$1", geo.names[i] ? geo.names[i] : "x");
            same("equation", round, q, g_strdup_printf("%a", c_odp_geometry_formula(&geo.g, q)),
                 g_strdup_printf("%a", odp_geometry_formula(&geo.g, q)));
            g_free(q);
        }
        g_free(deep);
        g_string_free(f, TRUE);
        geo_free(&geo);
        if (round % 500 == 0) {
            same("NULLs", round, "-", g_strdup_printf("%p %p %p %d", (void*)c_odp_geometry_svg_path(NULL, 0, 0),
                                                       (void*)c_odp_geometry_points(NULL, 0, 0, TRUE),
                                                       (void*)c_odp_geometry_enhanced(NULL), c_odp_geometry_viewbox(NULL, bc)),
                 g_strdup_printf("%p %p %p %d", (void*)odp_geometry_svg_path(NULL, 0, 0),
                                 (void*)odp_geometry_points(NULL, 0, 0, TRUE), (void*)odp_geometry_enhanced(NULL),
                                 odp_geometry_viewbox(NULL, br)));
        }
    }
    printf("%d rounds, %ld checks, %d differences\n", rounds, checks, failures);
    if (g_getenv("DIFF_VERBOSE") != NULL) printf("steps %ld, null paths %ld\n", steps_seen, null_paths);
    return failures == 0 ? 0 : 1;
}
