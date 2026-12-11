/* Unit tests of canvas_page (rust/lookin/src/canvas/canvas_page.rs): a
 * page made and freed; the focus and the selection (focused and current
 * item, focus_next, select_alone / toggle / box / all, groups, locked
 * blocks, focus_changed); changes with undo and redo, autosave, save_now,
 * load, prune_media; blocks removed, copied (pictures of another note
 * copied over, bindings and groups kept among the copies), moved, reordered,
 * styled; new text boxes, shapes, tables, pictures (scaled down), their
 * place; the tool and the panel. Needs a display: skipped without one. */
#include "display_test.h"

#include "canvas/canvas_geometry.h"
#include "canvas_page_test.h"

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

static GtkWidget* focus(PageTest* t) {
    return gtk_root_get_focus(GTK_ROOT(t->win));
}

/* The tooltip of the first widget under w that has one starting with
 * start, or NULL */
static const gchar* tooltip_from(GtkWidget* w, const gchar* start) {
    const gchar* tip = gtk_widget_get_tooltip_text(w);
    if (tip != NULL && g_str_has_prefix(tip, start)) return tip;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        const gchar* found = tooltip_from(c, start);
        if (found != NULL) return found;
    }
    return NULL;
}

/* The indexes of the selected blocks, "0 2" */
static gchar* selected(PageTest* t, GPtrArray* items) {
    GString* s = g_string_new(NULL);
    for (guint i = 0; i < items->len; i++) {
        CanvasItem* it = g_ptr_array_index(items, i);
        for (guint k = 0; k < n_items(t); k++) {
            if (item(t, k) == it) g_string_append_printf(s, "%s%u", s->len > 0 ? " " : "", k);
        }
    }
    g_ptr_array_unref(items);
    return g_string_free(s, FALSE);
}

#define ASSERT_SELECTED(t, want)                                                                                    \
    do {                                                                                                            \
        gchar* got_ = selected(t, canvas_page_selected((t)->page));                                                 \
        g_assert_cmpstr(got_, ==, want);                                                                            \
        g_free(got_);                                                                                               \
    } while (0)

/* 0: a rectangle, 1: an ellipse, 2: a text box, 3: a locked rectangle,
 * 4 and 5: grouped shapes, 6: a picture */
static void open_page(PageTest* t) {
    CanvasDoc* doc = canvas_doc_new();
    canvas_doc_add_shape(doc, 100, 100, 80, 60, CANVAS_SHAPE_RECT);
    canvas_doc_add_shape(doc, 300, 100, 60, 60, CANVAS_SHAPE_ELLIPSE);
    canvas_doc_add_text(doc, 100, 300, 200, "Hello");
    CanvasBlock* locked = canvas_doc_add_shape(doc, 500, 300, 50, 50, CANVAS_SHAPE_RECT);
    locked->locked = TRUE;
    canvas_doc_add_shape(doc, 600, 100, 40, 40, CANVAS_SHAPE_DIAMOND)->group = 3;
    canvas_doc_add_shape(doc, 700, 100, 40, 40, CANVAS_SHAPE_DIAMOND)->group = 3;
    canvas_doc_add_image(doc, 50, 500, 60, 40, "media/0001.png");
    page_test_open(t, doc);
    gchar* png = g_build_filename(t->dir, "media", "0001.png", NULL);
    page_test_png(png, 6, 4, 0xff0000ff);
    g_free(png);
}

static void test_new_free(void) {
    if (no_display()) return;
    AppData app = {0};
    CanvasPage* p = canvas_page_new(&app);
    g_assert_true(p->app == &app);
    g_assert_true(p->snap_grid);
    g_assert_nonnull(p->history);
    g_assert_nonnull(p->selection);
    g_assert_cmpuint(p->selection->len, ==, 0);
    g_assert_null(p->dir);
    g_assert_cmpint(p->tool, ==, CANVAS_TOOL_SELECT);
    canvas_page_free(p);
}

