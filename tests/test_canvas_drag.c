/* Unit tests of canvas_drag (rust/lookin/src/canvas/canvas_drag.rs): a
 * point of a line removed; the tools on a press (a shape drawn, a pencil
 * stroke, a text box, a table, the eraser); a block moved by its body or
 * grip, resized by a handle, a click on a selected block, a locked block
 * kept in place; the turn handle; a press on the empty page (a band
 * pending, a double click: a text box, a click: deselects); the pointer
 * kept; files dropped. The controllers' signals are emitted (the drag's
 * moves are relative to its start). Needs a display: skipped without
 * one. */
#include "display_test.h"

#include "canvas/canvas_drag.h"
#include "canvas/canvas_draw.h"
#include "canvas/canvas_geometry.h"
#include "canvas_page_test.h"

static GObject* controller(PageTest* t, GType type, guint button) {
    GListModel* list = gtk_widget_observe_controllers(t->page->surface);
    GObject* found = NULL;
    for (guint i = 0; i < g_list_model_get_n_items(list) && found == NULL; i++) {
        GObject* c = g_list_model_get_item(list, i);
        if (G_TYPE_CHECK_INSTANCE_TYPE(c, type) &&
            (!GTK_IS_GESTURE_SINGLE(c) || gtk_gesture_single_get_button(GTK_GESTURE_SINGLE(c)) == button)) {
            found = c;
        }
        g_object_unref(c);
    }
    g_object_unref(list);
    g_assert_nonnull(found);
    return found;
}

static GObject* drag_gesture(PageTest* t) {
    return controller(t, GTK_TYPE_GESTURE_DRAG, GDK_BUTTON_PRIMARY);
}

static void begin(PageTest* t, gdouble x, gdouble y) {
    g_signal_emit_by_name(drag_gesture(t), "drag-begin", x, y);
}

static void update(PageTest* t, gdouble dx, gdouble dy) {
    g_signal_emit_by_name(drag_gesture(t), "drag-update", dx, dy);
}

static void end(PageTest* t, gdouble dx, gdouble dy) {
    g_signal_emit_by_name(drag_gesture(t), "drag-end", dx, dy);
    page_test_run(20);
}

static void pressed(PageTest* t, gint n, gdouble x, gdouble y) {
    /* The click gesture of the drag (button 1), not the menu's */
    GObject* click = controller(t, GTK_TYPE_GESTURE_CLICK, GDK_BUTTON_PRIMARY);
    g_assert_cmpint(gtk_event_controller_get_propagation_phase(GTK_EVENT_CONTROLLER(click)), ==, GTK_PHASE_CAPTURE);
    g_signal_emit_by_name(click, "pressed", n, x, y);
    page_test_run(20);
}

static CanvasItem* item(PageTest* t, guint i) {
    CanvasItem* items[32];
    guint n = page_test_items(t, items, 32);
    g_assert_cmpuint(i, <, n);
    return items[i];
}

static guint n_items(PageTest* t) {
    CanvasItem* items[32];
    return page_test_items(t, items, 32);
}

/* The centre of w on the surface */
static void centre(PageTest* t, GtkWidget* w, gdouble* x, gdouble* y) {
    graphene_point_t in = GRAPHENE_POINT_INIT(gtk_widget_get_width(w) / 2.0f, gtk_widget_get_height(w) / 2.0f), out;
    g_assert_true(gtk_widget_compute_point(w, t->page->surface, &in, &out));
    *x = out.x;
    *y = out.y;
}

static GtkWidget* side_handle(GtkWidget* w, gint want_sx, gint want_sy) {
    gint sx, sy;
    if (canvas_item_resize_side(w, &sx, &sy) && sx == want_sx && sy == want_sy) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = side_handle(c, want_sx, want_sy);
        if (f != NULL) return f;
    }
    return NULL;
}

static GtkWidget* grip_of(GtkWidget* w) {
    if (g_object_get_data(G_OBJECT(w), "canvas-grip") != NULL) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = grip_of(c);
        if (f != NULL) return f;
    }
    return NULL;
}

/* it the only block selected (canvas_page_select_alone() selects groups
 * only) */
