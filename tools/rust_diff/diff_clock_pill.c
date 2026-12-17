/* Differential test of clock_pill (tools/rust_difftest.sh
 * src/clock/clock_pill.c), on the frame of gtk_side.h.
 *
 * Each round: LOOKIN_CLOCK_FROZEN set or not, animations on or off, random
 * [Clock] settings (time shown, 12-hour, seconds, timers on, minutes 0-90,
 * expiry), a pill in a window. Random steps: a click on the clock or a
 * timer (the popover opens on its page), a right click on a timer (pause),
 * in the open popover: another page, a preset, a duration typed and Start
 * (or Enter), a time of day typed (valid or not) and Until (or Enter), an
 * expiry action, Pause, Reset, Off, the popover closed; clock_pill_set_timer,
 * set_expiry, set_display with new settings (NULL pills too); a wait.
 * Compared after each step: the pill's widget tree with the popover (its
 * labels, classes, visibility, tooltips, sensitivity), the page shown, every message
 * logged. The time is the machine's, read by each side at its own moment:
 * outside frozen rounds (and in frozen rounds once a time of day is used or
 * a timer resumed), every digit of the texts (labels, tooltips) is made '#'.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "clock/clock_pill.h"
#include "gtk_side.h"

GtkWidget* c_clock_pill_new(const Settings* settings);
void c_clock_pill_set_timer(GtkWidget* pill, gint minutes);
void c_clock_pill_set_expiry(GtkWidget* pill, SettingsExpiry expiry);
void c_clock_pill_set_display(GtkWidget* pill, const Settings* settings);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

typedef struct {
    GtkWidget* win;
    GtkWidget* pill;
    gboolean mask; /* digits hidden */
} World;

static void random_settings(Settings* s) {
    settings_defaults(s);
    s->clock_shown = gtk_side_pick(4) != 0;
    s->clock_12h = gtk_side_pick(2);
    s->clock_seconds = gtk_side_pick(3) == 0;
    s->timers_shown = gtk_side_pick(5) != 0;
    s->timer_minutes = gtk_side_pick(4) == 0 ? 0 : 1 + gtk_side_pick(90);
    s->timer_expiry = (SettingsExpiry)gtk_side_pick(3);
}

static void describe(const Settings* s, GString* out) {
    g_string_append_printf(out, "shown %d 12h %d seconds %d timers %d minutes %d expiry %d", s->clock_shown,
                           s->clock_12h, s->clock_seconds, s->timers_shown, s->timer_minutes, s->timer_expiry);
}

static GtkWidget* popover_of(World* w);
static GtkWidget* find_type(GtkWidget* root, GType type);

static gchar* state_of(gpointer data) {
    World* w = data;
    gchar* tree = widget_dump(w->pill);
    GtkWidget* popover = popover_of(w);
    GtkWidget* stack = popover != NULL ? find_type(popover, GTK_TYPE_STACK) : NULL;
    gchar* dump = g_strdup_printf("%spage shown: %s\n", tree,
                                  stack != NULL ? gtk_stack_get_visible_child_name(GTK_STACK(stack)) : "(none)");
    g_free(tree);
    if (w->mask) { /* the texts only: label[...], tip[...] */
        gint depth = 0;
        for (gchar* p = dump; *p; p++) {
            if (*p == '[') depth++;
            else if (*p == ']' && depth > 0) depth--;
            else if (depth > 0 && g_ascii_isdigit(*p)) *p = '#';
        }
    }
    return dump;
}

/* The pill's open popover, else NULL */
static GtkWidget* popover_of(World* w) {
    for (GtkWidget* b = gtk_widget_get_first_child(w->pill); b != NULL; b = gtk_widget_get_next_sibling(b)) {
        for (GtkWidget* c = gtk_widget_get_first_child(b); c != NULL; c = gtk_widget_get_next_sibling(c)) {
            if (GTK_IS_POPOVER(c) && gtk_widget_get_visible(c)) return c;
        }
    }
    return NULL;
}

static GtkWidget* find_type(GtkWidget* root, GType type) {
    if (G_TYPE_CHECK_INSTANCE_TYPE(root, type)) return root;
    for (GtkWidget* c = gtk_widget_get_first_child(root); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* found = find_type(c, type);
        if (found != NULL) return found;
    }
    return NULL;
}

/* The button of label (or the n-th of a type) in the page shown */
static GtkWidget* find_label(GtkWidget* root, const gchar* label) {
    if (GTK_IS_BUTTON(root) && g_strcmp0(gtk_button_get_label(GTK_BUTTON(root)), label) == 0) return root;
    for (GtkWidget* c = gtk_widget_get_first_child(root); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* found = find_label(c, label);
        if (found != NULL) return found;
    }
    return NULL;
}

static GtkWidget* page_of(GtkWidget* popover) {
    GtkWidget* stack = find_type(popover, GTK_TYPE_STACK);
    return stack != NULL ? gtk_stack_get_visible_child(GTK_STACK(stack)) : NULL;
}

