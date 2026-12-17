/* Differential test of disk_usage_charts (tools/rust_difftest.sh
 * src/diskuse/disk_usage_charts.c, EXTRA_LDFLAGS=-Wl,--wrap=gtk_tooltip_set_text),
 * on the frame of gtk_side.h and disk_usage_side.h.
 *
 * Each round: a random tree of DiskNode (disk_usage_side.h; at times a
 * folder's file count made 0, 1 or 2), the charts
 * made with a search handler (or none) in a window of random size. Random
 * steps: a folder shown (or NULL), searchable or not; a click on a group of
 * either histogram (its centre, or off the groups), Enter / Space / arrows
 * on one; the window resized; the tooltips of the groups asked; the search tip
 * of a random text (NULL too); calls on NULL and on a widget that is not
 * the charts. Compared after each step: the widget tree (the note, the
 * histograms' visibility and focusability), what each histogram draws, the
 * search requests made (folder, sizes, dates); every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "diskuse/disk_usage_charts.h"
#include "disk_usage_side.h"

GtkWidget* c_disk_usage_charts_new(DiskUsageSearch search, gpointer data);
void c_disk_usage_charts_show(GtkWidget* charts, const DiskNode* node, gboolean searchable);
gchar* c_disk_usage_charts_search_tip(const gchar* tip);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GString* calls;

static void on_search(gpointer data, DeepSearchRequest* r) {
    g_string_append_printf(calls, "[search %d folder %s ext %s min %s max %s after %s before %s exclude %s]",
                           GPOINTER_TO_INT(data), r->folder, r->extensions ? r->extensions : "-",
                           r->min_size ? r->min_size : "-", r->max_size ? r->max_size : "-", r->after ? r->after : "-",
                           r->before ? r->before : "-", r->exclude ? r->exclude : "-");
}

typedef struct {
    GtkWidget* win;
    GtkWidget* charts;
    DuTree* tree;
} World;

static GtkWidget* histogram(World* w, gint i) {
    return widget_dump_nth(w->charts, GTK_TYPE_DRAWING_AREA, i);
}

/* What settles: the note and the charts shown (the pair is a GtkBox with
 * a layout of its own: widget_dump() logs about it, once per record) */
static gchar* state(gpointer data) {
    World* w = data;
    GtkWidget* note = gtk_widget_get_first_child(w->charts);
    GtkWidget* pair = gtk_widget_get_next_sibling(note);
    return g_strdup_printf("%s %d %d", gtk_label_get_text(GTK_LABEL(note)), gtk_widget_get_visible(note),
                           gtk_widget_get_visible(pair));
}

static void record(World* w, const gchar* label, GString* s) {
    gchar* st = widget_dump(w->charts);
    g_string_append(s, st);
    g_free(st);
    for (gint i = 0; i < 2; i++) {
        GtkWidget* h = histogram(w, i);
        if (h == NULL) continue;
        gchar* r = widget_dump_render(h);
        g_string_append_printf(s, "histogram %d: %s\n", i, r);
        g_free(r);
    }
    g_string_append_printf(s, "calls %s\n", calls->str);
    g_string_truncate(calls, 0);
    gtk_side_record(label, s->str);
    g_string_truncate(s, 0);
}

static const gchar* const TIPS[] = {"", "12 files", "a tip\nwith two lines", "日本語 %s %d", "x"};

