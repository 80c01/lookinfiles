/* Differential test of deep_search_charts (tools/rust_difftest.sh
 * src/search/deep_search_charts.c), on the frame of gtk_side.h.
 *
 * Each round: a window holding the charts (deep_search_charts_new(), a
 * changed handler or none) at a random width. Random steps: hits added (a
 * batch of files and folders of random sizes, empty to 20 GB, and times of
 * last change within a day, weeks, years or half a century around a fixed
 * time, before 1970 too; NULL), a refresh, a reset, a bar of the sizes or
 * of the dates activated with the keyboard (Home, Right n times, Enter: the
 * same bar twice takes it off), Show All clicked when shown, the window's
 * width changed (the two charts side by side or one over the other), the
 * layout handler set or taken off, calls with NULL. Compared after each
 * step: the ranges given to the changed handler and the layout handler's
 * calls, the charts' tree (Show All shown), the rendering of each chart,
 * and the tooltip of each bar (asked with the keyboard: its count and
 * room); every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "search/deep_search_charts.h"
#include "gtk_side.h"

GtkWidget* c_deep_search_charts_new(void (*changed)(gpointer data, const DeepSearchRange* range), gpointer data);
void c_deep_search_charts_reset(GtkWidget* charts);
void c_deep_search_charts_add(GtkWidget* charts, const GPtrArray* hits);
void c_deep_search_charts_refresh(GtkWidget* charts);
void c_deep_search_charts_on_layout(GtkWidget* charts, void (*changed)(gpointer data, gboolean side_by_side),
                                    gpointer data);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GString* events;

static void on_changed(gpointer data, const DeepSearchRange* r) {
    if (r == NULL) g_string_append_printf(events, "[changed %s none]", data != NULL ? "d" : "-");
    else
        g_string_append_printf(events, "[changed %s size %" G_GINT64_FORMAT "..%" G_GINT64_FORMAT " days %d..%d]",
                               data != NULL ? "d" : "-", r->min_size, r->max_size, r->first_day, r->last_day);
}

static void on_layout(gpointer data, gboolean side) {
    (void)data;
    g_string_append_printf(events, "[layout %d]", side);
}

typedef struct {
    GtkWidget* win;
    GtkWidget* charts;
} World;

/* widget_dump() reads the box properties of the pair of charts, a GtkBox
 * with a layout of its own: GTK's assertions, as many as the state was
 * read while settling, left out of what is compared */
static void drop_dump_noise(void) {
    static GRegex* noise;
    if (noise == NULL) {
        noise = g_regex_new("\\[log 8 (gtk_box_layout_get_\\w+|gtk_orientable_get_orientation): assertion "
                            "'GTK_IS_(BOX_LAYOUT \\(box_layout\\)|ORIENTABLE \\(orientable\\))' failed\\]",
                            0, 0, NULL);
    }
    gchar* kept = g_regex_replace_literal(noise, gtk_side_log->str, -1, 0, "", 0, NULL);
    g_string_assign(gtk_side_log, kept);
    g_free(kept);
}

static void collect(GtkWidget* w, GType type, GPtrArray* out) {
    if (G_TYPE_CHECK_INSTANCE_TYPE(w, type)) g_ptr_array_add(out, w);
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        collect(c, type, out);
    }
}

static GtkEventController* key_controller(GtkWidget* w) {
    GListModel* list = gtk_widget_observe_controllers(w);
    GtkEventController* found = NULL;
    for (guint i = 0; i < g_list_model_get_n_items(list); i++) {
        GtkEventController* c = g_list_model_get_item(list, i);
        if (GTK_IS_EVENT_CONTROLLER_KEY(c)) found = c;
        g_object_unref(c);
    }
    g_object_unref(list);
    return found;
}

static gboolean key(GtkWidget* chart, guint keyval) {
    gboolean handled = FALSE;
    GtkEventController* k = key_controller(chart);
    if (k != NULL) g_signal_emit_by_name(k, "key-pressed", keyval, 0, 0, &handled);
    return handled;
}

/* The text of a tooltip filled by a query (its window's label) */
static void tooltip_text(GtkWidget* w, GString* s) {
    if (GTK_IS_LABEL(w) && gtk_widget_get_visible(w)) g_string_append(s, gtk_label_get_text(GTK_LABEL(w)));
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        tooltip_text(c, s);
    }
}

