/* Differential test of git_stats_charts (tools/rust_difftest.sh
 * src/git/git_stats_charts.c, EXTRA_LDFLAGS=-Wl,--wrap=gtk_tooltip_set_text),
 * on the frame of gtk_side.h and disk_usage_side.h (the tooltips' text).
 *
 * Each round: the three charts (calendar, punch card, months) in a window
 * of random size, and random statistics made with git_stats_add(): commits
 * over the last year (some days with many), over a few months, about
 * five years (narrow bars) or many years (bars per year past six years),
 * time zones east and west, a few or many authors; none; the local time
 * zone (TZ) changed each round (the calendar's today); a few recent days
 * with 1, 2, 4 or 8 commits (the edges of the colour steps). Random
 * steps: statistics set on a chart (new ones, the same, NULL), the window
 * resized (sometimes so that the bars of months are 5 to 9 pixels wide),
 * the tooltips asked at random points and on a grid (keyboard ones too, a
 * row just above the axis of the months), calls on NULL and on a widget
 * that is not a chart. Compared after each step: the widget tree,
 * what each chart draws (widget_dump_render), the tooltips; every message
 * logged. The commits are dated from the start of the day (UTC) on both
 * sides; each reads today at its own time (a run across midnight would
 * differ).
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "git/git_stats_charts.h"
#include "disk_usage_side.h"

#include <time.h>

GtkWidget* c_git_stats_chart_new(GitChartKind kind);
void c_git_stats_chart_set(GtkWidget* chart, const GitStats* stats);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)
#define STATS 3

static const gchar* const AUTHORS[] = {"Ann", "Bob", "Chloé", "日本", "", "x y z"};

/* Statistics drawn at random, finished */
static GitStats* random_stats(gint64 now) {
    GitStats* st = git_stats_new();
    gint kind = gtk_side_pick(5);
    gint n = kind == 0 ? 0 : gtk_side_pick(3) == 0 ? 1 + gtk_side_pick(5) : gtk_side_pick(800);
    gint64 span = kind == 1   ? 365LL * 86400
                  : kind == 2 ? 120LL * 86400
                  : kind == 3 ? 5LL * 365 * 86400 /* about 60 months: narrow bars */
                              : 12LL * 365 * 86400;
    for (gint i = 0; i < n; i++) {
        gint64 t = now - (gint64)(g_rand_double(gtk_side_rnd) * (gdouble)span);
        if (gtk_side_pick(5) == 0) t = now - (gint64)gtk_side_pick(20) * 86400; /* busy recent days */
        gint offset = (gtk_side_pick(27) - 12) * 60 + (gtk_side_pick(4) == 0 ? 30 : 0);
        gchar* author = gtk_side_pick(10) == 0 ? g_strdup_printf("author %d", gtk_side_pick(40))
                                               : g_strdup(GTK_SIDE_SOME(AUTHORS));
        git_stats_add(st, t, offset, author);
        g_free(author);
    }
    if (gtk_side_pick(4) == 0) {
        /* a few days of the last weeks with 1, 2, 4 or 8 commits: the
         * colour steps' edges (a quarter, a half of the busiest day) */
        for (gint d = gtk_side_pick(6); d >= 0; d--) {
            gint64 day = now - (gint64)gtk_side_pick(60) * 86400 + 43200;
            for (gint i = 1 << gtk_side_pick(4); i > 0; i--) git_stats_add(st, day + i, 0, "Ann");
        }
    }
    git_stats_finish(st);
    return st;
}

typedef struct {
    GtkWidget* win;
    GtkWidget* charts[3];
    GitStats* stats[STATS];
} World;

static void record(World* w, const gchar* label, GString* s) {
    for (gint i = 0; i < 3; i++) {
        gchar* d = widget_dump(w->charts[i]);
        gchar* r = widget_dump_render(w->charts[i]);
        g_string_append_printf(s, "chart %d: %s%s\n", i, d, r);
        g_free(r);
        g_free(d);
    }
    gtk_side_record(label, s->str);
    g_string_truncate(s, 0);
}

