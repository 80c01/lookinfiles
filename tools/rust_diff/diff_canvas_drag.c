/* Differential test of canvas_drag (tools/rust_difftest.sh
 * src/canvas/canvas_drag.c, EXTRA_LDFLAGS of CANVAS_PAGE_SIDE_WRAPS), on
 * the frame of gtk_side.h and canvas_page_side.h (the pointer and Shift
 * through XTest with xdotool).
 *
 * Each round: a note of random blocks (text, pictures, tables, shapes
 * turned or not, lines with points, some locked or grouped) opened in a
 * Canvas tab (the blocks' CSS of canvas_view, the window moved off the
 * screen corner); the controllers canvas_view_open() put on the surface
 * (the Rust drag ones and the menu's) taken off, the side's
 * canvas_drag_attach() then canvas_menu_attach() called. The first six
 * steps of a round: a stop of a tour of what random steps seldom do (an
 * end, bound first, a middle point of the line selected alone dragged,
 * Shift pressed after the press or not, one above the page, one removed
 * while held, the line locked or another block selected after it; a click
 * on a point then a drag from the stroke, a click on a segment middle, a
 * drag from one, double clicks on both; an end dropped on a block; a band,
 * flat or over the page top or its left edge (out of the window), cancelled
 * or not; a block focused but out of the selection moved; a click on a
 * block selected with another one; a block of a group holding a locked
 * one moved; a shape or stroke drawn held past the save delay; the eraser
 * on the block the furthest right, on a locked one; a click and a drag on
 * the turn handle of a turned shape; a drag from the label typed in of a
 * shape, a double click in it; a locked table pressed in, a locked text
 * pressed on its border or dragged in, a locked picture or shape clicked
 * twice). The others random: a tool picked (Select
 * mostly, the shapes, pencil, text, table, eraser), a few blocks selected,
 * the grid on or off, the view zoomed; then with the pointer: a click, a
 * double click, or a drag of a few moves (Shift held or not, held long or
 * not, cancelled or not) from a random place: the empty page, a block's
 * middle, its grip, a resize handle, a point or a segment middle of a
 * selected line, the turn handle of a selected shape (the eraser on a
 * locked block, or the furthest right, now and then); moves only (the
 * pointer over the page, then out of the window); files dropped (a picture,
 * text, both, nothing) at a place; canvas_drag_remove_point() of a line
 * (selected alone or not, locked, an end, a middle point, out of range).
 * Compared after each drag: the band as drawn before the release (and after
 * the cancel); after each step: the surface's size as the step left it, the
 * page (its blocks, selection, focus, tool, flags), whether a save is put
 * off after a stroke held (one put off before the step done first; this
 * one done after), the band, the pointer kept (where, while on the page),
 * the drag state left, the surface's size, the dialogs shown (the
 * Crop dialog closed after), the surface's cursor and those the step set on
 * the lines (not after a drag), the state the step pushed on the history
 * (emptied before), every message logged.
 *
 * Timing: each move of the pointer seen by the window before the next one
 * and the press (a motion at the place of the last dropped before the
 * page: a drag update of nothing more, that only some runs get, would make
 * the bound lines follow once more, and they drift); two frames after each
 * one.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "canvas/canvas_drag.h"
#include "canvas/canvas_draw.h"
#include "canvas/canvas_geometry.h"
#include "canvas/canvas_history.h"
#include "canvas/canvas_line.h"
#include "canvas/canvas_menu.h"
#include "canvas/canvas_rotate.h"
#include "canvas/canvas_view.h"
#include "canvas/canvas_viewport.h"
#include "canvas_page_side.h"

void c_canvas_drag_attach(CanvasPage* p);
gboolean c_canvas_drag_remove_point(CanvasPage* p, CanvasItem* it, guint index);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GtkWidget* with_data(GtkWidget* w, const gchar* key) {
    if (g_object_get_data(G_OBJECT(w), key) != NULL) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = with_data(c, key);
        if (f != NULL) return f;
    }
    return NULL;
}

static void collect_sides(GtkWidget* w, GPtrArray* out) {
    if (canvas_item_resize_side(w, NULL, NULL)) g_ptr_array_add(out, w);
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        collect_sides(c, out);
    }
}

/* The centre of widget w in surface coordinates */
static gboolean centre_of(PageSide* ws, GtkWidget* w, gdouble* x, gdouble* y) {
    graphene_point_t in = GRAPHENE_POINT_INIT(gtk_widget_get_width(w) / 2.0f, gtk_widget_get_height(w) / 2.0f), out;
    if (!gtk_widget_compute_point(w, ws->page->surface, &in, &out)) return FALSE;
    *x = out.x;
    *y = out.y;
    return TRUE;
}

/* A start point; what it is in s */
static void pick_start(PageSide* w, GString* s, gdouble* x, gdouble* y) {
    CanvasItem* items[64];
    gint n = page_side_items(w, items, 64);
    gint k = n == 0 ? 0 : gtk_side_pick(10);
    CanvasItem* it = n > 0 ? items[gtk_side_pick(n)] : NULL;
    *x = 10 + gtk_side_pick(600);
    *y = 10 + gtk_side_pick(450);
    if (k == 0 || it == NULL) {
        g_string_append(s, " anywhere");
        return;
    }
    if (k <= 2) {
        *x = it->x + it->w / 2.0 + gtk_side_pick(9) - 4;
        *y = it->y + it->h / 2.0 + gtk_side_pick(9) - 4;
        g_string_append_printf(s, " middle of %d", page_side_index(w, it));
    } else if (k == 3) {
        GtkWidget* grip = with_data(it->frame, "canvas-grip");
        if (grip != NULL && centre_of(w, grip, x, y)) g_string_append_printf(s, " grip of %d", page_side_index(w, it));
    } else if (k <= 5) {
        GPtrArray* sides = g_ptr_array_new();
        collect_sides(it->frame, sides);
        if (sides->len > 0 && centre_of(w, g_ptr_array_index(sides, gtk_side_pick(sides->len)), x, y)) {
            g_string_append_printf(s, " handle of %d", page_side_index(w, it));
        }
        g_ptr_array_unref(sides);
    } else if (k <= 7 && it->points != NULL && it->points->len >= 2) {
        guint i = (guint)gtk_side_pick(it->points->len);
        const CanvasPoint* a = &g_array_index(it->points, CanvasPoint, i);
        if (k == 6 || i + 1 >= it->points->len) {
            *x = it->x + a->x;
            *y = it->y + a->y;
            g_string_append_printf(s, " point %u of %d", i, page_side_index(w, it));
        } else {
            const CanvasPoint* b = &g_array_index(it->points, CanvasPoint, i + 1);
            *x = it->x + (a->x + b->x) / 2;
            *y = it->y + (a->y + b->y) / 2;
            g_string_append_printf(s, " segment %u of %d", i, page_side_index(w, it));
        }
    } else if (k <= 8) {
        gdouble hx = it->x + it->w / 2.0, hy = it->y - 18.0;
        canvas_rotate_point(it->x + it->w / 2.0, it->y + it->h / 2.0, it->angle, &hx, &hy);
        *x = hx + gtk_side_pick(5) - 2;
        *y = hy + gtk_side_pick(5) - 2;
        g_string_append_printf(s, " turn handle of %d", page_side_index(w, it));
    } else {
        *x = it->x + gtk_side_pick(MAX(it->w, 1));
        *y = it->y + gtk_side_pick(MAX(it->h, 1));
        g_string_append_printf(s, " in %d", page_side_index(w, it));
    }
}

