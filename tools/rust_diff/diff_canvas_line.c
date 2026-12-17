/* Differential test of canvas_line (tools/rust_difftest.sh
 * src/canvas/canvas_line.c), on the frame of gtk_side.h.
 *
 * Each round: a page surface (a GtkFixed in a window) with a few canvas items
 * made here (CanvasItem of canvas_item.h, found by canvas_item_of()): lines
 * and arrows of 2 to 5 points (canvas_draw_set_points(), some points close
 * together), stroke widths 0..12, now and then a rectangle, a pencil stroke
 * or a text box; their frames (a drawing area in each) on the surface,
 * overlapping often, focused, selected (the selected class) or locked at
 * random (the other blocks with a cursor of their own). Random steps:
 * canvas_line_hits() and canvas_line_handle_at() of an item at a point (near
 * its points, the middles of its segments, its stroke, anywhere),
 * canvas_line_pick() of the surface at such a point, insert_point() of a
 * segment (past the end, far past it), remove_point() of a point (ends, past
 * the end, far past it), update_cursor(); a line's last point put near the
 * middle of its first segment and the handle at that middle; NULL items.
 * Compared after each step: the results (the item picked, or the type of the
 * widget), each item's box and points, its content's cursor, whether its
 * frame can be targeted (the lines skipped by a pick made targetable again);
 * every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "canvas/canvas_line.h"
#include "canvas/canvas_draw.h"
#include "canvas/canvas_geometry.h"
#include "gtk_side.h"

gboolean c_canvas_line_hits(const CanvasItem* it, gdouble x, gdouble y);
GtkWidget* c_canvas_line_pick(GtkWidget* surface, gdouble x, gdouble y);
gint c_canvas_line_handle_at(const CanvasItem* it, gdouble x, gdouble y, gboolean* middle);
gint c_canvas_line_insert_point(CanvasItem* it, guint segment);
gboolean c_canvas_line_remove_point(CanvasItem* it, guint i);
void c_canvas_line_update_cursor(CanvasItem* it, gdouble x, gdouble y);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

#define ITEMS 5

typedef struct {
    CanvasItem* it[ITEMS];
    GtkWidget* win;
    GtkWidget* fixed;
} World;

static void make_item(World* w, gint k) {
    CanvasItem* it = g_new0(CanvasItem, 1);
    w->it[k] = it;
    gint kind = gtk_side_pick(10);
    it->kind = kind == 0 ? CANVAS_BLOCK_TEXT : CANVAS_BLOCK_SHAPE;
    it->shape_type = kind == 1 ? CANVAS_SHAPE_RECT : kind == 2 ? CANVAS_SHAPE_FREEHAND
                     : gtk_side_pick(2) ? CANVAS_SHAPE_LINE : CANVAS_SHAPE_ARROW;
    it->stroke_width = gtk_side_pick(13);
    it->active_point = -1;
    it->locked = gtk_side_pick(6) == 0;
    it->frame = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_widget_set_focusable(it->frame, TRUE);
    it->content = gtk_drawing_area_new();
    gtk_widget_set_vexpand(it->content, TRUE);
    gtk_box_append(GTK_BOX(it->frame), it->content);
    g_object_set_data(G_OBJECT(it->frame), ITEM_KEY, it);
    gtk_fixed_put(GTK_FIXED(w->fixed), it->frame, 0, 0);
    if (gtk_side_pick(3) == 0) gtk_widget_add_css_class(it->frame, CANVAS_SELECTED_CLASS);
    GArray* pts = g_array_new(FALSE, FALSE, sizeof(CanvasPoint));
    gint n = 2 + gtk_side_pick(4);
    gdouble x = 20 + gtk_side_pick(350), y = 20 + gtk_side_pick(300);
    for (gint i = 0; i < n; i++) {
        CanvasPoint p = {x, y};
        g_array_append_val(pts, p);
        gint step = gtk_side_pick(10) == 0 ? 0 : gtk_side_pick(4) == 0 ? 10 : 120;
        x = CLAMP(x + gtk_side_pick(2 * step + 1) - step, 0, 450);
        y = CLAMP(y + gtk_side_pick(2 * step + 1) - step, 0, 380);
    }
    /* A cursor of their own on the other blocks: lines' cursors leave it */
    if (it->kind != CANVAS_BLOCK_SHAPE || it->shape_type == CANVAS_SHAPE_RECT ||
        it->shape_type == CANVAS_SHAPE_FREEHAND) {
        gtk_widget_set_cursor_from_name(it->content, "crosshair");
    }
    if (it->kind == CANVAS_BLOCK_SHAPE && it->shape_type != CANVAS_SHAPE_RECT) {
        CanvasShapeType real = it->shape_type;
        it->shape_type = CANVAS_SHAPE_LINE; /* set_points takes lines only */
        canvas_draw_set_points(it, pts);
        it->shape_type = real;
    } else {
        it->x = gtk_side_pick(300);
        it->y = gtk_side_pick(300);
        it->w = 20 + gtk_side_pick(200);
        it->h = 20 + gtk_side_pick(200);
        canvas_item_place(it);
    }
    g_array_unref(pts);
}

