/* Unit tests of summary_view (rust/lookin/src/preview/summary_view.rs): the
 * text of each kind of line, its tags, the blank line closing the header,
 * the icons, the tab stops measured from the widest entry of each column,
 * a second render replacing the first, NULL emptying the view. Needs a
 * display: skipped without one. */
#include "preview/summary_view.h"
#include "display_test.h"

#include <string.h>

static void line_free(gpointer data) {
    PreviewSummaryLine* l = data;
    g_free(l->text);
    g_free(l->detail);
    g_free(l->glyph);
    g_free(l->file_icon);
    g_free(l);
}

static void add(GPtrArray* lines, PreviewSummaryKind kind, const gchar* text, const gchar* detail, const gchar* glyph,
                const gchar* file_icon) {
    PreviewSummaryLine* l = g_new0(PreviewSummaryLine, 1);
    l->kind = kind;
    l->text = g_strdup(text);
    l->detail = g_strdup(detail);
    l->glyph = g_strdup(glyph);
    l->file_icon = g_strdup(file_icon);
    g_ptr_array_add(lines, l);
}

static gchar* buffer_text(GtkTextBuffer* buffer) {
    GtkTextIter a, b;
    gtk_text_buffer_get_bounds(buffer, &a, &b);
    return gtk_text_buffer_get_slice(buffer, &a, &b, TRUE);
}

/* The tags at the offset of the first occurrence of what, by name */
static gboolean has_tag_at(GtkTextBuffer* buffer, const gchar* what, const gchar* tag) {
    gchar* text = buffer_text(buffer);
    const gchar* at = strstr(text, what);
    g_assert_nonnull(at);
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_offset(buffer, &it, (gint)g_utf8_pointer_to_offset(text, at));
    g_free(text);
    GtkTextTag* t = gtk_text_tag_table_lookup(gtk_text_buffer_get_tag_table(buffer), tag);
    g_assert_nonnull(t);
    return gtk_text_iter_has_tag(&it, t);
}

static gint tab_of(GtkTextBuffer* buffer, const gchar* tag) {
    GtkTextTag* t = gtk_text_tag_table_lookup(gtk_text_buffer_get_tag_table(buffer), tag);
    PangoTabArray* tabs = NULL;
    g_object_get(t, "tabs", &tabs, NULL);
    g_assert_nonnull(tabs);
    g_assert_cmpint(pango_tab_array_get_size(tabs), ==, 1);
    g_assert_true(pango_tab_array_get_positions_in_pixels(tabs));
    PangoTabAlign align;
    gint x = -1;
    pango_tab_array_get_tab(tabs, 0, &align, &x);
    g_assert_cmpint(align, ==, PANGO_TAB_LEFT);
    pango_tab_array_free(tabs);
    return x;
}

static gint width_of(GtkWidget* view, const gchar* text) {
    PangoLayout* layout = gtk_widget_create_pango_layout(view, text);
    gint w = 0;
    pango_layout_get_pixel_size(layout, &w, NULL);
    g_object_unref(layout);
    return w;
}

