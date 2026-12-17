/* Unit tests of diff_tab_render (rust/lookin/src/preview/diff_tab_render.rs):
 * the split render (both texts, a row per line, the line tags of each
 * kind, the word spans of a modified row, the spans out of range skipped),
 * the unified render (hunk headers with their counts, the context around a
 * change, nearby hunks merged, the source line of each line, "Files are
 * identical." alone), the gutters (wider for more digits, NULL doc and NULL
 * pane handled). Needs a display: skipped without one. */
#include "preview/diff_tab_render.h"
#include "display_test.h"

#include <string.h>

static SideDiffDoc* diff(const gchar* left, const gchar* right) {
    return side_diff_compute(left, strlen(left), right, strlen(right));
}

static gchar* text_of(GtkTextBuffer* b) {
    GtkTextIter s, e;
    gtk_text_buffer_get_bounds(b, &s, &e);
    return gtk_text_buffer_get_text(b, &s, &e, FALSE);
}

static gchar* line_text(GtkTextBuffer* b, gint line) {
    GtkTextIter s, e;
    gtk_text_buffer_get_iter_at_line(b, &s, line);
    e = s;
    if (!gtk_text_iter_ends_line(&e)) gtk_text_iter_forward_to_line_end(&e);
    return gtk_text_buffer_get_text(b, &s, &e, FALSE);
}

static gboolean has_tag(GtkTextBuffer* b, gint line, gint offset, const gchar* name) {
    GtkTextTag* tag = gtk_text_tag_table_lookup(gtk_text_buffer_get_tag_table(b), name);
    if (tag == NULL) return FALSE;
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_line_offset(b, &it, line, offset);
    return gtk_text_iter_has_tag(&it, tag);
}

/* The tagged text of name, in runs joined by '|' */
static gchar* tagged(GtkTextBuffer* b, const gchar* name) {
    GtkTextTag* tag = gtk_text_tag_table_lookup(gtk_text_buffer_get_tag_table(b), name);
    GString* s = g_string_new(NULL);
    GtkTextIter it;
    gtk_text_buffer_get_start_iter(b, &it);
    while (TRUE) {
        if (gtk_text_iter_starts_tag(&it, tag)) {
            GtkTextIter end = it;
            gtk_text_iter_forward_to_tag_toggle(&end, tag);
            gchar* t = gtk_text_iter_get_text(&it, &end);
            if (s->len > 0) g_string_append_c(s, '|');
            g_string_append(s, t);
            g_free(t);
            it = end;
        }
        if (!gtk_text_iter_forward_to_tag_toggle(&it, tag)) break;
    }
    return g_string_free(s, FALSE);
}

