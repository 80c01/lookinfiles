/* Unit tests of canvas_bind (rust/lookin/src/canvas/canvas_bind.rs): the
 * ends of a line drawn on blocks bound to them and put on their outlines
 * (a rectangle, an ellipse, a turned shape, a text box whose frame is
 * larger than its box), aimed at the next point or the other block's
 * centre; both ends on one block left as drawn; one end moved; the bound
 * ends following a block moved; ends let go when their block stays behind
 * or leaves the page. Needs a display (the frames on a GtkFixed): skipped
 * without one. */
#include "canvas/canvas_bind.h"
#include "canvas/canvas_draw.h"
#include "display_test.h"

#define MAX_ITEMS 6

typedef struct {
    GtkWidget* win;
    GtkWidget* fixed;
    CanvasItem* it[MAX_ITEMS];
    guint n;
} Page;

static CanvasItem* item_new(Page* p, gint id) {
    CanvasItem* it = g_new0(CanvasItem, 1);
    p->it[p->n++] = it;
    it->id = id;
    it->active_point = -1;
    it->stroke_width = 2;
    it->kind = CANVAS_BLOCK_SHAPE;
    it->frame = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    it->content = gtk_drawing_area_new();
    gtk_box_append(GTK_BOX(it->frame), it->content);
    g_object_set_data(G_OBJECT(it->frame), ITEM_KEY, it);
    gtk_fixed_put(GTK_FIXED(p->fixed), it->frame, 0, 0);
    return it;
}

static CanvasItem* block_new(Page* p, gint id, CanvasShapeType shape, gint x, gint y, gint w, gint h) {
    CanvasItem* it = item_new(p, id);
    it->shape_type = shape;
    it->x = x;
    it->y = y;
    it->w = w;
    it->h = h;
    canvas_item_place(it);
    return it;
}

static CanvasItem* line_new(Page* p, gint id, const gdouble* xy, guint n) {
    CanvasItem* it = item_new(p, id);
    it->shape_type = CANVAS_SHAPE_ARROW;
    GArray* pts = g_array_new(FALSE, FALSE, sizeof(CanvasPoint));
    g_array_append_vals(pts, xy, n);
    canvas_draw_set_points(it, pts);
    g_array_unref(pts);
    return it;
}

static void page_init(Page* p) {
    memset(p, 0, sizeof *p);
    p->win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(p->win), 700, 500);
    p->fixed = gtk_fixed_new();
    gtk_window_set_child(GTK_WINDOW(p->win), p->fixed);
}

static void page_show(Page* p) {
    gtk_window_present(GTK_WINDOW(p->win));
    for (gint i = 0; i < 50; i++) g_main_context_iteration(NULL, FALSE);
    while (gtk_widget_get_width(p->it[0]->frame) == 0) g_main_context_iteration(NULL, TRUE);
}

static void page_clear(Page* p) {
    gtk_window_destroy(GTK_WINDOW(p->win));
    for (guint i = 0; i < p->n; i++) {
        if (p->it[i]->points != NULL) g_array_unref(p->it[i]->points);
        g_free(p->it[i]);
    }
}

static void assert_point(CanvasItem* line, guint i, gdouble x, gdouble y) {
    GArray* pts = canvas_draw_get_points(line);
    g_assert_nonnull(pts);
    g_assert_cmpuint(i, <, pts->len);
    g_assert_cmpfloat_with_epsilon(g_array_index(pts, CanvasPoint, i).x, x, 1e-6);
    g_assert_cmpfloat_with_epsilon(g_array_index(pts, CanvasPoint, i).y, y, 1e-6);
    g_array_unref(pts);
}

static void assert_near(CanvasItem* line, guint i, gdouble x, gdouble y, gdouble tol) {
    GArray* pts = canvas_draw_get_points(line);
    g_assert_nonnull(pts);
    g_assert_cmpuint(i, <, pts->len);
    g_assert_cmpfloat_with_epsilon(g_array_index(pts, CanvasPoint, i).x, x, tol);
    g_assert_cmpfloat_with_epsilon(g_array_index(pts, CanvasPoint, i).y, y, tol);
    g_array_unref(pts);
}

