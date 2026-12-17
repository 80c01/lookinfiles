/* Unit tests of canvas_line (rust/lookin/src/canvas/canvas_line.rs): a line
 * picked on its stroke only (wider for a thick stroke), the handles of its
 * points and of the middles of its segments (a point wins over a middle,
 * short segments have none), a point inserted in the middle of a segment
 * or removed (not an end), the pointer cursor over it, the pick of a page
 * surface going through a line to what is under it. Needs a display (the
 * frames on a GtkFixed): skipped without one. */
#include "canvas/canvas_line.h"
#include "canvas/canvas_draw.h"
#include "canvas/canvas_geometry.h"
#include "display_test.h"

#include <math.h>

typedef struct {
    CanvasItem it;
} Item;

static void item_init(Item* x, GtkWidget* fixed, CanvasShapeType shape, const gdouble* xy, guint n) {
    memset(x, 0, sizeof *x);
    x->it.kind = CANVAS_BLOCK_SHAPE;
    x->it.shape_type = CANVAS_SHAPE_LINE;
    x->it.active_point = -1;
    x->it.stroke_width = 2;
    x->it.frame = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_widget_set_focusable(x->it.frame, TRUE);
    x->it.content = gtk_drawing_area_new();
    gtk_widget_set_vexpand(x->it.content, TRUE);
    gtk_box_append(GTK_BOX(x->it.frame), x->it.content);
    g_object_set_data(G_OBJECT(x->it.frame), ITEM_KEY, &x->it);
    gtk_fixed_put(GTK_FIXED(fixed), x->it.frame, 0, 0);
    GArray* pts = g_array_new(FALSE, FALSE, sizeof(CanvasPoint));
    g_array_append_vals(pts, xy, n);
    canvas_draw_set_points(&x->it, pts);
    g_array_unref(pts);
    x->it.shape_type = shape;
}

static void item_clear(Item* x) {
    if (x->it.points != NULL) g_array_unref(x->it.points);
}

/* The points of the line, in page coordinates */
static void assert_points(Item* x, const gdouble* xy, guint n) {
    GArray* pts = canvas_draw_get_points(&x->it);
    g_assert_nonnull(pts);
    g_assert_cmpuint(pts->len, ==, n);
    for (guint i = 0; i < n; i++) {
        g_assert_cmpfloat_with_epsilon(g_array_index(pts, CanvasPoint, i).x, xy[2 * i], 1e-6);
        g_assert_cmpfloat_with_epsilon(g_array_index(pts, CanvasPoint, i).y, xy[2 * i + 1], 1e-6);
    }
    g_array_unref(pts);
}

static const gchar* cursor_of(Item* x) {
    GdkCursor* c = gtk_widget_get_cursor(x->it.content);
    return c != NULL ? gdk_cursor_get_name(c) : NULL;
}

static void test_hits(void) {
    if (no_display()) return;
    GtkWidget* fixed = g_object_ref_sink(gtk_fixed_new());
    static const gdouble XY[] = {100, 100, 300, 100};
    Item x;
    item_init(&x, fixed, CANVAS_SHAPE_LINE, XY, 2);
    g_assert_true(canvas_line_hits(&x.it, 200, 100));
    g_assert_true(canvas_line_hits(&x.it, 200, 107.9));
    /* Room of 8 for a thin stroke, of width / 2 + 6 for a thick one */
    g_assert_false(canvas_line_hits(&x.it, 200, 108.5));
    x.it.stroke_width = 12;
    g_assert_true(canvas_line_hits(&x.it, 200, 111.5));
    g_assert_false(canvas_line_hits(&x.it, 200, 112.5));
    /* Past an end */
    g_assert_false(canvas_line_hits(&x.it, 320, 100));
    /* Not a line */
    g_assert_false(canvas_line_hits(NULL, 200, 100));
    x.it.shape_type = CANVAS_SHAPE_RECT;
    g_assert_false(canvas_line_hits(&x.it, 200, 100));
    item_clear(&x);
    g_object_unref(fixed);
}

