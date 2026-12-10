/* Unit tests of canvas_item (rust/lookin/src/canvas/canvas_item.rs): blocks
 * made into items on a page surface (a text box with its runs, a picture,
 * shapes with a label or as lines, a table; minimum sizes, an unknown
 * kind), their frames (grip, resize handles and their sides, cursors),
 * placed and turned, bounds, locked, centred, the label typed in, styles
 * typed with pending ones, the change callback, the selection cleared, the
 * focus, a cropped picture as drawn, the note folder of pictures, and the
 * items back as a document (crops, angles, ids). Needs a display: skipped
 * without one. */
#include "canvas/canvas_item.h"
#include "canvas/canvas_text.h"
#include "display_test.h"

#include <glib/gstdio.h>

static GString* calls;

static void on_change(CanvasPage* p) {
    g_string_append_printf(calls, "change %d;", GPOINTER_TO_INT(p));
}

typedef struct {
    GtkWidget* win;
    GtkWidget* fixed;
    GtkWidget* other;
    CanvasDoc* doc;
} Page;

static void page_init(Page* p) {
    p->win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(p->win), 600, 500);
    GtkWidget* box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    p->other = gtk_button_new_with_label("other");
    gtk_box_append(GTK_BOX(box), p->other);
    p->fixed = gtk_fixed_new();
    gtk_widget_set_vexpand(p->fixed, TRUE);
    gtk_box_append(GTK_BOX(box), p->fixed);
    gtk_window_set_child(GTK_WINDOW(p->win), box);
    p->doc = canvas_doc_new();
}

static void page_show(Page* p) {
    gtk_window_present(GTK_WINDOW(p->win));
    for (gint i = 0; i < 100; i++) g_main_context_iteration(NULL, FALSE);
    while (gtk_widget_get_width(p->fixed) == 0) g_main_context_iteration(NULL, TRUE);
    for (gint i = 0; i < 50; i++) g_main_context_iteration(NULL, FALSE);
}

static void page_clear(Page* p) {
    gtk_window_destroy(GTK_WINDOW(p->win));
    canvas_doc_free(p->doc);
}

static CanvasItem* add(Page* p, CanvasBlock* b, gint n) {
    return canvas_item_add(GINT_TO_POINTER(n), p->fixed, "/nonexistent", b, on_change, TRUE);
}

/* The children of w of type t, in order */
static void collect(GtkWidget* w, GType t, GPtrArray* out) {
    if (G_TYPE_CHECK_INSTANCE_TYPE(w, t)) g_ptr_array_add(out, w);
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        collect(c, t, out);
    }
}

static GtkWidget* with_class(GtkWidget* w, const gchar* cls) {
    if (gtk_widget_has_css_class(w, cls)) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = with_class(c, cls);
        if (f != NULL) return f;
    }
    return NULL;
}

static guint count_class(GtkWidget* w, const gchar* cls, gboolean visible_only) {
    guint n = gtk_widget_has_css_class(w, cls) && (!visible_only || gtk_widget_get_visible(w)) ? 1 : 0;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        n += count_class(c, cls, visible_only);
    }
    return n;
}

static const gchar* cursor_name(GtkWidget* w) {
    GdkCursor* c = gtk_widget_get_cursor(w);
    return c != NULL ? gdk_cursor_get_name(c) : NULL;
}

