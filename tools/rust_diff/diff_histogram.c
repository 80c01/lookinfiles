/* Differential test of histogram (tools/rust_difftest.sh
 * src/widgets/histogram.c), run under xvfb-run. The old C (c_histogram_*)
 * and the Rust each make a chart, side by side in one window at a random
 * size, and a pair of two charts in a fixed box of its own at a random
 * size; then the same random steps: groups set (0 to 12; labels empty,
 * short, long, wide characters; tips or none; counts and sizes 0, small,
 * huge), an activate handler set or taken off, a group chosen (-2 to past
 * the last), the size changed, the focus put on the chart or taken away,
 * the pointer moved over it (above the legend too, outside) or leaving,
 * clicks, keys (arrows, Home, End, Enter, Space, a letter; with Control or
 * Alt), the tooltip asked for (by pointer or keyboard), every call on NULL
 * and on a widget that is not a chart; the pair resized (side by side, one
 * over the other, squeezed), a chart of it hidden, its handler set.
 * Compared after each step: the handlers' calls, the key handler's answer,
 * the tooltip's answer and text, the charts' widget trees, what they draw
 * (drawn again on request it must be the same) and the pair's measures and
 * where its charts are put.
 *
 * usage: run <rounds> <seed> (DIFF_SHOW set: each step's state printed) */
#include "widgets/histogram.h"
#include "widget_dump.h"

GtkWidget* c_histogram_new(void);
void c_histogram_set(GtkWidget* chart, const HistogramBin* bins, guint n);
void c_histogram_set_activate(GtkWidget* chart, void (*activate)(gpointer data, guint bin), gpointer data);
void c_histogram_set_selected(GtkWidget* chart, gint bin);
GtkWidget* c_histogram_pair_new(GtkWidget* first, GtkWidget* second);
void c_histogram_pair_set_changed(GtkWidget* pair, void (*changed)(gpointer data, gboolean side_by_side), gpointer data);

static GRand* rnd;
static guint64 checks, differences;
static GString* logs[2];

static gint pick(gint n) {
    return g_rand_int_range(rnd, 0, n);
}

static void same(const gchar* what, guint round, const gchar* c, const gchar* r) {
    checks++;
    if (g_strcmp0(c, r) != 0) {
        differences++;
        if (differences < 6) g_print("DIFF %s round %u\n  C:    %.3000s\n  Rust: %.3000s\n", what, round, c, r);
    }
}

static void on_activate(gpointer data, guint bin) {
    g_string_append_printf(logs[GPOINTER_TO_INT(data) & 1], "[activate %d bin %u]", GPOINTER_TO_INT(data) >> 1, bin);
}

