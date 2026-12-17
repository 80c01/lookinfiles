/* Differential test of split_menu (tools/rust_difftest.sh
 * src/widgets/split_menu.c), on the frame of gtk_side.h (each side in a
 * process and an X server of its own; the pointer through XTest with
 * xdotool).
 *
 * Each round: a window of random size holding an overlay over three nested
 * paneds (horizontal, vertical, horizontal; random shrink and resize flags,
 * sides of random minimum sizes), and a fourth paned outside the overlay
 * never attached. A menu with hooks given or not (NULL each at times): the
 * sides a paned may collapse (-1: no bar), its shares (even or side), a
 * default width, a fitted width; the apply hook records its call and moves
 * the handle, or not. The overlay given (at times twice, or never), the
 * paneds attached (one at times twice). Then random steps: the pointer on a
 * handle, along it; on a button of the bar, clicked or not; away; a click
 * or a drag on a handle; the hide timer let run; a handle moved by
 * program (collapsed at times); reset (a paned, an unattached one, a box,
 * NULL); hide; a side hidden or shown, replaced; the hooks' answers
 * changed; calls with NULL. Compared after each step: every paned's
 * position and range, its handle's "collapsed" class and tooltip, the share
 * kept before a collapse and the press kept; the bar: shown, margins,
 * orientation, every button shown, sensitive, its tooltip, and what the
 * bar draws (its pixels); the hooks' calls; every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "widgets/split_menu.h"
#include "gtk_side.h"

SplitMenu* c_split_menu_new(const SplitMenuHooks* hooks);
void c_split_menu_set_overlay(SplitMenu* menu, GtkOverlay* overlay);
void c_split_menu_attach(SplitMenu* menu, GtkWidget* paned);
void c_split_menu_hide(SplitMenu* menu);
void c_split_menu_reset(SplitMenu* menu, GtkWidget* paned);
void c_split_menu_free(SplitMenu* menu);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

#define N_PANED 4 /* the last one outside the overlay, never attached */

/* What a paned's hooks answer */
typedef struct {
    gint sides;   /* SplitSide flags, -1: no bar */
    gint shares;  /* SplitShares */
    gint def;     /* default width, <= 0: none */
    gint fit;     /* fitted position, -1: none */
    gboolean apply_moves;
} Cfg;

typedef struct {
    GtkWidget* win;
    GtkWidget* overlay;
    GtkWidget* paned[N_PANED];
    Cfg cfg[N_PANED];
    SplitMenu* menu;
} World;

static GString* calls;
static gchar* last_call;

/* A hook's call, recorded once when it repeats (each motion on a handle
 * asks again: how many motions came is a matter of time) */
static void add_call(const gchar* format, ...) G_GNUC_PRINTF(1, 2);
static void add_call(const gchar* format, ...) {
    va_list ap;
    va_start(ap, format);
    gchar* call = g_strdup_vprintf(format, ap);
    va_end(ap);
    if (g_strcmp0(call, last_call) != 0) g_string_append(calls, call);
    g_free(last_call);
    last_call = call;
}

static gint paned_index(World* w, GtkWidget* paned) {
    for (gint i = 0; i < N_PANED; i++) {
        if (w->paned[i] == paned) return i;
    }
    return -1;
}

static gint hook_sides(GtkWidget* paned, gpointer data) {
    World* w = data;
    gint i = paned_index(w, paned);
    add_call("sides %d; ", i);
    return i >= 0 ? w->cfg[i].sides : -1;
}

static void hook_apply(GtkWidget* paned, gint pos, gpointer data) {
    World* w = data;
    gint i = paned_index(w, paned);
    add_call("apply %d %d; ", i, pos);
    if (i >= 0 && w->cfg[i].apply_moves) gtk_paned_set_position(GTK_PANED(paned), pos);
}

static SplitShares hook_shares(GtkWidget* paned, gpointer data) {
    World* w = data;
    gint i = paned_index(w, paned);
    add_call("shares %d; ", i);
    return i >= 0 ? (SplitShares)w->cfg[i].shares : SPLIT_SHARES_EVEN;
}

