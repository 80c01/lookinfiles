/* The page of the differential tests of the Canvas bars floating over the
 * page (canvas_float, canvas_table_bar, canvas_format_bar), on gtk_side.h:
 * a window holding a GtkOverlay over a scrolled GtkFixed (the page) with a
 * few blocks (boxes of random sizes, some far out), two other floating
 * panels as obstacles (a tool bar at the top left, a properties panel at
 * the right), and the bar under test added as an overlay.
 *
 * The random steps on the page every harness has (bar_page_step()): a
 * block moved (now and then right under the tool bar) or resized, the
 * page scrolled, the window resized, an obstacle shown, hidden or moved, a
 * block removed from the page (or kept alive out of it), a wait
 * of a few frames. bar_page_state(): the bar's widget tree (margins,
 * visibility) and the blocks' boxes. */
#ifndef CANVAS_BAR_SIDE_H
#define CANVAS_BAR_SIDE_H

#include "gtk_side.h"

#include <math.h>

#define BAR_BLOCKS 5

typedef struct {
    GtkWidget* win;
    GtkWidget* overlay;
    GtkWidget* scroll;
    GtkWidget* page;
    GtkWidget* blocks[BAR_BLOCKS]; /* weak: NULL once removed */
    GtkWidget* toolbar;
    GtkWidget* props;
    GtkWidget* bar; /* the bar's widget */
    GPtrArray* kept; /* blocks removed but kept alive */
} BarPage;

static void bar_page_build(BarPage* p, GtkWidget* bar) {
    p->kept = g_ptr_array_new_with_free_func(g_object_unref);
    p->win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(p->win), 300 + gtk_side_pick(600), 250 + gtk_side_pick(450));
    p->overlay = gtk_overlay_new();
    p->scroll = gtk_scrolled_window_new();
    p->page = gtk_fixed_new();
    gtk_widget_set_size_request(p->page, 1500, 1200);
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(p->scroll), p->page);
    gtk_overlay_set_child(GTK_OVERLAY(p->overlay), p->scroll);
    for (gint i = 0; i < BAR_BLOCKS; i++) {
        p->blocks[i] = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        gtk_widget_set_size_request(p->blocks[i], 40 + gtk_side_pick(300), 20 + gtk_side_pick(200));
        gtk_widget_set_focusable(p->blocks[i], TRUE);
        g_object_add_weak_pointer(G_OBJECT(p->blocks[i]), (gpointer*)&p->blocks[i]);
        gtk_fixed_put(GTK_FIXED(p->page), p->blocks[i], gtk_side_pick(i == 0 ? 300 : 1300), gtk_side_pick(i == 0 ? 300 : 1100));
    }
    p->toolbar = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    gtk_widget_set_size_request(p->toolbar, 100 + gtk_side_pick(300), 30 + gtk_side_pick(20));
    gtk_widget_set_halign(p->toolbar, GTK_ALIGN_START);
    gtk_widget_set_valign(p->toolbar, GTK_ALIGN_START);
    gtk_widget_set_margin_start(p->toolbar, gtk_side_pick(40));
    gtk_widget_set_margin_top(p->toolbar, gtk_side_pick(40));
    gtk_overlay_add_overlay(GTK_OVERLAY(p->overlay), p->toolbar);
    p->props = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_widget_set_size_request(p->props, 60 + gtk_side_pick(150), 80 + gtk_side_pick(300));
    gtk_widget_set_halign(p->props, GTK_ALIGN_END);
    gtk_widget_set_valign(p->props, GTK_ALIGN_START);
    gtk_widget_set_margin_top(p->props, gtk_side_pick(80));
    gtk_widget_set_visible(p->props, gtk_side_pick(2));
    gtk_overlay_add_overlay(GTK_OVERLAY(p->overlay), p->props);
    p->bar = bar;
    gtk_overlay_add_overlay(GTK_OVERLAY(p->overlay), bar);
    gtk_window_set_child(GTK_WINDOW(p->win), p->overlay);
    gtk_window_present(GTK_WINDOW(p->win));
    gtk_side_wait(p->win, 100);
}

static GtkWidget* bar_page_block(BarPage* p) {
    return p->blocks[gtk_side_pick(BAR_BLOCKS)];
}

