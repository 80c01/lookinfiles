/* Differential test of help (tools/rust_difftest.sh src/chrome/help.c), on
 * the frame of gtk_side.h.
 *
 * Each side: a window with the workspace box holding the main paned
 * (explorer box with the explorer list, the viewer box with its text view)
 * and the help panel create_help_panel() makes beside it; the global editor
 * mode at random; the real games module (the help panel's code unlocks
 * Game Mode).
 *
 * Every 10 rounds the whole unfiltered cheat sheet of each mode is
 * compared (KEY_HELP entry by entry: sections, keys, descriptions).
 *
 * Random steps: toggle_help_panel() (NULL app, no panel), keys on the
 * panel's key controller (?, Escape, Enter, the search keys of the three
 * modes: Ctrl+F, /, C-s, C-r; letters, arrows and the Game Mode code, with
 * modifiers), the focus in the filter field or not, text typed in the
 * filter field (words of sections, keys and descriptions, upper case,
 * accents, several words, nothing matching, blanks), the close button,
 * the global editor mode changed, the explorer or viewer box hidden, the
 * paned moved. Compared after each step: the panel's visibility and widget
 * dump (the title, every section, key and description label, the filter
 * text and selection, the no-match label), the focus, the workspace's main_frac, the
 * events (LAYOUT_CHANGED, CHROME_CHANGED, LAYOUT_REBUILT), the handled
 * flag of each key, game mode.
 *
 * Build: no wraps
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "chrome/help.h"
#include "core/app_events.h"
#include "gtk_side.h"

void c_create_help_panel(GtkWindow* parent, AppData* app);
void c_toggle_help_panel(AppData* app);
gboolean c_on_help_key_press(GtkEventControllerKey* controller, guint keyval, guint keycode, GdkModifierType state,
                             gpointer data);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

typedef struct {
    AppData* app;
    GtkWidget* win;
} World;

static guint ev_layout, ev_chrome, ev_rebuilt;

static void on_layout(AppData* app) {
    (void)app;
    ev_layout++;
}

static void on_chrome(AppData* app) {
    (void)app;
    ev_chrome++;
}

static void on_rebuilt(AppData* app) {
    (void)app;
    ev_rebuilt++;
}

static GtkWidget* find_type(GtkWidget* w, GType t) {
    if (w == NULL) return NULL;
    if (G_TYPE_CHECK_INSTANCE_TYPE(w, t)) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = find_type(c, t);
        if (f != NULL) return f;
    }
    return NULL;
}

static gchar* state_of(gpointer data) {
    World* w = data;
    AppData* app = w->app;
    GString* s = g_string_new(NULL);
    GtkWidget* focus = gtk_window_get_focus(GTK_WINDOW(w->win));
    const gchar* fname = focus == NULL                            ? "none"
                         : focus == GTK_WIDGET(app->tree_view)    ? "tree"
                         : focus == app->text_view                ? "text"
                         : focus == app->help_window              ? "panel"
                         : app->help_window != NULL && gtk_widget_is_ancestor(focus, app->help_window) ? "in panel"
                                                                                                       : G_OBJECT_TYPE_NAME(focus);
    g_string_append_printf(s, "focus %s events %u/%u/%u frac %.3f mode %d\n", fname, ev_layout, ev_chrome, ev_rebuilt,
                           app->workspaces[app->current_ws].main_frac, app->default_editor_mode);
    if (app->help_window != NULL) {
        gchar* dump = widget_dump(app->help_window);
        g_string_append(s, dump);
        g_free(dump);
        /* The filter field's selection (the search key selects its text) */
        GtkWidget* e = find_type(app->help_window, GTK_TYPE_SEARCH_ENTRY);
        gint a = 0, b = 0;
        if (e != NULL) gtk_editable_get_selection_bounds(GTK_EDITABLE(e), &a, &b);
        g_string_append_printf(s, "filter selection %d-%d\n", a, b);
    }
    return g_string_free(s, FALSE);
}