static gint hook_default(GtkWidget* paned, gpointer data) {
    World* w = data;
    gint i = paned_index(w, paned);
    add_call("default %d; ", i);
    return i >= 0 ? w->cfg[i].def : -1;
}

static gint hook_fit(GtkWidget* paned, gpointer data) {
    World* w = data;
    gint i = paned_index(w, paned);
    add_call("fit %d; ", i);
    return i >= 0 ? w->cfg[i].fit : -1;
}

static void random_cfg(Cfg* c) {
    static const gint SIDES[] = {-1, 0, SPLIT_SIDE_START, SPLIT_SIDE_END, SPLIT_SIDE_START | SPLIT_SIDE_END,
                                 SPLIT_SIDE_START | SPLIT_SIDE_END};
    c->sides = SIDES[gtk_side_pick(G_N_ELEMENTS(SIDES))];
    c->shares = gtk_side_pick(2) ? SPLIT_SHARES_EVEN : SPLIT_SHARES_SIDE;
    c->def = gtk_side_pick(2) ? -1 : (gint)gtk_side_pick(500) - 20;
    c->fit = gtk_side_pick(2) ? -1 : (gint)gtk_side_pick(600);
    c->apply_moves = gtk_side_pick(5) != 0;
}

static GtkWidget* side_box(void) {
    GtkWidget* b = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gint min = gtk_side_pick(3) == 0 ? 0 : (gint)gtk_side_pick(150);
    gtk_widget_set_size_request(b, min, min);
    return b;
}

static GtkWidget* new_paned(GtkOrientation o) {
    GtkWidget* p = gtk_paned_new(o);
    gtk_paned_set_shrink_start_child(GTK_PANED(p), gtk_side_pick(3) != 0);
    gtk_paned_set_shrink_end_child(GTK_PANED(p), gtk_side_pick(3) != 0);
    gtk_paned_set_resize_start_child(GTK_PANED(p), gtk_side_pick(2));
    gtk_paned_set_resize_end_child(GTK_PANED(p), gtk_side_pick(2));
    return p;
}

static GtkWidget* handle_of(GtkWidget* paned) {
    for (GtkWidget* c = gtk_widget_get_first_child(paned); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (g_strcmp0(gtk_widget_get_css_name(c), "separator") == 0) return c;
    }
    return NULL;
}

/* The bar: the overlay's child named split-menu */
static GtkWidget* bar_of(World* w) {
    for (GtkWidget* c = gtk_widget_get_first_child(w->overlay); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (g_strcmp0(gtk_widget_get_name(c), "split-menu") == 0) return c;
    }
    return NULL;
}

static void light_state(World* w, GString* s) {
    for (gint i = 0; i < N_PANED; i++) {
        GtkWidget* p = w->paned[i];
        gint min = 0, max = 0;
        g_object_get(p, "min-position", &min, "max-position", &max, NULL);
        GtkWidget* h = handle_of(p);
        gdouble* before = g_object_get_data(G_OBJECT(p), "lookin-split-before");
        g_string_append_printf(s, "paned %d: pos %d [%d,%d] collapsed %d tip %s before %.5f press %d\n", i,
                               gtk_paned_get_position(GTK_PANED(p)), min, max,
                               h != NULL && gtk_widget_has_css_class(h, "collapsed"),
                               h != NULL && gtk_widget_get_tooltip_text(h) ? gtk_widget_get_tooltip_text(h) : "-",
                               before != NULL ? *before : -9.0,
                               GPOINTER_TO_INT(g_object_get_data(G_OBJECT(p), "lookin-split-press")));
    }
    GtkWidget* bar = bar_of(w);
    if (bar == NULL) {
        g_string_append(s, "no bar\n");
        return;
    }
    /* Hidden, its place and buttons are those of its last showing: when
     * that was (mid-drag or not) is a matter of time */
    if (!gtk_widget_get_visible(bar)) {
        g_string_append(s, "bar: hidden\n");
        return;
    }
    g_string_append_printf(s, "bar: visible %d margins %d,%d orientation %d\n", gtk_widget_get_visible(bar),
                           gtk_widget_get_margin_start(bar), gtk_widget_get_margin_top(bar),
                           gtk_orientable_get_orientation(GTK_ORIENTABLE(bar)));
    gint k = 0;
    for (GtkWidget* b = gtk_widget_get_first_child(bar); b != NULL; b = gtk_widget_get_next_sibling(b), k++) {
        const gchar* tip = gtk_widget_get_tooltip_text(b);
        g_string_append_printf(s, " button %d: visible %d sensitive %d tip %s\n", k, gtk_widget_get_visible(b),
                               gtk_widget_get_sensitive(b), tip != NULL ? tip : "-");
    }
}

