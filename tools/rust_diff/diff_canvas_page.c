/* Differential test of canvas_page (tools/rust_difftest.sh
 * src/canvas/canvas_page.c, EXTRA_LDFLAGS of CANVAS_PAGE_SIDE_WRAPS), on
 * the frame of gtk_side.h and canvas_page_side.h.
 *
 * Each round: a note of random blocks (text, pictures, tables, shapes,
 * lines, some locked or grouped) opened in a Canvas tab, then loaded again
 * with the side's canvas_page_load() (the tab's own code calls the Rust
 * one); another note beside it. Random steps, each a function of
 * canvas_page_private.h called on random blocks and values: the focus and
 * the selection (focused / current item, restore_focus, deselect,
 * focus_next, the selected lists, is_selected, toggle_lock, can_group /
 * can_ungroup, group / ungroup, selection_clear, select_alone,
 * select_toggle, select_box, select_all, focus_changed, item_box), changes
 * (remember, state, update_extent, schedule_save with the save timer run
 * out or not, save_now, prune_media, load of the note, the other one, a
 * missing one, undo and redo, all undone then all redone, remove_item, selected_doc, add_copies from
 * this note or the other, remove_selected, move_selected,
 * reorder_selected, apply_style, new_position, new_text_box, new_shape,
 * new_table, new_picture, open_crop), the tool (set_tool, update_props,
 * update_format), a page made and freed alone (canvas_page_new / free).
 * Compared after each step: the results, the page (its blocks, selection,
 * focus, tool, flags, history), the page root's widget tree (the props
 * panel, the format and table bars, the turn handle, the blocks), the
 * surface's size, the note's page.xml and media files, the dialogs shown,
 * every message logged. The save put off (g_timeout_add() of 800 ms,
 * wrapped) runs out only when a step waits for it, never on its own: how
 * long the steps take depends on the load. Right before each step
 * (after the random focus) and before each compare, the sources ready run
 * and the blocks keep their sizes for three frames (their sizes make the
 * extent); the surface's size, the view's scrolling and the floating
 * bars' places are read once they hold over two frames. Animations off.
 * Before each step besides: a random focus, more blocks selected now and
 * then, a block locked or unlocked now and then; now and then the page
 * without its note, or marked closed, or loading, for the step.
 *
 * Linked with -Wl,--wrap=g_timeout_add besides CANVAS_PAGE_SIDE_WRAPS.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "canvas/canvas_viewport.h"
#include "canvas_page_side.h"

CanvasPage* c_canvas_page_new(AppData* app);
void c_canvas_page_free(CanvasPage* p);
GtkWidget* c_canvas_page_focused_widget(CanvasPage* p);
CanvasItem* c_canvas_page_focused_item(CanvasPage* p);
CanvasItem* c_canvas_page_current_item(CanvasPage* p);
void c_canvas_page_restore_focus(CanvasPage* p);
void c_canvas_page_deselect(CanvasPage* p);
void c_canvas_page_focus_next(CanvasPage* p, CanvasItem* from, gint step);
GPtrArray* c_canvas_page_selected(CanvasPage* p);
gboolean c_canvas_page_is_selected(CanvasPage* p, CanvasItem* it);
GPtrArray* c_canvas_page_selected_unlocked(CanvasPage* p);
GPtrArray* c_canvas_page_selected_movable(CanvasPage* p);
void c_canvas_page_toggle_lock(CanvasPage* p);
gboolean c_canvas_page_can_group(CanvasPage* p);
gboolean c_canvas_page_can_ungroup(CanvasPage* p);
void c_canvas_page_group_selected(CanvasPage* p);
void c_canvas_page_ungroup_selected(CanvasPage* p);
void c_canvas_page_selection_clear(CanvasPage* p);
void c_canvas_page_select_alone(CanvasPage* p, CanvasItem* it);
void c_canvas_page_select_toggle(CanvasPage* p, CanvasItem* it);
void c_canvas_page_select_box(CanvasPage* p, gint x, gint y, gint w, gint h, gboolean extend);
void c_canvas_page_select_all(CanvasPage* p);
void c_canvas_page_focus_changed(CanvasPage* p, GtkWidget* f);
void c_canvas_page_item_box(CanvasItem* it, gint* x, gint* y, gint* w, gint* h);
void c_canvas_page_remember(CanvasPage* p);
gchar* c_canvas_page_state(CanvasPage* p);
void c_canvas_page_update_extent(CanvasPage* p);
void c_canvas_page_schedule_save(CanvasPage* p);
gboolean c_canvas_page_save_now(CanvasPage* p);
void c_canvas_page_prune_media(CanvasPage* p);
void c_canvas_page_load(CanvasPage* p, const gchar* dir, const gchar* title);
void c_canvas_page_undo(CanvasPage* p, gboolean redo);
void c_canvas_page_remove_item(CanvasItem* it);
CanvasDoc* c_canvas_page_selected_doc(CanvasPage* p);
guint c_canvas_page_add_copies(CanvasPage* p, CanvasDoc* doc, gint dx, gint dy, const gchar* from_dir);
void c_canvas_page_remove_selected(CanvasPage* p);
void c_canvas_page_move_selected(CanvasPage* p, gint dx, gint dy);
void c_canvas_page_reorder_selected(CanvasPage* p, gint where);
void c_canvas_page_apply_style(CanvasItem* it, const CanvasShapeStyle* style);
void c_canvas_page_new_position(CanvasPage* p, gboolean at_pointer, gint* x, gint* y);
CanvasItem* c_canvas_page_new_text_box(CanvasPage* p, gint x, gint y, const gchar* text);
CanvasItem* c_canvas_page_new_shape(CanvasPage* p, gint x, gint y, gint w, gint h, CanvasShapeType type);
CanvasItem* c_canvas_page_new_table(CanvasPage* p, gint x, gint y, gint rows, gint cols);
CanvasItem* c_canvas_page_new_picture(CanvasPage* p, const gchar* src, gint x, gint y, gint width, gint height);
void c_canvas_page_open_crop(CanvasPage* p, CanvasItem* it);
void c_canvas_page_set_tool(CanvasPage* p, CanvasTool tool);
void c_canvas_page_update_props(CanvasPage* p);
void c_canvas_page_update_format(CanvasPage* p);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static void list_items(PageSide* w, GString* s, GPtrArray* items) {
    for (guint i = 0; i < items->len; i++) g_string_append_printf(s, " %d", page_side_index(w, g_ptr_array_index(items, i)));
    g_ptr_array_unref(items);
}

static void note_state(PageSide* w, GString* s) {
    const gchar* dir = w->page->dir;
    if (dir == NULL) {
        g_string_append(s, "no note\n");
        return;
    }
    gchar* xml_path = g_build_filename(dir, "page.xml", NULL);
    gchar* xml = NULL;
    g_file_get_contents(xml_path, &xml, NULL, NULL);
    g_string_append_printf(s, "page.xml %s\nmedia", xml != NULL ? xml : "(none)");
    g_free(xml);
    g_free(xml_path);
    gchar* media = g_build_filename(dir, "media", NULL);
    GDir* d = g_dir_open(media, 0, NULL);
    GPtrArray* names = g_ptr_array_new_with_free_func(g_free);
    for (const gchar* n; d != NULL && (n = g_dir_read_name(d)) != NULL;) g_ptr_array_add(names, g_strdup(n));
    if (d != NULL) g_dir_close(d);
    g_ptr_array_sort_values(names, (GCompareFunc)g_strcmp0);
    for (guint i = 0; i < names->len; i++) g_string_append_printf(s, " %s", (const gchar*)g_ptr_array_index(names, i));
    g_string_append_c(s, '\n');
    g_ptr_array_unref(names);
    g_free(media);
}

/* The margins of the floating bars (format and table bars) under w: a
 * tick callback places them over their block; and the scrolling of the
 * views under w */