static void test_selection(void) {
    if (no_display()) return;
    PageTest t;
    open_page(&t);
    CanvasPage* p = t.page;
    /* Opened: nothing focused; the first block focused by focus_next */
    g_assert_null(canvas_page_focused_item(p));
    canvas_page_focus_next(p, NULL, 1);
    page_test_run(20);
    g_assert_true(canvas_page_focused_item(p) == item(&t, 0));
    g_assert_true(canvas_page_focused_widget(p) == item(&t, 0)->frame);
    ASSERT_SELECTED(&t, "0");
    /* Deselected: the page focused, nothing current */
    canvas_page_deselect(p);
    g_assert_true(focus(&t) == p->surface);
    g_assert_null(canvas_page_focused_item(p));
    g_assert_null(canvas_page_current_item(p));
    ASSERT_SELECTED(&t, "");
    /* focus_next: from nothing, the first or the last; wraps */
    canvas_page_focus_next(p, NULL, 1);
    g_assert_true(focus(&t) == item(&t, 0)->frame);
    canvas_page_focus_next(p, NULL, -1);
    g_assert_true(focus(&t) == item(&t, 6)->frame);
    canvas_page_focus_next(p, item(&t, 6), 1);
    g_assert_true(focus(&t) == item(&t, 0)->frame);
    canvas_page_focus_next(p, item(&t, 0), -1);
    g_assert_true(focus(&t) == item(&t, 6)->frame);
    canvas_page_focus_next(p, item(&t, 2), 1);
    g_assert_true(focus(&t) == item(&t, 3)->frame);
    /* The last focus restored after the focus left the page */
    gtk_widget_grab_focus(p->zoom_button);
    page_test_run(20);
    g_assert_null(canvas_page_focused_item(p));
    g_assert_true(canvas_page_current_item(p) == item(&t, 3));
    g_assert_true(canvas_page_is_selected(p, item(&t, 3)));
    canvas_page_restore_focus(p);
    g_assert_true(focus(&t) == item(&t, 3)->frame);
    /* Toggle: added with the current block; a group comes whole */
    canvas_item_select(item(&t, 0));
    canvas_page_select_toggle(p, item(&t, 1));
    ASSERT_SELECTED(&t, "0 1");
    g_assert_true(focus(&t) == item(&t, 1)->frame);
    canvas_page_select_toggle(p, item(&t, 4));
    ASSERT_SELECTED(&t, "0 1 4 5");
    g_assert_true(canvas_page_is_selected(p, item(&t, 5)));
    g_assert_false(canvas_page_is_selected(p, item(&t, 2)));
    g_assert_false(canvas_page_is_selected(p, NULL));
    /* Taken out: the group goes whole; the focused one out: the last one focused */
    canvas_page_select_toggle(p, item(&t, 5));
    ASSERT_SELECTED(&t, "0 1");
    g_assert_true(focus(&t) == item(&t, 1)->frame);
    canvas_page_select_toggle(p, item(&t, 1));
    ASSERT_SELECTED(&t, "0");
    g_assert_true(focus(&t) == item(&t, 0)->frame);
    canvas_page_select_toggle(p, item(&t, 0));
    ASSERT_SELECTED(&t, "");
    g_assert_true(focus(&t) == p->surface);
    canvas_page_select_toggle(p, NULL);
    /* Alone: a block of a group brings its group */
    canvas_page_select_alone(p, item(&t, 5));
    canvas_item_select(item(&t, 5));
    ASSERT_SELECTED(&t, "4 5");
    canvas_page_select_alone(p, item(&t, 1));
    canvas_item_select(item(&t, 1));
    ASSERT_SELECTED(&t, "1");
    canvas_page_select_alone(p, NULL);
    /* All: not the locked one, the top block focused */
    canvas_page_select_all(p);
    ASSERT_SELECTED(&t, "0 1 2 4 5 6");
    g_assert_true(focus(&t) == item(&t, 6)->frame);
    gchar* unl = selected(&t, canvas_page_selected_unlocked(p));
    g_assert_cmpstr(unl, ==, "0 1 2 4 5 6");
    g_free(unl);
    /* A box: the blocks wholly in it, not locked ones; extend keeps */
    canvas_page_deselect(p);
    canvas_page_select_box(p, 90, 90, 300, 100, FALSE);
    ASSERT_SELECTED(&t, "0 1");
    g_assert_true(focus(&t) == item(&t, 1)->frame);
    /* (one only partly in it: left out) */
    canvas_page_select_box(p, 90, 90, 250, 100, FALSE);
    ASSERT_SELECTED(&t, "0");
    /* (an empty box clears the set; the focused block stays current) */
    canvas_page_select_box(p, 480, 280, 100, 100, FALSE);
    ASSERT_SELECTED(&t, "0");
    g_assert_cmpuint(p->selection->len, ==, 0);
    canvas_item_select(item(&t, 2));
    canvas_page_select_box(p, 590, 90, 60, 60, TRUE);
    ASSERT_SELECTED(&t, "2 4 5");
    /* focus_changed: a block outside the selection, alone (with its group) */
    canvas_page_focus_changed(p, item(&t, 1)->frame);
    g_assert_cmpuint(p->selection->len, ==, 0);
    canvas_page_focus_changed(p, item(&t, 4)->frame);
    g_assert_cmpuint(p->selection->len, ==, 2);
    canvas_page_focus_changed(p, NULL);
    canvas_page_focus_changed(p, p->zoom_button);
    g_assert_cmpuint(p->selection->len, ==, 2);
    canvas_page_selection_clear(p);
    g_assert_cmpuint(p->selection->len, ==, 0);
    g_assert_false(gtk_widget_has_css_class(item(&t, 4)->frame, "canvas-selected"));
    /* The box of a block: its frame at least */
    gint bx, by, bw, bh;
    canvas_page_item_box(item(&t, 2), &bx, &by, &bw, &bh);
    g_assert_cmpint(bx, ==, 100);
    g_assert_cmpint(by, ==, 300);
    g_assert_cmpint(bw, >=, 200);
    g_assert_cmpint(bh, >=, gtk_widget_get_height(item(&t, 2)->frame));
    page_test_close(&t);
}

