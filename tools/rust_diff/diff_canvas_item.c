/* Differential test of canvas_item (tools/rust_difftest.sh
 * src/canvas/canvas_item.c), on the frame of gtk_side.h.
 *
 * Each round: a note folder with a picture (random pixels) and a window
 * with a page surface (a GtkFixed), waited for until it is active; random
 * blocks added with canvas_item_add(), a text, a line, a labelled shape and
 * a cropped picture first (text with styled runs, centred or not, invalid
 * UTF-8 now and then, made valid by canvas_doc_add_text() or not; pictures,
 * missing or cropped, crops of 0; shapes of every type with a label or not,
 * lines and arrows with points; tables; an unknown kind; sizes below the
 * minimums, set past canvas_doc_add_*(); ids, bound ends, groups, locked;
 * the change callback logging or NULL; NULL block or surface). Random
 * steps: an item moved, resized or turned and placed; locked or unlocked
 * (or all of them, locked as they were first, a cursor put on their
 * content, each one turned over or not); its note folder changed; centred;
 * edited or selected (the focus moves); a selection made in its text then
 * cleared; bounds and rotatable of every item (one turned first, not
 * placed); resize_side() of a widget of an item; in_label() and
 * label_text() (the label focused, or the focus elsewhere; a widget put
 * inside the label), in_label() of every label and the widget inside it;
 * text typed in a text box or a label with pending styles, the cursor moved
 * first or not (to a line start after a styled line, or to the end of a
 * styled text, too), the insert mark or the selection bound moved alone;
 * styles applied; a table row or column added or removed (the item made
 * wider first, not placed, now and then); the selected class put on a line
 * or taken off; the focus taken away; frames waited for. Compared after
 * each step: the results; every item's fields and note folder; the widget
 * tree of the surface (cursors, classes, visibility, sizes); the child
 * transforms on the surface; the item of each frame and content
 * (canvas_item_of()), of the focus; the document of the items
 * (canvas_items_to_doc() as XML); the change callbacks logged; the pixels
 * of the window at times (after a line step always; the text cursor not
 * blinking); every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "canvas/canvas_item.h"
#include "canvas/canvas_table.h"
#include "canvas/canvas_text.h"
#include "gtk_side.h"

#include <gdk-pixbuf/gdk-pixbuf.h>

CanvasItem* c_canvas_item_of(GtkWidget* w);
void c_canvas_item_select(CanvasItem* it);
void c_canvas_item_edit(CanvasItem* it);
void c_canvas_item_clear_text_selection(CanvasItem* it);
void c_canvas_item_place(CanvasItem* it);
gboolean c_canvas_item_rotatable(const CanvasItem* it);
void c_canvas_item_bounds(const CanvasItem* it, CanvasRect* out);
void c_canvas_item_set_locked(CanvasItem* it, gboolean locked);
gboolean c_canvas_item_in_label(CanvasItem* it, GtkWidget* hit);
gboolean c_canvas_item_resize_side(GtkWidget* w, gint* sx, gint* sy);
gboolean c_canvas_item_centered(const CanvasItem* it);
void c_canvas_item_set_centered(CanvasItem* it, gboolean centered);
gchar* c_canvas_item_label_text(const CanvasItem* it);
void c_canvas_item_set_dir(CanvasItem* it, const gchar* dir);
CanvasItem* c_canvas_item_add(CanvasPage* p, GtkWidget* surface, const gchar* dir, const CanvasBlock* b,
                              CanvasItemNotify on_change, gboolean loading);
CanvasDoc* c_canvas_items_to_doc(GtkWidget* surface);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

#define MAX_ITEMS 9

static GString* log_s;

static void on_change(CanvasPage* p) {
    g_string_append_printf(log_s, " change(%d)", GPOINTER_TO_INT(p));
}

typedef struct {
    GtkWidget* win;
    GtkWidget* fixed;
    GtkWidget* other; /* a focusable widget beside the surface */
    gchar* dir;
    gchar* dir2;
    CanvasItem* it[MAX_ITEMS];
    gint n;
} World;