static void test_text(void) {
    if (no_display()) return;
    calls = g_string_new(NULL);
    Page p;
    page_init(&p);
    CanvasBlock* b = canvas_doc_add_text(p.doc, 30, -5, 40, "Hello world\nnext");
    b->centered = TRUE;
    b->id = 7;
    b->group = 2;
    canvas_block_add_run(b, 0, 5, CANVAS_STYLE_BOLD);
    CanvasItem* it = add(&p, b, 1);
    g_assert_nonnull(it);
    g_assert_true(canvas_item_of(it->content) == it);
    g_assert_true(canvas_item_of(it->frame) == it);
    g_assert_null(canvas_item_of(p.fixed));
    g_assert_null(canvas_item_of(NULL));
    g_assert_cmpint(it->kind, ==, CANVAS_BLOCK_TEXT);
    g_assert_cmpint(it->id, ==, 7);
    g_assert_cmpint(it->group, ==, 2);
    g_assert_cmpint(it->active_point, ==, -1);
    /* Below the minimum width; placed at y 0 at least */
    g_assert_cmpint(it->w, ==, MIN_TEXT_WIDTH);
    g_assert_cmpint(it->y, ==, 0);
    gint rw, rh;
    gtk_widget_get_size_request(it->frame, &rw, &rh);
    g_assert_cmpint(rw, ==, MIN_TEXT_WIDTH);
    g_assert_cmpint(rh, ==, -1);
    gfloat fx = -1, fy = -1;
    gsk_transform_to_translate(gtk_fixed_get_child_transform(GTK_FIXED(p.fixed), it->frame), &fx, &fy);
    g_assert_cmpfloat(fx, ==, 30);
    g_assert_cmpfloat(fy, ==, 0);
    g_assert_true(canvas_item_centered(it));
    canvas_item_set_centered(it, FALSE);
    g_assert_false(canvas_item_centered(it));
    g_assert_false(canvas_item_centered(NULL));
    canvas_item_set_centered(NULL, TRUE);
    g_assert_false(canvas_item_rotatable(it));
    g_assert_false(canvas_item_rotatable(NULL));
    /* Its grip and one resize handle, bottom right */
    GtkWidget* grip = with_class(it->frame, "canvas-grip");
    g_assert_nonnull(grip);
    g_assert_cmpstr(cursor_name(grip), ==, "move");
    g_assert_cmpstr(gtk_widget_get_tooltip_text(grip), ==, "Drag to Move (Esc, then Arrows)");
    g_assert_cmpuint(count_class(it->frame, "canvas-corner", FALSE), ==, 1);
    GtkWidget* corner = with_class(it->frame, "canvas-corner");
    gint sx = 7, sy = 7;
    g_assert_true(canvas_item_resize_side(corner, &sx, &sy));
    g_assert_cmpint(sx, ==, 1);
    g_assert_cmpint(sy, ==, 1);
    g_assert_cmpstr(cursor_name(corner), ==, "nwse-resize");
    g_assert_cmpstr(gtk_widget_get_tooltip_text(corner), ==, "Drag to Resize");
    g_assert_false(canvas_item_resize_side(grip, &sx, &sy));
    g_assert_false(canvas_item_resize_side(NULL, NULL, NULL));
    g_assert_true(gtk_widget_get_focusable(it->frame));
    g_assert_true(gtk_widget_has_css_class(it->frame, "canvas-block"));
    g_assert_true(gtk_widget_has_css_class(it->content, "canvas-text"));

    /* Typed: the change called; after a styled run, styled the same */
    page_show(&p);
    g_string_truncate(calls, 0);
    GtkTextIter at;
    gtk_text_buffer_get_iter_at_offset(it->buffer, &at, 5);
    gtk_text_buffer_place_cursor(it->buffer, &at);
    gtk_text_buffer_insert_at_cursor(it->buffer, "XY", -1);
    g_assert_cmpstr(calls->str, ==, "change 1;change 1;"); /* the text, then its style */
    gtk_text_buffer_get_iter_at_offset(it->buffer, &at, 6);
    g_assert_cmpuint(canvas_text_styles_at(it->buffer, &at), ==, CANVAS_STYLE_BOLD);
    /* Pending styles toggle the ones of the text before */
    it->pending = CANVAS_STYLE_BOLD | CANVAS_STYLE_ITALIC;
    gtk_text_buffer_insert_at_cursor(it->buffer, "z", -1);
    gtk_text_buffer_get_iter_at_offset(it->buffer, &at, 7);
    g_assert_cmpuint(canvas_text_styles_at(it->buffer, &at), ==, CANVAS_STYLE_ITALIC);
    g_assert_cmpuint(it->pending, ==, 0);
    g_assert_cmpuint(it->insert_styles, ==, 0);
    /* The cursor moved: pending styles dropped */
    it->pending = CANVAS_STYLE_CODE;
    gtk_text_buffer_get_iter_at_offset(it->buffer, &at, 0);
    gtk_text_buffer_place_cursor(it->buffer, &at);
    g_assert_cmpuint(it->pending, ==, 0);
    /* At a line start: not the style of the line before */
    gtk_text_buffer_get_iter_at_line(it->buffer, &at, 1);
    canvas_text_apply_styles(it->buffer, 12, 15, CANVAS_STYLE_STRIKE);
    gtk_text_buffer_get_iter_at_line(it->buffer, &at, 1);
    gtk_text_buffer_insert(it->buffer, &at, "q", -1);
    gtk_text_buffer_get_iter_at_line(it->buffer, &at, 1);
    g_assert_cmpuint(canvas_text_styles_at(it->buffer, &at), ==, 0);
    /* A style applied: the change called */
    g_string_truncate(calls, 0);
    canvas_text_apply_styles(it->buffer, 0, 2, CANVAS_STYLE_UNDERLINE);
    g_assert_cmpstr(calls->str, !=, "");

    /* Back as a document: the runs and the centring */
    canvas_item_set_centered(it, TRUE);
    CanvasDoc* doc = canvas_items_to_doc(p.fixed);
    g_assert_cmpuint(doc->blocks->len, ==, 1);
    CanvasBlock* back = g_ptr_array_index(doc->blocks, 0);
    g_assert_cmpstr(back->text, ==, "HelloXYz world\nqnext");
    g_assert_true(back->centered);
    g_assert_cmpint(back->id, ==, 7);
    g_assert_cmpint(back->group, ==, 2);
    g_assert_cmpint(back->w, ==, MIN_TEXT_WIDTH);
    g_assert_nonnull(back->runs);
    const CanvasRun* r0 = &g_array_index(back->runs, CanvasRun, 0);
    g_assert_cmpint(r0->start, ==, 0);
    g_assert_cmpint(r0->end, ==, 2);
    g_assert_cmpuint(r0->styles, ==, CANVAS_STYLE_BOLD | CANVAS_STYLE_UNDERLINE);
    canvas_doc_free(doc);

    /* A selection cleared */
    GtkTextIter s, e;
    gtk_text_buffer_get_iter_at_offset(it->buffer, &s, 1);
    gtk_text_buffer_get_iter_at_offset(it->buffer, &e, 4);
    gtk_text_buffer_select_range(it->buffer, &e, &s);
    canvas_item_clear_text_selection(it);
    g_assert_false(gtk_text_buffer_get_has_selection(it->buffer));
    gtk_text_buffer_get_iter_at_mark(it->buffer, &s, gtk_text_buffer_get_insert(it->buffer));
    g_assert_cmpint(gtk_text_iter_get_offset(&s), ==, 4);
    canvas_item_clear_text_selection(NULL);

    /* Edited: the text view has the focus; selected: the frame */
    canvas_item_edit(it);
    g_assert_true(gtk_root_get_focus(GTK_ROOT(p.win)) == it->content);
    canvas_item_select(it);
    g_assert_true(gtk_root_get_focus(GTK_ROOT(p.win)) == it->frame);
    canvas_item_select(NULL);
    canvas_item_edit(NULL);

    /* Locked: no move cursor, the class; unlocked again */
    canvas_item_set_locked(it, TRUE);
    g_assert_true(it->locked);
    g_assert_null(cursor_name(grip));
    g_assert_null(cursor_name(corner));
    g_assert_true(gtk_widget_has_css_class(it->frame, "canvas-locked"));
    canvas_item_set_locked(it, FALSE);
    g_assert_cmpstr(cursor_name(grip), ==, "move");
    g_assert_cmpstr(cursor_name(corner), ==, "nwse-resize");
    g_assert_false(gtk_widget_has_css_class(it->frame, "canvas-locked"));
    canvas_item_set_locked(NULL, TRUE);
    page_clear(&p);
    g_string_free(calls, TRUE);
}

