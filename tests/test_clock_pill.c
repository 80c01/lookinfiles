/* Unit tests of clock_pill (rust/lookin/src/clock/clock_pill.rs), with
 * LOOKIN_CLOCK_FROZEN (a fixed time, stopped timers): the time as the
 * settings say (24-hour, 12-hour, seconds; the icon when hidden), timer 1
 * from the settings, set_timer / set_expiry / set_display, the timers off,
 * the popover's pages and actions, a right click pausing. Needs a display:
 * skipped without one. */
#include "clock/clock_pill.h"
#include "display_test.h"

#include <string.h>

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

static GtkWidget* nth(GtkWidget* pill, gint n) {
    GtkWidget* b = gtk_widget_get_first_child(pill);
    for (gint i = 0; i < n && b != NULL; i++) b = gtk_widget_get_next_sibling(b);
    return b;
}

static GtkWidget* find_label_widget(GtkWidget* root) {
    if (GTK_IS_LABEL(root) && gtk_widget_get_visible(root) && gtk_label_get_text(GTK_LABEL(root))[0] != '\0') {
        return root;
    }
    for (GtkWidget* c = gtk_widget_get_first_child(root); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (GTK_IS_POPOVER(c)) continue;
        GtkWidget* found = find_label_widget(c);
        if (found != NULL) return found;
    }
    return NULL;
}

/* The text a button of the pill shows */
static const gchar* text_of(GtkWidget* button) {
    GtkWidget* label = find_label_widget(button);
    return label != NULL ? gtk_label_get_text(GTK_LABEL(label)) : NULL;
}

static GtkWidget* find_button(GtkWidget* root, const gchar* label) {
    if (GTK_IS_BUTTON(root) && g_strcmp0(gtk_button_get_label(GTK_BUTTON(root)), label) == 0) return root;
    for (GtkWidget* c = gtk_widget_get_first_child(root); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* found = find_button(c, label);
        if (found != NULL) return found;
    }
    return NULL;
}

static GtkWidget* popover_of(GtkWidget* button) {
    for (GtkWidget* c = gtk_widget_get_first_child(button); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (GTK_IS_POPOVER(c) && gtk_widget_get_visible(c)) return c;
    }
    return NULL;
}

static GtkWidget* find_stack(GtkWidget* root) {
    if (GTK_IS_STACK(root)) return root;
    for (GtkWidget* c = gtk_widget_get_first_child(root); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* found = find_stack(c);
        if (found != NULL) return found;
    }
    return NULL;
}

static GtkWidget* visible_page(GtkWidget* popover) {
    GtkWidget* stack = find_stack(popover);
    return stack != NULL ? gtk_stack_get_visible_child(GTK_STACK(stack)) : NULL;
}

static Settings settings(gboolean shown, gboolean h12, gboolean seconds, gboolean timers, gint minutes) {
    Settings s;
    settings_defaults(&s);
    s.clock_shown = shown;
    s.clock_12h = h12;
    s.clock_seconds = seconds;
    s.timers_shown = timers;
    s.timer_minutes = minutes;
    s.timer_expiry = SETTINGS_EXPIRY_RESTART;
    return s;
}

static void test_clock(void) {
    if (no_display()) return;
    Settings s = settings(TRUE, FALSE, FALSE, FALSE, 0);
    GtkWidget* pill = clock_pill_new(&s);
    GtkWidget* win = display_test_window(pill);
    GtkWidget* clock = nth(pill, 0);
    /* Timers off: nothing shown until set_display (the top bar calls it) */
    clock_pill_set_display(pill, &s);
    g_assert_cmpstr(text_of(clock), ==, "12:00");
    g_assert_true(gtk_widget_get_visible(clock));
    s = settings(TRUE, FALSE, TRUE, FALSE, 0);
    clock_pill_set_display(pill, &s);
    g_assert_cmpstr(text_of(clock), ==, "12:00:00");
    s = settings(TRUE, TRUE, FALSE, FALSE, 0);
    clock_pill_set_display(pill, &s);
    g_assert_true(g_str_has_prefix(text_of(clock), "12:00"));
    /* Hidden, no timers: nothing shows */
    s = settings(FALSE, FALSE, FALSE, FALSE, 0);
    clock_pill_set_display(pill, &s);
    g_assert_false(gtk_widget_get_visible(clock));
    /* Hidden, timers on but none running: the icon */
    s = settings(FALSE, FALSE, FALSE, TRUE, 0);
    clock_pill_set_display(pill, &s);
    g_assert_true(gtk_widget_get_visible(clock));
    g_assert_true(g_str_has_suffix(gtk_widget_get_tooltip_text(clock), "Click: Timers"));
    /* A timer running: the clock goes */
    clock_pill_set_timer(pill, 5);
    g_assert_false(gtk_widget_get_visible(clock));
    gtk_window_destroy(GTK_WINDOW(win));
    spin(30);
}