static void run(guint rounds) {
    calls = g_string_new(NULL);
    for (guint round = 0; round < rounds; round++) {
        World w = {0};
        w.tree = du_tree_new();
        gboolean with_search = gtk_side_pick(4) != 0;
        w.charts = CALL(disk_usage_charts_new)(with_search ? on_search : NULL, GINT_TO_POINTER(7));
        w.win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(w.win), 200 + gtk_side_pick(900), 150 + gtk_side_pick(500));
        /* Not a target: the X pointer, wherever it is, lights no group */
        GtkWidget* holder = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        gtk_widget_set_can_target(holder, FALSE);
        gtk_box_append(GTK_BOX(holder), w.charts);
        gtk_window_set_child(GTK_WINDOW(w.win), holder);
        gtk_window_present(GTK_WINDOW(w.win));
        gtk_side_set_state(state, &w);
        gtk_side_wait(w.win, 100);
        GString* s = g_string_new("build\n");
        gchar* label = g_strdup_printf("round %u build", round);
        record(&w, label, s);
        g_free(label);
        gint steps = 4 + gtk_side_pick(10);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(12);
            g_string_append_printf(s, "step %d: ", what);
            switch (what) {
            case 0:
            case 1:
            case 2: {
                DiskNode* node = du_pick_node(w.tree, TRUE);
                gboolean searchable = gtk_side_pick(3) != 0;
                if (node != NULL && gtk_side_pick(6) == 0) node->n_files = (guint64)gtk_side_pick(3); /* 0, 1, 2 */
                g_string_append_printf(s, "show %s %d", node != NULL ? node->name : "NULL", searchable);
                CALL(disk_usage_charts_show)(w.charts, node, searchable);
                break;
            }
            case 3:
            case 4: {
                gint k = gtk_side_pick(2);
                GtkWidget* h = histogram(&w, k);
                gint n = k == 0 ? DISK_SIZE_COUNT : DISK_AGE_COUNT;
                gint bin = gtk_side_pick(n + 2) - 1;
                gint width = h != NULL ? gtk_widget_get_width(h) : 0;
                gdouble x = ((gdouble)bin + 0.5) * width / n;
                gdouble y = gtk_side_pick(5) == 0 ? 4.0 : 40.0;
                g_string_append_printf(s, "click %d bin %d", k, bin);
                if (h != NULL) du_press(h, GDK_BUTTON_PRIMARY, 1, x, y);
                break;
            }
            case 5: {
                static const guint KEYS[] = {GDK_KEY_Return, GDK_KEY_space, GDK_KEY_Right, GDK_KEY_Left, GDK_KEY_End,
                                             GDK_KEY_Home, GDK_KEY_KP_Enter};
                gint k = gtk_side_pick(2);
                guint key = KEYS[gtk_side_pick(G_N_ELEMENTS(KEYS))];
                GtkWidget* h = histogram(&w, k);
                gboolean handled = h != NULL && du_key(h, key, 0);
                g_string_append_printf(s, "key %d %u: %d", k, key, handled);
                break;
            }
            case 6: {
                gint ww = 150 + gtk_side_pick(1000), hh = 120 + gtk_side_pick(600);
                g_string_append_printf(s, "resize %dx%d", ww, hh);
                gtk_window_set_default_size(GTK_WINDOW(w.win), ww, hh);
                gtk_side_wait(w.win, 80);
                break;
            }
            case 7: { /* the tooltips of every group */
                gint k = gtk_side_pick(2);
                GtkWidget* h = histogram(&w, k);
                gint n = k == 0 ? DISK_SIZE_COUNT : DISK_AGE_COUNT;
                gint width = h != NULL ? gtk_widget_get_width(h) : 0;
                g_string_append_printf(s, "tooltips %d\n", k);
                for (gint bin = 0; bin < n && h != NULL; bin++) {
                    du_query_tooltip(h, (gint)(((gdouble)bin + 0.5) * width / n), 40, FALSE, s);
                }
                break;
            }
            case 8: {
                const gchar* tip = gtk_side_pick(6) == 0 ? NULL : GTK_SIDE_SOME(TIPS);
                gchar* t = CALL(disk_usage_charts_search_tip)(tip);
                g_string_append_printf(s, "search tip [%s]", t);
                g_free(t);
                break;
            }
            case 9: {
                g_string_append(s, "on NULL and a label");
                CALL(disk_usage_charts_show)(NULL, w.tree->root, TRUE);
                GtkWidget* other = gtk_label_new("x");
                g_object_ref_sink(other);
                CALL(disk_usage_charts_show)(other, w.tree->root, TRUE);
                g_object_unref(other);
                break;
            }
            default:
                g_string_append(s, "nothing");
                break;
            }
            gtk_side_settle(w.win);
            g_string_append_c(s, '\n');
            label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            record(&w, label, s);
            g_free(label);
        }
        g_string_free(s, TRUE);
        gtk_side_set_state(NULL, NULL);
        gtk_window_destroy(GTK_WINDOW(w.win));
        gtk_side_wait(NULL, 30);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "disk_usage_charts", run);
}