static void make_picture(const gchar* dir) {
    gchar* media = g_build_filename(dir, "media", NULL);
    g_mkdir_with_parents(media, 0755);
    gint w = 5 + gtk_side_pick(200), h = 5 + gtk_side_pick(200);
    GdkPixbuf* pb = gdk_pixbuf_new(GDK_COLORSPACE_RGB, FALSE, 8, w, h);
    guchar* px = gdk_pixbuf_get_pixels(pb);
    gint stride = gdk_pixbuf_get_rowstride(pb);
    guint32 seed = (guint32)gtk_side_pick(1 << 30);
    for (gint y = 0; y < h; y++) {
        for (gint x = 0; x < 3 * w; x++) {
            seed = seed * 1103515245u + 12345u;
            px[y * stride + x] = (guchar)(seed >> 16);
        }
    }
    gchar* path = g_build_filename(media, "0001.png", NULL);
    gdk_pixbuf_save(pb, path, "png", NULL, NULL);
    g_free(path);
    g_object_unref(pb);
    g_free(media);
}

static const gchar* const TEXTS[] = {"", "Hello", "two\nlines", "é à ü\nmore text here", "[ ] task\n[x] done",
                                     "a long line of words that wraps around in a narrow box", "bad \xff byte"};
static const gchar* const COLORS[] = {"fg", "accent", "error", "bogus", NULL};

/* A random block; forced 0: a text, 1: a line or an arrow, 2: a shape
 * with a label, 3: a cropped picture (-1: any) */
static CanvasBlock* random_block(CanvasDoc* doc, gint forced) {
    gint kind = forced == 0 ? 0 : forced == 3 ? 2 : forced > 0 ? 3 : gtk_side_pick(9);
    gint x = gtk_side_pick(400) - 20, y = gtk_side_pick(300) - 20;
    gint w = gtk_side_pick(5) == 0 ? gtk_side_pick(30) - 5 : 20 + gtk_side_pick(200);
    gint h = gtk_side_pick(5) == 0 ? gtk_side_pick(30) - 5 : 20 + gtk_side_pick(150);
    CanvasBlock* b;
    if (kind <= 1) {
        b = canvas_doc_add_text(doc, x, y, w, GTK_SIDE_SOME(TEXTS));
        b->centered = gtk_side_pick(2);
        gint runs = gtk_side_pick(4);
        for (gint i = 0; i < runs; i++) {
            gint s = gtk_side_pick(20) - 2;
            canvas_block_add_run(b, s, s + gtk_side_pick(12), (guint)gtk_side_pick(1 << 17));
        }
        if (gtk_side_pick(8) == 0) {
            g_free(b->text);
            b->text = NULL;
        } else if (gtk_side_pick(3) == 0) {
            /* Not made valid by canvas_doc_add_text() */
            g_free(b->text);
            b->text = g_strdup(gtk_side_pick(2) ? "bad \xff byte\n\xc3" : GTK_SIDE_SOME(TEXTS));
        }
    } else if (kind == 2) {
        b = canvas_doc_add_image(doc, x, y, w, h,
                                 forced != 3 && gtk_side_pick(4) == 0 ? "media/missing.png" : "media/0001.png");
        if (forced == 3) {
            b->crop_x = g_rand_double_range(gtk_side_rnd, 0.2, 0.6);
            b->crop_y = g_rand_double_range(gtk_side_rnd, 0.2, 0.6);
            b->crop_w = g_rand_double_range(gtk_side_rnd, 0.1, 0.4);
            b->crop_h = g_rand_double_range(gtk_side_rnd, 0.1, 0.4);
        } else if (gtk_side_pick(2)) {
            b->crop_x = g_rand_double_range(gtk_side_rnd, -0.2, 0.8);
            b->crop_y = g_rand_double_range(gtk_side_rnd, -0.2, 0.8);
            b->crop_w = g_rand_double_range(gtk_side_rnd, -0.2, 1.0);
            b->crop_h = g_rand_double_range(gtk_side_rnd, -0.2, 1.0);
            if (gtk_side_pick(3) == 0) b->crop_w = 0;
            if (gtk_side_pick(3) == 0) b->crop_h = 0;
        }
    } else if (kind <= 6) {
        CanvasShapeType type = forced == 1   ? (gtk_side_pick(2) ? CANVAS_SHAPE_LINE : CANVAS_SHAPE_ARROW)
                               : forced == 2 ? CANVAS_SHAPE_RECT + gtk_side_pick(3)
                                             : (CanvasShapeType)gtk_side_pick(7);
        b = canvas_doc_add_shape(doc, x, y, w, h, type);
        g_free(b->stroke_color);
        b->stroke_color = g_strdup(GTK_SIDE_SOME(COLORS));
        b->fill_style = (CanvasFillStyle)gtk_side_pick(3);
        b->stroke_width = gtk_side_pick(6) - 1;
        b->rough = gtk_side_pick(2);
        b->angle = gtk_side_pick(3) == 0 ? gtk_side_pick(800) - 400 : 0;
        if (forced == 2 || gtk_side_pick(2)) {
            g_free(b->text);
            b->text = g_strdup(GTK_SIDE_SOME(TEXTS));
        }
        if (type == CANVAS_SHAPE_LINE || type == CANVAS_SHAPE_ARROW || type == CANVAS_SHAPE_FREEHAND ||
            gtk_side_pick(6) == 0) {
            gint np = gtk_side_pick(6);
            if (b->points == NULL) b->points = g_array_new(FALSE, FALSE, sizeof(CanvasPoint));
            for (gint i = 0; i < np; i++) {
                CanvasPoint p = {gtk_side_pick(MAX(w, 1)), gtk_side_pick(MAX(h, 1))};
                g_array_append_val(b->points, p);
            }
        }
    } else if (kind <= 7) {
        b = canvas_doc_add_table(doc, x, y, 1 + gtk_side_pick(3), 1 + gtk_side_pick(3));
        b->w = w;
        b->h = h;
        for (gint r = 0; r < b->table_rows; r++) {
            for (gint c = 0; c < b->table_cols; c++) {
                if (gtk_side_pick(2)) canvas_table_set_cell(b, r, c, GTK_SIDE_SOME(TEXTS));
            }
        }
        if (gtk_side_pick(2)) canvas_table_set_col_width(b, 0, 30 + gtk_side_pick(100));
    } else {
        b = canvas_doc_add_text(doc, x, y, w, "odd");
        b->kind = (CanvasBlockKind)7;
    }
    if (gtk_side_pick(4) == 0) {
        /* Below the minimums (canvas_doc_add_*() keep some) */
        b->w = gtk_side_pick(30) - 5;
        b->h = gtk_side_pick(30) - 5;
    }
    b->id = gtk_side_pick(10) == 0 ? 0 : 1 + gtk_side_pick(20);
    b->start_id = gtk_side_pick(3) == 0 ? gtk_side_pick(10) : 0;
    b->end_id = gtk_side_pick(3) == 0 ? gtk_side_pick(10) : 0;
    b->group = gtk_side_pick(3) == 0 ? 1 + gtk_side_pick(3) : 0;
    b->locked = gtk_side_pick(5) == 0;
    return b;
}

