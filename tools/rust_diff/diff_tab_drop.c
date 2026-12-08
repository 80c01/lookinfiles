/* Differential test of tab_drop (tools/rust_difftest.sh
 * src/widgets/tab_drop.c), on the frame of gtk_side.h (each side in a
 * process and an X server of its own; the pointer and Shift through XTest
 * with xdotool, so the tab drags are GTK's own, X drag and drop between
 * notebooks of one window; with LOOKIN_INTERNAL_TAB_DRAG=1 in the
 * environment, the module's own drag of Windows).
 *
 * Each round: a window of random size, an overlay over a row of two or
 * three notebooks (and at times a notebook outside the overlay); their
 * groups the same or not, pages of random number, leading ones fixed (not
 * detachable) at times, tabs reorderable; each notebook given tab_drop
 * (splits or not), at times an accept function (taking the tab or not by a
 * rule of the names), at times the swap (possible or not by a rule). The
 * drop function moves a tab into the notebook or reorders it, records a
 * split; the done function records the source. Then random steps: a tab
 * pressed and dragged to a point of a notebook (its tab bar, its page, near
 * an edge, outside), with Shift held or not, then dropped, or the drag
 * cancelled with Escape; the pointer resting mid-drag and Shift pressed
 * there; pages added, removed, switched; the functions changed; calls
 * the module refuses. Compared after each step and mid-drag: every
 * notebook's pages, current page, pages' can-target; the highlight (shown,
 * place, size, swap class and label); the window's cursor; the functions'
 * calls; every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "widgets/tab_drop.h"
#include "gtk_side.h"

void c_tab_drop_attach(GtkNotebook* nb, gboolean can_split, TabDropFunc on_drop, TabDragDoneFunc on_done,
                       gpointer data);
void c_tab_drop_set_accept(GtkNotebook* nb, TabAcceptFunc accept);
void c_tab_drop_set_swap(GtkNotebook* nb, TabSwapFunc swap);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

#define MAX_NB 4

typedef struct {
    GtkWidget* win;
    GtkWidget* overlay;
    GtkWidget* nb[MAX_NB];
    gint n_nb;
    gint pages; /* pages made, for their names */
    gint accept_rule, swap_rule;
} World;

static GString* calls;

static const gchar* page_name(GtkWidget* page) {
    return page != NULL ? gtk_widget_get_name(page) : "NULL";
}

static gint nb_index(World* w, GtkNotebook* nb) {
    for (gint i = 0; i < w->n_nb; i++) {
        if (w->nb[i] == GTK_WIDGET(nb)) return i;
    }
    return -1;
}

static GtkWidget* new_page(World* w, GtkNotebook* nb, gint at, gboolean fixed) {
    gchar* name = g_strdup_printf("p%d", w->pages++);
    GtkWidget* page = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_widget_set_name(page, name);
    GtkWidget* label = gtk_label_new(name);
    gtk_widget_set_size_request(label, 30 + gtk_side_pick(40), -1);
    gtk_notebook_insert_page(nb, page, label, at);
    gtk_notebook_set_tab_reorderable(nb, page, !fixed);
    gtk_notebook_set_tab_detachable(nb, page, !fixed);
    g_free(name);
    return page;
}

/* The drop: center moves or reorders (as the editor's notebooks do), a
 * split is only recorded */
static void on_drop(GtkNotebook* target, GtkWidget* child, PaneZone zone, gint index, gpointer data) {
    World* w = data;
    GtkWidget* parent = gtk_widget_get_parent(child);
    GtkNotebook* source = parent != NULL ? GTK_NOTEBOOK(gtk_widget_get_ancestor(parent, GTK_TYPE_NOTEBOOK)) : NULL;
    g_string_append_printf(calls, "drop on %d: %s zone %d index %d from %d; ", nb_index(w, target), page_name(child),
                           zone, index, source != NULL ? nb_index(w, source) : -9);
    if (zone != PANE_ZONE_CENTER || source == NULL) return;
    if (source == target) {
        gtk_notebook_reorder_child(target, child, index);
    } else {
        g_object_ref(child);
        gtk_notebook_detach_tab(source, child);
        GtkWidget* label = gtk_label_new(page_name(child));
        gtk_notebook_insert_page(target, child, label, index);
        gtk_notebook_set_tab_reorderable(target, child, TRUE);
        gtk_notebook_set_tab_detachable(target, child, TRUE);
        g_object_unref(child);
    }
    gtk_notebook_set_current_page(target, gtk_notebook_page_num(target, child));
}

