/* Differential test of disk_usage_map (tools/rust_difftest.sh
 * src/diskuse/disk_usage_map.c, EXTRA_LDFLAGS=-Wl,--wrap=gtk_tooltip_set_text),
 * on the frame of gtk_side.h and disk_usage_side.h.
 *
 * Each round: a random tree of DiskNode (disk_usage_side.h), the treemap
 * made with handlers (all, some or none; at times they show the folder
 * opened, as the tab does) in a window of random size. Random steps: a
 * folder shown (or NULL); an entry selected (a name of the folder, another,
 * NULL); clicks of 1, 2 or 3 presses at random points (inside, on the
 * edges, outside); the tooltip asked at random points; the window resized;
 * calls on NULL and on a widget that is not a map. Compared after each
 * step: the widget tree, what the map draws (drawn again on request it
 * must be the same), the handlers' calls (names, folders' paths, files'
 * paths); every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "diskuse/disk_usage_map.h"
#include "disk_usage_side.h"

GtkWidget* c_disk_usage_map_new(const DiskUsageMapHandlers* handlers);
void c_disk_usage_map_show(GtkWidget* map, DiskNode* node);
void c_disk_usage_map_select(GtkWidget* map, const gchar* name);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GString* calls;

typedef struct {
    GtkWidget* win;
    GtkWidget* map;
    DuTree* tree;
    gboolean follow; /* a folder opened is shown */
} World;

static void on_selected(gpointer data, const gchar* name) {
    (void)data;
    g_string_append_printf(calls, "[selected %s]", name);
}

static void on_open(gpointer data, DiskNode* folder) {
    World* w = data;
    gchar* path = disk_node_path(folder);
    g_string_append_printf(calls, "[open %s]", path);
    g_free(path);
    if (w->follow) CALL(disk_usage_map_show)(w->map, folder);
}

static void on_reveal(gpointer data, const gchar* path) {
    (void)data;
    g_string_append_printf(calls, "[reveal %s]", path);
}

static gchar* state(gpointer data) {
    World* w = data;
    return widget_dump(w->map);
}

static gchar* render(GtkWidget* w) {
    gchar* first = widget_dump_render(w);
    gtk_widget_queue_draw(w);
    gchar* again = widget_dump_render(w);
    gchar* out = g_strcmp0(first, again) == 0 ? g_strdup(first) : g_strdup_printf("%s, stale (drawn again: %s)", first, again);
    g_free(first);
    g_free(again);
    return out;
}

static void record(World* w, const gchar* label, GString* s) {
    gchar* st = state(w);
    g_string_append(s, st);
    g_free(st);
    gchar* r = render(w->map);
    g_string_append_printf(s, "%s\ncalls %s\n", r, calls->str);
    g_free(r);
    g_string_truncate(calls, 0);
    gtk_side_record(label, s->str);
    g_string_truncate(s, 0);
}

/* A point of the map: inside mostly, its edges, outside */
static void point(GtkWidget* map, gdouble* x, gdouble* y) {
    gint width = gtk_widget_get_width(map), height = gtk_widget_get_height(map);
    switch (gtk_side_pick(8)) {
    case 0: *x = 0; *y = 0; break;
    case 1: *x = width; *y = height - 1; break;
    case 2: *x = -3; *y = height + 5; break;
    default:
        *x = gtk_side_pick(MAX(width, 1) * 4) / 4.0;
        *y = gtk_side_pick(MAX(height, 1) * 4) / 4.0;
        break;
    }
}

static void run(guint rounds) {
    calls = g_string_new(NULL);
    for (guint round = 0; round < rounds; round++) {
        World* w = g_new0(World, 1);
        w->tree = du_tree_new();
        w->follow = gtk_side_pick(2);
        DiskUsageMapHandlers h = {on_selected, on_open, on_reveal, w};
        switch (gtk_side_pick(5)) {
        case 0: h.selected = NULL; break;
        case 1: h.open = NULL; h.reveal = NULL; break;
        default: break;
        }
        gboolean none = gtk_side_pick(8) == 0;
        w->map = CALL(disk_usage_map_new)(none ? NULL : &h);
        w->win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(w->win), 60 + gtk_side_pick(900), 60 + gtk_side_pick(600));
        /* Not a target: the X pointer, wherever it is, has no effect */
        GtkWidget* holder = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        gtk_widget_set_can_target(holder, FALSE);
        gtk_box_append(GTK_BOX(holder), w->map);
        gtk_window_set_child(GTK_WINDOW(w->win), holder);
        gtk_window_present(GTK_WINDOW(w->win));
        gtk_side_set_state(state, w);
        gtk_side_wait(w->win, 100);
        DiskNode* shown = NULL;
        if (gtk_side_pick(8) != 0) {
            shown = du_pick_node(w->tree, FALSE);
            CALL(disk_usage_map_show)(w->map, shown);
        }
        GString* s = g_string_new("build\n");
        gchar* label = g_strdup_printf("round %u build", round);
        record(w, label, s);
        g_free(label);
        gint steps = 6 + gtk_side_pick(14);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(12);
            g_string_append_printf(s, "step %d: ", what);
            switch (what) {
            case 0:
            case 1: {
                shown = du_pick_node(w->tree, TRUE);
                g_string_append_printf(s, "show %s", shown != NULL ? shown->name : "NULL");
                CALL(disk_usage_map_show)(w->map, shown);
                break;
            }
            case 2: {
                const gchar* name = du_pick_name(shown);
                g_string_append_printf(s, "select %s", name != NULL ? name : "NULL");
                CALL(disk_usage_map_select)(w->map, name);
                break;
            }
            case 3:
            case 4:
            case 5: {
                gdouble x, y;
                point(w->map, &x, &y);
                gint n = 1 + (gtk_side_pick(4) == 0 ? 2 : gtk_side_pick(2));
                g_string_append_printf(s, "press %d at %g,%g", n, x, y);
                du_press(w->map, GDK_BUTTON_PRIMARY, n, x, y);
                break;
            }
            case 6:
            case 7: {
                gdouble x, y;
                point(w->map, &x, &y);
                g_string_append(s, "tooltip\n");
                du_query_tooltip(w->map, (gint)x, (gint)y, gtk_side_pick(4) == 0, s);
                break;
            }
            case 8: {
                gint ww = 40 + gtk_side_pick(1000), hh = 40 + gtk_side_pick(700);
                g_string_append_printf(s, "resize %dx%d", ww, hh);
                gtk_window_set_default_size(GTK_WINDOW(w->win), ww, hh);
                gtk_side_wait(w->win, 80);
                break;
            }
            case 9: {
                g_string_append(s, "on NULL and a label");
                CALL(disk_usage_map_show)(NULL, w->tree->root);
                CALL(disk_usage_map_select)(NULL, "x");
                GtkWidget* other = gtk_label_new("x");
                g_object_ref_sink(other);
                CALL(disk_usage_map_show)(other, w->tree->root);
                CALL(disk_usage_map_select)(other, "x");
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
        /* w and the tree kept: the process ends soon */
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "disk_usage_map", run);
}
