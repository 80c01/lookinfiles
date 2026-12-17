/* Differential test of disk_usage_views (tools/rust_difftest.sh
 * src/diskuse/disk_usage_views.c, EXTRA_LDFLAGS=-Wl,--wrap=gtk_tooltip_set_text),
 * on the frame of gtk_side.h and disk_usage_side.h.
 *
 * Each round: a random tree of DiskNode (disk_usage_side.h), the views
 * made with handlers (all, some or none) in a window of random size.
 * Random steps: a folder shown (or NULL), searchable or not; an entry
 * selected; the next view (v); a button of the switcher clicked; a click
 * of 1 or 2 presses on the treemap or the wheel at a random point (the
 * centre at times); a group of the histograms clicked; the window resized;
 * calls on NULL and on a widget that is not the views. Compared after each
 * step: the widget tree (the view shown, the buttons and their focus on
 * click), what the view shown draws, the handlers' calls; every message
 * logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "diskuse/disk_usage_views.h"
#include "disk_usage_side.h"

#include <math.h>

GtkWidget* c_disk_usage_views_new(const DiskUsageViewsHandlers* handlers);
void c_disk_usage_views_show(GtkWidget* views, DiskNode* node, gboolean searchable);
void c_disk_usage_views_select(GtkWidget* views, const gchar* name);
void c_disk_usage_views_next(GtkWidget* views);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GString* calls;

typedef struct {
    GtkWidget* win;
    GtkWidget* views;
    DuTree* tree;
    DiskNode* shown;
} World;

static void on_selected(gpointer data, const gchar* name) {
    (void)data;
    g_string_append_printf(calls, "[selected %s]", name);
}

static void on_open(gpointer data, DiskNode* folder) {
    (void)data;
    gchar* path = disk_node_path(folder);
    g_string_append_printf(calls, "[open %s]", path);
    g_free(path);
}

static void on_reveal(gpointer data, const gchar* path) {
    (void)data;
    g_string_append_printf(calls, "[reveal %s]", path);
}

static void on_up(gpointer data) {
    (void)data;
    g_string_append(calls, "[up]");
}

static void on_search(gpointer data, DeepSearchRequest* r) {
    (void)data;
    g_string_append_printf(calls, "[search folder %s min %s max %s after %s before %s]", r->folder,
                           r->min_size ? r->min_size : "-", r->max_size ? r->max_size : "-", r->after ? r->after : "-",
                           r->before ? r->before : "-");
}

static GtkWidget* stack_of(World* w) {
    return widget_dump_nth(w->views, GTK_TYPE_STACK, 0);
}

/* What settles: the view shown and the buttons (not the whole tree: the
 * histograms' pair is a GtkBox with a layout of its own, which
 * widget_dump() logs about, once per record) */
static gchar* state(gpointer data) {
    World* w = data;
    GString* s = g_string_new(gtk_stack_get_visible_child_name(GTK_STACK(stack_of(w))));
    GtkWidget* switcher = gtk_widget_get_first_child(w->views);
    for (GtkWidget* b = gtk_widget_get_first_child(switcher); b != NULL; b = gtk_widget_get_next_sibling(b)) {
        g_string_append_printf(s, " %d", gtk_toggle_button_get_active(GTK_TOGGLE_BUTTON(b)));
    }
    return g_string_free(s, FALSE);
}

static void record(World* w, const gchar* label, GString* s) {
    gchar* st = widget_dump(w->views);
    g_string_append(s, st);
    g_free(st);
    /* (widget_dump() has no focus-on-click) */
    g_string_append(s, "focus on click");
    GtkWidget* switcher = gtk_widget_get_first_child(w->views);
    for (GtkWidget* b = gtk_widget_get_first_child(switcher); b != NULL; b = gtk_widget_get_next_sibling(b)) {
        g_string_append_printf(s, " %d", gtk_widget_get_focus_on_click(b));
    }
    g_string_append_c(s, '\n');
    GtkWidget* shown = gtk_stack_get_visible_child(GTK_STACK(stack_of(w)));
    if (GTK_IS_DRAWING_AREA(shown)) {
        gchar* r = widget_dump_render(shown);
        g_string_append_printf(s, "%s\n", r);
        g_free(r);
    } else {
        for (gint i = 0; i < 2; i++) {
            GtkWidget* h = widget_dump_nth(shown, GTK_TYPE_DRAWING_AREA, i);
            gchar* r = h != NULL ? widget_dump_render(h) : g_strdup("none");
            g_string_append_printf(s, "histogram %d: %s\n", i, r);
            g_free(r);
        }
    }
    g_string_append_printf(s, "calls %s\n", calls->str);
    g_string_truncate(calls, 0);
    gtk_side_record(label, s->str);
    g_string_truncate(s, 0);
}

