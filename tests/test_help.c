/* Unit tests of help (rust/lookin/src/chrome/help.rs): the cheat sheet
 * lists the keys of the global mode under their sections, filters them by
 * every word of the filter field (section, key or description), says when
 * none matches; toggle_help_panel() shows it with every key again, keeps
 * the explorer width, gives the focus back to the explorer or the viewer;
 * its keys: ? and Escape close, the search key of the mode goes to the
 * filter field, Escape or Enter there back to the panel. Needs a display:
 * skipped without one. */
#include "chrome/help.h"
#include "core/app_events.h"
#include "display_test.h"

#include <string.h>

typedef struct {
    AppData* app;
    GtkWidget* win;
} World;

static guint layout_events, rebuilt_events;

static void on_layout(AppData* app) {
    (void)app;
    layout_events++;
}

static void on_rebuilt(AppData* app) {
    (void)app;
    rebuilt_events++;
}

static void settle(void) {
    gint64 end = g_get_monotonic_time() + 100 * 1000;
    while (g_get_monotonic_time() < end) g_main_context_iteration(NULL, FALSE);
}

static void world_new(World* w, gint mode) {
    AppData* app = w->app = g_new0(AppData, 1);
    layout_events = rebuilt_events = 0;
    app_events_subscribe(app, APP_EVENT_LAYOUT_CHANGED, on_layout);
    app_events_subscribe(app, APP_EVENT_LAYOUT_REBUILT, on_rebuilt);
    app->num_workspaces = 1;
    app->workspaces[0].main_frac = 0.3;
    app->default_editor_mode = mode;
    GtkStringList* rows = gtk_string_list_new((const gchar* const[]){"a", "b", NULL});
    app->tree_view = GTK_WIDGET(gtk_list_view_new(GTK_SELECTION_MODEL(gtk_single_selection_new(G_LIST_MODEL(rows))),
                                                     gtk_signal_list_item_factory_new()));
    gtk_widget_set_focusable(GTK_WIDGET(app->tree_view), TRUE);
    app->left_vbox = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_widget_set_size_request(app->left_vbox, 100, -1);
    gtk_box_append(GTK_BOX(app->left_vbox), GTK_WIDGET(app->tree_view));
    app->text_view = gtk_text_view_new();
    app->viewer_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_box_append(GTK_BOX(app->viewer_box), app->text_view);
    app->main_paned = gtk_paned_new(GTK_ORIENTATION_HORIZONTAL);
    gtk_paned_set_start_child(GTK_PANED(app->main_paned), app->left_vbox);
    gtk_paned_set_end_child(GTK_PANED(app->main_paned), app->viewer_box);
    gtk_widget_set_hexpand(app->main_paned, TRUE);
    app->workspace_hbox = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    /* A field first: where GTK would put the focus left by the panel */
    gtk_box_append(GTK_BOX(app->workspace_hbox), gtk_entry_new());
    gtk_box_append(GTK_BOX(app->workspace_hbox), app->main_paned);
    create_help_panel(NULL, app);
    gtk_box_append(GTK_BOX(app->workspace_hbox), app->help_window);
    w->win = display_test_window(app->workspace_hbox);
    gtk_window_set_default_size(GTK_WINDOW(w->win), 1000, 700);
    app->window = GTK_WINDOW(w->win);
    gtk_paned_set_position(GTK_PANED(app->main_paned), 400);
    settle();
}

static void world_free(World* w) {
    gtk_window_destroy(GTK_WINDOW(w->win));
    settle();
    app_events_free(w->app);
}

static GtkWidget* find_type(GtkWidget* root, GType type) {
    if (G_TYPE_CHECK_INSTANCE_TYPE(root, type)) return root;
    for (GtkWidget* c = gtk_widget_get_first_child(root); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = find_type(c, type);
        if (f != NULL) return f;
    }
    return NULL;
}

