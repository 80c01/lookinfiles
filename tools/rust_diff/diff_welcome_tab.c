/* Differential test of welcome_tab (tools/rust_difftest.sh
 * src/chrome/welcome_tab.c), on the frame of gtk_side.h.
 *
 * Each side: a window with an entry and the viewer box holding the preview
 * notebook (a preview page, the real Git tab or not, other pages at random
 * places), the global editor mode at random, workspaces.
 *
 * Random steps: welcome_tab_show() (NULL app at times), welcome_tab_close_shown()
 * (the tab current or not, the viewer hidden), the Close button, a middle
 * click on the tab label, the workspaces hidden / shown / removed (the
 * current one changed), the global editor mode changed (seen when the page
 * is mapped again), a page made current, the viewer box hidden or shown, the
 * focus moved. Compared after each step: the notebook's pages and current
 * page, app->welcome_page and each workspace's, the viewer box, the focus,
 * the events (CHROME_CHANGED, LAYOUT_REBUILT) and the page's widget dump
 * (the texts of every label, the pictures of the buttons).
 *
 * Build: no wraps
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "chrome/welcome_tab.h"
#include "core/app_events.h"
#include "git/git_tab.h"
#include "gtk_side.h"

void c_welcome_tab_show(AppData* app);
gboolean c_welcome_tab_close_shown(AppData* app);
void c_welcome_tab_workspace_hidden(AppData* app, VirtualLayout* ws);
void c_welcome_tab_workspace_shown(AppData* app, VirtualLayout* ws);
void c_welcome_tab_workspace_removed(AppData* app, VirtualLayout* ws);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

typedef struct {
    AppData* app;
    GtkWidget* win;
    GtkWidget* entry;
} World;

static guint chrome_events, layout_events;

static void on_chrome(AppData* app) {
    (void)app;
    chrome_events++;
}

static void on_layout(AppData* app) {
    (void)app;
    layout_events++;
}

static void page_name(GString* s, AppData* app, GtkWidget* p) {
    if (p == NULL) g_string_append(s, "-");
    else if (p == app->welcome_page) g_string_append(s, "WELCOME");
    else if (p == git_tab_page(app)) g_string_append(s, "GIT");
    else if (g_object_get_data(G_OBJECT(p), "lookin-welcome-tab") != NULL) g_string_append(s, "welcome(other)");
    else g_string_append(s, gtk_widget_get_name(p));
}

static gchar* state_of(gpointer data) {
    World* w = data;
    AppData* app = w->app;
    GString* s = g_string_new(NULL);
    GtkNotebook* nb = GTK_NOTEBOOK(app->notebook);
    g_string_append_printf(s, "pages %d current %d:", gtk_notebook_get_n_pages(nb), gtk_notebook_get_current_page(nb));
    for (gint i = 0; i < gtk_notebook_get_n_pages(nb); i++) {
        GtkWidget* p = gtk_notebook_get_nth_page(nb, i);
        g_string_append_c(s, ' ');
        page_name(s, app, p);
    }
    g_string_append_c(s, '\n');
    if (app->welcome_page != NULL) {
        gchar* label = widget_dump(gtk_notebook_get_tab_label(nb, app->welcome_page));
        g_string_append_printf(s, "label %s", label);
        g_free(label);
    }
    for (gint i = 0; i < app->num_workspaces; i++) {
        g_string_append_printf(s, "ws%d %s ", i, app->workspaces[i].welcome_page != NULL ? "kept" : "-");
    }
    GtkWidget* focus = gtk_window_get_focus(GTK_WINDOW(w->win));
    g_string_append_printf(s, "focus %s viewer %d events %u/%u mode %d\n",
                           focus == NULL ? "none" : G_OBJECT_TYPE_NAME(focus), gtk_widget_get_visible(app->viewer_box),
                           chrome_events, layout_events, app->default_editor_mode);
    if (app->welcome_page != NULL) {
        gchar* dump = widget_dump(app->welcome_page);
        g_string_append(s, dump);
        g_free(dump);
    }
    return g_string_free(s, FALSE);
}

static GtkWidget* close_button(AppData* app) {
    if (app->welcome_page == NULL) return NULL;
    GtkWidget* bar = gtk_widget_get_first_child(app->welcome_page);
    return bar != NULL ? gtk_widget_get_last_child(bar) : NULL;
}

static void step(World* w, GString* s, gint what) {
    AppData* app = w->app;
    GtkNotebook* nb = GTK_NOTEBOOK(app->notebook);
    switch (what) {
    case 0: case 1: case 2: {
        gboolean null_app = gtk_side_pick(20) == 0;
        g_string_append_printf(s, "show%s", null_app ? " (null app)" : "");
        CALL(welcome_tab_show)(null_app ? NULL : app);
        break;
    }
    case 3: case 4: {
        gint k = gtk_side_pick(5);
        if (k == 0) gtk_notebook_set_current_page(nb, 0);
        else if (k == 1) gtk_widget_set_visible(app->viewer_box, FALSE);
        else if (k == 2) gtk_widget_grab_focus(w->entry);
        gtk_side_settle(w->win);
        gboolean closed = CALL(welcome_tab_close_shown)(gtk_side_pick(20) == 0 ? NULL : app);
        g_string_append_printf(s, "close shown (%d): %d", k, closed);
        break;
    }
    case 5: {
        GtkWidget* b = close_button(app);
        if (b == NULL) {
            g_string_append(s, "no close button");
            break;
        }
        g_signal_emit_by_name(b, "clicked");
        g_string_append(s, "close button");
        break;
    }
    case 6: {
        GtkWidget* label = app->welcome_page != NULL ? gtk_notebook_get_tab_label(nb, app->welcome_page) : NULL;
        if (label == NULL) {
            g_string_append(s, "no label");
            break;
        }
        GListModel* ctls = gtk_widget_observe_controllers(label);
        for (guint k = 0; k < g_list_model_get_n_items(ctls); k++) {
            GtkEventController* c = g_list_model_get_item(ctls, k);
            if (GTK_IS_GESTURE_CLICK(c)) g_signal_emit_by_name(c, "released", 1, 2.0, 2.0);
            g_object_unref(c);
        }
        g_object_unref(ctls);
        g_string_append(s, "label middle click");
        break;
    }
    case 7: case 8: case 9: {
        gint k = gtk_side_pick(app->num_workspaces);
        VirtualLayout* ws = gtk_side_pick(20) == 0 ? NULL : &app->workspaces[k];
        gint op = gtk_side_pick(3);
        if (op == 0) {
            g_string_append_printf(s, "ws %d hidden", k);
            CALL(welcome_tab_workspace_hidden)(app, ws);
        } else if (op == 1) {
            /* At times a new page first: the page put aside comes back
             * while another is shown */
            if (gtk_side_pick(2) == 0) {
                g_string_append(s, "show, ");
                CALL(welcome_tab_show)(app);
            }
            g_string_append_printf(s, "ws %d shown", k);
            CALL(welcome_tab_workspace_shown)(app, ws);
        } else {
            g_string_append_printf(s, "ws %d removed", k);
            CALL(welcome_tab_workspace_removed)(app, ws);
        }
        if (gtk_side_pick(3) == 0) {
            app->current_ws = gtk_side_pick(app->num_workspaces);
            g_string_append_printf(s, ", current %d", app->current_ws);
        }
        break;
    }
    case 10: case 11: {
        app->default_editor_mode = gtk_side_pick(4);
        /* mapped again: another page, then back */
        gint cur = gtk_notebook_get_current_page(nb);
        gtk_notebook_set_current_page(nb, cur == 0 ? 1 : 0);
        gtk_side_settle(w->win);
        if (gtk_side_pick(3) != 0) gtk_notebook_set_current_page(nb, cur);
        g_string_append_printf(s, "mode %d", app->default_editor_mode);
        break;
    }
    case 12: {
        gint k = gtk_side_pick(gtk_notebook_get_n_pages(nb));
        gtk_notebook_set_current_page(nb, k);
        g_string_append_printf(s, "page %d", k);
        break;
    }
    case 13:
        gtk_widget_set_visible(app->viewer_box, !gtk_widget_get_visible(app->viewer_box));
        g_string_append_printf(s, "viewer %d", gtk_widget_get_visible(app->viewer_box));
        break;
    case 14:
        gtk_widget_grab_focus(w->entry);
        g_string_append(s, "focus entry");
        break;
    default:
        g_string_append(s, "idle");
        break;
    }
}

