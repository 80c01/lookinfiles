/* Differential test of git_diff_text (tools/rust_difftest.sh
 * src/git/git_diff_text.c), on the frame of gtk_side.h.
 *
 * Each round: a text view in a window, its buffer reused or new. Random
 * steps: a patch shown, made of random lines (commit headers, a message
 * and a diffstat with + and - lines before the first "diff --git", file
 * headers, hunks, added, removed and context lines, wide characters, empty
 * lines, no last line break), NULL or ""; a text cut at random line counts
 * (0, 1, past its end, a text without line break, ending with one or not,
 * NULL). Compared after each step: the buffer's text in runs of the same
 * tags, each tag's colours and weight, the text view drawn (in a scrolled
 * window: its top); the cut texts;
 * every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "git/git_diff_text.h"
#include "gtk_side.h"

gchar* c_git_diff_text_cut(gchar* text, guint max_lines);
void c_git_diff_text_show(GtkTextBuffer* buffer, const gchar* raw);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static const gchar* const LINES[] = {
    "commit 0123456789abcdef", "Author: Ann <a@b.c>", "Date:   Mon Nov 2 10:00 2026", "Date: x", "Date:x", "Dates", "",
    "    Fix the thing", "+in the message", "-also in the message", " file.c | 3 ++-", "diff --git a/f b/f",
    "diff --git", "index 123..456 100644", "--- a/f", "+++ b/f", "@@ -1,3 +1,4 @@ main", "@@", "+added line",
    "-removed line", " context", "+", "-", "+++", "---x", "commit", "Author:", "日本語 ünïcødé", "+日本",
    "\tTab", "@ not a hunk", "index", "-- ", "++ x", "\\ No newline at end of file", "Binary files differ",
};

static gchar* random_patch(void) {
    GString* s = g_string_new(NULL);
    gint n = gtk_side_pick(4) == 0 ? gtk_side_pick(200) : gtk_side_pick(20);
    for (gint i = 0; i < n; i++) {
        g_string_append(s, GTK_SIDE_SOME(LINES));
        if (i + 1 < n || gtk_side_pick(2) == 0) g_string_append_c(s, '\n');
    }
    return g_string_free(s, FALSE);
}

static void dump_tag(GtkTextTag* tag, gpointer data) {
    GString* s = data;
    gchar* name = NULL;
    GdkRGBA* fg = NULL;
    GdkRGBA* pbg = NULL;
    gint weight = 0;
    gboolean fg_set = FALSE, pbg_set = FALSE, weight_set = FALSE;
    g_object_get(tag, "name", &name, "foreground-rgba", &fg, "paragraph-background-rgba", &pbg, "weight", &weight,
                 "foreground-set", &fg_set, "paragraph-background-set", &pbg_set, "weight-set", &weight_set, NULL);
    gchar* f = fg != NULL ? gdk_rgba_to_string(fg) : g_strdup("-");
    gchar* b = pbg != NULL ? gdk_rgba_to_string(pbg) : g_strdup("-");
    g_string_append_printf(s, "tag %s fg %d %s pbg %d %s weight %d %d prio %d\n", name, fg_set, f, pbg_set, b,
                           weight_set, weight, gtk_text_tag_get_priority(tag));
    g_free(f);
    g_free(b);
    if (fg != NULL) gdk_rgba_free(fg);
    if (pbg != NULL) gdk_rgba_free(pbg);
    g_free(name);
}

/* The text in runs of the same tags, then the tags */
static void dump_buffer(GString* s, GtkTextBuffer* buf) {
    GtkTextIter it;
    gtk_text_buffer_get_start_iter(buf, &it);
    g_string_append_printf(s, "buffer %d chars %d lines:", gtk_text_buffer_get_char_count(buf),
                           gtk_text_buffer_get_line_count(buf));
    while (!gtk_text_iter_is_end(&it)) {
        GtkTextIter next = it;
        if (!gtk_text_iter_forward_to_tag_toggle(&next, NULL)) gtk_text_buffer_get_end_iter(buf, &next);
        GSList* tags = gtk_text_iter_get_tags(&it);
        g_string_append(s, " [");
        for (GSList* l = tags; l != NULL; l = l->next) {
            gchar* name = NULL;
            g_object_get(l->data, "name", &name, NULL);
            g_string_append_printf(s, "%s,", name);
            g_free(name);
        }
        g_slist_free(tags);
        gchar* text = gtk_text_iter_get_text(&it, &next);
        g_string_append_printf(s, "] %s", text);
        g_free(text);
        it = next;
    }
    g_string_append_c(s, '\n');
    gtk_text_tag_table_foreach(gtk_text_buffer_get_tag_table(buf), dump_tag, s);
}

static void run(guint rounds) {
    for (guint round = 0; round < rounds; round++) {
        GtkWidget* win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(win), 400, 300);
        GtkWidget* view = gtk_text_view_new();
        gtk_text_view_set_editable(GTK_TEXT_VIEW(view), FALSE); /* as its callers: no blinking cursor */
        gtk_text_view_set_cursor_visible(GTK_TEXT_VIEW(view), FALSE);
        GtkWidget* scroll = gtk_scrolled_window_new();
        gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), view);
        gtk_window_set_child(GTK_WINDOW(win), scroll);
        gtk_window_present(GTK_WINDOW(win));
        gtk_side_wait(win, 60);
        GString* s = g_string_new(NULL);
        gint steps = 4 + gtk_side_pick(10);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(8);
            g_string_append_printf(s, "step %d: ", what);
            switch (what) {
            case 0:
            case 1:
            case 2:
            case 3: {
                gchar* patch = gtk_side_pick(8) == 0 ? (gtk_side_pick(2) ? NULL : g_strdup("")) : random_patch();
                g_string_append_printf(s, "show %s\n", patch != NULL ? "text" : "NULL");
                CALL(git_diff_text_show)(gtk_text_view_get_buffer(GTK_TEXT_VIEW(view)), patch);
                g_free(patch);
                break;
            }
            case 4: {
                g_string_append(s, "new buffer\n");
                GtkTextBuffer* buf = gtk_text_buffer_new(NULL);
                gtk_text_view_set_buffer(GTK_TEXT_VIEW(view), buf);
                g_object_unref(buf);
                break;
            }
            default: {
                gchar* text = gtk_side_pick(10) == 0 ? NULL : random_patch();
                guint max = gtk_side_pick(5) == 0 ? (guint)gtk_side_pick(3) : (guint)gtk_side_pick(40);
                if (gtk_side_pick(10) == 0) max = G_MAXUINT;
                gchar* in = g_strdup(text);
                gchar* cut = CALL(git_diff_text_cut)(text, max);
                g_string_append_printf(s, "cut %u of [%s]: same %d [%s]\n", max, in != NULL ? in : "(null)",
                                       cut != NULL && in != NULL && strcmp(cut, in) == 0, cut != NULL ? cut : "(null)");
                g_free(cut);
                g_free(in);
                break;
            }
            }
            dump_buffer(s, gtk_text_view_get_buffer(GTK_TEXT_VIEW(view)));
            gtk_side_wait(win, 80); /* the lines laid out */
            gchar* r = widget_dump_render(scroll);
            g_string_append_printf(s, "%s\n", r);
            g_free(r);
            gchar* label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_truncate(s, 0);
        }
        g_string_free(s, TRUE);
        gtk_window_destroy(GTK_WINDOW(win));
        gtk_side_wait(NULL, 30);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "git_diff_text", run);
}
