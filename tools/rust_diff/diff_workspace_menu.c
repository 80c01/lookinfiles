/* Differential test of workspace_menu (tools/rust_difftest.sh
 * src/workspace/workspace_menu.c), on the frame of gtk_side.h (each side in
 * a process and an X server of its own).
 *
 * Each round: a fresh AppData with 0 to 5 workspaces and a current one, a
 * subscriber of APP_EVENT_SAVE_WORKSPACE_BOOKMARK, a window holding the map
 * (a drawing area). Random steps: the menu popped up at a random point
 * (fractional and negative too) for a random workspace (out of range too;
 * NULL app or map at times); an item of an open menu clicked (Save as
 * Bookmark…, Close Workspace), then at times the workspaces fewer before
 * the idle action runs; a menu popped down; the count of workspaces or the
 * current one changed; a wait. The close callback records its call and at
 * times removes the workspace. Compared after each step: the map's
 * children (each popover: shown, position, arrow, halign, where it
 * points, its items, labels, hints and sensitivity), the calls of close,
 * the events with session_save_ws, every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "workspace/workspace_menu.h"
#include "core/app_events.h"
#include "gtk_side.h"

void c_workspace_menu_popup(AppData* app, GtkWidget* map, gdouble x, gdouble y, gint idx, WorkspaceCloseFn close);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static GString* events;
static AppData* app;
static GtkWidget* map;
static gboolean close_removes;

static void on_save(AppData* a) {
    g_string_append_printf(events, "[save %d %d]", a == app, a->session_save_ws);
}

static void on_close(AppData* a, gint idx) {
    g_string_append_printf(events, "[close %d %d]", a == app, idx);
    if (close_removes && a->num_workspaces > 0) a->num_workspaces--;
}

static gchar* state(gpointer data) {
    (void)data;
    GString* s = g_string_new(NULL);
    g_string_append_printf(s, "ws %d current %d save %d\n", app->num_workspaces, app->current_ws,
                           app->session_save_ws);
    for (GtkWidget* c = gtk_widget_get_first_child(map); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        gchar* d = widget_dump(c);
        g_string_append(s, d);
        g_free(d);
        if (GTK_IS_POPOVER(c)) {
            GdkRectangle r = {0};
            gboolean set = gtk_popover_get_pointing_to(GTK_POPOVER(c), &r);
            g_string_append_printf(s, "points %d %d,%d %dx%d\n", set, r.x, r.y, r.width, r.height);
        }
    }
    g_string_append_printf(s, "events %s\n", events->str);
    return g_string_free(s, FALSE);
}

/* The last popover of the map that is shown, else the last one */
static GtkWidget* some_popover(void) {
    GtkWidget* last = NULL;
    GtkWidget* shown = NULL;
    for (GtkWidget* c = gtk_widget_get_first_child(map); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (!GTK_IS_POPOVER(c)) continue;
        last = c;
        if (gtk_widget_get_visible(c)) shown = c;
    }
    return shown != NULL ? shown : last;
}

static void popdown_all(void) {
    for (GtkWidget* c = gtk_widget_get_first_child(map); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (GTK_IS_POPOVER(c)) gtk_popover_popdown(GTK_POPOVER(c));
    }
}

static void run(guint rounds) {
    events = g_string_new(NULL);
    for (guint round = 0; round < rounds; round++) {
        app = g_new0(AppData, 1);
        app->num_workspaces = gtk_side_pick(6);
        app->current_ws = gtk_side_pick(MAX(app->num_workspaces, 1));
        app->session_save_ws = -7;
        app_events_subscribe(app, APP_EVENT_SAVE_WORKSPACE_BOOKMARK, on_save);
        close_removes = gtk_side_pick(2);
        g_string_truncate(events, 0);
        GtkWidget* win = gtk_window_new();
        gtk_window_set_default_size(GTK_WINDOW(win), 400, 300);
        GtkWidget* box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        map = gtk_drawing_area_new();
        gtk_widget_set_size_request(map, 200, 30);
        gtk_box_append(GTK_BOX(box), map);
        gtk_window_set_child(GTK_WINDOW(win), box);
        gtk_window_present(GTK_WINDOW(win));
        gtk_side_set_state(state, NULL);
        gtk_side_wait(win, 80);
        gchar* st = state(NULL);
        gchar* label = g_strdup_printf("round %u build", round);
        gtk_side_record(label, st);
        g_free(label);
        g_free(st);
        gint steps = 4 + gtk_side_pick(10);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(10);
            GString* s = g_string_new(NULL);
            g_string_append_printf(s, "step %d: ", what);
            switch (what) {
            case 0:
            case 1:
            case 2: { /* popped up */
                gdouble x = gtk_side_pick(4) == 0 ? -(gdouble)gtk_side_pick(20) : gtk_side_pick(2000) / 10.0;
                gdouble y = gtk_side_pick(300) / 10.0;
                gint idx = gtk_side_pick(app->num_workspaces + 3) - 1;
                gint null = gtk_side_pick(12);
                g_string_append_printf(s, "popup %.1f %.1f %d null %d", x, y, idx, null);
                CALL(workspace_menu_popup)(null == 0 ? NULL : app, null == 1 ? NULL : map, x, y, idx, on_close);
                break;
            }
            case 3:
            case 4:
            case 5: { /* an item clicked */
                GtkWidget* pop = some_popover();
                gint k = gtk_side_pick(2);
                gint fewer = gtk_side_pick(6) == 0 ? gtk_side_pick(5) : -1;
                g_string_append_printf(s, "click %d fewer %d", k, fewer);
                if (pop != NULL) {
                    GtkWidget* btn = widget_dump_nth(pop, GTK_TYPE_BUTTON, k);
                    if (btn != NULL) g_signal_emit_by_name(btn, "clicked");
                    if (fewer >= 0) app->num_workspaces = fewer;
                }
                break;
            }
            case 6: { /* popped down */
                GtkWidget* pop = some_popover();
                g_string_append(s, "popdown");
                if (pop != NULL) gtk_popover_popdown(GTK_POPOVER(pop));
                break;
            }
            case 7: /* the workspaces changed */
                app->num_workspaces = gtk_side_pick(6);
                app->current_ws = gtk_side_pick(MAX(app->num_workspaces, 1));
                g_string_append_printf(s, "workspaces %d current %d", app->num_workspaces, app->current_ws);
                break;
            case 8:
                g_string_append(s, "close removes");
                close_removes = !close_removes;
                break;
            default:
                g_string_append(s, "wait");
                gtk_side_wait(win, 60);
                break;
            }
            gtk_side_settle(win);
            g_string_append_c(s, '\n');
            st = state(NULL);
            g_string_append(s, st);
            g_free(st);
            label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_free(s, TRUE);
            g_string_truncate(events, 0);
        }
        popdown_all();
        gtk_side_wait(win, 60);
        gtk_side_set_state(NULL, NULL);
        gtk_window_destroy(GTK_WINDOW(win));
        gtk_side_wait(NULL, 30);
        app_events_free(app);
        /* app kept: an idle action may still point to it */
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "workspace_menu", run);
}
