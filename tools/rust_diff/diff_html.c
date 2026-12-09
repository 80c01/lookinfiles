/* Differential test of html (tools/rust_difftest.sh src/markup/html.c), on
 * the frame of gtk_side.h.
 *
 * Each round: a random HTML document of pieces (headings, inline styles
 * nested or left open, links with text, URLs or anchors, abbr with titles,
 * pre and code with languages, quotes, lists ordered and not with type
 * and start attributes, nested deeper than 8, items with checkboxes,
 * paragraphs and br in items, definition lists, details, figures, tables
 * with captions, th and td, numbers, ragged and unclosed rows, long cells,
 * images from a data URI, a file next to the document, an absolute path or
 * nothing, with width attributes, title and meta author / description,
 * comments, declarations, processing instructions, script, style, svg and
 * noscript, head blocks, entities, white space of every kind, broken tags,
 * and snippets whose parts must meet: links named by their URL, paragraphs
 * in items, br in items, numbers past the roman ones, task items, quotes
 * of several words, empty anchors, spaces after blocks),
 * as a preview or not, with a document path or none. Compared: the MdOut
 * of html_parse() (text, spans, links, objects with the pictures' sizes),
 * then the buffer filled by render_html_to_buffer() (with a text view or
 * none; html tags made first): its text in runs of tags and its objects;
 * every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "markup/html.h"
#include "markup/html_tags.h"
#include "markup/md_out.h"
#include "gtk_side.h"
#include "text_dump.h"

MdOut* c_html_parse(const gchar* html_text, const gchar* doc_path, gboolean is_preview, const gchar* file_name,
                    gint64 total_size);
void c_render_html_to_buffer(GtkTextBuffer* buffer, GtkTextView* view, const gchar* html_text, const gchar* doc_path,
                             gboolean is_preview, const gchar* file_name, gint64 total_size);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static const gchar* const OPEN[] = {
    "<b>", "<strong>", "<i>", "<em>", "<cite>", "<var>", "<dfn>", "<address>", "<u>", "<ins>", "<s>", "<del>",
    "<strike>", "<code>", "<samp>", "<tt>", "<kbd>", "<mark>", "<small>", "<sub>", "<sup>", "<abbr title=\"Hyper Text\">",
    "<abbr>", "<abbr title=''>", "<a href=\"http://x.org/a\">", "<a href='#sec'>", "<a href=\"#\">", "<a>", "<a href=\"\">",
    "<a href=http://x.org/a>", "<h1>", "<h2>", "<h3 class=x>", "<h4>", "<h5>", "<h6>", "<p>", "<P>", "<br>", "<br/>",
    "<hr>", "<blockquote>", "<pre>", "<pre class=\"language-c\">", "<pre><code class=\"lang-python\">",
    "<code class=\"language-rust\">", "<ul>", "<ol>", "<ol type=\"a\">", "<ol type=A start=25>", "<ol type='i' start=\"11\">",
    "<ol type=I>", "<ol start=\"-2\">", "<ol start=x>", "<ol start=99999999999>", "<ul class=\"task-list\">", "<li>",
    "<li class=\"task-list-item\">", "<li>\n  <input type=\"checkbox\" checked>", "<li> <INPUT TYPE=CHECKBOX>",
    "<li><input type=text>", "<input type=\"checkbox\">", "<input type=checkbox checked=\"\">", "<dl>", "<dt>", "<dd>",
    "<details>", "<summary>", "<figure>", "<figcaption>", "<div>", "<section>", "<article>", "<header>", "<footer>",
    "<nav>", "<aside>", "<main>", "<span>", "<font color=red>", "< b>", "<\tb>", "<br >",
};
static const gchar* const CLOSE[] = {
    "</b>", "</strong>", "</i>", "</em>", "</cite>", "</u>", "</s>", "</del>", "</code>", "</tt>", "</kbd>", "</mark>",
    "</small>", "</sub>", "</sup>", "</abbr>", "</a>", "</A>", "</h1>", "</h2>", "</h3>", "</h4>", "</h5>", "</h6>",
    "</p>", "</blockquote>", "</pre>", "</ul>", "</ol>", "</li>", "</dl>", "</dt>", "</dd>", "</details>",
    "</summary>", "</figure>", "</figcaption>", "</div>", "</section>", "</main>", "</span>", "</ b>", "</>",
};
static const gchar* const TEXT[] = {
    "hello", "world", "Hyper Text", "http://x.org/a", "#sec", " ", "  ", "\n", "\t", "\r\n", "\v", "\f", "a  b",
    "&amp;", "&lt;tag&gt;", "&nbsp;", "&#65;", "&#x263A;", "&bogus;", "&", "& ", "&copy", "&#0;", "ünïcødé", "日本語",
    "12.5", "$3", "-7", "text with several words to make a line longer", "x < y", "a > b", "<", "<<", "\"q\"",
    "line\nbreak", "  indented\n    code\n", "🙂", "3 ", "&#32;",
};
static const gchar* const HEAD[] = {
    "<title>The Title</title>", "<title> &amp; spaced   title </title>", "<title></title>", "<TITLE>Up</TITLE>",
    "<meta name=\"author\" content=\"Ann Author\">", "<meta name=\"description\" content=\"A short description.\">",
    "<meta property=\"description\" content=\"Very long description repeated, very long description repeated, very long "
    "description repeated, very long description repeated, ünïcødé end.\">",
    "<meta name=author content=''>", "<head><title>In head</title><meta name=\"author\" content=\"H\"></head>",
    "<head>\n<style>p{}</style></head>", "<!DOCTYPE html>", "<?xml version=\"1.0\"?>", "<html>", "<body>",
};
static const gchar* const SKIP[] = {
    "<!-- a comment <b>x</b> -->", "<!---->", "<!DOCTYPE x>", "<?pi stuff?>", "<script>var a = '<b>';</script>",
    "<SCRIPT type=x>1</script >", "<style>b { }</style>", "<svg><text>x</text></svg>", "<noscript>no</noscript>",
    "<head>skip me</head>", "<header>kept</header>", "<scripted>",
};
static const gchar* const CELLS[] = {
    "a", "12", "$3.50", "-4", "+1", " 7 ", "\xc2\xa0" "5", "name", "a cell much longer than forty characters in all, cut",
    "ünïcødé", "<b>bold</b>", "&amp;", "", "日本語日本語日本語日本語日本語日本語日本語日本語日本語日本語日本語日本語日本語日本語",
};
static const gchar* const BROKEN[] = {"<!-- never closed", "<! never", "<? never", "<script> never", "<b", "<", "<a href=\"x",
                                      "<table><tr><td>x", "<head"};

/* Pieces whose parts must meet: links named by their URL, paragraphs in
 * items, numbers past the roman ones, task items, head blocks, spaces
 * after a line ended by a block */