static void xdo2(GtkWidget* win, const gchar* a, const gchar* b) {
    const gchar* args[] = {a, b, NULL};
    gtk_side_xdotool(win, args);
}

/* (x, y) of the surface in the window: FALSE when outside it */
static gboolean in_window(PageSide* w, gdouble x, gdouble y) {
    graphene_point_t in = GRAPHENE_POINT_INIT((float)x, (float)y), out;
    if (!gtk_widget_compute_point(w->page->surface, w->win, &in, &out)) return FALSE;
    return out.x >= 2 && out.y >= 2 && out.x < gtk_widget_get_width(w->win) - 2 &&
           out.y < gtk_widget_get_height(w->win) - 2;
}

static void move_to(PageSide* w, gdouble x, gdouble y) {
    page_side_pointer(w->page->surface, w->win, x, y, NULL, NULL);
}

static void drop_files(PageSide* w, GString* s, gdouble x, gdouble y) {
    GListModel* list = gtk_widget_observe_controllers(w->page->surface);
    GtkDropTarget* drop = NULL;
    for (guint i = 0; i < g_list_model_get_n_items(list); i++) {
        GObject* c = g_list_model_get_item(list, i);
        if (GTK_IS_DROP_TARGET(c)) drop = GTK_DROP_TARGET(c);
        g_object_unref(c);
    }
    g_object_unref(list);
    gchar* pic = g_build_filename(w->dir2, "media", "0001.png", NULL);
    gchar* txt = g_build_filename(w->dir2, "page.xml", NULL);
    GSList* files = NULL;
    gint k = gtk_side_pick(4);
    if (k == 0 || k == 2) files = g_slist_append(files, g_file_new_for_path(pic));
    if (k == 1 || k == 2) files = g_slist_append(files, g_file_new_for_path(txt));
    if (k == 2) files = g_slist_append(files, g_file_new_for_path(pic));
    GValue v = G_VALUE_INIT;
    g_value_init(&v, GDK_TYPE_FILE_LIST);
    g_value_take_boxed(&v, gdk_file_list_new_from_list(files));
    g_slist_free_full(files, g_object_unref);
    gboolean ret = FALSE;
    g_signal_emit_by_name(drop, "drop", &v, x, y, &ret);
    g_value_unset(&v);
    g_string_append_printf(s, " drop %d at %.0f,%.0f -> %d", k, x, y, ret);
    g_free(pic);
    g_free(txt);
}

static void band_snapshot(PageSide* w, GString* s);
static void cancel_drag(PageSide* w);

/* The motion events the window saw (a controller of its own, in the
 * capture phase: before the page's) */
static guint motions_seen;

static void on_update_seen(GtkGestureDrag* g, gdouble dx, gdouble dy, gpointer data) {
    (void)g;
    (void)data;
    if (g_getenv("DIFF_UPDATES") != NULL) g_printerr("upd %.1f,%.1f\n", dx, dy);
}

static void watch_updates(GtkWidget* surface) {
    GListModel* list = gtk_widget_observe_controllers(surface);
    for (guint i = 0; i < g_list_model_get_n_items(list); i++) {
        GObject* c = g_list_model_get_item(list, i);
        if (GTK_IS_GESTURE_DRAG(c)) g_signal_connect(c, "drag-update", G_CALLBACK(on_update_seen), NULL);
        g_object_unref(c);
    }
    g_object_unref(list);
}

/* The motions of the window counted (a move seen before the next one);
 * one at the place of the last dropped before the page sees it: a drag
 * update of nothing more, that only some runs get (after the press, now
 * and then), would follow the bound lines once more, and they drift */
static gdouble motion_x = -1, motion_y = -1;

static gboolean on_window_event(GtkEventControllerLegacy* c, GdkEvent* event, gpointer data) {
    (void)c;
    (void)data;
    if (gdk_event_get_event_type(event) != GDK_MOTION_NOTIFY) return FALSE;
    gdouble x, y;
    if (!gdk_event_get_position(event, &x, &y)) return FALSE;
    if (x == motion_x && y == motion_y) {
        if (g_getenv("DIFF_UPDATES") != NULL) g_printerr("same motion %.1f,%.1f\n", x, y);
        return TRUE;
    }
    motion_x = x;
    motion_y = y;
    motions_seen++;
    return FALSE;
}

static void watch_motions(GtkWidget* win) {
    motion_x = motion_y = -1;
    GtkEventController* c = gtk_event_controller_legacy_new();
    gtk_event_controller_set_propagation_phase(c, GTK_PHASE_CAPTURE);
    g_signal_connect(c, "event", G_CALLBACK(on_window_event), NULL);
    gtk_widget_add_controller(win, c);
}

/* Until the window saw a motion after seen (2 s at most) */
static void wait_motion(GtkWidget* win, guint seen) {
    gint64 end = g_get_monotonic_time() + 2 * G_USEC_PER_SEC;
    while (motions_seen == seen && g_get_monotonic_time() < end) gtk_side_wait(win, 5);
}

static void on_after_paint(GdkFrameClock* clock, gpointer data) {
    (void)clock;
    (*(gint*)data)++;
}

/* Until the window drew n frames (the blocks laid out), 2 s at most:
 * a time waited would not do under the load */
static void wait_frames(GtkWidget* win, gint n) {
    GdkFrameClock* clock = gtk_widget_get_frame_clock(win);
    if (clock == NULL) return;
    gint drawn = 0;
    gulong id = g_signal_connect(clock, "after-paint", G_CALLBACK(on_after_paint), &drawn);
    gint64 end = g_get_monotonic_time() + 2 * G_USEC_PER_SEC;
    while (drawn < n && g_get_monotonic_time() < end) {
        gtk_widget_queue_draw(win);
        gtk_side_wait(win, 10);
    }
    g_signal_handler_disconnect(clock, id);
}