static gint index_of(World* w, CanvasItem* it) {
    if (it == NULL) return -1;
    for (gint k = 0; k < w->n; k++) {
        if (w->it[k] == it) return k;
    }
    return 99;
}

static void collect(GtkWidget* w, GPtrArray* out) {
    g_ptr_array_add(out, w);
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        collect(c, out);
    }
}

static void buffer_state(GString* s, GtkTextBuffer* buf) {
    GtkTextIter a, b;
    gtk_text_buffer_get_bounds(buf, &a, &b);
    gchar* text = gtk_text_buffer_get_text(buf, &a, &b, TRUE);
    gchar* esc = g_strescape(text, NULL);
    g_string_append_printf(s, " text[%s] styles", esc);
    g_free(esc);
    g_free(text);
    GtkTextIter i = a;
    while (!gtk_text_iter_is_end(&i)) {
        GtkTextIter next = i;
        gtk_text_iter_forward_to_tag_toggle(&next, NULL);
        g_string_append_printf(s, " %d-%d:%x", gtk_text_iter_get_offset(&i), gtk_text_iter_get_offset(&next),
                               canvas_text_styles_at(buf, &i));
        i = next;
    }
    GtkTextIter ins, bound;
    gtk_text_buffer_get_iter_at_mark(buf, &ins, gtk_text_buffer_get_insert(buf));
    gtk_text_buffer_get_iter_at_mark(buf, &bound, gtk_text_buffer_get_selection_bound(buf));
    g_string_append_printf(s, " cursor %d,%d", gtk_text_iter_get_offset(&ins), gtk_text_iter_get_offset(&bound));
}

