/* Differential test of canvas_rotate (tools/rust_difftest.sh
 * src/canvas/canvas_rotate.c), on the frame of gtk_side.h.
 *
 * Each round: a page of canvas_page_private.h made here (its root, surface
 * (a GtkFixed in a window, waited for until active), selection, tool,
 * folder, closed flag, last focus) with a few blocks added by
 * canvas_item_add() (rectangles, ellipses, diamonds, some turned or locked;
 * a line, a text box), and a rotate handle (canvas_rotate_new()). Random
 * steps (mostly on a block that can be turned): a block focused (or the
 * focus taken away, last_focus set or not), the selection changed (it
 * alone, another block, two), update() or frames waited for then
 * handle_at() at the handle's centre, the tool, folder or closed flag
 * changed, a block locked, moved, resized or turned, then update(); a block
 * added on top, update() or not; hide() (or the handle taken off the
 * surface by hand, then handle_at() where it was); frames waited for (the
 * handle follows each frame, hides itself when its block goes); handle_at()
 * at points near the handle (shown, or of the current block) and away, the
 * current block locked or the tool changed just before now and then; drag()
 * of a block to a point (snapped or not, a block that cannot turn, NULL);
 * the handle freed and made again; NULL calls. Compared after each step:
 * the results; whether the handle is on the surface, its place in the
 * children, its transform, its widget tree; each block's box and angle and
 * the transform of its frame; when the handle is shown, handle_at() at its
 * centre and around (8.9 and 9.1 away), and at its centre with the page
 * closed, no folder, another tool, the current block locked (undone after);
 * every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "canvas/canvas_rotate.h"
#include "canvas/canvas_page_private.h"
#include "gtk_side.h"

CanvasRotate* c_canvas_rotate_new(CanvasPage* p);
void c_canvas_rotate_free(CanvasRotate* r);
void c_canvas_rotate_update(CanvasRotate* r);
void c_canvas_rotate_hide(CanvasRotate* r);
CanvasItem* c_canvas_rotate_handle_at(CanvasRotate* r, gdouble x, gdouble y);
void c_canvas_rotate_drag(CanvasItem* it, gdouble x, gdouble y, gboolean snap);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

#define MAX_ITEMS 9 /* 6 at first, blocks added later */

typedef struct {
    GtkWidget* win;
    GtkWidget* other;
    CanvasPage* page;
    CanvasRotate* rot;
    CanvasDoc* doc;
    CanvasItem* it[MAX_ITEMS];
    gint n;
} World;

static gint index_of(World* w, CanvasItem* it) {
    if (it == NULL) return -1;
    for (gint k = 0; k < w->n; k++) {
        if (w->it[k] == it) return k;
    }
    return 99;
}

/* A block that can show the handle (turnable, unlocked) most of the time */
static CanvasItem* pick_item(World* w) {
    CanvasItem* it = w->it[gtk_side_pick(w->n)];
    if (gtk_side_pick(3) == 0) return it;
    for (gint k = 0; k < w->n; k++) {
        CanvasItem* x = w->it[(k + gtk_side_pick(w->n)) % w->n];
        if (canvas_item_rotatable(x) && !x->locked) return x;
    }
    return it;
}

/* The centre of the handle shown, or of the one of the current block, or
 * of it's */
static void handle_point(World* w, CanvasItem* it, gdouble* x, gdouble* y) {
    for (GtkWidget* c = gtk_widget_get_first_child(w->page->surface); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (canvas_item_of(c) == NULL) {
            gfloat tx = 0, ty = 0;
            gsk_transform_to_translate(gtk_fixed_get_child_transform(GTK_FIXED(w->page->surface), c), &tx, &ty);
            *x = tx + 5;
            *y = ty + 5;
            return;
        }
    }
    CanvasItem* cur = canvas_page_current_item(w->page);
    if (cur != NULL) it = cur;
    if (it == NULL) it = w->it[0];
    *x = it->x + it->w / 2.0;
    *y = it->y - 18;
    canvas_rotate_point(it->x + it->w / 2.0, it->y + it->h / 2.0, it->angle, x, y);
}