static void test_groups_locks(void) {
    if (no_display()) return;
    PageTest t;
    open_page(&t);
    CanvasPage* p = t.page;
    /* One block: no group; two: a group, a new number */
    canvas_page_select_alone(p, item(&t, 0));
    canvas_item_select(item(&t, 0));
    g_assert_false(canvas_page_can_group(p));
    g_assert_false(canvas_page_can_ungroup(p));
    canvas_page_select_toggle(p, item(&t, 1));
    g_assert_true(canvas_page_can_group(p));
    canvas_page_group_selected(p);
    g_assert_cmpint(item(&t, 0)->group, ==, 4);
    g_assert_cmpint(item(&t, 1)->group, ==, 4);
    g_assert_false(canvas_page_can_group(p));
    g_assert_true(canvas_page_can_ungroup(p));
    g_assert_true(canvas_history_can_undo(p->history));
    /* Ungrouped: both stay selected */
    canvas_page_ungroup_selected(p);
    g_assert_cmpint(item(&t, 0)->group, ==, 0);
    ASSERT_SELECTED(&t, "0 1");
    canvas_page_ungroup_selected(p); /* nothing to ungroup */
    /* Locked: toggled for all; one unlocked among them locks all */
    canvas_page_select_toggle(p, item(&t, 3));
    ASSERT_SELECTED(&t, "0 1 3");
    canvas_page_toggle_lock(p);
    g_assert_true(item(&t, 0)->locked);
    g_assert_true(item(&t, 1)->locked);
    g_assert_true(item(&t, 3)->locked);
    canvas_page_toggle_lock(p);
    g_assert_false(item(&t, 0)->locked);
    g_assert_false(item(&t, 3)->locked);
    canvas_page_toggle_lock(p);
    /* Movable: not locked, not in a group holding a locked block */
    canvas_item_set_locked(item(&t, 0), FALSE);
    canvas_item_set_locked(item(&t, 1), FALSE);
    item(&t, 4)->group = 3;
    canvas_item_set_locked(item(&t, 4), TRUE);
    canvas_page_select_all(p);
    canvas_page_select_toggle(p, item(&t, 3));
    canvas_page_select_toggle(p, item(&t, 4));
    gchar* mv = selected(&t, canvas_page_selected_movable(p));
    g_assert_cmpstr(mv, ==, "0 1 2 6");
    g_free(mv);
    /* A removed block leaves a group of one: no group any more */
    canvas_item_set_locked(item(&t, 4), FALSE);
    canvas_page_remove_item(item(&t, 4));
    g_assert_cmpint(item(&t, 4)->group, ==, 0);
    page_test_close(&t);
}

