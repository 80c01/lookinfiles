/* Differential test of canvas_toolbar (tools/rust_difftest.sh
 * src/canvas/canvas_toolbar.c), on the frame of gtk_side.h.
 *
 * Each round: a tool bar (callbacks logging, some missing, or none given)
 * in a window. Random steps: a tool set (any value, out of range too), a
 * tool button clicked ("clicked" emitted: it toggles), the menu opened, its grid check
 * toggled, an export item clicked (PNG, SVG), the bar freed and made again.
 * Compared after each step: the bar's widget tree (buttons, their
 * classes, tooltips, focus flags (focus on click too), the one checked, the menu's popover and
 * its items), the callbacks logged; every message logged (but GTK's debug
 * message of each icon drawn, as many as frames). Once a round:
 * canvas_tool_for_key() of a list of keys (letters of both cases, others)
 * and canvas_tool_draws() / canvas_tool_shape() of -2..12.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "canvas/canvas_toolbar.h"
#include "gtk_side.h"

#include <string.h>

CanvasToolbar* c_canvas_toolbar_new(const CanvasToolbarCallbacks* cbs, gpointer user_data);
GtkWidget* c_canvas_toolbar_get_widget(CanvasToolbar* tb);
void c_canvas_toolbar_free(CanvasToolbar* tb);
void c_canvas_toolbar_set_tool(CanvasToolbar* tb, CanvasTool tool);
gint c_canvas_tool_for_key(guint keyval);
gboolean c_canvas_tool_draws(CanvasTool tool);
CanvasShapeType c_canvas_tool_shape(CanvasTool tool);

/* GTK's debug message of each icon drawn: as many as frames */
static void drop_frame_messages(void) {
    static const gchar NOISE[] = "[log 128 snapshot symbolic icon using mask]";
    gchar* at;
    while ((at = strstr(gtk_side_log->str, NOISE)) != NULL) {
        g_string_erase(gtk_side_log, at - gtk_side_log->str, sizeof NOISE - 1);
    }
}

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GString* log_s;

static void on_tool(CanvasTool tool, gpointer data) {
    g_string_append_printf(log_s, " tool(%d, %d)", tool, GPOINTER_TO_INT(data));
}

static void on_grid(gboolean on, gpointer data) {
    g_string_append_printf(log_s, " grid(%d, %d)", on, GPOINTER_TO_INT(data));
}

static void on_export(gboolean svg, gpointer data) {
    g_string_append_printf(log_s, " export(%d, %d)", svg, GPOINTER_TO_INT(data));
}

static CanvasToolbar* make(gint n) {
    CanvasToolbarCallbacks cbs = {0};
    if (gtk_side_pick(4) != 0) cbs.on_tool = on_tool;
    if (gtk_side_pick(4) != 0) cbs.on_toggle_grid = on_grid;
    if (gtk_side_pick(4) != 0) cbs.on_export = on_export;
    return CALL(canvas_toolbar_new)(gtk_side_pick(6) == 0 ? NULL : &cbs, GINT_TO_POINTER(n));
}

/* The nth widget of type t under w (depth first), NULL past the last */
static GtkWidget* nth_of(GtkWidget* w, GType t, gint n) {
    return widget_dump_nth(w, t, n);
}

static const guint KEYS[] = {GDK_KEY_v, GDK_KEY_V, GDK_KEY_r, GDK_KEY_R, GDK_KEY_d, GDK_KEY_o, GDK_KEY_O,
                             GDK_KEY_a, GDK_KEY_l, GDK_KEY_L, GDK_KEY_p, GDK_KEY_t, GDK_KEY_T, GDK_KEY_b,
                             GDK_KEY_B, GDK_KEY_e, GDK_KEY_E, GDK_KEY_x, GDK_KEY_q, GDK_KEY_1, GDK_KEY_space,
                             GDK_KEY_Escape, GDK_KEY_Delete, 0, GDK_KEY_eacute};

/* Which widgets take the focus when clicked */
static void focus_on_click(GString* s, GtkWidget* w) {
    g_string_append_printf(s, " %d", gtk_widget_get_focus_on_click(w));
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) focus_on_click(s, c);
}

