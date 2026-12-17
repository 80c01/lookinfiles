/* Differential test of math_paintable (tools/rust_difftest.sh
 * src/markup/math_paintable.c), on the frame of gtk_side.h.
 *
 * Each round: 12 formulas, each a random piece of TeX (fractions, roots
 * with an index, scripts and limits, \left \middle \right, \big
 * delimiters, accents of every kind, matrices, aligned and cases, \boxed,
 * \phantom, spaces, fonts, integrals, binary operators at row ends, broken
 * TeX) or a concatenation of pieces, at a random size (0 to 40 px),
 * display or not, with the Pango context of a widget or none (NULL); the
 * palette's text colour random. Compared for each: the intrinsic width,
 * height, flags and the descent, and what it draws at its size and at a
 * random other size (the snapshot's render nodes drawn with cairo, as the
 * MD5 of the pixels); every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "markup/math_paintable.h"
#include "theme/palette.h"
#include "gtk_side.h"

GdkPaintable* c_math_paintable_new(PangoContext* pc, const gchar* tex, gboolean display, gdouble size_px,
                                   gint* descent);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static const gchar* const PIECES[] = {
    "x", "x^2", "a_i", "x_i^2", "\\frac{a+b}{c}", "\\dfrac{1}{2}", "\\tfrac{x}{y}", "\\frac12", "\\binom{n}{k}",
    "\\sqrt{x+1}", "\\sqrt[3]{x}", "\\sqrt[n+1]{\\frac{a}{b}}", "\\sum_{i=1}^n i", "\\int_0^1 f(x)\\,dx",
    "\\int\\limits_0^1", "\\oint", "\\iint_D", "\\lim_{n \\to \\infty}", "\\prod_{k}", "\\left( \\frac{1}{2} \\right)",
    "\\left\\{ x \\middle| x > 0 \\right\\}", "\\left. x \\right|", "\\bigl( x \\bigr)", "\\Big[ y \\Big]",
    "\\bigg\\{", "\\Bigg)", "\\hat{x}", "\\bar{y}", "\\widehat{abc}", "\\overline{AB}", "\\underline{z}",
    "\\vec{v}", "\\overrightarrow{AB}", "\\overleftarrow{CD}", "\\overbrace{a+b}^{n}", "\\underbrace{c+d}_{m}",
    "\\dot{x}", "\\tilde{n}", "\\begin{pmatrix} a & b \\\\ c & d \\end{pmatrix}",
    "\\begin{bmatrix} 1 & 2 & 3 \\end{bmatrix}", "\\begin{aligned} a &= b \\\\ &= c \\end{aligned}",
    "\\begin{cases} 1 & x > 0 \\\\ 0 & \\text{else} \\end{cases}", "\\begin{matrix} a \\end{matrix}",
    "\\begin{array}{lcr} a & b & c \\\\ d & e & f \\end{array}", "\\boxed{E=mc^2}", "\\phantom{xx}",
    "a \\quad b", "a \\, b \\; c \\! d", "\\mathbb{R}^n", "\\mathbf{v}", "\\mathcal{L}", "\\mathtt{code}",
    "\\text{if } x", "\\operatorname{sgn} x", "\\sin x", "e^{i\\pi} + 1 = 0", "a \\leq b \\to \\infty",
    "+ a", "a +", "a + = b", "(- x)", ", y", "\\alpha + \\beta = \\Gamma", "\\not= \\neq", "{", "}", "\\frac",
    "\\sqrt[", "\\left(", "^", "_", "&", "\\\\", "\\foo", "x'", "f''(x)", "\\overset{!}{=}", "\\underset{x}{\\min}",
    "\\substack{a \\\\ b}", "\\stackrel{def}{=}", "\\cdots", "\\ldots", "1.5 \\times 10^{-3}", "\\{ x \\mid x > 0 \\}",
    "ü ∑ 日", "", " ", "\\left( \\frac{a}{b} \\middle| \\frac{c}{d} \\right)",
    "\\left[ \\sum_{i}^{n} \\middle/ \\int_0^1 \\right]", "\\hat x", "\\tilde a", "\\vec v", "\\bar{f}",
};

static const gchar* const COLORS[] = {"#cccccc", "#202020", "#ff0000", "#00aa44"};

static gchar* render(GdkPaintable* p, gint w, gint h) {
    if (w <= 0 || h <= 0 || w > 4000 || h > 4000) return g_strdup_printf("render %dx%d", w, h);
    GtkSnapshot* snapshot = gtk_snapshot_new();
    gdk_paintable_snapshot(p, GDK_SNAPSHOT(snapshot), w, h);
    GskRenderNode* node = gtk_snapshot_free_to_node(snapshot);
    cairo_surface_t* surface = cairo_image_surface_create(CAIRO_FORMAT_ARGB32, w, h);
    if (node != NULL) {
        cairo_t* cr = cairo_create(surface);
        gsk_render_node_draw(node, cr);
        cairo_destroy(cr);
        gsk_render_node_unref(node);
    }
    cairo_surface_flush(surface);
    gchar* sum = g_compute_checksum_for_data(G_CHECKSUM_MD5, cairo_image_surface_get_data(surface),
                                             (gsize)cairo_image_surface_get_stride(surface) * h);
    gchar* s = g_strdup_printf("render %dx%d %s node %d", w, h, sum, node != NULL);
    g_free(sum);
    cairo_surface_destroy(surface);
    return s;
}

static void run(guint rounds) {
    GtkWidget* label = gtk_label_new("x");
    g_object_ref_sink(label);
    for (guint round = 0; round < rounds; round++) {
        palette_set(PAL_FG_TEXT, GTK_SIDE_SOME(COLORS));
        GString* s = g_string_new(NULL);
        for (gint k = 0; k < 12; k++) {
            GString* tex = g_string_new(NULL);
            gint n = 1 + gtk_side_pick(gtk_side_pick(3) == 0 ? 6 : 2);
            for (gint i = 0; i < n; i++) {
                if (i > 0 && gtk_side_pick(2) == 0) g_string_append(tex, GTK_SIDE_SOME(((const gchar* const[]){" + ", " = ", ", ", "^", "_", " "})));
                g_string_append(tex, GTK_SIDE_SOME(PIECES));
            }
            gboolean display = gtk_side_pick(2);
            gdouble size = gtk_side_pick(8) == 0 ? gtk_side_pick(5) : 8 + gtk_side_pick(33) + gtk_side_pick(4) * 0.25;
            gboolean with_pc = gtk_side_pick(2);
            PangoContext* pc = with_pc ? gtk_widget_get_pango_context(label) : NULL;
            gint descent = -99;
            GdkPaintable* p = CALL(math_paintable_new)(pc, tex->str, display, size, gtk_side_pick(6) == 0 ? NULL : &descent);
            gint w = gdk_paintable_get_intrinsic_width(p), h = gdk_paintable_get_intrinsic_height(p);
            g_string_append_printf(s, "[%s] display %d size %.2f pc %d: %s %dx%d flags %d descent %d ratio %.4f\n", tex->str,
                                   display, size, with_pc, G_OBJECT_TYPE_NAME(p), w, h, gdk_paintable_get_flags(p), descent,
                                   gdk_paintable_get_intrinsic_aspect_ratio(p));
            gchar* r = render(p, w, h);
            g_string_append_printf(s, "  %s\n", r);
            g_free(r);
            gint w2 = 1 + gtk_side_pick(MAX(w * 2, 1)), h2 = 1 + gtk_side_pick(MAX(h * 2, 1));
            r = render(p, w2, h2);
            g_string_append_printf(s, "  %s\n", r);
            g_free(r);
            g_object_unref(p);
            g_string_free(tex, TRUE);
        }
        gchar* l = g_strdup_printf("round %u", round);
        gtk_side_record(l, s->str);
        g_free(l);
        g_string_free(s, TRUE);
    }
    palette_reset();
    g_object_unref(label);
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "math_paintable", run);
}