static void float_margins(GtkWidget* w, GString* g) {
    if (gtk_widget_has_css_class(w, "canvas-float-bar")) {
        g_string_append_printf(g, "%d,%d ", gtk_widget_get_margin_start(w), gtk_widget_get_margin_top(w));
    }
    /* (placed in the view: where it is scrolled to, which follows the
     * extent) */
    if (GTK_IS_SCROLLED_WINDOW(w)) {
        GtkAdjustment* h = gtk_scrolled_window_get_hadjustment(GTK_SCROLLED_WINDOW(w));
        GtkAdjustment* v = gtk_scrolled_window_get_vadjustment(GTK_SCROLLED_WINDOW(w));
        g_string_append_printf(g, "[%.0f/%.0f %.0f/%.0f] ", gtk_adjustment_get_value(h), gtk_adjustment_get_upper(h),
                               gtk_adjustment_get_value(v), gtk_adjustment_get_upper(v));
    }
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        float_margins(c, g);
    }
}

/* The surface's size and the floating bars' places once they hold over
 * two frames in a row (2 s at most) */
static void stable_size(PageSide* w, gint* sw, gint* sh) {
    gint64 end = g_get_monotonic_time() + 2 * G_USEC_PER_SEC;
    GString* last = g_string_new(NULL);
    GString* now = g_string_new(NULL);
    for (gint same = -1; same < 2 && g_get_monotonic_time() < end;) {
        if (same >= 0) widget_dump_frames(w->win, 1);
        gtk_widget_get_size_request(w->page->surface, sw, sh);
        g_string_printf(now, "%d,%d ", *sw, *sh);
        float_margins(w->page->root, now);
        same = g_str_equal(now->str, last->str) ? same + 1 : 0;
        g_string_assign(last, now->str);
    }
    g_string_free(last, TRUE);
    g_string_free(now, TRUE);
}