static void select_only(CanvasPage* p, CanvasItem* it) {
    canvas_page_selection_clear(p);
    canvas_item_select(it);
}

/* 0: a rectangle, 1: an ellipse (far apart), 2: a text box, 3: a line of
 * four points, 4: a locked rectangle */
static void open_page(PageTest* t) {
    CanvasDoc* doc = canvas_doc_new();
    canvas_doc_add_shape(doc, 100, 100, 80, 60, CANVAS_SHAPE_RECT);
    canvas_doc_add_shape(doc, 500, 100, 60, 60, CANVAS_SHAPE_ELLIPSE);
    canvas_doc_add_text(doc, 100, 400, 200, "Hello");
    CanvasBlock* line = canvas_doc_add_shape(doc, 400, 300, 120, 120, CANVAS_SHAPE_LINE);
    static const CanvasPoint PTS[] = {{16, 16}, {40, 100}, {80, 20}, {104, 104}};
    g_array_append_vals(line->points, PTS, 4);
    CanvasBlock* locked = canvas_doc_add_shape(doc, 600, 400, 50, 50, CANVAS_SHAPE_RECT);
    locked->locked = TRUE;
    page_test_open(t, doc);
    t->page->snap_grid = FALSE;
}

static void test_remove_point(void) {
    if (no_display()) return;
    PageTest t;
    open_page(&t);
    CanvasPage* p = t.page;
    CanvasItem* line = item(&t, 3);
    /* Not selected alone: no */
    canvas_page_selection_clear(p);
    g_assert_false(canvas_drag_remove_point(p, line, 1));
    select_only(p, line);
    canvas_page_select_toggle(p, item(&t, 0));
    g_assert_false(canvas_drag_remove_point(p, line, 1));
    /* Alone: a middle point goes, with undo */
    select_only(p, line);
    line->active_point = 2;
    g_assert_false(canvas_history_can_undo(p->history));
    g_assert_true(canvas_drag_remove_point(p, line, 1));
    g_assert_cmpuint(line->points->len, ==, 3);
    g_assert_cmpint(line->active_point, ==, -1);
    g_assert_true(canvas_history_can_undo(p->history));
    g_assert_true(p->dirty);
    /* Not the ends, not past them */
    g_assert_false(canvas_drag_remove_point(p, line, 0));
    g_assert_false(canvas_drag_remove_point(p, line, 2));
    g_assert_false(canvas_drag_remove_point(p, line, 7));
    g_assert_cmpuint(line->points->len, ==, 3);
    /* Locked: no */
    canvas_item_set_locked(line, TRUE);
    g_assert_false(canvas_drag_remove_point(p, line, 1));
    canvas_item_set_locked(line, FALSE);
    /* Not a line: no */
    select_only(p, item(&t, 0));
    g_assert_false(canvas_drag_remove_point(p, item(&t, 0), 1));
    /* Undone: the point back */
    canvas_page_undo(p, FALSE);
    line = item(&t, 3);
    g_assert_cmpuint(line->points->len, ==, 4);
    page_test_close(&t);
}

