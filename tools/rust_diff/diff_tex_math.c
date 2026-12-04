/* Differential test: old C tex_math (c_*, tools/rust_diff/tex_math_old.c)
 * vs the Rust port. usage: run <iterations> <seed>. Random formulas from
 * the commands and environments the parser knows, some damaged; compares
 * every field of every TexNode, tex_node_class() of each and
 * tex_math_to_text(). */
#include "markup/tex_math.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

TexNode* c_tex_math_parse(const gchar* tex);
void c_tex_node_free(TexNode* node);
TexClass c_tex_node_class(const TexNode* node);
gchar* c_tex_math_to_text(const TexNode* node);

static GRand* rnd;
static gint R(gint n) { return g_rand_int_range(rnd, 0, n); }
static gint failures;
static glong nodes;

static void same(const gchar* what, const gchar* input, gchar* c, gchar* r) {
    if (g_strcmp0(c, r) != 0 && failures++ < 5) {
        gsize i = 0;
        while (c[i] != '\0' && c[i] == r[i]) i++;
        gsize from = i > 100 ? i - 100 : 0;
        printf("DIFF %s at %zu\n  input: %s\n  C:    %.300s\n  Rust: %.300s\n", what, i, input, c + from, r + from);
    }
    g_free(c);
    g_free(r);
}

static void dump(GString* s, const TexNode* n, TexClass (*cls)(const TexNode*)) {
    if (n == NULL) {
        g_string_append(s, "~");
        return;
    }
    nodes++;
    g_string_append_printf(s, "{k%d c%d f%u t=%s l=%s r=%s b%d d%d lim%d st%d em%.17g C%d", n->kind, n->cls, n->font,
                           n->text ? n->text : "(null)", n->left ? n->left : "(null)", n->right ? n->right : "(null)",
                           n->big, n->delim, n->limits, n->style, n->em, cls(n));
    g_string_append(s, " B");
    dump(s, n->body, cls);
    g_string_append(s, " U");
    dump(s, n->under, cls);
    g_string_append(s, " O");
    dump(s, n->over, cls);
    if (n->items == NULL) {
        g_string_append(s, " I~");
    } else if (n->kind == TEX_TABLE) {
        for (guint r = 0; r < n->items->len; r++) {
            GPtrArray* row = g_ptr_array_index(n->items, r);
            g_string_append_printf(s, " R%u:", row->len);
            for (guint c = 0; c < row->len; c++) dump(s, g_ptr_array_index(row, c), cls);
        }
    } else {
        g_string_append_printf(s, " I%u:", n->items->len);
        for (guint i = 0; i < n->items->len; i++) dump(s, g_ptr_array_index(n->items, i), cls);
    }
    g_string_append_c(s, '}');
}

static gchar* run(const gchar* tex, gboolean rust) {
    TexNode* n = rust ? tex_math_parse(tex) : c_tex_math_parse(tex);
    GString* s = g_string_new(NULL);
    dump(s, n, rust ? tex_node_class : c_tex_node_class);
    gchar* text = rust ? tex_math_to_text(n) : c_tex_math_to_text(n);
    g_string_append_printf(s, " text=%s", text);
    g_free(text);
    if (rust) tex_node_free(n);
    else c_tex_node_free(n);
    return g_string_free(s, FALSE);
}

static void check(const gchar* tex) {
    same("parse", tex, run(tex, FALSE), run(tex, TRUE));
}