static void page_state(PageSide* w, GString* s) {
    CanvasPage* p = w->page;
    gint sw, sh;
    stable_size(w, &sw, &sh);
    page_side_state(w, s);
    GdkCursor* cur = gtk_widget_get_cursor(p->surface);
    g_string_append_printf(s, "surface %dx%d cursor %s undo %d redo %d loading %d save timer %d dialogs %d last focus %d\n",
                           sw, sh, cur != NULL ? gdk_cursor_get_name(cur) : "-", canvas_history_can_undo(p->history),
                           canvas_history_can_redo(p->history), p->loading, p->save_source != 0,
                           page_side_count_class(w->win, "dialog-scrim"),
                           p->last_focus != NULL ? page_side_index(w, canvas_item_of(p->last_focus)) : -2);
    for (GtkWidget* c = gtk_widget_get_first_child(p->surface); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        CanvasItem* it = canvas_item_of(c);
        if (it != NULL) {
            g_string_append_printf(s, " [%d %s%s]", it->id, gtk_widget_has_css_class(c, "canvas-selected") ? "sel" : "",
                                   it->locked ? " locked" : "");
        } else {
            g_string_append_printf(s, " [%s vis %d]", G_OBJECT_TYPE_NAME(c), gtk_widget_get_visible(c));
        }
    }
    g_string_append_c(s, '\n');
    gchar* tree = widget_dump(p->root);
    g_string_append(s, tree);
    g_free(tree);
    note_state(w, s);
}

static CanvasItem* random_item(PageSide* w) {
    CanvasItem* items[64];
    gint n = page_side_items(w, items, 64);
    return n > 0 ? items[gtk_side_pick(n)] : NULL;
}

static GtkWidget* random_widget(PageSide* w) {
    gint k = gtk_side_pick(6);
    CanvasItem* it = random_item(w);
    if (k == 0 || it == NULL) return k == 0 ? NULL : w->page->surface;
    if (k == 1) return w->page->zoom_button;
    if (k <= 3) return it->frame;
    return it->content != NULL ? it->content : it->frame;
}