static void run(guint rounds) {
    /* The commits' times from the start of this day (UTC): the same on
     * both sides, whenever each runs (but across midnight) */
    gint64 now = g_get_real_time() / G_USEC_PER_SEC / 86400 * 86400;
    for (guint round = 0; round < rounds; round++) {
        World w = {0};
        /* The local time zone: the day of "today" in the calendar */
        static const gchar* const TZS[] = {"UTC", "Asia/Tokyo", "America/New_York", "Asia/Kolkata", "Pacific/Kiritimati",
                                           "Pacific/Pago_Pago"};
        g_setenv("TZ", GTK_SIDE_SOME(TZS), TRUE);
        tzset();
        for (gint i = 0; i < STATS; i++) w.stats[i] = random_stats(now - gtk_side_pick(3600));
        w.win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(w.win), gtk_side_pick(3) == 0 ? 300 + gtk_side_pick(250) : 150 + gtk_side_pick(1000),
                                    300 + gtk_side_pick(300));
        GtkWidget* holder = gtk_box_new(GTK_ORIENTATION_VERTICAL, 4);
        gtk_widget_set_can_target(holder, FALSE);
        for (gint i = 0; i < 3; i++) {
            w.charts[i] = CALL(git_stats_chart_new)((GitChartKind)i);
            gtk_box_append(GTK_BOX(holder), w.charts[i]);
        }
        gtk_window_set_child(GTK_WINDOW(w.win), holder);
        gtk_window_present(GTK_WINDOW(w.win));
        gtk_side_wait(w.win, 100);
        GString* s = g_string_new("build\n");
        gchar* label = g_strdup_printf("round %u build", round);
        record(&w, label, s);
        g_free(label);
        gint steps = 4 + gtk_side_pick(10);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(9);
            gint k = gtk_side_pick(3);
            g_string_append_printf(s, "step %d on %d: ", what, k);
            switch (what) {
            case 0:
            case 1:
            case 2: {
                gint j = gtk_side_pick(STATS + 1);
                g_string_append_printf(s, "set %d", j);
                CALL(git_stats_chart_set)(w.charts[k], j < STATS ? w.stats[j] : NULL);
                break;
            }
            case 3: {
                gint ww = 100 + gtk_side_pick(1200), hh = 300 + gtk_side_pick(300);
                gint j = gtk_side_pick(STATS);
                guint n = w.stats[j]->months->len;
                if (gtk_side_pick(2) == 0 && n > 0 && n <= 72) {
                    /* the months chart on stats j, its bars 5 to 9 pixels
                     * wide (the gap between bars from 6) */
                    ww = (gint)n * (5 + gtk_side_pick(5)) + gtk_side_pick((gint)n);
                    g_string_append_printf(s, "months on %d, ", j);
                    CALL(git_stats_chart_set)(w.charts[2], w.stats[j]);
                }
                g_string_append_printf(s, "resize %dx%d", ww, hh);
                gtk_window_set_default_size(GTK_WINDOW(w.win), ww, hh);
                gtk_side_wait(w.win, 80);
                break;
            }
            case 4:
            case 5: { /* tooltips at random points */
                GtkWidget* c = w.charts[k];
                gint width = gtk_widget_get_width(c), height = gtk_widget_get_height(c);
                g_string_append(s, "tooltips\n");
                for (gint j = 0; j < 12; j++) {
                    gint x = gtk_side_pick(width + 20) - 5, y = gtk_side_pick(height + 20) - 5;
                    du_query_tooltip(c, x, y, gtk_side_pick(8) == 0, s);
                }
                break;
            }
            case 6: { /* a grid of tooltips */
                GtkWidget* c = w.charts[k];
                gint width = gtk_widget_get_width(c), height = gtk_widget_get_height(c);
                gint step = 7 + gtk_side_pick(10);
                g_string_append_printf(s, "grid %d\n", step);
                for (gint y = 0; y < height; y += step) {
                    for (gint x = 0; x < width; x += step) du_query_tooltip(c, x, y, FALSE, s);
                }
                /* and a row just above the axis of the months */
                gint y = 100 + gtk_side_pick(10);
                for (gint x = 0; x < width; x += step) du_query_tooltip(c, x, y, FALSE, s);
                break;
            }
            case 7: {
                g_string_append(s, "on NULL and a label");
                CALL(git_stats_chart_set)(NULL, w.stats[0]);
                GtkWidget* other = gtk_label_new("x");
                g_object_ref_sink(other);
                CALL(git_stats_chart_set)(other, w.stats[0]);
                g_object_unref(other);
                break;
            }
            default:
                g_string_append(s, "nothing");
                break;
            }
            gtk_side_wait(w.win, 30);
            g_string_append_c(s, '\n');
            label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            record(&w, label, s);
            g_free(label);
        }
        g_string_free(s, TRUE);
        gtk_window_destroy(GTK_WINDOW(w.win));
        gtk_side_wait(NULL, 30);
        for (gint i = 0; i < STATS; i++) git_stats_free(w.stats[i]);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "git_stats_charts", run);
}
