/* Differential test: old C ipynb_doc (c_*, git show <port>~1) vs the Rust
 * port. usage: run <count> <seed> [notebook.ipynb...]. Random notebooks
 * (nbformat 4.0-4.5 and wrong ones, cells of every type and odd ones,
 * streams, errors, rich outputs with HTML, Markdown, images, formulas,
 * text, attachments, folding metadata, strange members, escapes) and the
 * given files are parsed by both, then edited by the same random sequence
 * of every operation (GLib's random generator seeded alike for the ids);
 * after each step the JSON, the kernel fields, every cell (type, source,
 * Markdown, count, flags, key, outputs at random line limits) and the
 * results are compared. */
#include "jupyter/ipynb_doc.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

IpynbDoc* c_ipynb_doc_parse(const gchar* text, gsize len, GError** error);
IpynbDoc* c_ipynb_doc_new(void);
void c_ipynb_doc_free(IpynbDoc* doc);
gchar* c_ipynb_doc_to_json(const IpynbDoc* doc);
const gchar* c_ipynb_doc_language(const IpynbDoc* doc);
const gchar* c_ipynb_doc_file_extension(const IpynbDoc* doc);
const gchar* c_ipynb_doc_kernel(const IpynbDoc* doc);
guint c_ipynb_doc_n_cells(const IpynbDoc* doc);
IpynbCellType c_ipynb_doc_cell_type(const IpynbDoc* doc, guint index);
gchar* c_ipynb_doc_cell_source(const IpynbDoc* doc, guint index);
gchar* c_ipynb_doc_cell_markdown(const IpynbDoc* doc, guint index);
void c_ipynb_doc_set_source(IpynbDoc* doc, guint index, const gchar* source);
void c_ipynb_doc_set_type(IpynbDoc* doc, guint index, IpynbCellType type);
gint c_ipynb_doc_cell_execution_count(const IpynbDoc* doc, guint index);
GPtrArray* c_ipynb_doc_cell_outputs(const IpynbDoc* doc, guint index, guint max_lines);
gboolean c_ipynb_doc_clear_outputs(IpynbDoc* doc, guint index);
gboolean c_ipynb_doc_cell_flag(const IpynbDoc* doc, guint index, IpynbCellFlag flag);
gboolean c_ipynb_doc_set_cell_flag(IpynbDoc* doc, guint index, IpynbCellFlag flag, gboolean on);
guint c_ipynb_doc_insert_cell(IpynbDoc* doc, guint index, IpynbCellType type);
void c_ipynb_doc_remove_cell(IpynbDoc* doc, guint index);
IpynbCell* c_ipynb_doc_take_cell(IpynbDoc* doc, guint index);
guint c_ipynb_doc_put_cell(IpynbDoc* doc, guint index, IpynbCell* cell);
void c_ipynb_cell_free(IpynbCell* cell);
IpynbCell* c_ipynb_doc_copy_cell(const IpynbDoc* doc, guint index);
guint c_ipynb_doc_paste_cell(IpynbDoc* doc, guint index, const IpynbCell* cell);
gboolean c_ipynb_doc_merge_cells(IpynbDoc* doc, guint first, guint last);
void c_ipynb_doc_move_cell(IpynbDoc* doc, guint from, guint to);
gchar** c_ipynb_split_source(const gchar* source, glong start, glong end);
guint c_ipynb_doc_split_cell(IpynbDoc* doc, guint index, gchar** parts);
guint c_ipynb_doc_cell_key(const IpynbDoc* doc, guint index);
gint c_ipynb_doc_find_cell(const IpynbDoc* doc, guint key);
void c_ipynb_doc_set_execution_count(IpynbDoc* doc, guint index, gint count);
gboolean c_ipynb_doc_append_output(IpynbDoc* doc, guint index, const gchar* json, gsize len, GError** error);
const gchar* c_ipynb_doc_kernel_name(const IpynbDoc* doc);
gboolean c_ipynb_doc_set_kernel_info(IpynbDoc* doc, const gchar* kernelspec, const gchar* language_info);

