/* Differential test of canvas_viewport (tools/rust_difftest.sh
 * src/canvas/canvas_viewport.c), on the frame of gtk_side.h (each side in a
 * process and an X server of its own; the wheel and drags through XTest
 * with xdotool).
 *
 * Each round: a window of random size holding the viewport over a page (a
 * GtkFixed of random size with a few focusable buttons placed on it, some
 * far out of sight), the zoom callback logging each scale. Random steps:
 * zoom_step (-3..3, 0: back to 100 %), reset, set_top_inset (negative
 * too), reserve_right (smaller or larger than before), origin, the pan key
 * held or released, Ctrl+wheel up or down at a point of the view (a wheel
 * without Ctrl: scrolls), a middle-button drag, a left-button drag (pans
 * only with the pan key held), a button of the page focused (the view
 * scrolls to it when wholly out of sight), the page itself focused, the
 * scroll bars set at random, the viewport hidden and shown again (unmap /
 * map: the focus watched again), a page cursor set. Compared after each
 * step: the scale, both adjustments (value, upper, page size), the zoom
 * box's margins, the surface's cursor, the origin, the zoom callbacks
 * logged, the widget tree of the scrolled window; every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "canvas/canvas_viewport.h"
#include "gtk_side.h"

#include <math.h>

CanvasViewport* c_canvas_viewport_new(GtkWidget* surface, CanvasZoomNotify on_zoom, gpointer data);
void c_canvas_viewport_free(CanvasViewport* v);
GtkWidget* c_canvas_viewport_get_widget(CanvasViewport* v);
gdouble c_canvas_viewport_get_scale(CanvasViewport* v);
void c_canvas_viewport_zoom_step(CanvasViewport* v, gint step);
void c_canvas_viewport_reset(CanvasViewport* v);
void c_canvas_viewport_set_top_inset(CanvasViewport* v, gint inset);
void c_canvas_viewport_reserve_right(CanvasViewport* v, gint inset);
void c_canvas_viewport_origin(CanvasViewport* v, gint* x, gint* y);
void c_canvas_viewport_set_pan_key(CanvasViewport* v, gboolean held);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

#define N_BUTTONS 5

typedef struct {
    GtkWidget* win;
    GtkWidget* box;
    GtkWidget* surface;
    GtkWidget* buttons[N_BUTTONS];
    GtkWidget* scroll;
    CanvasViewport* v;
    GString* zooms;
} World;

static void on_zoom(gdouble scale, gpointer data) {
    World* w = data;
    g_string_append_printf(w->zooms, " %.4f", scale);
}

static void adj_state(GString* s, const gchar* name, GtkAdjustment* a) {
    g_string_append_printf(s, "%s value %.1f upper %.1f page %.1f\n", name, gtk_adjustment_get_value(a),
                           gtk_adjustment_get_upper(a), gtk_adjustment_get_page_size(a));
}

static gchar* state_text(gpointer data) {
    World* w = data;
    GString* s = g_string_new(NULL);
    g_string_append_printf(s, "scale %.4f\n", CALL(canvas_viewport_get_scale)(w->v));
    GtkScrolledWindow* sw = GTK_SCROLLED_WINDOW(w->scroll);
    adj_state(s, "h", gtk_scrolled_window_get_hadjustment(sw));
    adj_state(s, "v", gtk_scrolled_window_get_vadjustment(sw));
    gint x = 0, y = 0;
    CALL(canvas_viewport_origin)(w->v, &x, &y);
    g_string_append_printf(s, "origin %d,%d\n", x, y);
    GdkCursor* c = gtk_widget_get_cursor(w->surface);
    g_string_append_printf(s, "cursor %s\n", c != NULL ? gdk_cursor_get_name(c) : "(none)");
    GtkWidget* focus = gtk_root_get_focus(GTK_ROOT(w->win));
    gint fi = -1;
    for (gint i = 0; i < N_BUTTONS; i++) {
        if (focus == w->buttons[i]) fi = i;
    }
    g_string_append_printf(s, "focus %d page %d\n", fi, focus == w->surface);
    GtkWidget* view = gtk_scrolled_window_get_child(sw);
    GtkWidget* zoom = view != NULL ? gtk_viewport_get_child(GTK_VIEWPORT(view)) : NULL;
    if (zoom != NULL) {
        gint mn[2], nt[2];
        gtk_widget_measure(zoom, GTK_ORIENTATION_HORIZONTAL, -1, &mn[0], &nt[0], NULL, NULL);
        gtk_widget_measure(zoom, GTK_ORIENTATION_VERTICAL, -1, &mn[1], &nt[1], NULL, NULL);
        g_string_append_printf(s, "zoom box %dx%d measure %d/%d %d/%d surface %dx%d\n",
                               gtk_widget_get_width(zoom), gtk_widget_get_height(zoom), mn[0], nt[0], mn[1], nt[1],
                               gtk_widget_get_width(w->surface),
                               gtk_widget_get_height(w->surface));
    }
    gchar* dump = widget_dump(w->scroll);
    g_string_append(s, dump);
    g_free(dump);
    return g_string_free(s, FALSE);
}

static void state(World* w, GString* s) {
    gchar* t = state_text(w);
    g_string_append(s, t);
    g_free(t);
    g_string_append_printf(s, "zooms%s\n", w->zooms->str);
    g_string_truncate(w->zooms, 0);
}

static void pointer(World* w, const gchar* const* args) {
    gtk_side_xdotool(w->win, args);
    gtk_side_wait(w->win, 30);
}

/* A point of the view, in the window */
static gboolean view_point(World* w, gint* wx, gint* wy) {
    gint vw = gtk_widget_get_width(w->scroll), vh = gtk_widget_get_height(w->scroll);
    if (vw <= 2 || vh <= 2) return FALSE;
    gdouble fx = g_rand_double(gtk_side_rnd), fy = g_rand_double(gtk_side_rnd);
    return gtk_side_window_point(w->scroll, 1 + fx * (vw - 2), 1 + fy * (vh - 2), wx, wy);
}