static void free_item(CanvasItem* it) {
    if (it->points != NULL) g_array_unref(it->points);
    g_free(it);
}

/* A point to try on item k: near one of its points or a middle, on its
 * stroke, or anywhere */
static void some_point(World* w, CanvasItem* it, gdouble* x, gdouble* y) {
    GArray* pts = it != NULL ? canvas_draw_get_points(it) : NULL;
    gint k = gtk_side_pick(4);
    if (pts != NULL && k < 3) {
        guint i = (guint)gtk_side_pick((gint)pts->len);
        const CanvasPoint* p = &g_array_index(pts, CanvasPoint, i);
        if (k == 1 && i + 1 < pts->len) {
            canvas_curve_point((const gdouble*)pts->data, pts->len, i, k == 1 ? 0.5 : g_rand_double(gtk_side_rnd), x, y);
        } else if (k == 2 && i + 1 < pts->len) {
            canvas_curve_point((const gdouble*)pts->data, pts->len, i, g_rand_double(gtk_side_rnd), x, y);
        } else {
            *x = p->x;
            *y = p->y;
        }
        gint r = gtk_side_pick(3) == 0 ? 20 : 8;
        *x += gtk_side_pick(2 * r + 1) - r + g_rand_double(gtk_side_rnd);
        *y += gtk_side_pick(2 * r + 1) - r + g_rand_double(gtk_side_rnd);
    } else {
        (void)w;
        *x = gtk_side_pick(500) + g_rand_double(gtk_side_rnd);
        *y = gtk_side_pick(420) + g_rand_double(gtk_side_rnd);
    }
    if (pts != NULL) g_array_unref(pts);
}

static gint index_of(World* w, CanvasItem* it) {
    for (gint k = 0; k < ITEMS; k++) {
        if (w->it[k] == it) return k;
    }
    return -1;
}

static void state(World* w, GString* s) {
    for (gint k = 0; k < ITEMS; k++) {
        CanvasItem* it = w->it[k];
        g_string_append_printf(s, "item %d: kind %d shape %d box %d,%d %dx%d points", k, it->kind, it->shape_type, it->x,
                               it->y, it->w, it->h);
        if (it->points != NULL) {
            for (guint i = 0; i < it->points->len; i++) {
                const CanvasPoint* p = &g_array_index(it->points, CanvasPoint, i);
                g_string_append_printf(s, " %.6f,%.6f", p->x, p->y);
            }
        }
        GdkCursor* c = gtk_widget_get_cursor(it->content);
        g_string_append_printf(s, " cursor %s target %d\n", c != NULL ? gdk_cursor_get_name(c) : "-",
                               gtk_widget_get_can_target(it->frame));
    }
}