static void random_focus(PageSide* w, GString* s) {
    CanvasPage* p = w->page;
    gint k = gtk_side_pick(8);
    CanvasItem* it = random_item(w);
    if (k <= 2 && it != NULL) {
        canvas_item_select(it);
        g_string_append_printf(s, "[select %d]", page_side_index(w, it));
    } else if (k == 3 && it != NULL) {
        canvas_item_edit(it);
        g_string_append_printf(s, "[edit %d]", page_side_index(w, it));
    } else if (k == 4) {
        gtk_widget_grab_focus(p->surface);
        g_string_append(s, "[page]");
    } else if (k == 5) {
        gtk_widget_grab_focus(p->zoom_button);
        g_string_append(s, "[zoom button]");
    }
    if (gtk_side_pick(3) == 0) {
        for (gint m = 1 + gtk_side_pick(3); m > 0; m--) {
            CanvasItem* o = random_item(w);
            if (o != NULL) canvas_page_select_toggle(p, o);
        }
        g_string_append(s, "[more]");
    }
    CanvasItem* l = gtk_side_pick(8) == 0 ? random_item(w) : NULL;
    if (l != NULL) {
        canvas_item_set_locked(l, !l->locked);
        g_string_append_printf(s, "[lock %d: %d]", page_side_index(w, l), l->locked);
    }
}

static const gchar* const COLORS[] = {"red", "blue", "@fg", NULL, "nope"};

/* The page's save put off: its timeout, kept from running out */
#define SAVE_DELAY_MS 800
guint __real_g_timeout_add(guint interval, GSourceFunc func, gpointer data);
guint __wrap_g_timeout_add(guint interval, GSourceFunc func, gpointer data);
static GSourceFunc save_func;
static gpointer save_data;
static guint save_id;

guint __wrap_g_timeout_add(guint interval, GSourceFunc func, gpointer data) {
    if (interval != SAVE_DELAY_MS) return __real_g_timeout_add(interval, func, data);
    save_func = func;
    save_data = data;
    save_id = __real_g_timeout_add(24 * 3600 * 1000, func, data);
    return save_id;
}

/* The save put off runs out now (as after its 800 ms) */
static void save_run_out(CanvasPage* p) {
    if (p->save_source == 0 || p->save_source != save_id) return;
    GSource* source = g_main_context_find_source_by_id(NULL, save_id);
    if (source != NULL) g_source_ref(source);
    if (!save_func(save_data) && source != NULL && !g_source_is_destroyed(source)) g_source_destroy(source);
    if (source != NULL) g_source_unref(source);
}