static void make_items(World* w) {
    w->n = 2 + gtk_side_pick(5);
    for (gint k = 0; k < w->n; k++) {
        gint kind = gtk_side_pick(8);
        gint x = gtk_side_pick(400), y = gtk_side_pick(300);
        CanvasBlock* b;
        if (kind == 0) {
            b = canvas_doc_add_text(w->doc, x, y, 100, "text");
        } else {
            static const CanvasShapeType SHAPES[] = {CANVAS_SHAPE_RECT, CANVAS_SHAPE_ROUND_RECT, CANVAS_SHAPE_ELLIPSE,
                                                     CANVAS_SHAPE_DIAMOND, CANVAS_SHAPE_LINE, CANVAS_SHAPE_RECT};
            b = canvas_doc_add_shape(w->doc, x, y, 16 + gtk_side_pick(200), 16 + gtk_side_pick(150),
                                     SHAPES[gtk_side_pick(G_N_ELEMENTS(SHAPES))]);
            if (gtk_side_pick(2)) b->angle = gtk_side_pick(360);
            if (b->shape_type == CANVAS_SHAPE_LINE) {
                CanvasPoint p[] = {{0, 0}, {b->w, b->h}};
                g_array_append_vals(b->points, p, 2);
            }
        }
        b->locked = gtk_side_pick(6) == 0;
        w->it[k] = canvas_item_add(w->page, w->page->surface, "/nonexistent", b, NULL, TRUE);
    }
}

static void page_new(World* w) {
    CanvasPage* p = g_new0(CanvasPage, 1);
    w->page = p;
    p->dir = g_strdup("/nonexistent");
    p->tool = CANVAS_TOOL_SELECT;
    p->selection = g_ptr_array_new_with_free_func(g_object_unref);
    GtkWidget* box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    w->other = gtk_button_new_with_label("other");
    gtk_box_append(GTK_BOX(box), w->other);
    p->surface = gtk_fixed_new();
    gtk_widget_set_vexpand(p->surface, TRUE);
    gtk_box_append(GTK_BOX(box), p->surface);
    p->root = box;
    gtk_window_set_child(GTK_WINDOW(w->win), box);
}

static void state(World* w, GString* s) {
    GtkWidget* surface = w->page->surface;
    gint i = 0, at = -1;
    for (GtkWidget* c = gtk_widget_get_first_child(surface); c != NULL; c = gtk_widget_get_next_sibling(c), i++) {
        CanvasItem* it = canvas_item_of(c);
        if (it == NULL) {
            at = i;
            gchar* d = widget_dump(c);
            g_string_append_printf(s, "child %d: %s", i, d);
            g_free(d);
        } else {
            g_string_append_printf(s, "child %d: item %d box %d,%d %dx%d angle %.4f locked %d\n", i, index_of(w, it),
                                   it->x, it->y, it->w, it->h, it->angle, it->locked);
        }
        graphene_matrix_t m;
        if (gtk_widget_compute_transform(c, surface, &m)) {
            gfloat v[16];
            graphene_matrix_to_float(&m, v);
            g_string_append_printf(s, "  at %.3f,%.3f %.5f,%.5f\n", v[12], v[13], v[0], v[1]);
        }
    }
    g_string_append_printf(s, "handle at %d of %d\n", at, i);
    if (at < 0) return;
    /* Grabbed at its centre and around (8.9 and 9.1 away), and at its
     * centre with the page closed, without a folder, with another tool, the
     * current block locked (each one undone after) */
    CanvasPage* p = w->page;
    gdouble x, y;
    handle_point(w, NULL, &x, &y);
    g_string_append_printf(s, "grab %d %d %d", index_of(w, CALL(canvas_rotate_handle_at)(w->rot, x, y)),
                           index_of(w, CALL(canvas_rotate_handle_at)(w->rot, x + 8.9, y)),
                           index_of(w, CALL(canvas_rotate_handle_at)(w->rot, x, y - 9.1)));
    p->closed = !p->closed;
    g_string_append_printf(s, " closed %d", index_of(w, CALL(canvas_rotate_handle_at)(w->rot, x, y)));
    p->closed = !p->closed;
    gchar* dir = p->dir;
    p->dir = NULL;
    g_string_append_printf(s, " no folder %d", index_of(w, CALL(canvas_rotate_handle_at)(w->rot, x, y)));
    p->dir = dir;
    CanvasTool tool = p->tool;
    p->tool = CANVAS_TOOL_RECT;
    g_string_append_printf(s, " tool %d", index_of(w, CALL(canvas_rotate_handle_at)(w->rot, x, y)));
    p->tool = tool;
    CanvasItem* cur = canvas_page_current_item(p);
    if (cur != NULL) {
        cur->locked = !cur->locked;
        g_string_append_printf(s, " locked %d", index_of(w, CALL(canvas_rotate_handle_at)(w->rot, x, y)));
        cur->locked = !cur->locked;
    }
    g_string_append_c(s, '\n');
}

