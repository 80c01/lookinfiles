/* Unit tests of command_palette (rust/lookin/src/chrome/command_palette.rs):
 * not shown without an application, a window, or over another dialog; the
 * commands listed (without a tab only those that need none; with one, all,
 * their keys in Notepad mode only for the tab's commands), the query (the
 * order, the characters matched highlighted), the keys of the entry (move,
 * clamp, Ctrl+N / P / J / K, Escape; Ctrl+Q not swallowed), a command run
 * (Enter, Run, a row: Quit, Stop Task's notice, Themes opening the
 * Appearance page), the last run first next time, a command of a closed
 * tab not run. The dialogs and the commands are the real ones (the editor
 * tab is a fake one). Needs a display: skipped without one. */
#include "chrome/command_palette.h"
#include "chrome/preferences.h"
#include "core/app_events.h"
#include "core/settings_store.h"
#include "widgets/dialog.h"
#include "display_test.h"

#include <string.h>

static AppData* app;
static GtkWidget* win;
static GString* events;
static EditorTab tab;
static gchar* prefs_section;

static GtkWidget* find_nth(GtkWidget* w, GType t, gint* n) {
    if (G_TYPE_CHECK_INSTANCE_TYPE(w, t) && (*n)-- == 0) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = find_nth(c, t, n);
        if (f != NULL) return f;
    }
    return NULL;
}

static GtkWidget* nth(GtkWidget* w, GType t, gint n) {
    return find_nth(w, t, &n);
}

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

static void on_quit(AppData* a) {
    (void)a;
    g_string_append(events, "[quit]");
}

/* The palette shown on the window, or NULL */
static GtkWidget* palette(void) {
    GtkWidget* r = gtk_window_get_child(GTK_WINDOW(win));
    GtkWidget* found = NULL;
    for (gint i = 0;; i++) {
        GtkWidget* d = nth(r, APP_TYPE_DIALOG, i);
        if (d == NULL) break;
        if (gtk_widget_get_visible(d) && nth(d, GTK_TYPE_SEARCH_ENTRY, 0) != NULL) found = d;
    }
    return found;
}

/* A Preferences dialog: its section noted, cancelled */
static gboolean drive(gpointer data) {
    (void)data;
    GtkWidget* r = gtk_window_get_child(GTK_WINDOW(win));
    for (gint i = 0;; i++) {
        GtkWidget* d = nth(r, APP_TYPE_DIALOG, i);
        if (d == NULL) break;
        GtkWidget* stack = nth(d, GTK_TYPE_STACK, 0);
        if (!gtk_widget_get_visible(d) || stack == NULL) continue;
        g_free(prefs_section);
        prefs_section = g_strdup(gtk_stack_get_visible_child_name(GTK_STACK(stack)));
        app_dialog_response(APP_DIALOG(d), APP_RESPONSE_CANCEL);
        break;
    }
    return G_SOURCE_CONTINUE;
}

static GtkWidget* entry(void) { return nth(palette(), GTK_TYPE_SEARCH_ENTRY, 0); }
static GtkWidget* list(void) { return nth(palette(), GTK_TYPE_LIST_VIEW, 0); }
static GtkSingleSelection* selection(void) { return GTK_SINGLE_SELECTION(gtk_list_view_get_model(GTK_LIST_VIEW(list()))); }
static guint n_listed(void) { return g_list_model_get_n_items(G_LIST_MODEL(selection())); }
static guint selected(void) { return gtk_single_selection_get_selected(selection()); }

static const gchar* listed(guint pos) {
    GtkStringObject* o = g_list_model_get_item(G_LIST_MODEL(selection()), pos);
    const gchar* s = gtk_string_object_get_string(o);
    g_object_unref(o);
    return s;
}

/* The query the entry last reported */
static gchar* reported;

static void on_changed(GtkSearchEntry* e, gpointer data) {
    (void)data;
    g_free(reported);
    reported = g_strdup(gtk_editable_get_text(GTK_EDITABLE(e)));
}

/* q typed, once the entry reports it (after its search delay; replacing
 * the text reports the empty text at once on the way) */
