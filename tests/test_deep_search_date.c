/* Unit tests of deep_search_date (rust/lookin/src/search/deep_search_date.rs):
 * the calendar button (icon, tooltip, popover with a calendar and a clear
 * button); shown, the calendar goes to the entry's date, else today; a day
 * of the month shown written as YYYY-MM-DD and the popover closed; a day
 * of another month only moves the calendar; the arrows; Clear empties the
 * entry. Needs a display: skipped without one. */
#include "search/deep_search_date.h"
#include "display_test.h"

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

static gboolean has_text(GtkWidget* w, const gchar* text) {
    if (GTK_IS_LABEL(w) && g_strcmp0(gtk_label_get_text(GTK_LABEL(w)), text) == 0) return TRUE;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (has_text(c, text)) return TRUE;
    }
    return FALSE;
}

typedef struct {
    GtkWidget* win;
    GtkWidget* entry;
    GtkWidget* button;
    GtkPopover* popover;
    GtkCalendar* cal;
    GtkWidget* clear;
} World;

static World world_new(const gchar* text) {
    World w;
    GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    w.entry = gtk_entry_new();
    gtk_editable_set_text(GTK_EDITABLE(w.entry), text);
    w.button = deep_search_calendar_button(w.entry);
    gtk_box_append(GTK_BOX(box), w.entry);
    gtk_box_append(GTK_BOX(box), w.button);
    w.win = display_test_window(box);
    w.popover = gtk_menu_button_get_popover(GTK_MENU_BUTTON(w.button));
    GtkWidget* inner = gtk_popover_get_child(w.popover);
    w.cal = GTK_CALENDAR(gtk_widget_get_first_child(inner));
    w.clear = gtk_widget_get_last_child(inner);
    return w;
}

static void world_free(World* w) {
    gtk_menu_button_popdown(GTK_MENU_BUTTON(w->button));
    spin(30);
    gtk_window_destroy(GTK_WINDOW(w->win));
    spin(30);
}

static gchar* cal_date(GtkCalendar* cal) {
    GDateTime* t = gtk_calendar_get_date(cal);
    gchar* s = g_date_time_format(t, "%Y-%m-%d");
    g_date_time_unref(t);
    return s;
}

static void pick(GtkCalendar* cal, gint y, gint m, gint d) {
    GDateTime* t = g_date_time_new_local(y, m, d, 0, 0, 0);
    gtk_calendar_select_day(cal, t);
    g_date_time_unref(t);
}

static void test_build(void) {
    if (no_display()) return;
    World w = world_new("");
    g_assert_true(GTK_IS_MENU_BUTTON(w.button));
    g_assert_cmpstr(gtk_widget_get_tooltip_text(w.button), ==, "Pick a Day");
    g_assert_false(gtk_menu_button_get_has_frame(GTK_MENU_BUTTON(w.button)));
    g_assert_false(gtk_widget_get_focus_on_click(w.button));
    g_assert_true(GTK_IS_CALENDAR(w.cal));
    g_assert_true(GTK_IS_BUTTON(w.clear));
    g_assert_cmpint(gtk_widget_get_halign(w.clear), ==, GTK_ALIGN_END);
    g_assert_true(has_text(w.clear, "Clear the Date"));
    world_free(&w);
}

static void test_shown_on_date(void) {
    if (no_display()) return;
    World w = world_new("2021-07-04");
    gtk_menu_button_popup(GTK_MENU_BUTTON(w.button));
    spin(30);
    g_assert_true(gtk_widget_get_visible(GTK_WIDGET(w.popover)));
    gchar* d = cal_date(w.cal);
    g_assert_cmpstr(d, ==, "2021-07-04");
    g_free(d);
    /* Shown on the date: the entry unchanged */
    g_assert_cmpstr(gtk_editable_get_text(GTK_EDITABLE(w.entry)), ==, "2021-07-04");
    /* A day of that month: written, the popover closed */
    pick(w.cal, 2021, 7, 19);
    spin(30);
    g_assert_cmpstr(gtk_editable_get_text(GTK_EDITABLE(w.entry)), ==, "2021-07-19");
    g_assert_false(gtk_widget_get_visible(GTK_WIDGET(w.popover)));
    world_free(&w);
}