static gchar* watch_state(gpointer data) {
    GString* s = g_string_new(NULL);
    light_state(data, s);
    return g_string_free(s, FALSE);
}

static void state(World* w, GString* s) {
    light_state(w, s);
    GtkWidget* bar = bar_of(w);
    if (bar != NULL && gtk_widget_get_visible(bar)) {
        gchar* render = widget_dump_render(bar);
        g_string_append_printf(s, "%s\n", render);
        g_free(render);
    }
    g_string_append_printf(s, "calls: %s\n%s", calls->str, gtk_side_logged());
    g_string_truncate(calls, 0);
    g_clear_pointer(&last_call, g_free);
}

static void build(World* w) {
    /* No hover transition: a render caught in one is a timing */
    g_object_set(gtk_settings_get_default(), "gtk-enable-animations", FALSE, NULL);
    w->win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(w->win), 300 + gtk_side_pick(500), 250 + gtk_side_pick(400));
    GtkWidget* outer = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    w->overlay = gtk_overlay_new();
    gtk_widget_set_hexpand(w->overlay, TRUE);
    gtk_widget_set_vexpand(w->overlay, TRUE);
    w->paned[0] = new_paned(GTK_ORIENTATION_HORIZONTAL);
    w->paned[1] = new_paned(GTK_ORIENTATION_VERTICAL);
    w->paned[2] = new_paned(GTK_ORIENTATION_HORIZONTAL);
    w->paned[3] = new_paned(gtk_side_pick(2) ? GTK_ORIENTATION_HORIZONTAL : GTK_ORIENTATION_VERTICAL);
    gtk_paned_set_start_child(GTK_PANED(w->paned[0]), side_box());
    gtk_paned_set_end_child(GTK_PANED(w->paned[0]), w->paned[1]);
    gtk_paned_set_start_child(GTK_PANED(w->paned[1]), side_box());
    gtk_paned_set_end_child(GTK_PANED(w->paned[1]), w->paned[2]);
    gtk_paned_set_start_child(GTK_PANED(w->paned[2]), side_box());
    gtk_paned_set_end_child(GTK_PANED(w->paned[2]), side_box());
    gtk_paned_set_start_child(GTK_PANED(w->paned[3]), side_box());
    gtk_paned_set_end_child(GTK_PANED(w->paned[3]), side_box());
    gtk_widget_set_size_request(w->paned[3], 60, 60);
    gtk_overlay_set_child(GTK_OVERLAY(w->overlay), w->paned[0]);
    gtk_box_append(GTK_BOX(outer), w->overlay);
    gtk_box_append(GTK_BOX(outer), w->paned[3]);
    gtk_window_set_child(GTK_WINDOW(w->win), outer);
    for (gint i = 0; i < N_PANED; i++) random_cfg(&w->cfg[i]);

    SplitMenuHooks hooks = {
        .sides = gtk_side_pick(8) ? hook_sides : NULL,
        .apply = gtk_side_pick(6) ? hook_apply : NULL,
        .shares = gtk_side_pick(4) ? hook_shares : NULL,
        .default_pos = gtk_side_pick(3) ? hook_default : NULL,
        .fit = gtk_side_pick(3) ? hook_fit : NULL,
        .data = w,
    };
    w->menu = CALL(split_menu_new)(gtk_side_pick(12) ? &hooks : NULL);
    if (gtk_side_pick(10)) CALL(split_menu_set_overlay)(w->menu, GTK_OVERLAY(w->overlay));
    if (gtk_side_pick(5) == 0) CALL(split_menu_set_overlay)(w->menu, GTK_OVERLAY(w->overlay));
    for (gint i = 0; i < N_PANED - 1; i++) CALL(split_menu_attach)(w->menu, w->paned[i]);
    if (gtk_side_pick(6) == 0) CALL(split_menu_attach)(w->menu, w->paned[gtk_side_pick(N_PANED - 1)]);
    gtk_window_present(GTK_WINDOW(w->win));
    gtk_side_wait(w->win, 150);
    gtk_side_set_state(watch_state, w);
}