static void run(guint rounds) {
    log_s = g_string_new(NULL);
    for (guint round = 0; round < rounds; round++) {
        GString* s = g_string_new("keys");
        for (guint i = 0; i < G_N_ELEMENTS(KEYS); i++) g_string_append_printf(s, " %d", CALL(canvas_tool_for_key)(KEYS[i]));
        g_string_append(s, "\ntools");
        for (gint t = -2; t <= 12; t++) {
            g_string_append_printf(s, " %d/%d", CALL(canvas_tool_draws)((CanvasTool)t), CALL(canvas_tool_shape)((CanvasTool)t));
        }
        g_string_append(s, "\nnull");
        CALL(canvas_toolbar_set_tool)(NULL, 0);
        g_string_append_printf(s, " %p\n", (void*)CALL(canvas_toolbar_get_widget)(NULL));
        CALL(canvas_toolbar_free)(NULL);
        gint made = 1;
        CanvasToolbar* tb = make(made);
        GtkWidget* win = gtk_window_new();
        GtkWidget* holder = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        gtk_window_set_child(GTK_WINDOW(win), holder);
        gtk_box_append(GTK_BOX(holder), CALL(canvas_toolbar_get_widget)(tb));
        gtk_window_present(GTK_WINDOW(win));
        gtk_side_wait(win, 60);
        gint steps = 4 + gtk_side_pick(14);
        for (gint i = -1; i < steps; i++) {
            if (i >= 0) {
                GtkWidget* bar = CALL(canvas_toolbar_get_widget)(tb);
                gint what = gtk_side_pick(10);
                g_string_append_printf(s, "step %d: ", what);
                switch (what) {
                case 0:
                case 1: {
                    gint t = gtk_side_pick(14) - 2;
                    if (gtk_side_pick(8) == 0) t = 1000;
                    g_string_append_printf(s, "set tool %d", t);
                    CALL(canvas_toolbar_set_tool)(tb, (CanvasTool)t);
                    break;
                }
                case 2:
                case 3:
                case 4: {
                    gint k = gtk_side_pick(CANVAS_TOOL_COUNT);
                    g_string_append_printf(s, "click tool %d", k);
                    GtkWidget* b = nth_of(bar, GTK_TYPE_TOGGLE_BUTTON, k);
                    if (b != NULL) g_signal_emit_by_name(b, "clicked");
                    break;
                }
                case 5: {
                    g_string_append(s, "menu");
                    GtkWidget* mb = nth_of(bar, GTK_TYPE_MENU_BUTTON, 0);
                    if (mb != NULL) {
                        gtk_menu_button_popup(GTK_MENU_BUTTON(mb));
                        GtkPopover* pop = gtk_menu_button_get_popover(GTK_MENU_BUTTON(mb));
                        if (pop != NULL) gtk_side_watch_popover(GTK_WIDGET(pop));
                    }
                    break;
                }
                case 6: {
                    g_string_append(s, "grid");
                    GtkWidget* mb = nth_of(bar, GTK_TYPE_MENU_BUTTON, 0);
                    GtkPopover* pop = mb != NULL ? gtk_menu_button_get_popover(GTK_MENU_BUTTON(mb)) : NULL;
                    GtkWidget* c = pop != NULL ? nth_of(GTK_WIDGET(pop), GTK_TYPE_CHECK_BUTTON, 0) : NULL;
                    if (c != NULL) gtk_check_button_set_active(GTK_CHECK_BUTTON(c), !gtk_check_button_get_active(GTK_CHECK_BUTTON(c)));
                    break;
                }
                case 7: {
                    gint k = gtk_side_pick(2);
                    g_string_append_printf(s, "export %d", k);
                    GtkWidget* mb = nth_of(bar, GTK_TYPE_MENU_BUTTON, 0);
                    GtkPopover* pop = mb != NULL ? gtk_menu_button_get_popover(GTK_MENU_BUTTON(mb)) : NULL;
                    /* The buttons of the popover: the items (the check button is not a GtkButton) */
                    GtkWidget* b = pop != NULL ? nth_of(GTK_WIDGET(pop), GTK_TYPE_BUTTON, k) : NULL;
                    if (b != NULL) g_signal_emit_by_name(b, "clicked");
                    break;
                }
                case 8: {
                    g_string_append(s, "free and new");
                    gtk_box_remove(GTK_BOX(holder), bar);
                    CALL(canvas_toolbar_free)(tb);
                    tb = make(++made);
                    gtk_box_append(GTK_BOX(holder), CALL(canvas_toolbar_get_widget)(tb));
                    break;
                }
                default:
                    g_string_append(s, "wait");
                    break;
                }
                gtk_side_wait(win, 20);
            }
            gchar* dump = widget_dump(holder);
            g_string_append_printf(s, "\n%s", dump);
            g_free(dump);
            g_string_append(s, "focus on click");
            focus_on_click(s, holder);
            g_string_append_c(s, '\n');
            GtkWidget* mb = nth_of(holder, GTK_TYPE_MENU_BUTTON, 0);
            GtkPopover* pop = mb != NULL ? gtk_menu_button_get_popover(GTK_MENU_BUTTON(mb)) : NULL;
            if (pop != NULL) {
                dump = widget_dump(GTK_WIDGET(pop));
                g_string_append_printf(s, "popover\n%s", dump);
                g_free(dump);
            }
            g_string_append_printf(s, "log%s\n", log_s->str);
            g_string_truncate(log_s, 0);
            gchar* label = i < 0 ? g_strdup_printf("round %u build", round) : g_strdup_printf("round %u step %d", round, i);
            drop_frame_messages();
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_truncate(s, 0);
        }
        g_string_free(s, TRUE);
        gtk_window_destroy(GTK_WINDOW(win));
        gtk_side_wait(NULL, 20);
        CALL(canvas_toolbar_free)(tb);
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "canvas_toolbar", run);
}
