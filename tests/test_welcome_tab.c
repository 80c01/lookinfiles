/* Unit tests of welcome_tab (rust/lookin/src/chrome/welcome_tab.rs): the
 * Welcome tab goes right after the Git tab (or the first page), shows the
 * viewer box, holds the focus; its texts (title, sections, the keys of the
 * global mode) follow the mode when the page is mapped again; the Close
 * button, a middle click on the tab and close_shown close it; workspaces
 * hidden, shown and removed. Needs a display: skipped without one. */
#include "chrome/welcome_tab.h"
#include "core/app_events.h"
#include "display_test.h"

#include <string.h>

static guint chrome_events, layout_events;

static void on_chrome(AppData* app) {
    (void)app;
    chrome_events++;
}

static void on_layout(AppData* app) {
    (void)app;
    layout_events++;
}

typedef struct {
    AppData* app;
    GtkWidget* win;
    GtkWidget* entry;
} World;

static void settle(void) {
    gint64 end = g_get_monotonic_time() + 100 * 1000;
    while (g_get_monotonic_time() < end) g_main_context_iteration(NULL, FALSE);
}

static GtkWidget* named_page(const gchar* name) {
    GtkWidget* p = gtk_label_new(name);
    gtk_widget_set_name(p, name);
    return p;
}

static void world_new(World* w) {
    AppData* app = w->app = g_new0(AppData, 1);
    chrome_events = layout_events = 0;
    app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, on_chrome);
    app_events_subscribe(app, APP_EVENT_LAYOUT_REBUILT, on_layout);
    app->num_workspaces = 2;
    app->notebook = gtk_notebook_new();
    gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), named_page("preview"), NULL);
    gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), named_page("other"), NULL);
    app->viewer_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_box_append(GTK_BOX(app->viewer_box), app->notebook);
    gtk_widget_set_visible(app->viewer_box, FALSE);
    GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    w->entry = gtk_entry_new();
    gtk_box_append(GTK_BOX(box), w->entry);
    gtk_box_append(GTK_BOX(box), app->viewer_box);
    /* Wide enough for the page's wrapped texts */
    w->win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(w->win), 1100, 900);
    gtk_window_set_child(GTK_WINDOW(w->win), box);
    gtk_window_present(GTK_WINDOW(w->win));
    app->window = GTK_WINDOW(w->win);
    settle();
}

static void world_free(World* w) {
    for (gint k = 0; k < w->app->num_workspaces; k++) g_clear_object(&w->app->workspaces[k].welcome_page);
    gtk_window_destroy(GTK_WINDOW(w->win));
    settle();
    app_events_free(w->app);
}

/* Every label's text under w, one per line */
static void texts(GString* s, GtkWidget* w) {
    if (GTK_IS_LABEL(w)) g_string_append_printf(s, "%s\n", gtk_label_get_text(GTK_LABEL(w)));
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) texts(s, c);
}

static gboolean has_text(AppData* app, const gchar* text) {
    GString* s = g_string_new(NULL);
    texts(s, app->welcome_page);
    gboolean found = strstr(s->str, text) != NULL;
    g_string_free(s, TRUE);
    return found;
}

static void test_show(void) {
    if (no_display()) return;
    World w;
    world_new(&w);
    AppData* app = w.app;
    GtkNotebook* nb = GTK_NOTEBOOK(app->notebook);
    app->default_editor_mode = EDITOR_MODE_VIM;
    welcome_tab_show(app);
    settle();
    g_assert_nonnull(app->welcome_page);
    g_assert_true(gtk_widget_get_visible(app->viewer_box));
    g_assert_cmpuint(layout_events, ==, 1);
    g_assert_cmpuint(chrome_events, ==, 2);
    /* No Git tab: after the first page */
    g_assert_cmpint(gtk_notebook_page_num(nb, app->welcome_page), ==, 1);
    g_assert_cmpint(gtk_notebook_get_current_page(nb), ==, 1);
    GtkWidget* focus = gtk_window_get_focus(GTK_WINDOW(w.win));
    g_assert_true(focus != NULL && gtk_widget_is_ancestor(focus, app->welcome_page));
    g_assert_true(has_text(app, "Welcome to LookinFiles"));
    g_assert_true(has_text(app, "Essential shortcuts (Vim)"));
    g_assert_true(has_text(app, "j / k"));
    g_assert_true(has_text(app, "Vim's keys: hjkl"));
    /* Shown again: the same page */
    GtkWidget* page = app->welcome_page;
    gtk_notebook_set_current_page(nb, 0);
    welcome_tab_show(app);
    settle();
    g_assert_true(app->welcome_page == page);
    g_assert_cmpint(gtk_notebook_get_n_pages(nb), ==, 3);
    g_assert_cmpint(gtk_notebook_get_current_page(nb), ==, 1);
    /* Org-mode: the Emacs keys, once mapped again */
    app->default_editor_mode = EDITOR_MODE_ORGMODE;
    gtk_notebook_set_current_page(nb, 0);
    settle();
    gtk_notebook_set_current_page(nb, 1);
    settle();
    g_assert_true(has_text(app, "Essential shortcuts (Emacs)"));
    g_assert_true(has_text(app, "C-x C-f"));
    g_assert_false(has_text(app, "j / k"));
    app->default_editor_mode = EDITOR_MODE_NOTEPAD;
    gtk_notebook_set_current_page(nb, 0);
    settle();
    gtk_notebook_set_current_page(nb, 1);
    settle();
    g_assert_true(has_text(app, "Essential shortcuts (Notepad)"));
    g_assert_true(has_text(app, "Ctrl+P"));
    /* close_shown: not when another page is current */
    gtk_notebook_set_current_page(nb, 2);
    settle();
    g_assert_false(welcome_tab_close_shown(app));
    gtk_notebook_set_current_page(nb, 1);
    settle();
    /* Nor when the page is current but not mapped (viewer hidden) */
    gtk_widget_set_visible(app->viewer_box, FALSE);
    settle();
    g_assert_false(welcome_tab_close_shown(app));
    gtk_widget_set_visible(app->viewer_box, TRUE);
    settle();
    g_assert_true(welcome_tab_close_shown(app));
    g_assert_null(app->welcome_page);
    g_assert_cmpint(gtk_notebook_get_n_pages(nb), ==, 2);
    g_assert_false(welcome_tab_close_shown(app));
    welcome_tab_show(NULL);
    world_free(&w);
}

