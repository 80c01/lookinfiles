/* Unit tests of canvas_draw (rust/lookin/src/canvas/canvas_draw.rs): a shape
 * dragged out (shift: square, or a line at 45 degrees), a pencil stroke
 * point by point, the end of a drag (a click gives the default size, the
 * points made relative to the block), the points and ends of a line as
 * drawn, new points given; the frame placed. Needs a display (the frame on
 * a GtkFixed): skipped without one. */
#include "canvas/canvas_draw.h"
#include "display_test.h"

typedef struct {
    CanvasItem it;
    GtkWidget* fixed;
} Item;

static void item_init(Item* x, CanvasBlockKind kind, CanvasShapeType shape) {
    memset(x, 0, sizeof *x);
    x->it.kind = kind;
    x->it.shape_type = shape;
    x->it.active_point = -1;
    x->fixed = g_object_ref_sink(gtk_fixed_new());
    x->it.frame = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    x->it.content = gtk_drawing_area_new();
    gtk_box_append(GTK_BOX(x->it.frame), x->it.content);
    gtk_fixed_put(GTK_FIXED(x->fixed), x->it.frame, 0, 0);
}

static void item_clear(Item* x) {
    if (x->it.points != NULL) g_array_unref(x->it.points);
    g_object_unref(x->fixed);
}

static void assert_box(const CanvasItem* it, gint x, gint y, gint w, gint h) {
    g_assert_cmpint(it->x, ==, x);
    g_assert_cmpint(it->y, ==, y);
    g_assert_cmpint(it->w, ==, w);
    g_assert_cmpint(it->h, ==, h);
}

static void assert_point(const GArray* a, guint i, gdouble x, gdouble y) {
    g_assert_nonnull(a);
    g_assert_cmpuint(i, <, a->len);
    g_assert_cmpfloat_with_epsilon(g_array_index(a, CanvasPoint, i).x, x, 1e-9);
    g_assert_cmpfloat_with_epsilon(g_array_index(a, CanvasPoint, i).y, y, 1e-9);
}

static void assert_placed(Item* x) {
    /* (gtk_fixed_get_child_position() gives 0 here) */
    gfloat fx = -1, fy = -1;
    gsk_transform_to_translate(gtk_fixed_get_child_transform(GTK_FIXED(x->fixed), x->it.frame), &fx, &fy);
    g_assert_cmpfloat(fx, ==, x->it.x);
    g_assert_cmpfloat(fy, ==, x->it.y);
    gint w, h;
    gtk_widget_get_size_request(x->it.content, &w, &h);
    g_assert_cmpint(w, ==, x->it.w);
    g_assert_cmpint(h, ==, x->it.h);
}

static void test_box(void) {
    if (no_display()) return;
    Item x;
    item_init(&x, CANVAS_BLOCK_SHAPE, CANVAS_SHAPE_RECT);
    /* Dragged up and left: the box between both points */
    canvas_draw_update(&x.it, 300, 200, 100, 150, FALSE);
    assert_box(&x.it, 100, 150, 200, 50);
    assert_placed(&x);
    /* Shift: a square */
    canvas_draw_update(&x.it, 100, 100, 160, 300, TRUE);
    g_assert_cmpint(x.it.w, ==, x.it.h);
    assert_placed(&x);
    /* A click: the default size */
    canvas_draw_update(&x.it, 50, 60, 53, 64, FALSE);
    canvas_draw_finish(&x.it);
    assert_box(&x.it, 50, 60, 160, 100);
    assert_placed(&x);
    /* Small but dragged: 16 at least */
    canvas_draw_update(&x.it, 50, 60, 58, 64, FALSE);
    canvas_draw_finish(&x.it);
    assert_box(&x.it, 50, 60, 16, 16);
    canvas_draw_update(&x.it, 50, 60, 54, 90, FALSE);
    canvas_draw_finish(&x.it);
    assert_box(&x.it, 50, 60, 16, 30);
    /* Not a line */
    g_assert_false(canvas_draw_is_line(&x.it));
    gdouble a, b, c, d;
    g_assert_false(canvas_draw_get_ends(&x.it, &a, &b, &c, &d));
    g_assert_null(canvas_draw_get_points(&x.it));
    item_clear(&x);
    /* A text box or NULL: nothing */
    item_init(&x, CANVAS_BLOCK_TEXT, CANVAS_SHAPE_LINE);
    x.it.x = 7;
    canvas_draw_update(&x.it, 0, 0, 100, 100, FALSE);
    canvas_draw_add_point(&x.it, 3, 3);
    canvas_draw_finish(&x.it);
    g_assert_cmpint(x.it.x, ==, 7);
    g_assert_null(x.it.points);
    g_assert_false(canvas_draw_is_line(&x.it));
    canvas_draw_update(NULL, 0, 0, 1, 1, FALSE);
    canvas_draw_add_point(NULL, 0, 0);
    canvas_draw_finish(NULL);
    g_assert_false(canvas_draw_is_line(NULL));
    g_assert_null(canvas_draw_get_points(NULL));
    canvas_draw_set_points(NULL, NULL);
    item_clear(&x);
}