static gint failures;
static glong compared, docs_parsed, steps;
static GRand* rnd;

static void same(const gchar* what, const gchar* ctx, gchar* c, gchar* r) {
    compared++;
    if (g_strcmp0(c, r) != 0 && failures++ < 5) {
        gsize i = 0;
        while (c && r && c[i] != '\0' && c[i] == r[i]) i++;
        gsize from = i > 300 ? i - 300 : 0;
        printf("DIFF %s at %zu\n  input: %.600s\n  C:    %.900s\n  Rust: %.900s\n", what, i, ctx, c ? c + from : "(null)",
               r ? r + from : "(null)");
    }
    g_free(c);
    g_free(r);
}

static gchar* error_text(GError** error) {
    gchar* s = *error ? g_strdup_printf("ERR %s %d %s", g_quark_to_string((*error)->domain), (*error)->code, (*error)->message)
                      : g_strdup("ok");
    g_clear_error(error);
    return s;
}

static gchar* strv_text(gchar** v) {
    if (v == NULL) return g_strdup("NULL");
    gchar* s = g_strjoinv("|", v);
    g_strfreev(v);
    return s;
}

static gchar* outputs_text(GPtrArray* list) {
    GString* s = g_string_new(NULL);
    for (guint i = 0; i < list->len; i++) {
        const IpynbOutput* o = g_ptr_array_index(list, i);
        g_string_append_printf(s, "[%d r%d <%s> %s ", o->kind, o->result, o->text ? o->text : "NULL", o->mime ? o->mime : "NULL");
        if (o->image != NULL) {
            gsize n = 0;
            const guchar* b = g_bytes_get_data(o->image, &n);
            gchar* sum = g_compute_checksum_for_data(G_CHECKSUM_MD5, b, n);
            g_string_append_printf(s, "%zu:%s", n, sum);
            g_free(sum);
        }
        g_string_append(s, "]");
    }
    g_ptr_array_unref(list);
    return g_string_free(s, FALSE);
}

/* Everything one side shows of the notebook */
static gchar* state(IpynbDoc* d, gboolean rust) {
    GString* s = g_string_new(NULL);
    gchar* json = rust ? ipynb_doc_to_json(d) : c_ipynb_doc_to_json(d);
    const gchar* lang = rust ? ipynb_doc_language(d) : c_ipynb_doc_language(d);
    const gchar* ext = rust ? ipynb_doc_file_extension(d) : c_ipynb_doc_file_extension(d);
    const gchar* kernel = rust ? ipynb_doc_kernel(d) : c_ipynb_doc_kernel(d);
    const gchar* kname = rust ? ipynb_doc_kernel_name(d) : c_ipynb_doc_kernel_name(d);
    g_string_append_printf(s, "%s\nlang %s ext %s kernel %s name %s\n", json, lang ? lang : "NULL", ext ? ext : "NULL",
                           kernel ? kernel : "NULL", kname ? kname : "NULL");
    g_free(json);
    guint n = rust ? ipynb_doc_n_cells(d) : c_ipynb_doc_n_cells(d);
    for (guint i = 0; i <= n; i++) { /* one past the end too */
        gchar* src = rust ? ipynb_doc_cell_source(d, i) : c_ipynb_doc_cell_source(d, i);
        gchar* md = rust ? ipynb_doc_cell_markdown(d, i) : c_ipynb_doc_cell_markdown(d, i);
        guint max = (i * 7) % 5;
        gchar* outs = outputs_text(rust ? ipynb_doc_cell_outputs(d, i, max) : c_ipynb_doc_cell_outputs(d, i, max));
        guint key = rust ? ipynb_doc_cell_key(d, i) : c_ipynb_doc_cell_key(d, i);
        g_string_append_printf(s, "cell %u t%d count %d flags %d%d%d key %u find %d\n<%s>\n<%s>\n%s\n", i,
                               rust ? ipynb_doc_cell_type(d, i) : c_ipynb_doc_cell_type(d, i),
                               rust ? ipynb_doc_cell_execution_count(d, i) : c_ipynb_doc_cell_execution_count(d, i),
                               rust ? ipynb_doc_cell_flag(d, i, 0) : c_ipynb_doc_cell_flag(d, i, 0),
                               rust ? ipynb_doc_cell_flag(d, i, 1) : c_ipynb_doc_cell_flag(d, i, 1),
                               rust ? ipynb_doc_cell_flag(d, i, 2) : c_ipynb_doc_cell_flag(d, i, 2), key,
                               rust ? ipynb_doc_find_cell(d, key + i % 2) : c_ipynb_doc_find_cell(d, key + i % 2), src, md, outs);
        g_free(src);
        g_free(md);
        g_free(outs);
    }
    return g_string_free(s, FALSE);
}

