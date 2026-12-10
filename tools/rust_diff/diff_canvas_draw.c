/* Differential test of canvas_draw (tools/rust_difftest.sh
 * src/canvas/canvas_draw.c), on the frame of gtk_side.h.
 *
 * Each round: a few canvas items made here (CanvasItem of canvas_item.h):
 * shapes of every type (one out of range), now and then a text box or a
 * picture; at random places and sizes (negative too), with no points or a
 * few, with a frame on a GtkFixed (a drawing area in it counting its
 * draws) or without one. Random steps on a random item (NULL too):
 * canvas_draw_update() from a point to another (shift or not, tiny drags,
 * negative coordinates), add_point() (closer than 2 to the last too),
 * finish(), is_line(), get_ends(), get_points(), set_points() (NULL, fewer
 * than two, several, repeated); a short line of none to two points in a
 * small block, its points and ends; a pencil stroke of a few points from
 * none, finished; a drag of a few pixels, finished. Compared after each
 * step: the results, each item's kind, shape, box, points, the frame's
 * place on the fixed and the content's size request, whether its drawing
 * was queued; every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "canvas/canvas_draw.h"
#include "gtk_side.h"

void c_canvas_draw_update(CanvasItem* it, gdouble x0, gdouble y0, gdouble x1, gdouble y1, gboolean shift);
void c_canvas_draw_add_point(CanvasItem* it, gdouble x, gdouble y);
void c_canvas_draw_finish(CanvasItem* it);
gboolean c_canvas_draw_is_line(const CanvasItem* it);
gboolean c_canvas_draw_get_ends(const CanvasItem* it, gdouble* x0, gdouble* y0, gdouble* x1, gdouble* y1);
GArray* c_canvas_draw_get_points(const CanvasItem* it);
void c_canvas_draw_set_points(CanvasItem* it, const GArray* pts);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

#define ITEMS 4

typedef struct {
    CanvasItem* it[ITEMS];
    gint draws[ITEMS];
    GtkWidget* win;
    GtkWidget* fixed;
} World;

static void on_draw(GtkDrawingArea* a, cairo_t* cr, int w, int h, gpointer data) {
    (void)a;
    (void)cr;
    (void)w;
    (void)h;
    (*(gint*)data)++;
}

static gdouble coord(void) {
    switch (gtk_side_pick(4)) {
    case 0: return gtk_side_pick(3) - 1;
    case 1: return (gdouble)gtk_side_pick(2000) - 300 + g_rand_double(gtk_side_rnd);
    default: return (gdouble)gtk_side_pick(800);
    }
}

static GArray* random_points(gint n) {
    GArray* a = g_array_new(FALSE, FALSE, sizeof(CanvasPoint));
    for (gint i = 0; i < n; i++) {
        CanvasPoint p = {coord(), coord()};
        if (i > 0 && gtk_side_pick(5) == 0) p = g_array_index(a, CanvasPoint, i - 1);
        g_array_append_val(a, p);
    }
    return a;
}

static CanvasItem* make_item(World* w, gint k) {
    CanvasItem* it = g_new0(CanvasItem, 1);
    gint kind = gtk_side_pick(8);
    it->kind = kind == 0 ? CANVAS_BLOCK_TEXT : kind == 1 ? CANVAS_BLOCK_IMAGE : CANVAS_BLOCK_SHAPE;
    it->shape_type = (CanvasShapeType)gtk_side_pick(8);
    if (gtk_side_pick(3) != 0) it->shape_type = gtk_side_pick(2) ? CANVAS_SHAPE_LINE : CANVAS_SHAPE_FREEHAND;
    it->x = gtk_side_pick(600) - 50;
    it->y = gtk_side_pick(600) - 50;
    it->w = gtk_side_pick(300) - 10;
    it->h = gtk_side_pick(300) - 10;
    it->active_point = -1;
    if (gtk_side_pick(2)) it->points = random_points(gtk_side_pick(5));
    if (gtk_side_pick(5) != 0) {
        it->frame = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        it->content = gtk_drawing_area_new();
        gtk_drawing_area_set_draw_func(GTK_DRAWING_AREA(it->content), on_draw, &w->draws[k], NULL);
        gtk_box_append(GTK_BOX(it->frame), it->content);
        gtk_fixed_put(GTK_FIXED(w->fixed), it->frame, 0, 0);
    }
    return it;
}

static void free_item(CanvasItem* it) {
    if (it->points != NULL) g_array_unref(it->points);
    g_free(it);
}

static void points_text(GString* s, const GArray* a) {
    if (a == NULL) {
        g_string_append(s, " (none)");
        return;
    }
    g_string_append_printf(s, " %u:", a->len);
    for (guint i = 0; i < a->len; i++) {
        const CanvasPoint* p = &g_array_index(a, CanvasPoint, i);
        g_string_append_printf(s, " %.6f,%.6f", p->x, p->y);
    }
}

static void state(World* w, GString* s) {
    gtk_side_wait(w->win, 30);
    for (gint k = 0; k < ITEMS; k++) {
        CanvasItem* it = w->it[k];
        g_string_append_printf(s, "item %d: kind %d shape %d box %d,%d %dx%d points", k, it->kind, it->shape_type, it->x,
                               it->y, it->w, it->h);
        points_text(s, it->points);
        if (it->frame != NULL) {
            gfloat fx = 0, fy = 0;
            gsk_transform_to_translate(gtk_fixed_get_child_transform(GTK_FIXED(w->fixed), it->frame), &fx, &fy);
            gint rw, rh;
            gtk_widget_get_size_request(it->content, &rw, &rh);
            g_string_append_printf(s, " frame at %.0f,%.0f content %dx%d drawn %d", fx, fy, rw, rh, w->draws[k] > 0);
            w->draws[k] = 0;
        }
        g_string_append_c(s, '\n');
    }
}

static void run(guint rounds) {
    for (guint round = 0; round < rounds; round++) {
        World w = {0};
        w.win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(w.win), 500, 400);
        w.fixed = gtk_fixed_new();
        GtkWidget* scroll = gtk_scrolled_window_new();
        gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), w.fixed);
        gtk_window_set_child(GTK_WINDOW(w.win), scroll);
        for (gint k = 0; k < ITEMS; k++) w.it[k] = make_item(&w, k);
        gtk_window_present(GTK_WINDOW(w.win));
        gtk_side_wait(w.win, 60);
        GString* s = g_string_new("build\n");
        state(&w, s);
        gchar* label = g_strdup_printf("round %u build", round);
        gtk_side_record(label, s->str);
        g_free(label);
        g_string_truncate(s, 0);
        gint steps = 4 + gtk_side_pick(14);
        for (gint i = 0; i < steps; i++) {
            gint k = gtk_side_pick(ITEMS + 1);
            CanvasItem* it = k < ITEMS ? w.it[k] : NULL;
            gint what = gtk_side_pick(13);
            g_string_append_printf(s, "step %d on %d: ", what, k);
            switch (what) {
            case 0:
            case 1: {
                gdouble x0 = coord(), y0 = coord();
                gboolean tiny = gtk_side_pick(2) == 0;
                gdouble x1 = tiny ? x0 + gtk_side_pick(5) - 2 : coord();
                gdouble y1 = tiny ? y0 + gtk_side_pick(5) - 2 : coord();
                gboolean shift = gtk_side_pick(3) == 0;
                g_string_append_printf(s, "update %.3f,%.3f %.3f,%.3f shift %d", x0, y0, x1, y1, shift);
                CALL(canvas_draw_update)(it, x0, y0, x1, y1, shift);
                break;
            }
            case 2:
            case 3: {
                gdouble x, y;
                if (it != NULL && it->points != NULL && it->points->len > 0 && gtk_side_pick(2)) {
                    const CanvasPoint* last = &g_array_index(it->points, CanvasPoint, it->points->len - 1);
                    x = last->x + g_rand_double_range(gtk_side_rnd, -2.5, 2.5);
                    y = last->y + g_rand_double_range(gtk_side_rnd, -2.5, 2.5);
                } else {
                    x = coord();
                    y = coord();
                }
                g_string_append_printf(s, "add point %.6f,%.6f", x, y);
                CALL(canvas_draw_add_point)(it, x, y);
                break;
            }
            case 4:
                g_string_append(s, "finish");
                CALL(canvas_draw_finish)(it);
                break;
            case 5:
                g_string_append_printf(s, "is line %d", CALL(canvas_draw_is_line)(it));
                break;
            case 6: {
                gdouble a = -1, b = -1, c = -1, d = -1;
                gboolean ok = CALL(canvas_draw_get_ends)(it, &a, &b, &c, &d);
                g_string_append_printf(s, "ends %d %.6f,%.6f %.6f,%.6f", ok, a, b, c, d);
                break;
            }
            case 7: {
                GArray* p = CALL(canvas_draw_get_points)(it);
                g_string_append(s, "points");
                points_text(s, p);
                if (p != NULL) g_array_unref(p);
                break;
            }
            case 8: {
                gint n = gtk_side_pick(6);
                GArray* p = gtk_side_pick(8) == 0 ? NULL : random_points(n);
                g_string_append(s, "set points");
                points_text(s, p);
                CALL(canvas_draw_set_points)(it, p);
                if (p != NULL) g_array_unref(p);
                break;
            }
            case 10: {
                /* A line of a few points (none, one, two) in a small block,
                 * its points and ends as drawn */
                g_string_append(s, "short line");
                if (it != NULL) {
                    if (it->points != NULL) g_array_unref(it->points);
                    it->points = random_points(gtk_side_pick(3));
                    it->w = gtk_side_pick(24);
                    it->h = gtk_side_pick(24);
                    points_text(s, it->points);
                    g_string_append_printf(s, " %dx%d", it->w, it->h);
                }
                GArray* p = CALL(canvas_draw_get_points)(it);
                g_string_append(s, " points");
                points_text(s, p);
                if (p != NULL) g_array_unref(p);
                gdouble a = -1, b = -1, c = -1, d = -1;
                gboolean ok = CALL(canvas_draw_get_ends)(it, &a, &b, &c, &d);
                g_string_append_printf(s, " ends %d %.6f,%.6f %.6f,%.6f", ok, a, b, c, d);
                break;
            }
            case 11: {
                /* A pencil stroke from no points: a few points, finished */
                gint n = gtk_side_pick(4);
                g_string_append_printf(s, "stroke of %d", n);
                if (it != NULL && it->points != NULL) g_array_set_size(it->points, 0);
                gdouble x = coord(), y = coord();
                for (gint j = 0; j < n; j++) {
                    CALL(canvas_draw_add_point)(it, x, y);
                    x += gtk_side_pick(7) - 3;
                    y += gtk_side_pick(7) - 3;
                }
                CALL(canvas_draw_finish)(it);
                break;
            }
            case 12: {
                /* A drag of a few pixels, finished: a click or not */
                gdouble x0 = coord(), y0 = coord();
                gdouble x1 = x0 + gtk_side_pick(15) - 7, y1 = y0 + gtk_side_pick(15) - 7;
                g_string_append_printf(s, "tiny drag %.3f,%.3f %.3f,%.3f", x0, y0, x1, y1);
                CALL(canvas_draw_update)(it, x0, y0, x1, y1, FALSE);
                CALL(canvas_draw_finish)(it);
                break;
            }
            default:
                /* An item drawn as the page does: update, points, finish */
                g_string_append(s, "draw");
                if (it != NULL) {
                    gdouble x0 = coord(), y0 = coord();
                    CALL(canvas_draw_update)(it, x0, y0, x0, y0, FALSE);
                    gint n = gtk_side_pick(6);
                    for (gint j = 0; j < n; j++) {
                        gdouble x = x0 + gtk_side_pick(200) - 100, y = y0 + gtk_side_pick(200) - 100;
                        if (it->shape_type == CANVAS_SHAPE_FREEHAND) {
                            CALL(canvas_draw_add_point)(it, x, y);
                        } else {
                            CALL(canvas_draw_update)(it, x0, y0, x, y, gtk_side_pick(4) == 0);
                        }
                    }
                    CALL(canvas_draw_finish)(it);
                }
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
    return gtk_side_main(argc, argv, "canvas_draw", run);
}