static void test_split(void) {
    if (no_display()) return;
    SideDiffDoc* doc = diff("same\nold word\ngone\nend\nlast\n", "same\nnew word\nend\nadded\nlast\n");
    GtkTextBuffer* l = gtk_text_buffer_new(NULL);
    GtkTextBuffer* r = gtk_text_buffer_new(NULL);
    diff_render_split(doc, l, r, NULL, NULL);
    g_assert_cmpint(gtk_text_buffer_get_line_count(l), ==, (gint)doc->rows->len);
    g_assert_cmpint(gtk_text_buffer_get_line_count(r), ==, (gint)doc->rows->len);
    gboolean seen_mod = FALSE, seen_add = FALSE, seen_rem = FALSE;
    for (guint i = 0; i < doc->rows->len; i++) {
        SideDiffRow* row = g_ptr_array_index(doc->rows, i);
        gchar* lt = line_text(l, (gint)i);
        gchar* rt = line_text(r, (gint)i);
        g_assert_cmpstr(lt, ==, row->left_text);
        g_assert_cmpstr(rt, ==, row->right_text);
        g_free(lt);
        g_free(rt);
        switch (row->kind) {
        case SIDE_DIFF_EQUAL:
            g_assert_false(has_tag(l, (gint)i, 0, "diff-removed"));
            g_assert_false(has_tag(r, (gint)i, 0, "diff-added"));
            g_assert_false(has_tag(l, (gint)i, 0, "diff-filler"));
            break;
        case SIDE_DIFF_ADDED:
            seen_add = TRUE;
            g_assert_true(has_tag(l, (gint)i, 0, "diff-filler"));
            g_assert_true(has_tag(r, (gint)i, 0, "diff-added"));
            break;
        case SIDE_DIFF_REMOVED:
            seen_rem = TRUE;
            g_assert_true(has_tag(l, (gint)i, 0, "diff-removed"));
            g_assert_true(has_tag(r, (gint)i, 0, "diff-filler"));
            break;
        default:
            seen_mod = TRUE;
            g_assert_true(has_tag(l, (gint)i, 0, "diff-removed"));
            g_assert_true(has_tag(r, (gint)i, 0, "diff-added"));
            break;
        }
    }
    g_assert_true(seen_mod && seen_add && seen_rem);
    /* The changed word of the modified row */
    gchar* words = tagged(l, "diff-removed-word");
    g_assert_cmpstr(words, ==, "old");
    g_free(words);
    words = tagged(r, "diff-added-word");
    g_assert_cmpstr(words, ==, "new");
    g_free(words);
    /* The tags made with their roles */
    GtkTextTag* hunk = gtk_text_tag_table_lookup(gtk_text_buffer_get_tag_table(l), "diff-hunk");
    g_assert_nonnull(hunk);
    gint weight = 0;
    g_object_get(hunk, "weight", &weight, NULL);
    g_assert_cmpint(weight, ==, PANGO_WEIGHT_BOLD);
    GtkTextTag* word = gtk_text_tag_table_lookup(gtk_text_buffer_get_tag_table(r), "diff-added-word");
    PangoUnderline underline = PANGO_UNDERLINE_NONE;
    g_object_get(word, "underline", &underline, NULL);
    g_assert_cmpint(underline, ==, PANGO_UNDERLINE_SINGLE);
    g_assert_nonnull(gtk_text_tag_table_lookup(gtk_text_buffer_get_tag_table(r), "diff-subtle"));

    /* Spans: one valid on a multi-byte line, the others skipped */
    for (guint i = 0; i < doc->rows->len; i++) {
        SideDiffRow* row = g_ptr_array_index(doc->rows, i);
        if (row->kind != SIDE_DIFF_MODIFIED) continue;
        g_free(row->left_text);
        row->left_text = g_strdup("éé abc");
        g_array_set_size(row->left_spans, 0);
        /* "a" (bytes 5 to 6, characters 3 to 4); empty, reversed, past the
         * line's 8 bytes */
        SideDiffSpan spans[] = { { 5, 6 }, { 3, 3 }, { 4, 2 }, { 6, 99 }, { 7, 10 } };
        g_array_append_vals(row->left_spans, spans, G_N_ELEMENTS(spans));
    }
    diff_render_split(doc, l, r, NULL, NULL);
    words = tagged(l, "diff-removed-word");
    g_assert_cmpstr(words, ==, "a");
    g_free(words);
    side_diff_free(doc);
    g_object_unref(l);
    g_object_unref(r);
}