static void destroy(World* w) {
    gtk_side_set_state(NULL, NULL);
    gtk_window_destroy(GTK_WINDOW(w->win));
    gtk_side_wait(NULL, 30);
    CALL(split_menu_free)(w->menu);
}

/* Pointer to the point (x, y) of widget; FALSE when it has none */
static gboolean pointer_to(World* w, GtkWidget* widget, gdouble x, gdouble y) {
    gint wx, wy;
    if (widget == NULL || !gtk_widget_get_mapped(widget) || !gtk_side_window_point(widget, x, y, &wx, &wy)) {
        return FALSE;
    }
    wx = CLAMP(wx, 0, gtk_widget_get_width(w->win) - 1);
    wy = CLAMP(wy, 0, gtk_widget_get_height(w->win) - 1);
    gchar* sx = g_strdup_printf("%d", wx);
    gchar* sy = g_strdup_printf("%d", wy);
    const gchar* move[] = {"mousemove", "--window", "%w", sx, sy, NULL};
    gtk_side_xdotool(w->win, move);
    g_free(sx);
    g_free(sy);
    /* The motion handled before anything else (a press after it, under a
     * heavy load, came with the motion still pending): the fixed wait,
     * then until the state is still */
    gtk_side_settle(w->win);
    return TRUE;
}

/* A point along the handle of paned i (a fixed range drawn, then scaled) */
static gboolean to_handle(World* w, gint i, GString* s) {
    GtkWidget* h = handle_of(w->paned[i]);
    gint along = gtk_side_pick(1000), across = gtk_side_pick(1000);
    g_string_append_printf(s, "pointer on handle %d at %d/%d ", i, along, across);
    if (h == NULL) return FALSE;
    gdouble hw = gtk_widget_get_width(h), hh = gtk_widget_get_height(h);
    gboolean vertical = gtk_orientable_get_orientation(GTK_ORIENTABLE(w->paned[i])) == GTK_ORIENTATION_VERTICAL;
    gdouble x = vertical ? along * hw / 1000.0 : across * hw / 1000.0;
    gdouble y = vertical ? across * hh / 1000.0 : along * hh / 1000.0;
    return pointer_to(w, h, MIN(x, MAX(hw - 1, 0)), MIN(y, MAX(hh - 1, 0)));
}

static void away(World* w) {
    const gchar* move[] = {"mousemove", "--window", "%w", "0", "0", NULL};
    gtk_side_xdotool(w->win, move);
}

static void click(void) {
    const gchar* args[] = {"click", "1", NULL};
    gtk_side_xdotool(NULL, args);
}

/* The k-th button of the bar shown, from a fixed range */
static GtkWidget* some_button(World* w, GString* s) {
    gint k = gtk_side_pick(7);
    GtkWidget* bar = bar_of(w);
    g_string_append_printf(s, "button %d ", k);
    if (bar == NULL || !gtk_widget_get_visible(bar)) return NULL;
    GtkWidget* b = gtk_widget_get_first_child(bar);
    for (gint i = 0; i < k && b != NULL; i++) b = gtk_widget_get_next_sibling(b);
    return b;
}

static GtkWidget* some_paned_or_not(World* w, GString* s) {
    gint k = gtk_side_pick(8);
    g_string_append_printf(s, "target %d ", k);
    if (k < N_PANED) return w->paned[k];
    if (k == N_PANED) return NULL;
    if (k == N_PANED + 1) return w->overlay;
    return w->paned[gtk_side_pick(N_PANED - 1)];
}