static void query(const gchar* q) {
    g_assert_cmpstr(gtk_editable_get_text(GTK_EDITABLE(entry())), !=, q);
    g_clear_pointer(&reported, g_free);
    gulong id = g_signal_connect(entry(), "search-changed", G_CALLBACK(on_changed), NULL);
    gtk_editable_set_text(GTK_EDITABLE(entry()), q);
    gint64 end = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    while (g_strcmp0(reported, q) != 0 && g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
    g_signal_handler_disconnect(entry(), id);
    g_assert_cmpstr(reported, ==, q);
}

static gboolean key(guint keyval, GdkModifierType state) {
    gboolean handled = FALSE;
    GListModel* ctl = gtk_widget_observe_controllers(entry());
    for (guint i = 0; i < g_list_model_get_n_items(ctl); i++) {
        GObject* c = g_list_model_get_item(ctl, i);
        if (GTK_IS_EVENT_CONTROLLER_KEY(c) &&
            gtk_event_controller_get_propagation_phase(GTK_EVENT_CONTROLLER(c)) == GTK_PHASE_CAPTURE) {
            g_signal_emit_by_name(c, "key-pressed", keyval, 0, state, &handled);
        }
        g_object_unref(c);
    }
    g_object_unref(ctl);
    return handled;
}

/* The markup and the keys of the row drawn for the command listed first
 * (the list view's rows are recycled: found by their text) */
static void first_row(const gchar** markup, const gchar** keys) {
    const gchar* want = listed(0);
    *markup = NULL;
    *keys = NULL;
    for (GtkWidget* row = gtk_widget_get_first_child(list()); row != NULL; row = gtk_widget_get_next_sibling(row)) {
        GtkWidget* box = gtk_widget_get_first_child(row);
        if (box == NULL || !gtk_widget_get_visible(row)) continue;
        GtkWidget* label = gtk_widget_get_first_child(box);
        if (!GTK_IS_LABEL(label) || g_strcmp0(gtk_label_get_text(GTK_LABEL(label)), want) != 0) continue;
        *markup = gtk_label_get_label(GTK_LABEL(label));
        *keys = gtk_label_get_text(GTK_LABEL(gtk_widget_get_last_child(box)));
    }
    g_assert_nonnull(*markup);
}

static void setup(void) {
    if (app != NULL) return;
    events = g_string_new(NULL);
    app = g_new0(AppData, 1);
    app->num_workspaces = 1;
    settings_defaults(&app->settings);
    tab.view = gtk_text_view_new();
    tab.name = g_strdup("tab.txt");
    GtkWidget* box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_box_append(GTK_BOX(box), tab.view);
    win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(win), 820, 610);
    gtk_window_set_child(GTK_WINDOW(win), app_dialog_window_overlay_new(box));
    gtk_window_present(GTK_WINDOW(win));
    app->window = GTK_WINDOW(win);
    app_events_subscribe(app, APP_EVENT_QUIT, on_quit);
    g_timeout_add(10, drive, NULL);
}

static void set_tab(gboolean present, EditorMode mode) {
    g_list_free(app->editors);
    app->editors = present ? g_list_append(NULL, &tab) : NULL;
    app->last_focused_editor = present ? &tab : NULL;
    tab.mode = mode;
}

static void close_palette(void) {
    if (palette() != NULL) app_dialog_response(APP_DIALOG(palette()), APP_RESPONSE_CANCEL);
    spin(20);
    g_assert_null(palette());
}

static void test_not_shown(void) {
    if (no_display()) return;
    setup();
    command_palette_show(NULL);
    AppData bare = {0};
    command_palette_show(&bare);
    g_assert_null(palette());
    GtkWidget* other = app_dialog_new("Other", app->window, "_Close", APP_RESPONSE_CLOSE, NULL);
    app_dialog_present(APP_DIALOG(other));
    command_palette_show(app);
    g_assert_null(palette());
    app_dialog_destroy(APP_DIALOG(other));
}

static void test_listed(void) {
    if (no_display()) return;
    setup();
    /* No tab: the commands that need none, in the table's order */
    set_tab(FALSE, EDITOR_MODE_NOTEPAD);
    command_palette_show(app);
    g_assert_nonnull(palette());
    g_assert_cmpstr(gtk_search_entry_get_placeholder_text(GTK_SEARCH_ENTRY(entry())), ==, "Type part of a command");
    g_assert_cmpuint(n_listed(), ==, 12);
    g_assert_cmpstr(listed(0), ==, "Stop Debugging");
    g_assert_cmpstr(listed(11), ==, "Quit");
    g_assert_cmpuint(selected(), ==, 0);
    const gchar* markup;
    const gchar* keys;
    first_row(&markup, &keys);
    g_assert_cmpstr(markup, ==, "Stop Debugging");
    g_assert_cmpstr(keys, ==, "Shift+F5");
    close_palette();
    /* A tab in Notepad mode: all of them, with their keys */
    set_tab(TRUE, EDITOR_MODE_NOTEPAD);
    command_palette_show(app);
    g_assert_cmpuint(n_listed(), ==, 55);
    g_assert_cmpstr(listed(0), ==, "Format Document");
    first_row(&markup, &keys);
    g_assert_cmpstr(keys, ==, "Shift+Alt+F");
    close_palette();
    /* In Vim mode the tab's commands have keys of their own */
    set_tab(TRUE, EDITOR_MODE_VIM);
    command_palette_show(app);
    first_row(&markup, &keys);
    g_assert_cmpstr(keys, ==, "");
    query("quit");
    first_row(&markup, &keys);
    g_assert_cmpstr(keys, ==, "Ctrl+Q");
    close_palette();
}

