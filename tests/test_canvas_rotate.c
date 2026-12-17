/* Unit tests of canvas_rotate (rust/lookin/src/canvas/canvas_rotate.rs): the
 * turn handle above the current shape, selected alone, unlocked, with the
 * Select tool (none for a text box, a line, a locked shape, several blocks,
 * another tool, a closed page); its place, turned with the shape and kept
 * above the blocks; grabbed near its centre; a shape turned by a drag
 * (snapped to 15 degrees with Shift) and placed at once; hidden; not
 * grabbed once locked or taken off the surface; another block selected
 * alone; the handle moving to a new current shape. Needs a display:
 * skipped without one. */
#include "display_test.h"

#include "canvas/canvas_geometry.h"
#include "canvas/canvas_rotate.h"
#include "canvas_page_test.h"

static CanvasItem* item(PageTest* t, guint i) {
    CanvasItem* items[32];
    guint n = page_test_items(t, items, 32);
    g_assert_cmpuint(i, <, n);
    return items[i];
}

/* The handle: the widget of class canvas-rotate on the surface, or NULL */
static GtkWidget* handle(PageTest* t) {
    for (GtkWidget* c = gtk_widget_get_first_child(t->page->surface); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (gtk_widget_has_css_class(c, "canvas-rotate")) return c;
    }
    return NULL;
}

/* Its top-left corner on the surface */
static void handle_at(PageTest* t, gfloat* x, gfloat* y) {
    GtkWidget* h = handle(t);
    g_assert_nonnull(h);
    gsk_transform_to_translate(gtk_fixed_get_child_transform(GTK_FIXED(t->page->surface), h), x, y);
}

/* 0: a rectangle, 1: a text box, 2: a line, 3: a locked ellipse, 4: a diamond */
static void open_page(PageTest* t) {
    CanvasDoc* doc = canvas_doc_new();
    canvas_doc_add_shape(doc, 100, 100, 80, 60, CANVAS_SHAPE_RECT);
    canvas_doc_add_text(doc, 100, 300, 200, "Hello");
    CanvasBlock* line = canvas_doc_add_shape(doc, 400, 300, 100, 100, CANVAS_SHAPE_LINE);
    static const CanvasPoint PTS[] = {{16, 16}, {84, 84}};
    g_array_append_vals(line->points, PTS, 2);
    canvas_doc_add_shape(doc, 500, 100, 60, 60, CANVAS_SHAPE_ELLIPSE)->locked = TRUE;
    canvas_doc_add_shape(doc, 300, 100, 40, 40, CANVAS_SHAPE_DIAMOND);
    page_test_open(t, doc);
}

