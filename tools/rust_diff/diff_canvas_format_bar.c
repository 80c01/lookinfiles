/* Differential test of canvas_format_bar (tools/rust_difftest.sh
 * src/canvas/canvas_format_bar.c), on the frame of gtk_side.h and the page
 * of canvas_bar_side.h.
 *
 * Each round: a format bar (callbacks logging, some missing, or none
 * given) floating over the page with its blocks and its two obstacles.
 * Random steps: the bar shown for a block (a removed one: NULL) or hidden,
 * the steps of the page (blocks moved, resized or removed, the page
 * scrolled, the window resized, the obstacles shown, hidden, moved),
 * set_styles of a random mask, set_centered, a button of the bar or of one
 * of its menus clicked, a menu opened, calls on NULL, the bar freed and
 * made again. Compared after each step: the bar's widget tree with its
 * menus (margins: where it floats, visibility, classes, tooltips, labels),
 * the buttons shown pressed, the menu buttons' focus on click, the colour
 * swatches' sizes, the blocks' boxes, the callbacks logged (a step clicks
 * every button in turn);
 * every message logged (but GTK's debug message of each icon drawn).
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "canvas/canvas_format_bar.h"
#include "gtk_side.h"
#include "canvas_bar_side.h"

CanvasFormatBar* c_canvas_format_bar_new(const CanvasFormatBarCallbacks* cbs, gpointer user_data);
void c_canvas_format_bar_free(CanvasFormatBar* bar);
GtkWidget* c_canvas_format_bar_get_widget(CanvasFormatBar* bar);
void c_canvas_format_bar_show_for(CanvasFormatBar* bar, GtkWidget* target);
void c_canvas_format_bar_set_styles(CanvasFormatBar* bar, guint styles);
void c_canvas_format_bar_set_centered(CanvasFormatBar* bar, gboolean centered);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GString* calls;

static void on_style(guint flag, gpointer d) {
    g_string_append_printf(calls, " style(%u, %d)", flag, GPOINTER_TO_INT(d));
}

static void on_preset(CanvasPreset preset, gpointer d) {
    g_string_append_printf(calls, " preset(%d, %d)", preset, GPOINTER_TO_INT(d));
}

static void on_list(const gchar* prefix, gpointer d) {
    g_string_append_printf(calls, " list([%s], %d)", prefix != NULL ? prefix : "(null)", GPOINTER_TO_INT(d));
}

static void on_indent(gint step, gpointer d) {
    g_string_append_printf(calls, " indent(%d, %d)", step, GPOINTER_TO_INT(d));
}

static void on_checkbox(gpointer d) {
    g_string_append_printf(calls, " checkbox(%d)", GPOINTER_TO_INT(d));
}

static void on_center(gpointer d) {
    g_string_append_printf(calls, " center(%d)", GPOINTER_TO_INT(d));
}

static CanvasFormatBar* make(gint n) {
    if (gtk_side_pick(8) == 0) return CALL(canvas_format_bar_new)(NULL, GINT_TO_POINTER(n));
    CanvasFormatBarCallbacks cbs = {
        gtk_side_pick(6) ? on_style : NULL,   gtk_side_pick(6) ? on_preset : NULL,
        gtk_side_pick(6) ? on_list : NULL,    gtk_side_pick(6) ? on_indent : NULL,
        gtk_side_pick(6) ? on_checkbox : NULL, gtk_side_pick(6) ? on_center : NULL,
    };
    return CALL(canvas_format_bar_new)(&cbs, GINT_TO_POINTER(n));
}

/* The buttons of the bar and of its menus, in tree order */
static void buttons(GtkWidget* w, GPtrArray* out) {
    if (GTK_IS_BUTTON(w) && !GTK_IS_TOGGLE_BUTTON(w)) g_ptr_array_add(out, w);
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) buttons(c, out);
}

static void swatches(GtkWidget* w, GString* s) {
    if (gtk_widget_has_css_class(w, "canvas-fmt-swatch")) {
        gint mw, mh;
        gtk_widget_measure(w, GTK_ORIENTATION_HORIZONTAL, -1, &mw, NULL, NULL, NULL);
        gtk_widget_measure(w, GTK_ORIENTATION_VERTICAL, -1, &mh, NULL, NULL, NULL);
        g_string_append_printf(s, " %dx%d", mw, mh);
    }
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) swatches(c, s);
}

static void pressed_state(GString* s, GtkWidget* bar) {
    GPtrArray* all = g_ptr_array_new();
    buttons(bar, all);
    g_string_append(s, "pressed");
    for (guint i = 0; i < all->len; i++) {
        GtkStateFlags f = gtk_widget_get_state_flags(g_ptr_array_index(all, i));
        g_string_append_printf(s, " %d", (f & GTK_STATE_FLAG_CHECKED) != 0);
    }
    g_string_append_c(s, '\n');
    g_ptr_array_unref(all);
    /* The menu buttons' focus on click, the colour swatches' sizes */
    gint n = widget_dump_count(bar, GTK_TYPE_MENU_BUTTON);
    g_string_append(s, "focus on click");
    for (gint i = 0; i < n; i++) {
        g_string_append_printf(s, " %d", gtk_widget_get_focus_on_click(widget_dump_nth(bar, GTK_TYPE_MENU_BUTTON, i)));
    }
    g_string_append(s, "\nswatches");
    swatches(bar, s);
    g_string_append_c(s, '\n');
}

