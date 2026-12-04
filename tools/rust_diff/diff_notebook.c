/* Differential test: old C notebook (c_*) vs the Rust port */
#include "formats/notebook.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

gchar* c_notebook_to_markdown(const gchar* text, gsize len, NotebookInfo* info, GError** error);
void c_notebook_info_clear(NotebookInfo* info);
gchar* c_notebook_inline_attachments(const gchar* source, NotebookAttachmentFunc func, gpointer data);
gchar* c_notebook_data_uri(const gchar* mime, const gchar* b64);
gchar* c_notebook_strip_ansi(const gchar* text);

static GRand* rnd;
static gint R(gint n) { return g_rand_int_range(rnd, 0, n); }
static gint failures;

/* A damaged copy of data[0..len): 1 to 4 random bytes replaced, inserted or
 * removed, often bytes that matter (invalid UTF-8, NUL, controls, syntax).
 * Returns a NUL-terminated copy, its length in *out_len. */
static gchar* damage(const gchar* data, gsize len, gboolean allow_nul, gsize* out_len) {
    static const guchar SPECIAL[] = { 0, 0xff, 0xc3, 0xe2, 0xf0, 0x80, '\t', '\r', '\n', '<', '>', '&', '"', '\'',
                                      '[', ']', '{', '}', ':', ',', '-', '#', ' ', '\\', '|', 0x1b };
    gchar* copy = g_malloc(len + 8);
    memcpy(copy, data, len);
    gsize n = len;
    for (gint k = 1 + R(4); k > 0 && n > 0; k--) {
        gsize at = (gsize)R((gint)n);
        guchar b = R(2) ? SPECIAL[R(sizeof SPECIAL)] : (guchar)R(256);
        if (b == 0 && !allow_nul) b = 'x';
        gint op = R(4);
        if (op == 0 && n < len + 4) {
            memmove(copy + at + 1, copy + at, n - at);
            copy[at] = (gchar)b;
            n++;
        } else if (op == 1 && n > 1) {
            memmove(copy + at, copy + at + 1, n - at - 1);
            n--;
        } else {
            copy[at] = (gchar)b;
        }
    }
    copy[n] = '\0';
    *out_len = n;
    return copy;
}

static void same(const gchar* what, const gchar* input, gchar* c, gchar* r) {
    if (g_strcmp0(c, r) != 0 && failures++ < 5) {
        printf("DIFF %s\n  input: %.500s\n  C:     %.1000s\n  Rust:  %.1000s\n", what, input ? input : "(null)", c ? c : "(null)", r ? r : "(null)");
    }
    g_free(c);
    g_free(r);
}

static gchar* dump_result(const gchar* md, const NotebookInfo* info, const GError* err) {
    return g_strdup_printf("md=%s|n_cells=%u|n_code=%u|lang=%s|kernel=%s|err=%u:%d:%s",
                           md ? md : "(null)",
                           info ? info->n_cells : 0u,
                           info ? info->n_code : 0u,
                           info && info->language ? info->language : "(null)",
                           info && info->kernel ? info->kernel : "(null)",
                           err ? err->domain : 0u,
                           err ? err->code : 0,
                           err && err->message ? err->message : "(null)");
}

static void check_notebook(const gchar* text, gsize len) {
    NotebookInfo ic = { 99, 99, NULL, NULL };
    NotebookInfo ir = { 99, 99, NULL, NULL };
    GError *ec = NULL, *er = NULL;
    gboolean use_info = R(4) != 0;
    gchar* mc = c_notebook_to_markdown(text, len, use_info ? &ic : NULL, &ec);
    gchar* mr = notebook_to_markdown(text, len, use_info ? &ir : NULL, &er);
    same("to_markdown", text, dump_result(mc, use_info ? &ic : NULL, ec), dump_result(mr, use_info ? &ir : NULL, er));
    g_free(mc);
    g_free(mr);
    c_notebook_info_clear(&ic);
    notebook_info_clear(&ir);
    if (ic.language != NULL || ic.kernel != NULL || ir.language != NULL || ir.kernel != NULL) {
        if (failures++ < 5) printf("DIFF info_clear left non-NULL\n");
    }
    g_clear_error(&ec);
    g_clear_error(&er);
}