static void test_attach_rect(void) {
    if (no_display()) return;
    Page p;
    page_init(&p);
    /* Two rectangles side by side, a line from one to the other */
    block_new(&p, 1, CANVAS_SHAPE_RECT, 100, 100, 100, 100);
    block_new(&p, 2, CANVAS_SHAPE_RECT, 400, 100, 100, 100);
    static const gdouble XY[] = {150, 130, 450, 170};
    CanvasItem* line = line_new(&p, 3, XY, 2);
    page_show(&p);
    canvas_bind_attach(p.fixed, line);
    g_assert_cmpint(line->start_id, ==, 1);
    g_assert_cmpint(line->end_id, ==, 2);
    /* Aimed at the other block's centre, 6 off the outline */
    assert_point(line, 0, 206, 150);
    assert_point(line, 1, 394, 150);
    /* The second block moved down: the end follows, the start too */
    p.it[1]->y = 300;
    canvas_item_place(p.it[1]);
    canvas_bind_follow(p.fixed);
    GArray* pts = canvas_draw_get_points(line);
    CanvasPoint b = g_array_index(pts, CanvasPoint, 1);
    CanvasPoint a = g_array_index(pts, CanvasPoint, 0);
    g_array_unref(pts);
    g_assert_cmpfloat(b.y, >, 300 - 7);
    g_assert_cmpfloat(b.x, <, 450);
    g_assert_cmpfloat(a.y, >, 150);
    /* Ends near (within 8) still bind; farther not */
    static const gdouble NEAR[] = {95, 150, 300, 150};
    CanvasItem* l2 = line_new(&p, 4, NEAR, 2);
    canvas_bind_attach(p.fixed, l2);
    g_assert_cmpint(l2->start_id, ==, 1);
    g_assert_cmpint(l2->end_id, ==, 0);
    /* Aimed at the free end */
    assert_point(l2, 0, 206, 150);
    assert_point(l2, 1, 300, 150);
    static const gdouble FAR[] = {91, 150, 300, 150};
    CanvasItem* l3 = line_new(&p, 5, FAR, 2);
    canvas_bind_attach(p.fixed, l3);
    g_assert_cmpint(l3->start_id, ==, 0);
    /* No surface, no line: nothing */
    l3->start_id = 9;
    canvas_bind_attach(NULL, l3);
    canvas_bind_attach(p.fixed, NULL);
    g_assert_cmpint(l3->start_id, ==, 9);
    page_clear(&p);
}

static void test_attach_shapes(void) {
    if (no_display()) return;
    Page p;
    page_init(&p);
    CanvasItem* ellipse = block_new(&p, 1, CANVAS_SHAPE_ELLIPSE, 100, 100, 200, 100);
    CanvasItem* text = item_new(&p, 2);
    text->kind = CANVAS_BLOCK_TEXT;
    text->x = 450;
    text->y = 100;
    text->w = 50;
    text->h = 50;
    canvas_item_place(text);
    /* Its frame larger than its box */
    gtk_widget_set_size_request(text->content, 100, 100);
    /* Three points: each end aimed at the middle one */
    static const gdouble XY[] = {200, 150, 380, 150, 540, 190};
    CanvasItem* line = line_new(&p, 3, XY, 3);
    page_show(&p);
    canvas_bind_attach(p.fixed, line);
    g_assert_cmpint(line->start_id, ==, 1);
    g_assert_cmpint(line->end_id, ==, 2);
    /* On the ellipse (radius 100 across, drawn as a polygon), 6 out */
    assert_near(line, 0, 305.5, 150, 0.6);
    assert_near(line, 1, 380, 150, 1.2); /* (the block fitted to whole pixels) */
    /* On the text frame's left side */
    GArray* pts = canvas_draw_get_points(line);
    CanvasPoint e = g_array_index(pts, CanvasPoint, 2);
    g_array_unref(pts);
    g_assert_cmpfloat_with_epsilon(e.x, 445, 1e-6); /* (the line fitted to whole pixels) */
    g_assert_cmpfloat(e.y, >, 140);
    g_assert_cmpfloat(e.y, <, 200);

    /* A turned rectangle: bound where its turned box is */
    ellipse->shape_type = CANVAS_SHAPE_RECT;
    ellipse->w = 200;
    ellipse->h = 20;
    ellipse->y = 140;
    ellipse->angle = 90;
    canvas_item_place(ellipse);
    static const gdouble TURNED[] = {200, 230, 200, 400};
    CanvasItem* l2 = line_new(&p, 4, TURNED, 2);
    canvas_bind_attach(p.fixed, l2);
    g_assert_cmpint(l2->start_id, ==, 1);
    /* Its bottom end, turned: 100 below the centre, 6 out */
    assert_point(l2, 0, 200, 256);
    page_clear(&p);
}

