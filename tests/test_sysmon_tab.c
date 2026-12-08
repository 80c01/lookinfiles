/* Unit tests of sysmon_tab (rust/lookin/src/sysmon/sysmon_tab.rs): the tab
 * opened after the help and search pages, shown and focused, the preview
 * panel shown with it; the cards filled after the first reading; closed by
 * sysmon_tab_close_shown() only when shown, by its close button and by a
 * middle click on its label; a workspace switch putting it aside and back,
 * a workspace removed dropping it. Needs a display: skipped without one. */
#include "sysmon/sysmon_tab.h"
#include "core/sysstat_host.h"
#include "display_test.h"

#include <string.h>

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

typedef struct {
    AppData* app;
    GtkWidget* win;
} World;

static World world_new(void) {
    World w;
    AppData* app = w.app = g_new0(AppData, 1);
    app->viewer_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    app->notebook = gtk_notebook_new();
    gtk_widget_set_vexpand(app->notebook, TRUE);
    gtk_box_append(GTK_BOX(app->viewer_box), app->notebook);
    GtkNotebook* nb = GTK_NOTEBOOK(app->notebook);
    gtk_notebook_append_page(nb, gtk_label_new("preview"), gtk_label_new("Preview"));
    app->help_page = gtk_label_new("help");
    gtk_notebook_append_page(nb, app->help_page, gtk_label_new("Help"));
    gtk_notebook_append_page(nb, gtk_label_new("other"), gtk_label_new("Other"));
    app->num_workspaces = 2;
    app->current_ws = 0;
    w.win = display_test_window(app->viewer_box);
    gtk_window_set_default_size(GTK_WINDOW(w.win), 1100, 800);
    app->window = GTK_WINDOW(w.win);
    return w;
}

static void world_free(World* w) {
    for (gint k = 0; k < 2; k++) sysmon_tab_workspace_removed(w->app, &w->app->workspaces[k]);
    gtk_window_destroy(GTK_WINDOW(w->win));
    spin(50);
}

static gboolean has_text(GtkWidget* w, const gchar* text) {
    if (GTK_IS_LABEL(w) && strstr(gtk_label_get_text(GTK_LABEL(w)), text) != NULL) return TRUE;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (has_text(c, text)) return TRUE;
    }
    return FALSE;
}

static GtkWidget* find_class(GtkWidget* w, const gchar* cls) {
    if (gtk_widget_has_css_class(w, cls)) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* found = find_class(c, cls);
        if (found != NULL) return found;
    }
    return NULL;
}

static GtkWidget* find_tooltip(GtkWidget* w, const gchar* tip) {
    if (g_strcmp0(gtk_widget_get_tooltip_text(w), tip) == 0) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* found = find_tooltip(c, tip);
        if (found != NULL) return found;
    }
    return NULL;
}

static void test_open(void) {
    if (no_display()) return;
    if (!sysstat_host_available()) return;
    World w = world_new();
    AppData* app = w.app;
    GtkNotebook* nb = GTK_NOTEBOOK(app->notebook);
    gtk_widget_set_visible(app->viewer_box, FALSE);
    g_assert_false(sysmon_tab_is_open(app));
    g_assert_false(sysmon_tab_close_shown(app)); /* nothing to close */
    sysmon_tab_show(app);
    spin(50);
    g_assert_true(sysmon_tab_is_open(app));
    g_assert_true(gtk_widget_get_visible(app->viewer_box));
    g_assert_nonnull(app->sysmon_page);
    /* After the help page, before the others */
    g_assert_cmpint(gtk_notebook_page_num(nb, app->sysmon_page), ==, 2);
    g_assert_cmpint(gtk_notebook_get_current_page(nb), ==, 2);
    g_assert_true(gtk_widget_has_css_class(app->sysmon_page, "sysmon"));
    g_assert_true(has_text(app->sysmon_page, "System Monitor"));
    /* Shown again: the same page */
    GtkWidget* page = app->sysmon_page;
    gtk_notebook_set_current_page(nb, 0);
    sysmon_tab_show(app);
    g_assert_true(app->sysmon_page == page);
    g_assert_cmpint(gtk_notebook_get_n_pages(nb), ==, 4);
    g_assert_cmpint(gtk_notebook_get_current_page(nb), ==, 2);
    /* The cards after the first reading */
    gint64 end = g_get_monotonic_time() + 6 * G_USEC_PER_SEC;
    while (!has_text(app->sysmon_page, "cores") && g_get_monotonic_time() < end) spin(50);
    GtkWidget* title = find_class(app->sysmon_page, "sysmon-card-title");
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(title)), ==, "CPU");
    GtkWidget* card = gtk_widget_get_parent(gtk_widget_get_parent(gtk_widget_get_parent(title)));
    GtkWidget* next = gtk_widget_get_next_sibling(card); /* the memory card's flow box child */
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(find_class(next, "sysmon-card-title"))), ==, "Memory");
    g_assert_true(has_text(app->sysmon_page, " cores, busiest at ") || has_text(app->sysmon_page, " core, busiest at "));
    /* The swap bar: its colour class depends on the machine's swap use */
    GtkWidget* swap = find_tooltip(app->sysmon_page, "Swap in use");
    g_assert_true(GTK_IS_LEVEL_BAR(swap));
    GtkWidget* value = find_class(app->sysmon_page, "sysmon-card-value");
    g_assert_nonnull(value);
    g_assert_true(g_str_has_suffix(gtk_label_get_text(GTK_LABEL(value)), "%"));
    world_free(&w);
}