static gchar* test_attach_cb(const gchar* name, gpointer data) {
    (void)data;
    if (strcmp(name, "hit.png") == 0 || strcmp(name, "my shot.png") == 0) {
        return g_strdup_printf("data:image/png;base64,QUJD(%s)", name);
    }
    return NULL;
}

static const gchar* ANSI_PIECES[] = {
    "plain", "\x1b[1;31mred\x1b[0m", "\x1b[m", "\x1b[", "\x1b[123", "\x1bX", "\x1b[38;5;196mtext", "a\nb\nc", "",
};

static const gchar* ATTACH_PIECES[] = {
    "![a](attachment:hit.png)", "![b](attachment:my%20shot.png)", "![c](attachment:miss.png)",
    "![d](attachment:%ZZbad)", "attachment:hit.png ", "'attachment:hit.png'", "\"attachment:hit.png\"",
    "<attachment:hit.png>", "attachment:hit.png\tmore", "attachment:hit.png\nend", "no attach", "",
};

static const gchar* CELLS[] = {
    "{\"cell_type\": \"markdown\", \"source\": \"# Title\\n![p](attachment:a%20b.png)\", \"attachments\": {\"a b.png\": {\"text/plain\": \"skip\", \"image/png\": \"QU JD\\n\"}}}",
    "{\"cell_type\": \"heading\", \"source\": [\"Line 1\\n\", \"Line 2\"]}",
    "{\"cell_type\": \"raw\", \"source\": \"raw ```block```\"}",
    "{\"cell_type\": \"code\", \"execution_count\": 1, \"source\": \"print(1)\", \"outputs\": [{\"output_type\": \"stream\", \"name\": \"stdout\", \"text\": \"hello\\n\"}]}",
    "{\"cell_type\": \"code\", \"execution_count\": null, \"source\": [\"x = 1\\n\", \"```\\n\"], \"outputs\": [{\"output_type\": \"stream\", \"name\": \"stderr\", \"text\": \"\\x1b[31merr\\x1b[0m\"}]}",
    "{\"cell_type\": \"code\", \"prompt_number\": 2, \"input\": \"y\", \"outputs\": [{\"output_type\": \"pyout\", \"text/plain\": \"42\"}]}",
    "{\"cell_type\": \"code\", \"execution_count\": 3, \"source\": \"df\", \"outputs\": [{\"output_type\": \"execute_result\", \"data\": {\"text/html\": \"<table><thead><tr><th>a</th></tr></thead><tbody><tr><td>1</td></tr></tbody></table>\", \"text/plain\": \"a\\n1\"}}]}",
    "{\"cell_type\": \"code\", \"execution_count\": 4, \"source\": \"p\", \"outputs\": [{\"output_type\": \"display_data\", \"data\": {\"text/html\": \"<div></div><script>x()</script>\", \"text/plain\": \"Plot\"}}]}",
    "{\"cell_type\": \"code\", \"execution_count\": 5, \"source\": \"h\", \"outputs\": [{\"output_type\": \"display_data\", \"data\": {\"text/html\": \"<script>x()</script>\"}}]}",
    "{\"cell_type\": \"code\", \"execution_count\": 6, \"source\": \"m\", \"outputs\": [{\"output_type\": \"display_data\", \"data\": {\"text/markdown\": \"**bold**\"}}]}",
    "{\"cell_type\": \"code\", \"execution_count\": 7, \"source\": \"i\", \"outputs\": [{\"output_type\": \"display_data\", \"data\": {\"image/jpeg\": \"QU JD\\r\\n\"}}]}",
    "{\"cell_type\": \"code\", \"execution_count\": 8, \"source\": \"s\", \"outputs\": [{\"output_type\": \"display_data\", \"data\": {\"image/svg+xml\": \"<svg/>\"}}]}",
    "{\"cell_type\": \"code\", \"execution_count\": 9, \"source\": \"l1\", \"outputs\": [{\"output_type\": \"execute_result\", \"data\": {\"text/latex\": \"  $x^2$  \", \"text/plain\": \"x**2\"}}]}",
    "{\"cell_type\": \"code\", \"execution_count\": 10, \"source\": \"l2\", \"outputs\": [{\"output_type\": \"display_data\", \"data\": {\"text/latex\": \"$$x^2$$\"}}]}",
    "{\"cell_type\": \"code\", \"execution_count\": 11, \"source\": \"l3\", \"outputs\": [{\"output_type\": \"display_data\", \"data\": {\"text/latex\": \"\\\\[x\\\\]\"}}]}",
    "{\"cell_type\": \"code\", \"execution_count\": 12, \"source\": \"l4\", \"outputs\": [{\"output_type\": \"display_data\", \"data\": {\"text/latex\": \"$\"}}]}",
    "{\"cell_type\": \"code\", \"execution_count\": 13, \"source\": \"l5\", \"outputs\": [{\"output_type\": \"display_data\", \"data\": {\"text/latex\": \"\\\\begin{align}a\\\\end{align}\"}}]}",
    "{\"cell_type\": \"code\", \"execution_count\": 14, \"source\": \"l6\", \"outputs\": [{\"output_type\": \"display_data\", \"data\": {\"text/latex\": \"\\\\begin{tabular}a\\\\end{tabular}\", \"text/plain\": \"tbl\"}}]}",
    "{\"cell_type\": \"code\", \"execution_count\": \"null\", \"source\": \"e1\", \"outputs\": [{\"output_type\": \"error\", \"traceback\": [\"\\x1b[31mTrace\", \"line 2\"]}]}",
    "{\"cell_type\": \"code\", \"source\": \"e2\", \"outputs\": [{\"output_type\": \"pyerr\", \"traceback\": [], \"ename\": \"ValErr\", \"evalue\": \"bad\"}]}",
    "{\"cell_type\": \"code\", \"source\": \"e3\", \"outputs\": [{\"output_type\": \"error\"}]}",
    "{}",
};