/* Each bar's tooltip, asked with the keyboard (the cursor moved over it) */
static void tips(GtkWidget* chart, GString* s) {
    key(chart, GDK_KEY_Home);
    for (gint i = 0; i < 25; i++) {
        GtkTooltip* tooltip = g_object_new(GTK_TYPE_TOOLTIP, NULL);
        gboolean shown = FALSE;
        g_signal_emit_by_name(chart, "query-tooltip", 0, 0, TRUE, tooltip, &shown);
        GString* text = g_string_new(NULL);
        /* struct _GtkTooltip: parent instance, then its window */
        GtkWidget* window = *(GtkWidget**)((gchar*)tooltip + sizeof(GObject));
        if (shown && GTK_IS_WIDGET(window)) tooltip_text(window, text);
        g_string_append_printf(s, " tip %d %d '%s'", i, shown, text->str);
        g_string_free(text, TRUE);
        g_object_unref(tooltip);
        if (!shown) break;
        key(chart, GDK_KEY_Right); /* the last bar: Right stays on it */
    }
}

static gchar* state_of(gpointer data) {
    World* w = data;
    GString* s = g_string_new(NULL);
    g_string_append_printf(s, "events %s\n", events->str);
    gchar* dump = widget_dump(w->charts);
    g_string_append(s, dump);
    g_free(dump);
    GPtrArray* charts = g_ptr_array_new();
    collect(w->charts, GTK_TYPE_DRAWING_AREA, charts);
    for (guint i = 0; i < charts->len; i++) {
        gchar* r = widget_dump_render(charts->pdata[i]);
        g_string_append_printf(s, "chart %u %s\n", i, r);
        g_free(r);
    }
    g_ptr_array_free(charts, TRUE);
    return g_string_free(s, FALSE);
}

static const gint64 T0 = 1700000000; /* 2023-11-14 */

static gint64 a_size(void) {
    switch (gtk_side_pick(6)) {
    case 0: return 0;
    case 1: return gtk_side_pick(1024);
    case 2: return gtk_side_pick(100000);
    case 3: return (gint64)gtk_side_pick(1000000) * 37;
    case 4: return (gint64)gtk_side_pick(1000000) * 20000;
    default: return (gint64)gtk_side_pick(10) * 1000000000LL + gtk_side_pick(1000);
    }
}

static gint64 a_time(gint spread) {
    switch (spread) {
    case 0: return T0 + gtk_side_pick(80000);
    case 1: return T0 - (gint64)gtk_side_pick(30) * 86400 + gtk_side_pick(86400);
    case 2: return T0 - (gint64)gtk_side_pick(700) * 86400;
    case 3: return T0 - (gint64)gtk_side_pick(12000) * 86400;
    default: return T0 - (gint64)gtk_side_pick(25000) * 86400 - (gtk_side_pick(4) == 0 ? 2000000000LL : 0);
    }
}

static void free_hit(gpointer p) {
    DeepHit* h = p;
    g_free(h->path);
    g_free(h);
}

