/* Differential test of markdown_parse (tools/rust_difftest.sh
 * src/markup/markdown_parse.c), on the frame of gtk_side.h.
 *
 * Each round: a random Markdown text of lines (ATX and setext headings,
 * rules, quotes with GitHub alerts, fences with languages and diagram
 * labels, unclosed fences, display math with $$, \[ and environments,
 * tables with separator rows and alignments, lists bullet, ordered and
 * task at several indents with continuation lines, paragraphs, blank
 * lines) whose text is inline pieces (emphasis of every kind, code spans,
 * strikes, links with titles, <url>, nested brackets, pictures from a data
 * URI, a file next to the document, a %-escaped name, a ?query, a file:
 * URI, a remote URL or nothing, <img> with width, <br>, autolinks,
 * entities, escapes, inline and display math, dollars in prices, escaped dollars, a digit after
 * a closing dollar, UTF-8),
 * as a preview or not, with a document path or none, with widget tables or
 * text tables (blocks of header, separator and rows among them). Compared:
 * the MdOut (text, spans, links, objects with pictures' sizes, tables' rows and aligns, code and math, source points);
 * every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "markup/markdown_parse.h"
#include "markup/md_out.h"
#include "gtk_side.h"
#include "text_dump.h"

MdOut* c_markdown_parse(const gchar* markdown_text, const gchar* doc_path, gboolean is_preview, const gchar* file_name,
                        gint64 total_size, gboolean widget_tables);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static const gchar* const INLINE[] = {
    "word", "two words", " ", "  ", "*it*", "_it_", "snake_case_name", "**bold**", "__bold__", "***bi***", "___bi___",
    "*", "**", "_", "~~strike~~", "~~", "`code`", "``co`de``", "`", "[link](http://x.org)", "[t](u \"title\")",
    "[t](<a b>)", "[t](a(b)c)", "[![badge](b.svg)](http://y)", "[unclosed](x", "[x]", "[a\\]b](c)", "[l](#anchor)",
    "![alt](pic.png)", "![alt](pic%2Epng)", "![alt](pic.png?raw=true)", "![a](pic.png#frag)", "![](missing.png)",
    "![r](http://x.org/p.png)", "![f](file:///nonexistent/f.png)", "<img src=\"pic.png\" width=\"2\">",
    "<img src='missing.png' alt='Alt'>", "<IMG/src=pic.png>", "<img src=\" pic.png \" width=50%>", "<img alt=x>",
    "<br>", "<br/>", "<br />", "<http://auto.link>", "<mailto:a@b.c>", "<b>html</b>", "<", ">", "&amp;", "&lt;",
    "&quot;", "&nbsp;", "&#39;", "&bogus;", "&", "\\*", "\\\\", "\\", "\\_x\\_", "$x^2$", "$$a+b$$", "$5 and $10",
    "$ x$", "$x $", "$a\\$b$", "$a\\\\$ c$", "$y\\\\\\$z$", "$x$1 y$", "$p$2", "$q$ $r$", "$`a`$", "\\(a\\)", "\\[b\\]", "\\begin{cases} a \\end{cases}", "\\begin{foo}", "\\b", "ünïcødé",
    "日本語", "🙂", "a|b", "x\\|y", "#hash", "1.", "-", "+", "!", "![", "[", "]", "(", ")", "\t",
};
static const gchar* const PREFIX[] = {
    "", "", "", "", "# ", "## ", "###### ", "####### ", "#", "> ", ">", "> > ", "> [!NOTE]", "> [!TIP] x",
    "> [!WARNING]", "> [!CAUTION]", "> [!IMPORTANT]", "> [!BOGUS]", "- ", "* ", "+ ", "1. ", "2) ", "10. ", "- [ ] ",
    "- [x] ", "- [X] ", "- [/] ", "- [-] ", "  - ", "    - ", "      * ", "   1. ", "  ", "    ", "| ", "\t",
};
static const gchar* const WHOLE[] = {
    "", "", "", "---", "***", "___", "- - -", "===", "--", "-- x", "```", "```c", "```python", "~~~", "~~~ mermaid",
    "```plantuml", "```math", "```katex", "```Math x", "```dot", "```graphviz", "```latex", "```tex", "```js {.x}", "  ```", "$$", "$$ x^2 $$", "$$x",
    "\\[", "\\]", "\\[ a \\]", "\\begin{align}", "\\end{align}", "\\begin{equation*} e \\end{equation*}",
    "\\begin{pmatrix}", "\\end{pmatrix}", "| a | b |", "|---|:-:|", "| --- | ---: |", "a | b", "--- | ---",
    "| 1 | 2 | 3 |", "|x|", "#", "##", "# Title #", "1.", "-", "> ", ">",
};

static gchar* data_uri;
static gchar* doc_dir;

static gchar* random_markdown(void) {
    GString* m = g_string_new(NULL);
    gint lines = gtk_side_pick(40);
    for (gint l = 0; l < lines; l++) {
        if (gtk_side_pick(8) == 0) {
            /* a table: header, separator, rows starting with a pipe or not */
            static const gchar* const SEPS[] = {"|---|---|", "| :-- | --: | :-: |", "|-|-|-|", "|--|", " | --- |"};
            gint cols = gtk_side_pick(4);
            for (gint c = 0; c < cols; c++) g_string_append_printf(m, "| %s ", GTK_SIDE_SOME(INLINE));
            g_string_append_printf(m, "|\n%s\n", GTK_SIDE_SOME(SEPS));
            gint rows = gtk_side_pick(4);
            for (gint r = 0; r < rows; r++) {
                gint n = gtk_side_pick(5);
                if (gtk_side_pick(5) > 0) g_string_append_c(m, '|');
                for (gint c = 0; c < n; c++) g_string_append_printf(m, " %s |", GTK_SIDE_SOME(INLINE));
                g_string_append_c(m, '\n');
            }
            continue;
        } else if (gtk_side_pick(3) == 0) {
            g_string_append(m, GTK_SIDE_SOME(WHOLE));
        } else {
            g_string_append(m, GTK_SIDE_SOME(PREFIX));
            gint n = gtk_side_pick(6);
            for (gint i = 0; i < n; i++) {
                gint k = gtk_side_pick(30);
                if (k == 0) g_string_append_printf(m, "![d](%s)", data_uri);
                else if (k == 1) g_string_append_printf(m, "<img src=\"%s\">", data_uri);
                else g_string_append(m, GTK_SIDE_SOME(INLINE));
                if (gtk_side_pick(2) == 0) g_string_append_c(m, ' ');
            }
        }
        if (l + 1 < lines || gtk_side_pick(2) == 0) g_string_append(m, gtk_side_pick(10) == 0 ? "\r\n" : "\n");
    }
    return g_string_free(m, FALSE);
}