static const gchar* const SNIPPETS[] = {
    "<a href=\"http://x.org/a\">http://x.org/a</a>", "<a href=\"#sec\">#sec</a>", "<a href='u'> u </a>",
    "<a href=\"http://x.org/a\">other</a>", "<ul><li>item<p>para</p>more</li></ul>",
    "<ol><li>one<p>two</p><p>three</p></li></ol>", "<ol type=i start=11><li>a<li>b<li>c</ol>",
    "<ol type=I start=12><li>a<li>b</ol>", "<ul><li class=\"task-list-item\">t</li></ul>", "<li class=task>x</li>",
    "<head class=x><title>H</title>skip</head>", "<head\n>skip</head>", "w<hr> x", "<table><tr><td>a</td></tr></table> y",
    "<pre>p</pre> z", "<a href=\"#\">top</a>", "<ul><li>a<br>b<br>c</li></ul>", "<ol><li>a<br><b>b<br>c</b></li></ol>",
    "<blockquote>a b <i>c</i> d<br>e f</blockquote>", "a&#10; b", "x&#x0a;\n y", "<meta name=\"description\" content=\"A description of one hundred and ten characters, more or "
    "less: enough to pass a hundred but not twelve.\">",
    "<table><tr><th>h</th><th>n</th></tr><tr><td>a</td><td>-12</td></tr><tr><td>b</td><td>- 5</td></tr>"
    "<tr><td>c</td><td>+3</td></tr></table>",
};

static gchar* data_uri;
static gchar* doc_dir;

static void add_table(GString* h) {
    g_string_append(h, GTK_SIDE_SOME(((const gchar* const[]){"<table>", "<TABLE border=1>", "<table\n>"})));
    if (gtk_side_pick(3) == 0) g_string_append(h, "<caption> The &amp; caption </caption>");
    gint rows = gtk_side_pick(5);
    for (gint r = 0; r < rows; r++) {
        g_string_append(h, gtk_side_pick(5) == 0 ? "<tr class=x>" : "<tr>");
        gint cols = gtk_side_pick(5);
        for (gint c = 0; c < cols; c++) {
            gboolean th = gtk_side_pick(r == 0 ? 2 : 6) == 0;
            g_string_append(h, th ? "<th>" : gtk_side_pick(4) == 0 ? "<td align=right>" : "<td>");
            g_string_append(h, GTK_SIDE_SOME(CELLS));
            if (gtk_side_pick(5) > 0) g_string_append(h, th ? "</th>" : "</td>");
        }
        if (gtk_side_pick(5) > 0) g_string_append(h, "</tr>");
        if (gtk_side_pick(4) == 0) g_string_append(h, "\n");
    }
    if (gtk_side_pick(8) > 0) g_string_append(h, "</table>");
}