static void step(World* w, GString* s, gint what) {
    AppData* app = w->app;
    static const gchar* const TEXTS[] = {"", "vim", "  page DOWN ", "explorer", "ctrl+f", "zzzz", "é", "tab close",
                                         "Canvas tab", "?", " ", "game", "minimap", "Gg", "C-x"};
    static const guint KEYS[] = {GDK_KEY_question, GDK_KEY_Escape, GDK_KEY_Return, GDK_KEY_KP_Enter, GDK_KEY_f,
                                 GDK_KEY_slash, GDK_KEY_s, GDK_KEY_r, GDK_KEY_j, GDK_KEY_Up, GDK_KEY_Down,
                                 GDK_KEY_Left, GDK_KEY_Right, GDK_KEY_a, GDK_KEY_b, GDK_KEY_A, GDK_KEY_B, GDK_KEY_q};
    static const GdkModifierType MODS[] = {0, 0, 0, 0, GDK_CONTROL_MASK, GDK_CONTROL_MASK, GDK_SHIFT_MASK,
                                           GDK_ALT_MASK};
    switch (what) {
    case 0: case 1: case 2: {
        gboolean null_app = gtk_side_pick(25) == 0;
        CALL(toggle_help_panel)(null_app ? NULL : app);
        g_string_append_printf(s, "toggle%s", null_app ? " (null app)" : "");
        break;
    }
    case 3: case 4: case 5: case 6: {
        if (app->help_window == NULL) break;
        GListModel* ctls = gtk_widget_observe_controllers(app->help_window);
        GtkEventController* c = NULL;
        for (guint k = 0; k < g_list_model_get_n_items(ctls) && c == NULL; k++) {
            GtkEventController* x = g_list_model_get_item(ctls, k);
            if (GTK_IS_EVENT_CONTROLLER_KEY(x)) c = x;
            g_object_unref(x);
        }
        g_object_unref(ctls);
        gint presses = 1 + gtk_side_pick(3);
        g_string_append(s, "keys");
        /* now and then the Game Mode code */
        static const guint CODE[] = {GDK_KEY_Up, GDK_KEY_Up, GDK_KEY_Down, GDK_KEY_Down, GDK_KEY_Left, GDK_KEY_Right,
                                     GDK_KEY_Left, GDK_KEY_Right, GDK_KEY_a, GDK_KEY_b, GDK_KEY_Return};
        gboolean code = gtk_side_pick(8) == 0;
        if (code) presses = G_N_ELEMENTS(CODE);
        for (gint i = 0; i < presses && c != NULL; i++) {
            guint key = code ? CODE[i] : KEYS[gtk_side_pick(G_N_ELEMENTS(KEYS))];
            GdkModifierType mods = code ? 0 : MODS[gtk_side_pick(G_N_ELEMENTS(MODS))];
            gboolean handled = FALSE;
            g_signal_emit_by_name(c, "key-pressed", key, 0, mods, &handled);
            g_string_append_printf(s, " %s/%d:%d", gdk_keyval_name(key), mods, handled);
        }
        break;
    }
    case 7: case 8: {
        GtkWidget* e = app->help_window != NULL ? find_type(app->help_window, GTK_TYPE_SEARCH_ENTRY) : NULL;
        if (e == NULL) break;
        const gchar* t = GTK_SIDE_SOME(TEXTS);
        if (gtk_side_pick(2)) gtk_widget_grab_focus(e);
        gtk_editable_set_text(GTK_EDITABLE(e), t);
        g_signal_emit_by_name(e, "search-changed");
        g_string_append_printf(s, "filter '%s'", t);
        break;
    }
    case 9: {
        GtkWidget* b = app->help_window != NULL ? find_type(app->help_window, GTK_TYPE_BUTTON) : NULL;
        if (b == NULL) break;
        g_signal_emit_by_name(b, "clicked");
        g_string_append(s, "close button");
        break;
    }
    case 10:
        app->default_editor_mode = gtk_side_pick(4);
        g_string_append_printf(s, "mode %d", app->default_editor_mode);
        break;
    case 11: {
        gint k = gtk_side_pick(3);
        if (k == 0) gtk_widget_set_visible(app->left_vbox, !gtk_widget_get_visible(app->left_vbox));
        else if (k == 1) gtk_widget_set_visible(app->viewer_box, !gtk_widget_get_visible(app->viewer_box));
        else gtk_paned_set_position(GTK_PANED(app->main_paned), 50 + gtk_side_pick(800));
        g_string_append_printf(s, "layout %d: left %d viewer %d", k, gtk_widget_get_visible(app->left_vbox),
                               gtk_widget_get_visible(app->viewer_box));
        break;
    }
    case 12: {
        GtkWidget* e = app->help_window != NULL ? find_type(app->help_window, GTK_TYPE_SEARCH_ENTRY) : NULL;
        if (e != NULL && gtk_side_pick(2)) gtk_widget_grab_focus(e);
        else gtk_widget_grab_focus(GTK_WIDGET(app->tree_view));
        g_string_append(s, "focus");
        break;
    }
    default:
        g_string_append(s, "idle");
        break;
    }
}

