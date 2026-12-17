/* Differential test of deep_search_date (tools/rust_difftest.sh
 * src/search/deep_search_date.c), on the frame of gtk_side.h.
 *
 * Each round: a window holding an entry and its calendar button
 * (deep_search_calendar_button()), animations on or off. Random steps: a
 * text in the entry (dates, relative dates, words, invalid dates, empty),
 * at times with the popover then shown on it,
 * the popover shown (the calendar goes to the entry's date, else today) or
 * hidden, the calendar moved by its arrows (the buttons of its header), a day picked in the month shown or in another month (only the
 * month shown changes), the clear button, a wait. Compared after each step:
 * the entry's text, whether the popover is shown, the calendar's date, the
 * button's tree (icon, tooltip); every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "search/deep_search_date.h"
#include "gtk_side.h"

GtkWidget* c_deep_search_calendar_button(GtkWidget* entry);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

typedef struct {
    GtkWidget* win;
    GtkWidget* entry;
    GtkWidget* button;
} World;

static GtkWidget* popover_of(World* w) {
    return GTK_WIDGET(gtk_menu_button_get_popover(GTK_MENU_BUTTON(w->button)));
}

static GtkWidget* calendar_of(World* w) {
    return gtk_widget_get_first_child(gtk_popover_get_child(GTK_POPOVER(popover_of(w))));
}

static GtkWidget* clear_of(World* w) {
    return gtk_widget_get_last_child(gtk_popover_get_child(GTK_POPOVER(popover_of(w))));
}

static gchar* state_of(gpointer data) {
    World* w = data;
    GDateTime* t = gtk_calendar_get_date(GTK_CALENDAR(calendar_of(w)));
    gchar* date = g_date_time_format(t, "%Y-%m-%d");
    g_date_time_unref(t);
    gchar* dump = widget_dump(w->button);
    gchar* clear = widget_dump(clear_of(w));
    gchar* s = g_strdup_printf("entry '%s' shown %d calendar %s\n%s%s", gtk_editable_get_text(GTK_EDITABLE(w->entry)),
                               gtk_widget_get_visible(popover_of(w)), date, dump, clear);
    g_free(clear);
    g_free(dump);
    g_free(date);
    return s;
}

static const gchar* const TEXTS[] = {"2024-02-29", "2023-02-29", "2020-12-31", "1999-01-01", "7d",    "today",
                                     "yesterday",  "3m",         "1y",         "",           "hello", "2024-13-01",
                                     "2030-06-15", "  2021-07-04 ", "1970-01-01", "1969-12-31", "2w"};
static void buttons_in(GtkWidget* w, GPtrArray* out) {
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (GTK_IS_BUTTON(c)) g_ptr_array_add(out, c);
        else buttons_in(c, out);
    }
}

static void run(guint rounds) {
    GtkSettings* gs = gtk_settings_get_default();
    for (guint round = 0; round < rounds; round++) {
        World w = {0};
        gboolean anim = gtk_side_pick(2);
        g_object_set(gs, "gtk-enable-animations", anim, NULL);
        w.win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(w.win), 500, 400);
        GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
        gtk_widget_set_valign(box, GTK_ALIGN_START);
        w.entry = gtk_entry_new();
        if (gtk_side_pick(2)) gtk_editable_set_text(GTK_EDITABLE(w.entry), GTK_SIDE_SOME(TEXTS));
        w.button = CALL(deep_search_calendar_button)(w.entry);
        gtk_box_append(GTK_BOX(box), w.entry);
        gtk_box_append(GTK_BOX(box), w.button);
        gtk_window_set_child(GTK_WINDOW(w.win), box);
        gtk_window_present(GTK_WINDOW(w.win));
        gtk_side_watch_popover(popover_of(&w));
        gtk_side_set_state(state_of, &w);
        gtk_side_settle(w.win);
        GString* s = g_string_new(NULL);
        g_string_append_printf(s, "animations %d\n", anim);
        gchar* state = state_of(&w);
        g_string_append(s, state);
        g_free(state);
        gchar* label = g_strdup_printf("round %u build", round);
        gtk_side_record(label, s->str);
        g_free(label);
        gint steps = 4 + gtk_side_pick(14);
        for (gint i = 0; i < steps; i++) {
            g_string_truncate(s, 0);
            GtkCalendar* cal = GTK_CALENDAR(calendar_of(&w));
            gint what = gtk_side_pick(10);
            switch (what) {
            case 0: { /* a text typed */
                const gchar* text = GTK_SIDE_SOME(TEXTS);
                g_string_append_printf(s, "text '%s'", text);
                gtk_editable_set_text(GTK_EDITABLE(w.entry), text);
                if (gtk_side_pick(2)) { /* and the popover shown on it */
                    g_string_append(s, " popup");
                    gtk_menu_button_popdown(GTK_MENU_BUTTON(w.button));
                    gtk_side_settle(w.win);
                    gtk_menu_button_popup(GTK_MENU_BUTTON(w.button));
                }
                break;
            }
            case 1:
            case 2: /* shown */
                g_string_append(s, "popup");
                gtk_menu_button_popup(GTK_MENU_BUTTON(w.button));
                break;
            case 3: /* hidden */
                g_string_append(s, "popdown");
                gtk_menu_button_popdown(GTK_MENU_BUTTON(w.button));
                break;
            case 4: { /* an arrow of the calendar (its buttons: year and month back and forth) */
                GPtrArray* arrows = g_ptr_array_new();
                buttons_in(GTK_WIDGET(cal), arrows);
                guint k = arrows->len > 0 ? (guint)gtk_side_pick((gint)arrows->len) : 0;
                g_string_append_printf(s, "arrow %u of %u", k, arrows->len);
                if (k < arrows->len) g_signal_emit_by_name(arrows->pdata[k], "clicked");
                g_ptr_array_free(arrows, TRUE);
                break;
            }
            case 5:
            case 6: { /* a day of the month shown */
                GDateTime* t = gtk_calendar_get_date(cal);
                gint day = 1 + gtk_side_pick(28);
                GDateTime* d = g_date_time_new_local(g_date_time_get_year(t), g_date_time_get_month(t), day, 0, 0, 0);
                g_string_append_printf(s, "day %d", day);
                gtk_calendar_select_day(cal, d);
                g_date_time_unref(d);
                g_date_time_unref(t);
                break;
            }
            case 7: { /* a day of another month */
                gint y = 2015 + gtk_side_pick(15), m = 1 + gtk_side_pick(12), day = 1 + gtk_side_pick(28);
                GDateTime* d = g_date_time_new_local(y, m, day, 0, 0, 0);
                g_string_append_printf(s, "date %d-%d-%d", y, m, day);
                gtk_calendar_select_day(cal, d);
                g_date_time_unref(d);
                break;
            }
            case 8: /* the clear button */
                g_string_append(s, "clear");
                g_signal_emit_by_name(clear_of(&w), "clicked");
                break;
            default:
                g_string_append(s, "wait");
                gtk_side_wait(w.win, 100);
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
        gtk_menu_button_popdown(GTK_MENU_BUTTON(w.button));
        gtk_side_wait(w.win, 20);
        gtk_side_set_state(NULL, NULL);
        gtk_window_destroy(GTK_WINDOW(w.win));
        gtk_side_wait(NULL, 50);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "deep_search_date", run);
}