static const gchar* TOKENS[] = {
    /* letters, digits, characters */
    "x", "y", "R", "z", "A", "12", "3.14", ".5", "+", "-", "*", "=", "<", ">", ":", "(", ")", "[", "]", "!", "?",
    ",", ";", "|", "/", "'", "''", "~", "&", "\\\\", "\\cr", "\\\\[2pt]", " ", "\n", "{", "}", "^", "_", "^2", "_i",
    "≤", "∑", "é", "→", "α", "\xff", "\xf0", "\xe2\x82", "\xc3", "\xc3\xa9",
    /* symbols, operators, functions, accents */
    "\\alpha", "\\beta", "\\Gamma", "\\infty", "\\leq", "\\to", "\\cdot", "\\times", "\\pm", "\\neq", "\\in",
    "\\sum", "\\prod", "\\int", "\\iint", "\\oint", "\\lim", "\\sin", "\\log", "\\max", "\\det",
    "\\hat", "\\widehat", "\\bar", "\\overline", "\\underline", "\\vec", "\\dot", "\\ddot", "\\tilde", "\\check",
    "\\acute", "\\grave", "\\breve", "\\mathring", "\\overrightarrow", "\\overleftarrow", "\\overbrace",
    "\\underbrace",
    /* structures */
    "\\frac", "\\dfrac", "\\tfrac", "\\cfrac", "\\binom", "\\dbinom", "\\sqrt", "\\sqrt[3]", "\\left(", "\\right)",
    "\\left.", "\\right.", "\\left\\{", "\\right\\}", "\\left\\|", "\\left<", "\\right>", "\\left\\langle",
    "\\middle|", "\\big(", "\\Big)", "\\bigg[", "\\Bigg]", "\\bigl(", "\\bigr)", "\\bigm|", "\\Biggl\\{",
    "\\mathbb", "\\mathbb{R}", "\\mathcal{L}", "\\mathfrak{g}", "\\mathrm", "\\mathbf", "\\mathit", "\\boldsymbol",
    "\\bm", "\\mathtt", "\\mathsf", "\\mathscr{F}", "\\Bbb", "\\mathnormal",
    "\\text{if } x", "\\text{a\\_b ~$c$}", "\\textbf{B}", "\\textit{i}", "\\emph{e}", "\\texttt{t}", "\\mbox{m}",
    "\\operatorname{rank}", "\\operatorname*{argmax}", "\\mathop", "\\mathrel{=}", "\\mathbin", "\\mathord",
    "\\mathopen", "\\mathclose", "\\mathpunct", "\\mathinner", "\\overset", "\\underset", "\\stackrel",
    "\\xrightarrow", "\\xleftarrow[a]", "\\substack{i<n\\\\j}", "\\substack", "\\bmod", "\\pmod", "\\pod", "\\mod",
    "\\boxed", "\\fbox{f}", "\\phantom", "\\hphantom", "\\vphantom", "\\not", "\\not=", "\\not\\in", "\\not<",
    "\\tag{1}", "\\tag*{A}", "\\hspace{1em}", "\\hspace*{2pt}", "\\kern3mu", "\\mkern-2mu", "\\mspace{1ex}",
    "\\hskip 1in", "\\mskip{2mm}", "\\kern1cm", "\\hspace{x}", "\\label{l}", "\\color{red}", "\\eqref{e}",
    "\\textcolor{red}", "\\colorbox{y}", "\\displaystyle", "\\limits", "\\nolimits", "\\displaylimits",
    "\\nonumber", "\\hline", "\\,", "\\:", "\\;", "\\!", "\\ ", "\\quad", "\\qquad", "\\{", "\\}", "\\|", "\\#",
    "\\$", "\\%", "\\&", "\\_", "\\unknowncmd", "\\", "\\\xff", "\\\xf0", "\\é", "\\right", "\\end{x}",
    "\\begin{matrix}", "\\begin{pmatrix}", "\\begin{bmatrix}", "\\begin{Bmatrix}", "\\begin{vmatrix}",
    "\\begin{Vmatrix}", "\\begin{cases}", "\\begin{dcases}", "\\begin{rcases}", "\\begin{aligned}",
    "\\begin{align*}", "\\begin{split}", "\\begin{eqnarray}", "\\begin{gather}", "\\begin{array}{lcr}",
    "\\begin{array}{|c|}", "\\begin{alignat}{2}", "\\begin{equation}", "\\begin{displaymath}", "\\begin{ math }",
    "\\end{matrix}", "\\end{pmatrix}", "\\end{cases}", "\\end{aligned}", "\\end{array}", "\\end{equation}",
    "\\begin", "\\end",
};

/* Replace, insert or remove 1 to 3 random bytes */
static void damage(GString* s) {
    for (gint k = 1 + R(3); k > 0 && s->len > 0; k--) {
        gsize at = (gsize)R((gint)s->len);
        static const gchar SPECIAL[] = "{}[]\\^_&'~ \xff\xf0\xe2\xc3";
        gchar b = R(2) ? SPECIAL[R(sizeof SPECIAL - 1)] : (gchar)(1 + R(255));
        gint op = R(3);
        if (op == 0) g_string_insert_c(s, (gssize)at, b);
        else if (op == 1) g_string_erase(s, (gssize)at, 1);
        else s->str[at] = b;
    }
}

static void random_formula(GString* s, gint depth) {
    gint n = R(depth == 0 ? 12 : 5);
    for (gint i = 0; i < n; i++) {
        if (depth < 3 && R(6) == 0) {
            g_string_append_c(s, '{');
            random_formula(s, depth + 1);
            if (R(10)) g_string_append_c(s, '}');
        } else {
            g_string_append(s, TOKENS[R(G_N_ELEMENTS(TOKENS))]);
        }
        if (R(4) == 0) g_string_append_c(s, ' ');
    }
}

int main(int argc, char** argv) {
    gint iters = argc > 1 ? atoi(argv[1]) : 20000;
    rnd = g_rand_new_with_seed(argc > 2 ? atoi(argv[2]) : 1);
    check("");
    GString* deep = g_string_new(NULL);
    for (gint i = 0; i < 80; i++) g_string_append(deep, "\\frac{");
    check(deep->str); /* deeper than MAX_DEPTH */
    g_string_assign(deep, "");
    for (gint i = 0; i < 80; i++) g_string_append(deep, "{x^");
    check(deep->str);
    g_string_free(deep, TRUE);
    for (gint it = 0; it < iters; it++) {
        GString* s = g_string_new(NULL);
        random_formula(s, 0);
        if (R(4) == 0) damage(s);
        check(s->str);
        g_string_free(s, TRUE);
    }
    printf("%d iterations, %ld nodes compared, %d differences\n", iters, nodes / 2, failures);
    return failures != 0;
}