static void test_unified(void) {
    if (no_display()) return;
    GtkTextBuffer* u = gtk_text_buffer_new(NULL);
    GArray* hunks = g_array_new(FALSE, FALSE, sizeof(guint));
    GArray* lines = g_array_new(FALSE, FALSE, sizeof(gint));
    GArray* right = g_array_new(FALSE, FALSE, sizeof(gboolean));
    gint stale = 42;
    g_array_append_val(lines, stale);

    /* Identical: the message alone, subtle */
    SideDiffDoc* doc = diff("a\nb\n", "a\nb\n");
    diff_render_unified(doc, u, hunks, lines, right);
    gchar* text = text_of(u);
    g_assert_cmpstr(text, ==, "Files are identical.");
    g_free(text);
    g_assert_true(has_tag(u, 0, 0, "diff-subtle"));
    g_assert_cmpuint(hunks->len, ==, 0);
    g_assert_cmpuint(lines->len, ==, 0);
    side_diff_free(doc);

    /* One change in 20 lines: 3 lines of context each side */
    GString* a = g_string_new(NULL);
    GString* b = g_string_new(NULL);
    for (gint i = 1; i <= 20; i++) {
        g_string_append_printf(a, "l%d\n", i);
        g_string_append_printf(b, i == 10 ? "L%d\n" : "l%d\n", i);
    }
    doc = diff(a->str, b->str);
    diff_render_unified(doc, u, hunks, lines, right);
    text = text_of(u);
    g_assert_cmpstr(text, ==,
                    "@@ -7,7 +7,7 @@\n"
                    "    7     7   l7\n"
                    "    8     8   l8\n"
                    "    9     9   l9\n"
                    "   10       - l10\n"
                    "         10 + L10\n"
                    "   11    11   l11\n"
                    "   12    12   l12\n"
                    "   13    13   l13");
    g_free(text);
    g_assert_cmpuint(hunks->len, ==, 1);
    g_assert_cmpuint(g_array_index(hunks, guint, 0), ==, 0);
    g_assert_cmpuint(lines->len, ==, 9);
    g_assert_cmpuint(right->len, ==, 9);
    static const gint want_lines[] = { 7, 7, 8, 9, 10, 10, 11, 12, 13 };
    static const gboolean want_right[] = { TRUE, TRUE, TRUE, TRUE, FALSE, TRUE, TRUE, TRUE, TRUE };
    for (guint i = 0; i < 9; i++) {
        g_assert_cmpint(g_array_index(lines, gint, i), ==, want_lines[i]);
        g_assert_cmpint(g_array_index(right, gboolean, i), ==, want_right[i]);
    }
    g_assert_true(has_tag(u, 0, 0, "diff-hunk"));
    g_assert_true(has_tag(u, 4, 0, "diff-removed"));
    g_assert_true(has_tag(u, 5, 0, "diff-added"));
    g_assert_false(has_tag(u, 3, 0, "diff-removed"));
    g_assert_false(has_tag(u, 6, 0, "diff-added"));
    side_diff_free(doc);

    /* Two changes 6 lines apart: one hunk; 7 apart: two */
    for (gint gap = 6; gap <= 7; gap++) {
        g_string_truncate(a, 0);
        g_string_truncate(b, 0);
        for (gint i = 1; i <= 30; i++) {
            g_string_append_printf(a, "l%d\n", i);
            g_string_append_printf(b, i == 5 || i == 5 + gap + 1 ? "L%d\n" : "l%d\n", i);
        }
        doc = diff(a->str, b->str);
        diff_render_unified(doc, u, hunks, lines, right);
        g_assert_cmpuint(hunks->len, ==, gap == 6 ? 1 : 2);
        if (gap == 7) {
            gchar* second = line_text(u, (gint)g_array_index(hunks, guint, 1));
            g_assert_cmpstr(second, ==, "@@ -10,7 +10,7 @@");
            g_free(second);
        }
        side_diff_free(doc);
    }

    /* Two lines added at the top shift the second hunk: its line is the
     * right side's */
    g_string_truncate(a, 0);
    g_string_assign(b, "A\nB\n");
    for (gint i = 1; i <= 30; i++) {
        g_string_append_printf(a, "l%d\n", i);
        g_string_append_printf(b, i == 20 ? "L%d\n" : "l%d\n", i);
    }
    doc = diff(a->str, b->str);
    diff_render_unified(doc, u, hunks, lines, right);
    g_assert_cmpuint(hunks->len, ==, 2);
    guint second = g_array_index(hunks, guint, 1);
    gchar* header = line_text(u, (gint)second);
    g_assert_cmpstr(header, ==, "@@ -17,7 +19,7 @@");
    g_free(header);
    g_assert_cmpint(g_array_index(lines, gint, second), ==, 19);
    g_assert_true(g_array_index(right, gboolean, second));
    /* Its first context line: right line 19 (left 17) */
    g_assert_cmpint(g_array_index(lines, gint, second + 1), ==, 19);
    side_diff_free(doc);

    /* Only added lines at the start: the hunk's line is the right one */
    doc = diff("x\n", "new\nx\n");
    diff_render_unified(doc, u, hunks, lines, right);
    text = text_of(u);
    g_assert_cmpstr(text, ==, "@@ -1,1 +1,2 @@\n          1 + new\n    1     2   x");
    g_free(text);
    g_assert_cmpint(g_array_index(lines, gint, 0), ==, 1);
    g_assert_true(g_array_index(right, gboolean, 0));
    side_diff_free(doc);
    /* Only removed lines, nothing left: the left one */
    doc = diff("gone\n", "");
    diff_render_unified(doc, u, hunks, lines, right);
    g_assert_cmpint(g_array_index(lines, gint, 0), ==, 1);
    g_assert_false(g_array_index(right, gboolean, 0));
    side_diff_free(doc);

    g_string_free(a, TRUE);
    g_string_free(b, TRUE);
    g_array_unref(hunks);
    g_array_unref(lines);
    g_array_unref(right);
    g_object_unref(u);
}

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