static void test_handle(void) {
    if (no_display()) return;
    PageTest t;
    open_page(&t);
    CanvasPage* p = t.page;
    CanvasItem* rect = item(&t, 0);
    /* The rectangle selected alone: the handle above its middle */
    canvas_item_select(rect);
    canvas_rotate_update(p->rotate);
    GtkWidget* h = handle(&t);
    g_assert_nonnull(h);
    g_assert_true(gtk_widget_get_last_child(p->surface) == h);
    g_assert_cmpstr(gtk_widget_get_tooltip_text(h), ==, "Drag to Rotate (Shift: 15° Steps)");
    g_assert_cmpstr(gdk_cursor_get_name(gtk_widget_get_cursor(h)), ==, "grab");
    gint w, hh;
    gtk_widget_get_size_request(h, &w, &hh);
    g_assert_cmpint(w, ==, 10);
    g_assert_cmpint(hh, ==, 10);
    gfloat x, y;
    handle_at(&t, &x, &y);
    g_assert_cmpfloat_with_epsilon(x, 140 - 5, 1e-4);
    g_assert_cmpfloat_with_epsilon(y, 100 - 18 - 5, 1e-4);
    /* Grabbed within 9 of its centre */
    g_assert_true(canvas_rotate_handle_at(p->rotate, 140, 82) == rect);
    g_assert_true(canvas_rotate_handle_at(p->rotate, 140 + 9, 82) == rect);
    g_assert_null(canvas_rotate_handle_at(p->rotate, 140 + 9.5, 82));
    g_assert_null(canvas_rotate_handle_at(p->rotate, 140, 82 + 9.5));
    g_assert_null(canvas_rotate_handle_at(NULL, 140, 82));
    /* Turned: the handle turns around the centre (140, 130) */
    canvas_rotate_drag(rect, 200, 130, FALSE); /* right of the centre: 90 degrees */
    g_assert_cmpfloat_with_epsilon(rect->angle, 90, 1e-6);
    page_test_run(60);
    handle_at(&t, &x, &y);
    g_assert_cmpfloat_with_epsilon(x, 140 + 48 - 5, 1e-3);
    g_assert_cmpfloat_with_epsilon(y, 130 - 5, 1e-3);
    g_assert_true(canvas_rotate_handle_at(p->rotate, 188, 130) == rect);
    /* Shift: 15 degree steps */
    canvas_rotate_drag(rect, 140 + 100, 130 + 9, TRUE);
    g_assert_cmpfloat_with_epsilon(fmod(rect->angle, 15), 0, 1e-6);
    canvas_rotate_drag(rect, 140 + 100, 130 + 9, FALSE);
    g_assert_cmpfloat(fmod(rect->angle, 15), >, 1e-3);
    /* The shape moved: the handle follows on the next frames */
    rect->angle = 0;
    rect->x = 20;
    canvas_item_place(rect);
    page_test_run(80);
    handle_at(&t, &x, &y);
    g_assert_cmpfloat_with_epsilon(x, 60 - 5, 1e-3);
    /* A block added above: the handle stays on top */
    canvas_page_new_shape(p, 600, 400, 30, 30, CANVAS_SHAPE_RECT);
    canvas_item_select(rect);
    canvas_rotate_update(p->rotate);
    g_assert_true(gtk_widget_get_last_child(p->surface) == handle(&t));
    /* Hidden */
    canvas_rotate_hide(p->rotate);
    g_assert_null(handle(&t));
    g_assert_null(canvas_rotate_handle_at(p->rotate, 60, 82));
    canvas_rotate_hide(NULL);
    canvas_rotate_update(NULL);
    page_test_close(&t);
}

static void test_not_shown(void) {
    if (no_display()) return;
    PageTest t;
    open_page(&t);
    CanvasPage* p = t.page;
    /* A text box, a line, a locked shape: no handle */
    canvas_item_select(item(&t, 1));
    canvas_rotate_update(p->rotate);
    g_assert_null(handle(&t));
    canvas_item_select(item(&t, 2));
    canvas_rotate_update(p->rotate);
    g_assert_null(handle(&t));
    canvas_item_select(item(&t, 3));
    canvas_rotate_update(p->rotate);
    g_assert_null(handle(&t));
    /* Two blocks selected: none */
    canvas_item_select(item(&t, 0));
    canvas_rotate_update(p->rotate);
    g_assert_nonnull(handle(&t));
    canvas_page_select_toggle(p, item(&t, 4));
    canvas_rotate_update(p->rotate);
    g_assert_null(handle(&t));
    /* Selected in the set with itself only: shown */
    canvas_page_select_alone(p, item(&t, 4));
    canvas_page_selection_clear(p);
    canvas_item_select(item(&t, 4));
    canvas_page_select_toggle(p, item(&t, 0));
    canvas_page_select_toggle(p, item(&t, 0));
    canvas_rotate_update(p->rotate);
    g_assert_nonnull(handle(&t));
    /* Another tool, a closed page, no note: none */
    canvas_page_set_tool(p, CANVAS_TOOL_ELLIPSE);
    canvas_rotate_update(p->rotate);
    g_assert_null(handle(&t));
    canvas_page_set_tool(p, CANVAS_TOOL_SELECT);
    canvas_item_select(item(&t, 4));
    canvas_rotate_update(p->rotate);
    g_assert_nonnull(handle(&t));
    p->closed = TRUE;
    canvas_rotate_update(p->rotate);
    g_assert_null(handle(&t));
    p->closed = FALSE;
    gchar* dir = p->dir;
    p->dir = NULL;
    canvas_rotate_update(p->rotate);
    g_assert_null(handle(&t));
    p->dir = dir;
    /* Shown, then the shape locked: gone on the next frames */
    canvas_rotate_update(p->rotate);
    g_assert_nonnull(handle(&t));
    canvas_item_set_locked(item(&t, 4), TRUE);
    page_test_run(120);
    g_assert_null(handle(&t));
    g_assert_null(canvas_rotate_handle_at(p->rotate, 320, 82));
    /* Not turned: a text box keeps its angle */
    CanvasItem* text = item(&t, 1);
    canvas_rotate_drag(text, 0, 0, FALSE);
    g_assert_cmpfloat(text->angle, ==, 0);
    page_test_close(&t);
}