/* A drag from (x, y) through the moves (dx, dy pairs; one that would
 * leave the window not made), Shift held or not, held hold ms after the
 * first move; before the release the band recorded, the drag cancelled
 * when cancel (and a band is drawn) */
/* While a drag of drag_through() is held: point remove_index of
 * remove_line removed (canvas_drag_remove_point()), then a move more */
static CanvasItem* remove_line;
/* Shift pressed once the drag began (held at the press, it toggles the
 * block in the selection) */
static gboolean shift_late;
/* Moves out of the window made (the window moved off the screen corner
 * for them: the press holds the pointer, its events come at negative
 * places) */
static gboolean moves_out;
static guint remove_index;

/* A save the step put off before its action done: one put off at the end
 * comes from the action */
static void save_before(PageSide* w) {
    if (w->page->save_source != 0) canvas_page_save_now(w->page);
}

/* The cursors of the lines set by this step compared: not after a drag
 * (a line moved or bound gets its cursor from a move after it, or not,
 * after the load, as on the C side alone run twice) */
static gboolean line_cursors_kept;

/* Whether a save is put off after the step compared (the stroke held) */
static gboolean save_kept;

static void drag_through(PageSide* w, GString* s, gdouble x, gdouble y, gboolean shift, const gdouble* moves,
                         gint n_moves, gint hold, gboolean cancel) {
    save_before(w);
    wait_frames(w->win, 2);
    line_cursors_kept = FALSE;
    g_string_append_printf(s, " drag from %.0f,%.0f shift %d%s:", x, y, shift, shift && shift_late ? " late" : "");
    /* The move to the start seen before the press (late, it makes a drag
     * update of 0,0: one more follow of the bound lines, which drift) */
    guint seen0 = motions_seen;
    move_to(w, x, y);
    wait_motion(w->win, seen0);
    if (shift && !shift_late) xdo2(w->win, "keydown", "shift");
    xdo2(w->win, "mousedown", "1");
    gtk_side_wait(w->win, 30);
    if (shift && shift_late) {
        xdo2(w->win, "keydown", "shift");
        gtk_side_wait(w->win, 30);
    }
    shift_late = FALSE;
    gboolean out = moves_out;
    moves_out = FALSE;
    for (gint m = 0; m < n_moves; m++) {
        gboolean moved = FALSE;
        if ((out || in_window(w, x + moves[2 * m], y + moves[2 * m + 1])) &&
            (moves[2 * m] != 0 || moves[2 * m + 1] != 0)) {
            x += moves[2 * m];
            y += moves[2 * m + 1];
            moved = TRUE;
        }
        g_string_append_printf(s, " %.0f,%.0f", x, y);
        /* Each move its own drag update, seen before the next one and
         * the release (a bound line following the blocks at each one
         * drifts a little; the last one missed leaves the drag short):
         * not two in a frame, nor one late, under the load */
        guint seen = motions_seen;
        move_to(w, x, y);
        if (moved) wait_motion(w->win, seen);
        wait_frames(w->win, 2);
        if (m == 0 && hold > 0) gtk_side_wait(w->win, hold);
    }
    gtk_side_wait(w->win, 30);
    if (remove_line != NULL) {
        gboolean r = CALL(canvas_drag_remove_point)(w->page, remove_line, remove_index);
        g_string_append_printf(s, " point %u removed %d:", remove_index, r);
        remove_line = NULL;
        x += 10;
        y += 10;
        guint seen = motions_seen;
        move_to(w, x, y);
        wait_motion(w->win, seen);
        wait_frames(w->win, 2);
        g_string_append_printf(s, " %.0f,%.0f", x, y);
    }
    band_snapshot(w, s);
    if (w->page->band != NULL && cancel) {
        cancel_drag(w);
        g_string_append(s, " cancelled");
        band_snapshot(w, s);
    }
    xdo2(w->win, "mouseup", "1");
    if (shift) xdo2(w->win, "keyup", "shift");
    /* The pointer kept: the moves of a drag claimed reach the motion
     * controller or not after the load; a move after it does (once the
     * blocks moved are laid out, for the cursors of the lines) */
    gtk_side_wait(w->win, 30);
    wait_frames(w->win, 2);
    move_to(w, x + 1, y);
    move_to(w, x, y);
}

static void click_at(PageSide* w, GString* s, gdouble x, gdouble y) {
    g_string_append_printf(s, " click at %.0f,%.0f", x, y);
    save_before(w);
    wait_frames(w->win, 2);
    move_to(w, x, y);
    xdo2(w->win, "click", "1");
}

static void double_click_at(PageSide* w, GString* s, gdouble x, gdouble y) {
    g_string_append_printf(s, " double click at %.0f,%.0f", x, y);
    save_before(w);
    wait_frames(w->win, 2);
    move_to(w, x, y);
    const gchar* args[] = {"click", "--repeat", "2", "--delay", "40", "1", NULL};
    gtk_side_xdotool(w->win, args);
}

/* The band while the pointer is held: its look, place and size */
static void band_snapshot(PageSide* w, GString* s) {
    CanvasPage* p = w->page;
    if (p->band == NULL) {
        g_string_append(s, " [no band]");
        return;
    }
    gint bw, bh;
    gtk_widget_get_size_request(p->band, &bw, &bh);
    gdouble fx = 0, fy = 0;
    gtk_fixed_get_child_position(GTK_FIXED(p->surface), p->band, &fx, &fy);
    g_string_append_printf(s, " [band class %d target %d at %.0f,%.0f size %dx%d end %.0f,%.0f]",
                           gtk_widget_has_css_class(p->band, "canvas-band"), gtk_widget_get_can_target(p->band), fx,
                           fy, bw, bh, p->band_x1, p->band_y1);
}

/* The drag gesture of the surface reset: its press cancelled, as when
 * another gesture takes it */
static void cancel_drag(PageSide* w) {
    GListModel* list = gtk_widget_observe_controllers(w->page->surface);
    for (guint i = 0; i < g_list_model_get_n_items(list); i++) {
        GObject* c = g_list_model_get_item(list, i);
        if (GTK_IS_GESTURE_DRAG(c)) gtk_event_controller_reset(GTK_EVENT_CONTROLLER(c));
        g_object_unref(c);
    }
    g_object_unref(list);
}

