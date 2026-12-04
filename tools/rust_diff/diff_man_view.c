/* Differential test: old C man_view (c_*) vs the Rust port */
#include "formats/man_view.h"

#include <stdio.h>
#include <string.h>

gboolean c_man_view_append(PreviewDoc* doc, const gchar* text, gsize len);
gchar* c_man_view_plain(const gchar* line);

static GRand* rnd;
static gint R(gint n) { return g_rand_int_range(rnd, 0, n); }
static gint failures;

static void same(const gchar* what, const gchar* input, gchar* c, gchar* r) {
    if (g_strcmp0(c, r) != 0 && failures++ < 5) printf("DIFF %s\n  input: %s\n  C:    %s\n  Rust: %s\n", what, input, c, r);
    g_free(c);
    g_free(r);
}

static gchar* dump(gboolean ok, PreviewDoc* d) {
    GString* s = g_string_new(NULL);
    g_string_append_printf(s, "%d len %zu: ", ok, d->text->len);
    g_string_append_len(s, d->text->str, (gssize)d->text->len);
    for (guint i = 0; i < d->spans->len; i++) {
        PreviewSpan* sp = &g_array_index(d->spans, PreviewSpan, i);
        g_string_append_printf(s, " [%d-%d %d]", sp->start, sp->end, sp->style);
    }
    return g_string_free(s, FALSE);
}

static const gchar* REQ[] = {
    ".TH LS 1 \"2024-01-01\" \"GNU coreutils\" \"User Commands\"", ".TH X", ".TH X 8 \"\" src", ".Dt LS 1",
    ".SH NAME", ".SH \"SEE ALSO\"", ".Sh DESCRIPTION", ".SS Options", ".Ss sub", ".PP", ".LP", ".P", ".Pp",
    ".sp", ".TP", ".TQ", ".IP \\(bu 2", ".IP", ".It Fl a", ".RS", ".RS 4", ".RE", ".br", ".nf", ".fi", ".EX",
    ".EE", ".Bd -literal", ".Ed", ".TS", ".TE", ".B bold text", ".SB small", ".Fl v", ".Nm ls", ".Cm cmd",
    ".I italic", ".Ar file", ".Pa /etc", ".Em emph", ".BR ls (1)", ".RB [ \\-a ]", ".IR file .txt", ".RI a b c",
    ".BI x y", ".IB p q", ".Nd list files", ".Xr grep 1", ".Xr", ".UR https://x", ".UE", ".MT a@b", ".so man1/x.1",
    ".SY ls", ".OP \\-a", ".OP \\-f file", ".OP", ".YS", ".Op x", ".Dl code", ".Li lit", ".Va v", ".Ev HOME",
    ".Dv D", ".Er E", ".Ic ic", ".Sx s", ".Ql q", ".ad l", ".\\\" comment", ". \\\" spaced comment", "'br",
    ".  PP", ".\tSH TAB", ".", ".de XX", ".ds R ®", ".\\\"",
};

static const gchar* TEXT[] = {
    "plain text", "\\fBbold\\fR and \\fIitalic\\fP done", "\\f(BIboth\\fR x", "\\f[B]br\\f[] x", "\\f[I]x",
    "\\(em dash \\(bu \\(xx \\(co", "\\[em] \\[u00E9] \\[uD800] \\[u110000] \\[u41] \\[zz] \\[", "\\*(lq q \\*(rq",
    "\\*R \\*[lq] \\*[] \\*x", "\\s+1big\\s0 \\s-2 \\s12", "a\\-b \\e \\\\ \\~ \\  \\0", "\\&. \\| \\^ \\) \\c \\: \\/ \\,",
    "text \\\" comment here", "\\. \\' \\` \\z", "end\\", "", "", "  indented", "\ttab\there", "é ü 日本",
    "\xff bad \xc3", "allbox;", "l l l.", "c s s.", "a\tb\tc", "one;two", "Last.", "x;", "\\(", "\\(e", "\\*(",
    "\\[u", "\\fP prev",
};

static gchar* random_page(void) {
    GString* s = g_string_new(NULL);
    gint n = R(60);
    for (gint i = 0; i < n; i++) {
        if (R(3) == 0) g_string_append(s, REQ[R(G_N_ELEMENTS(REQ))]);
        else {
            gint k = 1 + R(3);
            for (gint j = 0; j < k; j++) {
                if (j > 0) g_string_append_c(s, ' ');
                g_string_append(s, TEXT[R(G_N_ELEMENTS(TEXT))]);
            }
        }
        g_string_append(s, R(10) ? "\n" : "\r\n");
    }
    return g_string_free(s, FALSE);
}

int main(int argc, char** argv) {
    gint iters = argc > 1 ? atoi(argv[1]) : 20000;
    rnd = g_rand_new_with_seed(argc > 2 ? atoi(argv[2]) : 42);
    gint any = 0;
    for (gint it = 0; it < iters; it++) {
        gchar* page = random_page();
        gsize len = strlen(page);
        if (R(20) == 0 && len > 0) len = (gsize)R((gint)len); /* cut */
        /* C reads past its string after a "\\f" (and "\\f(" with < 2 chars) at the end of a line: not compared */
        for (gsize k = len >= 4 ? len - 4 : 0; k + 1 < len; k++) {
            if (page[k] == '\\' && page[k + 1] == 'f') {
                len = k;
                break;
            }
        }
        PreviewDoc* dc = preview_doc_new();
        PreviewDoc* dr = preview_doc_new();
        if (R(3) == 0) {
            preview_doc_append(dc, PREVIEW_STYLE_BOLD, "Before ");
            preview_doc_append(dr, PREVIEW_STYLE_BOLD, "Before ");
        }
        gboolean bc = c_man_view_append(dc, page, len);
        gboolean br = man_view_append(dr, page, len);
        any += bc;
        same("append", page, dump(bc, dc), dump(br, dr));
        preview_doc_free(dc);
        preview_doc_free(dr);
        gchar** lines = g_strsplit(page, "\n", -1);
        for (gint i = 0; lines[i] != NULL; i++) same("plain", lines[i], c_man_view_plain(lines[i]), man_view_plain(lines[i]));
        g_strfreev(lines);
        g_free(page);
    }
    printf("%d iterations, %d differences (%d pages)\n", iters, failures, any);
    return failures != 0;
}
