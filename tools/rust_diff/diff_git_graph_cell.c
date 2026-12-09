/* Differential test of git_graph_cell (tools/rust_difftest.sh
 * src/git/git_graph_cell.c), on the frame of gtk_side.h.
 *
 * Each round: a few cells in a window of random size (each cell its own
 * size, tall or flat). Random steps: a row set on a cell, either the next
 * row of a random history laid out by git_graph (merges, branch tips,
 * roots) or a row made by hand (columns and colours past the cut, many
 * lines, a single dot); NULL set; the window resized; the column width
 * asked for random lane counts (0, past the maximum, huge). Compared after
 * each step: the widget tree and what each cell draws (widget_dump_render),
 * the widths; every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "git/git_graph_cell.h"
#include "gtk_side.h"

GtkWidget* c_git_graph_cell_new(void);
void c_git_graph_cell_set_row(GtkWidget* cell, const GitGraphRow* row);
gint c_git_graph_cell_column_width(guint lanes);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)
#define CELLS 4

typedef struct {
    GtkWidget* win;
    GtkWidget* cells[CELLS];
    GitGraph* graph;
    guint next;       /* commits added to graph */
    GPtrArray* open;  /* hashes waiting to be added (the parents named) */
} World;

/* The next commit of a random history: one waiting, or a new tip */
static GitGraphRow* next_row(World* w) {
    gchar* hash;
    if (w->open->len > 0 && gtk_side_pick(4) != 0) {
        guint i = (guint)gtk_side_pick((gint)w->open->len);
        hash = g_ptr_array_steal_index(w->open, i);
    } else {
        hash = g_strdup_printf("%040u", w->next + 1000000u);
    }
    w->next++;
    gint n = gtk_side_pick(10) == 0 ? 0 : gtk_side_pick(5) == 0 ? 2 + gtk_side_pick(2) : 1;
    const gchar* parents[5] = {NULL};
    gchar* made[4] = {NULL};
    for (gint i = 0; i < n; i++) {
        if (w->open->len > 0 && gtk_side_pick(3) == 0) {
            parents[i] = g_ptr_array_index(w->open, gtk_side_pick((gint)w->open->len));
        } else {
            made[i] = g_strdup_printf("%040u", 5000000u + w->next * 10u + (guint)i);
            g_ptr_array_add(w->open, g_strdup(made[i]));
            parents[i] = made[i];
        }
    }
    GitGraphRow* row = git_graph_add(w->graph, hash, parents);
    for (gint i = 0; i < n; i++) g_free(made[i]);
    g_free(hash);
    return row;
}

/* A row made by hand: anything the structure holds */
static GitGraphRow* hand_row(void) {
    guint n = (guint)gtk_side_pick(gtk_side_pick(4) == 0 ? 40 : 6);
    GitGraphRow* row = g_malloc0(sizeof(GitGraphRow) + n * sizeof(GitGraphLine));
    gint span = gtk_side_pick(3) == 0 ? 20 : 5;
    row->node = (guint)gtk_side_pick(span);
    row->node_color = (guint)gtk_side_pick(30);
    row->n_lines = n;
    for (guint i = 0; i < n; i++) {
        row->lines[i].from = (guint16)gtk_side_pick(span);
        row->lines[i].to = gtk_side_pick(3) == 0 ? row->lines[i].from : (guint16)gtk_side_pick(span);
        row->lines[i].color = (guint16)gtk_side_pick(gtk_side_pick(5) == 0 ? 65535 : 12);
        row->lines[i].bottom = gtk_side_pick(2);
        row->width = MAX(row->width, (guint)MAX(row->lines[i].from, row->lines[i].to) + 1);
    }
    return row;
}

static void record(World* w, const gchar* label, GString* s) {
    for (gint i = 0; i < CELLS; i++) {
        gchar* d = widget_dump(w->cells[i]);
        gchar* r = widget_dump_render(w->cells[i]);
        g_string_append_printf(s, "cell %d: %s%s\n", i, d, r);
        g_free(r);
        g_free(d);
    }
    gtk_side_record(label, s->str);
    g_string_truncate(s, 0);
}

static void run(guint rounds) {
    for (guint round = 0; round < rounds; round++) {
        World w = {0};
        w.graph = git_graph_new();
        w.open = g_ptr_array_new_with_free_func(g_free);
        w.win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(w.win), 100 + gtk_side_pick(400), 100 + gtk_side_pick(200));
        GtkWidget* box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        for (gint i = 0; i < CELLS; i++) {
            w.cells[i] = CALL(git_graph_cell_new)();
            gtk_widget_set_size_request(w.cells[i], 20 + gtk_side_pick(300), 8 + gtk_side_pick(40));
            gtk_box_append(GTK_BOX(box), w.cells[i]);
        }
        gtk_window_set_child(GTK_WINDOW(w.win), box);
        gtk_window_present(GTK_WINDOW(w.win));
        gtk_side_wait(w.win, 100);
        GString* s = g_string_new("build\n");
        gchar* label = g_strdup_printf("round %u build", round);
        record(&w, label, s);
        g_free(label);
        gint steps = 4 + gtk_side_pick(10);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(8);
            gint k = gtk_side_pick(CELLS);
            g_string_append_printf(s, "step %d on %d: ", what, k);
            switch (what) {
            case 0:
            case 1:
            case 2: {
                GitGraphRow* row = next_row(&w);
                g_string_append_printf(s, "graph row node %u lines %u", row->node, row->n_lines);
                CALL(git_graph_cell_set_row)(w.cells[k], row);
                g_free(row); /* copied */
                break;
            }
            case 3:
            case 4: {
                GitGraphRow* row = hand_row();
                g_string_append_printf(s, "hand row node %u lines %u", row->node, row->n_lines);
                CALL(git_graph_cell_set_row)(w.cells[k], row);
                g_free(row);
                break;
            }
            case 5:
                g_string_append(s, "NULL");
                CALL(git_graph_cell_set_row)(w.cells[k], NULL);
                break;
            case 6: {
                gint ww = 80 + gtk_side_pick(500), hh = 60 + gtk_side_pick(300);
                g_string_append_printf(s, "resize %dx%d", ww, hh);
                gtk_window_set_default_size(GTK_WINDOW(w.win), ww, hh);
                break;
            }
            default: {
                static const guint LANES[] = {0, 1, 2, 5, 11, 12, 13, 40, G_MAXUINT};
                for (gsize j = 0; j < G_N_ELEMENTS(LANES); j++) {
                    g_string_append_printf(s, " width(%u) %d", LANES[j], CALL(git_graph_cell_column_width)(LANES[j]));
                }
                guint r = (guint)gtk_side_pick(100000);
                g_string_append_printf(s, " width(%u) %d", r, CALL(git_graph_cell_column_width)(r));
                break;
            }
            }
            gtk_side_wait(w.win, 30);
            g_string_append_c(s, '\n');
            label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            record(&w, label, s);
            g_free(label);
        }
        g_string_free(s, TRUE);
        gtk_window_destroy(GTK_WINDOW(w.win));
        git_graph_free(w.graph);
        g_ptr_array_unref(w.open);
        gtk_side_wait(NULL, 30);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "git_graph_cell", run);
}