static void run(guint rounds) {
    for (guint round = 0; round < rounds; round++) {
        World w = {0};
        w.win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(w.win), 640, 520);
        page_new(&w);
        w.doc = canvas_doc_new();
        make_items(&w);
        w.rot = CALL(canvas_rotate_new)(w.page);
        gtk_window_present(GTK_WINDOW(w.win));
        gtk_side_wait(w.win, 80);
        /* (the focus moves once the window is active) */
        for (gint t = 0; t < 100 && !gtk_window_is_active(GTK_WINDOW(w.win)); t++) gtk_side_wait(w.win, 20);
        GString* s = g_string_new("build\n");
        state(&w, s);
        gchar* label = g_strdup_printf("round %u build", round);
        gtk_side_record(label, s->str);
        g_free(label);
        g_string_truncate(s, 0);
        gint steps = 6 + gtk_side_pick(18);
        for (gint i = 0; i < steps; i++) {
            CanvasPage* p = w.page;
            CanvasItem* it = pick_item(&w);
            gint what = gtk_side_pick(15);
            g_string_append_printf(s, "step %d on %d: ", what, index_of(&w, it));
            switch (what) {
            case 0:
            case 1: {
                gint how = gtk_side_pick(4);
                g_string_append_printf(s, "focus %d", how);
                if (how == 0) {
                    gtk_widget_grab_focus(w.other);
                    p->last_focus = gtk_side_pick(2) ? it->frame : NULL;
                } else {
                    gtk_widget_grab_focus(it->frame);
                }
                g_ptr_array_set_size(p->selection, 0);
                /* 0-2: none, 3: it alone, 4: it and another, 5: another alone */
                gint sel = gtk_side_pick(6);
                if (sel == 3 || sel == 4) g_ptr_array_add(p->selection, g_object_ref(it->frame));
                if (sel >= 4) g_ptr_array_add(p->selection, g_object_ref(w.it[gtk_side_pick(w.n)]->frame));
                g_string_append_printf(s, " selection %d (%u)", sel, p->selection->len);
                if (gtk_side_pick(4) != 0) {
                    CALL(canvas_rotate_update)(w.rot);
                    break;
                }
                /* Not told: the handle follows on the next frames; then
                 * grabbed at its centre or not */
                gtk_side_wait(w.win, 60);
                gdouble x, y;
                handle_point(&w, it, &x, &y);
                g_string_append_printf(s, ", not updated, handle at %.4f,%.4f: %d", x, y,
                                       index_of(&w, CALL(canvas_rotate_handle_at)(w.rot, x, y)));
                break;
            }
            case 2: {
                gint how = gtk_side_pick(4);
                if (how == 0) p->tool = gtk_side_pick(3) == 0 ? CANVAS_TOOL_RECT : CANVAS_TOOL_SELECT;
                if (how == 1) p->closed = gtk_side_pick(4) == 0;
                if (how == 2) {
                    g_free(p->dir);
                    p->dir = gtk_side_pick(3) == 0 ? NULL : g_strdup("/nonexistent");
                }
                if (how == 3) canvas_item_set_locked(it, gtk_side_pick(3) == 0);
                g_string_append_printf(s, "page %d: tool %d closed %d dir %d locked %d", how, p->tool, p->closed,
                                       p->dir != NULL, it->locked);
                if (gtk_side_pick(2)) CALL(canvas_rotate_update)(w.rot);
                break;
            }
            case 3: {
                gint how = gtk_side_pick(3);
                if (how == 0) {
                    it->x = gtk_side_pick(400);
                    it->y = gtk_side_pick(300);
                } else if (how == 1) {
                    it->w = 16 + gtk_side_pick(200);
                    it->h = 16 + gtk_side_pick(200);
                } else {
                    it->angle = gtk_side_pick(360);
                }
                canvas_item_place(it);
                g_string_append_printf(s, "block changed %d", how);
                if (gtk_side_pick(2)) CALL(canvas_rotate_update)(w.rot);
                break;
            }
            case 4:
                if (gtk_side_pick(3) == 0) {
                    /* The handle taken off the surface without hide() */
                    GtkWidget* h = NULL;
                    for (GtkWidget* c = gtk_widget_get_first_child(p->surface); c != NULL;
                         c = gtk_widget_get_next_sibling(c)) {
                        if (canvas_item_of(c) == NULL) h = c;
                    }
                    gdouble x, y;
                    handle_point(&w, it, &x, &y);
                    if (h != NULL) gtk_fixed_remove(GTK_FIXED(p->surface), h);
                    /* then grabbed where it was */
                    g_string_append_printf(s, "handle taken off %d, handle at %.4f,%.4f: %d", h != NULL, x, y,
                                           index_of(&w, CALL(canvas_rotate_handle_at)(w.rot, x, y)));
                    break;
                }
                g_string_append(s, "hide");
                CALL(canvas_rotate_hide)(w.rot);
                break;
            case 5:
            case 6:
                g_string_append(s, "frames");
                gtk_side_wait(w.win, 120);
                break;
            case 7:
            case 8:
            case 9: {
                /* Near the handle (shown, or of the current block, or of
                 * it: its top middle, turned), or away */
                gdouble x, y;
                handle_point(&w, it, &x, &y);
                if (gtk_side_pick(4) == 0) {
                    x = gtk_side_pick(600);
                    y = gtk_side_pick(500);
                } else {
                    gint rk = gtk_side_pick(4);
                    gdouble r = rk == 0 ? 9 : rk == 1 ? 8.5 : g_rand_double_range(gtk_side_rnd, 0, 12);
                    gdouble a = g_rand_double_range(gtk_side_rnd, 0, 2 * G_PI);
                    x += r * cos(a);
                    y += r * sin(a);
                }
                /* The current block locked or the tool changed just before
                 * (no frame between), then back */
                CanvasItem* cur = canvas_page_current_item(p);
                gint before = gtk_side_pick(4);
                if (before == 1 && cur != NULL) canvas_item_set_locked(cur, !cur->locked);
                if (before == 2) p->tool = p->tool == CANVAS_TOOL_SELECT ? CANVAS_TOOL_RECT : CANVAS_TOOL_SELECT;
                CanvasItem* h = CALL(canvas_rotate_handle_at)(gtk_side_pick(15) == 0 ? NULL : w.rot, x, y);
                g_string_append_printf(s, "handle at %.4f,%.4f (%d): %d", x, y, before, index_of(&w, h));
                if (before == 1 && cur != NULL) canvas_item_set_locked(cur, !cur->locked);
                if (before == 2) p->tool = p->tool == CANVAS_TOOL_SELECT ? CANVAS_TOOL_RECT : CANVAS_TOOL_SELECT;
                break;
            }
            case 10:
            case 11: {
                gdouble x = gtk_side_pick(600) + g_rand_double(gtk_side_rnd);
                gdouble y = gtk_side_pick(500) + g_rand_double(gtk_side_rnd);
                gboolean snap = gtk_side_pick(2);
                CanvasItem* t = gtk_side_pick(10) == 0 ? NULL : it;
                g_string_append_printf(s, "drag %d to %.4f,%.4f snap %d", index_of(&w, t), x, y, snap);
                CALL(canvas_rotate_drag)(t, x, y, snap);
                break;
            }
            case 13:
                if (w.n < MAX_ITEMS) {
                    /* A block added on top of the others */
                    CanvasBlock* b = canvas_doc_add_shape(w.doc, gtk_side_pick(400), gtk_side_pick(300), 40, 30,
                                                          CANVAS_SHAPE_RECT);
                    w.it[w.n++] = canvas_item_add(p, p->surface, "/nonexistent", b, NULL, TRUE);
                    g_string_append(s, "block added");
                    if (gtk_side_pick(2)) CALL(canvas_rotate_update)(w.rot);
                    break;
                }
                /* fall through */
            case 12:
                g_string_append(s, "free, new");
                CALL(canvas_rotate_free)(w.rot);
                w.rot = CALL(canvas_rotate_new)(w.page);
                break;
            default:
                g_string_append(s, "NULL calls");
                CALL(canvas_rotate_update)(NULL);
                CALL(canvas_rotate_hide)(NULL);
                CALL(canvas_rotate_free)(NULL);
                break;
            }
            gtk_side_wait(w.win, 30);
            g_string_append_c(s, '\n');
            state(&w, s);
            label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_truncate(s, 0);
        }
        g_string_free(s, TRUE);
        CALL(canvas_rotate_free)(w.rot);
        gtk_window_destroy(GTK_WINDOW(w.win));
        gtk_side_wait(NULL, 20);
        g_ptr_array_unref(w.page->selection);
        g_free(w.page->dir);
        g_free(w.page);
        canvas_doc_free(w.doc);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "canvas_rotate", run);
}