static GtkWidget* timer_button(World* w, gint k) {
    GtkWidget* b = gtk_widget_get_first_child(w->pill);
    for (gint i = 0; i <= k && b != NULL; i++) b = gtk_widget_get_next_sibling(b);
    return b;
}

static void right_click(GtkWidget* button) {
    GListModel* list = gtk_widget_observe_controllers(button);
    for (guint i = 0; i < g_list_model_get_n_items(list); i++) {
        GtkEventController* c = g_list_model_get_item(list, i);
        if (GTK_IS_GESTURE_CLICK(c) && gtk_gesture_single_get_button(GTK_GESTURE_SINGLE(c)) == GDK_BUTTON_SECONDARY) {
            g_signal_emit_by_name(c, "pressed", 1, 4.0, 4.0);
        }
        g_object_unref(c);
    }
    g_object_unref(list);
}

static const gchar* const TIMES[] = {"14:30", "2:30 pm", "7h05", "23:59", "0:00", "25:61", "abc", "", "9", "12:00 am"};
static const gchar* const LABELS[] = {"_Start", "_Until", "_Pause", "_Resume", "_Reset", "_Off",
                                      "Restart", "Stop", "Count On", "5 min", "15 min", "25 min", "60 min"};

/* A step inside the open popover */
static void popover_step(World* w, GtkWidget* popover, GString* s) {
    GtkWidget* page = page_of(popover);
    if (page == NULL) return;
    gint what = gtk_side_pick(9);
    switch (what >= 7 ? 0 : what) {
    case 6: { /* a preset */
        static const gchar* const PRESETS[] = {"5 min", "15 min", "25 min", "60 min"};
        const gchar* label = GTK_SIDE_SOME(PRESETS);
        GtkWidget* button = find_label(page, label);
        g_string_append_printf(s, "preset %s", label);
        if (button != NULL) g_signal_emit_by_name(button, "clicked");
        break;
    }
    case 0: { /* another page */
        GtkWidget* stack = find_type(popover, GTK_TYPE_STACK);
        gchar* name = g_strdup_printf("timer%d", 1 + gtk_side_pick(3));
        g_string_append_printf(s, "page %s", name);
        gtk_stack_set_visible_child_name(GTK_STACK(stack), name);
        g_free(name);
        if (gtk_side_pick(2)) { /* and its timer started: timers 2 and 3 show */
            GtkWidget* preset = find_label(gtk_stack_get_visible_child(GTK_STACK(stack)), "15 min");
            g_string_append(s, ", 15 min");
            if (preset != NULL) g_signal_emit_by_name(preset, "clicked");
        }
        break;
    }
    case 1: { /* a duration */
        GtkWidget* spin = find_type(page, GTK_TYPE_SPIN_BUTTON);
        gint minutes = gtk_side_pick(4) == 0 ? 1 : 1 + gtk_side_pick(120);
        g_string_append_printf(s, "duration %d", minutes);
        gchar* text = g_strdup_printf("%d", minutes);
        gtk_editable_set_text(GTK_EDITABLE(spin), text);
        g_free(text);
        if (gtk_side_pick(2)) {
            g_string_append(s, " Enter");
            g_signal_emit_by_name(spin, "activate");
        } else {
            g_string_append(s, " Start");
            g_signal_emit_by_name(find_label(page, "_Start"), "clicked");
        }
        break;
    }
    case 2: { /* a time of day */
        GtkWidget* entry = find_type(page, GTK_TYPE_ENTRY);
        static const gchar* const WRONG[] = {"25:61", "abc", "", "noon?"};
        const gchar* text = gtk_side_pick(3) == 0 ? GTK_SIDE_SOME(WRONG) : GTK_SIDE_SOME(TIMES);
        g_string_append_printf(s, "until '%s'", text);
        if (entry == NULL) break;
        gtk_editable_set_text(GTK_EDITABLE(entry), text);
        w->mask = TRUE;
        if (gtk_side_pick(2)) {
            g_string_append(s, " Enter");
            g_signal_emit_by_name(entry, "activate");
        } else {
            g_string_append(s, " Until");
            g_signal_emit_by_name(find_label(page, "_Until"), "clicked");
        }
        break;
    }
    case 3: { /* a button */
        const gchar* label = gtk_side_some(LABELS, G_N_ELEMENTS(LABELS));
        GtkWidget* button = find_label(page, label);
        g_string_append_printf(s, "button %s%s", label, button == NULL ? " (none)" : "");
        if (button == NULL) break;
        /* Counts in time from now: a timer resumed, a time of day */
        if (g_str_equal(label, "_Pause") || g_str_equal(label, "_Resume") || g_str_equal(label, "_Until") ||
            g_str_equal(label, "_Reset")) {
            w->mask = TRUE;
        }
        if (GTK_IS_TOGGLE_BUTTON(button)) {
            gtk_toggle_button_set_active(GTK_TOGGLE_BUTTON(button), TRUE);
        } else if (gtk_widget_get_sensitive(button)) {
            g_signal_emit_by_name(button, "clicked");
        } else {
            g_string_append(s, " (insensitive)");
        }
        break;
    }
    case 4: /* closed */
        g_string_append(s, "popdown");
        gtk_popover_popdown(GTK_POPOVER(popover));
        break;
    default: /* a key in the entry: the error class goes */
        g_string_append(s, "typed");
        GtkWidget* entry = find_type(page, GTK_TYPE_ENTRY);
        if (entry != NULL) gtk_editable_set_text(GTK_EDITABLE(entry), "1");
        break;
    }
}