static void test_line(void) {
    if (no_display()) return;
    Item x;
    item_init(&x, CANVAS_BLOCK_SHAPE, CANVAS_SHAPE_ARROW);
    g_assert_true(canvas_draw_is_line(&x.it));
    /* Two points, the block around them 16 away */
    canvas_draw_update(&x.it, 100.5, 200.25, 300.75, 250, FALSE);
    g_assert_cmpuint(x.it.points->len, ==, 2);
    assert_point(x.it.points, 0, 100.5, 200.25);
    assert_point(x.it.points, 1, 300.75, 250);
    assert_box(&x.it, 84, 184, 201 + 32, 50 + 32);
    assert_placed(&x);
    /* Shift: turned to 45 degrees */
    canvas_draw_update(&x.it, 100, 100, 200, 190, TRUE);
    const CanvasPoint* e = &g_array_index(x.it.points, CanvasPoint, 1);
    g_assert_cmpfloat_with_epsilon(e->x - 100, e->y - 100, 1e-6);
    /* Released: points relative to the block; page points read back */
    canvas_draw_update(&x.it, 100, 200, 300, 260, FALSE);
    canvas_draw_finish(&x.it);
    assert_box(&x.it, 84, 184, 232, 92);
    assert_point(x.it.points, 0, 16, 16);
    assert_point(x.it.points, 1, 216, 76);
    GArray* p = canvas_draw_get_points(&x.it);
    assert_point(p, 0, 100, 200);
    assert_point(p, 1, 300, 260);
    g_array_unref(p);
    gdouble a, b, c, d;
    g_assert_true(canvas_draw_get_ends(&x.it, &a, &b, &c, &d));
    g_assert_cmpfloat_with_epsilon(a, 100, 1e-9);
    g_assert_cmpfloat_with_epsilon(b, 200, 1e-9);
    g_assert_cmpfloat_with_epsilon(c, 300, 1e-9);
    g_assert_cmpfloat_with_epsilon(d, 260, 1e-9);
    /* A click: 160 long to the right */
    canvas_draw_update(&x.it, 40, 50, 43, 53, FALSE);
    canvas_draw_finish(&x.it);
    p = canvas_draw_get_points(&x.it);
    assert_point(p, 0, 40, 50);
    assert_point(p, 1, 200, 50);
    g_array_unref(p);
    /* (the curve's samples fall a hair above 50) */
    assert_box(&x.it, 24, 33, 192, 34);
    /* New points: three, the block around the curve through them */
    static const CanvasPoint NEW[] = {{110, 120}, {150, 180}, {190, 120}};
    GArray* pts = g_array_new(FALSE, FALSE, sizeof(CanvasPoint));
    g_array_append_vals(pts, NEW, 1);
    canvas_draw_set_points(&x.it, pts); /* fewer than two: nothing */
    g_assert_cmpint(x.it.x, ==, 24);
    g_array_append_vals(pts, NEW + 1, 2);
    canvas_draw_set_points(&x.it, pts);
    g_assert_cmpuint(x.it.points->len, ==, 3);
    g_assert_cmpint(x.it.x, ==, 110 - 16);
    g_assert_cmpint(x.it.y, <=, 120 - 16);
    /* Kept relative to the block */
    assert_point(x.it.points, 0, 110 - x.it.x, 120 - x.it.y);
    assert_point(x.it.points, 2, 190 - x.it.x, 120 - x.it.y);
    p = canvas_draw_get_points(&x.it);
    for (guint i = 0; i < 3; i++) assert_point(p, i, NEW[i].x, NEW[i].y);
    g_array_unref(p);
    /* The ends: the first and the last point */
    g_assert_true(canvas_draw_get_ends(&x.it, &a, &b, &c, &d));
    g_assert_cmpfloat_with_epsilon(a, 110, 1e-6);
    g_assert_cmpfloat_with_epsilon(c, 190, 1e-6);
    g_assert_cmpfloat_with_epsilon(d, 120, 1e-6);
    g_array_unref(pts);
    /* A single point: no points, no ends */
    GArray* keep = x.it.points;
    x.it.points = g_array_new(FALSE, FALSE, sizeof(CanvasPoint));
    g_array_append_vals(x.it.points, NEW, 1);
    g_assert_null(canvas_draw_get_points(&x.it));
    g_assert_false(canvas_draw_get_ends(&x.it, &a, &b, &c, &d));
    g_array_unref(x.it.points);
    x.it.points = keep;
    /* The frame kept on the page (x clamped to 0) */
    canvas_draw_update(&x.it, -50, 30, 100, 100, FALSE);
    g_assert_cmpint(x.it.x, ==, 0);
    assert_placed(&x);
    item_clear(&x);
}