static void test_tools(void) {
    if (no_display()) return;
    PageTest t;
    open_page(&t);
    CanvasPage* p = t.page;
    /* A rectangle: drawn from the press; a click gives the default size,
     * then Select and the shape selected */
    canvas_page_set_tool(p, CANVAS_TOOL_RECT);
    begin(&t, 250, 220);
    g_assert_nonnull(p->draw_item);
    g_assert_cmpuint(n_items(&t), ==, 6);
    CanvasItem* it = item(&t, 5);
    g_assert_true(p->draw_item == it);
    g_assert_cmpint(it->shape_type, ==, CANVAS_SHAPE_RECT);
    end(&t, 0, 0);
    g_assert_null(p->draw_item);
    g_assert_cmpint(p->tool, ==, CANVAS_TOOL_SELECT);
    g_assert_cmpint(it->x, ==, 250);
    g_assert_cmpint(it->y, ==, 220);
    g_assert_cmpint(it->w, ==, 160);
    g_assert_cmpint(it->h, ==, 100);
    g_assert_true(gtk_root_get_focus(GTK_ROOT(t.win)) == it->frame);
    g_assert_true(p->dirty);
    /* An arrow from a block: bound to it */
    canvas_page_set_tool(p, CANVAS_TOOL_ARROW);
    begin(&t, 140, 130);
    it = p->draw_item;
    g_assert_cmpint(it->shape_type, ==, CANVAS_SHAPE_ARROW);
    end(&t, 0, 0);
    g_assert_cmpint(it->start_id, ==, item(&t, 0)->id);
    /* The pencil: a point at the press, the tool kept */
    canvas_page_set_tool(p, CANVAS_TOOL_PENCIL);
    begin(&t, 30, 40);
    it = p->draw_item;
    g_assert_cmpint(it->shape_type, ==, CANVAS_SHAPE_FREEHAND);
    g_assert_cmpuint(it->points->len, ==, 1);
    end(&t, 0, 0);
    g_assert_cmpint(p->tool, ==, CANVAS_TOOL_PENCIL);
    g_assert_cmpuint(it->points->len, ==, 2);
    /* Text box and table at the press, Select back */
    guint n = n_items(&t);
    canvas_page_set_tool(p, CANVAS_TOOL_TEXT);
    begin(&t, 33, 500);
    g_assert_cmpint(p->tool, ==, CANVAS_TOOL_SELECT);
    g_assert_cmpuint(n_items(&t), ==, n + 1);
    it = item(&t, n);
    g_assert_cmpint(it->kind, ==, CANVAS_BLOCK_TEXT);
    g_assert_cmpint(it->x, ==, 33);
    g_assert_cmpint(it->y, ==, 500);
    end(&t, 0, 0);
    canvas_page_set_tool(p, CANVAS_TOOL_TABLE);
    begin(&t, 700, 40);
    g_assert_cmpint(p->tool, ==, CANVAS_TOOL_SELECT);
    it = item(&t, n + 1);
    g_assert_cmpint(it->kind, ==, CANVAS_BLOCK_TABLE);
    g_assert_cmpint(it->x, ==, 700);
    CanvasDoc* doc = page_test_doc(&t);
    CanvasBlock* table = g_ptr_array_index(doc->blocks, n + 1);
    g_assert_cmpint(table->table_rows, ==, 3);
    g_assert_cmpint(table->table_cols, ==, 3);
    canvas_doc_free(doc);
    end(&t, 0, 0);
    /* The eraser: the block under the press; not a locked one */
    n = n_items(&t);
    canvas_page_set_tool(p, CANVAS_TOOL_ERASER);
    begin(&t, 520, 130);
    g_assert_true(p->erasing);
    g_assert_cmpuint(n_items(&t), ==, n - 1);
    begin(&t, 620, 420);
    g_assert_cmpuint(n_items(&t), ==, n - 1);
    begin(&t, 5, 590);
    g_assert_cmpuint(n_items(&t), ==, n - 1);
    end(&t, 0, 0);
    g_assert_false(p->erasing);
    g_assert_cmpint(p->tool, ==, CANVAS_TOOL_ERASER);
    /* No note: the tools do nothing */
    canvas_page_set_tool(p, CANVAS_TOOL_RECT);
    gchar* dir = p->dir;
    p->dir = NULL;
    begin(&t, 250, 220);
    g_assert_null(p->draw_item);
    end(&t, 0, 0);
    p->dir = dir;
    g_assert_cmpuint(n_items(&t), ==, n - 1);
    page_test_close(&t);
}