/* The grid's labels, one per line (sections marked with #) */
static gchar* sheet(AppData* app) {
    GtkWidget* grid = find_type(app->help_window, GTK_TYPE_GRID);
    GString* s = g_string_new(NULL);
    for (GtkWidget* c = gtk_widget_get_first_child(grid); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        g_string_append_printf(s, "%s%s\n", gtk_widget_has_css_class(c, "help-section") ? "# " : "",
                               gtk_label_get_text(GTK_LABEL(c)));
    }
    return g_string_free(s, FALSE);
}

static gint count_lines(const gchar* text, const gchar* prefix) {
    gint n = 0;
    for (const gchar* p = text; p != NULL && *p != '\0'; p = strchr(p, '\n') != NULL ? strchr(p, '\n') + 1 : NULL) {
        if (g_str_has_prefix(p, prefix)) n++;
    }
    return n;
}

static void filter(AppData* app, const gchar* text) {
    GtkWidget* e = find_type(app->help_window, GTK_TYPE_SEARCH_ENTRY);
    gtk_editable_set_text(GTK_EDITABLE(e), text);
    g_signal_emit_by_name(e, "search-changed");
}

static gboolean press(AppData* app, guint key, GdkModifierType mods) {
    GListModel* ctls = gtk_widget_observe_controllers(app->help_window);
    GtkEventController* c = NULL;
    for (guint k = 0; k < g_list_model_get_n_items(ctls) && c == NULL; k++) {
        GtkEventController* x = g_list_model_get_item(ctls, k);
        if (GTK_IS_EVENT_CONTROLLER_KEY(x)) c = x;
        g_object_unref(x);
    }
    g_object_unref(ctls);
    gboolean handled = FALSE;
    g_signal_emit_by_name(c, "key-pressed", key, 0, mods, &handled);
    settle();
    return handled;
}

static void test_sheet(void) {
    if (no_display()) return;
    World w;
    world_new(&w, EDITOR_MODE_VIM);
    AppData* app = w.app;
    GtkWidget* title = g_object_get_data(G_OBJECT(app->help_window), "help-title");
    g_assert_cmpstr(gtk_label_get_label(GTK_LABEL(title)), ==, "<b>Keyboard Shortcuts</b> (Vim mode)");
    gchar* all = sheet(app);
    g_assert_true(g_str_has_prefix(all, "# Explorer panel\nDown / Up\nMove down / up\nj / k\nMove down / up\n"));
    g_assert_null(strstr(all, "\nC-n / C-p\n"));
    g_assert_nonnull(strstr(all, "\nEnter / Double-click\n"));
    g_assert_true(g_str_has_suffix(all, "Ctrl+Q\nQuit\n"));
    gint sections = count_lines(all, "# ");
    g_assert_cmpint(sections, >=, 8);
    g_free(all);
    /* Every word, in any field, case and accents ignored */
    filter(app, "  EXPLORER  page ");
    gchar* some = sheet(app);
    g_assert_cmpstr(some, ==, "# Explorer panel\nPage Down / Page Up\nPage down / up\nCtrl+F / Ctrl+B\nPage down / up\n");
    g_free(some);
    filter(app, "zzzz qqq");
    gchar* none = sheet(app);
    g_assert_cmpstr(none, ==, "No shortcut holds every word of the filter\n");
    g_free(none);
    /* Emacs: its keys, the title says so once shown again */
    app->default_editor_mode = EDITOR_MODE_ORGMODE;
    toggle_help_panel(app);
    settle();
    g_assert_true(gtk_widget_get_visible(app->help_window));
    g_assert_cmpstr(gtk_label_get_label(GTK_LABEL(title)), ==, "<b>Keyboard Shortcuts</b> (Emacs mode)");
    GtkWidget* e = find_type(app->help_window, GTK_TYPE_SEARCH_ENTRY);
    g_assert_cmpstr(gtk_editable_get_text(GTK_EDITABLE(e)), ==, "");
    all = sheet(app);
    g_assert_nonnull(strstr(all, "\nC-n / C-p\n"));
    g_assert_null(strstr(all, "\nj / k\n"));
    g_free(all);
    world_free(&w);
}

