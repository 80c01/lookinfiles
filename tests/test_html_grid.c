/* Unit tests for src/markup/html_grid.c (HTML tables as grids). */
#include "markup/html_grid.h"

#include <string.h>

static const HtmlGridCell* cell_at(const HtmlGrid* t, guint row, guint col) {
    for (guint i = 0; i < t->cells->len; i++) {
        const HtmlGridCell* c = g_ptr_array_index(t->cells, i);
        if (c->row == row && c->col == col) return c;
    }
    return NULL;
}

/* A DataFrame as pandas writes it: a style, the table with a named index
 * (two head rows), then its shape */
static void test_dataframe(void) {
    static const gchar HTML[] =
        "<div>\n<style scoped>\n    .dataframe tbody tr th:only-of-type {\n        vertical-align: middle;\n    }\n"
        "</style>\n<table border=\"1\" class=\"dataframe\">\n  <thead>\n"
        "    <tr style=\"text-align: right;\">\n      <th></th>\n      <th>name</th>\n      <th>x</th>\n    </tr>\n"
        "    <tr>\n      <th>id</th>\n      <th></th>\n      <th></th>\n    </tr>\n  </thead>\n  <tbody>\n"
        "    <tr>\n      <th>0</th>\n      <td>caf&#233; &amp; co</td>\n      <td>1.5</td>\n    </tr>\n"
        "    <tr>\n      <th>1</th>\n      <td>b</td>\n      <td>NaN</td>\n    </tr>\n  </tbody>\n</table>\n"
        "<p>2 rows × 2 columns</p>\n</div>";
    GPtrArray* parts = html_grid_split(HTML, 0);
    g_assert_cmpuint(parts->len, ==, 2); /* the style before the table shows nothing */
    HtmlGridPart* part = g_ptr_array_index(parts, 0);
    g_assert_null(part->html);
    const HtmlGrid* t = part->table;
    g_assert_nonnull(t);
    g_assert_cmpuint(t->n_rows, ==, 4);
    g_assert_cmpuint(t->n_cols, ==, 3);
    g_assert_cmpuint(t->n_head, ==, 2);
    g_assert_cmpuint(t->more_rows, ==, 0);
    g_assert_cmpuint(t->cells->len, ==, 12);
    g_assert_cmpstr(cell_at(t, 0, 1)->text, ==, "name");
    g_assert_cmpstr(cell_at(t, 1, 0)->text, ==, "id");
    g_assert_true(cell_at(t, 2, 0)->header); /* the index */
    g_assert_cmpstr(cell_at(t, 2, 0)->text, ==, "0");
    g_assert_false(cell_at(t, 2, 1)->header);
    g_assert_cmpstr(cell_at(t, 2, 1)->text, ==, "café & co");
    g_assert_cmpstr(cell_at(t, 3, 2)->text, ==, "NaN");
    part = g_ptr_array_index(parts, 1);
    g_assert_nonnull(part->html);
    g_assert_nonnull(strstr(part->html, "2 rows × 2 columns"));
    g_ptr_array_unref(parts);
}

/* A MultiIndex: rowspan and colspan placed in the grid */
static void test_spans(void) {
    static const gchar HTML[] =
        "<table><thead><tr><th></th><th></th><th colspan=\"2\">v</th></tr></thead><tbody>"
        "<tr><th rowspan=\"2\">a</th><th>x</th><td>1</td><td>2</td></tr>"
        "<tr><th>y</th><td>3</td><td>4</td></tr>"
        "<tr><th>b</th><th>x</th><td>5</td><td>6</td></tr></tbody></table>";
    GPtrArray* parts = html_grid_split(HTML, 0);
    g_assert_cmpuint(parts->len, ==, 1);
    const HtmlGrid* t = ((HtmlGridPart*)g_ptr_array_index(parts, 0))->table;
    g_assert_cmpuint(t->n_rows, ==, 4);
    g_assert_cmpuint(t->n_cols, ==, 4);
    g_assert_cmpuint(t->n_head, ==, 1);
    const HtmlGridCell* v = cell_at(t, 0, 2);
    g_assert_cmpstr(v->text, ==, "v");
    g_assert_cmpuint(v->cols, ==, 2);
    g_assert_cmpuint(cell_at(t, 1, 0)->rows, ==, 2);
    /* The row under the rowspan starts at the second column */
    g_assert_null(cell_at(t, 2, 0));
    g_assert_cmpstr(cell_at(t, 2, 1)->text, ==, "y");
    g_assert_cmpstr(cell_at(t, 2, 3)->text, ==, "4");
    g_assert_cmpstr(cell_at(t, 3, 0)->text, ==, "b");
    g_ptr_array_unref(parts);
}