static void test_query(void) {
    if (no_display()) return;
    setup();
    set_tab(TRUE, EDITOR_MODE_NOTEPAD);
    command_palette_show(app);
    query("fold all");
    g_assert_cmpuint(n_listed(), >=, 2);
    g_assert_cmpstr(listed(0), ==, "Fold All");
    g_assert_cmpstr(listed(1), ==, "Unfold All");
    g_assert_cmpuint(selected(), ==, 0);
    const gchar* markup;
    const gchar* keys;
    first_row(&markup, &keys);
    g_assert_nonnull(strstr(markup, "<b>F</b></span>"));
    g_assert_nonnull(strstr(markup, "<span foreground=\"#"));
    query("zzzz");
    g_assert_cmpuint(n_listed(), ==, 0);
    /* Nothing to move or run */
    g_assert_true(key(GDK_KEY_Down, 0));
    g_assert_true(key(GDK_KEY_Return, 0));
    g_assert_nonnull(palette());
    query("");
    g_assert_cmpuint(n_listed(), ==, 55);
    close_palette();
}

static void test_keys(void) {
    if (no_display()) return;
    setup();
    set_tab(TRUE, EDITOR_MODE_NOTEPAD);
    command_palette_show(app);
    g_assert_true(key(GDK_KEY_Down, 0));
    g_assert_cmpuint(selected(), ==, 1);
    g_assert_true(key(GDK_KEY_n, GDK_CONTROL_MASK));
    g_assert_true(key(GDK_KEY_J, GDK_CONTROL_MASK));
    g_assert_cmpuint(selected(), ==, 3);
    g_assert_true(key(GDK_KEY_p, GDK_CONTROL_MASK));
    g_assert_true(key(GDK_KEY_k, GDK_CONTROL_MASK));
    g_assert_cmpuint(selected(), ==, 1);
    g_assert_true(key(GDK_KEY_Page_Down, 0));
    g_assert_cmpuint(selected(), ==, 11);
    g_assert_true(key(GDK_KEY_Page_Up, 0));
    g_assert_true(key(GDK_KEY_Up, 0));
    g_assert_cmpuint(selected(), ==, 0);
    for (gint i = 0; i < 7; i++) key(GDK_KEY_KP_Page_Down, 0);
    g_assert_cmpuint(selected(), ==, 54);
    /* Letters go to the entry; Ctrl+Q is left to the window */
    g_assert_false(key(GDK_KEY_a, 0));
    g_assert_false(key(GDK_KEY_q, GDK_CONTROL_MASK));
    g_assert_true(key(GDK_KEY_Escape, 0));
    spin(20);
    g_assert_null(palette());
}

static void test_run(void) {
    if (no_display()) return;
    setup();
    set_tab(FALSE, EDITOR_MODE_NOTEPAD);
    /* Enter runs the selection */
    command_palette_show(app);
    query("quit");
    g_string_truncate(events, 0);
    g_assert_true(key(GDK_KEY_Return, 0));
    g_assert_cmpstr(events->str, ==, "[quit]");
    g_assert_null(palette());
    /* Run: Stop Task, none running */
    command_palette_show(app);
    query("stop task");
    app_dialog_response(APP_DIALOG(palette()), 1);
    g_assert_null(palette());
    g_assert_cmpstr(app_notice_get(app, NULL, NULL), ==, "No task is running");
    /* The last run first, then the one before, then the table */
    command_palette_show(app);
    g_assert_cmpstr(listed(0), ==, "Stop Task");
    g_assert_cmpstr(listed(1), ==, "Quit");
    g_assert_cmpstr(listed(2), ==, "Stop Debugging");
    close_palette();
    /* A row activated: Themes, the Appearance page (another section shown last) */
    preferences_show(app, "clock");
    g_assert_cmpstr(prefs_section, ==, "clock");
    command_palette_show(app);
    query("themes");
    g_signal_emit_by_name(list(), "activate", 0);
    g_assert_cmpstr(prefs_section, ==, "appearance");
    g_assert_null(palette());
    /* A command of a tab closed meanwhile: not run, not remembered */
    set_tab(TRUE, EDITOR_MODE_NOTEPAD);
    command_palette_show(app);
    query("toggle word wrap");
    g_assert_cmpstr(listed(0), ==, "Toggle Word Wrap");
    set_tab(FALSE, EDITOR_MODE_NOTEPAD);
    app_dialog_response(APP_DIALOG(palette()), 1);
    g_assert_null(palette());
    set_tab(TRUE, EDITOR_MODE_NOTEPAD);
    command_palette_show(app);
    g_assert_cmpstr(listed(0), ==, "Themes and Fonts…");
    close_palette();
    set_tab(FALSE, EDITOR_MODE_NOTEPAD);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    gchar* root = g_dir_make_tmp("palette-XXXXXX", NULL);
    g_setenv("HOME", root, TRUE);
    g_setenv("XDG_CONFIG_HOME", root, TRUE);
    g_setenv("XDG_DATA_HOME", root, TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/command_palette/not_shown", test_not_shown);
    g_test_add_func("/command_palette/listed", test_listed);
    g_test_add_func("/command_palette/query", test_query);
    g_test_add_func("/command_palette/keys", test_keys);
    g_test_add_func("/command_palette/run", test_run);
    int status = g_test_run();
    const gchar* rm_argv[] = {"rm", "-rf", root, NULL};
    g_spawn_sync(NULL, (gchar**)rm_argv, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL, NULL, NULL, NULL, NULL);
    g_free(root);
    return status;
}