static void run(guint rounds) {
    doc_dir = g_dir_make_tmp("diff_md_XXXXXX", NULL);
    GdkPixbuf* pix = gdk_pixbuf_new(GDK_COLORSPACE_RGB, TRUE, 8, 5, 3);
    gdk_pixbuf_fill(pix, 0x336699ff);
    gchar* file = g_build_filename(doc_dir, "pic.png", NULL);
    gdk_pixbuf_save(pix, file, "png", NULL, NULL);
    gchar* buf = NULL;
    gsize len = 0;
    gdk_pixbuf_save_to_buffer(pix, &buf, &len, "png", NULL, NULL);
    gchar* b64 = g_base64_encode((const guchar*)buf, len);
    data_uri = g_strconcat("data:image/png;base64,", b64, NULL);
    g_free(b64);
    g_free(buf);
    g_object_unref(pix);
    gchar* doc_path = g_build_filename(doc_dir, "doc.md", NULL);

    for (guint round = 0; round < rounds; round++) {
        gchar* md_text = gtk_side_pick(30) == 0 ? NULL : random_markdown();
        gboolean preview = gtk_side_pick(4) == 0;
        const gchar* path = gtk_side_pick(4) == 0 ? NULL : doc_path;
        const gchar* name = gtk_side_pick(5) == 0 ? NULL : "doc.md";
        gint64 size = gtk_side_pick(3) == 0 ? -5 : (gint64)gtk_side_pick(5000000);
        gboolean widgets = gtk_side_pick(2);
        GString* s = g_string_new(NULL);
        g_string_append_printf(s, "md[%s] preview %d path %d name %s size %" G_GINT64_FORMAT " widgets %d\n",
                               md_text ? md_text : "NULL", preview, path != NULL, name ? name : "NULL", size, widgets);
        MdOut* md = CALL(markdown_parse)(md_text, path, preview, name, size, widgets);
        text_dump_md_out(s, md);
        md_out_free(md);
        gchar* l = g_strdup_printf("round %u", round);
        gtk_side_record(l, s->str);
        g_free(l);
        g_string_free(s, TRUE);
        g_free(md_text);
    }
    g_unlink(file);
    g_rmdir(doc_dir);
    g_free(file);
    g_free(doc_path);
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "markdown_parse", run);
}