/* Rows over the limit are counted, not kept; a first row of th cells
 * without thead is the head; HTML around tables is kept in order */
static void test_limit_and_parts(void) {
    GString* html = g_string_new("<h3>Title</h3><table><tr><th>a</th><th>b</th></tr>");
    for (gint i = 0; i < 10; i++) g_string_append_printf(html, "<tr><td>%d</td><td>x</td></tr>", i);
    g_string_append(html, "</table><!-- <table> --><b>between</b><table><tr><td>z</td></tr></table>");
    GPtrArray* parts = html_grid_split(html->str, 3);
    g_assert_cmpuint(parts->len, ==, 4);
    HtmlGridPart* part = g_ptr_array_index(parts, 0);
    g_assert_cmpstr(part->html, ==, "<h3>Title</h3>");
    const HtmlGrid* t = ((HtmlGridPart*)g_ptr_array_index(parts, 1))->table;
    g_assert_cmpuint(t->n_head, ==, 1);
    g_assert_cmpuint(t->n_rows, ==, 4);
    g_assert_cmpuint(t->more_rows, ==, 7);
    g_assert_cmpstr(cell_at(t, 3, 0)->text, ==, "2");
    part = g_ptr_array_index(parts, 2);
    g_assert_nonnull(strstr(part->html, "between"));
    t = ((HtmlGridPart*)g_ptr_array_index(parts, 3))->table;
    g_assert_cmpuint(t->n_head, ==, 0);
    g_assert_cmpstr(cell_at(t, 0, 0)->text, ==, "z");
    g_ptr_array_unref(parts);
    g_string_free(html, TRUE);

    /* An unclosed table ends with the text */
    parts = html_grid_split("<table><tr><td>1<td>2", 0);
    g_assert_cmpuint(parts->len, ==, 1);
    t = ((HtmlGridPart*)g_ptr_array_index(parts, 0))->table;
    g_assert_cmpuint(t->n_cols, ==, 2);
    g_assert_cmpstr(cell_at(t, 0, 1)->text, ==, "2");
    g_ptr_array_unref(parts);

    parts = html_grid_split("<style>p {}</style>  <!-- x -->", 0);
    g_assert_cmpuint(parts->len, ==, 0);
    g_ptr_array_unref(parts);
}

/* As Markdown: pipe tables (index and second head row in bold, spans in
 * their first place, cells escaped), the HTML around as Markdown */
static void test_markdown(void) {
    static const gchar HTML[] =
        "<style>.x {}</style><h3>Sales &amp; co</h3><p>Some <b>bold</b> and <code>a_b</code> text</p>"
        "<ul><li>one</li><li>two</li></ul>"
        "<table><thead><tr><th></th><th colspan=\"2\">v</th></tr><tr><th>id</th><th></th><th></th></tr></thead>"
        "<tbody><tr><th>0</th><td>a|b</td><td>$5*</td></tr><tr><th>1</th><td>c</td><td>d</td></tr>"
        "<tr><th>2</th><td>e</td><td>f</td></tr></tbody></table><p>3 rows × 2 columns</p>";
    gchar* md = html_grid_markdown(HTML, 2);
    g_assert_cmpstr(md, ==,
                    "### Sales & co\n\n"
                    "Some **bold** and `a\\_b` text\n\n"
                    "- one\n- two\n\n"
                    "|  | v |  |\n"
                    "| ---: | ---: | ---: |\n"
                    "| **id** |  |  |\n"
                    "| **0** | a\\|b | \\$5\\* |\n"
                    "| **1** | c | d |\n\n"
                    "*… (1 more row not shown)*\n\n"
                    "3 rows × 2 columns");
    g_free(md);
    md = html_grid_markdown("<style>p {}</style>", 0);
    g_assert_cmpstr(md, ==, "");
    g_free(md);
}

static void test_is_static(void) {
    g_assert_true(html_grid_is_static("<table><tr><td>1</td></tr></table>"));
    g_assert_true(html_grid_is_static("<p>scripts are <b>fine</b> in text</p><thead>"));
    g_assert_false(html_grid_is_static("<div></div><SCRIPT type=\"text/javascript\">x()</SCRIPT>"));
    g_assert_false(html_grid_is_static("<iframe src=\"x\"></iframe>"));
    g_assert_true(html_grid_is_static(NULL));
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/html_grid/dataframe", test_dataframe);
    g_test_add_func("/html_grid/spans", test_spans);
    g_test_add_func("/html_grid/limit_and_parts", test_limit_and_parts);
    g_test_add_func("/html_grid/markdown", test_markdown);
    g_test_add_func("/html_grid/is_static", test_is_static);
    return g_test_run();
}