static void run(guint rounds) {
    events = g_string_new(NULL);
    GtkSettings* gs = gtk_settings_get_default();
    g_object_set(gs, "gtk-enable-animations", FALSE, NULL);
    for (guint round = 0; round < rounds; round++) {
        World w = {0};
        gint width = 300 + gtk_side_pick(1200);
        w.win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(w.win), width, 500);
        gboolean handler = gtk_side_pick(5) != 0;
        w.charts = CALL(deep_search_charts_new)(handler ? on_changed : NULL, handler && gtk_side_pick(2) ? &w : NULL);
        if (gtk_side_pick(2)) CALL(deep_search_charts_on_layout)(w.charts, on_layout, NULL);
        gtk_window_set_child(GTK_WINDOW(w.win), w.charts);
        gtk_window_present(GTK_WINDOW(w.win));
        gtk_side_set_state(state_of, &w);
        gtk_side_settle(w.win);
        GString* s = g_string_new(NULL);
        g_string_append_printf(s, "width %d handler %d\n", width, handler);
        gchar* state = state_of(&w);
        g_string_append(s, state);
        g_free(state);
        g_string_truncate(events, 0);
        gchar* label = g_strdup_printf("round %u build", round);
        drop_dump_noise();
        gtk_side_record(label, s->str);
        g_free(label);
        gint spread = gtk_side_pick(5);
        gint steps = 6 + gtk_side_pick(14);
        GPtrArray* charts = g_ptr_array_new();
        collect(w.charts, GTK_TYPE_DRAWING_AREA, charts);
        gint last_bar[2] = {0, 0};
        gboolean date_bar = FALSE; /* a bar of the dates chosen since the last hits */
        for (gint i = 0; i < steps; i++) {
            g_string_truncate(s, 0);
            gint what = gtk_side_pick(15);
            if (what == 12) what = 4; /* resets more often: after a bar chosen */
            if (what >= 13) what = 5; /* bars chosen more often */
            gboolean with_tips = FALSE;
            switch (what) {
            case 0:
            case 1:
            case 2: { /* hits */
                if (gtk_side_pick(3) == 0) spread = gtk_side_pick(5); /* the bars change unit */
                /* A date bar chosen: wider dates half the time (another unit under it) */
                if (date_bar && gtk_side_pick(2) == 0) spread = MIN(spread + 1 + gtk_side_pick(2), 4);
                date_bar = FALSE;
                gint n = gtk_side_pick(4) == 0 ? 0 : 1 + gtk_side_pick(60);
                GPtrArray* hits = g_ptr_array_new_with_free_func(free_hit);
                for (gint k = 0; k < n; k++) {
                    DeepHit* h = g_new0(DeepHit, 1);
                    h->path = g_strdup_printf("/f/%d", k);
                    h->is_dir = gtk_side_pick(8) == 0;
                    h->size = (guint64)a_size();
                    h->mtime = a_time(spread);
                    g_ptr_array_add(hits, h);
                }
                g_string_append_printf(s, "add %d spread %d", n, spread);
                CALL(deep_search_charts_add)(w.charts, hits);
                CALL(deep_search_charts_add)(w.charts, NULL);
                CALL(deep_search_charts_add)(NULL, hits);
                g_ptr_array_unref(hits);
                if (gtk_side_pick(4) != 0) {
                    g_string_append(s, " refresh");
                    CALL(deep_search_charts_refresh)(w.charts);
                    with_tips = TRUE;
                }
                break;
            }
            case 3:
                g_string_append(s, "refresh");
                CALL(deep_search_charts_refresh)(w.charts);
                CALL(deep_search_charts_refresh)(NULL);
                with_tips = TRUE;
                break;
            case 4:
                g_string_append(s, "reset");
                CALL(deep_search_charts_reset)(w.charts);
                CALL(deep_search_charts_reset)(NULL);
                break;
            case 5:
            case 6:
            case 7: { /* a bar activated */
                guint c = (guint)gtk_side_pick(2);
                /* Half the time the bar chosen last in this chart: taken off */
                gint n = gtk_side_pick(2) == 0 ? last_bar[c]
                         : gtk_side_pick(4) == 0 ? gtk_side_pick(30) : gtk_side_pick(6);
                last_bar[c] = n;
                gint times = gtk_side_pick(4) == 0 ? 2 : 1;
                g_string_append_printf(s, "bar %u %d x%d", c, n, times);
                for (gint t = 0; t < times && c < charts->len; t++) {
                    GtkWidget* chart = charts->pdata[c];
                    g_string_append_printf(s, " home %d", key(chart, GDK_KEY_Home));
                    for (gint k = 0; k < n; k++) key(chart, GDK_KEY_Right);
                    gboolean entered = key(chart, GDK_KEY_Return);
                    g_string_append_printf(s, " enter %d", entered);
                    if (entered && c == 1) date_bar = TRUE;
                    g_string_append_printf(s, " %s", events->str);
                }
                break;
            }
            case 8: { /* Show All */
                GPtrArray* buttons = g_ptr_array_new();
                collect(w.charts, GTK_TYPE_BUTTON, buttons);
                g_string_append_printf(s, "show all (%u buttons)", buttons->len);
                if (buttons->len > 0 && gtk_widget_get_visible(buttons->pdata[0])) {
                    g_signal_emit_by_name(buttons->pdata[0], "clicked");
                }
                g_ptr_array_free(buttons, TRUE);
                break;
            }
            case 9: {
                width = 300 + gtk_side_pick(1200);
                g_string_append_printf(s, "width %d", width);
                gtk_widget_set_size_request(w.charts, width, -1);
                gtk_window_set_default_size(GTK_WINDOW(w.win), width, 500);
                gtk_side_wait(w.win, 30);
                break;
            }
            case 10: {
                gboolean on = gtk_side_pick(2);
                g_string_append_printf(s, "layout handler %d", on);
                CALL(deep_search_charts_on_layout)(w.charts, on ? on_layout : NULL, NULL);
                CALL(deep_search_charts_on_layout)(NULL, on_layout, NULL);
                break;
            }
            default:
                g_string_append(s, "tips");
                with_tips = TRUE;
                break;
            }
            gtk_side_settle(w.win);
            g_string_append_c(s, '\n');
            state = state_of(&w);
            g_string_append(s, state);
            g_free(state);
            if (with_tips) {
                for (guint c = 0; c < charts->len; c++) {
                    g_string_append_printf(s, "tips %u:", c);
                    tips(charts->pdata[c], s);
                    g_string_append_c(s, '\n');
                }
            }
            g_string_truncate(events, 0);
            label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            drop_dump_noise();
            gtk_side_record(label, s->str);
            g_free(label);
        }
        g_ptr_array_free(charts, TRUE);
        g_string_free(s, TRUE);
        gtk_side_set_state(NULL, NULL);
        gtk_window_destroy(GTK_WINDOW(w.win));
        gtk_side_wait(NULL, 50);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "deep_search_charts", run);
}
