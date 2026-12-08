/* Unit tests of sysmon_indicator (rust/lookin/src/sysmon/sysmon_indicator.rs):
 * the pill built (classes, tooltip, "–" before a reading, shown where /proc
 * is), a reading after the 2 s tick (frozen: none), a click opening the
 * System Monitor tab and a second one closing it, sync lighting the pill
 * while the tab is open. Needs a display: skipped without one. */
#include "sysmon/sysmon_indicator.h"
#include "sysmon/sysmon_tab.h"
#include "core/sysstat_host.h"
#include "display_test.h"

#include <string.h>

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

static GtkWidget* value_label(GtkWidget* ind) {
    GtkWidget* box = gtk_button_get_child(GTK_BUTTON(ind));
    return gtk_widget_get_last_child(box);
}

static void test_built(void) {
    if (no_display()) return;
    g_setenv("LOOKIN_SYSMON_FROZEN", "1", TRUE);
    AppData* app = g_new0(AppData, 1);
    GtkWidget* ind = sysmon_indicator_new(app);
    g_object_ref_sink(ind);
    g_assert_true(gtk_widget_has_css_class(ind, "status-pill"));
    g_assert_true(gtk_widget_has_css_class(ind, "sysmon-indicator"));
    g_assert_false(gtk_widget_get_focusable(ind));
    g_assert_cmpint(gtk_widget_get_visible(ind), ==, sysstat_host_available());
    GtkWidget* value = value_label(ind);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(value)), ==, "–");
    g_assert_true(gtk_widget_has_css_class(value, "sysmon-indicator-value"));
    g_assert_cmpint(gtk_label_get_width_chars(GTK_LABEL(value)), ==, 4);
    g_assert_cmpstr(gtk_widget_get_tooltip_text(ind), ==, "System Monitor: CPU, memory, disks, network and processes");
    /* Frozen: nothing read */
    spin(2200);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(value)), ==, "–");
    sysmon_indicator_sync(NULL, app);
    g_object_unref(ind);
    g_free(app);
}

static void test_reading(void) {
    if (no_display()) return;
    if (!sysstat_host_available()) {
        g_test_skip("no /proc");
        return;
    }
    g_unsetenv("LOOKIN_SYSMON_FROZEN");
    AppData* app = g_new0(AppData, 1);
    GtkWidget* ind = sysmon_indicator_new(app);
    g_object_ref_sink(ind);
    GtkWidget* value = value_label(ind);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(value)), ==, "–");
    /* The first reading, 2 s after it is made (later on a loaded machine) */
    gint64 end = g_get_monotonic_time() + 6 * G_USEC_PER_SEC;
    while (!g_str_has_suffix(gtk_label_get_text(GTK_LABEL(value)), "%") && g_get_monotonic_time() < end) spin(50);
    g_assert_true(g_str_has_suffix(gtk_label_get_text(GTK_LABEL(value)), "%"));
    const gchar* tip = gtk_widget_get_tooltip_text(ind);
    g_assert_true(g_str_has_prefix(tip, "CPU "));
    g_assert_true(g_str_has_suffix(tip, "\nClick: System Monitor"));
    g_assert_nonnull(strstr(tip, " CPUs) · "));
    g_object_unref(ind); /* its timer goes with it */
    spin(2100);
    g_free(app);
}

static void test_click(void) {
    if (no_display()) return;
    g_setenv("LOOKIN_SYSMON_FROZEN", "1", TRUE);
    AppData* app = g_new0(AppData, 1);
    GtkWidget* outer = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    GtkWidget* ind = sysmon_indicator_new(app);
    gtk_box_append(GTK_BOX(outer), ind);
    app->notebook = gtk_notebook_new();
    gtk_widget_set_vexpand(app->notebook, TRUE);
    gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), gtk_label_new("preview"), gtk_label_new("Preview"));
    gtk_box_append(GTK_BOX(outer), app->notebook);
    GtkWidget* win = display_test_window(outer);
    app->window = GTK_WINDOW(win);
    sysmon_indicator_sync(ind, app);
    g_assert_false(gtk_widget_has_css_class(ind, "pill-active"));
    g_signal_emit_by_name(ind, "clicked");
    spin(100);
    g_assert_true(sysmon_tab_is_open(app));
    g_assert_cmpint(gtk_notebook_get_n_pages(GTK_NOTEBOOK(app->notebook)), ==, 2);
    sysmon_indicator_sync(ind, app);
    g_assert_true(gtk_widget_has_css_class(ind, "pill-active"));
    /* Shown: a click closes it */
    g_signal_emit_by_name(ind, "clicked");
    spin(100);
    g_assert_false(sysmon_tab_is_open(app));
    sysmon_indicator_sync(ind, app);
    g_assert_false(gtk_widget_has_css_class(ind, "pill-active"));
    /* Open but not shown: a click shows it */
    g_signal_emit_by_name(ind, "clicked");
    spin(100);
    gtk_notebook_set_current_page(GTK_NOTEBOOK(app->notebook), 0);
    spin(50);
    g_signal_emit_by_name(ind, "clicked");
    spin(100);
    g_assert_true(sysmon_tab_is_open(app));
    g_assert_cmpint(gtk_notebook_get_current_page(GTK_NOTEBOOK(app->notebook)), ==, 1);
    gtk_window_destroy(GTK_WINDOW(win));
    spin(50);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/sysmon_indicator/built", test_built);
    g_test_add_func("/sysmon_indicator/reading", test_reading);
    g_test_add_func("/sysmon_indicator/click", test_click);
    return g_test_run();
}