static void test_close(void) {
    if (no_display()) return;
    World w;
    world_new(&w);
    AppData* app = w.app;
    GtkNotebook* nb = GTK_NOTEBOOK(app->notebook);
    welcome_tab_show(app);
    settle();
    /* The Close button of the header */
    GtkWidget* bar = gtk_widget_get_first_child(app->welcome_page);
    g_signal_emit_by_name(gtk_widget_get_last_child(bar), "clicked");
    settle();
    g_assert_null(app->welcome_page);
    g_assert_cmpint(gtk_notebook_get_n_pages(nb), ==, 2);
    /* A middle click on the tab label */
    welcome_tab_show(app);
    settle();
    GtkWidget* label = gtk_notebook_get_tab_label(nb, app->welcome_page);
    GListModel* ctls = gtk_widget_observe_controllers(label);
    for (guint k = 0; k < g_list_model_get_n_items(ctls); k++) {
        GtkEventController* c = g_list_model_get_item(ctls, k);
        if (GTK_IS_GESTURE_CLICK(c)) g_signal_emit_by_name(c, "released", 1, 2.0, 2.0);
        g_object_unref(c);
    }
    g_object_unref(ctls);
    settle();
    g_assert_null(app->welcome_page);
    world_free(&w);
}

static void test_workspaces(void) {
    if (no_display()) return;
    World w;
    world_new(&w);
    AppData* app = w.app;
    GtkNotebook* nb = GTK_NOTEBOOK(app->notebook);
    welcome_tab_show(app);
    settle();
    GtkWidget* page = app->welcome_page;
    welcome_tab_workspace_hidden(app, &app->workspaces[0]);
    g_assert_null(app->welcome_page);
    g_assert_true(app->workspaces[0].welcome_page == page);
    g_assert_cmpint(gtk_notebook_get_n_pages(nb), ==, 2);
    welcome_tab_workspace_shown(app, &app->workspaces[1]);
    g_assert_null(app->welcome_page);
    welcome_tab_workspace_shown(app, &app->workspaces[0]);
    g_assert_true(app->welcome_page == page);
    g_assert_null(app->workspaces[0].welcome_page);
    g_assert_cmpint(gtk_notebook_page_num(nb, page), ==, 1);
    /* Another workspace removed: the tab stays; the current one: it goes */
    app->current_ws = 0;
    welcome_tab_workspace_removed(app, &app->workspaces[1]);
    g_assert_true(app->welcome_page == page);
    welcome_tab_workspace_removed(app, &app->workspaces[0]);
    g_assert_null(app->welcome_page);
    g_assert_cmpint(gtk_notebook_get_n_pages(nb), ==, 2);
    welcome_tab_workspace_hidden(app, NULL);
    welcome_tab_workspace_shown(NULL, &app->workspaces[0]);
    world_free(&w);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    /* The page is measured once below its minimum height on its first show
     * (a GTK warning the C gave too, in the differential test as well):
     * warnings not fatal here, criticals still are */
    g_log_set_always_fatal(G_LOG_FATAL_MASK | G_LOG_LEVEL_CRITICAL);
    g_test_add_func("/welcome_tab/show", test_show);
    g_test_add_func("/welcome_tab/close", test_close);
    g_test_add_func("/welcome_tab/workspaces", test_workspaces);
    return g_test_run();
}
