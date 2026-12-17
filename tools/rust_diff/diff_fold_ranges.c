/* Differential test: old C fold_ranges (c_*) vs the Rust port */
#include "code/fold_ranges.h"

#include <stdio.h>
#include <string.h>

FoldStyle c_fold_style_for_name(const gchar* name);
GArray* c_fold_ranges_compute(const gchar* text, gssize len, FoldStyle style);
void c_fold_ranges_normalize(GArray* ranges, gint n_lines);
gint c_fold_ranges_innermost(const GArray* ranges, gint line);
gint c_fold_ranges_starting(const GArray* ranges, gint line);

static GRand* rnd;
static gint R(gint n) { return g_rand_int_range(rnd, 0, n); }
static gint failures;

static void same(const gchar* what, const gchar* input, gchar* c, gchar* r) {
    if (g_strcmp0(c, r) != 0 && failures++ < 5) printf("DIFF %s\n  input: %s\n  C:    %s\n  Rust: %s\n", what, input, c, r);
    g_free(c);
    g_free(r);
}

static gchar* dump(GArray* a) {
    GString* s = g_string_new(NULL);
    for (guint i = 0; i < a->len; i++) {
        FoldRange* r = &g_array_index(a, FoldRange, i);
        g_string_append_printf(s, "%d-%d:%d ", r->start, r->end, r->kind);
    }
    return g_string_free(s, FALSE);
}

static const gchar* PIECES[] = {
    "{", "}", "[", "]", "(", ")", "\n", "\n", "\n", "\r\n", "  ", "\t", "    ", "\f", "//", "/*", "*/", "#", "'",
    "\"", "`", "\\", "'a'", "'\\n'", "x", "foo", ";", "#include <a.h>", "import x", "use a;", "using b;",
    "require 'c'", "require_once d", "#region", "#endregion", "// #region r", "#pragma region", "#pragma endregion",
    "# H1", "## H2", "###", "####### no", "#nospace", "```", "~~~", "````py", "\\section{A}", "\\subsection*{B}",
    "\\part[x]", "\\chapter{C}", "\\paragraph{p}", "\\begin{itemize}", "\\end{itemize}", "\\begin{document}",
    "\\end{document}", "\\begin{a}", "\\end{b}", "\\end{a}", "% comment", "\\sectionx", "\\begin{", "\\end{x",
    "\0", "é", "def f():", "  return 1", "if x:", "class A:",
};

static gchar* random_text(gsize* len) {
    GString* s = g_string_new(NULL);
    if (R(2) == 0) {
        gint lines = R(40);
        for (gint i = 0; i < lines; i++) {
            for (gint k = R(5); k > 0; k--) g_string_append(s, R(6) ? "  " : "\t");
            for (gint k = 1 + R(3); k > 0; k--) {
                const gchar* p = PIECES[R(G_N_ELEMENTS(PIECES))];
                if (p[0] != '\0' && p[0] != '\n') g_string_append(s, p);
            }
            if (R(8) == 0) g_string_append(s, "\n");
            g_string_append(s, R(10) ? "\n" : "\r\n");
        }
        *len = s->len;
        return g_string_free(s, FALSE);
    }
    gint n = R(80);
    for (gint i = 0; i < n; i++) {
        const gchar* p = PIECES[R(G_N_ELEMENTS(PIECES))];
        if (p[0] == '\0') g_string_append_c(s, '\0');
        else g_string_append(s, p);
    }
    *len = s->len;
    return g_string_free(s, FALSE);
}

static gchar* printable(const gchar* t, gsize len) {
    GString* s = g_string_new(NULL);
    for (gsize i = 0; i < len; i++) {
        if (t[i] == '\n') g_string_append(s, "\\n");
        else if (t[i] == '\0') g_string_append(s, "\\0");
        else g_string_append_c(s, t[i]);
    }
    return g_string_free(s, FALSE);
}

int main(int argc, char** argv) {
    gint iters = argc > 1 ? atoi(argv[1]) : 30000;
    rnd = g_rand_new_with_seed(argc > 2 ? atoi(argv[2]) : 42);
    static const gchar* NAMES[] = { "a.c", "A.MD", "x/y.markdown", "f.json", "s.SCSS", "m.py", "t.tex", "p.pl",
                                    "r.R", "k.tcl", "Makefile", "g.go", "z.rs", "x.kt", "a.dart", "dir.md/file",
                                    "noext", ".md", "a.", "b.bib", "q.yaml", "w.php", "v.swift", NULL };
    for (guint i = 0; i < G_N_ELEMENTS(NAMES); i++) {
        same("style", NAMES[i] ? NAMES[i] : "NULL", g_strdup_printf("%d", c_fold_style_for_name(NAMES[i])),
             g_strdup_printf("%d", fold_style_for_name(NAMES[i])));
    }
    glong total = 0;
    for (gint it = 0; it < iters; it++) {
        gsize len;
        gchar* text = random_text(&len);
        FoldStyle style = (FoldStyle)R(5);
        gssize pass = R(4) == 0 ? -1 : (gssize)len;
        gchar* in = printable(text, len);
        gchar* ctx = g_strdup_printf("style %d len %zd: %s", style, pass, in);
        GArray* ac = c_fold_ranges_compute(text, pass, style);
        GArray* ar = fold_ranges_compute(text, pass, style);
        total += ac->len;
        same("compute", ctx, dump(ac), dump(ar));
        for (gint line = -1; line < 30; line++) {
            same("innermost", ctx, g_strdup_printf("%d", c_fold_ranges_innermost(ac, line)),
                 g_strdup_printf("%d", fold_ranges_innermost(ar, line)));
            same("starting", ctx, g_strdup_printf("%d", c_fold_ranges_starting(ac, line)),
                 g_strdup_printf("%d", fold_ranges_starting(ar, line)));
        }
        /* normalize on random ranges with ties */
        GArray* nc = g_array_new(FALSE, FALSE, sizeof(FoldRange));
        gint nn = R(30);
        for (gint i = 0; i < nn; i++) {
            FoldRange r = { R(10) - 1, R(12) - 1, (FoldKind)R(3) };
            g_array_append_val(nc, r);
        }
        GArray* nr = g_array_copy(nc);
        gint lines = R(12) - 2;
        c_fold_ranges_normalize(nc, lines);
        fold_ranges_normalize(nr, lines);
        same("normalize", ctx, dump(nc), dump(nr));
        g_array_unref(nc);
        g_array_unref(nr);
        g_array_unref(ac);
        g_array_unref(ar);
        g_free(ctx);
        g_free(in);
        g_free(text);
    }
    same("null", "", dump(c_fold_ranges_compute(NULL, -1, FOLD_STYLE_BRACES)), dump(fold_ranges_compute(NULL, -1, FOLD_STYLE_BRACES)));
    c_fold_ranges_normalize(NULL, 3);
    fold_ranges_normalize(NULL, 3);
    printf("%d iterations, %d differences (%ld ranges)\n", iters, failures, total);
    return failures != 0;
}