static void test_one_block(void) {
    if (no_display()) return;
    Page p;
    page_init(&p);
    block_new(&p, 1, CANVAS_SHAPE_DIAMOND, 100, 100, 200, 200);
    /* A pencil stroke over the block: not a block to bind to */
    CanvasItem* pencil = item_new(&p, 7);
    pencil->shape_type = CANVAS_SHAPE_FREEHAND;
    pencil->x = 150;
    pencil->y = 150;
    pencil->w = 100;
    pencil->h = 100;
    canvas_item_place(pencil);
    static const gdouble XY[] = {150, 150, 250, 250};
    CanvasItem* line = line_new(&p, 3, XY, 2);
    page_show(&p);
    canvas_bind_attach(p.fixed, line);
    /* Both ends on one block: the start only, put on the outline aimed
     * at the free end (the diamond's edge, 6 out) */
    g_assert_cmpint(line->start_id, ==, 1);
    g_assert_cmpint(line->end_id, ==, 0);
    GArray* got = canvas_draw_get_points(line);
    CanvasPoint s0 = g_array_index(got, CanvasPoint, 0);
    g_array_unref(got);
    g_assert_cmpfloat(s0.x, >, 250);
    g_assert_cmpfloat_with_epsilon(s0.x, s0.y, 1e-6);
    assert_point(line, 1, 250, 250);
    /* Bound at both ends to one block: left as drawn */
    static const gdouble BACK[] = {150, 150, 250, 250};
    GArray* back = g_array_new(FALSE, FALSE, sizeof(CanvasPoint));
    g_array_append_vals(back, BACK, 2);
    canvas_draw_set_points(line, back);
    g_array_unref(back);
    line->end_id = 1;
    canvas_bind_follow(p.fixed);
    assert_point(line, 0, 150, 150);
    assert_point(line, 1, 250, 250);
    line->end_id = 0;
    line->start_id = 1;
    /* The end moved: its own block, never the start's */
    canvas_bind_attach_end(p.fixed, line, TRUE);
    g_assert_cmpint(line->end_id, ==, 0);
    line->start_id = 0;
    canvas_bind_attach_end(p.fixed, line, TRUE);
    g_assert_cmpint(line->end_id, ==, 1);
    g_assert_cmpint(line->start_id, ==, 0);
    canvas_bind_attach_end(p.fixed, line, FALSE);
    g_assert_cmpint(line->start_id, ==, 0);
    g_assert_cmpint(line->end_id, ==, 1);
    /* Ids pointing at the pencil stroke or another line: not followed */
    got = canvas_draw_get_points(line);
    CanvasPoint before[2] = {g_array_index(got, CanvasPoint, 0), g_array_index(got, CanvasPoint, 1)};
    g_array_unref(got);
    line->start_id = 7;
    line->end_id = 3;
    canvas_bind_follow(p.fixed);
    assert_point(line, 0, before[0].x, before[0].y);
    assert_point(line, 1, before[1].x, before[1].y);
    /* An end on the diamond: put on its outline, aimed at the other end */
    line->start_id = 1;
    line->end_id = 0;
    GArray* pts = canvas_draw_get_points(line);
    g_array_index(pts, CanvasPoint, 1).x = 500;
    g_array_index(pts, CanvasPoint, 1).y = 200;
    g_array_index(pts, CanvasPoint, 0).x = 200;
    g_array_index(pts, CanvasPoint, 0).y = 200;
    canvas_draw_set_points(line, pts);
    g_array_unref(pts);
    canvas_bind_follow(p.fixed);
    assert_point(line, 0, 306, 200);
    canvas_bind_follow(NULL);
    page_clear(&p);
}

