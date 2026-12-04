/* Differential test: old C html_grid (c_*) vs the Rust port */
#include "markup/html_grid.h"

#include <stdio.h>
#include <string.h>

GPtrArray* c_html_grid_split(const gchar* html, guint max_rows);
gboolean c_html_grid_is_static(const gchar* html);
gchar* c_html_grid_markdown(const gchar* html, guint max_rows);

static GRand* rnd;
static gint R(gint n) { return g_rand_int_range(rnd, 0, n); }
static gint failures;

static void same(const gchar* what, const gchar* input, gchar* c, gchar* r) {
    if (g_strcmp0(c, r) != 0 && failures++ < 5) printf("DIFF %s\n  input: %s\n  C:    %s\n  Rust: %s\n", what, input, c, r);
    g_free(c);
    g_free(r);
}

static gchar* dump(GPtrArray* parts) {
    GString* s = g_string_new(NULL);
    for (guint i = 0; i < parts->len; i++) {
        HtmlGridPart* p = g_ptr_array_index(parts, i);
        if (p->html != NULL) g_string_append_printf(s, "[html %s]", p->html);
        if (p->table != NULL) {
            HtmlGrid* t = p->table;
            g_string_append_printf(s, "[table %ux%u head %u more %u cap %s:", t->n_rows, t->n_cols, t->n_head,
                                   t->more_rows, t->caption ? t->caption : "NULL");
            for (guint k = 0; k < t->cells->len; k++) {
                HtmlGridCell* c = g_ptr_array_index(t->cells, k);
                g_string_append_printf(s, " (%u,%u %ux%u %d '%s')", c->row, c->col, c->rows, c->cols, c->header, c->text);
            }
            g_string_append(s, "]");
        }
    }
    g_ptr_array_unref(parts);
    return g_string_free(s, FALSE);
}

static const gchar* PIECES[] = {
    "<table>", "<table border=1>", "</table>", "<TABLE class='x'>", "<thead>", "</thead>", "<tbody>", "</tbody>",
    "<tfoot>", "<tr>", "</tr>", "<TR>", "<th>", "</th>", "<td>", "</td>", "<th rowspan=2>", "<td colspan=\"3\">",
    "<td rowspan='2' colspan=2>", "<td colspan=0>", "<td colspan=5000>", "<td rowspan=-1>", "<th colspan= 2 >",
    "<caption>Cap</caption>", "<caption> </caption>", "<caption>", "</caption>", "<!-- c -->", "<!--", "-->",
    "<style>td{}</style>", "<script>x<table></script>", "<SCRIPT>", "</script>", "<style>", "<img src=x>", "<svg>",
    "<p>", "</p>", "<div>", "<br>", "<h1>", "</h1>", "<h3>", "<h7>", "<li>", "</li>", "<ul>", "<b>", "</b>",
    "<strong>", "<i>", "</em>", "<code>", "</code>", "<pre>", "<hr>", "<theadx>", "<iframe>", "<canvas>",
    "<object>", "<embed>", "</iframe>", "<abcdefghijklmnopq>", "text", " ", "  ", "\n", "\t", "\v", "a b",
    "&amp;", "&lt;", "&#32;", "&#x41;", "&bogus;", "&", "*", "_", "|", "#", "$", "[x]", "\\", "`", "é", "1.5",
    "<", ">", "</", "<td", "<tr", "<tabl", "...", "&nbsp;",
};

static gchar* random_html(void) {
    GString* s = g_string_new(NULL);
    gint n = R(50);
    for (gint i = 0; i < n; i++) g_string_append(s, PIECES[R(G_N_ELEMENTS(PIECES))]);
    return g_string_free(s, FALSE);
}

/* A well-formed table with random spans and rows */
static gchar* random_table(void) {
    GString* s = g_string_new(R(3) ? "<p>Before</p>" : "");
    g_string_append(s, "<table>");
    if (R(3)) g_string_append(s, "<caption>T</caption>");
    gboolean head = R(2);
    if (head) g_string_append(s, "<thead>");
    gint rows = R(12);
    for (gint r = 0; r < rows; r++) {
        if (head && r == 1 + R(2)) {
            g_string_append(s, "</thead><tbody>");
            head = FALSE;
        }
        g_string_append(s, R(8) ? "<tr>" : "");
        gint cells = R(5);
        for (gint c = 0; c < cells; c++) {
            const gchar* tag = R(3) ? "td" : "th";
            g_string_append_printf(s, "<%s", tag);
            if (R(4) == 0) g_string_append_printf(s, " rowspan=%d", R(4));
            if (R(4) == 0) g_string_append_printf(s, " colspan=\"%d\"", R(4));
            g_string_append_printf(s, ">%s%d</%s>", R(4) ? "v" : "", R(100), tag);
        }
        g_string_append(s, R(8) ? "</tr>" : "");
    }
    g_string_append(s, R(10) ? "</table>" : "");
    if (R(2)) g_string_append(s, "<b>after</b> <i>it</i>");
    return g_string_free(s, FALSE);
}

int main(int argc, char** argv) {
    gint iters = argc > 1 ? atoi(argv[1]) : 30000;
    rnd = g_rand_new_with_seed(argc > 2 ? atoi(argv[2]) : 42);
    glong tables = 0;
    for (gint it = 0; it < iters; it++) {
        gchar* html = R(2) ? random_html() : random_table();
        if (R(4) == 0) {
            gchar* t = random_table();
            gchar* both = g_strconcat(html, t, NULL);
            g_free(html);
            g_free(t);
            html = both;
        }
        guint max = R(3) ? 0 : (guint)R(5);
        if (g_getenv("TRACE")) fprintf(stderr, "INPUT %s\nC\n", html);
        gchar* dc = dump(c_html_grid_split(html, max));
        if (g_getenv("TRACE")) fprintf(stderr, "RUST\n");
        tables += strstr(dc, "[table") != NULL;
        same("split", html, dc, dump(html_grid_split(html, max)));
        same("static", html, g_strdup_printf("%d", c_html_grid_is_static(html)), g_strdup_printf("%d", html_grid_is_static(html)));
        same("markdown", html, c_html_grid_markdown(html, max), html_grid_markdown(html, max));
        g_free(html);
    }
    same("null", "", dump(c_html_grid_split(NULL, 0)), dump(html_grid_split(NULL, 0)));
    same("null static", "", g_strdup_printf("%d", c_html_grid_is_static(NULL)), g_strdup_printf("%d", html_grid_is_static(NULL)));
    same("null md", "", c_html_grid_markdown(NULL, 0), html_grid_markdown(NULL, 0));
    printf("%d iterations, %d differences (%ld with tables)\n", iters, failures, tables);
    return failures != 0;
}