static void test_today(void) {
    if (no_display()) return;
    /* Shown on a date first, so that the calendar is elsewhere */
    World w = world_new("2021-07-04");
    gtk_menu_button_popup(GTK_MENU_BUTTON(w.button));
    spin(30);
    gtk_menu_button_popdown(GTK_MENU_BUTTON(w.button));
    spin(30);
    gtk_editable_set_text(GTK_EDITABLE(w.entry), "not a date");
    GDateTime* now = g_date_time_new_now_local();
    gchar* today = g_date_time_format(now, "%Y-%m-%d");
    g_date_time_unref(now);
    gtk_menu_button_popup(GTK_MENU_BUTTON(w.button));
    spin(30);
    gchar* d = cal_date(w.cal);
    g_assert_cmpstr(d, ==, today);
    g_free(d);
    g_free(today);
    g_assert_cmpstr(gtk_editable_get_text(GTK_EDITABLE(w.entry)), ==, "not a date");
    world_free(&w);
}

static void test_other_month(void) {
    if (no_display()) return;
    World w = world_new("2020-02-10");
    gtk_menu_button_popup(GTK_MENU_BUTTON(w.button));
    spin(30);
    /* A day of the next month (clicked in the grid): the calendar moves, nothing written */
    pick(w.cal, 2020, 3, 2);
    spin(30);
    g_assert_cmpstr(gtk_editable_get_text(GTK_EDITABLE(w.entry)), ==, "2020-02-10");
    g_assert_true(gtk_widget_get_visible(GTK_WIDGET(w.popover)));
    /* Then a day of that month: written */
    pick(w.cal, 2020, 3, 5);
    spin(30);
    g_assert_cmpstr(gtk_editable_get_text(GTK_EDITABLE(w.entry)), ==, "2020-03-05");
    g_assert_false(gtk_widget_get_visible(GTK_WIDGET(w.popover)));
    world_free(&w);
}

static void collect_buttons(GtkWidget* w, GPtrArray* out) {
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (GTK_IS_BUTTON(c)) g_ptr_array_add(out, c);
        else collect_buttons(c, out);
    }
}

static void test_arrows(void) {
    if (no_display()) return;
    World w = world_new("2022-05-10");
    gtk_menu_button_popup(GTK_MENU_BUTTON(w.button));
    spin(30);
    GPtrArray* arrows = g_ptr_array_new();
    collect_buttons(GTK_WIDGET(w.cal), arrows);
    g_assert_cmpuint(arrows->len, ==, 4);
    /* Each arrow moves the calendar, nothing written */
    for (guint i = 0; i < arrows->len; i++) {
        gchar* before = cal_date(w.cal);
        g_signal_emit_by_name(arrows->pdata[i], "clicked");
        gchar* after = cal_date(w.cal);
        g_assert_cmpstr(before, !=, after);
        g_free(before);
        g_free(after);
        g_assert_cmpstr(gtk_editable_get_text(GTK_EDITABLE(w.entry)), ==, "2022-05-10");
    }
    /* An arrow, then a day of the month it moved to: written */
    g_signal_emit_by_name(arrows->pdata[arrows->len - 1], "clicked");
    GDateTime* t = gtk_calendar_get_date(w.cal);
    gint y = g_date_time_get_year(t), m = g_date_time_get_month(t);
    g_date_time_unref(t);
    pick(w.cal, y, m, 3);
    spin(20);
    gchar* want = g_strdup_printf("%04d-%02d-03", y, m);
    g_assert_cmpstr(gtk_editable_get_text(GTK_EDITABLE(w.entry)), ==, want);
    g_free(want);
    g_ptr_array_free(arrows, TRUE);
    world_free(&w);
}

static void test_clear(void) {
    if (no_display()) return;
    World w = world_new("2024-01-31");
    gtk_menu_button_popup(GTK_MENU_BUTTON(w.button));
    spin(30);
    g_signal_emit_by_name(w.clear, "clicked");
    spin(30);
    g_assert_cmpstr(gtk_editable_get_text(GTK_EDITABLE(w.entry)), ==, "");
    g_assert_false(gtk_widget_get_visible(GTK_WIDGET(w.popover)));
    world_free(&w);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/deep_search_date/build", test_build);
    g_test_add_func("/deep_search_date/shown_on_date", test_shown_on_date);
    g_test_add_func("/deep_search_date/today", test_today);
    g_test_add_func("/deep_search_date/other_month", test_other_month);
    g_test_add_func("/deep_search_date/arrows", test_arrows);
    g_test_add_func("/deep_search_date/clear", test_clear);
    return g_test_run();
}