static void test_release_forget(void) {
    if (no_display()) return;
    Page p;
    page_init(&p);
    CanvasItem* a = block_new(&p, 1, CANVAS_SHAPE_RECT, 0, 0, 50, 50);
    CanvasItem* b = block_new(&p, 2, CANVAS_SHAPE_RECT, 200, 0, 50, 50);
    static const gdouble XY[] = {25, 25, 225, 25};
    CanvasItem* l1 = line_new(&p, 3, XY, 2);
    CanvasItem* l2 = line_new(&p, 4, XY, 2);
    a->start_id = 2; /* not a line: kept */
    l1->start_id = 1;
    l1->end_id = 2;
    l2->start_id = 1;
    l2->end_id = 2;
    GPtrArray* moved = g_ptr_array_new();
    g_ptr_array_add(moved, l1);
    g_ptr_array_add(moved, a);
    g_ptr_array_add(moved, l2);
    g_ptr_array_add(moved, b);
    canvas_bind_release(moved);
    g_assert_cmpint(l1->start_id, ==, 1);
    g_assert_cmpint(l1->end_id, ==, 2);
    g_ptr_array_remove(moved, b);
    canvas_bind_release(moved);
    g_assert_cmpint(l1->start_id, ==, 1);
    g_assert_cmpint(l1->end_id, ==, 0);
    g_assert_cmpint(l2->end_id, ==, 0);
    g_ptr_array_remove(moved, a);
    g_ptr_array_add(moved, b);
    l2->end_id = 2;
    canvas_bind_release(moved);
    g_assert_cmpint(l2->start_id, ==, 0);
    g_assert_cmpint(l2->end_id, ==, 2);
    g_ptr_array_remove(moved, b);
    g_ptr_array_add(moved, a);
    canvas_bind_release(moved);
    g_assert_cmpint(a->start_id, ==, 2);
    canvas_bind_release(NULL);
    g_ptr_array_unref(moved);

    g_assert_cmpint(l2->end_id, ==, 0); /* b stayed behind */
    l1->end_id = 1;
    l2->end_id = 2;
    canvas_bind_forget(p.fixed, 1);
    g_assert_cmpint(l1->start_id, ==, 0);
    g_assert_cmpint(l1->end_id, ==, 0);
    g_assert_cmpint(l2->end_id, ==, 2);
    canvas_bind_forget(p.fixed, 2);
    g_assert_cmpint(l2->end_id, ==, 0);
    g_assert_cmpint(a->start_id, ==, 0);
    l2->end_id = 2;
    canvas_bind_forget(NULL, 2);
    g_assert_cmpint(l2->end_id, ==, 2);
    page_clear(&p);
}

/* Point i of line, page coordinates */
static CanvasPoint point_of(CanvasItem* line, guint i) {
    GArray* pts = canvas_draw_get_points(line);
    g_assert_nonnull(pts);
    CanvasPoint p = g_array_index(pts, CanvasPoint, i);
    g_array_unref(pts);
    return p;
}

static void set_points(CanvasItem* line, const gdouble* xy, guint n) {
    GArray* pts = g_array_new(FALSE, FALSE, sizeof(CanvasPoint));
    g_array_append_vals(pts, xy, n);
    canvas_draw_set_points(line, pts);
    g_array_unref(pts);
}

static void test_outlines(void) {
    if (no_display()) return;
    Page p;
    page_init(&p);
    /* A circle: a start aimed down-right lands on the circle, not the
     * box's corner */
    block_new(&p, 1, CANVAS_SHAPE_ELLIPSE, 100, 100, 200, 200);
    static const gdouble DIAG[] = {200, 200, 500, 500};
    CanvasItem* line = line_new(&p, 3, DIAG, 2);
    /* A text box: its box's corner */
    CanvasItem* text = item_new(&p, 2);
    text->kind = CANVAS_BLOCK_TEXT;
    text->x = 400;
    text->y = 100;
    text->w = 100;
    text->h = 100;
    canvas_item_place(text);
    gtk_widget_set_size_request(text->content, 100, 100);
    static const gdouble TDIAG[] = {450, 150, 650, 350};
    CanvasItem* l2 = line_new(&p, 4, TDIAG, 2);
    page_show(&p);
    canvas_bind_attach(p.fixed, line);
    g_assert_cmpint(line->start_id, ==, 1);
    CanvasPoint a = point_of(line, 0);
    g_assert_cmpfloat(a.x, >, 270);
    g_assert_cmpfloat(a.x, <, 280);
    canvas_bind_attach(p.fixed, l2);
    g_assert_cmpint(l2->start_id, ==, 2);
    a = point_of(l2, 0);
    g_assert_cmpfloat(a.x, >, 503);
    g_assert_cmpfloat(a.y, >, 203);
    page_clear(&p);
}