static void run(guint rounds) {
    for (guint round = 0; round < rounds; round++) {
        World w = {0};
        AppData* app = w.app = g_new0(AppData, 1);
        ev_layout = ev_chrome = ev_rebuilt = 0;
        app_events_subscribe(app, APP_EVENT_LAYOUT_CHANGED, on_layout);
        app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, on_chrome);
        app_events_subscribe(app, APP_EVENT_LAYOUT_REBUILT, on_rebuilt);
        app->num_workspaces = 1 + gtk_side_pick(3);
        app->current_ws = gtk_side_pick(app->num_workspaces);
        for (gint k = 0; k < app->num_workspaces; k++) app->workspaces[k].main_frac = 0.3;
        app->default_editor_mode = gtk_side_pick(4);
        GtkStringList* rows = gtk_string_list_new((const gchar* const[]){"a", "b", "c", NULL});
        GtkListItemFactory* f = gtk_signal_list_item_factory_new();
        app->tree_view = GTK_WIDGET(
            gtk_list_view_new(GTK_SELECTION_MODEL(gtk_single_selection_new(G_LIST_MODEL(rows))), f));
        app->left_vbox = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        gtk_box_append(GTK_BOX(app->left_vbox), GTK_WIDGET(app->tree_view));
        app->text_view = gtk_text_view_new();
        app->viewer_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        gtk_box_append(GTK_BOX(app->viewer_box), app->text_view);
        app->main_paned = gtk_paned_new(GTK_ORIENTATION_HORIZONTAL);
        gtk_paned_set_start_child(GTK_PANED(app->main_paned), app->left_vbox);
        gtk_paned_set_end_child(GTK_PANED(app->main_paned), app->viewer_box);
        gtk_widget_set_hexpand(app->main_paned, TRUE);
        app->workspace_hbox = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
        gtk_box_append(GTK_BOX(app->workspace_hbox), app->main_paned);
        w.win = gtk_window_new();
        gtk_window_set_child(GTK_WINDOW(w.win), app->workspace_hbox);
        gtk_window_set_default_size(GTK_WINDOW(w.win), 1200, 900);
        app->window = GTK_WINDOW(w.win);
        gboolean no_panel = gtk_side_pick(15) == 0;
        if (!no_panel) {
            CALL(create_help_panel)(GTK_WINDOW(w.win), app);
            gtk_box_append(GTK_BOX(app->workspace_hbox), app->help_window);
        }
        gtk_window_present(GTK_WINDOW(w.win));
        gtk_side_set_state(state_of, &w);
        gtk_side_settle(w.win);
        GString* s = g_string_new(NULL);
        /* Every 10 rounds the whole cheat sheet of each mode (Notepad, Vim,
         * Emacs), unfiltered: KEY_HELP compared entry by entry */
        if (!no_panel && round % 10 == 0) {
            gint mode = app->default_editor_mode;
            for (gint m = 0; m < 3; m++) {
                app->default_editor_mode = m;
                CALL(toggle_help_panel)(app);
                gtk_side_wait(w.win, 200);
                gtk_side_settle(w.win);
                gchar* state = state_of(&w);
                gchar* label = g_strdup_printf("round %u table of mode %d", round, m);
                gtk_side_record(label, state);
                g_free(label);
                g_free(state);
                CALL(toggle_help_panel)(app);
                gtk_side_wait(w.win, 200);
                gtk_side_settle(w.win);
            }
            app->default_editor_mode = mode;
            ev_layout = ev_chrome = ev_rebuilt = 0;
        }
        if (no_panel) g_string_append(s, "no panel\n");
        gint steps = 6 + gtk_side_pick(16);
        for (gint i = 0; i < steps; i++) {
            gint what = gtk_side_pick(14);
            step(&w, s, what);
            /* The filter field's search-changed comes again after its delay
             * (150 ms) when its text was set (typed, or emptied by a toggle) */
            gtk_side_wait(w.win, 200);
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
        gtk_window_destroy(GTK_WINDOW(w.win));
        gtk_side_wait(NULL, 50);
        app_events_free(app);
        /* app leaks (the games state) */
    }
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    return gtk_side_main(argc, argv, "help", run);
}