static void run(guint rounds) {
    calls = g_string_new(NULL);
    for (guint round = 0; round < rounds; round++) {
        World* w = g_new0(World, 1);
        w->tree = du_tree_new();
        DiskUsageViewsHandlers h = {on_selected, on_open, on_reveal, on_up, on_search, w};
        switch (gtk_side_pick(6)) {
        case 0: h.selected = NULL; break;
        case 1: h.open = NULL; h.reveal = NULL; break;
        case 2: h.up = NULL; h.search = NULL; break;
        default: break;
        }
        w->views = CALL(disk_usage_views_new)(gtk_side_pick(8) == 0 ? NULL : &h);
        w->win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(w->win), 150 + gtk_side_pick(900), 150 + gtk_side_pick(600));
        /* Not a target: the X pointer, wherever it is, has no effect */
        GtkWidget* holder = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        gtk_widget_set_can_target(holder, FALSE);
        gtk_box_append(GTK_BOX(holder), w->views);
        gtk_window_set_child(GTK_WINDOW(w->win), holder);
        gtk_window_present(GTK_WINDOW(w->win));
        if (gtk_side_pick(6) != 0) {
            w->shown = du_pick_node(w->tree, FALSE);
            CALL(disk_usage_views_show)(w->views, w->shown, gtk_side_pick(3) != 0);
        }
        gtk_side_set_state(state, w);
        gtk_side_wait(w->win, 100);
        GString* s = g_string_new("build\n");
        gchar* label = g_strdup_printf("round %u build", round);
        record(w, label, s);
        g_free(label);
        gint steps = 5 + gtk_side_pick(12);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(12);
            g_string_append_printf(s, "step %d: ", what);
            switch (what) {
            case 0:
            case 1: {
                w->shown = du_pick_node(w->tree, TRUE);
                gboolean searchable = gtk_side_pick(3) != 0;
                g_string_append_printf(s, "show %s %d", w->shown != NULL ? w->shown->name : "NULL", searchable);
                CALL(disk_usage_views_show)(w->views, w->shown, searchable);
                break;
            }
            case 2: {
                const gchar* name = du_pick_name(w->shown);
                g_string_append_printf(s, "select %s", name != NULL ? name : "NULL");
                CALL(disk_usage_views_select)(w->views, name);
                break;
            }
            case 3:
            case 4:
                g_string_append(s, "next");
                CALL(disk_usage_views_next)(w->views);
                break;
            case 5: {
                gint b = gtk_side_pick(3);
                GtkWidget* switcher = gtk_widget_get_first_child(w->views);
                GtkWidget* button = gtk_widget_get_first_child(switcher);
                for (gint k = 0; k < b; k++) button = gtk_widget_get_next_sibling(button);
                g_string_append_printf(s, "button %d", b);
                g_signal_emit_by_name(button, "clicked");
                break;
            }
            case 6:
            case 7:
            case 8: {
                GtkWidget* shown = gtk_stack_get_visible_child(GTK_STACK(stack_of(w)));
                GtkWidget* area = GTK_IS_DRAWING_AREA(shown) ? shown : widget_dump_nth(shown, GTK_TYPE_DRAWING_AREA, gtk_side_pick(2));
                gint width = gtk_widget_get_width(area), height = gtk_widget_get_height(area);
                /* The centre (the hole of the wheel) at times */
                gdouble r = gtk_side_pick(6) == 0 ? 0.0 : gtk_side_pick(1000) / 1000.0 * MIN(width, height) / 2.0;
                gdouble a = gtk_side_pick(3600) / 3600.0 * 2.0 * G_PI;
                gdouble x = width / 2.0 + r * sin(a), y = height / 2.0 - r * cos(a);
                if (!GTK_IS_DRAWING_AREA(shown)) y = 40.0;
                gint n = 1 + gtk_side_pick(2);
                g_string_append_printf(s, "press %d at %g,%g", n, x, y);
                du_press(area, GDK_BUTTON_PRIMARY, n, x, y);
                break;
            }
            case 9: {
                gint ww = 100 + gtk_side_pick(1000), hh = 100 + gtk_side_pick(700);
                g_string_append_printf(s, "resize %dx%d", ww, hh);
                gtk_window_set_default_size(GTK_WINDOW(w->win), ww, hh);
                gtk_side_wait(w->win, 80);
                break;
            }
            case 10: {
                g_string_append(s, "on NULL and a label");
                CALL(disk_usage_views_show)(NULL, w->tree->root, TRUE);
                CALL(disk_usage_views_select)(NULL, "x");
                CALL(disk_usage_views_next)(NULL);
                GtkWidget* other = gtk_label_new("x");
                g_object_ref_sink(other);
                CALL(disk_usage_views_show)(other, w->tree->root, TRUE);
                CALL(disk_usage_views_select)(other, "x");
                CALL(disk_usage_views_next)(other);
                g_object_unref(other);
                break;
            }
            default:
                g_string_append(s, "nothing");
                break;
            }
            gtk_side_settle(w->win);
            g_string_append_c(s, '\n');
            label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            record(w, label, s);
            g_free(label);
        }
        g_string_free(s, TRUE);
        gtk_side_set_state(NULL, NULL);
        gtk_window_destroy(GTK_WINDOW(w->win));
        gtk_side_wait(NULL, 30);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "disk_usage_views", run);
}