static void test_ends(void) {
    if (no_display()) return;
    Page p;
    page_init(&p);
    CanvasItem* zero = block_new(&p, 0, CANVAS_SHAPE_RECT, 0, 0, 60, 60);
    block_new(&p, 2, CANVAS_SHAPE_RECT, 400, 100, 100, 100);
    CanvasItem* turned = block_new(&p, 5, CANVAS_SHAPE_RECT, 100, 290, 200, 20);
    turned->angle = 45;
    canvas_item_place(turned);
    block_new(&p, 6, CANVAS_SHAPE_RECT, 600, 300, 100, 100);
    /* The end bound, the start free: aimed at the start */
    static const gdouble TO[] = {100, 150, 450, 150};
    CanvasItem* line = line_new(&p, 3, TO, 2);
    page_show(&p);
    (void)zero;
    canvas_bind_attach(p.fixed, line);
    g_assert_cmpint(line->start_id, ==, 0);
    g_assert_cmpint(line->end_id, ==, 2);
    assert_point(line, 1, 394, 150);
    assert_point(line, 0, 100, 150);
    /* The block moved down a little: the end follows in y only */
    p.it[1]->y = 110;
    canvas_item_place(p.it[1]);
    canvas_bind_follow(p.fixed);
    CanvasPoint e = point_of(line, 1);
    g_assert_cmpfloat_with_epsilon(e.x, 394.5, 1.0);
    g_assert_cmpfloat(e.y, >, 152);
    /* An id of 0 binds nothing, even with a block of id 0 */
    static const gdouble NEAR0[] = {30, 100, 450, 150};
    set_points(line, NEAR0, 2);
    line->start_id = 0;
    canvas_bind_follow(p.fixed);
    assert_point(line, 0, 30, 100);
    /* Within 8 below a block: bound */
    static const gdouble BELOW[] = {450, 217, 450, 400};
    set_points(line, BELOW, 2);
    canvas_bind_attach(p.fixed, line);
    g_assert_cmpint(line->start_id, ==, 2);
    /* A turned block: bound along its turned length, not across it */
    gdouble c = 200, cy = 300, d = 80 * G_SQRT2 / 2;
    gdouble ON[] = {c + d, cy + d, 500, 600};
    set_points(line, ON, 2);
    canvas_bind_attach(p.fixed, line);
    g_assert_cmpint(line->start_id, ==, 5);
    gdouble OFF[] = {c - d, cy + d, 500, 600};
    set_points(line, OFF, 2);
    canvas_bind_attach(p.fixed, line);
    g_assert_cmpint(line->start_id, ==, 0);
    /* Points between: each end aimed at its neighbour */
    static const gdouble FOUR[] = {100, 100, 200, 450, 300, 150, 450, 150};
    set_points(line, FOUR, 4);
    canvas_bind_attach(p.fixed, line);
    g_assert_cmpint(line->end_id, ==, 2);
    assert_near(line, 3, 394.5, 156.3, 1.0); /* (the block now at y 110) */
    /* Both ends bound to one block: left as drawn, even with a point out */
    static const gdouble SAME[] = {420, 130, 300, 150, 480, 170};
    set_points(line, SAME, 3);
    CanvasPoint s0 = point_of(line, 0), s2 = point_of(line, 2);
    line->start_id = 2;
    line->end_id = 2;
    canvas_bind_follow(p.fixed);
    assert_near(line, 0, s0.x, s0.y, 1e-6);
    assert_near(line, 2, s2.x, s2.y, 1e-6);
    /* The start moved onto a block, the end over another not bound: the
     * start's block */
    static const gdouble TWO[] = {450, 150, 650, 350};
    set_points(line, TWO, 2);
    line->start_id = 0;
    line->end_id = 0;
    canvas_bind_attach_end(p.fixed, line, FALSE);
    g_assert_cmpint(line->start_id, ==, 2);
    g_assert_cmpint(line->end_id, ==, 0);
    page_clear(&p);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/canvas_bind/attach_rect", test_attach_rect);
    g_test_add_func("/canvas_bind/attach_shapes", test_attach_shapes);
    g_test_add_func("/canvas_bind/one_block", test_one_block);
    g_test_add_func("/canvas_bind/release_forget", test_release_forget);
    g_test_add_func("/canvas_bind/outlines", test_outlines);
    g_test_add_func("/canvas_bind/ends", test_ends);
    return g_test_run();
}