static void test_handles(void) {
    if (no_display()) return;
    GtkWidget* fixed = g_object_ref_sink(gtk_fixed_new());
    /* A long segment, then a short one (no middle handle) */
    static const gdouble XY[] = {100, 100, 300, 100, 310, 100};
    Item x;
    item_init(&x, fixed, CANVAS_SHAPE_ARROW, XY, 3);
    gboolean mid = 7;
    g_assert_cmpint(canvas_line_handle_at(&x.it, 103, 104, &mid), ==, 0);
    g_assert_false(mid);
    g_assert_cmpint(canvas_line_handle_at(&x.it, 299, 100, &mid), ==, 1);
    g_assert_false(mid);
    /* The nearest point */
    g_assert_cmpint(canvas_line_handle_at(&x.it, 306, 100, &mid), ==, 2);
    g_assert_cmpint(canvas_line_handle_at(&x.it, 304, 100, &mid), ==, 1);
    /* The middle of the long segment */
    GArray* pts = canvas_draw_get_points(&x.it);
    gdouble mx, my;
    canvas_curve_point((const gdouble*)pts->data, pts->len, 0, 0.5, &mx, &my);
    g_array_unref(pts);
    mid = FALSE;
    g_assert_cmpint(canvas_line_handle_at(&x.it, mx + 3, my, &mid), ==, 0);
    g_assert_true(mid);
    g_assert_cmpint(canvas_line_handle_at(&x.it, mx, my + 7.5, NULL), ==, 0);
    /* Away: none, middle reset */
    g_assert_cmpint(canvas_line_handle_at(&x.it, mx, my + 9, &mid), ==, -1);
    g_assert_false(mid);
    mid = TRUE;
    g_assert_cmpint(canvas_line_handle_at(NULL, 0, 0, &mid), ==, -1);
    g_assert_false(mid);
    item_clear(&x);

    /* A segment of 24 (under 32): no middle handle, its ends too far */
    static const gdouble SHORT[] = {100, 100, 124, 100};
    item_init(&x, fixed, CANVAS_SHAPE_LINE, SHORT, 2);
    g_assert_cmpint(canvas_line_handle_at(&x.it, 112, 100, &mid), ==, -1);
    item_clear(&x);

    /* A point near the middle of another segment: the point wins, even
     * farther than the middle (the first segment's curve does not depend
     * on the last point) */
    gdouble four[] = {100, 100, 300, 100, 300, 300, 150, 250};
    item_init(&x, fixed, CANVAS_SHAPE_LINE, four, 4);
    gdouble m0x, m0y;
    pts = canvas_draw_get_points(&x.it);
    canvas_curve_point((const gdouble*)pts->data, pts->len, 0, 0.5, &m0x, &m0y);
    g_array_unref(pts);
    item_clear(&x);
    four[6] = m0x;
    four[7] = m0y + 4;
    item_init(&x, fixed, CANVAS_SHAPE_LINE, four, 4);
    pts = canvas_draw_get_points(&x.it);
    canvas_curve_point((const gdouble*)pts->data, pts->len, 0, 0.5, &m0x, &m0y);
    gdouble dx = g_array_index(pts, CanvasPoint, 3).x - m0x, dy = g_array_index(pts, CanvasPoint, 3).y - m0y;
    g_array_unref(pts);
    g_assert_cmpfloat(hypot(dx, dy), >, 1);
    g_assert_cmpfloat(hypot(dx, dy), <, 7);
    mid = TRUE;
    g_assert_cmpint(canvas_line_handle_at(&x.it, m0x, m0y, &mid), ==, 3);
    g_assert_false(mid);
    item_clear(&x);

    /* Two points at the same place: the last one */
    static const gdouble TWIN[] = {100, 100, 200, 100, 200, 100, 100, 300};
    item_init(&x, fixed, CANVAS_SHAPE_LINE, TWIN, 4);
    g_assert_cmpint(canvas_line_handle_at(&x.it, 200, 100, &mid), ==, 2);
    g_assert_false(mid);
    item_clear(&x);
    g_object_unref(fixed);
}

/* The middle of segment i of the line as it is */
static void middle_of(Item* x, guint i, gdouble* mx, gdouble* my) {
    GArray* pts = canvas_draw_get_points(&x->it);
    canvas_curve_point((const gdouble*)pts->data, pts->len, i, 0.5, mx, my);
    g_array_unref(pts);
}

static void test_insert_remove(void) {
    if (no_display()) return;
    GtkWidget* fixed = g_object_ref_sink(gtk_fixed_new());
    static const gdouble XY[] = {100, 100, 300, 140};
    Item x;
    item_init(&x, fixed, CANVAS_SHAPE_LINE, XY, 2);
    g_assert_cmpint(canvas_line_insert_point(&x.it, 1), ==, -1);
    g_assert_cmpint(canvas_line_insert_point(&x.it, 0), ==, 1);
    gdouble three[] = {100, 100, 200, 120, 300, 140};
    assert_points(&x, three, 3);
    gdouble four[] = {100, 100, 200, 120, 0, 0, 300, 140};
    middle_of(&x, 1, &four[4], &four[5]);
    g_assert_cmpint(canvas_line_insert_point(&x.it, 1), ==, 2);
    assert_points(&x, four, 4);
    g_assert_cmpint(canvas_line_insert_point(&x.it, 3), ==, -1);
    g_assert_cmpint(canvas_line_insert_point(&x.it, 1000), ==, -1);
    g_assert_cmpint(canvas_line_insert_point(NULL, 0), ==, -1);
    assert_points(&x, four, 4);
    /* The ends stay */
    g_assert_false(canvas_line_remove_point(&x.it, 0));
    g_assert_false(canvas_line_remove_point(&x.it, 3));
    g_assert_false(canvas_line_remove_point(&x.it, 4));
    g_assert_false(canvas_line_remove_point(&x.it, 1000));
    assert_points(&x, four, 4);
    g_assert_true(canvas_line_remove_point(&x.it, 2));
    assert_points(&x, three, 3);
    g_assert_true(canvas_line_remove_point(&x.it, 1));
    assert_points(&x, XY, 2);
    g_assert_false(canvas_line_remove_point(&x.it, 1));
    g_assert_false(canvas_line_remove_point(NULL, 1));
    item_clear(&x);
    g_object_unref(fixed);
}

