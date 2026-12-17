/* Differential test of md_show (tools/rust_difftest.sh src/markup/md_show.c),
 * on the frame of gtk_side.h.
 *
 * Each round: an MdOut made of random pieces (plain text and line breaks,
 * text with Markdown and html tags, tags unknown to the buffer, links over
 * text, pictures of random sizes, glyphs with or without a tag, tables with
 * ragged rows, aligns and links in cells, code of every fence language and
 * aliases, unknown languages and none, inline and display formulas of
 * different depths), shown in a buffer that already held text and links,
 * with the text view of a window (links attached or not) or none, the
 * palette's code colours random or not. Compared:
 * the buffer's text in runs of tags with its objects (paintables' types and
 * sizes, the grids anchored), the code colour tags made (md_hl_*) and the
 * formula rise tags with their properties, the links recorded; every
 * message logged (but GTK's debug message of each icon drawn, one per frame).
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "markup/md_show.h"
#include "markup/md_out.h"
#include "markup/markdown.h"
#include "markup/markdown_link.h"
#include "theme/text_style.h"
#include "theme/palette.h"
#include "gtk_side.h"
#include "text_dump.h"

#include <string.h>

void c_md_out_show(GtkTextBuffer* buffer, GtkTextView* view, const MdOut* md);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static const gchar* const TEXT[] = {"plain", " ", "\n", "two words", "ünïcødé", "日本語", "🙂", "a\nb\n", "\t"};
static const gchar* const TAGS[] = {"md_bold", "md_italic", "md_h1", "md_link", "md_quote", "html_bold", "md_code_block",
                                    "unknown_tag", "md_li_ul_d2", "md_table"};
static const gchar* const GLYPHS[] = {"image", "note", "warning", "link", "author", "no-such-glyph"};
static const gchar* const LANGS[] = {"c", "python", "py", "JS", "javascript", "node", "ts", "bash", "shell", "console",
                                     "yml", "md", "c++", "cs", "rs", "golang", "rb", "kt", "htm", "patch", "rust {.x}", "rs{.numbers}", "pl", "h", "cc", "hs", "Python3",
                                     "json", "nolang", "", "sh\tx", "Diff"};
static const gchar* const CODE[] = {"int main(void) { return 0; } /* c */\n", "def f(x):\n    return 'x'  # c\n",
                                    "echo \"$HOME\" | grep -v x\n", "{\"a\": [1, true, null]}\n", "", "x\n",
                                    "fn main() { let s = \"ü\"; }\n", "+ added\n- removed\n@@ -1 +1 @@\n",
                                    "async def f():\n    nonlocal x\n    return f\"{x}\" + b'y'\n",
                                    "my $x = 1; print \"$x\\n\";\n", "main = putStrLn \"hi\" -- c\n"};
static const gchar* const TEX[] = {"x^2", "\\frac{a}{b}", "a_{i_j}", "\\sum_{i=1}^n i", "x", "\\sqrt{\\frac{1}{2}}",
                                   "", "\\left( \\frac{\\frac{a}{b}}{c} \\right)"};
static const gchar* const CELLS[] = {"a", "`code`", "**b**", "[l](u.md)", "", "ünï"};
static const gchar* const ALIGNS[] = {"---", ":--", "--:", ":-:"};

static GString* followed;

static void on_link(GtkTextView* view, const gchar* url, gpointer data) {
    (void)view;
    (void)data;
    g_string_append_printf(followed, "[%s]", url);
}

static MdOut* random_md(void) {
    MdOut* md = md_out_new();
    gint n = gtk_side_pick(25);
    for (gint i = 0; i < n; i++) {
        gint k = gtk_side_pick(12);
        if (k < 3) {
            md_out_append(md, GTK_SIDE_SOME(TEXT), -1);
        } else if (k < 5) {
            gint start = md_out_offset(md);
            md_out_append(md, GTK_SIDE_SOME(TEXT), -1);
            md_out_tag_from(md, gtk_side_pick(2) ? start : MAX(0, start - gtk_side_pick(5)), GTK_SIDE_SOME(TAGS));
        } else if (k == 5) {
            gint start = md_out_offset(md);
            md_out_append(md, "link text", -1);
            md_out_link_from(md, start, GTK_SIDE_SOME(((const gchar* const[]){"http://x.org", "doc.md#h", "#a"})));
        } else if (k == 6) {
            GdkPixbuf* pix = gdk_pixbuf_new(GDK_COLORSPACE_RGB, FALSE, 8, 1 + gtk_side_pick(gtk_side_pick(2) ? 300 : 1500), 1 + gtk_side_pick(200));
            gdk_pixbuf_fill(pix, 0x80808000);
            md_out_add_image(md, G_OBJECT(pix));
            g_object_unref(pix);
        } else if (k == 7) {
            md_out_add_glyph(md, GTK_SIDE_SOME(GLYPHS), gtk_side_pick(2) ? NULL : GTK_SIDE_SOME(TAGS));
        } else if (k == 8) {
            GPtrArray* rows = g_ptr_array_new_with_free_func((GDestroyNotify)g_ptr_array_unref);
            guint cols = 0;
            gint nr = 1 + gtk_side_pick(4);
            for (gint r = 0; r < nr; r++) {
                GPtrArray* cells = g_ptr_array_new_with_free_func(g_free);
                gint nc = gtk_side_pick(4);
                for (gint c = 0; c < nc; c++) g_ptr_array_add(cells, g_strdup(GTK_SIDE_SOME(CELLS)));
                cols = MAX(cols, (guint)nc);
                g_ptr_array_add(rows, cells);
            }
            GPtrArray* aligns = g_ptr_array_new_with_free_func(g_free);
            gint na = gtk_side_pick(4);
            for (gint a = 0; a < na; a++) g_ptr_array_add(aligns, g_strdup(GTK_SIDE_SOME(ALIGNS)));
            md_out_add_table(md, rows, aligns, cols);
        } else if (k == 9) {
            const gchar* code = GTK_SIDE_SOME(CODE);
            gint start = md_out_offset(md);
            md_out_append(md, code, -1);
            md_out_add_code(md, start, code, gtk_side_pick(8) == 0 ? NULL : GTK_SIDE_SOME(LANGS));
        } else if (k == 10) {
            md_out_add_math(md, GTK_SIDE_SOME(TEX), FALSE);
        } else {
            md_out_add_display_math(md, GTK_SIDE_SOME(TEX));
        }
    }
    return md;
}