static const gchar* pick(const gchar* const* items, gint n) { return items[g_rand_int_range(rnd, 0, n)]; }
#define PICK(a) pick(a, G_N_ELEMENTS(a))

static const gchar* const TEXTS[] = { "print(1)\n", "x = 2", "", "\n", "# Title\n\nbody", "été ☃\n", "a\\b \"q\"",
                                      "tab\there\r\n", "\\u0001ctl", "line1\nline2\nline3\nline4\nline5\n", "\x1b[31mred\x1b[0m\n",
                                      "![p](attachment:img.png)", "attachment:a%20b.png", "  \n \n", "\\u000b\\u000c\n", "\\u000b" };

static void json_str(GString* s, const gchar* text) {
    g_string_append_c(s, '"');
    for (const gchar* p = text; *p; p++) {
        if (*p == '"' || *p == '\\') {
            if (*p == '\\' && p[1] == 'u') g_string_append_c(s, '\\'); /* keep \u escapes as text */
            else g_string_append_c(s, '\\');
        }
        if (*p == '\n') g_string_append(s, "\\n");
        else if (*p == '\r') g_string_append(s, "\\r");
        else if (*p == '\t') g_string_append(s, "\\t");
        else if ((guchar)*p < 0x20) g_string_append_printf(s, "\\u%04x", (guchar)*p);
        else g_string_append_c(s, *p);
    }
    g_string_append_c(s, '"');
}

/* A string or an array of lines */
static void multiline(GString* s, const gchar* text) {
    if (g_rand_boolean(rnd)) {
        json_str(s, text);
        return;
    }
    g_string_append_c(s, '[');
    gchar** lines = g_strsplit(text, "\n", -1);
    gboolean first = TRUE;
    for (gint i = 0; lines[i] != NULL; i++) {
        if (lines[i][0] == '\0' && lines[i + 1] == NULL) break;
        gchar* l = lines[i + 1] != NULL ? g_strconcat(lines[i], "\n", NULL) : g_strdup(lines[i]);
        if (!first) g_string_append_c(s, ',');
        json_str(s, l);
        first = FALSE;
        g_free(l);
    }
    if (g_rand_int_range(rnd, 0, 10) == 0) g_string_append(s, first ? "1" : ",1");
    g_strfreev(lines);
    g_string_append_c(s, ']');
}

static const gchar* const B64[] = { "iVBORw0KGgoAAAANSUhEUg==", "/9j/4AAQSkZJRg==\n", "R0lGODlhAQABAAAAACw=", "", "!!!", "QUJD\nREVG" };