static void test_timers(void) {
    if (no_display()) return;
    Settings s = settings(TRUE, FALSE, FALSE, TRUE, 25);
    GtkWidget* pill = clock_pill_new(&s);
    GtkWidget* win = display_test_window(pill);
    GtkWidget* t1 = nth(pill, 1);
    g_assert_true(gtk_widget_get_visible(t1));
    g_assert_cmpstr(text_of(t1), ==, "25:00");
    g_assert_cmpint(gtk_label_get_width_chars(GTK_LABEL(find_label_widget(t1))), ==, 5);
    g_assert_false(gtk_widget_get_visible(nth(pill, 2)));
    g_assert_true(strstr(gtk_widget_get_tooltip_text(t1), "25:00 left of 25:00") != NULL);
    g_assert_true(strstr(gtk_widget_get_tooltip_text(t1), "Cycle 1") != NULL);
    clock_pill_set_timer(pill, 120);
    g_assert_cmpstr(text_of(t1), ==, "2:00:00");
    clock_pill_set_expiry(pill, SETTINGS_EXPIRY_COUNT_ON);
    g_assert_cmpint(gtk_label_get_width_chars(GTK_LABEL(find_label_widget(t1))), ==, 8);
    g_assert_true(strstr(gtk_widget_get_tooltip_text(t1), "Counts on below 0:00") != NULL);
    clock_pill_set_expiry(pill, SETTINGS_EXPIRY_STOP);
    g_assert_true(strstr(gtk_widget_get_tooltip_text(t1), "Stops at 0:00") != NULL);
    clock_pill_set_timer(pill, 0);
    g_assert_false(gtk_widget_get_visible(t1));
    /* Timers off: set_timer does nothing; on again: timer 1 starts */
    s = settings(TRUE, FALSE, FALSE, FALSE, 10);
    clock_pill_set_display(pill, &s);
    clock_pill_set_timer(pill, 15);
    g_assert_false(gtk_widget_get_visible(t1));
    s = settings(TRUE, FALSE, FALSE, TRUE, 10);
    clock_pill_set_display(pill, &s);
    g_assert_true(gtk_widget_get_visible(t1));
    g_assert_cmpstr(text_of(t1), ==, "10:00");
    /* NULL is refused quietly */
    clock_pill_set_timer(NULL, 3);
    clock_pill_set_expiry(NULL, SETTINGS_EXPIRY_STOP);
    clock_pill_set_display(NULL, &s);
    gtk_window_destroy(GTK_WINDOW(win));
    spin(30);
}