static void extra_state(PageSide* w, GString* s) {
    CanvasPage* p = w->page;
    GdkCursor* cur = gtk_widget_get_cursor(p->surface);
    /* The state the step pushed (its length and hash), taken off */
    gchar* before = canvas_history_undo(p->history, "now");
    gchar* undo = before != NULL ? g_strdup_printf("%zu/%u", strlen(before), g_str_hash(before)) : g_strdup("-");
    g_free(before);
    /* The place of the pointer while on the page only (out, where it left
     * depends on when the leave came: a block made under the pointer, the
     * save timer in a held stroke) */
    gchar* at = p->pointer_in ? g_strdup_printf("%.0f,%.0f", p->pointer_x, p->pointer_y) : g_strdup("-");
    g_string_append_printf(s,
                           "band %d pending %d extend %d at %.0f,%.0f-%.0f,%.0f; pointer %d %s; drag item %d "
                           "resize %d rotate %d points %d erasing %d draw %d taken %d; cursor %s; undo %s; "
                           "dialogs %d; scale %.3f\n",
                           p->band != NULL, p->band_pending, p->band_extend, p->band_x0, p->band_y0, p->band_x1,
                           p->band_y1, p->pointer_in, at, page_side_index(w, p->drag_item),
                           p->drag_resize, p->drag_rotate, p->drag_points != NULL, p->erasing,
                           page_side_index(w, p->draw_item), p->press_taken, cur != NULL ? gdk_cursor_get_name(cur) : "-",
                           undo, page_side_count_class(w->win, "dialog-scrim"),
                           canvas_viewport_get_scale(p->viewport));
    g_free(at);
    gint sw, sh;
    gtk_widget_get_size_request(p->surface, &sw, &sh);
    g_string_append_printf(s, "surface %dx%d\n", sw, sh);
    if (p->band != NULL) {
        gint bw, bh;
        gtk_widget_get_size_request(p->band, &bw, &bh);
        g_string_append_printf(s, "band size %dx%d\n", bw, bh);
    }
    for (GtkWidget* c = gtk_widget_get_first_child(p->surface); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        CanvasItem* it = canvas_item_of(c);
        if (it == NULL) continue;
        GdkCursor* lc = it->content != NULL ? gtk_widget_get_cursor(it->content) : NULL;
        g_string_append_printf(s, " [%d point %d bind %d-%d cursor %s]", it->id, it->active_point, it->start_id,
                               it->end_id,
                               !line_cursors_kept && canvas_draw_is_line(it) ? "?"
                               : lc != NULL       ? gdk_cursor_get_name(lc)
                                                  : "-");
    }
    g_string_append_c(s, '\n');
    g_free(undo);
}

/* --- The tour: what the random steps seldom do ------------------------- */

enum {
    T_POINT_FIRST, /* the first point of the line selected alone dragged */
    T_POINT_LAST,  /* its last one */
    T_POINT_MID,   /* a point between, Shift held */
    T_POINT_UP,    /* a point dragged above the page */
    T_SEG_CLICK,   /* a click on a segment middle */
    T_SEG_DRAG,    /* a drag from a segment middle */
    T_POINT_CLICK, /* a click on a point */
    T_BIND_END,    /* the last point dropped on another block */
    T_BIND_START,  /* the first one */
    T_POINT_REMOVE, /* a middle point dragged, removed while held */
    T_SEG_DOUBLE,  /* a double click on a segment middle */
    T_POINT_DOUBLE, /* a double click on a middle point */
    T_BAND,        /* a band, Shift held or not, over the page top */
    T_BAND_FLAT,   /* a band no higher than a line */
    T_UNSELECTED,  /* a block focused, out of the selection, moved */
    T_SEL_CLICK,   /* a click on a block selected with another one */
    T_GROUP_LOCK,  /* a block of a group holding a locked block moved */
    T_DRAW_HOLD,   /* a shape or a stroke drawn, held past the save delay */
    T_ERASE_FAR,   /* the eraser on the block the furthest right */
    T_ERASE_LOCK,  /* the eraser on a locked block */
    T_TURN_CLICK,  /* a click on the turn handle of a turned shape */
    T_TURN_DRAG,   /* a drag of it, Shift held or not */
    T_LABEL,       /* a drag from the label typed in of a shape, or a
                    * double click in it */
    T_LOCKED,      /* a locked table pressed in, a locked text on its
                    * border, a locked text dragged in, a locked image
                    * (or shape) clicked twice */
    N_TOUR
};

/* it alone selected (the focus taken off first: on it already, it would
 * not select it again) */
static void select_only(CanvasPage* p, CanvasItem* it) {
    gtk_root_set_focus(GTK_ROOT(gtk_widget_get_root(p->surface)), NULL);
    canvas_page_selection_clear(p);
    canvas_item_select(it);
}

/* A line of at least n points, not locked, from a random start; none: a
 * new one */
static CanvasItem* find_line(PageSide* w, guint n_points, gint bound) {
    CanvasItem* items[64];
    gint n = page_side_items(w, items, 64);
    gint from = n > 0 ? gtk_side_pick(n) : 0;
    /* One bound by the end asked first (1 its start, 2 its end) */
    for (gint k = 0; k < n && bound > 0; k++) {
        CanvasItem* it = items[(from + k) % n];
        if (canvas_draw_is_line(it) && it->points->len >= n_points && !it->locked &&
            (bound == 1 ? it->start_id : it->end_id) != 0) {
            return it;
        }
    }
    for (gint k = 0; k < n; k++) {
        CanvasItem* it = items[(from + k) % n];
        if (canvas_draw_is_line(it) && it->points->len >= n_points && !it->locked) return it;
    }
    gint x = 200 + gtk_side_pick(200), y = 100 + gtk_side_pick(150);
    CanvasItem* it = canvas_page_new_shape(w->page, x, y, 32, 32,
                                           gtk_side_pick(2) == 0 ? CANVAS_SHAPE_LINE : CANVAS_SHAPE_ARROW);
    if (it == NULL) return NULL;
    /* Drawn as the tool does */
    canvas_draw_update(it, x, y, x + 80 + gtk_side_pick(80), y + 60 + gtk_side_pick(60), FALSE);
    canvas_draw_finish(it);
    if (n_points > 2) canvas_line_insert_point(it, 0);
    return canvas_draw_is_line(it) && it->points != NULL && it->points->len >= n_points ? it : NULL;
}

/* A block not a line, not it, unlocked when unlocked: a picture in no
 * group first (its middle takes the press), then in no group */
static CanvasItem* find_block(PageSide* w, CanvasItem* not, gboolean unlocked) {
    CanvasItem* items[64];
    gint n = page_side_items(w, items, 64);
    gint from = n > 0 ? gtk_side_pick(n) : 0;
    for (gint pass = 0; pass < 3; pass++) {
        for (gint k = 0; k < n; k++) {
            CanvasItem* it = items[(from + k) % n];
            if (it != not && it->points == NULL && !(unlocked && it->locked) && (pass == 2 || it->group == 0) &&
                (pass >= 1 || it->kind == CANVAS_BLOCK_IMAGE)) {
                return it;
            }
        }
    }
    return NULL;
}

/* (x, y) of the surface shows the surface itself in the window (no bar
 * over it) */
/* A press at (x, y) of the surface lands on the block it (or on its
 * frame itself, with frame_only) */
