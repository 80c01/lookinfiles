/* Differential test of markdown (tools/rust_difftest.sh
 * src/markup/markdown.c), on the frame of gtk_side.h.
 *
 * Each round: a text view in a window, some of the Markdown tags made
 * beforehand with other properties (ensure keeps them), the fonts and
 * palette random or reset; ensure_markdown_tags() once or twice, then a
 * random Markdown text rendered (render_markdown_to_buffer()) with the
 * view or without (text tables), as a preview or not, then the theme
 * changed and the role tags refreshed. Compared: every tag of the table
 * with every property it sets (tab stops included) after each call and
 * after the refresh, the buffer's text in runs of tags with its objects,
 * the links recorded; every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "markup/markdown.h"
#include "markup/markdown_link.h"
#include "theme/fonts.h"
#include "theme/palette.h"
#include "theme/text_tags.h"
#include "gtk_side.h"
#include "text_dump.h"

void c_ensure_markdown_tags(GtkTextBuffer* buffer);
void c_render_markdown_to_buffer(GtkTextBuffer* buffer, GtkTextView* view, const gchar* markdown_text,
                                 const gchar* doc_path, gboolean is_preview, const gchar* file_name, gint64 total_size);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static const gchar* const NAMES[] = {"md_h1", "md_code_block", "md_li_ul_d3", "md_li_p_ol_d7", "md_table",
                                     "md_list_disc", "md_strike", "md_li_task_d0", "md_alert_tip", "other"};
static const gchar* const COLORS[] = {"#102030", "#ff8800", "#abcdef", "#000000", "#ffffff"};
static const gchar* const FAMILIES[] = {"Monospace", "DejaVu Sans", "Serif", "Noto Sans Mono"};
static const gchar* const LINES[] = {
    "# Title", "## Sub", "###### six", "text with **bold** and *it* and `code`", "> quote", "> [!NOTE]", "> [!TIP] tip",
    "- item", "  - nested", "1. one", "- [ ] todo", "- [x] done", "- [-] running", "```c", "int x = 1;", "```",
    "```mermaid", "---", "", "", "| a | b |", "|---|:-:|", "| 1 | [l](u.md) |", "$$x^2$$", "a $y$ b", "![alt](no.png)",
    "~~s~~ and ***bi***", "[link](http://x.org)", "Setext", "===", "  more", "\\[ z \\]",
};

static void randomize_theme(void) {
    if (gtk_side_pick(2) == 0) {
        palette_reset();
        fonts_reset();
        return;
    }
    for (gint i = 0; i < 6; i++) palette_set(gtk_side_pick(PAL_COUNT), GTK_SIDE_SOME(COLORS));
    fonts_set(FONT_CODE, GTK_SIDE_SOME(FAMILIES), 10 + gtk_side_pick(8));
}

static void on_link(GtkTextView* view, const gchar* url, gpointer data) {
    (void)view;
    (void)url;
    (void)data;
}

static void run(guint rounds) {
    GtkWidget* win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(win), 500, 400);
    gtk_window_present(GTK_WINDOW(win));
    for (guint round = 0; round < rounds; round++) {
        randomize_theme();
        GtkWidget* sw = gtk_scrolled_window_new();
        GtkTextView* view = GTK_TEXT_VIEW(gtk_text_view_new());
        gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(sw), GTK_WIDGET(view));
        gtk_window_set_child(GTK_WINDOW(win), sw);
        if (gtk_side_pick(2)) markdown_link_attach(view, on_link, NULL);
        GtkTextBuffer* buf = gtk_text_view_get_buffer(view);
        gint pre = gtk_side_pick(4);
        for (gint i = 0; i < pre; i++) {
            const gchar* n = GTK_SIDE_SOME(NAMES);
            if (gtk_text_tag_table_lookup(gtk_text_buffer_get_tag_table(buf), n) == NULL)
                gtk_text_buffer_create_tag(buf, n, "weight", 300 + i, "left-margin", 3, NULL);
        }
        GString* s = g_string_new(NULL);
        gint calls = 1 + gtk_side_pick(2);
        for (gint k = 0; k < calls; k++) {
            CALL(ensure_markdown_tags)(buf);
            g_string_append_printf(s, "call %d\n", k);
            text_dump_tags(s, buf);
        }
        GString* md = g_string_new(NULL);
        gint n = gtk_side_pick(25);
        for (gint i = 0; i < n; i++) g_string_append_printf(md, "%s\n", GTK_SIDE_SOME(LINES));
        gboolean with_view = gtk_side_pick(3) > 0;
        gboolean preview = gtk_side_pick(4) == 0;
        CALL(render_markdown_to_buffer)(buf, with_view ? view : NULL, gtk_side_pick(20) == 0 ? NULL : md->str,
                                        gtk_side_pick(2) ? NULL : "/nonexistent/doc.md", preview,
                                        gtk_side_pick(3) == 0 ? NULL : "doc.md", gtk_side_pick(100000));
        gtk_side_settle(win);
        g_string_append_printf(s, "rendered [%s] view %d preview %d\n", md->str, with_view, preview);
        text_dump_text(s, buf);
        g_string_append_printf(s, "links %u\n", markdown_link_count(buf));
        randomize_theme();
        text_tags_refresh_all();
        g_string_append(s, "refreshed\n");
        text_dump_tags(s, buf);
        gchar* label = g_strdup_printf("round %u", round);
        gtk_side_record(label, s->str);
        g_free(label);
        g_string_free(s, TRUE);
        g_string_free(md, TRUE);
    }
    gtk_window_destroy(GTK_WINDOW(win));
    palette_reset();
    fonts_reset();
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "markdown", run);
}