static void run(guint rounds) {
    calls = g_string_new(NULL);
    for (guint round = 0; round < rounds; round++) {
        World w = {0};
        build(&w);
        {
            GString* s = g_string_new("build\n");
            state(&w, s);
            gchar* label = g_strdup_printf("round %u build", round);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_free(s, TRUE);
        }
        gint steps = 4 + gtk_side_pick(10);
        for (gint i = 0; i < steps; i++) {
            GString* s = g_string_new(NULL);
            gint what = gtk_side_pick(25);
            gint p = gtk_side_pick(N_PANED - 1);
            g_string_append_printf(s, "step %d: ", what);
            switch (what) {
            case 0:
            case 1:
            case 2:
            case 3: /* the pointer on a handle, then at times along it */
                if (to_handle(&w, p, s)) {
                    gtk_side_settle(w.win);
                    if (gtk_side_pick(3) == 0 && to_handle(&w, p, s)) gtk_side_settle(w.win);
                }
                break;
            case 4:
            case 5:
            case 6: { /* on a button of the bar, clicked or not */
                gboolean press = gtk_side_pick(4) != 0;
                gboolean hover = gtk_side_pick(4) != 0;
                /* The bar brought first, at times */
                if (hover && to_handle(&w, p, s)) gtk_side_settle(w.win);
                GtkWidget* b = some_button(&w, s);
                if (b != NULL && gtk_widget_get_visible(b) &&
                    pointer_to(&w, b, gtk_widget_get_width(b) / 2.0, gtk_widget_get_height(b) / 2.0)) {
                    gtk_side_settle(w.win);
                    if (press) {
                        g_string_append(s, "clicked ");
                        click();
                        gtk_side_settle(w.win);
                    }
                }
                break;
            }
            case 7: /* away */
                g_string_append(s, "away");
                away(&w);
                gtk_side_settle(w.win);
                break;
            case 8: /* the hide timer, run or not quite */
            {
                gint ms = gtk_side_pick(2) ? 1150 : 300;
                g_string_append_printf(s, "wait %d", ms);
                gtk_side_wait(w.win, ms);
                break;
            }
            case 9: { /* a handle moved by program, collapsed at times */
                gint k = gtk_side_pick(4), at = gtk_side_pick(1000);
                gint max = 0;
                g_object_get(w.paned[p], "max-position", &max, NULL);
                gint pos = k == 0 ? 0 : k == 1 ? max : at * max / 1000;
                g_string_append_printf(s, "paned %d to %d/%d", p, k, at);
                gtk_paned_set_position(GTK_PANED(w.paned[p]), pos);
                gtk_side_settle(w.win);
                break;
            }
            case 10: /* a click on a handle (a collapsed one expands) */
                if (to_handle(&w, p, s)) {
                    gtk_side_settle(w.win);
                    g_string_append(s, "click ");
                    click();
                    gtk_side_settle(w.win);
                }
                break;
            case 11:
            case 22:
            case 23: { /* a drag of a handle */
                /* By a few pixels at times: still collapsed, but moved */
                gint by = gtk_side_pick(3) == 0 ? (gint)gtk_side_pick(5) - 2 : (gint)gtk_side_pick(81) - 40;
                gboolean back = gtk_side_pick(3) == 0;
                if (to_handle(&w, p, s)) {
                    gtk_side_settle(w.win);
                    g_string_append_printf(s, "drag by %d back %d ", by, back);
                    const gchar* down[] = {"mousedown", "1", NULL};
                    gtk_side_xdotool(NULL, down);
                    gtk_side_settle(w.win);
                    gchar* d = g_strdup_printf("%d", by);
                    gboolean vertical =
                        gtk_orientable_get_orientation(GTK_ORIENTABLE(w.paned[p])) == GTK_ORIENTATION_VERTICAL;
                    const gchar* move[] = {"mousemove_relative", "--", vertical ? "0" : d, vertical ? d : "0", NULL};
                    gtk_side_xdotool(NULL, move);
                    gtk_side_settle(w.win);
                    /* And back at times (the handle stopped at its limit: the
                     * pointer comes back onto it, the button held) */
                    if (back) {
                        gchar* nd = g_strdup_printf("%d", -by);
                        const gchar* again[] = {"mousemove_relative", "--", vertical ? "0" : nd, vertical ? nd : "0",
                                                NULL};
                        gtk_side_xdotool(NULL, again);
                        gtk_side_settle(w.win);
                        g_free(nd);
                    }
                    const gchar* up[] = {"mouseup", "1", NULL};
                    gtk_side_xdotool(NULL, up);
                    gtk_side_settle(w.win);
                    g_free(d);
                    /* The drag's grab took the pointer off the handle: whether
                     * the hide timer fired by now is a matter of time. Away,
                     * and the timer run: the bar hidden either way */
                    away(&w);
                    gtk_side_wait(w.win, 1150);
                }
                break;
            }
            case 12:
            case 13: { /* reset */
                GtkWidget* t = some_paned_or_not(&w, s);
                g_string_append(s, "reset");
                CALL(split_menu_reset)(w.menu, t);
                gtk_side_settle(w.win);
                break;
            }
            case 14:
                g_string_append(s, "hide");
                CALL(split_menu_hide)(w.menu);
                gtk_side_settle(w.win);
                break;
            case 15: { /* a side hidden or shown */
                gboolean start = gtk_side_pick(2);
                GtkWidget* c = start ? gtk_paned_get_start_child(GTK_PANED(w.paned[p]))
                                     : gtk_paned_get_end_child(GTK_PANED(w.paned[p]));
                g_string_append_printf(s, "paned %d side %d toggled", p, start);
                if (c != NULL) gtk_widget_set_visible(c, !gtk_widget_get_visible(c));
                gtk_side_settle(w.win);
                break;
            }
            case 16: { /* a leaf side replaced (start of any; end of the last) */
                gboolean end = gtk_side_pick(2);
                g_string_append_printf(s, "paned %d side replaced", p);
                if (end && p == 2) {
                    gtk_paned_set_end_child(GTK_PANED(w.paned[p]), side_box());
                } else {
                    gtk_paned_set_start_child(GTK_PANED(w.paned[p]), side_box());
                }
                gtk_side_settle(w.win);
                break;
            }
            case 17: /* the hooks' answers changed */
                g_string_append_printf(s, "cfg %d", p);
                random_cfg(&w.cfg[p]);
                break;
            case 18: /* calls with NULL, or on what is not a paned */
                g_string_append(s, "nulls");
                CALL(split_menu_hide)(NULL);
                CALL(split_menu_reset)(NULL, w.paned[p]);
                CALL(split_menu_attach)(NULL, w.paned[p]);
                CALL(split_menu_attach)(w.menu, NULL);
                CALL(split_menu_attach)(w.menu, w.overlay);
                CALL(split_menu_set_overlay)(w.menu, NULL);
                CALL(split_menu_set_overlay)(NULL, GTK_OVERLAY(w.overlay));
                CALL(split_menu_free)(NULL);
                gtk_side_settle(w.win);
                break;
            case 19:
            case 20: /* the bar's buttons clicked one after the other */
                for (gint k = 0; k < 2; k++) {
                    if (!to_handle(&w, p, s)) break;
                    gtk_side_settle(w.win);
                    GtkWidget* b = some_button(&w, s);
                    if (b == NULL || !gtk_widget_get_visible(b) ||
                        !pointer_to(&w, b, gtk_widget_get_width(b) / 2.0, gtk_widget_get_height(b) / 2.0)) {
                        break;
                    }
                    gtk_side_settle(w.win);
                    g_string_append(s, "clicked ");
                    click();
                    gtk_side_settle(w.win);
                }
                break;
            default: /* the pointer on a handle, then the timer */
                if (to_handle(&w, p, s)) {
                    gtk_side_settle(w.win);
                    away(&w);
                    gtk_side_wait(w.win, gtk_side_pick(2) ? 1150 : 500);
                }
                break;
            }
            g_string_append_c(s, '\n');
            state(&w, s);
            gchar* label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_free(s, TRUE);
        }
        away(&w);
        destroy(&w);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "split_menu", run);
}