static void run(guint rounds) {
    for (guint round = 0; round < rounds; round++) {
        World w = {0};
        w.win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(w.win), 520, 440);
        w.fixed = gtk_fixed_new();
        gtk_window_set_child(GTK_WINDOW(w.win), w.fixed);
        for (gint k = 0; k < ITEMS; k++) make_item(&w, k);
        gtk_window_present(GTK_WINDOW(w.win));
        gtk_side_wait(w.win, 60);
        gint focus = gtk_side_pick(ITEMS + 1);
        if (focus < ITEMS) {
            gtk_widget_grab_focus(w.it[focus]->frame);
            /* (focus once the window is active) */
            for (gint t = 0; t < 100 && !gtk_widget_has_focus(w.it[focus]->frame); t++) gtk_side_wait(w.win, 20);
        }
        GString* s = g_string_new(NULL);
        g_string_append_printf(s, "build, focus %d\n", focus);
        state(&w, s);
        gchar* label = g_strdup_printf("round %u build", round);
        gtk_side_record(label, s->str);
        g_free(label);
        g_string_truncate(s, 0);
        gint steps = 6 + gtk_side_pick(20);
        for (gint i = 0; i < steps; i++) {
            gint k = gtk_side_pick(ITEMS * 4 + 1) / 4;
            CanvasItem* it = k < ITEMS ? w.it[k] : NULL;
            gint what = gtk_side_pick(11);
            gdouble x, y;
            some_point(&w, it, &x, &y);
            g_string_append_printf(s, "step %d on %d at %.4f,%.4f: ", what, k, x, y);
            switch (what) {
            case 0:
            case 1:
                g_string_append_printf(s, "hits %d", CALL(canvas_line_hits)(it, x, y));
                break;
            case 2:
            case 3: {
                gboolean mid = 77;
                gboolean null_mid = gtk_side_pick(5) == 0;
                gint h = CALL(canvas_line_handle_at)(it, x, y, null_mid ? NULL : &mid);
                g_string_append_printf(s, "handle %d middle %d", h, null_mid ? -1 : mid);
                break;
            }
            case 4:
            case 5: {
                GtkWidget* hit = CALL(canvas_line_pick)(w.fixed, x, y);
                CanvasItem* hi = canvas_item_of(hit);
                g_string_append_printf(s, "pick %s item %d", hit != NULL ? G_OBJECT_TYPE_NAME(hit) : "NULL",
                                       index_of(&w, hi));
                break;
            }
            case 6: {
                guint seg = gtk_side_pick(8) == 0 ? 1000 : (guint)gtk_side_pick(6);
                g_string_append_printf(s, "insert %u: %d", seg, CALL(canvas_line_insert_point)(it, seg));
                break;
            }
            case 7: {
                guint p = gtk_side_pick(8) == 0 ? 1000 : (guint)gtk_side_pick(6);
                g_string_append_printf(s, "remove %u: %d", p, CALL(canvas_line_remove_point)(it, p));
                break;
            }
            case 10: {
                /* The last point put near the middle of the first segment
                 * (whose curve does not depend on it), the handle there */
                GArray* pts = canvas_draw_get_points(it);
                if (pts != NULL && pts->len >= 4) {
                    gdouble mx, my;
                    canvas_curve_point((const gdouble*)pts->data, pts->len, 0, 0.5, &mx, &my);
                    CanvasPoint* last = &g_array_index(pts, CanvasPoint, pts->len - 1);
                    last->x = mx + gtk_side_pick(13) - 6;
                    last->y = my + gtk_side_pick(13) - 6;
                    CanvasShapeType real = it->shape_type;
                    it->shape_type = CANVAS_SHAPE_LINE;
                    canvas_draw_set_points(it, pts);
                    it->shape_type = real;
                    g_array_unref(pts);
                    pts = canvas_draw_get_points(it);
                    canvas_curve_point((const gdouble*)pts->data, pts->len, 0, 0.5, &mx, &my);
                    gboolean mid = 77;
                    gint h = CALL(canvas_line_handle_at)(it, mx, my, &mid);
                    g_string_append_printf(s, "near a middle %.4f,%.4f: handle %d middle %d", mx, my, h, mid);
                } else {
                    g_string_append(s, "near a middle: none");
                }
                if (pts != NULL) g_array_unref(pts);
                break;
            }
            default:
                g_string_append(s, "cursor");
                CALL(canvas_line_update_cursor)(it, x, y);
                break;
            }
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
        for (gint k = 0; k < ITEMS; k++) free_item(w.it[k]);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "canvas_line", run);
}