static void step(PageSide* w, GString* s, gint op) {
    CanvasPage* p = w->page;
    CanvasItem* it = random_item(w);
    gint x = gtk_side_pick(800) - 100, y = gtk_side_pick(700) - 100;
    g_string_append_printf(s, " op %d:", op);
    switch (op) {
    case 0: {
        GtkWidget* f = CALL(canvas_page_focused_widget)(p);
        g_string_append_printf(s, " focused %s item %d current %d", f != NULL ? G_OBJECT_TYPE_NAME(f) : "-",
                               page_side_index(w, CALL(canvas_page_focused_item)(p)),
                               page_side_index(w, CALL(canvas_page_current_item)(p)));
        break;
    }
    case 1:
        g_string_append(s, " restore focus");
        CALL(canvas_page_restore_focus)(p);
        break;
    case 2:
        g_string_append(s, " deselect");
        CALL(canvas_page_deselect)(p);
        break;
    case 3: {
        gint st = gtk_side_pick(2) ? 1 : -1;
        CanvasItem* from = gtk_side_pick(2) == 0 ? NULL : it;
        g_string_append_printf(s, " focus next from %d step %d", page_side_index(w, from), st);
        CALL(canvas_page_focus_next)(p, from, st);
        break;
    }
    case 4:
        g_string_append(s, " selected");
        list_items(w, s, CALL(canvas_page_selected)(p));
        g_string_append(s, " unlocked");
        list_items(w, s, CALL(canvas_page_selected_unlocked)(p));
        g_string_append(s, " movable");
        list_items(w, s, CALL(canvas_page_selected_movable)(p));
        g_string_append_printf(s, " is %d: %d can group %d ungroup %d", page_side_index(w, it),
                               CALL(canvas_page_is_selected)(p, it), CALL(canvas_page_can_group)(p),
                               CALL(canvas_page_can_ungroup)(p));
        break;
    case 5:
        g_string_append(s, " toggle lock");
        CALL(canvas_page_toggle_lock)(p);
        break;
    case 6:
        g_string_append_printf(s, " group (can %d)", CALL(canvas_page_can_group)(p));
        CALL(canvas_page_group_selected)(p);
        break;
    case 7:
        g_string_append_printf(s, " ungroup (can %d)", CALL(canvas_page_can_ungroup)(p));
        CALL(canvas_page_ungroup_selected)(p);
        break;
    case 8:
        g_string_append(s, " clear");
        CALL(canvas_page_selection_clear)(p);
        break;
    case 9: {
        CanvasItem* a = gtk_side_pick(6) == 0 ? NULL : it;
        g_string_append_printf(s, " alone %d", page_side_index(w, a));
        CALL(canvas_page_select_alone)(p, a);
        break;
    }
    case 10:
    case 11: {
        CanvasItem* a = gtk_side_pick(10) == 0 ? NULL : it;
        g_string_append_printf(s, " toggle %d", page_side_index(w, a));
        CALL(canvas_page_select_toggle)(p, a);
        break;
    }
    case 12: {
        gint bw = gtk_side_pick(700), bh = gtk_side_pick(600);
        gboolean ext = gtk_side_pick(2);
        g_string_append_printf(s, " box %d,%d %dx%d extend %d", x, y, bw, bh, ext);
        CALL(canvas_page_select_box)(p, x, y, bw, bh, ext);
        break;
    }
    case 13:
        g_string_append(s, " all");
        CALL(canvas_page_select_all)(p);
        break;
    case 14: {
        GtkWidget* f = random_widget(w);
        g_string_append_printf(s, " focus changed %s of %d", f != NULL ? G_OBJECT_TYPE_NAME(f) : "-",
                               f != NULL ? page_side_index(w, canvas_item_of(f)) : -1);
        CALL(canvas_page_focus_changed)(p, f);
        break;
    }
    case 15:
        if (it != NULL) {
            gint bx, by, bw, bh;
            CALL(canvas_page_item_box)(it, &bx, &by, &bw, &bh);
            g_string_append_printf(s, " box of %d: %d,%d %dx%d", page_side_index(w, it), bx, by, bw, bh);
        }
        break;
    case 16:
        g_string_append(s, " remember");
        CALL(canvas_page_remember)(p);
        break;
    case 17: {
        gchar* st = CALL(canvas_page_state)(p);
        g_string_append_printf(s, " state %s", st);
        g_free(st);
        break;
    }
    case 18:
        g_string_append(s, " extent");
        CALL(canvas_page_update_extent)(p);
        break;
    case 19: {
        gboolean wait = gtk_side_pick(3) == 0;
        g_string_append_printf(s, " schedule save, wait %d", wait);
        CALL(canvas_page_schedule_save)(p);
        if (wait) {
            save_run_out(p);
            gtk_side_wait(w->win, 100);
        }
        break;
    }
    case 20:
        g_string_append_printf(s, " save now %d", CALL(canvas_page_save_now)(p));
        break;
    case 21:
        g_string_append(s, " prune media");
        CALL(canvas_page_prune_media)(p);
        break;
    case 22: {
        gint k = gtk_side_pick(4);
        gchar* missing = g_strconcat(w->dir, "-missing", NULL);
        const gchar* dir = k == 0 ? w->dir2 : k == 1 ? missing : w->dir;
        const gchar* title = gtk_side_pick(4) == 0 ? NULL : "Title";
        g_string_append_printf(s, " load %d title %s", k, title != NULL ? title : "(null)");
        CALL(canvas_page_load)(p, dir, title);
        g_free(missing);
        break;
    }
    case 23:
    case 24: {
        gboolean redo = gtk_side_pick(3) == 0;
        g_string_append_printf(s, " undo redo %d", redo);
        CALL(canvas_page_undo)(p, redo);
        break;
    }
    case 25:
        if (it != NULL) {
            g_string_append_printf(s, " remove item %d", page_side_index(w, it));
            CALL(canvas_page_remove_item)(it);
        }
        break;
    case 26: {
        CanvasDoc* doc = CALL(canvas_page_selected_doc)(p);
        gchar* xml = canvas_doc_to_xml(doc);
        g_string_append_printf(s, " selected doc %s", xml);
        g_free(xml);
        canvas_doc_free(doc);
        break;
    }
    case 27:
    case 28: {
        /* Copies of blocks of this page or of the other note */
        gboolean other = gtk_side_pick(2);
        CanvasDoc* doc;
        if (other) {
            doc = canvas_doc_load(w->dir2, NULL);
            if (doc != NULL && gtk_side_pick(2) == 0) canvas_doc_add_image(doc, 5, 5, 30, 30, "media/9999.png");
        } else {
            doc = CALL(canvas_page_selected_doc)(p);
        }
        gint dx = gtk_side_pick(400) - 200, dy = gtk_side_pick(400) - 200;
        const gchar* from = other ? w->dir2 : gtk_side_pick(4) == 0 ? NULL : w->dir;
        guint n = CALL(canvas_page_add_copies)(p, gtk_side_pick(12) == 0 ? NULL : doc, dx, dy, from);
        g_string_append_printf(s, " add copies other %d by %d,%d from %s -> %u", other, dx, dy,
                               from == NULL ? "NULL" : other ? "other" : "this", n);
        if (doc != NULL) canvas_doc_free(doc);
        break;
    }
    case 29:
        g_string_append(s, " remove selected");
        CALL(canvas_page_remove_selected)(p);
        break;
    case 30: {
        gint dx = gtk_side_pick(200) - 100, dy = gtk_side_pick(200) - 100;
        g_string_append_printf(s, " move selected %d,%d", dx, dy);
        CALL(canvas_page_move_selected)(p, dx, dy);
        break;
    }
    case 31: {
        gint where = gtk_side_pick(5) - 2;
        g_string_append_printf(s, " reorder %d", where);
        CALL(canvas_page_reorder_selected)(p, where);
        break;
    }
    case 32:
        if (it != NULL) {
            CanvasShapeStyle st = {(gchar*)GTK_SIDE_SOME(COLORS), (CanvasFillStyle)gtk_side_pick(3),
                                   gtk_side_pick(6), gtk_side_pick(2)};
            g_string_append_printf(s, " apply style to %d", page_side_index(w, it));
            CALL(canvas_page_apply_style)(it, &st);
        }
        break;
    case 33: {
        gboolean at = gtk_side_pick(2);
        p->pointer_in = gtk_side_pick(2);
        p->pointer_x = gtk_side_pick(600) + 0.5;
        p->pointer_y = gtk_side_pick(500) + 0.25;
        gint nx = -1, ny = -1;
        CALL(canvas_page_new_position)(p, at, &nx, &ny);
        g_string_append_printf(s, " new position at pointer %d (in %d) -> %d,%d", at, p->pointer_in, nx, ny);
        break;
    }
    case 34: {
        static const gchar* const TEXTS[] = {"", "new", "two\nlines", "é"};
        const gchar* text = GTK_SIDE_SOME(TEXTS);
        CanvasItem* n = CALL(canvas_page_new_text_box)(p, MAX(x, 0), MAX(y, 0), text);
        g_string_append_printf(s, " new text at %d,%d -> %d", x, y, page_side_index(w, n));
        break;
    }
    case 35: {
        CanvasShapeType type = (CanvasShapeType)gtk_side_pick(7);
        gint sw = gtk_side_pick(200), sh = gtk_side_pick(200);
        CanvasItem* n = CALL(canvas_page_new_shape)(p, MAX(x, 0), MAX(y, 0), sw, sh, type);
        g_string_append_printf(s, " new shape %d at %d,%d %dx%d -> %d", type, x, y, sw, sh, page_side_index(w, n));
        break;
    }
    case 36: {
        gint r = 1 + gtk_side_pick(4), c = 1 + gtk_side_pick(4);
        CanvasItem* n = CALL(canvas_page_new_table)(p, MAX(x, 0), MAX(y, 0), r, c);
        g_string_append_printf(s, " new table %dx%d -> %d", r, c, page_side_index(w, n));
        break;
    }
    case 37: {
        gint pw = gtk_side_pick(1200) - 10, ph = gtk_side_pick(900) - 10;
        CanvasItem* n = CALL(canvas_page_new_picture)(p, "media/0001.png", MAX(x, 0), MAX(y, 0), pw, ph);
        g_string_append_printf(s, " new picture %dx%d -> %d", pw, ph, page_side_index(w, n));
        break;
    }
    case 38: {
        CanvasItem* a = gtk_side_pick(6) == 0 ? NULL : it;
        g_string_append_printf(s, " open crop %d", page_side_index(w, a));
        CALL(canvas_page_open_crop)(p, a);
        break;
    }
    case 39:
    case 40: {
        CanvasTool tool = (CanvasTool)gtk_side_pick(CANVAS_TOOL_COUNT);
        g_string_append_printf(s, " set tool %d", tool);
        CALL(canvas_page_set_tool)(p, tool);
        break;
    }
    case 41:
        g_string_append(s, " update props");
        CALL(canvas_page_update_props)(p);
        break;
    case 42:
        g_string_append(s, " update format");
        CALL(canvas_page_update_format)(p);
        break;
    case 44: {
        /* Back to the first state kept, then forward again */
        gint n = 0, m = 0;
        for (; canvas_history_can_undo(p->history) && n < 300; n++) CALL(canvas_page_undo)(p, FALSE);
        for (; canvas_history_can_redo(p->history) && m < 300; m++) CALL(canvas_page_undo)(p, TRUE);
        g_string_append_printf(s, " undo all %d, redo all %d", n, m);
        break;
    }
    default: {
        CanvasPage* q = CALL(canvas_page_new)(w->app);
        g_string_append_printf(s, " new page: app %d grid %d history %d selection %u tool %d dir %s",
                               q->app == w->app, q->snap_grid, q->history != NULL, q->selection->len, q->tool,
                               q->dir != NULL ? q->dir : "(null)");
        CALL(canvas_page_free)(q);
        break;
    }
    }
}