/* The handle's centre for it, on the page */
static void handle_centre(const CanvasItem* it, gdouble* x, gdouble* y) {
    *x = it->x + it->w / 2.0;
    *y = it->y - 18;
    canvas_rotate_point(it->x + it->w / 2.0, it->y + it->h / 2.0, it->angle, x, y);
}

static void test_more(void) {
    if (no_display()) return;
    PageTest t;
    open_page(&t);
    CanvasPage* p = t.page;
    CanvasItem* rect = item(&t, 0);
    CanvasItem* dia = item(&t, 4);
    /* The current block, but another one alone in the selection: none */
    canvas_item_select(rect);
    g_ptr_array_set_size(p->selection, 0);
    g_ptr_array_add(p->selection, g_object_ref(dia->frame));
    canvas_rotate_update(p->rotate);
    g_assert_null(handle(&t));
    g_ptr_array_set_size(p->selection, 0);
    /* Turned by a drag: placed at once */
    canvas_rotate_update(p->rotate);
    g_assert_nonnull(handle(&t));
    canvas_rotate_drag(rect, 200, 130, FALSE);
    GskTransform* tr = gtk_fixed_get_child_transform(GTK_FIXED(p->surface), rect->frame);
    g_assert_nonnull(tr);
    g_assert_cmpint(gsk_transform_get_category(tr), <, GSK_TRANSFORM_CATEGORY_2D_TRANSLATE);
    /* Locked: not grabbed any more, even before the next frame */
    gdouble x, y;
    handle_centre(rect, &x, &y);
    g_assert_true(canvas_rotate_handle_at(p->rotate, x, y) == rect);
    canvas_item_set_locked(rect, TRUE);
    g_assert_null(canvas_rotate_handle_at(p->rotate, x, y));
    canvas_item_set_locked(rect, FALSE);
    /* Taken off the surface: not grabbed */
    canvas_rotate_update(p->rotate);
    GtkWidget* h = handle(&t);
    g_assert_nonnull(h);
    g_object_ref(h);
    gtk_fixed_remove(GTK_FIXED(p->surface), h);
    g_assert_null(canvas_rotate_handle_at(p->rotate, x, y));
    g_object_unref(h);
    /* Shown, then another shape becomes the current one (the page not
     * told: no panel): the handle moves to it on the next frames, and grabs
     * it */
    canvas_rotate_update(p->rotate);
    g_assert_nonnull(handle(&t));
    CanvasProps* props = p->props;
    p->props = NULL;
    canvas_item_select(dia);
    page_test_run(150);
    p->props = props;
    g_assert_nonnull(handle(&t));
    handle_centre(dia, &x, &y);
    g_assert_true(canvas_rotate_handle_at(p->rotate, x, y) == dia);
    page_test_close(&t);
}

static void test_new_free(void) {
    if (no_display()) return;
    CanvasPage page = {0};
    CanvasRotate* r = canvas_rotate_new(&page);
    g_assert_nonnull(r);
    canvas_rotate_free(r);
    canvas_rotate_free(NULL);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/canvas_rotate/handle", test_handle);
    g_test_add_func("/canvas_rotate/not_shown", test_not_shown);
    g_test_add_func("/canvas_rotate/more", test_more);
    g_test_add_func("/canvas_rotate/new_free", test_new_free);
    return g_test_run();
}