/* One step on the page; FALSE when step is not one of them (0..9) */
static gboolean bar_page_step(BarPage* p, gint step, GString* s) {
    switch (step) {
    case 0: { /* a block moved */
        gint k = gtk_side_pick(BAR_BLOCKS);
        gint x = gtk_side_pick(1300), y = gtk_side_pick(1100);
        if (gtk_side_pick(3) == 0) {
            /* Right under the tool bar, in view: no room above the block
             * left of the properties panel */
            GtkAdjustment* h = gtk_scrolled_window_get_hadjustment(GTK_SCROLLED_WINDOW(p->scroll));
            GtkAdjustment* v = gtk_scrolled_window_get_vadjustment(GTK_SCROLLED_WINDOW(p->scroll));
            x = (gint)gtk_adjustment_get_value(h) + gtk_widget_get_margin_start(p->toolbar) + gtk_side_pick(200);
            y = (gint)gtk_adjustment_get_value(v) + gtk_widget_get_margin_top(p->toolbar) +
                gtk_widget_get_height(p->toolbar) + gtk_side_pick(30);
        }
        g_string_append_printf(s, "move block %d to %d,%d", k, x, y);
        if (p->blocks[k] != NULL) gtk_fixed_move(GTK_FIXED(p->page), p->blocks[k], x, y);
        return TRUE;
    }
    case 1: { /* resized */
        gint k = gtk_side_pick(BAR_BLOCKS);
        gint w = 10 + gtk_side_pick(400), h = 10 + gtk_side_pick(300);
        g_string_append_printf(s, "size block %d %dx%d", k, w, h);
        if (p->blocks[k] != NULL) gtk_widget_set_size_request(p->blocks[k], w, h);
        return TRUE;
    }
    case 2: { /* scrolled */
        gdouble fx = g_rand_double(gtk_side_rnd), fy = g_rand_double(gtk_side_rnd);
        g_string_append_printf(s, "scroll %.2f,%.2f", fx, fy);
        GtkAdjustment* h = gtk_scrolled_window_get_hadjustment(GTK_SCROLLED_WINDOW(p->scroll));
        GtkAdjustment* v = gtk_scrolled_window_get_vadjustment(GTK_SCROLLED_WINDOW(p->scroll));
        gtk_adjustment_set_value(h, floor(fx * gtk_adjustment_get_upper(h)));
        gtk_adjustment_set_value(v, floor(fy * gtk_adjustment_get_upper(v)));
        return TRUE;
    }
    case 3: { /* the window resized */
        gint w = 250 + gtk_side_pick(650), h = 200 + gtk_side_pick(500);
        g_string_append_printf(s, "window %dx%d", w, h);
        gtk_window_set_default_size(GTK_WINDOW(p->win), w, h);
        return TRUE;
    }
    case 4: { /* an obstacle shown or hidden */
        GtkWidget* o = gtk_side_pick(2) ? p->toolbar : p->props;
        gboolean on = gtk_side_pick(2);
        g_string_append_printf(s, "%s visible %d", o == p->toolbar ? "toolbar" : "props", on);
        gtk_widget_set_visible(o, on);
        return TRUE;
    }
    case 5: { /* an obstacle moved or resized */
        GtkWidget* o = gtk_side_pick(2) ? p->toolbar : p->props;
        gint m = gtk_side_pick(120), w = 40 + gtk_side_pick(gtk_side_pick(2) ? 400 : 800), h = 20 + gtk_side_pick(300);
        g_string_append_printf(s, "%s margin %d size %dx%d", o == p->toolbar ? "toolbar" : "props", m, w, h);
        gtk_widget_set_margin_top(o, m);
        gtk_widget_set_size_request(o, w, h);
        return TRUE;
    }
    case 6: { /* a block removed */
        gint k = gtk_side_pick(BAR_BLOCKS);
        gboolean keep = gtk_side_pick(2);
        g_string_append_printf(s, "remove block %d%s", k, keep ? " (kept alive)" : "");
        if (p->blocks[k] != NULL && gtk_widget_get_parent(p->blocks[k]) != NULL) {
            /* Kept: out of the window but still there (as a block being
             * moved to another page) */
            if (keep) g_ptr_array_add(p->kept, g_object_ref(p->blocks[k]));
            gtk_fixed_remove(GTK_FIXED(p->page), p->blocks[k]);
        }
        return TRUE;
    }
    case 7: /* a few frames */
        g_string_append(s, "wait");
        gtk_side_wait(p->win, 80);
        return TRUE;
    default:
        return FALSE;
    }
}

static void bar_page_state(BarPage* p, GString* s) {
    gchar* dump = widget_dump(p->bar);
    g_string_append(s, dump);
    g_free(dump);
    for (gint i = 0; i < BAR_BLOCKS; i++) {
        graphene_rect_t r;
        if (p->blocks[i] != NULL && gtk_widget_compute_bounds(p->blocks[i], p->overlay, &r)) {
            g_string_append_printf(s, "block %d at %.0f,%.0f %.0fx%.0f\n", i, r.origin.x, r.origin.y, r.size.width,
                                   r.size.height);
        } else {
            g_string_append_printf(s, "block %d %s\n", i, p->blocks[i] != NULL ? "unplaced" : "gone");
        }
    }
    g_string_append_printf(s, "overlay %dx%d\n", gtk_widget_get_width(p->overlay), gtk_widget_get_height(p->overlay));
}

static void bar_page_destroy(BarPage* p) {
    for (gint i = 0; i < BAR_BLOCKS; i++) {
        if (p->blocks[i] != NULL) g_object_remove_weak_pointer(G_OBJECT(p->blocks[i]), (gpointer*)&p->blocks[i]);
    }
    gtk_window_destroy(GTK_WINDOW(p->win));
    gtk_side_wait(NULL, 30);
    g_ptr_array_unref(p->kept);
}

#endif /* CANVAS_BAR_SIDE_H */