static gboolean lands_on(PageSide* w, CanvasItem* it, gdouble x, gdouble y, gboolean frame_only) {
    graphene_point_t in = GRAPHENE_POINT_INIT((float)x, (float)y), out;
    if (!gtk_widget_compute_point(w->page->surface, w->win, &in, &out)) return FALSE;
    GtkWidget* h = gtk_widget_pick(w->win, out.x, out.y, GTK_PICK_DEFAULT);
    if (frame_only) return h == it->frame;
    for (; h != NULL; h = gtk_widget_get_parent(h)) {
        if (h == it->frame) return TRUE;
    }
    return FALSE;
}

static gboolean surface_at(PageSide* w, gdouble x, gdouble y) {
    graphene_point_t in = GRAPHENE_POINT_INIT((float)x, (float)y), out;
    if (!gtk_widget_compute_point(w->page->surface, w->win, &in, &out)) return FALSE;
    return gtk_widget_pick(w->win, out.x, out.y, GTK_PICK_DEFAULT) == w->page->surface;
}

/* A place on the page under no block nor bar, in the window */
static gboolean empty_spot(PageSide* w, gdouble* x, gdouble* y) {
    for (gint k = 0; k < 40; k++) {
        *x = 20 + gtk_side_pick(500);
        *y = 60 + gtk_side_pick(350);
        if (in_window(w, *x, *y) && surface_at(w, *x, *y) && in_window(w, *x + 120, *y + 60)) return TRUE;
    }
    return FALSE;
}

/* Point i of the line as drawn, on the page */
static void point_of(CanvasItem* it, guint i, gdouble* x, gdouble* y) {
    GArray* pts = canvas_draw_get_points(it);
    const CanvasPoint* a = &g_array_index(pts, CanvasPoint, i);
    *x = a->x;
    *y = a->y;
    g_array_unref(pts);
}