static void random_data(GString* s) {
    static const gchar* const MIMES[] = { "text/html", "text/markdown", "image/png", "image/jpeg", "image/gif", "image/svg+xml",
                                          "text/latex", "text/plain", "application/json", "application/javascript",
                                          "application/vnd.jupyter.widget-view+json" };
    static const gchar* const HTML[] = { "<table><tr><td>1</td></tr></table>", "<script>x()</script>", "<b>bold</b>",
                                         "<iframe src=x></iframe>", "<div>" };
    static const gchar* const LATEX[] = { "$$x^2$$", " $a$ ", "\\[y\\]", "\\(z\\)", "\\begin{equation}e\\end{equation}",
                                          "\\begin{tabular}x", "$", "\\begin{align*}a&=b\\end{align*}\n", "plain", "\\u000b$a$\\u000b", "\\u000c$b$ " };
    g_string_append_c(s, '{');
    gint n = g_rand_int_range(rnd, 0, 5);
    for (gint i = 0; i < n; i++) {
        const gchar* mime = PICK(MIMES);
        if (i > 0) g_string_append_c(s, ',');
        g_string_append_printf(s, "\"%s\":", mime);
        if (g_str_has_prefix(mime, "image/") && strcmp(mime, "image/svg+xml") != 0) multiline(s, PICK(B64));
        else if (strcmp(mime, "text/html") == 0) multiline(s, PICK(HTML));
        else if (strcmp(mime, "text/latex") == 0) multiline(s, PICK(LATEX));
        else if (strcmp(mime, "image/svg+xml") == 0) multiline(s, "<svg>\n<rect/>\n</svg>\n");
        else if (g_str_has_prefix(mime, "application/") && g_rand_boolean(rnd)) g_string_append(s, "{\"a\": [1, 2.50, true]}");
        else multiline(s, PICK(TEXTS));
    }
    g_string_append_c(s, '}');
}

static void random_output(GString* s) {
    switch (g_rand_int_range(rnd, 0, 5)) {
    case 0:
        g_string_append_printf(s, "{\"output_type\": \"stream\", \"name\": \"%s\", \"text\": ", g_rand_boolean(rnd) ? "stdout" : "stderr");
        multiline(s, PICK(TEXTS));
        g_string_append_c(s, '}');
        break;
    case 1:
        g_string_append(s, "{\"output_type\": \"error\"");
        if (g_rand_boolean(rnd)) g_string_append(s, ", \"ename\": \"ValueError\"");
        if (g_rand_boolean(rnd)) g_string_append(s, ", \"evalue\": \"bad \\u00e9\"");
        if (g_rand_boolean(rnd)) {
            g_string_append(s, ", \"traceback\": ");
            g_string_append(s, PICK(((const gchar* const[]){ "[]", "[\"\\u001b[0;31mTrace\\u001b[0m\", \"line 2\"]", "[\"\", 3, \"x\"]", "\"no\"" })));
        }
        g_string_append_c(s, '}');
        break;
    case 2:
    case 3:
        g_string_append_printf(s, "{\"output_type\": \"%s\", \"data\": ", g_rand_boolean(rnd) ? "execute_result" : "display_data");
        random_data(s);
        if (g_rand_boolean(rnd)) g_string_append(s, ", \"execution_count\": 3");
        g_string_append(s, ", \"metadata\": {}}");
        break;
    default:
        g_string_append(s, PICK(((const gchar* const[]){ "{\"output_type\": \"other\"}", "{}", "[]", "\"x\"",
                                                         "{\"output_type\": \"stream\"}" })));
    }
}