static void test_pencil(void) {
    if (no_display()) return;
    Item x;
    item_init(&x, CANVAS_BLOCK_SHAPE, CANVAS_SHAPE_FREEHAND);
    g_assert_false(canvas_draw_is_line(&x.it));
    canvas_draw_add_point(&x.it, 100, 100);
    canvas_draw_add_point(&x.it, 101, 101); /* closer than 2: dropped */
    g_assert_cmpuint(x.it.points->len, ==, 1);
    canvas_draw_add_point(&x.it, 102, 100);
    canvas_draw_add_point(&x.it, 150.5, 180.5);
    canvas_draw_add_point(&x.it, 90.5, 130);
    g_assert_cmpuint(x.it.points->len, ==, 4);
    /* The box of the points (no curve), 16 away */
    assert_box(&x.it, 90 - 16, 100 - 16, 61 + 32, 81 + 32);
    assert_placed(&x);
    canvas_draw_finish(&x.it);
    assert_point(x.it.points, 0, 100 - 74, 100 - 84);
    assert_point(x.it.points, 3, 90.5 - 74, 130 - 84);
    g_assert_null(canvas_draw_get_points(&x.it));
    item_clear(&x);
    /* A single point: a dot of two */
    item_init(&x, CANVAS_BLOCK_SHAPE, CANVAS_SHAPE_FREEHAND);
    canvas_draw_add_point(&x.it, 30, 40);
    canvas_draw_finish(&x.it);
    g_assert_cmpuint(x.it.points->len, ==, 2);
    assert_point(x.it.points, 0, 16, 16);
    assert_point(x.it.points, 1, 16, 16);
    assert_box(&x.it, 14, 24, 32, 32);
    item_clear(&x);
    /* No points: finish does nothing */
    item_init(&x, CANVAS_BLOCK_SHAPE, CANVAS_SHAPE_LINE);
    x.it.w = 5;
    canvas_draw_finish(&x.it);
    g_assert_cmpint(x.it.w, ==, 5);
    item_clear(&x);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/canvas_draw/box", test_box);
    g_test_add_func("/canvas_draw/line", test_line);
    g_test_add_func("/canvas_draw/pencil", test_pencil);
    return g_test_run();
}