static void on_done(GtkNotebook* source, gpointer data) {
    g_string_append_printf(calls, "done %d; ", nb_index(data, source));
}

/* Accept by a rule of the names (the number of the page and the notebooks) */
static gboolean on_accept(GtkNotebook* target, GtkNotebook* source, GtkWidget* child, gpointer data) {
    World* w = data;
    gint t = nb_index(w, target), s = nb_index(w, source);
    gint n = atoi(page_name(child) + 1);
    gboolean ok = (n + t * 3 + s + w->accept_rule) % 4 != 0;
    g_string_append_printf(calls, "accept %d<-%d %s: %d; ", t, s, page_name(child), ok);
    return ok;
}

static gboolean on_swap(GtkNotebook* target, GtkWidget* child, gboolean do_it, gpointer data) {
    World* w = data;
    gint t = nb_index(w, target);
    gint n = atoi(page_name(child) + 1);
    gboolean ok = (n + t + w->swap_rule) % 3 != 0;
    g_string_append_printf(calls, "swap %d %s %d: %d; ", t, page_name(child), do_it, ok);
    return ok;
}

static GtkWidget* indicator(World* w) {
    return g_object_get_data(G_OBJECT(w->overlay), "tab-drop-indicator");
}

static void light_state(World* w, GString* s) {
    for (gint i = 0; i < w->n_nb; i++) {
        GtkNotebook* nb = GTK_NOTEBOOK(w->nb[i]);
        g_string_append_printf(s, "nb %d: current %d pages", i, gtk_notebook_get_current_page(nb));
        for (gint k = 0; k < gtk_notebook_get_n_pages(nb); k++) {
            GtkWidget* p = gtk_notebook_get_nth_page(nb, k);
            g_string_append_printf(s, " %s%s%s", page_name(p), gtk_widget_get_can_target(p) ? "" : "(untargetable)",
                                   gtk_notebook_get_tab_detachable(nb, p) ? "" : "(fixed)");
        }
        g_string_append_c(s, '\n');
    }
    GtkWidget* ind = indicator(w);
    if (ind == NULL) {
        g_string_append(s, "no highlight\n");
    } else {
        const gdouble* r = g_object_get_data(G_OBJECT(ind), "rect");
        GtkWidget* label = g_object_get_data(G_OBJECT(ind), "swap-label");
        g_string_append_printf(s, "highlight: visible %d rect %.1f,%.1f %.1fx%.1f swap %d label %d\n",
                               gtk_widget_get_visible(ind), r[0], r[1], r[2], r[3],
                               gtk_widget_has_css_class(ind, "swap"), label != NULL && gtk_widget_get_visible(label));
    }
    GdkCursor* cursor = gtk_widget_get_cursor(w->win);
    g_string_append_printf(s, "cursor %s\n", cursor != NULL && gdk_cursor_get_name(cursor) ? gdk_cursor_get_name(cursor)
                                                                                             : "-");
}

static gchar* watch_state(gpointer data) {
    GString* s = g_string_new(NULL);
    light_state(data, s);
    return g_string_free(s, FALSE);
}

static void state(World* w, GString* s) {
    light_state(w, s);
    /* The old C's functions are c_tab_drop_*: one name in the criticals
     * (the log, recorded with the state, normalized in place) */
    g_string_replace(gtk_side_log, "c_tab_drop_", "tab_drop_", 0);
    g_string_append_printf(s, "calls: %s\n", calls->str);
    g_string_truncate(calls, 0);
}