static void test_gutter(void) {
    if (no_display()) return;
    GtkWidget* win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(win), 400, 300);
    GtkWidget* view = gtk_text_view_new();
    GtkWidget* scroll = gtk_scrolled_window_new();
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), view);
    gtk_window_set_child(GTK_WINDOW(win), scroll);
    GtkTextBuffer* buf = gtk_text_view_get_buffer(GTK_TEXT_VIEW(view));
    GtkTextBuffer* other = gtk_text_buffer_new(NULL);
    SideDiffDoc* doc = NULL;
    DiffGutterPane gp = { 0 };
    diff_gutter_pane_init(&gp, (SideDiffDoc* const*)&doc, view, buf, scroll, TRUE);
    g_assert_true(GTK_IS_DRAWING_AREA(gp.area));
    g_assert_true(gtk_widget_is_ancestor(gp.area, view));
    g_assert_true(gp.vadj == gtk_scrolled_window_get_vadjustment(GTK_SCROLLED_WINDOW(scroll)));
    g_assert_true(gp.is_right);
    /* No doc: two digits */
    PangoLayout* layout = gtk_widget_create_pango_layout(view, "0");
    gint digit = 0;
    pango_layout_get_pixel_size(layout, &digit, NULL);
    g_object_unref(layout);
    digit = MAX(digit, 6);
    /* 8 before, the digits, 8 after, the 3-pixel bar */
    gint two = gp.width;
    g_assert_cmpint(two, ==, 8 + 2 * digit + 8 + 3);
    g_assert_cmpint(gtk_drawing_area_get_content_width(GTK_DRAWING_AREA(gp.area)), ==, two);
    gint rw = 0;
    gtk_widget_get_size_request(gp.area, &rw, NULL);
    g_assert_cmpint(rw, ==, two);

    /* 1000 lines on the right: four digits; the left side's 1 line: two */
    GString* a = g_string_new(NULL);
    for (gint i = 0; i < 1000; i++) g_string_append_printf(a, "line %d\n", i);
    doc = side_diff_compute("x\n", 2, a->str, a->len);
    gtk_window_present(GTK_WINDOW(win));
    diff_render_split(doc, other, buf, NULL, &gp);
    gint four = gp.width;
    g_assert_cmpint(four, ==, 8 + 4 * digit + 8 + 3);
    g_assert_cmpint(gtk_drawing_area_get_content_width(GTK_DRAWING_AREA(gp.area)), ==, four);
    gp.is_right = FALSE;
    diff_gutter_pane_refresh(&gp);
    g_assert_cmpint(gp.width, ==, two);
    gp.is_right = TRUE;
    diff_gutter_pane_refresh(&gp);
    /* Drawn while scrolling (nothing to check but no crash) */
    spin(100);
    gtk_adjustment_set_value(gp.vadj, 500);
    spin(100);
    diff_gutter_pane_refresh(NULL);
    DiffGutterPane empty = { 0 };
    diff_gutter_pane_refresh(&empty);
    g_assert_cmpint(empty.width, ==, 0);

    gtk_window_destroy(GTK_WINDOW(win));
    spin(20);
    side_diff_free(doc);
    g_string_free(a, TRUE);
    g_object_unref(other);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/diff_tab_render/split", test_split);
    g_test_add_func("/diff_tab_render/unified", test_unified);
    g_test_add_func("/diff_tab_render/gutter", test_gutter);
    return g_test_run();
}