static void test_changes(void) {
    if (no_display()) return;
    PageTest t;
    open_page(&t);
    CanvasPage* p = t.page;
    g_assert_false(p->dirty);
    g_assert_false(canvas_history_can_undo(p->history));
    /* A change: undoable, saved shortly after */
    canvas_page_select_alone(p, item(&t, 0));
    canvas_item_select(item(&t, 0));
    canvas_page_move_selected(p, 10, -5);
    g_assert_cmpint(item(&t, 0)->x, ==, 110);
    g_assert_cmpint(item(&t, 0)->y, ==, 95);
    g_assert_true(p->dirty);
    g_assert_cmpuint(p->save_source, !=, 0);
    page_test_run(1000);
    g_assert_false(p->dirty);
    CanvasDoc* saved = canvas_doc_load(t.dir, NULL);
    g_assert_cmpint(((CanvasBlock*)g_ptr_array_index(saved->blocks, 0))->x, ==, 110);
    canvas_doc_free(saved);
    /* Moved at the page edge: kept together */
    canvas_page_select_toggle(p, item(&t, 1));
    canvas_page_move_selected(p, -200, 0);
    g_assert_cmpint(item(&t, 0)->x, ==, 0);
    g_assert_cmpint(item(&t, 1)->x, ==, 190);
    /* Undo, redo */
    canvas_page_undo(p, FALSE);
    g_assert_cmpint(item(&t, 0)->x, ==, 110);
    g_assert_true(focus(&t) == p->surface);
    canvas_page_undo(p, TRUE);
    g_assert_cmpint(item(&t, 0)->x, ==, 0);
    canvas_page_undo(p, TRUE); /* nothing to redo */
    g_assert_cmpint(item(&t, 0)->x, ==, 0);
    /* Not while a drag is under way */
    p->band = gtk_label_new(NULL);
    canvas_page_undo(p, FALSE);
    g_assert_cmpint(item(&t, 0)->x, ==, 0);
    g_object_ref_sink(p->band);
    g_object_unref(p->band);
    p->band = NULL;
    /* save_now: written at once */
    g_assert_true(canvas_page_save_now(p));
    g_assert_false(p->dirty);
    g_assert_cmpuint(p->save_source, ==, 0);
    /* remember: a state pushed; state: the page as XML */
    canvas_page_remember(p);
    gchar* state = canvas_page_state(p);
    g_assert_true(g_str_has_prefix(state, "<?xml"));
    g_assert_nonnull(strstr(state, "Hello"));
    g_free(state);
    /* The extent: the blocks with a margin */
    canvas_page_update_extent(p);
    gint w, h;
    gtk_widget_get_size_request(p->surface, &w, &h);
    g_assert_cmpint(w, ==, 740 + 400);
    g_assert_cmpint(h, >=, 540 + 400);
    /* Loaded again: the history dropped, Select */
    canvas_page_set_tool(p, CANVAS_TOOL_RECT);
    guint gen = p->generation;
    canvas_page_load(p, t.dir, "Again");
    g_assert_cmpuint(p->generation, ==, gen + 1);
    g_assert_false(canvas_history_can_undo(p->history));
    g_assert_cmpint(p->tool, ==, CANVAS_TOOL_SELECT);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(p->title)), ==, "Again");
    g_assert_cmpuint(n_items(&t), ==, 7);
    /* A missing note: an empty page, a warning */
    gchar* missing = g_build_filename(t.base, "missing", NULL);
    g_test_expect_message(NULL, G_LOG_LEVEL_WARNING, "canvas: cannot read*");
    canvas_page_load(p, missing, NULL);
    g_test_assert_expected_messages();
    g_assert_cmpuint(n_items(&t), ==, 0);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(p->title)), ==, "");
    canvas_page_load(p, t.dir, "Note");
    g_free(missing);
    /* Media no block uses: pruned */
    gchar* stray = g_build_filename(t.dir, "media", "0099.png", NULL);
    page_test_png(stray, 2, 2, 0);
    canvas_page_prune_media(p);
    g_assert_false(g_file_test(stray, G_FILE_TEST_EXISTS));
    gchar* used = g_build_filename(t.dir, "media", "0001.png", NULL);
    g_assert_true(g_file_test(used, G_FILE_TEST_EXISTS));
    g_free(used);
    g_free(stray);
    /* No note: nothing remembered or scheduled */
    gchar* dir = p->dir;
    p->dir = NULL;
    canvas_page_remember(p);
    canvas_page_schedule_save(p);
    g_assert_false(canvas_history_can_undo(p->history));
    g_assert_false(p->dirty);
    p->dir = dir;
    page_test_close(&t);
}