static void on_changed(gpointer data, gboolean side) {
    g_string_append_printf(logs[GPOINTER_TO_INT(data)], "[pair changed %d]", side);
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

static GtkEventController* controller(GtkWidget* w, GType type) {
    GListModel* list = gtk_widget_observe_controllers(w);
    GtkEventController* found = NULL;
    for (guint i = 0; i < g_list_model_get_n_items(list); i++) {
        GtkEventController* c = g_list_model_get_item(list, i);
        if (G_TYPE_CHECK_INSTANCE_TYPE(c, type)) found = c;
        g_object_unref(c);
    }
    g_object_unref(list);
    return found;
}

static const gchar* const LABELS[] = {"", "1k", "10k", "100M", "2025", "Jan", "a long label of a group", "日本語",
                                      "x", ".git", "≥ 1 GiB"};
static const gchar* const TIPS[] = {NULL, NULL, "12 files, 3 KiB", "a tip", ""};

static guint64 amount(void) {
    switch (pick(6)) {
    case 0: return 0;
    case 1: return G_MAXUINT64 - (guint64)pick(3);
    case 2: return (guint64)g_rand_int(rnd) * 1000003;
    default: return (guint64)pick(1000);
    }
}

typedef struct {
    GtkWidget* chart;
    GtkWidget* pair;
    GtkWidget* pair_kids[2];
    GtkWidget* fixed;
    GtkWidget* fixed_window;
} Side;

static gchar* pair_state(Side* s) {
    GString* out = g_string_new(NULL);
    for (gint o = 0; o < 2; o++) {
        for (gint f = -1; f < 4000; f += 1001) {
            gint min = 0, nat = 0;
            gtk_widget_measure(s->pair, o, f, &min, &nat, NULL, NULL);
            g_string_append_printf(out, "measure %d %d: %d %d\n", o, f, min, nat);
        }
    }
    g_string_append_printf(out, "request mode %d\n", gtk_widget_get_request_mode(s->pair));
    for (gint i = 0; i < 2; i++) {
        graphene_rect_t r;
        if (gtk_widget_compute_bounds(s->pair_kids[i], s->pair, &r)) {
            g_string_append_printf(out, "kid %d at %g,%g %gx%g\n", i, r.origin.x, r.origin.y, r.size.width, r.size.height);
        } else {
            g_string_append_printf(out, "kid %d not placed\n", i);
        }
    }
    gchar* tree = widget_dump(s->pair);
    g_string_append(out, tree);
    g_free(tree);
    return g_string_free(out, FALSE);
}

static void test_one(guint round) {
    Side sides[2];
    GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    gint w = 1 + pick(300), h = 1 + pick(200);
    for (gint k = 0; k < 2; k++) {
        Side* s = &sides[k];
        s->chart = (k == 0 ? c_histogram_new : histogram_new)();
        gtk_widget_set_size_request(s->chart, w, h);
        gtk_box_append(GTK_BOX(box), s->chart);
    }
    GtkWidget* win = widget_dump_window(box);
    gint pw = 1 + pick(800), ph = 1 + pick(400);
    gboolean held[2] = {pick(3) == 0, pick(3) == 0};
    gboolean told = pick(2);
    for (gint k = 0; k < 2; k++) {
        Side* s = &sides[k];
        for (gint i = 0; i < 2; i++) {
            GtkWidget* c = (k == 0 ? c_histogram_new : histogram_new)();
            if (held[i]) {
                GtkWidget* holder = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
                gtk_box_append(GTK_BOX(holder), c);
                c = holder;
            }
            s->pair_kids[i] = c;
        }
        s->pair = (k == 0 ? c_histogram_pair_new : histogram_pair_new)(s->pair_kids[0], s->pair_kids[1]);
        if (told) (k == 0 ? c_histogram_pair_set_changed : histogram_pair_set_changed)(s->pair, on_changed, GINT_TO_POINTER(k));
        s->fixed = gtk_fixed_new();
        gtk_widget_set_size_request(s->pair, pw, ph);
        gtk_fixed_put(GTK_FIXED(s->fixed), s->pair, 0, 0);
        s->fixed_window = widget_dump_window(s->fixed);
    }
    GtkWidget* other = g_object_ref_sink(gtk_drawing_area_new());
    gchar* st[2];
    gint done = 0;
    for (gint step = pick(30); step > 0; step--, done++) {
        /* Groups then (mostly) a handler first, so that the events act */
        gint what = done == 0 ? 0 : done == 1 ? 2 : pick(16);
        gint target = done < 2 ? 2 : pick(14); /* 0: NULL, 1: not a chart, else the chart */
        guint n = (guint)pick(13);
        HistogramBin bins[12];
        for (guint i = 0; i < n && i < 12; i++) {
            bins[i].label = LABELS[pick(G_N_ELEMENTS(LABELS))];
            bins[i].tip = TIPS[pick(G_N_ELEMENTS(TIPS))];
            bins[i].count = amount();
            bins[i].size = amount();
        }
        if (n > 12) n = 12;
        gint sel = pick(16) - 2;
        gdouble x = g_rand_double_range(rnd, -10, w + 10), y = g_rand_double_range(rnd, -5, h + 5);
        static const guint KEYS[] = {GDK_KEY_Left, GDK_KEY_KP_Left, GDK_KEY_Right, GDK_KEY_KP_Right, GDK_KEY_Home,
                                     GDK_KEY_End,  GDK_KEY_Return,  GDK_KEY_KP_Enter, GDK_KEY_space, GDK_KEY_a};
        /* End often: a cursor past the groups set next */
        guint keyval = pick(3) == 0 ? GDK_KEY_End : KEYS[pick(G_N_ELEMENTS(KEYS))];
        GdkModifierType mods = pick(5) == 0 ? GDK_CONTROL_MASK : pick(5) == 0 ? GDK_ALT_MASK : pick(4) == 0 ? GDK_SHIFT_MASK : 0;
        gboolean keyboard = pick(2);
        gint nw = 1 + pick(300), nh = 1 + pick(200);
        gint npw = 1 + pick(800), nph = 1 + pick(400);
        gint kid = pick(2);
        gint with_handler = pick(3);
        gboolean then_enter = pick(2); /* Enter after new groups: the cursor kept in them */
        for (gint k = 0; k < 2; k++) {
            Side* s = &sides[k];
            g_string_truncate(logs[k], 0);
            GtkWidget* c = target == 0 ? NULL : target == 1 ? other : s->chart;
            switch (what) {
            case 0:
            case 1:
                (k == 0 ? c_histogram_set : histogram_set)(c, bins, n);
                if (then_enter && c == s->chart) {
                    gboolean handled = FALSE;
                    g_signal_emit_by_name(controller(s->chart, GTK_TYPE_EVENT_CONTROLLER_KEY), "key-pressed",
                                          GDK_KEY_Return, 0, 0, &handled);
                    g_string_append_printf(logs[k], "[enter %d]", handled);
                }
                break;
            case 2:
                (k == 0 ? c_histogram_set_activate : histogram_set_activate)(c, with_handler ? on_activate : NULL,
                                                                             GINT_TO_POINTER(k | (with_handler << 1)));
                break;
            case 3: (k == 0 ? c_histogram_set_selected : histogram_set_selected)(c, sel); break;
            case 4: gtk_widget_set_size_request(s->chart, nw, nh); break;
            case 5:
                if (keyboard) gtk_widget_grab_focus(s->chart);
                else gtk_window_set_focus(GTK_WINDOW(win), NULL);
                break;
            case 6: {
                GtkEventController* m = controller(s->chart, GTK_TYPE_EVENT_CONTROLLER_MOTION);
                if (keyboard) g_signal_emit_by_name(m, "motion", x, y);
                else g_signal_emit_by_name(m, "leave");
                break;
            }
            case 7: g_signal_emit_by_name(controller(s->chart, GTK_TYPE_GESTURE_CLICK), "pressed", 1, x, y); break;
            case 8:
            case 9: {
                gboolean handled = FALSE;
                g_signal_emit_by_name(controller(s->chart, GTK_TYPE_EVENT_CONTROLLER_KEY), "key-pressed", keyval, 0, mods,
                                      &handled);
                g_string_append_printf(logs[k], "[key %d]", handled);
                break;
            }
            case 10: {
                GtkTooltip* tooltip = g_object_new(GTK_TYPE_TOOLTIP, NULL);
                gboolean shown = FALSE;
                g_signal_emit_by_name(s->chart, "query-tooltip", (gint)x, (gint)y, keyboard, tooltip, &shown);
                g_string_append_printf(logs[k], "[tooltip %d]", shown);
                g_object_unref(tooltip);
                break;
            }
            case 11:
            case 12:
                gtk_widget_set_size_request(s->pair, npw, nph);
                break;
            case 13: gtk_widget_set_visible(s->pair_kids[kid], !gtk_widget_get_visible(s->pair_kids[kid])); break;
            case 14:
                (k == 0 ? c_histogram_pair_set_changed : histogram_pair_set_changed)(
                    target == 0 ? NULL : s->pair, with_handler ? on_changed : NULL, GINT_TO_POINTER(k));
                break;
            default: {
                /* The pair's charts given groups */
                GtkWidget* pc = s->pair_kids[kid];
                if (!GTK_IS_DRAWING_AREA(pc)) pc = gtk_widget_get_first_child(pc);
                (k == 0 ? c_histogram_set : histogram_set)(pc, bins, n);
                break;
            }
            }
        }
        /* Let the layouts and idles run, the same for both */
        widget_dump_frames(win, 2);
        for (gint k = 0; k < 2; k++) widget_dump_frames(sides[k].fixed_window, 2);
        for (gint i = 0; i < 5; i++) g_main_context_iteration(NULL, FALSE);
        for (gint k = 0; k < 2; k++) {
            Side* s = &sides[k];
            gchar* tree = widget_dump(s->chart);
            gchar* drawn = render(s->chart);
            gchar* pair = pair_state(s);
            gchar* pk[2];
            for (gint i = 0; i < 2; i++) {
                GtkWidget* pc = s->pair_kids[i];
                if (!GTK_IS_DRAWING_AREA(pc)) pc = gtk_widget_get_first_child(pc);
                pk[i] = gtk_widget_get_mapped(pc) ? render(pc) : g_strdup("unmapped");
            }
            st[k] = g_strdup_printf("%s\nfocus %d\n%s%s\n%s\npair charts %s %s", logs[k]->str, gtk_widget_has_focus(s->chart),
                                    tree, drawn, pair, pk[0], pk[1]);
            g_free(tree);
            g_free(drawn);
            g_free(pair);
            g_free(pk[0]);
            g_free(pk[1]);
        }
        if (g_getenv("DIFF_SHOW") != NULL) g_print("step %d on %d: %s\n", what, target, st[1]);
        gchar* label = g_strdup_printf("step %d on %d", what, target);
        same(label, round, st[0], st[1]);
        g_free(label);
        g_free(st[0]);
        g_free(st[1]);
    }
    g_object_unref(other);
    gtk_window_destroy(GTK_WINDOW(win));
    for (gint k = 0; k < 2; k++) gtk_window_destroy(GTK_WINDOW(sides[k].fixed_window));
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
    logs[0] = g_string_new(NULL);
    logs[1] = g_string_new(NULL);
    rnd = g_rand_new_with_seed((guint32)atoi(argv[2]));
    g_rand_int(rnd);
    for (guint round = 0; round < rounds; round++) test_one(round);
    g_print("%u rounds, %" G_GUINT64_FORMAT " checks, %" G_GUINT64_FORMAT " differences\n", rounds, checks, differences);
    g_rand_free(rnd);
    return differences == 0 ? 0 : 1;
}