static void record(const gchar* label, GString* s) {
    gtk_side_record(label, s->str);
    g_string_truncate(s, 0);
}

static const gchar* const GROUPS[] = {"g", "g", "g", "h", NULL};

static void build(World* w) {
    g_object_set(gtk_settings_get_default(), "gtk-enable-animations", FALSE, NULL);
    w->win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(w->win), 500 + gtk_side_pick(300), 300 + gtk_side_pick(200));
    GtkWidget* row = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 4);
    GtkWidget* inner = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 4);
    w->overlay = gtk_overlay_new();
    gtk_overlay_set_child(GTK_OVERLAY(w->overlay), inner);
    gtk_widget_set_hexpand(w->overlay, TRUE);
    gtk_box_append(GTK_BOX(row), w->overlay);
    gint in_overlay = 2 + gtk_side_pick(2);
    gboolean outside = gtk_side_pick(3) == 0;
    w->n_nb = in_overlay + outside;
    w->accept_rule = gtk_side_pick(4);
    w->swap_rule = gtk_side_pick(3);
    for (gint i = 0; i < w->n_nb; i++) {
        GtkWidget* nb = gtk_notebook_new();
        gtk_widget_set_hexpand(nb, TRUE);
        gtk_widget_set_vexpand(nb, TRUE);
        const gchar* group = GTK_SIDE_SOME(GROUPS);
        if (group != NULL) gtk_notebook_set_group_name(GTK_NOTEBOOK(nb), group);
        w->nb[i] = nb;
        gint fixed = gtk_side_pick(3) == 0 ? 1 + gtk_side_pick(2) : 0;
        gint n = gtk_side_pick(3) == 0 ? 1 : gtk_side_pick(5);
        for (gint k = 0; k < n; k++) new_page(w, GTK_NOTEBOOK(nb), -1, k < fixed);
        gtk_box_append(GTK_BOX(i < in_overlay ? inner : row), nb);
        if (gtk_side_pick(8) != 0) {
            CALL(tab_drop_attach)(GTK_NOTEBOOK(nb), gtk_side_pick(2), on_drop, gtk_side_pick(4) ? on_done : NULL, w);
            if (gtk_side_pick(3) == 0) CALL(tab_drop_set_accept)(GTK_NOTEBOOK(nb), on_accept);
            if (gtk_side_pick(2)) CALL(tab_drop_set_swap)(GTK_NOTEBOOK(nb), on_swap);
        }
    }
    gtk_window_set_child(GTK_WINDOW(w->win), row);
    gtk_window_present(GTK_WINDOW(w->win));
    gtk_side_wait(w->win, 150);
    const gchar* focus[] = {"windowfocus", "--sync", "%w", NULL};
    gtk_side_xdotool(w->win, focus);
    gtk_side_wait(w->win, 30);
    gtk_side_set_state(watch_state, w);
}

static void destroy(World* w) {
    gtk_side_set_state(NULL, NULL);
    gtk_window_destroy(GTK_WINDOW(w->win));
    gtk_side_wait(NULL, 30);
}

static void xdo(World* w, const gchar* const* args) {
    gtk_side_xdotool(w->win, args);
}

static void pointer_at(World* w, GtkWidget* widget, gdouble x, gdouble y) {
    gint wx = 0, wy = 0;
    if (!gtk_side_window_point(widget, x, y, &wx, &wy)) return;
    gchar* sx = g_strdup_printf("%d", wx);
    gchar* sy = g_strdup_printf("%d", wy);
    const gchar* move[] = {"mousemove", "--window", "%w", sx, sy, NULL};
    xdo(w, move);
    g_free(sx);
    g_free(sy);
}

/* A point of notebook t from fixed ranges: its tab bar, its page, near an
 * edge of the page, anywhere */
