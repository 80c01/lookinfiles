/* Unit tests of markdown_table (rust/lookin/src/markup/markdown_table.rs):
 * rows split into trimmed cells (border pipes, escaped pipes, a trailing
 * pipe), a text table with box-drawing borders and its tags (inline
 * Markdown removed from the cells), a grid anchored in a text view (header
 * and body classes, alignments, markup of code, bold, italic, strike and
 * links, width in characters, a link of a cell followed when the view's
 * links are on), its frame fitted to the view's width. Needs a display:
 * skipped without one. */
#include "markup/markdown_table.h"
#include "markup/markdown_link.h"
#include "display_test.h"

#include <string.h>

static gchar* joined(GPtrArray* cells) {
    GString* s = g_string_new(NULL);
    for (guint i = 0; i < cells->len; i++) g_string_append_printf(s, "{%s}", (gchar*)g_ptr_array_index(cells, i));
    return g_string_free(s, FALSE);
}

static void check_split(const gchar* row, const gchar* expected) {
    GPtrArray* cells = markdown_table_split_row(row);
    gchar* j = joined(cells);
    g_assert_cmpstr(j, ==, expected);
    g_free(j);
    g_ptr_array_unref(cells);
}

static void test_split(void) {
    check_split("| a | b |", "{a}{b}");
    check_split("  |a|b|c", "{a}{b}{c}");
    check_split("a | b", "{a}{b}");
    check_split("| x \\| y | z |  ", "{x | y}{z}");
    check_split("|  |", "{}");
    check_split("", "");
    check_split("| `c` | **b** ", "{`c`}{**b**}");
}

static GPtrArray* rows_of(const gchar* const* const* rows, guint n) {
    GPtrArray* out = g_ptr_array_new_with_free_func((GDestroyNotify)g_ptr_array_unref);
    for (guint r = 0; r < n; r++) {
        GPtrArray* cells = g_ptr_array_new_with_free_func(g_free);
        for (const gchar* const* c = rows[r]; *c != NULL; c++) g_ptr_array_add(cells, g_strdup(*c));
        g_ptr_array_add(out, cells);
    }
    return out;
}

static void test_text(void) {
    static const gchar* const r0[] = {"Name", "`Size`", NULL};
    static const gchar* const r1[] = {"**big** file", "[a link](x.md)", NULL};
    static const gchar* const r2[] = {"\\*x", NULL};
    const gchar* const* rows[] = {r0, r1, r2};
    GPtrArray* rs = rows_of(rows, 3);
    MdOut* md = md_out_new();
    markdown_table_append_text(md, rs, 2);
    g_assert_cmpstr(md->text->str, ==,
                    "┌──────────┬────────┐\n"
                    "│ Name     │ Size   │\n"
                    "├──────────┼────────┤\n"
                    "│ big file │ a link │\n"
                    "│ *x       │        │\n"
                    "└──────────┴────────┘\n");
    g_assert_cmpuint(md->spans->len, ==, 6);
    MdSpan* sp = &g_array_index(md->spans, MdSpan, 1);
    g_assert_cmpstr(sp->tag, ==, "md_table_header");
    g_assert_cmpint(sp->start, ==, 22);
    g_assert_cmpint(sp->end, ==, 44);
    g_assert_cmpstr(g_array_index(md->spans, MdSpan, 2).tag, ==, "md_table_border");
    g_assert_cmpstr(g_array_index(md->spans, MdSpan, 3).tag, ==, "md_table");
    /* The cells are now plain */
    g_assert_cmpstr(g_ptr_array_index((GPtrArray*)g_ptr_array_index(rs, 1), 0), ==, "big file");
    md_out_free(md);
    /* No column: nothing */
    md = md_out_new();
    markdown_table_append_text(md, rs, 0);
    g_assert_cmpint(md->n_chars, ==, 0);
    md_out_free(md);
    g_ptr_array_unref(rs);
}

static GString* followed;

static void on_link(GtkTextView* view, const gchar* url, gpointer data) {
    (void)view;
    (void)data;
    g_string_append(followed, url);
}

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