/* Until the blocks keep their sizes for three frames (2 s at most): a
 * text view lays out its lines over several idles, and the extent is made
 * of the blocks' sizes */
static gchar* block_sizes(CanvasPage* p) {
    GString* g = g_string_new(NULL);
    for (GtkWidget* c = gtk_widget_get_first_child(p->surface); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        /* (and the height it asks for at its width: a resize queued but
         * not yet allocated shows there first) */
        gint nat = 0, min_w = 0;
        /* (at no less than its least width: GTK warns below it) */
        gtk_widget_measure(c, GTK_ORIENTATION_HORIZONTAL, -1, &min_w, NULL, NULL, NULL);
        gtk_widget_measure(c, GTK_ORIENTATION_VERTICAL, MAX(gtk_widget_get_width(c), MAX(min_w, 1)), NULL, &nat, NULL,
                           NULL);
        g_string_append_printf(g, "%d,%d/%d ", gtk_widget_get_width(c), gtk_widget_get_height(c), nat);
    }
    return g_string_free(g, FALSE);
}

static void wait_laid_out(PageSide* w) {
    gint64 end = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    /* A text view that validated its lines after its frame was given a
     * size does not always ask for a new one: the frames resized again, so
     * the sizes read come from the lines laid out, not from when the first
     * size happened to be given */
    for (GtkWidget* c = gtk_widget_get_first_child(w->page->surface); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        gtk_widget_queue_resize(c);
    }
    gchar* last = block_sizes(w->page);
    for (gint same = 0; same < 3 && g_get_monotonic_time() < end;) {
        /* What is ready run first (the text views lay out their lines in
         * idles, which a loaded machine runs after a few frames) */
        for (gint i = 0; i < 500 && g_main_context_pending(NULL); i++) g_main_context_iteration(NULL, FALSE);
        widget_dump_frames(w->win, 1);
        gchar* now = block_sizes(w->page);
        same = strcmp(now, last) == 0 ? same + 1 : 0;
        g_free(last);
        last = now;
    }
    g_free(last);
}