/* One stop of the tour: FALSE when the note has nothing for it */
static gboolean tour_step(PageSide* w, GString* s, gint kind, guint round) {
    CanvasPage* p = w->page;
    gboolean odd = (round / 8) % 2 == 1;
    gdouble x, y;
    canvas_page_set_tool(p, CANVAS_TOOL_SELECT);
    g_string_append_printf(s, " tour %d", kind);
    if (kind <= T_POINT_DOUBLE) {
        gboolean mid = kind == T_POINT_MID || kind == T_POINT_REMOVE || kind == T_POINT_DOUBLE;
        CanvasItem* it = find_line(w, mid || kind == T_SEG_DOUBLE ? 3 : 2,
                                   kind == T_POINT_FIRST                         ? 1
                                   : kind == T_POINT_LAST || kind == T_POINT_REMOVE ? 2
                                                                                    : 0);
        if (it == NULL) return FALSE;
        select_only(p, it);
        wait_frames(w->win, 2);
        guint n = it->points->len;
        g_string_append_printf(s, " line %d of %u", page_side_index(w, it), n);
        if (kind == T_SEG_CLICK || kind == T_SEG_DRAG || kind == T_SEG_DOUBLE) {
            guint seg = kind == T_SEG_DOUBLE ? 1 : 0;
            gdouble ax, ay, bx, by;
            point_of(it, seg, &ax, &ay);
            point_of(it, seg + 1, &bx, &by);
            x = (ax + bx) / 2;
            y = (ay + by) / 2;
            if (kind == T_SEG_CLICK) {
                click_at(w, s, x, y);
            } else if (kind == T_SEG_DOUBLE) {
                double_click_at(w, s, x, y);
            } else {
                const gdouble mv[] = {20, 30, 6, 4};
                drag_through(w, s, x, y, FALSE, mv, 2, 0, FALSE);
            }
            return TRUE;
        }
        guint i = kind == T_POINT_FIRST || kind == T_BIND_START ? 0
                  : mid                                         ? 1
                  : kind == T_POINT_UP                          ? (guint)gtk_side_pick(n)
                                                                : n - 1;
        point_of(it, i, &x, &y);
        if (kind == T_POINT_CLICK) {
            /* Then a drag from the stroke, a quarter of the first segment
             * in: no handle there */
            click_at(w, s, x, y);
            gtk_side_wait(w->win, 120);
            gdouble ax, ay, bx, by;
            point_of(it, 0, &ax, &ay);
            point_of(it, 1, &bx, &by);
            const gdouble mv[] = {15, 10};
            drag_through(w, s, ax + (bx - ax) / 4, ay + (by - ay) / 4, FALSE, mv, 1, 0, FALSE);
            return TRUE;
        }
        if (kind == T_POINT_DOUBLE) {
            double_click_at(w, s, x, y);
            return TRUE;
        }
        if (kind == T_POINT_REMOVE) {
            remove_line = it;
            remove_index = i;
            /* Not alone in the selection (another block after it on the
             * page: it comes first in the selection): no point dragged
             * nor removed */
            CanvasItem* other = NULL;
            if (odd) {
                CanvasItem* items[64];
                gint n_items = page_side_items(w, items, 64);
                gboolean after = FALSE;
                for (gint m = 0; m < n_items && other == NULL; m++) {
                    if (after) other = items[m];
                    if (items[m] == it) after = TRUE;
                }
                if (other == NULL) other = find_block(w, it, FALSE);
            }
            if (other != NULL) {
                canvas_page_select_toggle(p, other);
                wait_frames(w->win, 2);
                g_string_append_printf(s, " with %d", page_side_index(w, other));
            } else if ((round / 4) % 2 == 1) {
                /* Locked: no point dragged nor removed */
                it->locked = TRUE;
                g_string_append(s, " locked");
            }
        }
        if (kind == T_BIND_END || kind == T_BIND_START) {
            CanvasItem* b = find_block(w, it, FALSE);
            if (b == NULL) return FALSE;
            const gdouble mv[] = {(b->x + b->w / 2.0 - x) / 2, (b->y + b->h / 2.0 - y) / 2,
                                  (b->x + b->w / 2.0 - x) / 2, (b->y + b->h / 2.0 - y) / 2};
            g_string_append_printf(s, " onto %d", page_side_index(w, b));
            drag_through(w, s, x, y, FALSE, mv, 2, 0, FALSE);
            return TRUE;
        }
        if (kind == T_POINT_UP) {
            const gdouble mv[] = {odd ? -10 : 10, -(y + 10)};
            drag_through(w, s, x, y, FALSE, mv, 1, 0, FALSE);
            return TRUE;
        }
        const gdouble mv[] = {kind == T_POINT_LAST ? -25 : 30, kind == T_POINT_MID ? 8 : 25, 7, 3};
        shift_late = TRUE;
        drag_through(w, s, x, y, kind == T_POINT_MID || odd, mv, 2, 0, FALSE);
        return TRUE;
    }
    if (kind == T_TURN_CLICK || kind == T_TURN_DRAG || kind == T_LABEL) {
        CanvasItem* items[64];
        gint n = page_side_items(w, items, 64);
        CanvasItem* it = NULL;
        for (gint m = 0; m < n && it == NULL; m++) {
            if (canvas_item_rotatable(items[m]) && !items[m]->locked) it = items[m];
        }
        if (it == NULL) return FALSE;
        gdouble cx = it->x + it->w / 2.0, cy = it->y + it->h / 2.0;
        if (kind == T_LABEL) {
            canvas_item_edit(it);
            wait_frames(w->win, 2);
            if (it->label == NULL || !centre_of(w, it->label, &x, &y)) return FALSE;
            g_string_append_printf(s, " label of %d", page_side_index(w, it));
            /* Or a double click in it (the label keeps the press) */
            if (gtk_side_pick(2) == 1) {
                double_click_at(w, s, x, y);
                return TRUE;
            }
            const gdouble mv[] = {20, 15, 5, 5};
            drag_through(w, s, x, y, FALSE, mv, 2, 0, FALSE);
            return TRUE;
        }
        /* Turned first when it is not */
        if (it->angle == 0) canvas_rotate_drag(it, cx + 60, cy - 60, FALSE);
        select_only(p, it);
        wait_frames(w->win, 2);
        x = cx;
        y = it->y - 18.0;
        canvas_rotate_point(cx, cy, it->angle, &x, &y);
        g_string_append_printf(s, " turn handle of %d", page_side_index(w, it));
        if (kind == T_TURN_CLICK) {
            click_at(w, s, x, y);
        } else {
            const gdouble mv[] = {40, 20, 10, 5};
            drag_through(w, s, x, y, odd, mv, 2, 0, FALSE);
        }
        return TRUE;
    }
    if (kind == T_BAND || kind == T_BAND_FLAT) {
        if (!empty_spot(w, &x, &y)) return FALSE;
        if (kind == T_BAND) {
            /* Over the page top, or its left edge */
            gboolean left = gtk_side_pick(2) == 0;
            moves_out = left;
            const gdouble mv[] = {left ? -40 : 70, 40, left ? -12 - (x - 40) : 40, left ? 20 : -12 - (y + 40)};
            drag_through(w, s, x, y, odd, mv, 2, 0, gtk_side_pick(3) == 0);
        } else {
            const gdouble mv[] = {50, 0, 40, 0};
            drag_through(w, s, x, y, FALSE, mv, 2, 0, FALSE);
        }
        return TRUE;
    }
    if (kind == T_UNSELECTED) {
        /* A block its middle lands on (not a shape without a fill there) */
        CanvasItem* items[64];
        gint n = page_side_items(w, items, 64);
        gint from = n > 0 ? gtk_side_pick(n) : 0;
        CanvasItem* it = NULL;
        for (gint k = 0; k < n && it == NULL; k++) {
            CanvasItem* c = items[(from + k) % n];
            if (c->points == NULL && !c->locked && lands_on(w, c, c->x + c->w / 2.0, c->y + c->h / 2.0, FALSE)) it = c;
        }
        CanvasItem* other = it != NULL ? find_block(w, it, TRUE) : NULL;
        if (other == NULL) return FALSE;
        /* Focused, then taken out of the selection, another put in */
        select_only(p, it);
        canvas_page_select_toggle(p, other);
        canvas_page_select_toggle(p, it);
        wait_frames(w->win, 2);
        g_string_append_printf(s, " %d (with %d selected)", page_side_index(w, it), page_side_index(w, other));
        const gdouble mv[] = {30, 20, 5, 5};
        drag_through(w, s, it->x + it->w / 2.0, it->y + it->h / 2.0, FALSE, mv, 2, 0, FALSE);
        return TRUE;
    }
    if (kind == T_SEL_CLICK) {
        /* A block selected with another one: a click on it (no move: on
         * the middle of a picture or shape, else on its grip) leaves it
         * alone in the selection */
        CanvasItem* items[64];
        gint n = page_side_items(w, items, 64);
        gint from = n > 0 ? gtk_side_pick(n) : 0;
        CanvasItem* it = NULL;
        gdouble x = 0, y = 0;
        for (gint k = 0; k < n && it == NULL; k++) {
            CanvasItem* c = items[(from + k) % n];
            if (c->points != NULL || c->locked) continue;
            gboolean body = c->kind == CANVAS_BLOCK_IMAGE || c->kind == CANVAS_BLOCK_SHAPE;
            if (body && lands_on(w, c, c->x + c->w / 2.0, c->y + c->h / 2.0, FALSE)) {
                it = c;
                x = c->x + c->w / 2.0;
                y = c->y + c->h / 2.0;
            } else if (lands_on(w, c, c->x + c->w / 2.0, c->y + 3, FALSE)) {
                it = c;
                x = c->x + c->w / 2.0;
                y = c->y + 3;
            }
        }
        CanvasItem* other = it != NULL ? find_block(w, it, TRUE) : NULL;
        if (other == NULL) return FALSE;
        select_only(p, it);
        canvas_page_select_toggle(p, other);
        wait_frames(w->win, 2);
        g_string_append_printf(s, " %d (with %d selected)", page_side_index(w, it), page_side_index(w, other));
        click_at(w, s, x, y);
        return TRUE;
    }
    if (kind == T_GROUP_LOCK) {
        CanvasItem* it = find_block(w, NULL, TRUE);
        CanvasItem* other = it != NULL ? find_block(w, it, FALSE) : NULL;
        if (other == NULL) return FALSE;
        /* Both in a new group, the other locked */
        it->group = other->group = 7;
        other->locked = TRUE;
        canvas_page_selection_clear(p);
        wait_frames(w->win, 2);
        g_string_append_printf(s, " %d (group with %d locked)", page_side_index(w, it), page_side_index(w, other));
        const gdouble mv[] = {25, 25, 5, 5};
        drag_through(w, s, it->x + it->w / 2.0, it->y + it->h / 2.0, FALSE, mv, 2, 0, FALSE);
        return TRUE;
    }
    if (kind == T_LOCKED) {
        gint want = (gint)(round % 4);
        CanvasItem* items[64];
        gint n = page_side_items(w, items, 64);
        CanvasItem* it = NULL;
        for (gint pass = 0; pass < 2 && want == 3 && it == NULL; pass++) {
            for (gint m = 0; m < n && it == NULL; m++) {
                CanvasItem* c = items[m];
                if ((pass == 0 ? c->kind == CANVAS_BLOCK_IMAGE : c->kind == CANVAS_BLOCK_SHAPE && c->points == NULL) &&
                    lands_on(w, c, c->x + c->w / 2.0, c->y + c->h / 2.0, FALSE)) {
                    it = c;
                }
            }
        }
        if (want == 3) {
            if (it == NULL) return FALSE;
            it->locked = TRUE;
            gtk_root_set_focus(GTK_ROOT(gtk_widget_get_root(p->surface)), NULL);
            canvas_page_selection_clear(p);
            wait_frames(w->win, 2);
            g_string_append_printf(s, " locked %d (twice)", page_side_index(w, it));
            double_click_at(w, s, it->x + it->w / 2.0, it->y + it->h / 2.0);
            return TRUE;
        }
        for (gint m = 0; m < n && it == NULL; m++) {
            if (items[m]->kind == (want == 0 ? CANVAS_BLOCK_TABLE : CANVAS_BLOCK_TEXT)) it = items[m];
        }
        /* None: a new one */
        if (it == NULL) {
            gint nx = 150 + gtk_side_pick(200), ny = 120 + gtk_side_pick(150);
            it = want == 0 ? canvas_page_new_table(p, nx, ny, 2, 2) : canvas_page_new_text_box(p, nx, ny, "locked text");
            wait_frames(w->win, 2);
            gtk_side_wait(w->win, 60);
        }
        if (it == NULL) return FALSE;
        it->locked = TRUE;
        gtk_root_set_focus(GTK_ROOT(gtk_widget_get_root(p->surface)), NULL);
        canvas_page_selection_clear(p);
        wait_frames(w->win, 2);
        if (want == 1) {
            /* On the frame itself: its border (1 px), left or bottom */
            gboolean found = FALSE;
            gfloat fw = (gfloat)gtk_widget_get_width(it->frame), fh = (gfloat)gtk_widget_get_height(it->frame);
            const gfloat at[] = {-0.5f, fh / 2, fw / 2, fh + 0.5f, fw + 0.5f, fh / 2, fw / 2, -0.5f,
                                 0.5f, fh / 2, fw / 2, fh - 0.5f, fw - 0.5f, fh / 2, fw / 2, 0.5f};
            for (gint k = 0; k < 8 && !found; k++) {
                graphene_point_t in = GRAPHENE_POINT_INIT(at[2 * k], at[2 * k + 1]), out;
                if (!gtk_widget_compute_point(it->frame, p->surface, &in, &out)) return FALSE;
                x = out.x;
                y = out.y;
                found = lands_on(w, it, x, y, TRUE);
            }
        } else if (!centre_of(w, it->frame, &x, &y)) {
            return FALSE;
        }
        g_string_append_printf(s, " locked %d (%s, on it %d)", page_side_index(w, it),
                               want == 0 ? "table" : want == 1 ? "border" : "text",
                               lands_on(w, it, x, y, want == 1));
        if (want == 2) {
            const gdouble mv[] = {20, 5, 5, 2};
            drag_through(w, s, x, y, FALSE, mv, 2, 0, FALSE);
        } else {
            click_at(w, s, x, y);
        }
        return TRUE;
    }
    if (kind == T_DRAW_HOLD) {
        if (!empty_spot(w, &x, &y)) return FALSE;
        canvas_page_set_tool(p, odd ? CANVAS_TOOL_PENCIL : CANVAS_TOOL_RECT);
        save_kept = TRUE;
        const gdouble mv[] = {40, 30, 30, 20};
        drag_through(w, s, x, y, FALSE, mv, 2, 900, FALSE);
        return TRUE;
    }
    /* The eraser */
    CanvasItem* items[64];
    gint n = page_side_items(w, items, 64);
    CanvasItem* target = NULL;
    for (gint m = 0; m < n; m++) {
        if (kind == T_ERASE_LOCK ? items[m]->locked
                                 : !items[m]->locked && (target == NULL || items[m]->x + items[m]->w > target->x + target->w)) {
            target = items[m];
        }
    }
    if (kind == T_ERASE_LOCK && target == NULL && n > 0) {
        target = items[gtk_side_pick(n)];
        target->locked = TRUE;
    }
    if (target == NULL) return FALSE;
    canvas_page_set_tool(p, CANVAS_TOOL_ERASER);
    g_string_append_printf(s, " eraser on %d", page_side_index(w, target));
    click_at(w, s, target->x + target->w / 2.0, target->y + target->h / 2.0);
    return TRUE;
}

