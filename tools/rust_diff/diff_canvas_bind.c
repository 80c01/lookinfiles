/* Differential test of canvas_bind (tools/rust_difftest.sh
 * src/canvas/canvas_bind.c), on the frame of gtk_side.h.
 *
 * Each round: a page surface (a GtkFixed in a window) with canvas items
 * made here (CanvasItem of canvas_item.h, found by canvas_item_of()):
 * blocks (rectangles, ellipses, diamonds, some turned; text boxes and
 * pictures whose frames are larger than their boxes now and then; a pencil
 * stroke) and lines and arrows of 2 to 4 points, their ends often on or
 * near a block, some ids repeated or 0, some blocks with ids of ends.
 * Random steps: canvas_bind_attach() of a line, attach_end() of one of its
 * ends (moved first onto a block, onto the block of its other end, or
 * not), a block moved, resized or turned then follow(), release() of a
 * random set of items (NULL too), forget() of an id; a line's ids set by
 * hand (to a line, a missing block, both ends one block); NULL surface.
 * Compared after each step: every item's ids, box and points; every
 * message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "canvas/canvas_bind.h"
#include "canvas/canvas_draw.h"
#include "gtk_side.h"

void c_canvas_bind_attach(GtkWidget* surface, CanvasItem* line);
void c_canvas_bind_attach_end(GtkWidget* surface, CanvasItem* line, gboolean end);
void c_canvas_bind_follow(GtkWidget* surface);
void c_canvas_bind_release(GPtrArray* moved);
void c_canvas_bind_forget(GtkWidget* surface, gint id);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

#define BLOCKS 4
#define LINES 3
#define ITEMS (BLOCKS + LINES)

typedef struct {
    CanvasItem* it[ITEMS];
    GtkWidget* win;
    GtkWidget* fixed;
} World;

static CanvasItem* new_item(World* w, gint k) {
    CanvasItem* it = g_new0(CanvasItem, 1);
    w->it[k] = it;
    it->id = gtk_side_pick(10) == 0 ? gtk_side_pick(3) : k + 1;
    it->active_point = -1;
    it->stroke_width = 2;
    it->frame = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    it->content = gtk_drawing_area_new();
    gtk_box_append(GTK_BOX(it->frame), it->content);
    g_object_set_data(G_OBJECT(it->frame), ITEM_KEY, it);
    gtk_fixed_put(GTK_FIXED(w->fixed), it->frame, 0, 0);
    return it;
}

static void make_block(World* w, gint k) {
    CanvasItem* it = new_item(w, k);
    gint kind = gtk_side_pick(8);
    if (kind == 0) {
        it->kind = CANVAS_BLOCK_TEXT;
    } else if (kind == 1) {
        it->kind = CANVAS_BLOCK_IMAGE;
    } else {
        it->kind = CANVAS_BLOCK_SHAPE;
        static const CanvasShapeType SHAPES[] = {CANVAS_SHAPE_RECT, CANVAS_SHAPE_ROUND_RECT, CANVAS_SHAPE_ELLIPSE,
                                                 CANVAS_SHAPE_DIAMOND, CANVAS_SHAPE_FREEHAND};
        it->shape_type = SHAPES[gtk_side_pick(G_N_ELEMENTS(SHAPES))];
        if (gtk_side_pick(3) == 0) it->angle = gtk_side_pick(360) - 180;
    }
    it->x = gtk_side_pick(400);
    it->y = gtk_side_pick(350);
    it->w = 30 + gtk_side_pick(150);
    it->h = 30 + gtk_side_pick(120);
    if (it->kind != CANVAS_BLOCK_SHAPE && gtk_side_pick(2)) {
        /* Its frame larger than its box */
        gtk_widget_set_size_request(it->content, it->w + gtk_side_pick(40), it->h + gtk_side_pick(40));
    }
    /* Ids of ends on a block: meaningless, kept by release() */
    if (gtk_side_pick(3) == 0) {
        it->start_id = gtk_side_pick(ITEMS + 1);
        it->end_id = gtk_side_pick(ITEMS + 1);
    }
    canvas_item_place(it);
}

/* A point on, near or away from a block */
static void point_near(World* w, gdouble* x, gdouble* y) {
    CanvasItem* b = w->it[gtk_side_pick(BLOCKS)];
    gint k = gtk_side_pick(4);
    if (k == 3) {
        *x = gtk_side_pick(560);
        *y = gtk_side_pick(500);
    } else {
        *x = b->x + g_rand_double(gtk_side_rnd) * b->w + (k == 2 ? gtk_side_pick(31) - 15 : 0);
        *y = b->y + g_rand_double(gtk_side_rnd) * b->h + (k == 2 ? gtk_side_pick(31) - 15 : 0);
    }
}

static void make_line(World* w, gint k) {
    CanvasItem* it = new_item(w, k);
    it->kind = CANVAS_BLOCK_SHAPE;
    it->shape_type = gtk_side_pick(2) ? CANVAS_SHAPE_LINE : CANVAS_SHAPE_ARROW;
    GArray* pts = g_array_new(FALSE, FALSE, sizeof(CanvasPoint));
    gint n = 2 + gtk_side_pick(3);
    for (gint i = 0; i < n; i++) {
        CanvasPoint p;
        point_near(w, &p.x, &p.y);
        g_array_append_val(pts, p);
    }
    canvas_draw_set_points(it, pts);
    g_array_unref(pts);
}