static void run(guint rounds) {
    GtkSettings* gs = gtk_settings_get_default();
    for (guint round = 0; round < rounds; round++) {
        World w = {0};
        gboolean frozen = gtk_side_pick(2);
        if (frozen) g_setenv("LOOKIN_CLOCK_FROZEN", "1", TRUE);
        else g_unsetenv("LOOKIN_CLOCK_FROZEN");
        w.mask = !frozen;
        gboolean anim = gtk_side_pick(2);
        g_object_set(gs, "gtk-enable-animations", anim, NULL);
        Settings st;
        random_settings(&st);
        w.win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(w.win), 600, 300);
        w.pill = CALL(clock_pill_new)(&st);
        GtkWidget* box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        gtk_widget_set_halign(w.pill, GTK_ALIGN_CENTER);
        gtk_box_append(GTK_BOX(box), w.pill);
        gtk_window_set_child(GTK_WINDOW(w.win), box);
        gtk_window_present(GTK_WINDOW(w.win));
        gtk_side_set_state(state_of, &w);
        gtk_side_settle(w.win);
        GString* s = g_string_new(NULL);
        g_string_append_printf(s, "frozen %d animations %d ", frozen, anim);
        describe(&st, s);
        g_string_append_c(s, '\n');
        gchar* state = state_of(&w);
        g_string_append(s, state);
        g_free(state);
        gchar* label = g_strdup_printf("round %u build", round);
        gtk_side_record(label, s->str);
        g_free(label);
        gint steps = 4 + gtk_side_pick(10);
        for (gint i = 0; i < steps; i++) {
            g_string_truncate(s, 0);
            GtkWidget* popover = popover_of(&w);
            gint what = popover != NULL && gtk_side_pick(3) != 0 ? -1 : gtk_side_pick(9);
            switch (what) {
            case -1:
                popover_step(&w, popover, s);
                break;
            case 0:
            case 1: { /* a click on the clock or a timer */
                gint k = gtk_side_pick(4);
                GtkWidget* b = k == 0 ? gtk_widget_get_first_child(w.pill) : timer_button(&w, k - 1);
                g_string_append_printf(s, "click %d", k);
                if (popover != NULL) gtk_popover_popdown(GTK_POPOVER(popover));
                if (b != NULL && gtk_widget_get_visible(b)) g_signal_emit_by_name(b, "clicked");
                break;
            }
            case 2: { /* a right click on a timer */
                gint k = gtk_side_pick(3);
                g_string_append_printf(s, "right click %d", k);
                w.mask = TRUE; /* a frozen timer resumed counts in time */
                right_click(timer_button(&w, k));
                break;
            }
            case 3: { /* set_timer */
                gint m = gtk_side_pick(3) == 0 ? 0 : 1 + gtk_side_pick(60);
                g_string_append_printf(s, "set_timer %d", m);
                CALL(clock_pill_set_timer)(w.pill, m);
                CALL(clock_pill_set_timer)(NULL, m);
                break;
            }
            case 4: { /* set_expiry */
                SettingsExpiry e = (SettingsExpiry)gtk_side_pick(3);
                g_string_append_printf(s, "set_expiry %d", e);
                CALL(clock_pill_set_expiry)(w.pill, e);
                CALL(clock_pill_set_expiry)(NULL, e);
                break;
            }
            case 5: { /* set_display */
                random_settings(&st);
                g_string_append(s, "set_display ");
                describe(&st, s);
                CALL(clock_pill_set_display)(w.pill, &st);
                CALL(clock_pill_set_display)(NULL, &st);
                break;
            }
            case 6: /* animations */
                anim = !anim;
                g_string_append_printf(s, "animations %d", anim);
                g_object_set(gs, "gtk-enable-animations", anim, NULL);
                break;
            case 7: /* a wait */
                g_string_append(s, "wait 1.1 s");
                gtk_side_wait(w.win, 1100);
                break;
            default:
                g_string_append(s, "nothing");
                break;
            }
            gtk_side_settle(w.win);
            g_string_append_c(s, '\n');
            state = state_of(&w);
            g_string_append(s, state);
            g_free(state);
            label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, s->str);
            g_free(label);
        }
        g_string_free(s, TRUE);
        gtk_side_set_state(NULL, NULL);
        gtk_window_destroy(GTK_WINDOW(w.win));
        gtk_side_wait(NULL, 50);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "clock_pill", run);
}
