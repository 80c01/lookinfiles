/* Differential test of canvas_menu (tools/rust_difftest.sh
 * src/canvas/canvas_menu.c, EXTRA_LDFLAGS of CANVAS_PAGE_SIDE_WRAPS and
 * -Wl,--wrap=gtk_gesture_set_state), on the frame of gtk_side.h and
 * canvas_page_side.h (the pointer through XTest with xdotool).
 *
 * Each round: a note of random blocks opened in a Canvas tab; the right
 * click gesture canvas_view_open() put on the surface (the Rust one) taken
 * off and the side's canvas_menu_attach() called. Random steps: the
 * clipboard set (blocks copied from the page, a picture, text, nothing),
 * the view zoomed or not, the page with no note or closed now and then;
 * then a right click at a random place of the page (on a block or not), and
 * the menu's Paste clicked (the page closed then open again before the
 * clipboard is read, now and then), Escape, a click elsewhere, or nothing.
 * Compared after each step: the states the menu set on the press (claimed
 * or not), where the surface shows on the page root, the popovers on the
 * page root (pointing at, position, children with their labels and
 * sensitivity, visible; GTK's tooltip window left out), the page (its
 * blocks, selection, focus, flags; a save put off done first), every
 * message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "canvas/canvas_clip.h"
#include "canvas/canvas_menu.h"
#include "canvas/canvas_viewport.h"
#include "canvas_page_side.h"

void c_canvas_menu_attach(CanvasPage* p);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

/* w and its children, without the tooltip window GTK keeps in a native
 * (hidden; its text the last hovered tooltip, which depends on timing) */
static void dump_tree(GString* s, GtkWidget* w, gint depth) {
    if (g_strcmp0(G_OBJECT_TYPE_NAME(w), "GtkTooltipWindow") == 0) return;
    gchar* one = widget_dump_one(w);
    g_string_append_printf(s, "%*s%s", depth * 2, "", one);
    g_free(one);
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        dump_tree(s, c, depth + 1);
    }
}

/* The states the menu's gesture set (GTK's gtk_gesture_set_state()
 * wrapped, on both sides) */
static GObject* menu_click;
static GString* claims;

gboolean __real_gtk_gesture_set_state(GtkGesture* g, GtkEventSequenceState state);

gboolean __wrap_gtk_gesture_set_state(GtkGesture* g, GtkEventSequenceState state) {
    if (claims != NULL && (GObject*)g == menu_click) g_string_append_printf(claims, " %d", state);
    return __real_gtk_gesture_set_state(g, state);
}

static void popovers_state(PageSide* w, GString* s) {
    gint n = 0;
    for (GtkWidget* c = gtk_widget_get_first_child(w->page->root); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (!GTK_IS_POPOVER(c)) continue;
        n++;
        GdkRectangle r = {0};
        gtk_popover_get_pointing_to(GTK_POPOVER(c), &r);
        g_string_append_printf(s, "popover at %d,%d %dx%d pos %d arrow %d halign %d visible %d\n", r.x, r.y, r.width,
                               r.height, gtk_popover_get_position(GTK_POPOVER(c)),
                               gtk_popover_get_has_arrow(GTK_POPOVER(c)), gtk_widget_get_halign(c),
                               gtk_widget_get_visible(c));
        dump_tree(s, c, 0);
    }
    g_string_append_printf(s, "%d popovers\n", n);
}

static GtkWidget* shown_popover(PageSide* w) {
    for (GtkWidget* c = gtk_widget_get_first_child(w->page->root); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (GTK_IS_POPOVER(c) && gtk_widget_get_visible(c)) return c;
    }
    return NULL;
}

static GtkWidget* first_button(GtkWidget* w) {
    if (GTK_IS_BUTTON(w)) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* b = first_button(c);
        if (b != NULL) return b;
    }
    return NULL;
}

static void set_clipboard(PageSide* w, GString* s) {
    GdkClipboard* clip = gtk_widget_get_clipboard(w->win);
    gint k = gtk_side_pick(5);
    g_string_append_printf(s, "clipboard %d", k);
    if (k == 0) {
        canvas_page_select_all(w->page);
        g_string_append_printf(s, " copy %d", canvas_clip_copy(w->page, FALSE));
        canvas_page_selection_clear(w->page);
    } else if (k == 1) {
        GdkPixbuf* pb = gdk_pixbuf_new(GDK_COLORSPACE_RGB, FALSE, 8, 5 + gtk_side_pick(20), 5 + gtk_side_pick(20));
        gdk_pixbuf_fill(pb, 0x336699ff);
        GdkTexture* t = gdk_texture_new_for_pixbuf(pb);
        gdk_clipboard_set_texture(clip, t);
        g_object_unref(t);
        g_object_unref(pb);
    } else if (k == 2) {
        gdk_clipboard_set_text(clip, gtk_side_pick(3) == 0 ? "" : "menu text");
    } else {
        gdk_clipboard_set_content(clip, NULL);
    }
}