static void run(guint rounds) {
    GString* s = g_string_new(NULL);
    /* A double click only when meant (its clicks 40 ms apart): a step's
     * press and the last click of the step before, at the same place
     * some 250 ms apart, would make one or not after the load */
    g_object_set(gtk_settings_get_default(), "gtk-double-click-time", 150, NULL);
    /* The look of the blocks (a border on their frame, pressed on its own) */
    canvas_view_ensure_css();
    for (guint round = 0; round < rounds; round++) {
        PageSide w;
        page_side_open(&w, round, 2 + gtk_side_pick(7));
        if (w.page == NULL) {
            page_side_record("open", "no page");
            page_side_close(&w);
            continue;
        }
        watch_motions(w.win);
        /* Room around the window, for moves out of it */
        const gchar* wm[] = {"windowmove", "%w", "40", "40", NULL};
        gtk_side_xdotool(w.win, wm);
        gtk_side_wait(w.win, 30);
        page_side_remove_controllers(w.page->surface, 0, 0);
        CALL(canvas_drag_attach)(w.page);
        watch_updates(w.page->surface);
        canvas_menu_attach(w.page);
        g_string_append(s, "controllers");
        page_side_controllers(w.page->surface, s);
        page_side_record("attached", s->str);
        g_string_truncate(s, 0);
        gint steps = 5 + gtk_side_pick(12);
        for (gint i = 0; i < steps; i++) {
            CanvasPage* p = w.page;
            /* A save put off by the step before done: one put off now
             * comes from this step */
            if (p->save_source != 0) canvas_page_save_now(p);
            /* The history emptied: what this step pushes recorded; the
             * cursors of the lines taken off: those this step sets */
            canvas_history_clear(p->history);
            line_cursors_kept = TRUE;
            for (GtkWidget* c = gtk_widget_get_first_child(p->surface); c != NULL; c = gtk_widget_get_next_sibling(c)) {
                CanvasItem* it = canvas_item_of(c);
                if (canvas_draw_is_line(it) && it->content != NULL) gtk_widget_set_cursor(it->content, NULL);
            }
            CanvasItem* items[64];
            gint n = page_side_items(&w, items, 64);
            /* The tool, the selection, the grid, the zoom */
            gint t = gtk_side_pick(16);
            CanvasTool tool = t < 9 ? CANVAS_TOOL_SELECT : (CanvasTool)(t - 6);
            canvas_page_set_tool(p, tool);
            if (n > 0 && gtk_side_pick(2) == 0) {
                canvas_item_select(items[gtk_side_pick(n)]);
                for (gint m = gtk_side_pick(3); m > 0; m--) canvas_page_select_toggle(p, items[gtk_side_pick(n)]);
            }
            p->snap_grid = gtk_side_pick(3) != 0;
            if (gtk_side_pick(10) == 0) {
                gint z = gtk_side_pick(3) - 1;
                canvas_viewport_zoom_step(p->viewport, z);
            }
            gchar* saved_dir = NULL;
            if (gtk_side_pick(20) == 0) {
                saved_dir = p->dir;
                p->dir = NULL;
                g_string_append(s, "(no note) ");
            }
            g_string_append_printf(s, "tool %d grid %d", tool, p->snap_grid);
            /* Long enough for the viewport's reveal at the next frame; the
             * bars floating by the blocks placed (they follow them each
             * frame: a press under one or not after the load) */
            gtk_side_wait(w.win, 120);
            wait_frames(w.win, 2);
            gdouble x, y;
            pick_start(&w, s, &x, &y);
            /* The eraser on a locked block, or on the block the furthest
             * right (the page shrinks), now and then */
            gint aim = tool == CANVAS_TOOL_ERASER ? gtk_side_pick(3) : 2;
            CanvasItem* target = NULL;
            for (gint m = 0; m < n && aim < 2; m++) {
                if (aim == 0 ? items[m]->locked
                             : !items[m]->locked && (target == NULL || items[m]->x + items[m]->w > target->x + target->w)) {
                    target = items[m];
                    if (aim == 0) break;
                }
            }
            if (target != NULL) {
                x = target->x + target->w / 2.0;
                y = target->y + target->h / 2.0;
                g_string_append_printf(s, " %s %d", aim == 0 ? "locked" : "furthest", page_side_index(&w, target));
            }
            if (!in_window(&w, x, y)) {
                x = 20 + gtk_side_pick(300);
                y = 20 + gtk_side_pick(200);
                g_string_append(s, " (moved in)");
            }
            gint act = gtk_side_pick(12);
            gboolean shift = gtk_side_pick(4) == 0;
            /* The first steps of a round: the tour, one stop each */
            if (i < 6 && tour_step(&w, s, (gint)((round * 6 + (guint)i) % N_TOUR), round)) {
            } else if (act <= 5) {
                /* A drag */
                gdouble moves[8];
                gint n_moves = 1 + gtk_side_pick(4);
                gdouble cy = y;
                for (gint m = 0; m < n_moves; m++) {
                    moves[2 * m] = gtk_side_pick(4) == 0 ? gtk_side_pick(5) - 2 : gtk_side_pick(161) - 80;
                    moves[2 * m + 1] = gtk_side_pick(4) == 0 ? gtk_side_pick(5) - 2 : gtk_side_pick(121) - 60;
                    /* Above the page now and then: the band kept on it */
                    if (gtk_side_pick(8) == 0) moves[2 * m + 1] = -12 - cy;
                    cy += moves[2 * m + 1];
                }
                /* Held longer than the save put off now and then */
                gint hold = gtk_side_pick(4) == 0 ? 900 : 0;
                drag_through(&w, s, x, y, shift, moves, n_moves, hold, gtk_side_pick(4) == 0);
            } else if (act <= 7) {
                g_string_append_printf(s, " click at %.0f,%.0f shift %d", x, y, shift);
                move_to(&w, x, y);
                if (shift) xdo2(w.win, "keydown", "shift");
                xdo2(w.win, "click", "1");
                if (shift) xdo2(w.win, "keyup", "shift");
            } else if (act == 8) {
                g_string_append_printf(s, " double click at %.0f,%.0f", x, y);
                move_to(&w, x, y);
                const gchar* args[] = {"click", "--repeat", "2", "--delay", "40", "1", NULL};
                gtk_side_xdotool(w.win, args);
            } else if (act == 9) {
                g_string_append_printf(s, " move to %.0f,%.0f then out", x, y);
                /* (the move seen before the pointer leaves: the place kept) */
                guint seen = motions_seen;
                move_to(&w, x, y);
                wait_motion(w.win, seen);
                gtk_side_wait(w.win, 30);
                const gchar* args[] = {"mousemove", "--window", "%w", "2000", "2000", NULL};
                if (gtk_side_pick(2) == 0) gtk_side_xdotool(w.win, args);
            } else if (act == 10) {
                drop_files(&w, s, x, y);
            } else {
                /* A line mostly, selected alone mostly */
                CanvasItem* it = n > 0 ? items[gtk_side_pick(n)] : NULL;
                for (gint m = 0; m < n && gtk_side_pick(4) != 0; m++) {
                    if (items[m]->points != NULL && items[m]->points->len > 0) {
                        it = items[m];
                        if (gtk_side_pick(2) == 0) break;
                    }
                }
                if (it != NULL) {
                    gint how = gtk_side_pick(4);
                    if (how != 0) select_only(p, it);
                    /* Another block selected after it */
                    if (how == 1 && n > 1) {
                        CanvasItem* other = items[gtk_side_pick(n)];
                        if (other != it) canvas_page_select_toggle(p, other);
                    }
                    guint idx = (guint)gtk_side_pick(it->points != NULL ? (gint)it->points->len + 2 : 3);
                    gboolean r = CALL(canvas_drag_remove_point)(p, it, idx);
                    g_string_append_printf(s, " remove point %u of %d -> %d", idx, page_side_index(&w, it), r);
                }
            }
            gtk_side_wait(w.win, 120);
            if (saved_dir != NULL) p->dir = saved_dir;
            g_string_append_c(s, '\n');
            /* The save the page put off (C on both sides) done now, not
             * when its timer happens to fire */
            /* (only after a stroke held past the save delay: elsewhere a
             * save put off at the press is done before the record or not
             * after the load) */
            if (save_kept) g_string_append_printf(s, "save pending %d\n", p->save_source != 0);
            save_kept = FALSE;
            /* The extent as the step left it (the save sets it again) */
            gint ew, eh;
            gtk_widget_get_size_request(p->surface, &ew, &eh);
            g_string_append_printf(s, "extent %dx%d\n", ew, eh);
            if (p->save_source != 0) canvas_page_save_now(p);
            page_side_state(&w, s);
            extra_state(&w, s);
            gchar* label = g_strdup_printf("round %u step %d", round, i);
            if (g_getenv("DIFF_UPDATES") != NULL) g_printerr("rec %s\n", label);
            page_side_record(label, s->str);
            g_free(label);
            g_string_truncate(s, 0);
            /* A Crop dialog opened: closed */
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
    return gtk_side_main(argc, argv, "canvas_drag", run);
}