static void test_popover(void) {
    if (no_display()) return;
    Settings s = settings(TRUE, FALSE, FALSE, TRUE, 5);
    GtkWidget* pill = clock_pill_new(&s);
    GtkWidget* win = display_test_window(pill);
    GtkWidget* t1 = nth(pill, 1);
    g_signal_emit_by_name(t1, "clicked");
    spin(50);
    GtkWidget* popover = popover_of(t1);
    g_assert_nonnull(popover);
    GtkWidget* page = visible_page(popover);
    g_assert_nonnull(page);
    /* Frozen: a timer is paused */
    GtkWidget* status = find_label_widget(page);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(status)), ==, "5:00 — paused");
    g_assert_nonnull(find_button(page, "_Resume"));
    /* A preset: timer 1 restarts with it, the popover closes */
    g_signal_emit_by_name(find_button(page, "15 min"), "clicked");
    spin(50);
    g_assert_cmpstr(text_of(t1), ==, "15:00");
    g_assert_null(popover_of(t1));
    /* The clock opens timer 1's page too; Off hides the timer */
    g_signal_emit_by_name(nth(pill, 0), "clicked");
    spin(50);
    popover = popover_of(nth(pill, 0));
    g_assert_nonnull(popover);
    page = visible_page(popover);
    GtkWidget* stop = find_button(page, "Stop");
    gtk_toggle_button_set_active(GTK_TOGGLE_BUTTON(stop), TRUE);
    g_assert_true(strstr(gtk_widget_get_tooltip_text(t1), "Stops at 0:00") != NULL);
    g_signal_emit_by_name(find_button(page, "_Off"), "clicked");
    spin(50);
    g_assert_false(gtk_widget_get_visible(t1));
    /* A time of day: wrong, then right */
    g_signal_emit_by_name(nth(pill, 0), "clicked");
    spin(50);
    popover = popover_of(nth(pill, 0));
    page = visible_page(popover);
    GtkWidget* entry = NULL;
    for (GtkWidget* row = gtk_widget_get_first_child(page); row != NULL; row = gtk_widget_get_next_sibling(row)) {
        GtkWidget* c = gtk_widget_get_first_child(row);
        if (c != NULL && GTK_IS_ENTRY(c)) entry = c;
    }
    g_assert_nonnull(entry);
    gtk_editable_set_text(GTK_EDITABLE(entry), "nonsense");
    g_signal_emit_by_name(find_button(page, "_Until"), "clicked");
    g_assert_true(gtk_widget_has_css_class(entry, "error"));
    gtk_editable_set_text(GTK_EDITABLE(entry), "14:30");
    g_assert_false(gtk_widget_has_css_class(entry, "error"));
    g_signal_emit_by_name(entry, "activate");
    spin(50);
    g_assert_true(gtk_widget_get_visible(t1));
    g_assert_true(strstr(gtk_widget_get_tooltip_text(t1), "until 14:30") != NULL);
    /* Timer 2 started from its page; a click on it opens its page */
    g_signal_emit_by_name(t1, "clicked");
    spin(50);
    popover = popover_of(t1);
    GtkWidget* stack = find_stack(popover);
    gtk_stack_set_visible_child_name(GTK_STACK(stack), "timer2");
    g_signal_emit_by_name(find_button(gtk_stack_get_visible_child(GTK_STACK(stack)), "25 min"), "clicked");
    spin(50);
    GtkWidget* t2 = nth(pill, 2);
    g_assert_true(gtk_widget_get_visible(t2));
    g_assert_cmpstr(text_of(t2), ==, "25:00");
    g_signal_emit_by_name(t2, "clicked");
    spin(50);
    stack = find_stack(popover_of(t2));
    g_assert_cmpstr(gtk_stack_get_visible_child_name(GTK_STACK(stack)), ==, "timer2");
    gtk_popover_popdown(GTK_POPOVER(popover_of(t2)));
    spin(50); /* unparented at idle */
    gtk_window_destroy(GTK_WINDOW(win));
    spin(30);
}

static void test_right_click(void) {
    if (no_display()) return;
    Settings s = settings(TRUE, FALSE, FALSE, TRUE, 5);
    GtkWidget* pill = clock_pill_new(&s);
    GtkWidget* win = display_test_window(pill);
    GtkWidget* t1 = nth(pill, 1);
    GListModel* list = gtk_widget_observe_controllers(t1);
    GtkEventController* right = NULL;
    for (guint i = 0; i < g_list_model_get_n_items(list); i++) {
        GtkEventController* c = g_list_model_get_item(list, i);
        if (GTK_IS_GESTURE_CLICK(c) && gtk_gesture_single_get_button(GTK_GESTURE_SINGLE(c)) == GDK_BUTTON_SECONDARY) right = c;
        g_object_unref(c);
    }
    g_object_unref(list);
    g_assert_nonnull(right);
    g_assert_cmpuint(gtk_gesture_single_get_button(GTK_GESTURE_SINGLE(right)), ==, GDK_BUTTON_SECONDARY);
    g_assert_true(strstr(gtk_widget_get_tooltip_text(t1), "paused") != NULL);
    g_signal_emit_by_name(right, "pressed", 1, 2.0, 2.0);
    g_assert_true(strstr(gtk_widget_get_tooltip_text(t1), "paused") == NULL);
    g_signal_emit_by_name(right, "pressed", 1, 2.0, 2.0);
    g_assert_true(strstr(gtk_widget_get_tooltip_text(t1), "paused") != NULL);
    gtk_window_destroy(GTK_WINDOW(win));
    spin(30);
}

int main(int argc, char** argv) {
    g_setenv("LOOKIN_CLOCK_FROZEN", "1", TRUE);
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/clock_pill/clock", test_clock);
    g_test_add_func("/clock_pill/timers", test_timers);
    g_test_add_func("/clock_pill/popover", test_popover);
    g_test_add_func("/clock_pill/right_click", test_right_click);
    return g_test_run();
}