static void state(World* w, GString* s, gboolean pixels) {
    for (gint k = 0; k < w->n; k++) {
        CanvasItem* it = w->it[k];
        g_string_append_printf(s, "item %d: page %d kind %d id %d ends %d,%d locked %d group %d box %d,%d %dx%d"
                                  " angle %.3f aspect %.4f crop %.4f,%.4f,%.4f,%.4f src %s shape %d color %s fill %d"
                                  " width %d rough %d active %d pending %x insert %x table %d",
                               k, GPOINTER_TO_INT(it->page), it->kind, it->id, it->start_id, it->end_id, it->locked,
                               it->group, it->x, it->y, it->w, it->h, it->angle, it->aspect, it->crop_x, it->crop_y,
                               it->crop_w, it->crop_h, it->src != NULL ? it->src : "-", it->shape_type,
                               it->stroke_color != NULL ? it->stroke_color : "-", it->fill_style, it->stroke_width,
                               it->rough, it->active_point, it->pending, it->insert_styles, it->table_block != NULL);
        const gchar* note_dir = it->frame != NULL ? g_object_get_data(G_OBJECT(it->frame), "note-dir") : NULL;
        g_string_append_printf(s, " dir %s", note_dir == NULL                  ? "-"
                                            : g_strcmp0(note_dir, w->dir) == 0  ? "dir"
                                            : g_strcmp0(note_dir, w->dir2) == 0 ? "dir2"
                                                                                : "other");
        if (it->points != NULL) {
            g_string_append(s, " points");
            for (guint i = 0; i < it->points->len; i++) {
                const CanvasPoint* p = &g_array_index(it->points, CanvasPoint, i);
                g_string_append_printf(s, " %.3f,%.3f", p->x, p->y);
            }
        }
        if (it->buffer != NULL) buffer_state(s, it->buffer);
        if (it->label != NULL) buffer_state(s, gtk_text_view_get_buffer(GTK_TEXT_VIEW(it->label)));
        g_string_append_printf(s, " content %s label %d frame %d of content %d\n",
                               it->content != NULL ? G_OBJECT_TYPE_NAME(it->content) : "-", it->label != NULL,
                               index_of(w, CALL(canvas_item_of)(it->frame)),
                               index_of(w, CALL(canvas_item_of)(it->content)));
        graphene_matrix_t m;
        if (gtk_widget_compute_transform(it->frame, w->fixed, &m)) {
            gfloat v[16];
            graphene_matrix_to_float(&m, v);
            g_string_append_printf(s, "  at %.2f,%.2f %.4f,%.4f\n", v[12], v[13], v[0], v[1]);
        }
    }
    gchar* dump = widget_dump(w->fixed);
    g_string_append(s, dump);
    g_free(dump);
    CanvasDoc* doc = CALL(canvas_items_to_doc)(w->fixed);
    gchar* xml = canvas_doc_to_xml(doc);
    g_string_append_printf(s, "doc %s\n", xml);
    g_free(xml);
    canvas_doc_free(doc);
    GtkWidget* focus = gtk_root_get_focus(GTK_ROOT(w->win));
    g_string_append_printf(s, "focus %s of %d\n", focus != NULL ? G_OBJECT_TYPE_NAME(focus) : "-",
                           index_of(w, CALL(canvas_item_of)(focus)));
    g_string_append_printf(s, "log%s\n", log_s->str);
    g_string_truncate(log_s, 0);
    if (pixels) {
        gchar* r = widget_dump_render(w->win);
        g_string_append_printf(s, "%s\n", r);
        g_free(r);
    }
}

static CanvasItem* some_item(World* w) {
    return w->n > 0 && gtk_side_pick(12) != 0 ? w->it[gtk_side_pick(w->n)] : NULL;
}

/* An item of one of the kinds asked for, or NULL */
static CanvasItem* item_like(World* w, gboolean (*ok)(CanvasItem* it)) {
    gint start = w->n > 0 ? gtk_side_pick(w->n) : 0;
    for (gint i = 0; i < w->n; i++) {
        CanvasItem* it = w->it[(start + i) % w->n];
        if (ok(it)) return it;
    }
    return NULL;
}

static gboolean is_text(CanvasItem* it) {
    return it->kind == CANVAS_BLOCK_TEXT;
}

static gboolean has_label(CanvasItem* it) {
    return it->label != NULL;
}

static gboolean is_table(CanvasItem* it) {
    return it->kind == CANVAS_BLOCK_TABLE;
}