static void test_blocks(void) {
    if (no_display()) return;
    PageTest t;
    open_page(&t);
    CanvasPage* p = t.page;
    /* The selected blocks as a document, in page order */
    canvas_page_select_alone(p, item(&t, 2));
    canvas_item_select(item(&t, 2));
    canvas_page_select_toggle(p, item(&t, 0));
    CanvasDoc* doc = canvas_page_selected_doc(p);
    g_assert_cmpuint(doc->blocks->len, ==, 2);
    g_assert_cmpint(((CanvasBlock*)g_ptr_array_index(doc->blocks, 0))->kind, ==, CANVAS_BLOCK_SHAPE);
    g_assert_cmpint(((CanvasBlock*)g_ptr_array_index(doc->blocks, 1))->kind, ==, CANVAS_BLOCK_TEXT);
    /* Copies: new ids, offset, kept on the page, selected */
    gint top = item(&t, 6)->id;
    g_assert_cmpuint(canvas_page_add_copies(p, doc, -150, 10, t.dir), ==, 2);
    canvas_doc_free(doc);
    g_assert_cmpuint(n_items(&t), ==, 9);
    g_assert_cmpint(item(&t, 7)->x, ==, 0);
    g_assert_cmpint(item(&t, 7)->y, ==, 110);
    g_assert_cmpint(item(&t, 7)->id, ==, top + 1);
    g_assert_cmpint(item(&t, 8)->id, ==, top + 2);
    ASSERT_SELECTED(&t, "7 8");
    g_assert_cmpuint(canvas_page_add_copies(p, NULL, 0, 0, NULL), ==, 0);
    /* From another note: its picture copied over; a line bound to a block
     * copied with it stays bound, else lets go; a group a new number */
    gchar* other = g_build_filename(t.base, "other", NULL);
    gchar* png = g_build_filename(other, "media", "0001.png", NULL);
    page_test_png(png, 4, 4, 0x00ff00ff);
    doc = canvas_doc_new();
    CanvasBlock* img = canvas_doc_add_image(doc, 10, 10, 30, 30, "media/0001.png");
    img->id = 50;
    img->group = 3;
    CanvasBlock* sh = canvas_doc_add_shape(doc, 60, 10, 30, 30, CANVAS_SHAPE_RECT);
    sh->id = 51;
    sh->group = 3;
    CanvasBlock* line = canvas_doc_add_shape(doc, 10, 60, 100, 100, CANVAS_SHAPE_ARROW);
    line->id = 52;
    line->start_id = 50;
    line->end_id = 77;
    CanvasPoint pts[] = {{10, 10}, {90, 90}};
    g_array_append_vals(line->points, pts, 2);
    canvas_doc_add_image(doc, 10, 10, 30, 30, "media/0404.png"); /* missing: skipped */
    g_test_expect_message(NULL, G_LOG_LEVEL_WARNING, "canvas: cannot copy the picture*");
    g_assert_cmpuint(canvas_page_add_copies(p, doc, 0, 0, other), ==, 3);
    g_test_assert_expected_messages();
    canvas_doc_free(doc);
    CanvasItem* ci = item(&t, 9);
    g_assert_cmpstr(ci->src, !=, "media/0001.png");
    gchar* copied = g_build_filename(t.dir, ci->src, NULL);
    g_assert_true(g_file_test(copied, G_FILE_TEST_IS_REGULAR));
    g_free(copied);
    g_assert_cmpint(ci->group, ==, 4);
    g_assert_cmpint(item(&t, 10)->group, ==, 4);
    g_assert_cmpint(item(&t, 11)->start_id, ==, ci->id);
    g_assert_cmpint(item(&t, 11)->end_id, ==, 0);
    g_free(png);
    g_free(other);
    /* Removed: not the locked ones */
    canvas_page_select_all(p);
    canvas_page_select_toggle(p, item(&t, 3));
    canvas_page_remove_selected(p);
    g_assert_cmpuint(n_items(&t), ==, 1);
    g_assert_true(item(&t, 0)->locked);
    g_assert_true(focus(&t) == p->surface);
    canvas_page_undo(p, FALSE);
    g_assert_cmpuint(n_items(&t), ==, 12);
    /* Two groups copied: a new number each */
    doc = canvas_doc_new();
    for (gint i = 0; i < 4; i++) canvas_doc_add_shape(doc, 10 + 50 * i, 10, 30, 30, CANVAS_SHAPE_RECT)->group = 1 + i / 2;
    g_assert_cmpuint(canvas_page_add_copies(p, doc, 0, 0, NULL), ==, 4);
    canvas_doc_free(doc);
    g_assert_cmpint(item(&t, 12)->group, ==, 5);
    g_assert_cmpint(item(&t, 13)->group, ==, 5);
    g_assert_cmpint(item(&t, 14)->group, ==, 6);
    g_assert_cmpint(item(&t, 15)->group, ==, 6);
    page_test_close(&t);
}

