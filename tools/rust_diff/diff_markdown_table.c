/* Differential test of markdown_table (tools/rust_difftest.sh
 * src/markup/markdown_table.c), on the frame of gtk_side.h.
 *
 * Each round: 20 random table rows split (pipes, escaped pipes, spaces,
 * borders or not); a random table appended as text to an MdOut (cells of
 * inline Markdown: code, bold, italic, strike, links, escapes, entities,
 * UTF-8; ragged rows); then a window with a text view (links attached or
 * not, margins) where 1 to 3 random tables are anchored as grids at random
 * places. Random steps: the window resized, the view's margins changed,
 * the wheel over a table (vertical, horizontal, with the text scrollable or
 * not), a cell's link activated, a wait. Compared: the cells of each row,
 * the MdOut (text, spans) and the cells left in its rows, the text view's
 * widget tree after each step (each grid's labels with their markup,
 * alignment, width-chars and classes, the frames' size requests after their
 * fit), the outer scroll position, the links followed; every message
 * logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "markup/markdown_table.h"
#include "markup/markdown_link.h"
#include "gtk_side.h"
#include "text_dump.h"

GPtrArray* c_markdown_table_split_row(const gchar* row);
void c_markdown_table_insert_grid(GtkTextBuffer* buffer, GtkTextView* view, GtkTextIter* iter, GPtrArray* rows,
                                  GPtrArray* aligns, guint cols);
void c_markdown_table_append_text(MdOut* out, GPtrArray* rows, guint cols);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static const gchar* const CELLS[] = {
    "plain", "`code`", "**bold**", "__b__", "*it*", "_u_", "~~s~~", "[link](http://x.org)", "[a](b", "\\*esc",
    "a & b < c > d", "ünïcødé", "**[x](y.md)**", "`", "*", "x_y_z", "[]()", "", "a long cell with many words in it to wrap",
    "~x~", "**", "***bi***", "[t](u) and [v](w)", "\\\\", "日本語", "tab\there", "\"q\" 'a'", "x\\|y", "<b>html</b>",
    "`a*b*`", "*a `b` c*", "[**l**](#h)", "**unclosed", "_a_b_", "🙂",
};
static const gchar* const ALIGNS[] = {"---", ":--", "--:", ":-:", "", ":", "-", "::"};

static GString* followed;

static void on_link(GtkTextView* view, const gchar* url, gpointer data) {
    (void)view;
    (void)data;
    g_string_append_printf(followed, "[%s]", url);
}

static gchar* random_row_text(void) {
    GString* r = g_string_new(NULL);
    gint lead = gtk_side_pick(3);
    for (gint i = 0; i < lead; i++) g_string_append_c(r, ' ');
    if (gtk_side_pick(4) > 0) g_string_append_c(r, '|');
    gint n = gtk_side_pick(5);
    for (gint i = 0; i < n; i++) {
        if (gtk_side_pick(3) == 0) g_string_append_c(r, ' ');
        g_string_append(r, GTK_SIDE_SOME(CELLS));
        if (gtk_side_pick(3) == 0) g_string_append_c(r, ' ');
        if (i + 1 < n || gtk_side_pick(2) == 0) g_string_append_c(r, '|');
    }
    gint trail = gtk_side_pick(3);
    for (gint i = 0; i < trail; i++) g_string_append_c(r, ' ');
    return g_string_free(r, FALSE);
}

static GPtrArray* random_rows(guint* cols) {
    GPtrArray* rows = g_ptr_array_new_with_free_func((GDestroyNotify)g_ptr_array_unref);
    gint nr = 1 + gtk_side_pick(5);
    *cols = 0;
    for (gint r = 0; r < nr; r++) {
        GPtrArray* cells = g_ptr_array_new_with_free_func(g_free);
        gint nc = gtk_side_pick(5);
        for (gint c = 0; c < nc; c++) g_ptr_array_add(cells, g_strdup(GTK_SIDE_SOME(CELLS)));
        *cols = MAX(*cols, (guint)nc);
        g_ptr_array_add(rows, cells);
    }
    if (gtk_side_pick(6) == 0) *cols = gtk_side_pick(6);
    return rows;
}

static GPtrArray* random_aligns(void) {
    GPtrArray* a = g_ptr_array_new_with_free_func(g_free);
    gint n = gtk_side_pick(6);
    for (gint i = 0; i < n; i++) g_ptr_array_add(a, g_strdup(GTK_SIDE_SOME(ALIGNS)));
    return a;
}

static void dump_rows(GString* s, GPtrArray* rows) {
    for (guint r = 0; r < rows->len; r++) {
        GPtrArray* cells = g_ptr_array_index(rows, r);
        g_string_append(s, " (");
        for (guint c = 0; c < cells->len; c++) g_string_append_printf(s, "%s|", (gchar*)g_ptr_array_index(cells, c));
        g_string_append(s, ")");
    }
    g_string_append_c(s, '\n');
}

typedef struct {
    GtkWidget* win;
    GtkWidget* sw;
    GtkTextView* view;
} World;

static gchar* world_state(gpointer data) {
    World* w = data;
    GString* s = g_string_new(NULL);
    gchar* d = widget_dump(GTK_WIDGET(w->view));
    g_string_append(s, d);
    g_free(d);
    GtkAdjustment* v = gtk_scrolled_window_get_vadjustment(GTK_SCROLLED_WINDOW(w->sw));
    g_string_append_printf(s, "vscroll %.1f of %.1f page %.1f\nfollowed %s\n", gtk_adjustment_get_value(v),
                           gtk_adjustment_get_upper(v), gtk_adjustment_get_page_size(v), followed->str);
    return g_string_free(s, FALSE);
}

static void run(guint rounds) {
    followed = g_string_new(NULL);
    for (guint round = 0; round < rounds; round++) {
        GString* s = g_string_new(NULL);
        /* Rows split */
        for (gint i = 0; i < 20; i++) {
            gchar* row = random_row_text();
            GPtrArray* cells = CALL(markdown_table_split_row)(row);
            g_string_append_printf(s, "split [%s]:", row);
            for (guint c = 0; c < cells->len; c++) g_string_append_printf(s, " {%s}", (gchar*)g_ptr_array_index(cells, c));
            g_string_append_c(s, '\n');
            g_ptr_array_unref(cells);
            g_free(row);
        }
        /* A text table */
        guint cols = 0;
        GPtrArray* rows = random_rows(&cols);
        MdOut* md = md_out_new();
        if (gtk_side_pick(2) == 0) md_out_append(md, "before\n", -1);
        CALL(markdown_table_append_text)(md, rows, cols);
        g_string_append_printf(s, "text table cols %u\n", cols);
        text_dump_md_out(s, md);
        dump_rows(s, rows);
        md_out_free(md);
        g_ptr_array_unref(rows);
        gchar* label = g_strdup_printf("round %u text", round);
        gtk_side_record(label, s->str);
        g_free(label);
        g_string_truncate(s, 0);

        /* Grids in a view */
        World w = {0};
        g_string_truncate(followed, 0);
        w.win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(w.win), 300 + gtk_side_pick(400), 250 + gtk_side_pick(200));
        w.sw = gtk_scrolled_window_new();
        gtk_scrolled_window_set_policy(GTK_SCROLLED_WINDOW(w.sw), GTK_POLICY_AUTOMATIC, GTK_POLICY_AUTOMATIC);
        w.view = GTK_TEXT_VIEW(gtk_text_view_new());
        gtk_text_view_set_wrap_mode(w.view, GTK_WRAP_WORD_CHAR);
        gtk_text_view_set_editable(w.view, FALSE);
        gtk_text_view_set_left_margin(w.view, gtk_side_pick(30));
        gtk_text_view_set_right_margin(w.view, gtk_side_pick(30));
        gboolean links = gtk_side_pick(2) == 0;
        if (links) markdown_link_attach(w.view, on_link, NULL);
        GtkTextBuffer* buf = gtk_text_view_get_buffer(w.view);
        GString* text = g_string_new(NULL);
        gint lines = 2 + gtk_side_pick(30);
        for (gint i = 0; i < lines; i++) g_string_append(text, i % 3 == 0 ? "a line of text\n" : "more words here and there\n");
        gtk_text_buffer_set_text(buf, text->str, -1);
        g_string_free(text, TRUE);
        gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(w.sw), GTK_WIDGET(w.view));
        gtk_window_set_child(GTK_WINDOW(w.win), w.sw);
        gtk_window_present(GTK_WINDOW(w.win));
        gtk_side_wait(w.win, 50);
        gint n = 1 + gtk_side_pick(3);
        for (gint t = 0; t < n; t++) {
            rows = random_rows(&cols);
            GPtrArray* aligns = random_aligns();
            GtkTextIter it;
            gtk_text_buffer_get_iter_at_line(buf, &it, gtk_side_pick(gtk_text_buffer_get_line_count(buf)));
            g_string_append_printf(s, "grid at %d cols %u\n", gtk_text_iter_get_offset(&it), cols);
            CALL(markdown_table_insert_grid)(buf, w.view, &it, rows, aligns, cols);
            g_ptr_array_unref(rows);
            g_ptr_array_unref(aligns);
        }
        gtk_side_set_state(world_state, &w);
        gtk_side_settle(w.win);
        gchar* st = world_state(&w);
        g_string_append(s, st);
        g_free(st);
        label = g_strdup_printf("round %u grids", round);
        gtk_side_record(label, s->str);
        g_free(label);
        g_string_truncate(s, 0);

        gint steps = 2 + gtk_side_pick(6);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(6);
            g_string_append_printf(s, "step %d: ", what);
            GtkWidget* frame = widget_dump_nth(GTK_WIDGET(w.view), GTK_TYPE_SCROLLED_WINDOW,
                                               gtk_side_pick(MAX(widget_dump_count(GTK_WIDGET(w.view), GTK_TYPE_SCROLLED_WINDOW), 1)));
            switch (what) {
            case 0: { /* resized */
                gint ww = 200 + gtk_side_pick(600), hh = 200 + gtk_side_pick(300);
                g_string_append_printf(s, "resize %dx%d", ww, hh);
                gtk_widget_set_size_request(w.sw, ww, hh);
                break;
            }
            case 1: /* margins */
                g_string_append(s, "margins");
                gtk_text_view_set_left_margin(w.view, gtk_side_pick(60));
                gtk_text_view_set_right_margin(w.view, gtk_side_pick(60));
                break;
            case 2:
            case 3: { /* the wheel over a table */
                GtkEventController* wheel = NULL;
                if (frame != NULL) {
                    GListModel* list = gtk_widget_observe_controllers(frame);
                    for (guint k = 0; k < g_list_model_get_n_items(list) && wheel == NULL; k++) {
                        GtkEventController* c = g_list_model_get_item(list, k);
                        if (GTK_IS_EVENT_CONTROLLER_SCROLL(c) && gtk_event_controller_get_propagation_phase(c) == GTK_PHASE_CAPTURE)
                            wheel = c;
                        g_object_unref(c);
                    }
                    g_object_unref(list);
                }
                gdouble dy = (gtk_side_pick(5) - 2) * 1.0;
                gboolean handled = FALSE;
                if (wheel != NULL) g_signal_emit_by_name(wheel, "scroll", 0.0, dy, &handled);
                g_string_append_printf(s, "wheel %.0f handled %d", dy, handled);
                break;
            }
            case 4: { /* a link of a cell */
                GtkWidget* l = NULL;
                if (frame != NULL) {
                    gint nl = widget_dump_count(frame, GTK_TYPE_LABEL);
                    if (nl > 0) l = widget_dump_nth(frame, GTK_TYPE_LABEL, gtk_side_pick(nl));
                }
                gboolean handled = FALSE;
                if (l != NULL && links) g_signal_emit_by_name(l, "activate-link", "cell-url", &handled);
                g_string_append_printf(s, "activate-link %d", handled);
                break;
            }
            default:
                g_string_append(s, "wait");
                gtk_side_wait(w.win, 40);
                break;
            }
            gtk_side_settle(w.win);
            g_string_append_c(s, '\n');
            st = world_state(&w);
            g_string_append(s, st);
            g_free(st);
            label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_truncate(s, 0);
        }
        g_string_free(s, TRUE);
        gtk_side_set_state(NULL, NULL);
        gtk_window_destroy(GTK_WINDOW(w.win));
        gtk_side_wait(NULL, 20);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "markdown_table", run);
}