static gboolean is_line(CanvasItem* it) {
    return it->kind == CANVAS_BLOCK_SHAPE &&
           (it->shape_type == CANVAS_SHAPE_LINE || it->shape_type == CANVAS_SHAPE_ARROW);
}

static void step(World* w, gint what, GString* s) {
    CanvasItem* it = some_item(w);
    g_string_append_printf(s, "step %d on %d: ", what, index_of(w, it));
    switch (what) {
    case 0: {
        if (it == NULL) {
            CALL(canvas_item_place)(NULL);
            break;
        }
        gint how = gtk_side_pick(4);
        if (how == 0) {
            it->x += gtk_side_pick(201) - 100;
            it->y += gtk_side_pick(201) - 100;
        } else if (how == 1) {
            it->w = 10 + gtk_side_pick(250);
            it->h = 10 + gtk_side_pick(200);
        } else if (how == 2) {
            it->angle = gtk_side_pick(4) == 0 ? 0 : gtk_side_pick(720) - 360;
        }
        g_string_append_printf(s, "place (%d)", how);
        CALL(canvas_item_place)(it);
        break;
    }
    case 1: {
        if (gtk_side_pick(2)) {
            /* Every item: a cursor put on its content (as canvas_line does
             * on a line), locked as it is, then locked or unlocked (each
             * one turned over when -1) */
            gint locked = gtk_side_pick(3) - 1;
            g_string_append_printf(s, "all locked as they are, then %d", locked);
            for (gint k = 0; k < w->n; k++) {
                if (w->it[k]->content != NULL) gtk_widget_set_cursor_from_name(w->it[k]->content, "pointer");
                CALL(canvas_item_set_locked)(w->it[k], w->it[k]->locked);
            }
            for (gint k = 0; k < w->n; k++) {
                CALL(canvas_item_set_locked)(w->it[k], locked < 0 ? !w->it[k]->locked : locked);
            }
            break;
        }
        gboolean locked = gtk_side_pick(2);
        g_string_append_printf(s, "locked %d", locked);
        CALL(canvas_item_set_locked)(it, locked);
        break;
    }
    case 2: {
        gint d = gtk_side_pick(4);
        g_string_append_printf(s, "dir %d", d);
        CALL(canvas_item_set_dir)(it, d == 0 ? NULL : d == 1 ? w->dir2 : w->dir);
        break;
    }
    case 3: {
        gboolean c = gtk_side_pick(2);
        CALL(canvas_item_set_centered)(it, c);
        g_string_append_printf(s, "centered %d: %d", c, CALL(canvas_item_centered)(it));
        break;
    }
    case 4:
        g_string_append(s, "edit");
        CALL(canvas_item_edit)(it);
        break;
    case 5:
        g_string_append(s, "select");
        CALL(canvas_item_select)(it);
        break;
    case 6: {
        /* A selection in a text box or a label, or an entry of a table */
        CanvasItem* t = item_like(w, gtk_side_pick(2) ? is_text : gtk_side_pick(2) ? has_label : is_table);
        if (t != NULL) {
            GPtrArray* all = g_ptr_array_new();
            collect(t->frame, all);
            for (guint i = 0; i < all->len; i++) {
                GtkWidget* x = g_ptr_array_index(all, i);
                if (GTK_IS_TEXT_VIEW(x)) {
                    GtkTextBuffer* buf = gtk_text_view_get_buffer(GTK_TEXT_VIEW(x));
                    gint n = gtk_text_buffer_get_char_count(buf);
                    GtkTextIter a, b;
                    gtk_text_buffer_get_iter_at_offset(buf, &a, gtk_side_pick(n + 1));
                    gtk_text_buffer_get_iter_at_offset(buf, &b, gtk_side_pick(n + 1));
                    gtk_text_buffer_select_range(buf, &a, &b);
                } else if (GTK_IS_EDITABLE(x) && !GTK_IS_TEXT(x)) {
                    gint n = (gint)g_utf8_strlen(gtk_editable_get_text(GTK_EDITABLE(x)), -1);
                    gtk_editable_select_region(GTK_EDITABLE(x), gtk_side_pick(n + 1), gtk_side_pick(n + 1));
                }
            }
            g_ptr_array_unref(all);
        }
        g_string_append_printf(s, "selection in %d, cleared in %d", index_of(w, t), index_of(w, it));
        if (gtk_side_pick(5) != 0) it = t;
        CALL(canvas_item_clear_text_selection)(it);
        break;
    }
    case 7:
        if (it != NULL && gtk_side_pick(2)) {
            /* Turned without being placed: only a turnable item's bounds turn */
            it->angle = 15 + gtk_side_pick(300);
            g_string_append_printf(s, "angle %g, ", it->angle);
        }
        g_string_append(s, "bounds");
        for (gint k = -1; k < w->n; k++) {
            CanvasItem* x = k < 0 ? NULL : w->it[k];
            g_string_append_printf(s, " %d", CALL(canvas_item_rotatable)(x));
            if (x != NULL) {
                CanvasRect r = {-7, -7, -7, -7};
                CALL(canvas_item_bounds)(x, &r);
                g_string_append_printf(s, "(%d,%d %dx%d)", r.x, r.y, r.w, r.h);
            }
        }
        break;
    case 8: {
        GPtrArray* all = g_ptr_array_new();
        collect(w->fixed, all);
        GtkWidget* x = gtk_side_pick(15) == 0 ? NULL : g_ptr_array_index(all, gtk_side_pick((gint)all->len));
        gint sx = 7, sy = 7;
        gboolean null_out = gtk_side_pick(6) == 0;
        gboolean r = CALL(canvas_item_resize_side)(x, null_out ? NULL : &sx, null_out ? NULL : &sy);
        g_string_append_printf(s, "side of %s: %d %d,%d", x != NULL ? G_OBJECT_TYPE_NAME(x) : "NULL", r, sx, sy);
        if (r && !null_out) {
            gint sx2 = 9;
            CALL(canvas_item_resize_side)(x, &sx2, NULL);
            g_string_append_printf(s, " %d", sx2);
        }
        g_ptr_array_unref(all);
        break;
    }
    case 9: {
        GPtrArray* all = g_ptr_array_new();
        collect(w->fixed, all);
        CanvasItem* l = gtk_side_pick(3) ? item_like(w, has_label) : it;
        if (l != NULL && l->label != NULL && gtk_side_pick(2)) {
            gtk_widget_set_visible(l->label, TRUE);
            gtk_widget_grab_focus(l->label);
        } else if (gtk_side_pick(2)) {
            gtk_widget_grab_focus(w->other);
        }
        if (l != NULL && l->label != NULL && gtk_widget_get_first_child(l->label) == NULL) {
            /* A widget inside the label */
            gtk_text_view_add_overlay(GTK_TEXT_VIEW(l->label), gtk_label_new("in"), 0, 0);
        }
        GtkWidget* x = NULL;
        gint pick = gtk_side_pick(4);
        if (pick == 0 && l != NULL && l->label != NULL) {
            x = l->label;
        } else if (pick == 1 && l != NULL && l->label != NULL) {
            x = gtk_widget_get_first_child(l->label);
        } else if (pick != 3) {
            x = g_ptr_array_index(all, gtk_side_pick((gint)all->len));
        }
        gchar* text = CALL(canvas_item_label_text)(l);
        gchar* esc = text != NULL ? g_strescape(text, NULL) : NULL;
        g_string_append_printf(s, "in label of %d: %d text %s", index_of(w, l), CALL(canvas_item_in_label)(l, x),
                               esc != NULL ? esc : "(null)");
        g_free(esc);
        g_free(text);
        /* And the label and the widget inside it of every item, focused or not */
        for (gint k = 0; k < w->n; k++) {
            CanvasItem* x2 = w->it[k];
            if (x2->label == NULL) continue;
            g_string_append_printf(s, " %d:%d,%d", k, CALL(canvas_item_in_label)(x2, x2->label),
                                   CALL(canvas_item_in_label)(x2, gtk_widget_get_first_child(x2->label)));
        }
        g_ptr_array_unref(all);
        break;
    }
    case 10:
    case 11: {
        /* Typed in a text box or a label */
        CanvasItem* t = item_like(w, gtk_side_pick(3) ? is_text : has_label);
        if (t == NULL) break;
        GtkTextBuffer* buf = t->buffer != NULL ? t->buffer : gtk_text_view_get_buffer(GTK_TEXT_VIEW(t->label));
        gint where = gtk_side_pick(4); /* 3: at a line start, styled */
        gboolean at_end = FALSE;
        if (where == 3) {
            /* At the start of a line after a styled one */
            gint n = gtk_text_buffer_get_char_count(buf);
            canvas_text_apply_styles(buf, 0, n, 1u << gtk_side_pick(6));
            GtkTextIter at;
            gtk_text_buffer_get_iter_at_line(buf, &at, gtk_side_pick(gtk_text_buffer_get_line_count(buf)));
            gtk_text_buffer_place_cursor(buf, &at);
            g_string_append_printf(s, "at line %d, ", gtk_text_iter_get_line(&at));
        } else if (where == 2) {
            /* At the end of a styled text, the pending styles turning one
             * of them off or not */
            guint st = 1u << gtk_side_pick(6);
            GtkTextIter at;
            canvas_text_apply_styles(buf, 0, gtk_text_buffer_get_char_count(buf), st);
            gtk_text_buffer_get_end_iter(buf, &at);
            gtk_text_buffer_place_cursor(buf, &at);
            t->pending = st | (gtk_side_pick(2) ? 1u << gtk_side_pick(6) : 0);
            at_end = TRUE;
            g_string_append_printf(s, "at the end of %x, ", st);
        } else if (where >= 1) {
            GtkTextIter at;
            gtk_text_buffer_get_iter_at_offset(buf, &at, gtk_side_pick(gtk_text_buffer_get_char_count(buf) + 1));
            gtk_text_buffer_place_cursor(buf, &at);
        }
        if (!at_end) t->pending = gtk_side_pick(2) ? (guint)gtk_side_pick(1 << 17) : 0;
        if (t->pending != 0 && !at_end && where != 3 && gtk_side_pick(2)) {
            /* A mark moved: the insert one alone (a selection extended), or
             * the selection bound alone */
            gboolean ins = gtk_side_pick(2);
            GtkTextIter at;
            gtk_text_buffer_get_iter_at_offset(buf, &at, gtk_side_pick(gtk_text_buffer_get_char_count(buf) + 1));
            gtk_text_buffer_move_mark_by_name(buf, ins ? "insert" : "selection_bound", &at);
            g_string_append_printf(s, "%s moved, pending %x, ", ins ? "insert" : "bound", t->pending);
        }
        static const gchar* const TYPED[] = {"x", "word ", "é", "\n", "two\nlines"};
        const gchar* typed = GTK_SIDE_SOME(TYPED);
        gchar* esc = g_strescape(typed, NULL);
        g_string_append_printf(s, "typed [%s] in %d, pending %x", esc, index_of(w, t), t->pending);
        g_free(esc);
        if (!at_end && where != 3 && gtk_side_pick(3) == 0) {
            GtkTextIter at;
            gtk_text_buffer_get_iter_at_offset(buf, &at, gtk_side_pick(gtk_text_buffer_get_char_count(buf) + 1));
            gtk_text_buffer_insert(buf, &at, typed, -1);
        } else {
            gtk_text_buffer_insert_at_cursor(buf, typed, -1);
        }
        if (gtk_side_pick(3) == 0) {
            GtkTextIter a, b;
            gtk_text_buffer_get_bounds(buf, &a, &b);
            gtk_text_buffer_delete(buf, &a, &b);
            g_string_append(s, ", then all deleted");
        }
        break;
    }
    case 12: {
        CanvasItem* t = item_like(w, is_text);
        if (t == NULL) break;
        gint n = gtk_text_buffer_get_char_count(t->buffer);
        gint a = gtk_side_pick(n + 1), b = gtk_side_pick(n + 1);
        guint st = (guint)gtk_side_pick(1 << 17);
        g_string_append_printf(s, "styles %x on %d-%d of %d", st, a, b, index_of(w, t));
        canvas_text_apply_styles(t->buffer, MIN(a, b), MAX(a, b), st);
        break;
    }
    case 13: {
        CanvasItem* t = item_like(w, is_table);
        if (t == NULL) break;
        CanvasTableAction a = (CanvasTableAction)gtk_side_pick(6);
        gboolean wider = gtk_side_pick(2);
        g_string_append_printf(s, "table %d action %d, wider %d", index_of(w, t), a, wider);
        if (wider) t->w += 10; /* not placed: the change places it */
        if (canvas_table_widget_can(t->content, a)) canvas_table_widget_apply(t->content, a);
        break;
    }
    case 14: {
        CanvasItem* l = item_like(w, is_line);
        if (l == NULL) break;
        gint how = gtk_side_pick(3);
        g_string_append_printf(s, "line %d: %d", index_of(w, l), how);
        l->active_point = gtk_side_pick(4) - 1;
        if (how == 0) {
            gtk_widget_add_css_class(l->frame, CANVAS_SELECTED_CLASS);
        } else if (how == 1) {
            gtk_widget_remove_css_class(l->frame, CANVAS_SELECTED_CLASS);
        } else {
            gtk_widget_grab_focus(l->frame);
        }
        break;
    }
    case 15:
        g_string_append(s, "focus away");
        gtk_widget_grab_focus(w->other);
        break;
    default:
        g_string_append(s, "wait");
        gtk_side_wait(w->win, 80);
        break;
    }
}