static void test_order_style(void) {
    if (no_display()) return;
    PageTest t;
    open_page(&t);
    CanvasPage* p = t.page;
    CanvasItem* a = item(&t, 0);
    CanvasItem* b = item(&t, 1);
    /* One step up, then to the front, back down, to the back */
    canvas_page_select_alone(p, a);
    canvas_item_select(a);
    canvas_page_reorder_selected(p, 1);
    g_assert_true(item(&t, 1) == a);
    canvas_page_reorder_selected(p, 2);
    g_assert_true(item(&t, 6) == a);
    canvas_page_reorder_selected(p, -1);
    g_assert_true(item(&t, 5) == a);
    canvas_page_reorder_selected(p, -2);
    g_assert_true(item(&t, 0) == a);
    /* Two together keep their order; a step does not pass a selected one */
    canvas_page_select_toggle(p, b);
    canvas_page_reorder_selected(p, 2);
    g_assert_true(item(&t, 5) == a);
    g_assert_true(item(&t, 6) == b);
    canvas_page_reorder_selected(p, 1);
    g_assert_true(item(&t, 5) == a);
    canvas_page_reorder_selected(p, -2);
    g_assert_true(item(&t, 0) == a);
    g_assert_true(item(&t, 1) == b);
    /* A style */
    CanvasShapeStyle st = {(gchar*)"red", CANVAS_FILL_SOLID, 3, TRUE};
    canvas_page_apply_style(a, &st);
    g_assert_cmpstr(a->stroke_color, ==, "red");
    g_assert_cmpint(a->fill_style, ==, CANVAS_FILL_SOLID);
    g_assert_cmpint(a->stroke_width, ==, 3);
    g_assert_true(a->rough);
    page_test_close(&t);
}

