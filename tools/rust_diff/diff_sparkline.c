/* Differential test of sparkline (tools/rust_difftest.sh
 * src/widgets/sparkline.c), run under xvfb-run: the old C (c_sparkline_*)
 * and the Rust each make a chart (capacity 0 to 12), side by side in one
 * window at a random size, then go through the same random calls: series
 * added in random roles (valid, out of range), values pushed (into a
 * series or past the last; ordinary, 0, negative, huge, NaN, infinities),
 * a fixed or automatic scale (negative, 0, NaN, 100), the grid on or off,
 * clears, the size changed, every call also on NULL and on a widget that
 * is not a chart. Compared after each call: its result, sparkline_get_max()
 * (bit for bit), the chart's widget tree (tools/rust_diff/widget_dump.h)
 * and what it draws (its current render node; drawn again on request it
 * must be the same, or it is marked stale).
 *
 * usage: run <rounds> <seed> */
#include "widgets/sparkline.h"
#include "widget_dump.h"

GtkWidget* c_sparkline_new(guint capacity);
guint c_sparkline_add_series(GtkWidget* chart, PaletteRole role);
void c_sparkline_push(GtkWidget* chart, guint series, gdouble value);
void c_sparkline_set_max(GtkWidget* chart, gdouble max);
gdouble c_sparkline_get_max(GtkWidget* chart);
void c_sparkline_set_grid(GtkWidget* chart, gboolean grid);
void c_sparkline_clear(GtkWidget* chart);

static GRand* rnd;
static guint64 checks, differences;

static gint pick(gint n) {
    return g_rand_int_range(rnd, 0, n);
}

static void same(const gchar* what, guint round, const gchar* c, const gchar* r) {
    checks++;
    if (g_strcmp0(c, r) != 0) {
        differences++;
        if (differences < 6) g_print("DIFF %s round %u\n  C:    %.2000s\n  Rust: %.2000s\n", what, round, c, r);
    }
}

static gdouble value(void) {
    switch (pick(10)) {
    case 0: return 0;
    case 1: return -g_rand_double_range(rnd, 0, 50);
    case 2: return g_rand_double_range(rnd, 1e6, 1e9);
    case 3: return NAN;
    case 4: return pick(2) ? INFINITY : -INFINITY;
    default: return g_rand_double_range(rnd, 0, 120);
    }
}

static gchar* render(GtkWidget* chart) {
    gchar* first = widget_dump_render(chart);
    gtk_widget_queue_draw(chart);
    gchar* again = widget_dump_render(chart);
    gchar* out = g_strcmp0(first, again) == 0 ? g_strdup(first) : g_strdup_printf("%s, stale (drawn again: %s)", first, again);
    g_free(first);
    g_free(again);
    return out;
}

static gchar* state(GtkWidget* chart, gdouble max, const gchar* result) {
    gchar* tree = widget_dump(chart);
    gchar* drawn = render(chart);
    gchar* s = g_strdup_printf("%s max %a\n%s%s", result, max, tree, drawn);
    g_free(tree);
    g_free(drawn);
    return s;
}

static void test_one(guint round) {
    guint capacity = (guint)pick(13);
    GtkWidget* charts[2] = {c_sparkline_new(capacity), sparkline_new(capacity)};
    gchar* st[2];
    for (gint k = 0; k < 2; k++) {
        st[k] = g_strdup_printf("floating %d refs %u", g_object_is_floating(charts[k]), G_OBJECT(charts[k])->ref_count);
    }
    same("new", round, st[0], st[1]);
    g_free(st[0]);
    g_free(st[1]);
    GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    gint w = 1 + pick(200), h = 1 + pick(80);
    for (gint k = 0; k < 2; k++) {
        gtk_widget_set_size_request(charts[k], w, h);
        gtk_box_append(GTK_BOX(box), charts[k]);
    }
    GtkWidget* win = widget_dump_window(box);
    GtkWidget* other = g_object_ref_sink(gtk_drawing_area_new());
    for (gint step = pick(40); step > 0; step--) {
        gint what = pick(10);
        gint target = pick(12); /* 0: NULL, 1: not a chart, else the chart */
        PaletteRole role = pick(8) == 0 ? (PaletteRole)(PAL_COUNT + pick(3)) : (PaletteRole)pick(PAL_COUNT);
        guint series = (guint)pick(4);
        gdouble v = value();
        gdouble max = pick(4) == 0 ? 0 : pick(4) == 0 ? -5 : pick(6) == 0 ? NAN : pick(2) ? 100 : g_rand_double_range(rnd, 1, 200);
        gboolean grid = pick(2);
        gint nw = 1 + pick(200), nh = 1 + pick(80);
        for (gint k = 0; k < 2; k++) {
            GtkWidget* c = target == 0 ? NULL : target == 1 ? other : charts[k];
            gchar result[64] = "";
            switch (what) {
            case 0:
            case 1:
                g_snprintf(result, sizeof result, "series %u",
                           k == 0 ? c_sparkline_add_series(c, role) : sparkline_add_series(c, role));
                break;
            case 2:
            case 3:
            case 4:
            case 5:
                (k == 0 ? c_sparkline_push : sparkline_push)(c, series, v);
                break;
            case 6: (k == 0 ? c_sparkline_set_max : sparkline_set_max)(c, max); break;
            case 7: (k == 0 ? c_sparkline_set_grid : sparkline_set_grid)(c, grid); break;
            case 8: (k == 0 ? c_sparkline_clear : sparkline_clear)(c); break;
            default: gtk_widget_set_size_request(charts[k], nw, nh); break;
            }
            gdouble got_max = k == 0 ? c_sparkline_get_max(c) : sparkline_get_max(c);
            st[k] = state(charts[k], got_max, result);
        }
        gchar* label = g_strdup_printf("step %d on %d", what, target);
        same(label, round, st[0], st[1]);
        g_free(label);
        g_free(st[0]);
        g_free(st[1]);
    }
    g_object_unref(other);
    gtk_window_destroy(GTK_WINDOW(win));
    widget_dump_settle();
}

int main(int argc, char** argv) {
    if (argc < 3) {
        g_printerr("usage: run <rounds> <seed>\n");
        return 2;
    }
    guint rounds = (guint)atoi(argv[1]);
    if (rounds == 0) return 0;
    if (!widget_dump_init()) {
        g_printerr("no display: run under xvfb-run\n");
        return 2;
    }
    rnd = g_rand_new_with_seed((guint32)atoi(argv[2]));
    for (guint round = 0; round < rounds; round++) test_one(round);
    g_print("%u rounds, %" G_GUINT64_FORMAT " checks, %" G_GUINT64_FORMAT " differences\n", rounds, checks, differences);
    g_rand_free(rnd);
    return differences == 0 ? 0 : 1;
}