static void test_move(void) {
    if (no_display()) return;
    PageTest t;
    open_page(&t);
    CanvasPage* p = t.page;
    CanvasItem* rect = item(&t, 0);
    CanvasItem* ell = item(&t, 1);
    /* A shape moved by its body, the selection along */
    canvas_item_select(ell);
    canvas_page_select_toggle(p, rect);
    begin(&t, 140, 130);
    g_assert_true(p->drag_item == rect);
    g_assert_false(p->drag_resize);
    update(&t, 30, -20);
    g_assert_cmpint(rect->x, ==, 130);
    g_assert_cmpint(rect->y, ==, 80);
    g_assert_cmpint(ell->x, ==, 530);
    g_assert_cmpint(ell->y, ==, 80);
    /* At the page edge: the blocks keep their places */
    update(&t, -500, -300);
    g_assert_cmpint(rect->x, ==, 0);
    g_assert_cmpint(rect->y, ==, 0);
    g_assert_cmpint(ell->x, ==, 400);
    g_assert_cmpint(ell->y, ==, 0);
    update(&t, 30, -20);
    end(&t, 30, -20);
    g_assert_null(p->drag_item);
    g_assert_true(canvas_history_can_undo(p->history));
    canvas_page_undo(p, FALSE);
    page_test_run(50);
    rect = item(&t, 0);
    ell = item(&t, 1);
    g_assert_cmpint(rect->x, ==, 100);
    /* Snapped to the grid when it is on */
    p->snap_grid = TRUE;
    canvas_item_select(rect);
    begin(&t, 140, 130);
    g_assert_true(p->drag_item == rect);
    update(&t, 45, 3);
    g_assert_cmpint(rect->x, ==, 144);
    end(&t, 45, 3);
    p->snap_grid = FALSE;
    /* A click on a selected block, no move: that block alone */
    canvas_item_select(rect);
    canvas_page_select_toggle(p, ell);
    canvas_item_select(ell);
    begin(&t, ell->x + 30, ell->y + 30);
    end(&t, 0, 0);
    GPtrArray* sel = canvas_page_selected(p);
    g_assert_cmpuint(sel->len, ==, 1);
    g_assert_true(g_ptr_array_index(sel, 0) == ell);
    g_ptr_array_unref(sel);
    /* A text box: by its grip, not its text */
    CanvasItem* text = item(&t, 2);
    gdouble gx, gy;
    centre(&t, grip_of(text->frame), &gx, &gy);
    begin(&t, gx, gy);
    g_assert_true(p->drag_item == text);
    /* (up to y 200: no edge nor centre of another block within the snap
     * distance, whatever the text's height in the fonts installed) */
    update(&t, 24, -200);
    end(&t, 24, -200);
    g_assert_cmpint(text->x, ==, 124);
    g_assert_cmpint(text->y, ==, 200);
    begin(&t, text->x + 50, text->y + 30);
    g_assert_null(p->drag_item);
    end(&t, 0, 0);
    /* A locked block: selected, not moved */
    CanvasItem* locked = item(&t, 4);
    begin(&t, 620, 420);
    g_assert_null(p->drag_item);
    g_assert_true(gtk_root_get_focus(GTK_ROOT(t.win)) == locked->frame);
    end(&t, 0, 0);
    g_assert_cmpint(locked->x, ==, 600);
    page_test_close(&t);
}

static void test_resize(void) {
    if (no_display()) return;
    PageTest t;
    open_page(&t);
    CanvasPage* p = t.page;
    CanvasItem* rect = item(&t, 0);
    canvas_item_select(rect);
    page_test_run(50);
    /* The bottom-right corner: bigger */
    gdouble hx, hy;
    centre(&t, side_handle(rect->frame, 1, 1), &hx, &hy);
    begin(&t, hx, hy);
    g_assert_true(p->drag_resize);
    update(&t, 20, 10);
    g_assert_cmpint(rect->x, ==, 100);
    g_assert_cmpint(rect->w, ==, 100);
    g_assert_cmpint(rect->h, ==, 70);
    end(&t, 20, 10);
    g_assert_true(canvas_history_can_undo(p->history));
    /* The top-left one: the bottom-right kept, stopped at the page edge */
    centre(&t, side_handle(rect->frame, -1, -1), &hx, &hy);
    begin(&t, hx, hy);
    update(&t, -150, -30);
    g_assert_cmpint(rect->x, ==, 0);
    g_assert_cmpint(rect->w, ==, 200);
    g_assert_cmpint(rect->y, ==, 70);
    g_assert_cmpint(rect->h, ==, 100);
    /* Not below the smallest size */
    update(&t, 400, 400);
    g_assert_cmpint(rect->w, ==, MIN_SHAPE_SIZE);
    g_assert_cmpint(rect->h, ==, MIN_SHAPE_SIZE);
    end(&t, 400, 400);
    /* A text box: its width, at least MIN_TEXT_WIDTH */
    CanvasItem* text = item(&t, 2);
    canvas_item_select(text);
    page_test_run(50);
    centre(&t, side_handle(text->frame, 1, 1), &hx, &hy);
    begin(&t, hx, hy);
    g_assert_true(p->drag_resize);
    update(&t, 40, 25);
    g_assert_cmpint(text->w, ==, 240);
    update(&t, -500, 0);
    g_assert_cmpint(text->w, ==, MIN_TEXT_WIDTH);
    end(&t, -500, 0);
    page_test_close(&t);
}