static void move_to(World* w, gint wx, gint wy) {
    gchar* sx = g_strdup_printf("%d", wx);
    gchar* sy = g_strdup_printf("%d", wy);
    const gchar* move[] = {"mousemove", "--window", "%w", sx, sy, NULL};
    pointer(w, move);
    g_free(sx);
    g_free(sy);
}

static void build(World* w) {
    w->zooms = g_string_new(NULL);
    w->win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(w->win), 300 + gtk_side_pick(500), 250 + gtk_side_pick(400));
    w->box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    w->surface = gtk_fixed_new();
    gtk_widget_set_focusable(w->surface, TRUE);
    gtk_widget_set_size_request(w->surface, 200 + gtk_side_pick(2800), 200 + gtk_side_pick(2800));
    for (gint i = 0; i < N_BUTTONS; i++) {
        gchar* label = g_strdup_printf("block %d", i);
        w->buttons[i] = gtk_button_new_with_label(label);
        g_free(label);
        gtk_fixed_put(GTK_FIXED(w->surface), w->buttons[i], gtk_side_pick(3000), gtk_side_pick(3000));
    }
    w->v = CALL(canvas_viewport_new)(w->surface, on_zoom, w);
    w->scroll = CALL(canvas_viewport_get_widget)(w->v);
    gtk_box_append(GTK_BOX(w->box), w->scroll);
    gtk_window_set_child(GTK_WINDOW(w->win), w->box);
    gtk_window_present(GTK_WINDOW(w->win));
    gtk_side_set_state(state_text, w);
    gtk_side_wait(w->win, 100);
}