static void random_cell(GString* s, gint minor) {
    static const gchar* const TYPES[] = { "code", "markdown", "raw", "other" };
    if (g_rand_int_range(rnd, 0, 25) == 0) {
        g_string_append(s, PICK(((const gchar* const[]){ "1", "\"cell\"", "[]", "null" })));
        return;
    }
    const gchar* type = g_rand_int_range(rnd, 0, 20) == 0 ? NULL : PICK(TYPES);
    g_string_append(s, "{");
    if (type) g_string_append_printf(s, "\"cell_type\": \"%s\", ", type);
    if (minor >= 5 && g_rand_int_range(rnd, 0, 4) != 0) g_string_append_printf(s, "\"id\": \"%08x\", ", g_rand_int_range(rnd, 0, 8));
    if (g_rand_int_range(rnd, 0, 6) != 0) {
        g_string_append(s, "\"metadata\": ");
        switch (g_rand_int_range(rnd, 0, 7)) {
        case 0: g_string_append(s, "{\"jp-MarkdownHeadingCollapsed\": true}"); break;
        case 1: g_string_append(s, "{\"collapsed\": true, \"jupyter\": {\"outputs_hidden\": true}}"); break;
        case 2: g_string_append(s, "{\"jupyter\": {\"source_hidden\": true}, \"tags\": [\"x\"]}"); break;
        case 3: g_string_append(s, "{\"jupyter\": \"weird\", \"collapsed\": false}"); break;
        case 4: g_string_append(s, "[]"); break;
        default: g_string_append(s, "{}");
        }
        g_string_append(s, ", ");
    }
    if (g_rand_int_range(rnd, 0, 3) == 0) {
        g_string_append(s, "\"attachments\": ");
        if (g_rand_int_range(rnd, 0, 6) == 0) g_string_append(s, "\"none\"");
        else {
            g_string_append(s, "{");
            gint n = g_rand_int_range(rnd, 0, 3);
            for (gint i = 0; i < n; i++) {
                g_string_append_printf(s, "%s\"%s\": {\"%s\": ", i ? ", " : "", PICK(((const gchar* const[]){ "img.png", "a b.png", "c.gif" })),
                                       PICK(((const gchar* const[]){ "image/png", "image/gif", "text/plain" })));
                multiline(s, PICK(B64));
                g_string_append(s, "}");
            }
            g_string_append(s, "}");
        }
        g_string_append(s, ", ");
    }
    if (g_rand_int_range(rnd, 0, 2) == 0 || g_strcmp0(type, "code") == 0) {
        g_string_append_printf(s, "\"execution_count\": %s, ", PICK(((const gchar* const[]){ "null", "1", "42", "-3", "\"7\"", "1e2", "99999999999", "{}" })));
        g_string_append(s, "\"outputs\": ");
        if (g_rand_int_range(rnd, 0, 10) == 0) g_string_append(s, "\"none\"");
        else {
            g_string_append_c(s, '[');
            gint n = g_rand_int_range(rnd, 0, 4);
            for (gint i = 0; i < n; i++) {
                if (i) g_string_append(s, ", ");
                random_output(s);
            }
            g_string_append_c(s, ']');
        }
        g_string_append(s, ", ");
    }
    g_string_append(s, "\"source\": ");
    multiline(s, PICK(TEXTS));
    if (g_rand_int_range(rnd, 0, 8) == 0) g_string_append(s, ", \"zzz_unknown\": [1, {\"b\": null}], \"Aa\": 0.50");
    g_string_append(s, "}");
}

static gchar* random_notebook(void) {
    GString* s = g_string_new(NULL);
    if (g_rand_int_range(rnd, 0, 30) == 0) {
        g_string_append(s, PICK(((const gchar* const[]){ "[]", "{}", "{\"nbformat\": 3, \"cells\": []}", "{\"nbformat\": 4}",
                                                         "{\"nbformat\": 4, \"cells\": {}}", "not json", "{\"nbformat\": 4, \"cells\": []} x" })));
        return g_string_free(s, FALSE);
    }
    gint minor = g_rand_int_range(rnd, 0, 6);
    g_string_append(s, "{\n \"cells\": [");
    gint n = g_rand_int_range(rnd, 0, 7);
    for (gint i = 0; i < n; i++) {
        if (i) g_string_append(s, ",");
        random_cell(s, minor);
    }
    g_string_append(s, "],\n \"metadata\": ");
    switch (g_rand_int_range(rnd, 0, 5)) {
    case 0: g_string_append(s, "{\"kernelspec\": {\"display_name\": \"Python 3\", \"language\": \"python\", \"name\": \"python3\"}, "
                               "\"language_info\": {\"name\": \"python\", \"file_extension\": \".py\"}}"); break;
    case 1: g_string_append(s, "{\"kernelspec\": {\"language\": \"julia\", \"name\": 5}}"); break;
    case 2: g_string_append(s, "[]"); break;
    default: g_string_append(s, "{}");
    }
    g_string_append_printf(s, ",\n \"nbformat\": %s,\n \"nbformat_minor\": %s\n}", g_rand_int_range(rnd, 0, 15) ? "4" : "4.0",
                           PICK(((const gchar* const[]){ "0", "2", "4", "5", "5", "\"5\"", "1e1" })));
    if (minor < 0) g_string_append(s, "x");
    return g_string_free(s, FALSE);
}