/* GTK's debug message of each icon drawn: as many as frames */
static void drop_frame_messages(void) {
    static const gchar NOISE[] = "[log 128 snapshot symbolic icon using mask]";
    gchar* at;
    while ((at = strstr(gtk_side_log->str, NOISE)) != NULL) {
        g_string_erase(gtk_side_log, at - gtk_side_log->str, sizeof NOISE - 1);
    }
}

static void run(guint rounds) {
    calls = g_string_new(NULL);
    gint made = 0;
    for (guint round = 0; round < rounds; round++) {
        BarPage p = {0};
        CanvasFormatBar* bar = make(++made);
        GtkWidget* w = CALL(canvas_format_bar_get_widget)(bar);
        bar_page_build(&p, w);
        GString* s = g_string_new("build\n");
        bar_page_state(&p, s);
        pressed_state(s, w);
        drop_frame_messages();
        gchar* label = g_strdup_printf("round %u build", round);
        gtk_side_record(label, s->str);
        g_free(label);
        g_string_truncate(s, 0);
        gint steps = 4 + gtk_side_pick(14);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(18);
            g_string_append_printf(s, "step %d: ", what);
            if (!bar_page_step(&p, what, s)) {
                switch (what) {
                case 8:
                case 9: {
                    GtkWidget* b = bar_page_block(&p);
                    g_string_append_printf(s, "show for %s", b != NULL ? "a block" : "NULL");
                    CALL(canvas_format_bar_show_for)(bar, b);
                    break;
                }
                case 10:
                    g_string_append(s, "hide");
                    CALL(canvas_format_bar_show_for)(bar, NULL);
                    break;
                case 11: {
                    guint mask = (guint)gtk_side_pick(1 << 18);
                    if (gtk_side_pick(3) == 0) mask = 1u << gtk_side_pick(20);
                    g_string_append_printf(s, "styles %u", mask);
                    CALL(canvas_format_bar_set_styles)(bar, mask);
                    break;
                }
                case 12: {
                    gint c = gtk_side_pick(3);
                    g_string_append_printf(s, "centered %d", c);
                    CALL(canvas_format_bar_set_centered)(bar, c);
                    break;
                }
                case 13: {
                    GPtrArray* all = g_ptr_array_new();
                    buttons(w, all);
                    gint k = gtk_side_pick((gint)all->len);
                    g_string_append_printf(s, "click %d", k);
                    g_signal_emit_by_name(g_ptr_array_index(all, k), "clicked");
                    g_ptr_array_unref(all);
                    break;
                }
                case 14: {
                    /* Every button in turn, each with the calls it made */
                    GPtrArray* all = g_ptr_array_new();
                    buttons(w, all);
                    g_string_append(s, "click all");
                    for (guint k = 0; k < all->len; k++) {
                        g_signal_emit_by_name(g_ptr_array_index(all, k), "clicked");
                        g_string_append_printf(s, " [%u%s]", k, calls->str);
                        g_string_truncate(calls, 0);
                    }
                    g_ptr_array_unref(all);
                    break;
                }
                case 15: {
                    gint n = widget_dump_count(w, GTK_TYPE_MENU_BUTTON);
                    gint k = gtk_side_pick(MAX(n, 1));
                    g_string_append_printf(s, "menu %d", k);
                    GtkWidget* mb = widget_dump_nth(w, GTK_TYPE_MENU_BUTTON, k);
                    if (mb != NULL) {
                        gtk_menu_button_popup(GTK_MENU_BUTTON(mb));
                        GtkPopover* pop = gtk_menu_button_get_popover(GTK_MENU_BUTTON(mb));
                        if (pop != NULL) gtk_side_watch_popover(GTK_WIDGET(pop));
                    }
                    break;
                }
                case 16:
                    g_string_append(s, "NULL calls");
                    CALL(canvas_format_bar_show_for)(NULL, bar_page_block(&p));
                    CALL(canvas_format_bar_set_styles)(NULL, 1);
                    CALL(canvas_format_bar_set_centered)(NULL, TRUE);
                    g_string_append_printf(s, " widget %d", CALL(canvas_format_bar_get_widget)(NULL) == NULL);
                    CALL(canvas_format_bar_free)(NULL);
                    break;
                default:
                    g_string_append(s, "free, new");
                    CALL(canvas_format_bar_show_for)(bar, NULL);
                    g_object_ref(w);
                    gtk_overlay_remove_overlay(GTK_OVERLAY(p.overlay), w);
                    CALL(canvas_format_bar_free)(bar);
                    g_object_unref(w);
                    bar = make(++made);
                    w = CALL(canvas_format_bar_get_widget)(bar);
                    p.bar = w;
                    gtk_overlay_add_overlay(GTK_OVERLAY(p.overlay), w);
                    break;
                }
            }
            gtk_side_wait(p.win, 40);
            g_string_append_c(s, '\n');
            bar_page_state(&p, s);
            pressed_state(s, w);
            g_string_append_printf(s, "calls%s\n", calls->str);
            g_string_truncate(calls, 0);
            drop_frame_messages();
            label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_truncate(s, 0);
        }
        g_string_free(s, TRUE);
        CALL(canvas_format_bar_show_for)(bar, NULL);
        bar_page_destroy(&p);
        CALL(canvas_format_bar_free)(bar);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "canvas_format_bar", run);
}