static void test_points_and_turn(void) {
    if (no_display()) return;
    PageTest t;
    open_page(&t);
    CanvasPage* p = t.page;
    CanvasItem* line = item(&t, 3);
    select_only(p, line);
    canvas_item_select(line);
    /* A point dragged: moved, active, its end let go */
    const CanvasPoint* pt = &g_array_index(line->points, CanvasPoint, 2);
    gdouble px = line->x + pt->x, py = line->y + pt->y;
    begin(&t, px, py);
    g_assert_true(p->drag_item == line);
    g_assert_cmpint(p->drag_point, ==, 2);
    update(&t, 10, 30);
    GArray* now = canvas_draw_get_points(line);
    g_assert_cmpfloat_with_epsilon(g_array_index(now, CanvasPoint, 2).x, px + 10, 1e-6);
    g_assert_cmpfloat_with_epsilon(g_array_index(now, CanvasPoint, 2).y, py + 30, 1e-6);
    g_array_unref(now);
    end(&t, 10, 30);
    g_assert_cmpint(line->active_point, ==, 2);
    g_assert_null(p->drag_item);
    g_assert_true(canvas_history_can_undo(p->history));
    /* A segment middle clicked, no drag: no new point */
    now = canvas_draw_get_points(line);
    const CanvasPoint* a = &g_array_index(now, CanvasPoint, 0);
    const CanvasPoint* b = &g_array_index(now, CanvasPoint, 1);
    gdouble mx = (a->x + b->x) / 2, my = (a->y + b->y) / 2;
    g_array_unref(now);
    begin(&t, mx, my);
    g_assert_true(p->drag_point_added);
    g_assert_cmpuint(line->points->len, ==, 5);
    end(&t, 0, 0);
    g_assert_cmpuint(line->points->len, ==, 4);
    g_assert_cmpint(line->active_point, ==, -1);
    /* Dragged: a new point */
    begin(&t, mx, my);
    update(&t, -5, 5);
    end(&t, -5, 5);
    g_assert_cmpuint(line->points->len, ==, 5);
    g_assert_cmpint(line->active_point, ==, 1);
    /* A double click on a middle point removes it */
    now = canvas_draw_get_points(line);
    pt = &g_array_index(now, CanvasPoint, 1);
    pressed(&t, 2, pt->x, pt->y);
    g_array_unref(now);
    g_assert_cmpuint(line->points->len, ==, 4);
    g_assert_true(p->press_taken);
    begin(&t, 0, 0); /* that press: left alone */
    g_assert_false(p->press_taken);
    g_assert_null(p->drag_item);
    /* The turn handle of the selected shape */
    CanvasItem* rect = item(&t, 0);
    canvas_item_select(rect);
    page_test_run(50);
    gdouble hx = rect->x + rect->w / 2.0, hy = rect->y - 18.0;
    begin(&t, hx, hy);
    g_assert_true(p->drag_rotate);
    g_assert_true(p->drag_item == rect);
    end(&t, 0, 0);
    g_assert_false(p->drag_rotate);
    g_assert_null(p->drag_item);
    page_test_close(&t);
}

