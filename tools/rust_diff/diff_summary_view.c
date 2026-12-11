/* Differential test of summary_view (tools/rust_difftest.sh
 * src/preview/summary_view.c), on the frame of gtk_side.h.
 *
 * Each round: a text view in a window (its font one of three sizes, so the
 * tab stops measured differ), then 1 to 5 renders of random lines: kinds
 * TITLE to TEXT, texts short, empty, long (past PREVIEW_SUMMARY_NAME_MAX,
 * ASCII and multibyte), with tabs and newlines; details NULL or not; a
 * glyph, a file icon (a name), both or none. A render of NULL or of no
 * lines too, and a render into a buffer that already holds text. Compared
 * after each render: the text in runs of the same tags with the
 * paintables (type, size, a hash of what each draws), every tag of the table with its properties
 * (the tab stops in pixels), the view's dump.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "preview/summary_view.h"
#include "gtk_side.h"
#include "text_dump.h"

void c_summary_view_render(GtkWidget* view, GPtrArray* lines);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static const gchar* const texts[] = {
    "Name", "", "Files", "x", "Remote folder with a very long name that goes past the column",
    "Ünïcödé ñame – ✓ with more than forty characters in it, surely", "日本語のファイル名", "tab\there",
    "two\nlines", "Ctrl+Shift+F", "Enter", "~/projects/lookinfiles/src/preview/summary_view.c",
    "a b c", "Size", "12 KB", "(empty)",
};

static const gchar* const glyphs[] = { "folder", "file", "notebook", "trash", "machine", "bookmark", "nonexistent-glyph" };
static const gchar* const icons[] = { "a.txt", "main.c", "picture.png", "archive.tar.gz", "README", "noext" };

static void line_free(gpointer data) {
    PreviewSummaryLine* l = data;
    g_free(l->text);
    g_free(l->detail);
    g_free(l->glyph);
    g_free(l->file_icon);
    g_free(l);
}

static GPtrArray* random_lines(void) {
    GPtrArray* lines = g_ptr_array_new_with_free_func(line_free);
    gint n = gtk_side_pick(4) == 0 ? gtk_side_pick(3) : 1 + gtk_side_pick(14);
    for (gint i = 0; i < n; i++) {
        PreviewSummaryLine* l = g_new0(PreviewSummaryLine, 1);
        l->kind = (PreviewSummaryKind)gtk_side_pick(7);
        l->text = g_strdup(GTK_SIDE_SOME(texts));
        if (gtk_side_pick(3) > 0) l->detail = g_strdup(GTK_SIDE_SOME(texts));
        gint icon = gtk_side_pick(4);
        if (icon == 1 || icon == 3) l->glyph = g_strdup(GTK_SIDE_SOME(glyphs));
        if (icon >= 2) l->file_icon = g_strdup(GTK_SIDE_SOME(icons));
        g_ptr_array_add(lines, l);
    }
    return lines;
}

static void describe(GString* s, GPtrArray* lines) {
    if (lines == NULL) {
        g_string_append(s, "lines NULL\n");
        return;
    }
    for (guint i = 0; i < lines->len; i++) {
        PreviewSummaryLine* l = g_ptr_array_index(lines, i);
        g_string_append_printf(s, "line %d [%s] [%s] %s %s\n", l->kind, l->text, l->detail ? l->detail : "-",
                               l->glyph ? l->glyph : "-", l->file_icon ? l->file_icon : "-");
    }
}

/* What each paintable of the buffer draws (a glyph and a file icon are
 * both 16x16 paintables of one type): its render node serialized, hashed */
static void paintables(GString* s, GtkTextBuffer* buffer) {
    GtkTextIter it;
    gtk_text_buffer_get_start_iter(buffer, &it);
    do {
        GdkPaintable* p = gtk_text_iter_get_paintable(&it);
        if (p == NULL) continue;
        GtkSnapshot* snap = gtk_snapshot_new();
        gdk_paintable_snapshot(p, snap, 16, 16);
        GskRenderNode* node = gtk_snapshot_free_to_node(snap);
        gchar* sum = NULL;
        if (node != NULL) {
            GBytes* bytes = gsk_render_node_serialize(node);
            sum = g_compute_checksum_for_bytes(G_CHECKSUM_SHA1, bytes);
            g_bytes_unref(bytes);
            gsk_render_node_unref(node);
        }
        g_string_append_printf(s, "paintable @%d %s\n", gtk_text_iter_get_offset(&it), sum != NULL ? sum : "-");
        g_free(sum);
    } while (gtk_text_iter_forward_char(&it));
}

static void run(guint rounds) {
    GtkCssProvider* css = gtk_css_provider_new();
    gtk_css_provider_load_from_string(css, ".size-a { font-size: 9pt; } .size-b { font-size: 13pt; } .size-c { font-size: 18pt; }");
    gtk_style_context_add_provider_for_display(gdk_display_get_default(), GTK_STYLE_PROVIDER(css),
                                               GTK_STYLE_PROVIDER_PRIORITY_APPLICATION);
    static const gchar* const sizes[] = { "size-a", "size-b", "size-c" };
    for (guint round = 0; round < rounds; round++) {
        GtkWidget* win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(win), 600, 400);
        GtkWidget* view = gtk_text_view_new();
        gtk_widget_add_css_class(view, GTK_SIDE_SOME(sizes));
        GtkWidget* sw = gtk_scrolled_window_new();
        gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(sw), view);
        gtk_window_set_child(GTK_WINDOW(win), sw);
        if (gtk_side_pick(4) > 0) gtk_window_present(GTK_WINDOW(win));
        if (gtk_side_pick(3) == 0) gtk_text_buffer_set_text(gtk_text_view_get_buffer(GTK_TEXT_VIEW(view)), "old text\n", -1);
        gtk_side_wait(win, 30);
        gint renders = 1 + gtk_side_pick(5);
        for (gint r = 0; r < renders; r++) {
            GPtrArray* lines = gtk_side_pick(8) == 0 ? NULL : random_lines();
            GString* s = g_string_new(NULL);
            describe(s, lines);
            CALL(summary_view_render)(view, lines);
            GtkTextBuffer* buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(view));
            text_dump_text(s, buffer);
            text_dump_tags(s, buffer);
            paintables(s, buffer);
            gchar* dump = widget_dump(view);
            g_string_append(s, dump);
            g_free(dump);
            gchar* label = g_strdup_printf("round %u render %d", round, r);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_free(s, TRUE);
            if (lines != NULL) g_ptr_array_unref(lines);
        }
        gtk_window_destroy(GTK_WINDOW(win));
        gtk_side_wait(NULL, 10);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "summary_view", run);
}