static void test_shapes(void) {
    if (no_display()) return;
    calls = g_string_new(NULL);
    Page p;
    page_init(&p);
    /* A rectangle with a label, turned */
    CanvasBlock* b = canvas_doc_add_shape(p.doc, 100, 80, 120, 10, CANVAS_SHAPE_RECT);
    g_free(b->stroke_color);
    b->stroke_color = NULL;
    b->stroke_width = 0;
    b->angle = 450;
    b->text = g_strdup("Label");
    b->locked = TRUE;
    CanvasItem* rect = add(&p, b, 2);
    g_assert_cmpstr(rect->stroke_color, ==, "fg");
    g_assert_cmpint(rect->stroke_width, ==, 2);
    g_assert_cmpint(rect->h, ==, MIN_SHAPE_SIZE);
    g_assert_cmpfloat_with_epsilon(rect->aspect, 120.0 / MIN_SHAPE_SIZE, 1e-9);
    g_assert_cmpfloat(rect->angle, ==, 90);
    g_assert_true(rect->locked);
    g_assert_true(gtk_widget_has_css_class(rect->frame, "canvas-locked"));
    g_assert_true(canvas_item_rotatable(rect));
    g_assert_null(with_class(rect->frame, "canvas-grip"));
    g_assert_cmpuint(count_class(rect->frame, "canvas-corner", TRUE), ==, 8);
    g_assert_null(cursor_name(rect->content));
    gint rw, rh;
    gtk_widget_get_size_request(rect->content, &rw, &rh);
    g_assert_cmpint(rw, ==, 120);
    g_assert_cmpint(rh, ==, MIN_SHAPE_SIZE);
    /* Its handles, side by side: the side of each */
    GPtrArray* corners = g_ptr_array_new();
    collect(rect->frame, GTK_TYPE_BOX, corners);
    GString* sides = g_string_new(NULL);
    for (guint i = 0; i < corners->len; i++) {
        GtkWidget* c = g_ptr_array_index(corners, i);
        gint sx, sy;
        if (canvas_item_resize_side(c, &sx, &sy)) {
            g_string_append_printf(sides, "%d,%d %s %d,%d;", sx, sy, cursor_name(c), gtk_widget_get_halign(c),
                                   gtk_widget_get_valign(c));
        }
    }
    g_assert_cmpstr(sides->str, ==,
                    "-1,-1 (null) 1,1;0,-1 (null) 3,1;1,-1 (null) 2,1;-1,0 (null) 1,3;1,0 (null) 2,3;"
                    "-1,1 (null) 1,2;0,1 (null) 3,2;1,1 (null) 2,2;");
    g_string_free(sides, TRUE);
    canvas_item_set_locked(rect, FALSE);
    g_string_truncate(sides = g_string_new(NULL), 0);
    for (guint i = 0; i < corners->len; i++) {
        GtkWidget* c = g_ptr_array_index(corners, i);
        if (canvas_item_resize_side(c, NULL, NULL)) g_string_append_printf(sides, "%s;", cursor_name(c));
    }
    g_assert_cmpstr(sides->str, ==,
                    "nwse-resize;ns-resize;nesw-resize;ew-resize;ew-resize;nesw-resize;ns-resize;nwse-resize;");
    g_string_free(sides, TRUE);
    g_ptr_array_unref(corners);
    g_assert_cmpstr(cursor_name(rect->content), ==, "move");
    /* The label */
    g_assert_nonnull(rect->label);
    g_assert_true(gtk_widget_get_visible(rect->label));
    g_assert_false(gtk_widget_get_can_target(rect->label));
    gchar* text = canvas_item_label_text(rect);
    g_assert_cmpstr(text, ==, "Label");
    g_free(text);
    g_assert_null(canvas_item_label_text(NULL));

    /* An ellipse without a label: hidden until edited */
    b = canvas_doc_add_shape(p.doc, 300, 300, 100, 60, CANVAS_SHAPE_ELLIPSE);
    CanvasItem* ell = add(&p, b, 3);
    g_assert_nonnull(ell->label);
    g_assert_false(gtk_widget_get_visible(ell->label));
    g_assert_null(canvas_item_label_text(ell));
    /* A line: no label, handles hidden, its cursor left to canvas_line */
    b = canvas_doc_add_shape(p.doc, 10, 300, 100, 60, CANVAS_SHAPE_ARROW);
    CanvasPoint pts[] = {{0, 0}, {100, 60}};
    g_array_append_vals(b->points, pts, 2);
    b->angle = 30;
    CanvasItem* line = add(&p, b, 4);
    g_assert_null(line->label);
    g_assert_cmpfloat(line->angle, ==, 0);
    g_assert_false(canvas_item_rotatable(line));
    g_assert_true(gtk_widget_has_css_class(line->frame, "canvas-line"));
    g_assert_cmpuint(count_class(line->frame, "canvas-corner", TRUE), ==, 0);
    g_assert_null(cursor_name(line->content));
    g_assert_cmpuint(line->points->len, ==, 2);
    canvas_item_set_locked(line, TRUE);
    canvas_item_set_locked(line, FALSE);
    g_assert_null(cursor_name(line->content));
    /* A pencil stroke: no label either */
    b = canvas_doc_add_shape(p.doc, 10, 10, 50, 50, CANVAS_SHAPE_FREEHAND);
    CanvasItem* pencil = add(&p, b, 5);
    g_assert_null(pencil->label);
    page_show(&p);

    /* Bounds: turned a quarter, the box on its side */
    CanvasRect r;
    canvas_item_bounds(rect, &r);
    g_assert_cmpint(r.w, ==, MIN_SHAPE_SIZE);
    g_assert_cmpint(r.h, ==, 120);
    g_assert_cmpint(r.x, ==, 100 + 60 - MIN_SHAPE_SIZE / 2);
    canvas_item_bounds(line, &r);
    g_assert_cmpint(r.x, ==, line->x);
    g_assert_cmpint(r.w, >=, line->w);
    /* Placed turned: the frame turned around its centre */
    graphene_matrix_t m;
    g_assert_true(gtk_widget_compute_transform(rect->frame, p.fixed, &m));
    graphene_point_t in = GRAPHENE_POINT_INIT(0, 0), out;
    graphene_matrix_transform_point(&m, &in, &out);
    g_assert_cmpfloat_with_epsilon(out.x, 100 + 60 + MIN_SHAPE_SIZE / 2.0, 0.01);
    g_assert_cmpfloat_with_epsilon(out.y, 80 + MIN_SHAPE_SIZE / 2.0 - 60, 0.01);
    rect->angle = 0;
    rect->x = -50;
    canvas_item_place(rect);
    g_assert_cmpint(rect->x, ==, 0);
    canvas_item_place(NULL);

    /* Edited: the label shown and focused; in_label for it and inside it */
    canvas_item_edit(ell);
    g_assert_true(gtk_widget_get_visible(ell->label));
    g_assert_true(gtk_widget_get_can_target(ell->label));
    g_assert_true(gtk_widget_has_focus(ell->label));
    g_assert_true(canvas_item_in_label(ell, ell->label));
    GtkWidget* inside = gtk_widget_get_first_child(ell->label);
    if (inside != NULL) g_assert_true(canvas_item_in_label(ell, inside));
    g_assert_false(canvas_item_in_label(ell, ell->content));
    g_assert_false(canvas_item_in_label(ell, NULL));
    g_assert_false(canvas_item_in_label(rect, rect->label));
    g_assert_false(canvas_item_in_label(line, line->content));
    /* Left empty: hidden again, not a target */
    gtk_widget_grab_focus(p.other);
    g_assert_false(gtk_widget_get_visible(ell->label));
    g_assert_false(gtk_widget_get_can_target(ell->label));
    /* Typed in: kept shown */
    canvas_item_edit(ell);
    g_string_truncate(calls, 0);
    GtkTextBuffer* lb = gtk_text_view_get_buffer(GTK_TEXT_VIEW(ell->label));
    gtk_text_buffer_insert_at_cursor(lb, "Hi", -1);
    g_assert_cmpstr(calls->str, ==, "change 3;");
    gtk_widget_grab_focus(p.other);
    g_assert_true(gtk_widget_get_visible(ell->label));
    /* A selection in it cleared */
    GtkTextIter s, e;
    gtk_text_buffer_get_bounds(lb, &s, &e);
    gtk_text_buffer_select_range(lb, &s, &e);
    canvas_item_clear_text_selection(ell);
    g_assert_false(gtk_text_buffer_get_has_selection(lb));
    /* A line: the focus leaving drops its point */
    line->active_point = 1;
    gtk_widget_grab_focus(line->frame);
    gtk_widget_grab_focus(p.other);
    g_assert_cmpint(line->active_point, ==, -1);
    /* A shape edited without a label: selected */
    canvas_item_edit(pencil);
    g_assert_true(gtk_root_get_focus(GTK_ROOT(p.win)) == pencil->frame);

    /* Back as a document */
    rect->angle = 45;
    CanvasDoc* doc = canvas_items_to_doc(p.fixed);
    g_assert_cmpuint(doc->blocks->len, ==, 4);
    CanvasBlock* br = g_ptr_array_index(doc->blocks, 0);
    g_assert_cmpint(br->shape_type, ==, CANVAS_SHAPE_RECT);
    g_assert_cmpstr(br->stroke_color, ==, "fg");
    g_assert_cmpfloat(br->angle, ==, 45);
    g_assert_cmpstr(br->text, ==, "Label");
    g_assert_cmpint(br->x, ==, 0);
    g_assert_false(br->locked);
    CanvasBlock* be = g_ptr_array_index(doc->blocks, 1);
    g_assert_cmpstr(be->text, ==, "Hi");
    CanvasBlock* bl = g_ptr_array_index(doc->blocks, 2);
    g_assert_cmpint(bl->shape_type, ==, CANVAS_SHAPE_ARROW);
    g_assert_cmpuint(bl->points->len, ==, 2);
    g_assert_cmpfloat(bl->angle, ==, 0);
    g_assert_null(bl->text);
    canvas_doc_free(doc);
    page_clear(&p);
    g_string_free(calls, TRUE);
}