/* GTK's debug message of each icon drawn (the glyphs): as many as frames */
static void drop_frame_messages(void) {
    static const gchar NOISE[] = "[log 128 snapshot symbolic icon using mask]";
    gchar* at;
    while ((at = strstr(gtk_side_log->str, NOISE)) != NULL) {
        g_string_erase(gtk_side_log, at - gtk_side_log->str, sizeof NOISE - 1);
    }
}

/* Tags whose name starts with prefix, with their properties */
static void dump_tags_prefixed(GString* s, GtkTextBuffer* buffer, const gchar* prefix) {
    GString* all = g_string_new(NULL);
    text_dump_tags(all, buffer);
    gchar** lines = g_strsplit(all->str, "\n", -1);
    gchar* want = g_strdup_printf("tag %s", prefix);
    for (gchar** l = lines; *l != NULL; l++) {
        if (g_str_has_prefix(*l, want)) g_string_append_printf(s, "%s\n", *l);
    }
    g_free(want);
    g_strfreev(lines);
    g_string_free(all, TRUE);
}

static void run(guint rounds) {
    followed = g_string_new(NULL);
#ifdef HAVE_GSV
    text_style_refresh_scheme(TRUE); /* the Dark+ scheme code is coloured with */
#endif
    GtkWidget* win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(win), 600, 400);
    gtk_window_present(GTK_WINDOW(win));
    for (guint round = 0; round < rounds; round++) {
#ifdef HAVE_GSV
        /* code colours of the palette, random: the scheme written again */
        if (gtk_side_pick(2) == 0) {
            static const PaletteRole SYN[] = {PAL_SYN_COMMENT, PAL_SYN_KEYWORD, PAL_SYN_CONTROL, PAL_SYN_STRING,
                                              PAL_SYN_NUMBER, PAL_SYN_TYPE, PAL_SYN_FUNCTION, PAL_SYN_VARIABLE};
            for (guint i = 0; i < G_N_ELEMENTS(SYN); i++) {
                gchar* c = g_strdup_printf("#%02x%02x%02x", gtk_side_pick(256), gtk_side_pick(256), gtk_side_pick(256));
                palette_set(SYN[i], c);
                g_free(c);
            }
            text_style_refresh_scheme(TRUE);
        }
#endif
        GtkWidget* sw = gtk_scrolled_window_new();
        GtkTextView* view = GTK_TEXT_VIEW(gtk_text_view_new());
        gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(sw), GTK_WIDGET(view));
        gtk_window_set_child(GTK_WINDOW(win), sw);
        if (gtk_side_pick(2)) markdown_link_attach(view, on_link, NULL);
        GtkTextBuffer* buffer = gtk_text_view_get_buffer(view);
        ensure_markdown_tags(buffer);
        gboolean with_view = gtk_side_pick(4) > 0;
        GString* s = g_string_new(NULL);
        gint shows = 1 + gtk_side_pick(2);
        for (gint k = 0; k < shows; k++) {
            MdOut* md = random_md();
            g_string_append_printf(s, "show %d view %d\n", k, with_view);
            text_dump_md_out(s, md);
            CALL(md_out_show)(buffer, with_view ? view : NULL, md);
            md_out_free(md);
            gtk_side_settle(win);
            text_dump_text(s, buffer);
            dump_tags_prefixed(s, buffer, "md_hl_");
            dump_tags_prefixed(s, buffer, "md_math_rise_");
            guint nl = markdown_link_count(buffer);
            g_string_append_printf(s, "links %u:", nl);
            for (guint i = 0; i < nl; i++) {
                GtkTextIter a, b;
                const gchar* url = markdown_link_get(buffer, i, &a, &b);
                g_string_append_printf(s, " %d-%d %s", gtk_text_iter_get_offset(&a), gtk_text_iter_get_offset(&b), url);
            }
            g_string_append_c(s, '\n');
        }
        drop_frame_messages();
        gchar* l = g_strdup_printf("round %u", round);
        gtk_side_record(l, s->str);
        g_free(l);
        g_string_free(s, TRUE);
    }
    gtk_window_destroy(GTK_WINDOW(win));
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "md_show", run);
}