static void test_render(void) {
    if (no_display()) return;
    GtkWidget* view = gtk_text_view_new();
    g_object_ref_sink(view);
    GtkTextBuffer* buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(view));
    GPtrArray* lines = g_ptr_array_new_with_free_func(line_free);
    add(lines, PREVIEW_SUMMARY_TITLE, "My Notes", NULL, "notebook", NULL);
    add(lines, PREVIEW_SUMMARY_FIELD, "Kind", "Notebook", NULL, NULL);
    add(lines, PREVIEW_SUMMARY_FIELD, "Longer field", NULL, NULL, NULL);
    add(lines, PREVIEW_SUMMARY_HEADING, "Notes", NULL, NULL, NULL);
    add(lines, PREVIEW_SUMMARY_ITEM, "first.md", "Markdown", NULL, "first.md");
    add(lines, PREVIEW_SUMMARY_ITEM, "second", NULL, "folder", NULL);
    add(lines, PREVIEW_SUMMARY_HEADING, "Shortcuts", NULL, NULL, NULL);
    add(lines, PREVIEW_SUMMARY_KEY, "Enter", "Open", NULL, NULL);
    add(lines, PREVIEW_SUMMARY_KEY, "Ctrl+Shift+F", NULL, NULL, NULL);
    add(lines, PREVIEW_SUMMARY_NOTE, "(empty)", NULL, NULL, NULL);
    add(lines, PREVIEW_SUMMARY_TEXT, "Kept *as is*", NULL, NULL, NULL);
    summary_view_render(view, lines);

    gchar* text = buffer_text(buffer);
    /* Icons are one U+FFFC each: the title's, two items' */
    g_assert_cmpstr(text, ==,
                    "\xef\xbf\xbc My Notes\n"
                    "Kind\tNotebook\n"
                    "Longer field\t\n"
                    "\n"
                    "Notes\n"
                    "  \xef\xbf\xbc first.md\tMarkdown\n"
                    "  \xef\xbf\xbc second\n"
                    "\n"
                    "Shortcuts\n"
                    "  Enter\tOpen\n"
                    "  Ctrl+Shift+F\t\n"
                    "  (empty)\n"
                    "Kept *as is*");
    g_free(text);
    GtkTextIter it;
    gtk_text_buffer_get_start_iter(buffer, &it);
    g_assert_nonnull(gtk_text_iter_get_paintable(&it));

    g_assert_true(has_tag_at(buffer, "My Notes", "sum_title"));
    g_assert_true(has_tag_at(buffer, "Kind", "sum_dim"));
    g_assert_true(has_tag_at(buffer, "Kind", "sum_tabs_fields"));
    g_assert_false(has_tag_at(buffer, "Notebook", "sum_dim"));
    g_assert_true(has_tag_at(buffer, "Notebook", "sum_tabs_fields"));
    g_assert_true(has_tag_at(buffer, "Shortcuts", "sum_section"));
    g_assert_true(has_tag_at(buffer, "first.md", "sum_row"));
    g_assert_true(has_tag_at(buffer, "first.md", "sum_tabs_items"));
    g_assert_true(has_tag_at(buffer, "Markdown", "sum_dim"));
    g_assert_true(has_tag_at(buffer, "Enter", "sum_key"));
    g_assert_true(has_tag_at(buffer, "Enter", "sum_tabs_keys"));
    g_assert_false(has_tag_at(buffer, "Open", "sum_key"));
    g_assert_true(has_tag_at(buffer, "(empty)", "sum_dim"));
    g_assert_false(has_tag_at(buffer, "Kept", "sum_dim"));

    /* The tag looks */
    GtkTextTagTable* table = gtk_text_buffer_get_tag_table(buffer);
    gint weight = 0;
    gdouble scale = 0;
    g_object_get(gtk_text_tag_table_lookup(table, "sum_title"), "weight", &weight, "scale", &scale, NULL);
    g_assert_cmpint(weight, ==, 600);
    g_assert_cmpfloat_with_epsilon(scale, 1.2, 1e-9);
    gint above = 0, below = 0;
    g_object_get(gtk_text_tag_table_lookup(table, "sum_section"), "pixels-above-lines", &above, "pixels-below-lines",
                 &below, NULL);
    g_assert_cmpint(above, ==, 6);
    g_assert_cmpint(below, ==, 6);
    g_object_get(gtk_text_tag_table_lookup(table, "sum_row"), "pixels-above-lines", &above, NULL);
    g_assert_cmpint(above, ==, 2);

    /* Tab stops past the widest entry of each column */
    gint fields = tab_of(buffer, "sum_tabs_fields");
    gint items = tab_of(buffer, "sum_tabs_items");
    gint keys = tab_of(buffer, "sum_tabs_keys");
    gint gap = width_of(view, "    ");
    g_assert_cmpint(fields, ==, width_of(view, "Longer field") + gap);
    g_assert_cmpint(items, >, width_of(view, "  ") + width_of(view, "first.md") + gap); /* and the icon */
    g_assert_cmpint(keys, >, width_of(view, "  ") + width_of(view, "Ctrl+Shift+F") + gap); /* bold */

    /* A second render replaces the text; NULL empties it */
    g_ptr_array_set_size(lines, 0);
    add(lines, PREVIEW_SUMMARY_FIELD, "Only", "field", NULL, NULL);
    add(lines, PREVIEW_SUMMARY_NOTE, "note", NULL, NULL, NULL);
    add(lines, PREVIEW_SUMMARY_HEADING, "Head", NULL, NULL, NULL);
    add(lines, PREVIEW_SUMMARY_ITEM, "a name longer than forty characters for the column, surely", NULL, NULL, NULL);
    summary_view_render(view, lines);
    text = buffer_text(buffer);
    g_assert_cmpstr(text, ==, "Only\tfield\n\n  note\n\nHead\n  a name longer than forty characters for the column, surely\n");
    g_free(text);
    /* Long names: only their first 40 characters place the column */
    items = tab_of(buffer, "sum_tabs_items");
    gchar* forty = g_utf8_substring("a name longer than forty characters for the column, surely", 0, 40);
    gint gap_icon = width_of(view, "  ") + width_of(view, forty) + gap;
    g_assert_cmpint(items, >, gap_icon);
    g_assert_cmpint(items, <, gap_icon + 64); /* the icon, not the whole name */
    g_free(forty);

    /* A heading right under the title: no blank line */
    g_ptr_array_set_size(lines, 0);
    add(lines, PREVIEW_SUMMARY_TITLE, "Trash", NULL, NULL, NULL);
    add(lines, PREVIEW_SUMMARY_HEADING, "Items", NULL, NULL, NULL);
    summary_view_render(view, lines);
    text = buffer_text(buffer);
    g_assert_cmpstr(text, ==, "Trash\nItems\n");
    g_free(text);

    summary_view_render(view, NULL);
    g_assert_cmpint(gtk_text_buffer_get_char_count(buffer), ==, 0);
    g_ptr_array_unref(lines);
    g_object_unref(view);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/summary_view/render", test_render);
    return g_test_run();
}