static void test_toggle(void) {
    if (no_display()) return;
    World w;
    world_new(&w, EDITOR_MODE_NOTEPAD);
    AppData* app = w.app;
    toggle_help_panel(NULL);
    g_assert_false(gtk_widget_get_visible(app->help_window));
    toggle_help_panel(app);
    settle();
    g_assert_true(gtk_widget_get_visible(app->help_window));
    g_assert_cmpuint(layout_events, ==, 1);
    g_assert_cmpuint(rebuilt_events, ==, 1);
    g_assert_cmpfloat_with_epsilon(app->workspaces[0].main_frac, 0.4, 0.01);
    g_assert_true(gtk_window_get_focus(GTK_WINDOW(w.win)) == app->help_window);
    /* Ctrl+F: the filter field; Enter there: back to the panel */
    g_assert_true(press(app, GDK_KEY_f, GDK_CONTROL_MASK));
    GtkWidget* e = find_type(app->help_window, GTK_TYPE_SEARCH_ENTRY);
    GtkWidget* focus = gtk_window_get_focus(GTK_WINDOW(w.win));
    g_assert_true(focus == e || gtk_widget_is_ancestor(focus, e));
    g_assert_false(press(app, GDK_KEY_question, 0)); /* typed into the field */
    g_assert_true(press(app, GDK_KEY_Return, 0));
    g_assert_true(gtk_window_get_focus(GTK_WINDOW(w.win)) == app->help_window);
    /* / is not the search key of Notepad */
    g_assert_false(press(app, GDK_KEY_slash, 0));
    g_assert_false(press(app, GDK_KEY_a, 0));
    /* ?: closed, the focus to the explorer */
    g_assert_true(press(app, GDK_KEY_question, 0));
    g_assert_false(gtk_widget_get_visible(app->help_window));
    focus = gtk_window_get_focus(GTK_WINDOW(w.win));
    g_assert_true(focus == app->tree_view || gtk_widget_is_ancestor(focus, app->tree_view));
    /* Explorer hidden: the focus to the viewer, on Escape */
    gtk_widget_set_visible(app->left_vbox, FALSE);
    toggle_help_panel(app);
    settle();
    g_assert_true(press(app, GDK_KEY_Escape, 0));
    g_assert_false(gtk_widget_get_visible(app->help_window));
    g_assert_true(gtk_window_get_focus(GTK_WINDOW(w.win)) == app->text_view);
    /* The close button */
    toggle_help_panel(app);
    settle();
    g_signal_emit_by_name(find_type(app->help_window, GTK_TYPE_BUTTON), "clicked");
    settle();
    g_assert_false(gtk_widget_get_visible(app->help_window));
    world_free(&w);
}

static void test_vim_keys(void) {
    if (no_display()) return;
    World w;
    world_new(&w, EDITOR_MODE_VIM);
    AppData* app = w.app;
    toggle_help_panel(app);
    settle();
    g_assert_true(press(app, GDK_KEY_slash, 0));
    GtkWidget* e = find_type(app->help_window, GTK_TYPE_SEARCH_ENTRY);
    GtkWidget* focus = gtk_window_get_focus(GTK_WINDOW(w.win));
    g_assert_true(focus == e || gtk_widget_is_ancestor(focus, e));
    g_assert_true(press(app, GDK_KEY_Escape, 0));
    g_assert_true(gtk_widget_get_visible(app->help_window));
    /* Keypad Enter in the field: back to the panel too */
    g_assert_true(press(app, GDK_KEY_slash, 0));
    g_assert_true(press(app, GDK_KEY_KP_Enter, 0));
    g_assert_true(gtk_window_get_focus(GTK_WINDOW(w.win)) == app->help_window);
    g_assert_true(press(app, GDK_KEY_Escape, 0));
    g_assert_false(gtk_widget_get_visible(app->help_window));
    world_free(&w);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/help/sheet", test_sheet);
    g_test_add_func("/help/toggle", test_toggle);
    g_test_add_func("/help/vim_keys", test_vim_keys);
    return g_test_run();
}