static void run(guint rounds) {
    for (guint round = 0; round < rounds; round++) {
        World w = {0};
        build(&w);
        GString* s = g_string_new("build\n");
        state(&w, s);
        gchar* label = g_strdup_printf("round %u build", round);
        gtk_side_record(label, s->str);
        g_free(label);
        g_string_truncate(s, 0);
        gboolean pan_key = FALSE;
        gint steps = 4 + gtk_side_pick(12);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(16);
            g_string_append_printf(s, "step %d: ", what);
            switch (what) {
            case 0:
            case 1: {
                gint step = gtk_side_pick(7) - 3;
                g_string_append_printf(s, "zoom step %d", step);
                CALL(canvas_viewport_zoom_step)(w.v, step);
                break;
            }
            case 2:
                g_string_append(s, "reset");
                CALL(canvas_viewport_reset)(w.v);
                break;
            case 3: {
                gint inset = gtk_side_pick(130) - 20;
                g_string_append_printf(s, "top inset %d", inset);
                CALL(canvas_viewport_set_top_inset)(w.v, inset);
                break;
            }
            case 4: {
                gint inset = gtk_side_pick(320) - 20;
                g_string_append_printf(s, "reserve right %d", inset);
                CALL(canvas_viewport_reserve_right)(w.v, inset);
                break;
            }
            case 5:
                pan_key = gtk_side_pick(2);
                g_string_append_printf(s, "pan key %d", pan_key);
                CALL(canvas_viewport_set_pan_key)(w.v, pan_key);
                break;
            case 6:
            case 7: { /* the wheel, with Ctrl or not */
                gboolean ctrl = what == 6 || gtk_side_pick(3) == 0;
                const gchar* button = gtk_side_pick(2) ? "4" : "5";
                gint n = 1 + gtk_side_pick(3);
                gint wx, wy;
                g_string_append_printf(s, "wheel %s x%d ctrl %d", button, n, ctrl);
                if (!view_point(&w, &wx, &wy)) break;
                move_to(&w, wx, wy);
                if (ctrl) {
                    const gchar* down[] = {"keydown", "ctrl", NULL};
                    pointer(&w, down);
                }
                for (gint k = 0; k < n; k++) {
                    const gchar* click[] = {"click", button, NULL};
                    pointer(&w, click);
                }
                if (ctrl) {
                    const gchar* up[] = {"keyup", "ctrl", NULL};
                    pointer(&w, up);
                }
                break;
            }
            case 8:
            case 9: { /* a drag: middle, or left */
                const gchar* button = what == 8 ? "2" : "1";
                gint dx = gtk_side_pick(301) - 150, dy = gtk_side_pick(301) - 150;
                gint wx, wy;
                g_string_append_printf(s, "drag %s by %d,%d", button, dx, dy);
                if (!view_point(&w, &wx, &wy)) break;
                move_to(&w, wx, wy);
                const gchar* down[] = {"mousedown", button, NULL};
                pointer(&w, down);
                gchar* sx = g_strdup_printf("%d", dx / 3);
                gchar* sy = g_strdup_printf("%d", dy / 3);
                for (gint k = 0; k < 3; k++) {
                    const gchar* rel[] = {"mousemove_relative", "--", sx, sy, NULL};
                    pointer(&w, rel);
                }
                gtk_side_settle(w.win);
                gchar* mid = state_text(&w);
                gtk_side_record("mid-drag", mid);
                g_free(mid);
                const gchar* up[] = {"mouseup", button, NULL};
                pointer(&w, up);
                g_free(sx);
                g_free(sy);
                break;
            }
            case 10:
            case 11: {
                gint k = gtk_side_pick(N_BUTTONS);
                g_string_append_printf(s, "focus %d", k);
                gtk_widget_grab_focus(w.buttons[k]);
                break;
            }
            case 12:
                g_string_append(s, "focus page");
                gtk_widget_grab_focus(w.surface);
                break;
            case 13: {
                GtkScrolledWindow* sw = GTK_SCROLLED_WINDOW(w.scroll);
                gdouble fx = g_rand_double(gtk_side_rnd), fy = g_rand_double(gtk_side_rnd);
                g_string_append_printf(s, "scroll to %.2f,%.2f", fx, fy);
                GtkAdjustment* h = gtk_scrolled_window_get_hadjustment(sw);
                GtkAdjustment* vv = gtk_scrolled_window_get_vadjustment(sw);
                gtk_adjustment_set_value(h, floor(fx * gtk_adjustment_get_upper(h)));
                gtk_adjustment_set_value(vv, floor(fy * gtk_adjustment_get_upper(vv)));
                break;
            }
            case 14: { /* hidden and shown again, or a new focus while hidden */
                g_string_append(s, "hide, show");
                gtk_widget_set_visible(w.scroll, FALSE);
                gtk_side_wait(w.win, 20);
                if (gtk_side_pick(2)) gtk_widget_grab_focus(w.buttons[gtk_side_pick(N_BUTTONS)]);
                gtk_widget_set_visible(w.scroll, TRUE);
                break;
            }
            default: {
                const gchar* names[] = {"crosshair", "text", "pointer"};
                const gchar* name = gtk_side_pick(4) == 0 ? NULL : GTK_SIDE_SOME(names);
                g_string_append_printf(s, "page cursor %s", name != NULL ? name : "(none)");
                gtk_widget_set_cursor_from_name(w.surface, name);
                break;
            }
            }
            gtk_side_settle(w.win);
            g_string_append_c(s, '\n');
            state(&w, s);
            label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_truncate(s, 0);
        }
        g_string_free(s, TRUE);
        gtk_side_set_state(NULL, NULL);
        gtk_window_destroy(GTK_WINDOW(w.win));
        gtk_side_wait(NULL, 30);
        CALL(canvas_viewport_free)(w.v);
        g_string_free(w.zooms, TRUE);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "canvas_viewport", run);
}