static void test_cursor(void) {
    if (no_display()) return;
    GtkWidget* fixed = g_object_ref_sink(gtk_fixed_new());
    static const gdouble XY[] = {100, 100, 300, 100};
    Item x;
    item_init(&x, fixed, CANVAS_SHAPE_LINE, XY, 2);
    /* Not selected: move on the stroke, even on a point */
    canvas_line_update_cursor(&x.it, 100, 100);
    g_assert_cmpstr(cursor_of(&x), ==, "move");
    canvas_line_update_cursor(&x.it, 200, 150);
    g_assert_null(cursor_of(&x));
    /* Selected: pointer on a handle */
    gtk_widget_add_css_class(x.it.frame, CANVAS_SELECTED_CLASS);
    canvas_line_update_cursor(&x.it, 100, 100);
    g_assert_cmpstr(cursor_of(&x), ==, "pointer");
    canvas_line_update_cursor(&x.it, 150, 101);
    g_assert_cmpstr(cursor_of(&x), ==, "move");
    /* Locked: none */
    x.it.locked = TRUE;
    canvas_line_update_cursor(&x.it, 100, 100);
    g_assert_null(cursor_of(&x));
    x.it.locked = FALSE;
    /* Focused, not selected: pointer too */
    GtkWidget* win = gtk_window_new();
    g_object_ref_sink(fixed);
    gtk_window_set_child(GTK_WINDOW(win), fixed);
    gtk_widget_remove_css_class(x.it.frame, CANVAS_SELECTED_CLASS);
    gtk_window_present(GTK_WINDOW(win));
    gtk_widget_grab_focus(x.it.frame);
    /* (focus once the window is active) */
    gint64 end = g_get_monotonic_time() + 3 * G_USEC_PER_SEC;
    while (!gtk_widget_has_focus(x.it.frame) && g_get_monotonic_time() < end) g_main_context_iteration(NULL, FALSE);
    g_assert_true(gtk_widget_has_focus(x.it.frame));
    canvas_line_update_cursor(&x.it, 300, 100);
    g_assert_cmpstr(cursor_of(&x), ==, "pointer");
    /* Not a line: left alone */
    x.it.shape_type = CANVAS_SHAPE_FREEHAND;
    canvas_line_update_cursor(&x.it, 200, 150);
    g_assert_cmpstr(cursor_of(&x), ==, "pointer");
    canvas_line_update_cursor(NULL, 0, 0);
    item_clear(&x);
    gtk_window_destroy(GTK_WINDOW(win));
    g_object_unref(fixed);
    g_object_unref(fixed);
}

static void test_pick(void) {
    if (no_display()) return;
    GtkWidget* win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(win), 500, 400);
    GtkWidget* fixed = gtk_fixed_new();
    gtk_window_set_child(GTK_WINDOW(win), fixed);
    /* A block under two lines crossing it */
    GtkWidget* block = gtk_drawing_area_new();
    gtk_widget_set_size_request(block, 300, 300);
    gtk_fixed_put(GTK_FIXED(fixed), block, 0, 0);
    static const gdouble A[] = {20, 20, 280, 280};
    static const gdouble B[] = {20, 280, 280, 20};
    Item a, b;
    item_init(&a, fixed, CANVAS_SHAPE_LINE, A, 2);
    item_init(&b, fixed, CANVAS_SHAPE_ARROW, B, 2);
    gtk_window_present(GTK_WINDOW(win));
    for (gint i = 0; i < 50; i++) g_main_context_iteration(NULL, FALSE);
    while (gtk_widget_get_width(b.it.frame) == 0) g_main_context_iteration(NULL, TRUE);
    /* On a's stroke, under b's box: a */
    g_assert_true(canvas_line_pick(fixed, 50, 50) == a.it.content);
    /* On b's stroke */
    g_assert_true(canvas_line_pick(fixed, 60, 240) == b.it.content);
    /* Off both strokes, in their boxes: the block */
    g_assert_true(canvas_line_pick(fixed, 150, 60) == block);
    /* All made targetable again */
    g_assert_true(gtk_widget_get_can_target(a.it.frame));
    g_assert_true(gtk_widget_get_can_target(b.it.frame));
    /* Outside all: the surface */
    g_assert_true(canvas_line_pick(fixed, 450, 350) == fixed);
    item_clear(&a);
    item_clear(&b);
    gtk_window_destroy(GTK_WINDOW(win));
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/canvas_line/hits", test_hits);
    g_test_add_func("/canvas_line/handles", test_handles);
    g_test_add_func("/canvas_line/insert_remove", test_insert_remove);
    g_test_add_func("/canvas_line/cursor", test_cursor);
    g_test_add_func("/canvas_line/pick", test_pick);
    return g_test_run();
}