static const gchar* const KERNELSPECS[] = { NULL, "{\"display_name\": \"Python 3\", \"language\": \"python\", \"name\": \"python3\"}",
                                            "{\"name\": \"ir\", \"display_name\": \"R\", \"language\": \"R\"}", "[1]", "{bad",
                                            "{\"name\": \"julia-1.9\"}" };
static const gchar* const LANGINFOS[] = { NULL, "{\"name\": \"python\", \"file_extension\": \".py\", \"version\": \"3.12\"}",
                                          "{\"name\": \"R\", \"file_extension\": \".r\"}", "{}", "3" };

/* One random operation on both; returns a text of its results */
static void random_step(IpynbDoc* dc, IpynbDoc* dr, const gchar* ctx) {
    guint n = c_ipynb_doc_n_cells(dc);
    guint i = g_rand_int_range(rnd, 0, n + 2), j = g_rand_int_range(rnd, 0, n + 2);
    guint32 seed = g_rand_int(rnd);
    gchar *rc = NULL, *rr = NULL;
    steps++;
    switch (g_rand_int_range(rnd, 0, 20)) {
    case 0: {
        const gchar* t = PICK(TEXTS);
        c_ipynb_doc_set_source(dc, i, t);
        ipynb_doc_set_source(dr, i, t);
        break;
    }
    case 1: {
        IpynbCellType t = g_rand_int_range(rnd, 0, 4);
        c_ipynb_doc_set_type(dc, i, t);
        ipynb_doc_set_type(dr, i, t);
        break;
    }
    case 2:
        if (g_rand_int_range(rnd, 0, 3) == 0) i = G_MAXUINT;
        rc = g_strdup_printf("%d", c_ipynb_doc_clear_outputs(dc, i));
        rr = g_strdup_printf("%d", ipynb_doc_clear_outputs(dr, i));
        break;
    case 3:
    case 4: {
        IpynbCellFlag f = g_rand_int_range(rnd, 0, 3);
        gboolean on = g_rand_int_range(rnd, 0, 3);
        rc = g_strdup_printf("%d", c_ipynb_doc_set_cell_flag(dc, i, f, on));
        rr = g_strdup_printf("%d", ipynb_doc_set_cell_flag(dr, i, f, on));
        break;
    }
    case 5: {
        IpynbCellType t = g_rand_int_range(rnd, 0, 4);
        g_random_set_seed(seed);
        rc = g_strdup_printf("%u", c_ipynb_doc_insert_cell(dc, i, t));
        g_random_set_seed(seed);
        rr = g_strdup_printf("%u", ipynb_doc_insert_cell(dr, i, t));
        break;
    }
    case 6:
        c_ipynb_doc_remove_cell(dc, i);
        ipynb_doc_remove_cell(dr, i);
        break;
    case 7: { /* take, then put back elsewhere or free */
        IpynbCell* cc = c_ipynb_doc_take_cell(dc, i);
        IpynbCell* cr = ipynb_doc_take_cell(dr, i);
        if ((cc == NULL) != (cr == NULL)) rc = g_strdup("take differs");
        else if (cc != NULL && g_rand_int_range(rnd, 0, 4) == 0) {
            c_ipynb_cell_free(cc);
            ipynb_cell_free(cr);
        } else if (cc != NULL) {
            rc = g_strdup_printf("%u", c_ipynb_doc_put_cell(dc, j, cc));
            rr = g_strdup_printf("%u", ipynb_doc_put_cell(dr, j, cr));
        }
        break;
    }
    case 8: { /* copy, then paste or put back */
        IpynbCell* cc = c_ipynb_doc_copy_cell(dc, i);
        IpynbCell* cr = ipynb_doc_copy_cell(dr, i);
        if ((cc == NULL) != (cr == NULL)) rc = g_strdup("copy differs");
        else if (cc != NULL && g_rand_boolean(rnd)) {
            g_random_set_seed(seed);
            rc = g_strdup_printf("%u", c_ipynb_doc_paste_cell(dc, j, cc));
            g_random_set_seed(seed);
            rr = g_strdup_printf("%u", ipynb_doc_paste_cell(dr, j, cr));
            c_ipynb_cell_free(cc);
            ipynb_cell_free(cr);
        } else if (cc != NULL) {
            c_ipynb_doc_remove_cell(dc, i);
            ipynb_doc_remove_cell(dr, i);
            rc = g_strdup_printf("%u", c_ipynb_doc_put_cell(dc, j, cc));
            rr = g_strdup_printf("%u", ipynb_doc_put_cell(dr, j, cr));
        }
        break;
    }
    case 9:
    case 10:
        if (g_rand_boolean(rnd)) j = i + g_rand_int_range(rnd, 0, 3);
        rc = g_strdup_printf("%d", c_ipynb_doc_merge_cells(dc, i, j));
        rr = g_strdup_printf("%d", ipynb_doc_merge_cells(dr, i, j));
        break;
    case 11:
        c_ipynb_doc_move_cell(dc, i, j);
        ipynb_doc_move_cell(dr, i, j);
        break;
    case 12: { /* split at random offsets, then split the cell */
        gchar* src = c_ipynb_doc_cell_source(dc, i);
        glong len = g_utf8_strlen(src, -1);
        glong a = g_rand_int_range(rnd, -2, len + 3), b = g_rand_boolean(rnd) ? a : g_rand_int_range(rnd, -2, len + 3);
        gchar** pc = c_ipynb_split_source(src, a, b);
        gchar** pr = ipynb_split_source(src, a, b);
        gchar* tc = pc ? g_strjoinv("|", pc) : g_strdup("NULL");
        gchar* tr = pr ? g_strjoinv("|", pr) : g_strdup("NULL");
        same("split_source", src, tc, tr);
        if (pc != NULL && pr != NULL) {
            g_random_set_seed(seed);
            rc = g_strdup_printf("%u", c_ipynb_doc_split_cell(dc, i, pc));
            g_random_set_seed(seed);
            rr = g_strdup_printf("%u", ipynb_doc_split_cell(dr, i, pr));
        }
        g_strfreev(pc);
        g_strfreev(pr);
        g_free(src);
        break;
    }
    case 13: {
        gint count = g_rand_int_range(rnd, -3, 200);
        c_ipynb_doc_set_execution_count(dc, i, count);
        ipynb_doc_set_execution_count(dr, i, count);
        break;
    }
    case 14:
    case 15:
    case 16: {
        GString* out = g_string_new(NULL);
        if (g_rand_int_range(rnd, 0, 4) == 0) /* a stream piece */
            g_string_printf(out, "{\"output_type\": \"stream\", \"name\": \"%s\", \"text\": \"%s\"}", g_rand_boolean(rnd) ? "stdout" : "stderr",
                            PICK(((const gchar* const[]){ "more\\n", "a", "", "x\\ny\\n" })));
        else random_output(out);
        gsize len = g_rand_int_range(rnd, 0, 12) == 0 ? (gsize)g_rand_int_range(rnd, 0, out->len + 1) : out->len;
        GError *ec = NULL, *er = NULL;
        gboolean okc = c_ipynb_doc_append_output(dc, i, out->str, len, &ec);
        gboolean okr = ipynb_doc_append_output(dr, i, out->str, len, &er);
        rc = g_strdup_printf("%d %s", okc, error_text(&ec));
        rr = g_strdup_printf("%d %s", okr, error_text(&er));
        g_string_free(out, TRUE);
        break;
    }
    case 17: {
        const gchar* ks = PICK(KERNELSPECS);
        const gchar* li = PICK(LANGINFOS);
        rc = g_strdup_printf("%d", c_ipynb_doc_set_kernel_info(dc, ks, li));
        rr = g_strdup_printf("%d", ipynb_doc_set_kernel_info(dr, ks, li));
        break;
    }
    default: { /* a cell key followed through the edits */
        guint kc = c_ipynb_doc_cell_key(dc, i), kr = ipynb_doc_cell_key(dr, i);
        rc = g_strdup_printf("%u %d", kc, c_ipynb_doc_find_cell(dc, kc));
        rr = g_strdup_printf("%u %d", kr, ipynb_doc_find_cell(dr, kr));
    }
    }
    if (rc || rr) same("step", ctx, rc, rr);
}