static void test_grid(void) {
    if (no_display()) return;
    followed = g_string_new(NULL);
    GtkWidget* sw = gtk_scrolled_window_new();
    gtk_widget_set_size_request(sw, 400, 300);
    GtkTextView* view = GTK_TEXT_VIEW(gtk_text_view_new());
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(sw), GTK_WIDGET(view));
    GtkWidget* win = display_test_window(sw);
    markdown_link_attach(view, on_link, NULL);
    GtkTextBuffer* buf = gtk_text_view_get_buffer(view);
    gtk_text_buffer_set_text(buf, "before\nafter\n", -1);
    static const gchar* const r0[] = {"H1", "H2", "H3", NULL};
    static const gchar* const r1[] = {"`code`", "**b** _i_", "[go](target.md)", NULL};
    static const gchar* const r2[] = {"~~s~~", NULL};
    const gchar* const* rows[] = {r0, r1, r2};
    GPtrArray* rs = rows_of(rows, 3);
    GPtrArray* aligns = g_ptr_array_new_with_free_func(g_free);
    g_ptr_array_add(aligns, g_strdup(":--"));
    g_ptr_array_add(aligns, g_strdup("--:"));
    g_ptr_array_add(aligns, g_strdup(":-:"));
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_line(buf, &it, 1);
    markdown_table_insert_grid(buf, view, &it, rs, aligns, 3);
    GtkTextIter at;
    gtk_text_buffer_get_iter_at_offset(buf, &at, 7);
    GtkTextChildAnchor* anchor = gtk_text_iter_get_child_anchor(&at);
    g_assert_nonnull(anchor);
    guint n = 0;
    GtkWidget** ws = gtk_text_child_anchor_get_widgets(anchor, &n);
    g_assert_cmpuint(n, ==, 1);
    GtkWidget* frame = ws[0];
    g_free(ws);
    g_assert_true(GTK_IS_SCROLLED_WINDOW(frame));
    g_assert_true(gtk_widget_has_css_class(frame, "md-table-frame"));
    GtkWidget* grid = gtk_widget_get_first_child(gtk_scrolled_window_get_child(GTK_SCROLLED_WINDOW(frame)));
    g_assert_true(GTK_IS_GRID(grid));
    g_assert_true(gtk_widget_has_css_class(grid, "md-table"));
    GtkLabel* h2 = GTK_LABEL(gtk_grid_get_child_at(GTK_GRID(grid), 1, 0));
    g_assert_true(gtk_widget_has_css_class(GTK_WIDGET(h2), "md-th"));
    g_assert_cmpfloat(gtk_label_get_xalign(h2), ==, 1.0f);
    g_assert_cmpint(gtk_label_get_width_chars(h2), ==, 3);
    g_assert_cmpint(gtk_label_get_max_width_chars(h2), ==, 48);
    GtkLabel* b = GTK_LABEL(gtk_grid_get_child_at(GTK_GRID(grid), 1, 1));
    g_assert_cmpstr(gtk_label_get_label(b), ==, "<b>b</b> <i>i</i>");
    g_assert_true(gtk_widget_has_css_class(GTK_WIDGET(b), "md-td"));
    g_assert_false(gtk_widget_has_css_class(GTK_WIDGET(b), "md-td-sep"));
    GtkLabel* code = GTK_LABEL(gtk_grid_get_child_at(GTK_GRID(grid), 0, 1));
    g_assert_true(g_str_has_prefix(gtk_label_get_label(code), "<span font_family="));
    g_assert_true(g_str_has_suffix(gtk_label_get_label(code), ">code</span>"));
    GtkLabel* link = GTK_LABEL(gtk_grid_get_child_at(GTK_GRID(grid), 2, 1));
    g_assert_true(g_str_has_prefix(gtk_label_get_label(link), "<a href=\"target.md\"><span foreground="));
    g_assert_cmpfloat(gtk_label_get_xalign(link), ==, 0.5f);
    GtkLabel* s = GTK_LABEL(gtk_grid_get_child_at(GTK_GRID(grid), 0, 2));
    g_assert_cmpstr(gtk_label_get_label(s), ==, "<s>s</s>");
    g_assert_true(gtk_widget_has_css_class(GTK_WIDGET(s), "md-td-sep"));
    GtkLabel* empty = GTK_LABEL(gtk_grid_get_child_at(GTK_GRID(grid), 2, 2));
    g_assert_cmpstr(gtk_label_get_label(empty), ==, "");
    gboolean handled = FALSE;
    g_signal_emit_by_name(link, "activate-link", "target.md", &handled);
    g_assert_true(handled);
    g_assert_cmpstr(followed->str, ==, "target.md");
    /* Fitted at the next frame: at most the text's width */
    gint w = -1, h = -1;
    for (gint i = 0; i < 100 && w <= 0; i++) {
        spin(10);
        gtk_widget_get_size_request(frame, &w, &h);
    }
    g_assert_cmpint(w, >, 0);
    g_assert_cmpint(w, <=, 400);
    g_assert_cmpint(h, >, 0);
    gtk_window_destroy(GTK_WINDOW(win));
    g_ptr_array_unref(rs);
    g_ptr_array_unref(aligns);
    g_string_free(followed, TRUE);
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_add_func("/markdown_table/split", test_split);
    g_test_add_func("/markdown_table/text", test_text);
    g_test_add_func("/markdown_table/grid", test_grid);
    return g_test_run();
}
