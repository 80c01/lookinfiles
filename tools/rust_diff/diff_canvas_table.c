/* Differential test of canvas_table (tools/rust_difftest.sh
 * src/canvas/canvas_table.c), on the frame of gtk_side.h.
 *
 * Each round: a table block (1 to 5 rows and columns, cells of random
 * texts, some empty or missing, column widths at random) and its widget in
 * a window with a focusable button beside it. Random steps: can() and
 * apply() of each action (rows above / below, columns left / right,
 * deletes) with or without a cell focused, a cell typed in (its text set,
 * or text inserted), a cell focused, the button focused (no cell being
 * typed in), rebuild, a second widget made over the same block, the block
 * changed outside the widgets (the last cell focused or not, the last row
 * or column deleted, one inserted; rebuilt or not; an action applied
 * after). Compared
 * after each step: the results of can(), the widget tree (the grid's
 * entries: texts, classes, sizes, places), the block (rows, columns,
 * cells, widths), the callbacks logged with their block, the focused cell;
 * every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "canvas/canvas_table.h"
#include "gtk_side.h"

GtkWidget* c_canvas_table_widget_new(CanvasBlock* b, CanvasTableChangeNotify on_change, gpointer user_data);
void c_canvas_table_widget_rebuild(GtkWidget* table_widget);
gboolean c_canvas_table_widget_can(GtkWidget* table_widget, CanvasTableAction action);
void c_canvas_table_widget_apply(GtkWidget* table_widget, CanvasTableAction action);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GString* log_s;

static void on_change(CanvasBlock* b, gpointer data) {
    g_string_append_printf(log_s, " change(%d, %dx%d)", GPOINTER_TO_INT(data), b->table_rows, b->table_cols);
}

static const gchar* const WORDS[] = {"", "a", "Total", "été", "12.5", "two words", "x\ty"};

static void block_state(CanvasBlock* b, GString* s) {
    g_string_append_printf(s, "block %dx%d:", b->table_rows, b->table_cols);
    for (gint r = 0; r < b->table_rows; r++) {
        for (gint c = 0; c < b->table_cols; c++) {
            const gchar* t = canvas_table_get_cell(b, r, c);
            g_string_append_printf(s, " [%s]", t != NULL ? t : "(null)");
        }
    }
    g_string_append(s, " widths");
    for (gint c = 0; c < b->table_cols; c++) g_string_append_printf(s, " %d", canvas_table_get_col_width(b, c));
    g_string_append_c(s, '\n');
}

static void run(guint rounds) {
    log_s = g_string_new(NULL);
    for (guint round = 0; round < rounds; round++) {
        CanvasDoc* doc = canvas_doc_new();
        gint rows = 1 + gtk_side_pick(5), cols = 1 + gtk_side_pick(5);
        CanvasBlock* b = canvas_doc_add_table(doc, 0, 0, rows, cols);
        for (gint r = 0; r < rows; r++) {
            for (gint c = 0; c < cols; c++) {
                if (gtk_side_pick(4) != 0) canvas_table_set_cell(b, r, c, GTK_SIDE_SOME(WORDS));
            }
        }
        for (gint c = 0; c < cols; c++) {
            if (gtk_side_pick(2)) canvas_table_set_col_width(b, c, gtk_side_pick(200));
        }
        GtkWidget* win = gtk_window_new();
        GtkWidget* box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        GtkWidget* other = gtk_button_new_with_label("other");
        gtk_box_append(GTK_BOX(box), other);
        GtkWidget* t = CALL(canvas_table_widget_new)(b, on_change, GINT_TO_POINTER(1));
        gtk_box_append(GTK_BOX(box), t);
        GtkWidget* t2 = NULL;
        gtk_window_set_child(GTK_WINDOW(win), box);
        gtk_window_present(GTK_WINDOW(win));
        gtk_side_wait(win, 80);
        GString* s = g_string_new("build\n");
        gint steps = 4 + gtk_side_pick(14);
        for (gint i = -1; i < steps; i++) {
            if (i >= 0) {
                gint what = gtk_side_pick(14);
                g_string_append_printf(s, "step %d: ", what);
                GtkWidget* on = t2 != NULL && gtk_side_pick(3) == 0 ? t2 : t;
                GtkWidget* grid = gtk_widget_get_last_child(on);
                switch (what) {
                case 0:
                case 1:
                case 2:
                case 3: {
                    CanvasTableAction a = (CanvasTableAction)gtk_side_pick(6);
                    g_string_append_printf(s, "apply %d", a);
                    CALL(canvas_table_widget_apply)(on, a);
                    break;
                }
                case 4:
                case 5: {
                    gint r = gtk_side_pick(b->table_rows + 1), c = gtk_side_pick(b->table_cols + 1);
                    g_string_append_printf(s, "focus %d,%d", r, c);
                    GtkWidget* e = GTK_IS_GRID(grid) ? gtk_grid_get_child_at(GTK_GRID(grid), c, r) : NULL;
                    if (e != NULL) gtk_widget_grab_focus(e);
                    break;
                }
                case 6:
                case 7: {
                    gint r = gtk_side_pick(b->table_rows), c = gtk_side_pick(b->table_cols);
                    const gchar* w = GTK_SIDE_SOME(WORDS);
                    gboolean insert = gtk_side_pick(2);
                    g_string_append_printf(s, "type %d,%d %s [%s]", r, c, insert ? "insert" : "set", w);
                    GtkWidget* e = GTK_IS_GRID(grid) ? gtk_grid_get_child_at(GTK_GRID(grid), c, r) : NULL;
                    if (e == NULL) break;
                    if (insert) {
                        gint pos = 0;
                        gtk_editable_insert_text(GTK_EDITABLE(e), w, -1, &pos);
                    } else {
                        gtk_editable_set_text(GTK_EDITABLE(e), w);
                    }
                    break;
                }
                case 8:
                    g_string_append(s, "focus other");
                    gtk_widget_grab_focus(other);
                    break;
                case 9:
                    g_string_append(s, "rebuild");
                    CALL(canvas_table_widget_rebuild)(on);
                    if (gtk_side_pick(3) == 0) CALL(canvas_table_widget_rebuild)(other);
                    break;
                case 11:
                case 12:
                case 13: {
                    /* The block changed outside the widgets: its last
                     * row or column deleted (the current cell may be
                     * past the end now), or one added */
                    gint k = gtk_side_pick(4);
                    g_string_append_printf(s, "block change %d", k);
                    if (gtk_side_pick(2)) {
                        /* Typing in the last cell first */
                        GtkWidget* e = GTK_IS_GRID(grid) ?
                                       gtk_grid_get_child_at(GTK_GRID(grid), b->table_cols - 1, b->table_rows - 1) :
                                       NULL;
                        g_string_append(s, " (last cell focused)");
                        if (e != NULL) gtk_widget_grab_focus(e);
                        gtk_side_wait(win, 20);
                    }
                    if (k == 0 && b->table_rows > 1) canvas_table_delete_row(b, b->table_rows - 1);
                    if (k == 1 && b->table_cols > 1) canvas_table_delete_col(b, b->table_cols - 1);
                    if (k == 2) canvas_table_insert_row(b, gtk_side_pick(b->table_rows + 1));
                    if (k == 3) canvas_table_insert_col(b, gtk_side_pick(b->table_cols + 1));
                    if (gtk_side_pick(2)) CALL(canvas_table_widget_rebuild)(on);
                    if (gtk_side_pick(4) != 0) {
                        CanvasTableAction a = (CanvasTableAction)gtk_side_pick(6);
                        g_string_append_printf(s, ", apply %d", a);
                        CALL(canvas_table_widget_apply)(on, a);
                    }
                    break;
                }
                case 10:
                    if (t2 == NULL) {
                        g_string_append(s, "second widget");
                        t2 = CALL(canvas_table_widget_new)(b, on_change, GINT_TO_POINTER(2));
                        gtk_box_append(GTK_BOX(box), t2);
                        break;
                    }
                    /* fall through */
                default:
                    g_string_append(s, "nothing");
                    break;
                }
                gtk_side_wait(win, 20);
            }
            g_string_append_c(s, '\n');
            g_string_append(s, "can");
            for (gint a = 0; a < 6; a++) g_string_append_printf(s, " %d", CALL(canvas_table_widget_can)(t, a));
            g_string_append_printf(s, " label %d\n", CALL(canvas_table_widget_can)(other, 0));
            block_state(b, s);
            gchar* dump = widget_dump(t);
            g_string_append(s, dump);
            g_free(dump);
            if (t2 != NULL) {
                dump = widget_dump(t2);
                g_string_append(s, dump);
                g_free(dump);
            }
            GtkWidget* f = gtk_root_get_focus(GTK_ROOT(win));
            gint fr = -1, fc = -1, ft = 0;
            for (gint k = 0; k < 2; k++) {
                GtkWidget* on = k == 0 ? t : t2;
                if (on == NULL || f == NULL) continue;
                GtkWidget* grid = gtk_widget_get_last_child(on);
                for (GtkWidget* e = gtk_widget_get_first_child(grid); e != NULL; e = gtk_widget_get_next_sibling(e)) {
                    if (f == e || gtk_widget_is_ancestor(f, e)) {
                        gtk_grid_query_child(GTK_GRID(grid), e, &fc, &fr, NULL, NULL);
                        ft = k + 1;
                    }
                }
            }
            g_string_append_printf(s, "focus table %d cell %d,%d other %d\nlog%s\n", ft, fr, fc, f == other, log_s->str);
            g_string_truncate(log_s, 0);
            gchar* label = i < 0 ? g_strdup_printf("round %u build", round) : g_strdup_printf("round %u step %d", round, i);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_truncate(s, 0);
        }
        g_string_free(s, TRUE);
        gtk_window_destroy(GTK_WINDOW(win));
        gtk_side_wait(NULL, 20);
        canvas_doc_free(doc);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "canvas_table", run);
}