static GtkWidget* named_page(const gchar* name) {
    GtkWidget* p = gtk_label_new(name);
    gtk_widget_set_name(p, name);
    return p;
}

static void run(guint rounds) {
    static const gchar* const OTHERS[] = {"refs", "search", "help", "sysmon"};
    for (guint round = 0; round < rounds; round++) {
        World w = {0};
        AppData* app = w.app = g_new0(AppData, 1);
        chrome_events = layout_events = 0;
        app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, on_chrome);
        app_events_subscribe(app, APP_EVENT_LAYOUT_REBUILT, on_layout);
        app->num_workspaces = 1 + gtk_side_pick(3);
        app->current_ws = gtk_side_pick(app->num_workspaces);
        app->default_editor_mode = gtk_side_pick(4);
        app->notebook = gtk_notebook_new();
        gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), named_page("preview"), gtk_label_new("Preview"));
        for (guint i = 0; i < G_N_ELEMENTS(OTHERS); i++) {
            if (gtk_side_pick(3) != 0) continue;
            gint at = gtk_side_pick(gtk_notebook_get_n_pages(GTK_NOTEBOOK(app->notebook)) + 1);
            gtk_notebook_insert_page(GTK_NOTEBOOK(app->notebook), named_page(OTHERS[i]), gtk_label_new(OTHERS[i]), at);
        }
        app->viewer_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        gtk_widget_set_hexpand(app->viewer_box, TRUE);
        gtk_box_append(GTK_BOX(app->viewer_box), app->notebook);
        if (gtk_side_pick(4) == 0) gtk_widget_set_visible(app->viewer_box, FALSE);
        GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
        w.entry = gtk_entry_new();
        gtk_box_append(GTK_BOX(box), w.entry);
        gtk_box_append(GTK_BOX(box), app->viewer_box);
        w.win = gtk_window_new();
        gtk_window_set_child(GTK_WINDOW(w.win), box);
        gtk_window_set_default_size(GTK_WINDOW(w.win), 1100, 900);
        app->window = GTK_WINDOW(w.win);
        gtk_window_present(GTK_WINDOW(w.win));
        gboolean git = gtk_side_pick(2);
        if (git) {
            git_tab_init(app);
            GtkWidget* gp = git_tab_page(app);
            if (gp != NULL) {
                /* at a random place */
                gint n = gtk_notebook_get_n_pages(GTK_NOTEBOOK(app->notebook));
                gtk_notebook_reorder_child(GTK_NOTEBOOK(app->notebook), gp, gtk_side_pick(n));
            }
        }
        gtk_side_set_state(state_of, &w);
        gtk_side_settle(w.win);
        GString* s = g_string_new(NULL);
        gint steps = 6 + gtk_side_pick(16);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(17);
            if (app->welcome_page == NULL && gtk_side_pick(2) == 0) what = 0; /* mostly open */
            step(&w, s, what);
            gtk_side_settle(w.win);
            g_string_append_c(s, '\n');
            gchar* state = state_of(&w);
            g_string_append(s, state);
            g_free(state);
            g_string_replace(gtk_side_log, "[log 128 snapshot symbolic icon using mask]", "", 0);
            gchar* label = g_strdup_printf("round %u step %d (%d)", round, i, what);
            gtk_side_record(label, s->str);
            g_free(label);
            g_string_truncate(s, 0);
        }
        g_string_free(s, TRUE);
        gtk_side_set_state(NULL, NULL);
        for (gint k = 0; k < app->num_workspaces; k++) g_clear_object(&app->workspaces[k].welcome_page);
        gtk_window_destroy(GTK_WINDOW(w.win));
        gtk_side_wait(NULL, 50);
        if (git) git_tab_cleanup(app);
        app_events_free(app);
        /* app leaks */
    }
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "welcome_tab", run);
}