static void test_new_blocks(void) {
    if (no_display()) return;
    PageTest t;
    open_page(&t);
    CanvasPage* p = t.page;
    /* Where: at the pointer, below the focused block, or the view's corner */
    gint x, y;
    p->pointer_in = TRUE;
    p->pointer_x = 33.7;
    p->pointer_y = 44.2;
    canvas_page_new_position(p, TRUE, &x, &y);
    g_assert_cmpint(x, ==, 33);
    g_assert_cmpint(y, ==, 44);
    canvas_item_select(item(&t, 0));
    canvas_page_new_position(p, FALSE, &x, &y);
    g_assert_cmpint(x, ==, 100);
    g_assert_cmpint(y, ==, 100 + MAX(60, gtk_widget_get_height(item(&t, 0)->frame)) + CANVAS_NEW_OFFSET);
    /* (a text box: below its frame, taller than its height) */
    canvas_page_deselect(p);
    canvas_item_select(item(&t, 2));
    page_test_run(20);
    gint fh = gtk_widget_get_height(item(&t, 2)->frame);
    g_assert_cmpint(fh, >, item(&t, 2)->h);
    canvas_page_new_position(p, FALSE, &x, &y);
    g_assert_cmpint(y, ==, 300 + fh + CANVAS_NEW_OFFSET);
    canvas_page_deselect(p);
    p->pointer_in = FALSE;
    canvas_page_new_position(p, TRUE, &x, &y);
    gint ox, oy;
    canvas_viewport_origin(p->viewport, &ox, &oy);
    g_assert_cmpint(x, ==, ox + CANVAS_NEW_OFFSET);
    g_assert_cmpint(y, ==, oy + CANVAS_NEW_OFFSET);
    /* A text box: typed in */
    CanvasItem* it = canvas_page_new_text_box(p, 20, 30, "typed");
    g_assert_cmpint(it->kind, ==, CANVAS_BLOCK_TEXT);
    g_assert_true(focus(&t) == it->content);
    g_assert_cmpint(it->id, ==, 8);
    g_assert_true(canvas_history_can_undo(p->history));
    /* A shape in the page's style, selected */
    p->style.stroke_width = 4;
    it = canvas_page_new_shape(p, 40, 50, 70, 80, CANVAS_SHAPE_ELLIPSE);
    g_assert_cmpint(it->shape_type, ==, CANVAS_SHAPE_ELLIPSE);
    g_assert_cmpint(it->stroke_width, ==, 4);
    g_assert_cmpint(it->w, ==, 70);
    g_assert_true(focus(&t) == it->frame);
    /* A table */
    it = canvas_page_new_table(p, 60, 70, 2, 4);
    g_assert_cmpint(it->kind, ==, CANVAS_BLOCK_TABLE);
    g_assert_true(focus(&t) == it->frame);
    CanvasDoc* doc = page_test_doc(&t);
    CanvasBlock* tb = g_ptr_array_index(doc->blocks, doc->blocks->len - 1);
    g_assert_cmpint(tb->table_rows, ==, 2);
    g_assert_cmpint(tb->table_cols, ==, 4);
    canvas_doc_free(doc);
    /* A picture: scaled down to 640 wide; none of no size */
    it = canvas_page_new_picture(p, "media/0001.png", 5, 6, 1280, 400);
    g_assert_cmpint(it->w, ==, 640);
    g_assert_cmpint(it->h, ==, 200);
    g_assert_true(focus(&t) == it->frame);
    it = canvas_page_new_picture(p, "media/0001.png", 5, 6, 1300, 333);
    g_assert_cmpint(it->w, ==, 640);
    g_assert_cmpint(it->h, ==, 163); /* 163.9: cut, not rounded */
    it = canvas_page_new_picture(p, "media/0001.png", 5, 6, 30, 20);
    g_assert_cmpint(it->w, ==, 30);
    guint n = n_items(&t);
    g_assert_null(canvas_page_new_picture(p, "media/0001.png", 5, 6, 0, 20));
    g_assert_null(canvas_page_new_picture(p, "media/0001.png", 5, 6, 20, -1));
    g_assert_cmpuint(n_items(&t), ==, n);
    page_test_close(&t);
}