static gchar* join_pieces(const gchar** pieces, gsize n, gint max_count) {
    GString* s = g_string_new(NULL);
    gint k = R(max_count);
    for (gint i = 0; i < k; i++) {
        g_string_append(s, pieces[R((gint)n)]);
    }
    return g_string_free(s, FALSE);
}

static gchar* random_notebook(gint it) {
    gint kind = R(12);
    if (kind == 0) return g_strdup("");
    if (kind == 1) return g_strdup("{bad json");
    if (kind == 2) return g_strdup("{\"a\": 1}");
    if (kind == 3) return g_strdup("{\"cells\": 123}");
    if (kind == 4) return g_strdup("{\"worksheets\": [{\"cells\": \"bad\"}]}");
    if (kind == 5) {
        /* Long stream output (60, 61, 62 lines) to test singular & plural ngettext */
        gint lines = 59 + R(5);
        GString* s = g_string_new("{\"cells\": [{\"cell_type\": \"code\", \"source\": \"x\", \"outputs\": [{\"output_type\": \"stream\", \"text\": \"");
        for (gint i = 0; i < lines; i++) g_string_append_printf(s, "l%d\\n", i);
        g_string_append(s, R(2) ? "last" : "");
        g_string_append(s, "\"}]}]}");
        return g_string_free(s, FALSE);
    }
    if (it < 6 || (kind == 6 && R(500) == 0)) {
        /* Oversized image (> 4 MiB) and oversized SVG */
        gsize sz = NOTEBOOK_MAX_IMAGE + (it % 2 ? 16 : 0);
        gchar* big = g_malloc(sz + 1);
        memset(big, 'A', sz);
        big[sz] = '\0';
        gchar* out = R(2)
            ? g_strdup_printf("{\"cells\": [{\"cell_type\": \"code\", \"source\": \"x\", \"outputs\": [{\"output_type\": \"display_data\", \"data\": {\"image/png\": \"%s\"}}]}]}", big)
            : g_strdup_printf("{\"cells\": [{\"cell_type\": \"code\", \"source\": \"x\", \"outputs\": [{\"output_type\": \"display_data\", \"data\": {\"image/svg+xml\": \"%s\", \"text/plain\": \"fb\"}}]}]}", big);
        g_free(big);
        return out;
    }

    GString* nb = g_string_new("{");
    if (R(3) != 0) {
        g_string_append(nb, R(2)
            ? "\"metadata\": {\"language_info\": {\"name\": \"python\"}, \"kernelspec\": {\"display_name\": \"Python 3\"}}, "
            : "\"metadata\": {\"kernelspec\": {\"language\": \"julia\", \"display_name\": \"Julia\"}}, ");
    }
    gboolean v3 = R(4) == 0;
    g_string_append(nb, v3 ? "\"worksheets\": [{\"cells\": [" : "\"cells\": [");
    gint n = R(8);
    for (gint i = 0; i < n; i++) {
        if (i > 0) g_string_append(nb, ", ");
        g_string_append(nb, CELLS[R(G_N_ELEMENTS(CELLS))]);
    }
    g_string_append(nb, v3 ? "]}]}" : "]}");
    return g_string_free(nb, FALSE);
}