static void test_others(void) {
    if (no_display()) return;
    calls = g_string_new(NULL);
    Page p;
    page_init(&p);
    /* A picture: minimum size, crop of the whole picture by default */
    CanvasBlock* b = canvas_doc_add_image(p.doc, 5, 6, 10, 200, "media/0001.png");
    b->crop_x = 0.25;
    b->crop_w = 0;
    b->start_id = 3;
    b->end_id = 4;
    CanvasItem* pic = add(&p, b, 6);
    g_assert_cmpint(pic->w, ==, MIN_IMAGE_SIZE);
    g_assert_cmpint(pic->h, ==, 200);
    g_assert_cmpfloat(pic->crop_w, ==, 1.0);
    g_assert_cmpfloat(pic->crop_h, ==, 1.0);
    g_assert_cmpfloat(pic->crop_x, ==, 0.25);
    g_assert_cmpfloat_with_epsilon(pic->aspect, MIN_IMAGE_SIZE / 200.0, 1e-9);
    g_assert_cmpint(pic->start_id, ==, 3);
    g_assert_cmpint(pic->end_id, ==, 4);
    g_assert_cmpstr(cursor_name(pic->content), ==, "move");
    g_assert_nonnull(with_class(pic->frame, "canvas-grip"));
    canvas_item_set_locked(pic, TRUE);
    g_assert_null(cursor_name(pic->content));
    canvas_item_set_dir(pic, "/elsewhere");
    canvas_item_set_dir(NULL, "/elsewhere");
    /* A table: its minimum size, its cells */
    b = canvas_doc_add_table(p.doc, 50, 60, 2, 3);
    canvas_table_set_cell(b, 1, 2, "cell");
    canvas_table_set_col_width(b, 1, 77);
    gint cols_w = b->w; /* the columns' widths with the borders */
    b->w = 10;
    b->h = 300;
    CanvasItem* tbl = add(&p, b, 7);
    g_assert_cmpint(tbl->w, ==, 80);
    g_assert_cmpint(tbl->h, ==, 300);
    g_assert_nonnull(tbl->table_block);
    g_assert_cmpstr(canvas_table_get_cell(tbl->table_block, 1, 2), ==, "cell");
    gint rw, rh;
    gtk_widget_get_size_request(tbl->frame, &rw, &rh);
    g_assert_cmpint(rw, ==, 80);
    g_assert_cmpint(rh, ==, 300);
    /* An unknown kind, no block, no surface: nothing */
    b = canvas_doc_add_text(p.doc, 0, 0, 100, "x");
    b->kind = (CanvasBlockKind)9;
    g_assert_null(add(&p, b, 8));
    g_assert_null(canvas_item_add(NULL, p.fixed, NULL, NULL, NULL, FALSE));
    g_assert_null(canvas_item_add(NULL, NULL, NULL, b, NULL, FALSE));
    page_show(&p);
    g_assert_cmpstr(calls->str, ==, "");

    CanvasDoc* doc = canvas_items_to_doc(p.fixed);
    g_assert_cmpuint(doc->blocks->len, ==, 2);
    CanvasBlock* bp = g_ptr_array_index(doc->blocks, 0);
    g_assert_cmpint(bp->kind, ==, CANVAS_BLOCK_IMAGE);
    g_assert_cmpstr(bp->src, ==, "media/0001.png");
    g_assert_cmpfloat(bp->crop_x, ==, 0.25);
    g_assert_cmpfloat(bp->crop_w, ==, 1.0);
    g_assert_true(bp->locked);
    g_assert_cmpint(bp->start_id, ==, 3);
    CanvasBlock* bt = g_ptr_array_index(doc->blocks, 1);
    g_assert_cmpint(bt->kind, ==, CANVAS_BLOCK_TABLE);
    g_assert_cmpint(bt->table_rows, ==, 2);
    g_assert_cmpint(bt->table_cols, ==, 3);
    g_assert_cmpint(bt->w, ==, cols_w); /* set by the columns' widths */
    g_assert_cmpstr(canvas_table_get_cell(bt, 1, 2), ==, "cell");
    g_assert_cmpint(canvas_table_get_col_width(bt, 1), ==, 77);
    canvas_doc_free(doc);
    page_clear(&p);
    g_string_free(calls, TRUE);
}

