/* Unit tests of html (rust/lookin/src/markup/html.rs): HTML parsed into
 * text and tags: headings and inline styles, white space folded, entities,
 * links with their URL unless it is the text, anchors, abbreviations,
 * pre with its language, quotes with a bar, lists (bullets by depth,
 * numbers, letters and roman numerals, start, tasks from a checkbox),
 * tables with box borders (numbers right-aligned, a header row, long cells
 * cut), the title and meta subtitle, skipped scripts and comments, a
 * picture missing and its placeholder, the preview header; shown in a
 * buffer. No display needed but for the last test. */
#include <string.h>
#include "markup/html.h"
#include "markup/html_tags.h"
#include "markup/md_out.h"
#include "display_test.h"

static gchar* range_text(const MdOut* out, gint start, gint end) {
    const gchar* a = g_utf8_offset_to_pointer(out->text->str, start);
    const gchar* b = g_utf8_offset_to_pointer(out->text->str, end);
    return g_strndup(a, b - a);
}

/* The texts of the spans of tag, joined with "|" (a span going on where
 * the last one ended: no "|") */
static gchar* spans(const MdOut* out, const gchar* tag) {
    GString* s = g_string_new(NULL);
    gint last_end = -1;
    for (guint i = 0; i < out->spans->len; i++) {
        const MdSpan* sp = &g_array_index(out->spans, MdSpan, i);
        if (strcmp(sp->tag, tag) != 0) continue;
        gchar* t = range_text(out, sp->start, sp->end);
        g_string_append_printf(s, "%s%s", s->len > 0 && sp->start != last_end ? "|" : "", t);
        last_end = sp->end;
        g_free(t);
    }
    return g_string_free(s, FALSE);
}

static void check(const MdOut* out, const gchar* tag, const gchar* expected) {
    gchar* s = spans(out, tag);
    g_assert_cmpstr(s, ==, expected);
    g_free(s);
}

static MdOut* parse(const gchar* html) {
    return html_parse(html, NULL, FALSE, NULL, 0);
}

static void test_inline(void) {
    MdOut* out = parse("<h1>Big  title</h1><p>Some <b>bold</b>   and <i>it</i>&amp;<code>x</code></p>"
                       "<p>A <a href=\"http://x.org\">site</a>, <a href=\"http://y.org\">http://y.org</a>, "
                       "<a href=\"#top\">up</a>, <abbr title=\"HyperText\">HTML</abbr>.</p>");
    g_assert_cmpstr(out->text->str, ==,
                    "Big title\n\nSome bold and it&x\n\nA site ↗ [http://x.org], http://y.org, up [#top], "
                    "HTML (HyperText).\n\n");
    check(out, "html_h1", "Big title");
    check(out, "html_bold", "bold");
    check(out, "html_italic", "it");
    check(out, "html_code", "x");
    check(out, "html_link", "site|http://y.org|up");
    check(out, "html_tag", " ↗ [http://x.org]| [#top]| (HyperText)");
    md_out_free(out);
}

static void test_blocks(void) {
    MdOut* out = parse("<pre><code class=\"language-c\">int x;\n  y;</code></pre>"
                       "<blockquote>quoted <br>two</blockquote><script>hidden()</script><!-- no -->"
                       "<hr><dl><dt>Term</dt><dd>Def</dd></dl>");
    g_assert_cmpstr(out->text->str, ==,
                    "  ──  c  ──\nint x;\n  y;\n\n  │ quoted \n  │ two\n\n"
                    "────────────────────────────────────────────────────────────────────────\n\n"
                    "Term\nDef\n");
    check(out, "html_code_header", "  ──  c  ──\n");
    check(out, "html_pre", "int x;\n  y;");
    check(out, "html_quote_bar", "  │ |  │ ");
    check(out, "html_dt", "Term");
    md_out_free(out);
}