int main(int argc, char** argv) {
    gint iters = argc > 1 ? atoi(argv[1]) : 20000;
    rnd = g_rand_new_with_seed(argc > 2 ? atoi(argv[2]) : 1);

    for (gint i = 3; i < argc; i++) {
        gchar* data = NULL;
        gsize len = 0;
        if (!g_file_get_contents(argv[i], &data, &len, NULL)) continue;
        check_notebook(data, len);
        for (gint d = 0; d < 20 && len > 0; d++) {
            gsize cut = (gsize)R((gint)len);
            check_notebook(data, cut);
            gchar* copy = g_memdup2(data, len);
            copy[R((gint)len)] ^= (gchar)(1 + R(254));
            check_notebook(copy, len);
            g_free(copy);
        }
        for (gint d = 0; d < 300; d++) {
            gsize n;
            gchar* bad = damage(data, len, TRUE, &n);
            check_notebook(bad, n);
            g_free(bad);
        }
        g_free(data);
    }

    for (gint it = 0; it < iters; it++) {
        gchar* ansi = join_pieces(ANSI_PIECES, G_N_ELEMENTS(ANSI_PIECES), 8);
        same("strip_ansi", ansi, c_notebook_strip_ansi(ansi), notebook_strip_ansi(ansi));
        g_free(ansi);

        static const gchar* B64[] = { "QUJD", "QU JD\n\r\t\f\v==", "", "   " };
        const gchar* b64 = B64[R(G_N_ELEMENTS(B64))];
        same("data_uri", b64, c_notebook_data_uri("image/png", b64), notebook_data_uri("image/png", b64));

        gchar* att = join_pieces(ATTACH_PIECES, G_N_ELEMENTS(ATTACH_PIECES), 6);
        same("inline_attachments", att,
             c_notebook_inline_attachments(att, test_attach_cb, NULL),
             notebook_inline_attachments(att, test_attach_cb, NULL));
        g_free(att);

        gchar* nb = random_notebook(it);
        gsize len = strlen(nb);
        if (R(20) == 0 && len > 0) len = (gsize)R((gint)len);
        check_notebook(nb, len);
        g_free(nb);
    }
    printf("%d iterations, %d differences\n", iters, failures);
    return failures != 0;
}