static void run(guint rounds) {
    log_s = g_string_new(NULL);
    /* A text cursor drawn or not by the time of a render: no blinking */
    g_object_set(gtk_settings_get_default(), "gtk-cursor-blink", FALSE, NULL);
    for (guint round = 0; round < rounds; round++) {
        World w = {0};
        /* Each side its own files: both sides run at once in DIFF_DIR */
        w.dir = g_strdup_printf("%s/item-%d-round-%u", gtk_side_dir, gtk_side_me, round);
        w.dir2 = g_strdup_printf("%s/item-%d-round-%u-moved", gtk_side_dir, gtk_side_me, round);
        make_picture(w.dir);
        make_picture(w.dir2);
        w.win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(w.win), 600, 500);
        GtkWidget* box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        w.other = gtk_button_new_with_label("other");
        gtk_box_append(GTK_BOX(box), w.other);
        w.fixed = gtk_fixed_new();
        gtk_widget_set_vexpand(w.fixed, TRUE);
        gtk_box_append(GTK_BOX(box), w.fixed);
        gtk_window_set_child(GTK_WINDOW(w.win), box);
        CanvasDoc* doc = canvas_doc_new();
        gint n = 4 + gtk_side_pick(MAX_ITEMS - 3);
        GString* s = g_string_new("build:");
        for (gint i = 0; i < n; i++) {
            /* (a text, a line, a labelled shape and a cropped picture first) */
            CanvasBlock* b = random_block(doc, i < 4 ? i : -1);
            gint k = i < 4 ? 2 : gtk_side_pick(25);
            if (k == 0) {
                g_string_append_printf(s, " NULL block %d", CALL(canvas_item_add)(NULL, w.fixed, w.dir, NULL, on_change,
                                                                                  FALSE) == NULL);
                continue;
            }
            if (k == 1) {
                g_string_append_printf(s, " NULL surface %d", CALL(canvas_item_add)(NULL, NULL, w.dir, b, on_change,
                                                                                    FALSE) == NULL);
                continue;
            }
            CanvasItem* it = CALL(canvas_item_add)(GINT_TO_POINTER(100 + i), w.fixed,
                                                   gtk_side_pick(8) == 0 ? NULL : w.dir, b,
                                                   gtk_side_pick(5) == 0 ? NULL : on_change, gtk_side_pick(2));
            g_string_append_printf(s, " %d", it != NULL);
            if (it != NULL) w.it[w.n++] = it;
        }
        g_string_append_c(s, '\n');
        canvas_doc_free(doc);
        gtk_window_present(GTK_WINDOW(w.win));
        gtk_side_wait(w.win, 100);
        /* (focus events once the window is active) */
        for (gint t = 0; t < 100 && !gtk_window_is_active(GTK_WINDOW(w.win)); t++) gtk_side_wait(w.win, 20);
        state(&w, s, TRUE);
        gchar* label = g_strdup_printf("round %u build", round);
        gtk_side_record(label, s->str);
        g_free(label);
        g_string_truncate(s, 0);
        gint steps = 6 + gtk_side_pick(16);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(18);
            step(&w, what, s);
            gboolean pixels = gtk_side_pick(4) == 0 || what == 14; /* (a line's handles drawn or not) */
            gtk_side_wait(w.win, pixels ? 60 : 20);
            g_string_append_c(s, '\n');
            state(&w, s, pixels);
            label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_truncate(s, 0);
        }
        g_string_free(s, TRUE);
        gtk_window_destroy(GTK_WINDOW(w.win));
        gtk_side_wait(NULL, 20);
        g_free(w.dir);
        g_free(w.dir2);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "canvas_item", run);
}