static void middle_click(GtkWidget* label) {
    GListModel* list = gtk_widget_observe_controllers(label);
    for (guint i = 0; i < g_list_model_get_n_items(list); i++) {
        GtkEventController* c = g_list_model_get_item(list, i);
        if (GTK_IS_GESTURE_CLICK(c) && gtk_gesture_single_get_button(GTK_GESTURE_SINGLE(c)) == GDK_BUTTON_MIDDLE) {
            g_signal_emit_by_name(c, "released", 1, 2.0, 2.0);
        }
        g_object_unref(c);
    }
    g_object_unref(list);
}

static void test_close(void) {
    if (no_display()) return;
    if (!sysstat_host_available()) return;
    World w = world_new();
    AppData* app = w.app;
    GtkNotebook* nb = GTK_NOTEBOOK(app->notebook);
    /* Not shown: close_shown leaves it */
    sysmon_tab_show(app);
    gtk_notebook_set_current_page(nb, 0);
    g_assert_false(sysmon_tab_close_shown(app));
    g_assert_true(sysmon_tab_is_open(app));
    /* Shown: closed */
    gtk_notebook_set_current_page(nb, 2);
    g_assert_true(sysmon_tab_close_shown(app));
    g_assert_false(sysmon_tab_is_open(app));
    g_assert_null(app->sysmon_page);
    g_assert_cmpint(gtk_notebook_get_n_pages(nb), ==, 3);
    /* The close button: the header's last child */
    sysmon_tab_show(app);
    GtkWidget* header = gtk_widget_get_first_child(app->sysmon_page);
    g_assert_true(gtk_widget_has_css_class(header, "sysmon-header"));
    GtkWidget* button = gtk_widget_get_last_child(header);
    g_assert_cmpstr(gtk_widget_get_tooltip_text(button), ==, "Close System Monitor");
    g_signal_emit_by_name(button, "clicked");
    spin(30);
    g_assert_false(sysmon_tab_is_open(app));
    /* A middle click on the tab's label */
    sysmon_tab_show(app);
    middle_click(gtk_notebook_get_tab_label(nb, app->sysmon_page));
    spin(30);
    g_assert_false(sysmon_tab_is_open(app));
    sysmon_tab_show(NULL);
    g_assert_false(sysmon_tab_is_open(NULL));
    g_assert_false(sysmon_tab_close_shown(NULL));
    world_free(&w);
}

static void test_workspaces(void) {
    if (no_display()) return;
    if (!sysstat_host_available()) return;
    World w = world_new();
    AppData* app = w.app;
    GtkNotebook* nb = GTK_NOTEBOOK(app->notebook);
    sysmon_tab_show(app);
    GtkWidget* page = app->sysmon_page;
    /* Workspace 0 left: the tab put aside */
    sysmon_tab_workspace_hidden(app, &app->workspaces[0]);
    g_assert_false(sysmon_tab_is_open(app));
    g_assert_true(app->workspaces[0].sysmon_page == page);
    g_assert_cmpint(gtk_notebook_get_n_pages(nb), ==, 3);
    /* Workspace 1 shown: no tab; its own one opened, then put aside */
    sysmon_tab_workspace_shown(app, &app->workspaces[1]);
    g_assert_false(sysmon_tab_is_open(app));
    sysmon_tab_show(app);
    GtkWidget* other = app->sysmon_page;
    g_assert_true(other != page);
    sysmon_tab_workspace_hidden(app, &app->workspaces[1]);
    g_assert_true(app->workspaces[1].sysmon_page == other);
    /* Workspace 0 back: its tab back, in its place */
    sysmon_tab_workspace_shown(app, &app->workspaces[0]);
    g_assert_true(app->sysmon_page == page);
    g_assert_null(app->workspaces[0].sysmon_page);
    g_assert_cmpint(gtk_notebook_page_num(nb, page), ==, 2);
    /* Workspace 1 removed: its tab goes */
    sysmon_tab_workspace_removed(app, &app->workspaces[1]);
    g_assert_null(app->workspaces[1].sysmon_page);
    g_assert_true(sysmon_tab_is_open(app));
    world_free(&w);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/sysmon_tab/open", test_open);
    g_test_add_func("/sysmon_tab/close", test_close);
    g_test_add_func("/sysmon_tab/workspaces", test_workspaces);
    return g_test_run();
}