static void run(guint rounds) {
    GString* s = g_string_new(NULL);
    for (guint round = 0; round < rounds; round++) {
        PageSide w;
        page_side_open(&w, round, gtk_side_pick(6));
        if (w.page == NULL) {
            page_side_record("open", "no page");
            page_side_close(&w);
            continue;
        }
        /* The menu's gesture, the last one canvas_view put on the surface */
        guint n = page_side_n_controllers(w.page->surface);
        page_side_remove_controllers(w.page->surface, n - 1, 1);
        CALL(canvas_menu_attach)(w.page);
        GListModel* ctls = gtk_widget_observe_controllers(w.page->surface);
        menu_click = g_list_model_get_item(ctls, 0); /* the last added */
        g_object_unref(menu_click);
        g_object_unref(ctls);
        gtk_side_wait(w.win, 30);
        g_string_append(s, "controllers");
        page_side_controllers(w.page->surface, s);
        page_side_record("attached", s->str);
        g_string_truncate(s, 0);
        gint steps = 3 + gtk_side_pick(6);
        for (gint i = 0; i < steps; i++) {
            CanvasPage* p = w.page;
            set_clipboard(&w, s);
            if (gtk_side_pick(4) == 0) {
                gint z = gtk_side_pick(5) - 2;
                canvas_viewport_zoom_step(p->viewport, z);
                g_string_append_printf(s, " zoom %d", z);
            }
            gchar* saved_dir = NULL;
            gint odd = gtk_side_pick(12);
            if (odd == 0) {
                saved_dir = p->dir;
                p->dir = NULL;
                g_string_append(s, " (no note)");
            } else if (odd == 1) {
                p->closed = TRUE;
                g_string_append(s, " (closed)");
            }
            /* Long enough for the viewport's reveal at the next frame */
            gtk_side_wait(w.win, 120);
            gint aw = gtk_widget_get_width(p->surface), ah = gtk_widget_get_height(p->surface);
            gdouble x = 2 + gtk_side_pick(MAX(aw - 4, 1)), y = 2 + gtk_side_pick(MAX(ah - 4, 1));
            /* Seen on the page root: inside its shown part */
            graphene_point_t at = GRAPHENE_POINT_INIT((float)x, (float)y), on_root;
            if (gtk_widget_compute_point(p->surface, p->root, &at, &on_root)) {
                gint rw = gtk_widget_get_width(p->root), rh = gtk_widget_get_height(p->root);
                if (on_root.x > rw - 4 || on_root.y > rh - 40) {
                    on_root.x = MIN(on_root.x, rw - 4);
                    on_root.y = MIN(on_root.y, rh - 40);
                    gtk_widget_compute_point(p->root, p->surface, &on_root, &at);
                    x = at.x;
                    y = at.y;
                }
            }
            graphene_point_t origin = GRAPHENE_POINT_INIT(0, 0), seen;
            if (!gtk_widget_compute_point(p->surface, p->root, &origin, &seen)) seen = origin;
            g_string_append_printf(s, " surface at %.0f,%.0f right click at %.0f,%.0f", seen.x, seen.y, x, y);
            claims = g_string_new(NULL);
            page_side_pointer(p->surface, w.win, x, y, "click", "3");
            gtk_side_wait(w.win, 60);
            g_string_append_printf(s, " press set to%s", claims->str);
            g_string_free(claims, TRUE);
            claims = NULL;
            if (odd == 1) p->closed = FALSE;
            if (saved_dir != NULL) p->dir = saved_dir;
            g_string_append_c(s, '\n');
            popovers_state(&w, s);
            GtkWidget* pop = shown_popover(&w);
            gint then = gtk_side_pick(5);
            if (pop != NULL && then <= 1) {
                GtkWidget* b = first_button(pop);
                if (then == 1 && gtk_side_pick(3) == 0) {
                    p->closed = TRUE;
                    g_string_append(s, "(closed) ");
                }
                g_string_append(s, "paste clicked\n");
                if (b != NULL) g_signal_emit_by_name(b, "clicked");
                /* Open again before the clipboard is read */
                p->closed = FALSE;
                gtk_side_wait(w.win, 150);
            } else if (pop != NULL && then == 2) {
                g_string_append(s, "escape\n");
                page_side_key(w.win, "Escape");
                gtk_side_wait(w.win, 60);
            } else if (pop != NULL && then == 3) {
                g_string_append(s, "popdown\n");
                gtk_popover_popdown(GTK_POPOVER(pop));
                gtk_side_wait(w.win, 60);
            }
            popovers_state(&w, s);
            /* The save the page put off (C on both sides) done now, not
             * when its timer happens to fire */
            if (p->save_source != 0) canvas_page_save_now(p);
            page_side_state(&w, s);
            gchar* label = g_strdup_printf("round %u step %d", round, i);
            page_side_record(label, s->str);
            g_free(label);
            g_string_truncate(s, 0);
            /* No menu left open for the next step */
            pop = shown_popover(&w);
            if (pop != NULL) {
                gtk_popover_popdown(GTK_POPOVER(pop));
                gtk_side_wait(w.win, 40);
            }
            g_string_truncate(page_side_log, 0);
        }
        page_side_close(&w);
    }
    g_string_free(s, TRUE);
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "canvas_menu", run);
}