static void target_point(World* w, gint t, gint kind, gint a, gint b, gdouble* x, gdouble* y) {
    GtkWidget* nb = w->nb[t];
    gdouble width = gtk_widget_get_width(nb), height = gtk_widget_get_height(nb);
    switch (kind) {
    case 0: *x = a * width / 1000.0; *y = 6 + b % 14; break;              /* the tab bar */
    case 1: *x = width * (0.3 + a * 0.4 / 1000.0); *y = height * (0.35 + b * 0.4 / 1000.0); break; /* the page */
    case 2: *x = a % 2 ? width - 4 - b % 20 : 4 + b % 20; *y = height / 2.0; break; /* left / right edge */
    case 3: *x = width / 2.0; *y = a % 2 ? height - 4 - b % 20 : 40 + b % 20; break; /* top / bottom */
    default: *x = a * width / 1000.0; *y = b * height / 1000.0; break;
    }
}

/* A tab of notebook s pressed, dragged to notebook t (several moves), Shift
 * held or not, then dropped or cancelled */
static void drag_tab(World* w, GString* s, guint round, gint step) {
    gint src = gtk_side_pick(w->n_nb), other = gtk_side_pick(w->n_nb), which = gtk_side_pick(100);
    /* Its own notebook a third of the time */
    gint tgt = gtk_side_pick(3) == 0 ? src : other;
    /* The tab bar and the edges more often than the rest */
    static const gint KINDS[] = {0, 0, 0, 1, 2, 2, 3, 3, 4};
    gint kind = KINDS[gtk_side_pick(G_N_ELEMENTS(KINDS))], a = gtk_side_pick(1000), b = gtk_side_pick(1000);
    gint end = gtk_side_pick(6); /* 0: Escape, 1: Shift held at the drop, else a plain drop */
    gboolean rest = gtk_side_pick(2) == 0;
    GtkNotebook* nb = GTK_NOTEBOOK(w->nb[src]);
    gint n = gtk_notebook_get_n_pages(nb);
    g_string_append_printf(s, "drag from %d (%d) to %d kind %d at %d,%d end %d rest %d\n", src, which, tgt, kind, a,
                           b, end, rest);
    if (n == 0) return;
    GtkWidget* page = gtk_notebook_get_nth_page(nb, which % n);
    GtkWidget* tab = gtk_notebook_get_tab_label(nb, page);
    if (tab == NULL || !gtk_widget_get_mapped(tab)) return;
    g_string_append_printf(s, "tab %s\n", page_name(page));
    pointer_at(w, tab, gtk_widget_get_width(tab) / 2.0, gtk_widget_get_height(tab) / 2.0);
    gtk_side_wait(w->win, 40);
    const gchar* down[] = {"mousedown", "1", NULL};
    xdo(w, down);
    gtk_side_wait(w->win, 40);
    /* Out of the tab bar first (a drag starts), then to the target */
    const gchar* away[] = {"mousemove_relative", "--", "0", "40", NULL};
    xdo(w, away);
    gtk_side_wait(w->win, 60);
    xdo(w, away);
    gtk_side_wait(w->win, 60);
    gdouble x = 0, y = 0;
    target_point(w, tgt, kind, a, b, &x, &y);
    pointer_at(w, w->nb[tgt], x, y);
    gtk_side_wait(w->win, 80);
    const gchar* nudge[] = {"mousemove_relative", "--", "1", "1", NULL};
    xdo(w, nudge);
    gtk_side_wait(w->win, 100);
    if (rest) { /* mid-drag: what shows; Shift pressed there */
        state(w, s);
        gchar* label = g_strdup_printf("round %u step %d mid-drag", round, step);
        record(label, s);
        g_free(label);
        const gchar* shift[] = {"keydown", "shift", NULL};
        xdo(w, shift);
        gtk_side_wait(w->win, 160);
        state(w, s);
        label = g_strdup_printf("round %u step %d shift", round, step);
        record(label, s);
        g_free(label);
        const gchar* unshift[] = {"keyup", "shift", NULL};
        xdo(w, unshift);
        gtk_side_wait(w->win, 160);
    }
    if (end == 0) {
        const gchar* esc[] = {"key", "Escape", NULL};
        xdo(w, esc);
        gtk_side_wait(w->win, 100);
        const gchar* up[] = {"mouseup", "1", NULL};
        xdo(w, up);
    } else {
        if (end == 1) {
            const gchar* shift[] = {"keydown", "shift", NULL};
            xdo(w, shift);
            gtk_side_wait(w->win, 120);
        }
        const gchar* up[] = {"mouseup", "1", NULL};
        xdo(w, up);
        gtk_side_wait(w->win, 100);
        if (end == 1) {
            const gchar* unshift[] = {"keyup", "shift", NULL};
            xdo(w, unshift);
        }
    }
    gtk_side_wait(w->win, 200);
    const gchar* corner[] = {"mousemove", "--window", "%w", "1", "1", NULL};
    xdo(w, corner);
    gtk_side_wait(w->win, 40);
}