static void test_tool_props(void) {
    if (no_display()) return;
    PageTest t;
    open_page(&t);
    CanvasPage* p = t.page;
    /* The tool's cursor */
    canvas_page_set_tool(p, CANVAS_TOOL_RECT);
    g_assert_cmpint(p->tool, ==, CANVAS_TOOL_RECT);
    g_assert_cmpstr(gdk_cursor_get_name(gtk_widget_get_cursor(p->surface)), ==, "crosshair");
    canvas_page_set_tool(p, CANVAS_TOOL_TEXT);
    g_assert_cmpstr(gdk_cursor_get_name(gtk_widget_get_cursor(p->surface)), ==, "text");
    canvas_page_set_tool(p, CANVAS_TOOL_ERASER);
    g_assert_cmpstr(gdk_cursor_get_name(gtk_widget_get_cursor(p->surface)), ==, "crosshair");
    canvas_page_set_tool(p, CANVAS_TOOL_TABLE);
    g_assert_cmpstr(gdk_cursor_get_name(gtk_widget_get_cursor(p->surface)), ==, "crosshair");
    canvas_page_set_tool(p, CANVAS_TOOL_SELECT);
    g_assert_null(gtk_widget_get_cursor(p->surface));
    /* The panel: shown for a shape, hidden for a text box; the format bar
     * over the text box */
    GtkWidget* panel = canvas_props_get_widget(p->props);
    GtkWidget* fbar = canvas_format_bar_get_widget(p->format_bar);
    canvas_item_select(item(&t, 0));
    canvas_page_update_props(p);
    page_test_run(50);
    g_assert_true(gtk_widget_get_visible(panel));
    /* Unlock offered only when every selected block is locked */
    canvas_page_select_toggle(p, item(&t, 3));
    canvas_page_update_props(p);
    g_assert_nonnull(tooltip_from(panel, "Lock ("));
    g_assert_null(tooltip_from(panel, "Unlock ("));
    canvas_page_select_toggle(p, item(&t, 0));
    canvas_page_update_props(p);
    g_assert_nonnull(tooltip_from(panel, "Unlock ("));
    canvas_page_select_alone(p, item(&t, 0));
    canvas_item_select(item(&t, 0));
    canvas_page_update_props(p);
    canvas_item_edit(item(&t, 2));
    canvas_page_update_props(p);
    page_test_run(50);
    g_assert_true(gtk_widget_get_visible(fbar));
    canvas_page_deselect(p);
    canvas_page_update_props(p);
    page_test_run(50);
    g_assert_false(gtk_widget_get_visible(fbar));
    page_test_close(&t);
}

static void test_crop(void) {
    if (no_display()) return;
    PageTest t;
    open_page(&t);
    CanvasPage* p = t.page;
    /* Not a picture, or no note: no dialog */
    canvas_page_open_crop(p, item(&t, 0));
    canvas_page_open_crop(p, NULL);
    gchar* dir = p->dir;
    p->dir = NULL;
    canvas_page_open_crop(p, item(&t, 6));
    p->dir = dir;
    page_test_run(50);
    g_assert_cmpuint(page_test_count_class(t.win, "dialog-scrim"), ==, 0);
    /* A picture: the Crop dialog; Apply sets its crop, with undo */
    CanvasItem* pic = item(&t, 6);
    pic->crop_x = 0.25;
    pic->crop_w = 0.5;
    canvas_page_open_crop(p, pic);
    page_test_run(100);
    g_assert_cmpuint(page_test_count_class(t.win, "dialog-scrim"), ==, 1);
    g_assert_false(canvas_history_can_undo(p->history));
    GtkWidget* apply = page_test_button(t.win, "_Apply");
    g_assert_nonnull(apply);
    g_signal_emit_by_name(apply, "clicked");
    page_test_run(100);
    g_assert_cmpuint(page_test_count_class(t.win, "dialog-scrim"), ==, 0);
    g_assert_cmpfloat_with_epsilon(pic->crop_x, 0.25, 1e-9);
    g_assert_cmpfloat_with_epsilon(pic->crop_w, 0.5, 1e-9);
    g_assert_cmpfloat_with_epsilon(pic->crop_h, 1.0, 1e-9);
    g_assert_true(canvas_history_can_undo(p->history));
    g_assert_true(p->dirty);
    /* The picture gone while the dialog is open: nothing */
    canvas_page_save_now(p);
    canvas_page_open_crop(p, pic);
    page_test_run(100);
    canvas_page_select_alone(p, pic);
    canvas_item_select(pic);
    canvas_page_remove_selected(p);
    g_assert_cmpuint(n_items(&t), ==, 6);
    p->dirty = FALSE;
    apply = page_test_button(t.win, "_Apply");
    g_signal_emit_by_name(apply, "clicked");
    page_test_run(100);
    g_assert_false(p->dirty);
    page_test_close(&t);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/canvas_page/new_free", test_new_free);
    g_test_add_func("/canvas_page/selection", test_selection);
    g_test_add_func("/canvas_page/groups_locks", test_groups_locks);
    g_test_add_func("/canvas_page/changes", test_changes);
    g_test_add_func("/canvas_page/blocks", test_blocks);
    g_test_add_func("/canvas_page/order_style", test_order_style);
    g_test_add_func("/canvas_page/new_blocks", test_new_blocks);
    g_test_add_func("/canvas_page/tool_props", test_tool_props);
    g_test_add_func("/canvas_page/crop", test_crop);
    return g_test_run();
}