static void state(World* w, GString* s) {
    for (gint k = 0; k < ITEMS; k++) {
        CanvasItem* it = w->it[k];
        g_string_append_printf(s, "item %d: id %d ends %d,%d box %d,%d %dx%d angle %.1f points", k, it->id,
                               it->start_id, it->end_id, it->x, it->y, it->w, it->h, it->angle);
        if (it->points != NULL) {
            for (guint i = 0; i < it->points->len; i++) {
                const CanvasPoint* p = &g_array_index(it->points, CanvasPoint, i);
                g_string_append_printf(s, " %.6f,%.6f", p->x, p->y);
            }
        }
        g_string_append_c(s, '\n');
    }
}

static void run(guint rounds) {
    for (guint round = 0; round < rounds; round++) {
        World w = {0};
        w.win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(w.win), 600, 520);
        w.fixed = gtk_fixed_new();
        gtk_window_set_child(GTK_WINDOW(w.win), w.fixed);
        for (gint k = 0; k < BLOCKS; k++) make_block(&w, k);
        for (gint k = BLOCKS; k < ITEMS; k++) make_line(&w, k);
        gtk_window_present(GTK_WINDOW(w.win));
        gtk_side_wait(w.win, 60);
        GString* s = g_string_new("build\n");
        state(&w, s);
        gchar* label = g_strdup_printf("round %u build", round);
        gtk_side_record(label, s->str);
        g_free(label);
        g_string_truncate(s, 0);
        gint steps = 5 + gtk_side_pick(16);
        for (gint i = 0; i < steps; i++) {
            CanvasItem* line = w.it[BLOCKS + gtk_side_pick(LINES)];
            gint what = gtk_side_pick(12);
            g_string_append_printf(s, "step %d: ", what);
            switch (what) {
            case 0:
            case 1:
                g_string_append_printf(s, "attach %d", line->id);
                CALL(canvas_bind_attach)(gtk_side_pick(12) == 0 ? NULL : w.fixed, line);
                break;
            case 2:
            case 3: {
                gboolean end = gtk_side_pick(2);
                GArray* pts = canvas_draw_get_points(line);
                gint other = end ? line->start_id : line->end_id;
                CanvasItem* ob = NULL;
                for (gint k = 0; k < BLOCKS; k++) {
                    if (other > 0 && w.it[k]->id == other && ob == NULL) ob = w.it[k];
                }
                if (pts != NULL && ob != NULL && gtk_side_pick(3) == 0) {
                    /* Onto the block of the other end */
                    CanvasPoint* p = &g_array_index(pts, CanvasPoint, end ? pts->len - 1 : 0);
                    p->x = ob->x + ob->w / 2.0;
                    p->y = ob->y + ob->h / 2.0;
                    canvas_draw_set_points(line, pts);
                    g_string_append_printf(s, "end moved onto the other's block, ");
                } else if (pts != NULL && gtk_side_pick(3) != 0) {
                    CanvasPoint* p = &g_array_index(pts, CanvasPoint, end ? pts->len - 1 : 0);
                    point_near(&w, &p->x, &p->y);
                    canvas_draw_set_points(line, pts);
                    g_string_append_printf(s, "end moved to %.3f,%.3f, ", p->x, p->y);
                }
                if (pts != NULL) g_array_unref(pts);
                g_string_append_printf(s, "attach end %d", end);
                CALL(canvas_bind_attach_end)(w.fixed, line, end);
                break;
            }
            case 4:
            case 5:
            case 6: {
                CanvasItem* b = w.it[gtk_side_pick(BLOCKS)];
                gint how = gtk_side_pick(3);
                if (how == 0) {
                    b->x = MAX(0, b->x + gtk_side_pick(201) - 100);
                    b->y = MAX(0, b->y + gtk_side_pick(201) - 100);
                } else if (how == 1) {
                    b->w = 20 + gtk_side_pick(200);
                    b->h = 20 + gtk_side_pick(200);
                } else {
                    b->angle = gtk_side_pick(360) - 180;
                }
                canvas_item_place(b);
                g_string_append_printf(s, "block %d changed (%d), follow", b->id, how);
                CALL(canvas_bind_follow)(gtk_side_pick(15) == 0 ? NULL : w.fixed);
                break;
            }
            case 7:
            case 8: {
                GPtrArray* moved = g_ptr_array_new();
                g_string_append(s, "release");
                for (gint k = 0; k < ITEMS; k++) {
                    if (gtk_side_pick(2)) {
                        g_ptr_array_add(moved, w.it[k]);
                        g_string_append_printf(s, " %d", k);
                    }
                }
                CALL(canvas_bind_release)(gtk_side_pick(10) == 0 ? NULL : moved);
                g_ptr_array_unref(moved);
                break;
            }
            case 9: {
                gint id = gtk_side_pick(ITEMS + 2) - 1;
                g_string_append_printf(s, "forget %d", id);
                CALL(canvas_bind_forget)(gtk_side_pick(12) == 0 ? NULL : w.fixed, id);
                break;
            }
            case 10: {
                gint a = gtk_side_pick(ITEMS + 2) - 1, b = gtk_side_pick(3) == 0 ? a : gtk_side_pick(ITEMS + 2) - 1;
                g_string_append_printf(s, "ids set %d %d, follow", a, b);
                line->start_id = a;
                line->end_id = b;
                CALL(canvas_bind_follow)(w.fixed);
                break;
            }
            default:
                g_string_append(s, "follow");
                CALL(canvas_bind_follow)(w.fixed);
                break;
            }
            gtk_side_wait(w.win, 10);
            g_string_append_c(s, '\n');
            state(&w, s);
            label = g_strdup_printf("round %u step %d", round, i);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_truncate(s, 0);
        }
        g_string_free(s, TRUE);
        gtk_window_destroy(GTK_WINDOW(w.win));
        gtk_side_wait(NULL, 20);
        for (gint k = 0; k < ITEMS; k++) {
            if (w.it[k]->points != NULL) g_array_unref(w.it[k]->points);
            g_free(w.it[k]);
        }
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "canvas_bind", run);
}