static void run(guint rounds) {
    calls = g_string_new(NULL);
    for (guint round = 0; round < rounds; round++) {
        World w = {0};
        build(&w);
        GString* s = g_string_new("build\n");
        state(&w, s);
        gchar* label = g_strdup_printf("round %u build", round);
        record(label, s);
        g_free(label);
        gint steps = 4 + gtk_side_pick(7);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(13);
            gint k = gtk_side_pick(MAX_NB);
            GtkNotebook* nb = GTK_NOTEBOOK(w.nb[k % w.n_nb]);
            g_string_append_printf(s, "step %d: ", what);
            switch (what) {
            case 0: /* a page added */
                g_string_append_printf(s, "page added to %d", k % w.n_nb);
                new_page(&w, nb, -1, FALSE);
                gtk_side_settle(w.win);
                break;
            case 1: { /* a page removed */
                gint n = gtk_notebook_get_n_pages(nb), at = gtk_side_pick(10);
                g_string_append_printf(s, "page %d removed from %d", at, k % w.n_nb);
                if (n > 0) gtk_notebook_remove_page(nb, at % n);
                gtk_side_settle(w.win);
                break;
            }
            case 2: { /* the page shown */
                gint at = gtk_side_pick(10);
                g_string_append_printf(s, "page %d of %d shown", at, k % w.n_nb);
                gint n = gtk_notebook_get_n_pages(nb);
                if (n > 0) gtk_notebook_set_current_page(nb, at % n);
                gtk_side_settle(w.win);
                break;
            }
            case 3: { /* the functions changed */
                gint f = gtk_side_pick(4);
                g_string_append_printf(s, "functions %d of %d", f, k % w.n_nb);
                if (g_object_get_data(G_OBJECT(nb), "tab-drop") == NULL) break;
                if (f == 0) CALL(tab_drop_set_accept)(nb, NULL);
                if (f == 1) CALL(tab_drop_set_accept)(nb, on_accept);
                if (f == 2) CALL(tab_drop_set_swap)(nb, NULL);
                if (f == 3) CALL(tab_drop_set_swap)(nb, on_swap);
                w.accept_rule = gtk_side_pick(4);
                w.swap_rule = gtk_side_pick(3);
                break;
            }
            case 4: { /* calls refused: a criticial each */
                GtkWidget* plain = gtk_notebook_new();
                g_object_ref_sink(plain);
                g_string_append(s, "refused calls");
                CALL(tab_drop_set_accept)(GTK_NOTEBOOK(plain), on_accept);
                CALL(tab_drop_set_swap)(GTK_NOTEBOOK(plain), on_swap);
                CALL(tab_drop_attach)(GTK_NOTEBOOK(plain), TRUE, NULL, on_done, &w);
                g_object_unref(plain);
                break;
            }
            default:
                drag_tab(&w, s, round, i);
                break;
            }
            g_string_append_c(s, '\n');
            state(&w, s);
            label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            record(label, s);
            g_free(label);
        }
        g_string_free(s, TRUE);
        destroy(&w);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "tab_drop", run);
}