static void test_page_clicks(void) {
    if (no_display()) return;
    PageTest t;
    open_page(&t);
    CanvasPage* p = t.page;
    /* A press on the empty page: a band may follow */
    canvas_item_select(item(&t, 0));
    pressed(&t, 1, 300, 30);
    GPtrArray* sel = canvas_page_selected(p);
    g_assert_cmpuint(sel->len, ==, 0);
    g_ptr_array_unref(sel);
    begin(&t, 300, 30);
    g_assert_true(p->band_pending);
    g_assert_cmpfloat(p->band_x0, ==, 300);
    end(&t, 0, 0);
    g_assert_false(p->band_pending);
    g_assert_null(p->band);
    /* A double click: a new text box there */
    guint n = n_items(&t);
    pressed(&t, 2, 310, 40);
    g_assert_true(p->press_taken);
    g_assert_cmpuint(n_items(&t), ==, n + 1);
    CanvasItem* it = item(&t, n);
    g_assert_cmpint(it->kind, ==, CANVAS_BLOCK_TEXT);
    g_assert_cmpint(it->x, ==, 310);
    g_assert_cmpint(it->y, ==, 40);
    begin(&t, 310, 40);
    g_assert_false(p->band_pending);
    end(&t, 0, 0);
    /* Another tool: the clicks are its own */
    canvas_page_set_tool(p, CANVAS_TOOL_ELLIPSE);
    pressed(&t, 2, 310, 200);
    g_assert_cmpuint(n_items(&t), ==, n + 1);
    canvas_page_set_tool(p, CANVAS_TOOL_SELECT);
    /* No note: nothing */
    gchar* dir = p->dir;
    p->dir = NULL;
    pressed(&t, 2, 310, 200);
    begin(&t, 310, 200);
    g_assert_false(p->band_pending);
    end(&t, 0, 0);
    p->dir = dir;
    g_assert_cmpuint(n_items(&t), ==, n + 1);
    /* The pointer over the page, then gone */
    GObject* motion = controller(&t, GTK_TYPE_EVENT_CONTROLLER_MOTION, 0);
    g_signal_emit_by_name(motion, "motion", 123.5, 45.25);
    g_assert_true(p->pointer_in);
    g_assert_cmpfloat(p->pointer_x, ==, 123.5);
    g_assert_cmpfloat(p->pointer_y, ==, 45.25);
    g_signal_emit_by_name(motion, "leave");
    g_assert_false(p->pointer_in);
    /* Files dropped: the pictures, offset from each other */
    gchar* png = g_build_filename(t.base, "drop.png", NULL);
    page_test_png(png, 30, 20, 0x00ff00ff);
    GSList* files = g_slist_append(NULL, g_file_new_for_path(png));
    files = g_slist_append(files, g_file_new_for_path(png));
    GValue v = G_VALUE_INIT;
    g_value_init(&v, GDK_TYPE_FILE_LIST);
    g_value_take_boxed(&v, gdk_file_list_new_from_list(files));
    g_slist_free_full(files, g_object_unref);
    gboolean ret = FALSE;
    g_signal_emit_by_name(controller(&t, GTK_TYPE_DROP_TARGET, 0), "drop", &v, 70.7, 80.2, &ret);
    g_value_unset(&v);
    g_assert_true(ret);
    g_assert_cmpuint(n_items(&t), ==, n + 3);
    it = item(&t, n + 1);
    g_assert_cmpint(it->kind, ==, CANVAS_BLOCK_IMAGE);
    g_assert_cmpint(it->x, ==, 70);
    g_assert_cmpint(it->y, ==, 80);
    it = item(&t, n + 2);
    g_assert_cmpint(it->x, ==, 70 + CANVAS_NEW_OFFSET);
    g_assert_cmpint(it->y, ==, 80 + CANVAS_NEW_OFFSET);
    g_free(png);
    page_test_close(&t);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/canvas_drag/remove_point", test_remove_point);
    g_test_add_func("/canvas_drag/tools", test_tools);
    g_test_add_func("/canvas_drag/move", test_move);
    g_test_add_func("/canvas_drag/resize", test_resize);
    g_test_add_func("/canvas_drag/points_and_turn", test_points_and_turn);
    g_test_add_func("/canvas_drag/page_clicks", test_page_clicks);
    return g_test_run();
}