/* The colour at (x, y) of widget w as drawn, 0xRRGGBB */
static guint pixel_at(GtkWidget* w, gint x, gint y) {
    gint width = gtk_widget_get_width(w), height = gtk_widget_get_height(w);
    GdkPaintable* paintable = gtk_widget_paintable_new(w);
    GtkSnapshot* snapshot = gtk_snapshot_new();
    gdk_paintable_snapshot(paintable, snapshot, width, height);
    GskRenderNode* node = gtk_snapshot_free_to_node(snapshot);
    g_object_unref(paintable);
    g_assert_nonnull(node);
    cairo_surface_t* img = cairo_image_surface_create(CAIRO_FORMAT_RGB24, width, height);
    cairo_t* cr = cairo_create(img);
    gsk_render_node_draw(node, cr);
    cairo_destroy(cr);
    gsk_render_node_unref(node);
    cairo_surface_flush(img);
    guint32 px = *(guint32*)(cairo_image_surface_get_data(img) + y * cairo_image_surface_get_stride(img) + 4 * x);
    cairo_surface_destroy(img);
    return px & 0xffffff;
}

static void test_more(void) {
    if (no_display()) return;
    calls = g_string_new(NULL);
    Page p;
    page_init(&p);
    /* A note folder with a picture: red on its left half, blue on its right */
    gchar* dir = g_dir_make_tmp("canvas-item-XXXXXX", NULL);
    gchar* media = g_build_filename(dir, "media", NULL);
    g_mkdir_with_parents(media, 0755);
    GdkPixbuf* pb = gdk_pixbuf_new(GDK_COLORSPACE_RGB, FALSE, 8, 2, 1);
    guchar* px = gdk_pixbuf_get_pixels(pb);
    px[0] = 255, px[1] = 0, px[2] = 0, px[3] = 0, px[4] = 0, px[5] = 255;
    gchar* png = g_build_filename(media, "two.png", NULL);
    g_assert_true(gdk_pixbuf_save(pb, png, "png", NULL, NULL));
    g_object_unref(pb);
    /* Its right half cropped: blue all over; its height at least 24 */
    CanvasBlock* b = canvas_doc_add_image(p.doc, 10, 10, 60, 10, "media/two.png");
    b->crop_x = 0.5;
    b->crop_w = 0.5;
    b->crop_y = 0;
    b->crop_h = 1;
    CanvasItem* pic = canvas_item_add(GINT_TO_POINTER(1), p.fixed, dir, b, on_change, TRUE);
    g_assert_cmpint(pic->h, ==, MIN_IMAGE_SIZE);
    /* A shape narrower than 16, a diamond: turned */
    b = canvas_doc_add_shape(p.doc, 200, 10, 40, 40, CANVAS_SHAPE_DIAMOND);
    b->w = 4; /* (canvas_doc_add_shape() keeps 16 too) */
    CanvasItem* dia = add(&p, b, 2);
    g_assert_cmpint(dia->w, ==, MIN_SHAPE_SIZE);
    g_assert_true(canvas_item_rotatable(dia));
    /* A table lower than 40 */
    b = canvas_doc_add_table(p.doc, 300, 10, 1, 1);
    b->h = 10;
    CanvasItem* tbl = add(&p, b, 3);
    g_assert_cmpint(tbl->h, ==, 40);
    /* A text box (no id: the document gives one) and a line */
    b = canvas_doc_add_text(p.doc, 10, 200, 120, "one\ntwo\nthree");
    b->id = 0;
    CanvasItem* text = add(&p, b, 4);
    b = canvas_doc_add_shape(p.doc, 300, 200, 100, 60, CANVAS_SHAPE_LINE);
    CanvasPoint pts[] = {{0, 0}, {100, 60}};
    g_array_append_vals(b->points, pts, 2);
    CanvasItem* line = add(&p, b, 5);
    page_show(&p);
    gint64 end = g_get_monotonic_time() + 3 * G_USEC_PER_SEC;
    while ((gtk_widget_get_height(text->frame) == 0 || gtk_widget_get_width(pic->content) == 0) &&
           g_get_monotonic_time() < end) {
        g_main_context_iteration(NULL, FALSE);
    }
    g_assert_cmphex(pixel_at(pic->content, gtk_widget_get_width(pic->content) / 4,
                             gtk_widget_get_height(pic->content) / 2), ==, 0x0000ff);
    /* Its note folder only for a picture */
    canvas_item_set_dir(text, "/elsewhere");
    g_assert_null(g_object_get_data(G_OBJECT(text->frame), "note-dir"));
    canvas_item_set_dir(pic, dir);
    g_assert_cmpstr(g_object_get_data(G_OBJECT(pic->frame), "note-dir"), ==, dir);
    /* Bounds: the frame's height for a text box; a line never turned */
    CanvasRect r;
    canvas_item_bounds(text, &r);
    g_assert_cmpint(r.h, ==, gtk_widget_get_height(text->frame));
    g_assert_cmpint(r.h, >, text->h);
    line->angle = 45;
    canvas_item_bounds(line, &r);
    g_assert_cmpint(r.x, ==, line->x);
    g_assert_cmpint(r.y, ==, line->y);
    /* Back as a document: the crop, no angle for the line, an id */
    CanvasDoc* doc = canvas_items_to_doc(p.fixed);
    CanvasBlock* bp = g_ptr_array_index(doc->blocks, 0);
    g_assert_cmpfloat(bp->crop_x, ==, 0.5);
    g_assert_cmpfloat(bp->crop_h, ==, 1.0);
    CanvasBlock* bt = g_ptr_array_index(doc->blocks, 3);
    g_assert_cmpint(bt->kind, ==, CANVAS_BLOCK_TEXT);
    g_assert_cmpint(bt->id, >, 0);
    CanvasBlock* bl = g_ptr_array_index(doc->blocks, 4);
    g_assert_cmpfloat(bl->angle, ==, 0);
    canvas_doc_free(doc);
    pic->crop_h = 0.5;
    doc = canvas_items_to_doc(p.fixed);
    bp = g_ptr_array_index(doc->blocks, 0);
    g_assert_cmpfloat(bp->crop_h, ==, 0.5);
    canvas_doc_free(doc);
    page_clear(&p);
    g_unlink(png);
    g_rmdir(media);
    g_rmdir(dir);
    g_free(png);
    g_free(media);
    g_free(dir);
    g_string_free(calls, TRUE);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/canvas_item/text", test_text);
    g_test_add_func("/canvas_item/shapes", test_shapes);
    g_test_add_func("/canvas_item/others", test_others);
    g_test_add_func("/canvas_item/more", test_more);
    return g_test_run();
}
