/* Unit tests of git_stats_charts (rust/lookin/src/git/git_stats_charts.rs):
 * the three charts' heights and class, their tooltips (on a day square,
 * on a punch card cell only with statistics, on a bar and not under the
 * bars, never for the keyboard), the bars of months and of years drawn,
 * calls on NULL and on another widget. Needs a display: skipped without
 * one. */
#include "git/git_stats_charts.h"
#include "display_test.h"

static gboolean tip_at(GtkWidget* chart, gint x, gint y, gboolean keyboard) {
    GtkTooltip* tooltip = g_object_new(GTK_TYPE_TOOLTIP, NULL);
    gboolean shown = FALSE;
    g_signal_emit_by_name(chart, "query-tooltip", x, y, keyboard, tooltip, &shown);
    g_object_unref(tooltip);
    return shown;
}

static gint painted(GtkWidget* w) {
    cairo_surface_t* s = display_test_render(w);
    gint n = display_test_painted(s);
    cairo_surface_destroy(s);
    return n;
}

static void test_charts(void) {
    if (no_display()) return;
    GtkWidget* box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_widget_set_size_request(box, 900, -1);
    GtkWidget* cal = git_stats_chart_new(GIT_CHART_CALENDAR);
    GtkWidget* punch = git_stats_chart_new(GIT_CHART_PUNCH);
    GtkWidget* months = git_stats_chart_new(GIT_CHART_MONTHS);
    gtk_box_append(GTK_BOX(box), cal);
    gtk_box_append(GTK_BOX(box), punch);
    gtk_box_append(GTK_BOX(box), months);
    g_assert_cmpint(gtk_drawing_area_get_content_height(GTK_DRAWING_AREA(cal)), ==, 18 + 7 * 16);
    g_assert_cmpint(gtk_drawing_area_get_content_height(GTK_DRAWING_AREA(punch)), ==, 18 + 7 * 22);
    g_assert_cmpint(gtk_drawing_area_get_content_height(GTK_DRAWING_AREA(months)), ==, 110 + 18);
    g_assert_true(gtk_widget_has_css_class(cal, "git-chart"));
    g_assert_true(gtk_widget_get_has_tooltip(punch));
    GtkWidget* win = display_test_window(box);

    /* Empty: the calendar's squares have tooltips, the punch card and the
     * bars none */
    gint empty_months = painted(months);
    gint w = gtk_widget_get_width(cal);
    g_assert_true(tip_at(cal, w - 30, 30, FALSE));
    g_assert_false(tip_at(cal, w - 30, 30, TRUE));
    g_assert_false(tip_at(cal, 2, 2, FALSE));
    g_assert_false(tip_at(punch, w / 2, 60, FALSE));
    g_assert_false(tip_at(months, 5, 50, FALSE));

    GitStats* st = git_stats_new();
    gint64 now = g_get_real_time() / G_USEC_PER_SEC;
    for (gint i = 0; i < 30; i++) git_stats_add(st, now - i * 86400 * 7, 60, i % 3 ? "Ann" : "Bob");
    git_stats_finish(st);
    git_stats_chart_set(cal, st);
    git_stats_chart_set(punch, st);
    git_stats_chart_set(months, st);
    g_assert_true(tip_at(punch, w / 2, 60, FALSE));
    g_assert_true(tip_at(months, 5, 50, FALSE));
    g_assert_false(tip_at(months, 5, 115, FALSE)); /* under the bars */
    g_assert_false(tip_at(months, w - 2, 50, FALSE)); /* past the last bar (narrow slots on the left) */
    g_assert_cmpint(painted(months), >, empty_months);

    /* Twelve years: a bar per year */
    GitStats* years = git_stats_new();
    for (gint i = 0; i < 12; i++) git_stats_add(years, now - (gint64)i * 365 * 86400, 0, "Ann");
    git_stats_finish(years);
    git_stats_chart_set(months, years);
    g_assert_true(tip_at(months, 5, 50, FALSE));
    g_assert_true(tip_at(months, 28 * 11 + 5, 50, FALSE)); /* 12 years spanned: 12 bars of 28 */
    g_assert_false(tip_at(months, 28 * 12 + 5, 50, FALSE));

    git_stats_chart_set(NULL, st);
    GtkWidget* other = gtk_label_new("x");
    g_object_ref_sink(other);
    git_stats_chart_set(other, st);
    g_object_unref(other);
    git_stats_chart_set(cal, NULL);
    git_stats_chart_set(punch, NULL);
    git_stats_chart_set(months, NULL);
    g_assert_false(tip_at(punch, w / 2, 60, FALSE));
    g_assert_cmpint(painted(months), ==, empty_months);
    git_stats_free(st);
    git_stats_free(years);
    gtk_window_destroy(GTK_WINDOW(win));
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/git_stats_charts/charts", test_charts);
    return g_test_run();
}