static void run(const gchar* text, gsize len, gint n_steps) {
    GError *ec = NULL, *er = NULL;
    IpynbDoc* dc = c_ipynb_doc_parse(text, len, &ec);
    IpynbDoc* dr = ipynb_doc_parse(text, len, &er);
    same("parse", text, g_strdup_printf("%d %s", dc != NULL, error_text(&ec)), g_strdup_printf("%d %s", dr != NULL, error_text(&er)));
    if (dc == NULL || dr == NULL) {
        c_ipynb_doc_free(dc);
        ipynb_doc_free(dr);
        return;
    }
    docs_parsed++;
    same("state", text, state(dc, FALSE), state(dr, TRUE));
    for (gint k = 0; k < n_steps; k++) {
        random_step(dc, dr, text);
        if (k % 4 == 3 || k + 1 == n_steps) same("state_after", text, state(dc, FALSE), state(dr, TRUE));
    }
    c_ipynb_doc_free(dc);
    ipynb_doc_free(dr);
}

int main(int argc, char** argv) {
    if (argc < 3) return 2;
    gint count = atoi(argv[1]);
    rnd = g_rand_new_with_seed(atoi(argv[2]));
    for (gint a = 3; a < argc; a++) {
        gchar* text = NULL;
        gsize len = 0;
        if (!g_file_get_contents(argv[a], &text, &len, NULL)) continue;
        for (gint k = 0; k < 200; k++) run(text, len, 30);
        g_free(text);
    }
    for (gint k = 0; k < count; k++) {
        gchar* nb = random_notebook();
        gsize len = g_rand_int_range(rnd, 0, 30) == 0 ? (gsize)g_rand_int_range(rnd, 0, strlen(nb) + 1) : strlen(nb);
        run(nb, len, g_rand_int_range(rnd, 0, 4) == 0 ? 0 : g_rand_int_range(rnd, 1, 30));
        g_free(nb);
    }
    /* New notebooks */
    for (gint k = 0; k < 2000; k++) {
        guint32 seed = g_rand_int(rnd);
        g_random_set_seed(seed);
        IpynbDoc* dc = c_ipynb_doc_new();
        g_random_set_seed(seed);
        IpynbDoc* dr = ipynb_doc_new();
        for (gint s = g_rand_int_range(rnd, 0, 20); s > 0; s--) random_step(dc, dr, "new");
        same("new", "new", state(dc, FALSE), state(dr, TRUE));
        c_ipynb_doc_free(dc);
        ipynb_doc_free(dr);
    }
    printf("%ld notebooks, %ld steps, %ld comparisons, %d differences\n", docs_parsed, steps, compared, failures);
    return failures != 0;
}