static void run(guint rounds) {
    GString* s = g_string_new(NULL);
    /* No transition: a frame takes its size at once */
    g_object_set(gtk_settings_get_default(), "gtk-enable-animations", FALSE, NULL);
    for (guint round = 0; round < rounds; round++) {
        PageSide w;
        page_side_open(&w, round, 1 + gtk_side_pick(8));
        if (w.page == NULL) {
            page_side_record("open", "no page");
            page_side_close(&w);
            continue;
        }
        CALL(canvas_page_load)(w.page, w.dir, "Note");
        gtk_side_wait(w.win, 30);
        page_state(&w, s);
        page_side_record("loaded", s->str);
        g_string_truncate(s, 0);
        gint steps = 24 + gtk_side_pick(48);
        for (gint i = 0; i < steps; i++) {
            CanvasPage* p = w.page;
            random_focus(&w, s);
            if (gtk_side_pick(15) == 0) {
                canvas_viewport_zoom_step(p->viewport, gtk_side_pick(3) - 1);
                g_string_append(s, "[zoom]");
            }
            gchar* saved_dir = NULL;
            if (gtk_side_pick(25) == 0) {
                saved_dir = p->dir;
                p->dir = NULL;
                g_string_append(s, "[no note]");
            }
            /* The page closing, or loading, for this step only */
            gboolean closed = gtk_side_pick(25) == 0, loading = gtk_side_pick(25) == 0;
            if (closed) {
                p->closed = TRUE;
                g_string_append(s, "[closed]");
            }
            if (loading) {
                p->loading = TRUE;
                g_string_append(s, "[loading]");
            }
            /* The blocks laid out after the focus and selection changed
             * (a selected block's frame grows by its grip; their sizes
             * make the extent) */
            wait_laid_out(&w);
            step(&w, s, gtk_side_pick(45));
            if (closed) p->closed = FALSE;
            if (loading) p->loading = FALSE;
            if (saved_dir != NULL) {
                g_free(p->dir);
                p->dir = saved_dir;
            }
            gtk_side_wait(w.win, 50);
            wait_laid_out(&w);
            g_string_append_c(s, '\n');
            page_state(&w, s);
            gchar* label = g_strdup_printf("round %u step %d", round, i);
            page_side_record(label, s->str);
            g_free(label);
            g_string_truncate(s, 0);
            if (page_side_count_class(w.win, "dialog-scrim") > 0) {
                page_side_key(w.win, "Escape");
                gtk_side_wait(w.win, 80);
            }
            g_string_truncate(page_side_log, 0);
        }
        page_side_close(&w);
    }
    g_string_free(s, TRUE);
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "canvas_page", run);
}