static void add_image(GString* h) {
    const gchar* srcs[] = {data_uri, "pic.png", "missing.png", "/nonexistent/abs.png", "", "data:image/png;base64,!!"};
    gchar* path = g_build_filename(doc_dir, "pic.png", NULL);
    const gchar* src = gtk_side_pick(7) == 0 ? path : GTK_SIDE_SOME(srcs);
    g_string_append_printf(h, "<img src=\"%s\"", src);
    if (gtk_side_pick(2) == 0) g_string_append(h, GTK_SIDE_SOME(((const gchar* const[]){" alt=\"An alt\"", " alt=''"})));
    if (gtk_side_pick(2) == 0)
        g_string_append(h, GTK_SIDE_SOME(((const gchar* const[]){" width=\"2\"", " width=50%", " width=0", " width=x",
                                                                  " width=\" 3\"", " width=99999", " width=10%", " width=\"7\""})));
    g_string_append(h, gtk_side_pick(2) ? ">" : "/>");
    g_free(path);
}

static gchar* random_html(void) {
    GString* h = g_string_new(NULL);
    gint nh = gtk_side_pick(4);
    for (gint i = 0; i < nh; i++) g_string_append(h, GTK_SIDE_SOME(HEAD));
    gint n = gtk_side_pick(60);
    for (gint i = 0; i < n; i++) {
        gint k = gtk_side_pick(23);
        if (k < 6) g_string_append(h, GTK_SIDE_SOME(OPEN));
        else if (k < 10) g_string_append(h, GTK_SIDE_SOME(CLOSE));
        else if (k < 16) g_string_append(h, GTK_SIDE_SOME(TEXT));
        else if (k == 16) g_string_append(h, GTK_SIDE_SOME(SKIP));
        else if (k == 17) add_table(h);
        else if (k == 18) add_image(h);
        else if (k >= 20) g_string_append(h, GTK_SIDE_SOME(SNIPPETS));
        else if (gtk_side_pick(4) == 0) g_string_append(h, GTK_SIDE_SOME(HEAD));
        else {
            /* a list nested deep */
            gint d = 1 + gtk_side_pick(12);
            for (gint j = 0; j < d; j++) g_string_append_printf(h, "%s<li>x%d", gtk_side_pick(2) ? "<ol>" : "<ul>", j);
        }
    }
    if (gtk_side_pick(10) == 0) g_string_append(h, GTK_SIDE_SOME(BROKEN));
    /* (the C read past the end of a text ending in "</table") */
    if (g_str_has_suffix(h->str, "</table")) g_string_append_c(h, '\n');
    return g_string_free(h, FALSE);
}

static void run(guint rounds) {
    doc_dir = g_dir_make_tmp("diff_html_XXXXXX", NULL);
    GdkPixbuf* pix = gdk_pixbuf_new(GDK_COLORSPACE_RGB, TRUE, 8, 40, 20);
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
    gchar* doc_path = g_build_filename(doc_dir, "doc.html", NULL);

    GtkWidget* sw = gtk_scrolled_window_new();
    GtkTextView* view = GTK_TEXT_VIEW(gtk_text_view_new());
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(sw), GTK_WIDGET(view));
    GtkWidget* win = gtk_window_new();
    gtk_window_set_child(GTK_WINDOW(win), sw);
    gtk_window_set_default_size(GTK_WINDOW(win), 500, 400);
    gtk_window_present(GTK_WINDOW(win));

    for (guint round = 0; round < rounds; round++) {
        gchar* html = random_html();
        gboolean preview = gtk_side_pick(4) == 0;
        const gchar* path = gtk_side_pick(4) == 0 ? NULL : doc_path;
        const gchar* name = gtk_side_pick(5) == 0 ? NULL : "doc.html";
        gint64 size = gtk_side_pick(3) == 0 ? -5 : (gint64)gtk_side_pick(5000000);
        GString* s = g_string_new(NULL);
        g_string_append_printf(s, "html[%s] preview %d path %d name %s size %" G_GINT64_FORMAT "\n", html, preview,
                               path != NULL, name ? name : "NULL", size);
        MdOut* md = CALL(html_parse)(html, path, preview, name, size);
        text_dump_md_out(s, md);
        md_out_free(md);

        gboolean with_view = gtk_side_pick(2);
        GtkTextBuffer* buffer = with_view ? gtk_text_view_get_buffer(view) : gtk_text_buffer_new(NULL);
        ensure_html_tags(buffer);
        CALL(render_html_to_buffer)(buffer, with_view ? view : NULL, html, path, preview, name, size);
        g_string_append_printf(s, "shown (view %d)\n", with_view);
        text_dump_text(s, buffer);
        if (!with_view) g_object_unref(buffer);
        /* the temporary directory: not the same in the two processes */
        gchar** parts = g_strsplit(s->str, doc_dir, -1);
        gchar* state = g_strjoinv("DIR", parts);
        g_strfreev(parts);
        gchar* l = g_strdup_printf("round %u", round);
        gtk_side_record(l, state);
        g_free(state);
        g_free(l);
        g_string_free(s, TRUE);
        g_free(html);
    }
    gtk_window_destroy(GTK_WINDOW(win));
    g_unlink(file);
    g_rmdir(doc_dir);
    g_free(file);
    g_free(doc_path);
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "html", run);
}
