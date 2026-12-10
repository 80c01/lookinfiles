/* Differential test of canvas_table_bar (tools/rust_difftest.sh
 * src/canvas/canvas_table_bar.c), on the frame of gtk_side.h and the page
 * of canvas_bar_side.h.
 *
 * Each round: a table bar (the callback logging or none) floating over the
 * page with its blocks and its two obstacles, and a few table widgets
 * (canvas_table, of 1 to 3 rows and columns, out of the page). Random
 * steps: the bar shown for a block with a table, without one (NULL), for
 * no block, hidden; the steps of the page (blocks moved, resized or
 * removed, the page scrolled, the window resized, the obstacles shown,
 * hidden, moved); a table's last row or column deleted or one added (its
 * widget rebuilt), then the bar shown again or not; a button clicked;
 * calls on NULL; the bar freed and made again. Compared after each step:
 * the bar's widget tree (where it floats, visibility, sensitive delete
 * buttons, tooltips), the blocks' boxes, the actions called back; every
 * message logged (but GTK's debug message of each icon drawn).
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "canvas/canvas_table_bar.h"
#include "gtk_side.h"
#include "canvas_bar_side.h"

CanvasTableBar* c_canvas_table_bar_new(CanvasTableBarAction on_action, gpointer user_data);
void c_canvas_table_bar_free(CanvasTableBar* bar);
GtkWidget* c_canvas_table_bar_get_widget(CanvasTableBar* bar);
void c_canvas_table_bar_show_for(CanvasTableBar* bar, GtkWidget* target, GtkWidget* table);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

#define TABLES 3

static GString* calls;

static void on_action(CanvasTableAction action, gpointer d) {
    g_string_append_printf(calls, " action(%d, %d)", action, GPOINTER_TO_INT(d));
}

static CanvasTableBar* make(gint n) {
    return CALL(canvas_table_bar_new)(gtk_side_pick(6) ? on_action : NULL, GINT_TO_POINTER(n));
}

/* GTK's debug message of each icon drawn: as many as frames */
static void drop_frame_messages(void) {
    static const gchar NOISE[] = "[log 128 snapshot symbolic icon using mask]";
    gchar* at;
    while ((at = strstr(gtk_side_log->str, NOISE)) != NULL) {
        g_string_erase(gtk_side_log, at - gtk_side_log->str, sizeof NOISE - 1);
    }
}

static void run(guint rounds) {
    calls = g_string_new(NULL);
    gint made = 0;
    for (guint round = 0; round < rounds; round++) {
        CanvasDoc* doc = canvas_doc_new();
        CanvasBlock* blocks[TABLES];
        GtkWidget* tables[TABLES];
        for (gint i = 0; i < TABLES; i++) {
            blocks[i] = canvas_doc_add_table(doc, 0, 0, 1 + gtk_side_pick(3), 1 + gtk_side_pick(3));
            tables[i] = g_object_ref_sink(canvas_table_widget_new(blocks[i], NULL, NULL));
        }
        BarPage p = {0};
        CanvasTableBar* bar = make(++made);
        GtkWidget* w = CALL(canvas_table_bar_get_widget)(bar);
        bar_page_build(&p, w);
        GString* s = g_string_new("build\n");
        bar_page_state(&p, s);
        drop_frame_messages();
        gchar* label = g_strdup_printf("round %u build", round);
        gtk_side_record(label, s->str);
        g_free(label);
        g_string_truncate(s, 0);
        gint steps = 4 + gtk_side_pick(14);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(16);
            g_string_append_printf(s, "step %d: ", what);
            if (!bar_page_step(&p, what, s)) {
                switch (what) {
                case 8:
                case 9: {
                    GtkWidget* b = bar_page_block(&p);
                    gint t = gtk_side_pick(TABLES + 1);
                    g_string_append_printf(s, "show for %s, table %d", b != NULL ? "a block" : "NULL", t);
                    CALL(canvas_table_bar_show_for)(bar, b, t < TABLES ? tables[t] : NULL);
                    break;
                }
                case 10:
                    g_string_append(s, "hide");
                    CALL(canvas_table_bar_show_for)(bar, NULL, gtk_side_pick(2) ? tables[0] : NULL);
                    break;
                case 11: {
                    gint t = gtk_side_pick(TABLES);
                    static const CanvasTableAction ACTIONS[] = {CANVAS_TABLE_ROW_DELETE, CANVAS_TABLE_COL_DELETE,
                                                                CANVAS_TABLE_ROW_BELOW, CANVAS_TABLE_COL_RIGHT};
                    CanvasTableAction a = ACTIONS[gtk_side_pick(4)];
                    gboolean ok = canvas_table_widget_can(tables[t], a);
                    g_string_append_printf(s, "table %d action %d (%d)", t, a, ok);
                    if (ok) canvas_table_widget_apply(tables[t], a);
                    if (gtk_side_pick(2)) {
                        g_string_append(s, ", shown again");
                        CALL(canvas_table_bar_show_for)(bar, bar_page_block(&p), tables[t]);
                    }
                    break;
                }
                case 12:
                case 13: {
                    gint n = 0;
                    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) n++;
                    gint k = gtk_side_pick(n);
                    GtkWidget* c = gtk_widget_get_first_child(w);
                    while (k-- > 0) c = gtk_widget_get_next_sibling(c);
                    g_string_append(s, "click");
                    if (GTK_IS_BUTTON(c)) g_signal_emit_by_name(c, "clicked");
                    break;
                }
                case 14:
                    g_string_append(s, "NULL calls");
                    CALL(canvas_table_bar_show_for)(NULL, bar_page_block(&p), tables[0]);
                    g_string_append_printf(s, " widget %d", CALL(canvas_table_bar_get_widget)(NULL) == NULL);
                    CALL(canvas_table_bar_free)(NULL);
                    break;
                default:
                    g_string_append(s, "free, new");
                    CALL(canvas_table_bar_show_for)(bar, NULL, NULL);
                    g_object_ref(w);
                    gtk_overlay_remove_overlay(GTK_OVERLAY(p.overlay), w);
                    CALL(canvas_table_bar_free)(bar);
                    g_object_unref(w);
                    bar = make(++made);
                    w = CALL(canvas_table_bar_get_widget)(bar);
                    p.bar = w;
                    gtk_overlay_add_overlay(GTK_OVERLAY(p.overlay), w);
                    break;
                }
            }
            gtk_side_wait(p.win, 40);
            g_string_append_c(s, '\n');
            bar_page_state(&p, s);
            g_string_append_printf(s, "calls%s\n", calls->str);
            g_string_truncate(calls, 0);
            drop_frame_messages();
            label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_truncate(s, 0);
        }
        g_string_free(s, TRUE);
        CALL(canvas_table_bar_show_for)(bar, NULL, NULL);
        bar_page_destroy(&p);
        CALL(canvas_table_bar_free)(bar);
        for (gint i = 0; i < TABLES; i++) g_object_unref(tables[i]);
        canvas_doc_free(doc);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "canvas_table_bar", run);
}