static void test_lists(void) {
    MdOut* out = parse("<ul><li>a<ul><li>b<ul><li>c</li></ul></li></ul></li></ul>"
                       "<ol start=\"3\"><li>three</li><li>four</li></ol>"
                       "<ol type=\"a\"><li>x</li></ol><ol type=\"I\"><li>y</li><li>z</li></ol>"
                       "<ul><li><input type=\"checkbox\" checked> done</li><li><input type=checkbox> todo</li></ul>"
                       "<ul><li>first<p>second para</p></li></ul>");
    g_assert_cmpstr(out->text->str, ==,
                    "• a\n◦ b\n▪ c\n3. three\n4. four\na. x\nI. y\nII. z\n☑ done\n☐ todo\n• first\nsecond para\n");
    check(out, "html_li_ul_d0", "• a|• first");
    check(out, "html_li_ul_d2", "▪ c");
    check(out, "html_li_task_d0", "☑ done|☐ todo");
    check(out, "html_li_p_ul_d0", "second para");
    check(out, "html_task_done", "☑ ");
    md_out_free(out);
}

static void test_table(void) {
    MdOut* out = parse("<table><caption>Sizes</caption><tr><td>name</td><td>size</td></tr>"
                       "<tr><td>a</td><td>12</td></tr>"
                       "<tr><td>an extremely long cell that goes on past forty characters</td></tr></table>");
    g_assert_cmpstr(out->text->str, ==,
                    "  Sizes\n\n\n" /* the caption's line break counted, then reset by its text */
                    "  ┌──────────────────────────────────────────┬──────┐\n"
                    "  │ name                                     │ size │\n"
                    "  ├──────────────────────────────────────────┼──────┤\n"
                    "  │ a                                        │   12 │\n"
                    "  │ an extremely long cell that goes on pas… │      │\n"
                    "  └──────────────────────────────────────────┴──────┘\n\n\n");
    check(out, "html_table_caption", "  Sizes\n");
    check(out, "html_table_header", "  │ name                                     │ size │\n");
    md_out_free(out);
}

static void test_head_and_preview(void) {
    MdOut* out = html_parse("<head><title>The &amp; Title</title><meta name=\"author\" content=\"Ann\">"
                            "<meta name=\"description\" content=\"About it\"></head><body>text<img src=\"no.png\" "
                            "alt=\"Alt text\"></body>",
                            "/nonexistent/doc.html", TRUE, "doc.html", 2048);
    g_assert_true(g_str_has_prefix(out->text->str,
                                   "[ PREVIEW ] doc.html (2.0\xc2\xa0kB in all)\nShowing the first 64 KB of this large file.\n\n"));
    g_assert_nonnull(strstr(out->text->str, "The & Title\n"));
    g_assert_nonnull(strstr(out->text->str, "Ann  •  "));
    g_assert_nonnull(strstr(out->text->str, "About it\n"));
    g_assert_true(g_str_has_suffix(out->text->str, "text\xef\xbf\xbc [Alt text]\n"));
    guint glyphs = 0;
    for (guint i = 0; i < out->objects->len; i++) glyphs += g_array_index(out->objects, MdObject, i).kind == MD_OBJECT_GLYPH;
    g_assert_cmpuint(glyphs, ==, 4); /* link, author, description, image */
    md_out_free(out);
}

static void test_show(void) {
    if (no_display()) return;
    GtkTextBuffer* buffer = gtk_text_buffer_new(NULL);
    ensure_html_tags(buffer);
    render_html_to_buffer(buffer, NULL, "<b>bold</b> text", NULL, FALSE, NULL, 0);
    GtkTextIter a, b;
    gtk_text_buffer_get_bounds(buffer, &a, &b);
    gchar* text = gtk_text_buffer_get_text(buffer, &a, &b, FALSE);
    g_assert_cmpstr(text, ==, "bold text\n");
    g_free(text);
    GtkTextTag* bold = gtk_text_tag_table_lookup(gtk_text_buffer_get_tag_table(buffer), "html_bold");
    g_assert_true(gtk_text_iter_has_tag(&a, bold));
    g_object_unref(buffer);
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_add_func("/html/inline", test_inline);
    g_test_add_func("/html/blocks", test_blocks);
    g_test_add_func("/html/lists", test_lists);
    g_test_add_func("/html/table", test_table);
    g_test_add_func("/html/head_and_preview", test_head_and_preview);
    g_test_add_func("/html/show", test_show);
    return g_test_run();
}
