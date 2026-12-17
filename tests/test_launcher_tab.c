/* Unit tests of launcher_tab (rust/lookin/src/chrome/launcher_tab.rs), on
 * the real editor: the Applications tab opens in the notebook given, lists
 * the applications (the web browser greyed out with why when missing),
 * filters them by label, description or id (case ignored), moves the
 * selection with the keys of the search field (clamped), opens the
 * selected application in its place (Enter, a click) and closes on Escape
 * or a middle click; workspaces hidden, shown and removed; close_shown.
 * Needs a display: skipped without one. */
#include "chrome/launcher_tab.h"
#include "editor/editor.h"
#include "preview/browser.h"
#include "widgets/dialog.h"
#include "display_test.h"

#include <glib/gstdio.h>
#include <string.h>

static gchar* dir;

typedef struct {
    AppData* app;
    GtkWidget* win;
} World;

static GtkWidget* find_type(GtkWidget* root, GType type) {
    if (G_TYPE_CHECK_INSTANCE_TYPE(root, type)) return root;
    for (GtkWidget* c = gtk_widget_get_first_child(root); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = find_type(c, type);
        if (f != NULL) return f;
    }
    return NULL;
}

static void settle(void) {
    gint64 end = g_get_monotonic_time() + 100 * 1000;
    while (g_get_monotonic_time() < end) g_main_context_iteration(NULL, FALSE);
}

static void world_new(World* w) {
    AppData* app = w->app = g_new0(AppData, 1);
    app->num_workspaces = 2;
    app->current_ws = 0;
    app->default_editor_mode = EDITOR_MODE_NOTEPAD;
    app->settings.update_preview = TRUE;
    app->text_view = gtk_text_view_new();
    app->buffer = g_object_ref(gtk_text_view_get_buffer(GTK_TEXT_VIEW(app->text_view)));
    app->notebook = gtk_notebook_new();
    gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), gtk_label_new("preview"), gtk_label_new("Preview"));
    gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), gtk_label_new("other"), gtk_label_new("Other"));
    app->viewer_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_box_append(GTK_BOX(app->viewer_box), app->notebook);
    gtk_box_append(GTK_BOX(app->viewer_box), app->text_view);
    app->editor_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    gtk_box_append(GTK_BOX(box), app->viewer_box);
    gtk_box_append(GTK_BOX(box), app->editor_box);
    w->win = display_test_window(app_dialog_window_overlay_new(box));
    gtk_window_set_default_size(GTK_WINDOW(w->win), 900, 700);
    app->window = GTK_WINDOW(w->win);
    settle();
}

static void world_free(World* w) {
    for (gint k = 0; k < w->app->num_workspaces; k++) {
        g_clear_pointer(&w->app->workspaces[k].launcher_pages, g_ptr_array_unref);
    }
    gtk_window_destroy(GTK_WINDOW(w->win));
    settle();
    /* app and its editor tabs leak: their views may still be bound */
}

static GtkWidget* launcher_at(AppData* app, gint i) {
    GtkWidget* p = gtk_notebook_get_nth_page(GTK_NOTEBOOK(app->notebook), i);
    return p != NULL && gtk_widget_has_css_class(p, "launcher") ? p : NULL;
}

static GtkSingleSelection* sel_of(GtkWidget* page) {
    return GTK_SINGLE_SELECTION(gtk_list_view_get_model(GTK_LIST_VIEW(find_type(page, GTK_TYPE_LIST_VIEW))));
}

static void type_in(GtkWidget* page, const gchar* text) {
    GtkWidget* e = find_type(page, GTK_TYPE_SEARCH_ENTRY);
    gtk_editable_set_text(GTK_EDITABLE(e), text);
    g_signal_emit_by_name(e, "search-changed");
    settle();
}

static gboolean press(GtkWidget* page, guint key, GdkModifierType mods) {
    GtkWidget* e = find_type(page, GTK_TYPE_SEARCH_ENTRY);
    GListModel* ctls = gtk_widget_observe_controllers(e);
    GtkEventController* found = NULL;
    for (guint k = 0; k < g_list_model_get_n_items(ctls) && found == NULL; k++) {
        GtkEventController* c = g_list_model_get_item(ctls, k);
        if (GTK_IS_EVENT_CONTROLLER_KEY(c)) found = c;
        g_object_unref(c);
    }
    g_object_unref(ctls);
    g_assert_nonnull(found);
    gboolean handled = FALSE;
    g_object_ref(found);
    g_signal_emit_by_name(found, "key-pressed", key, 0, mods, &handled);
    g_object_unref(found);
    settle();
    return handled;
}

/* The title of the row at pos of the filtered list (the app's id) */
static const gchar* id_at(GtkWidget* page, guint pos) {
    GObject* item = g_list_model_get_item(G_LIST_MODEL(sel_of(page)), pos);
    const gchar* id = gtk_string_object_get_string(GTK_STRING_OBJECT(item));
    g_object_unref(item);
    return id;
}

static void test_list(void) {
    if (no_display()) return;
    World w;
    world_new(&w);
    AppData* app = w.app;
    launcher_tab_open(app, GTK_NOTEBOOK(app->notebook));
    settle();
    GtkNotebook* nb = GTK_NOTEBOOK(app->notebook);
    g_assert_cmpint(gtk_notebook_get_n_pages(nb), ==, 3);
    g_assert_cmpint(gtk_notebook_get_current_page(nb), ==, 2);
    GtkWidget* page = launcher_at(app, 2);
    g_assert_nonnull(page);
    g_assert_true(gtk_notebook_get_tab_reorderable(nb, page));
    GtkSingleSelection* sel = sel_of(page);
    g_assert_cmpuint(g_list_model_get_n_items(G_LIST_MODEL(sel)), ==, 8);
    g_assert_cmpstr(id_at(page, 0), ==, "web");
    g_assert_cmpuint(gtk_single_selection_get_selected(sel), ==, 0);
    /* The keys: clamped at both ends; with Ctrl: not the tab's */
    g_assert_true(press(page, GDK_KEY_Up, 0));
    g_assert_cmpuint(gtk_single_selection_get_selected(sel), ==, 0);
    g_assert_true(press(page, GDK_KEY_Page_Down, 0));
    g_assert_cmpuint(gtk_single_selection_get_selected(sel), ==, 5);
    g_assert_true(press(page, GDK_KEY_KP_Page_Down, 0));
    g_assert_cmpuint(gtk_single_selection_get_selected(sel), ==, 7);
    g_assert_true(press(page, GDK_KEY_KP_Up, 0));
    g_assert_cmpuint(gtk_single_selection_get_selected(sel), ==, 6);
    g_assert_false(press(page, GDK_KEY_Down, GDK_CONTROL_MASK));
    g_assert_false(press(page, GDK_KEY_a, 0));
    g_assert_cmpuint(gtk_single_selection_get_selected(sel), ==, 6);
    /* The filter: label, description, id; case and blanks ignored */
    type_in(page, "  EMACS ");
    g_assert_cmpuint(g_list_model_get_n_items(G_LIST_MODEL(sel)), ==, 1);
    g_assert_cmpstr(id_at(page, 0), ==, "emacs");
    type_in(page, "empty");
    g_assert_cmpuint(g_list_model_get_n_items(G_LIST_MODEL(sel)), ==, 5);
    g_assert_cmpuint(gtk_single_selection_get_selected(sel), ==, 0);
    type_in(page, "ipynb");
    g_assert_cmpuint(g_list_model_get_n_items(G_LIST_MODEL(sel)), ==, 0);
    GtkWidget* empty = gtk_widget_get_last_child(page);
    g_assert_true(gtk_widget_get_visible(empty));
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(empty)), ==, "No application matches");
    g_assert_true(press(page, GDK_KEY_Down, 0));
    type_in(page, "jupyter");
    g_assert_false(gtk_widget_get_visible(empty));
    g_assert_cmpstr(id_at(page, 0), ==, "jupyter");
    /* Escape closes it */
    g_assert_true(press(page, GDK_KEY_Escape, 0));
    g_assert_cmpint(gtk_notebook_get_n_pages(nb), ==, 2);
    world_free(&w);
}

static void test_open(void) {
    if (no_display()) return;
    World w;
    world_new(&w);
    AppData* app = w.app;
    GtkNotebook* nb = GTK_NOTEBOOK(app->notebook);
    gtk_notebook_set_current_page(nb, 0);
    launcher_tab_open(app, nb);
    settle();
    gtk_notebook_reorder_child(nb, launcher_at(app, 2), 1);
    /* Enter on Vim: an editor tab in Vim mode takes the tab's place */
    GtkWidget* page = launcher_at(app, 1);
    type_in(page, "vim");
    g_signal_emit_by_name(find_type(page, GTK_TYPE_SEARCH_ENTRY), "activate");
    settle();
    g_assert_cmpint(gtk_notebook_get_n_pages(nb), ==, 3);
    g_assert_null(launcher_at(app, 1));
    g_assert_cmpuint(g_list_length(app->editors), ==, 1);
    EditorTab* tab = app->editors->data;
    g_assert_cmpint(tab->mode, ==, EDITOR_MODE_VIM);
    g_assert_cmpint(gtk_notebook_page_num(nb, tab->container), ==, 1);
    g_assert_cmpint(gtk_notebook_get_current_page(nb), ==, 1);
    /* A click on Notepad, and on the web browser (left as it is without
     * a browser) */
    launcher_tab_open(app, nb);
    settle();
    page = launcher_at(app, 3);
    GtkWidget* list = find_type(page, GTK_TYPE_LIST_VIEW);
    g_signal_emit_by_name(list, "activate", 0u);
    settle();
    g_assert_true(launcher_at(app, 3) == page || browser_available());
    if (!browser_available()) {
        g_signal_emit_by_name(list, "activate", 7u);
        settle();
        g_assert_cmpuint(g_list_length(app->editors), ==, 2);
        g_assert_null(launcher_at(app, 3));
        g_assert_cmpint(gtk_notebook_get_current_page(nb), ==, 3);
    }
    /* An editor notebook: the tab goes there */
    GtkWidget* enb = editor_notebook_new(app);
    gtk_box_append(GTK_BOX(app->editor_box), enb);
    settle();
    launcher_tab_open(app, GTK_NOTEBOOK(enb));
    settle();
    g_assert_cmpint(gtk_notebook_get_n_pages(GTK_NOTEBOOK(enb)), ==, 1);
    g_assert_true(gtk_widget_has_css_class(gtk_notebook_get_nth_page(GTK_NOTEBOOK(enb), 0), "launcher"));
    launcher_tab_open(NULL, nb);
    launcher_tab_open(app, NULL);
    world_free(&w);
}

static void test_workspaces(void) {
    if (no_display()) return;
    World w;
    world_new(&w);
    AppData* app = w.app;
    GtkNotebook* nb = GTK_NOTEBOOK(app->notebook);
    launcher_tab_open(app, nb);
    launcher_tab_open(app, nb);
    settle();
    g_assert_cmpint(gtk_notebook_get_n_pages(nb), ==, 4);
    /* close_shown: the current one only, when the focus is in it or not */
    gtk_widget_grab_focus(app->text_view);
    gtk_notebook_set_current_page(nb, 0);
    settle();
    g_assert_false(launcher_tab_close_shown(app));
    gtk_notebook_set_current_page(nb, 3);
    settle();
    g_assert_true(launcher_tab_close_shown(app));
    g_assert_cmpint(gtk_notebook_get_n_pages(nb), ==, 3);
    launcher_tab_open(app, nb);
    settle();
    /* Hidden: both go aside; shown: back at their places */
    launcher_tab_workspace_hidden(app, &app->workspaces[0]);
    settle();
    g_assert_cmpint(gtk_notebook_get_n_pages(nb), ==, 2);
    g_assert_cmpuint(app->workspaces[0].launcher_pages->len, ==, 2);
    launcher_tab_workspace_shown(app, &app->workspaces[0]);
    settle();
    g_assert_cmpint(gtk_notebook_get_n_pages(nb), ==, 4);
    g_assert_nonnull(launcher_at(app, 2));
    g_assert_nonnull(launcher_at(app, 3));
    g_assert_true(app->workspaces[0].launcher_pages == NULL || app->workspaces[0].launcher_pages->len == 0);
    /* Removed: another workspace's tabs only; the current workspace's tabs go */
    launcher_tab_workspace_removed(app, &app->workspaces[1]);
    g_assert_cmpint(gtk_notebook_get_n_pages(nb), ==, 4);
    launcher_tab_workspace_hidden(app, &app->workspaces[0]);
    launcher_tab_workspace_removed(app, &app->workspaces[0]);
    g_assert_true(app->workspaces[0].launcher_pages == NULL || app->workspaces[0].launcher_pages->len == 0);
    launcher_tab_workspace_shown(app, &app->workspaces[0]);
    settle();
    g_assert_cmpint(gtk_notebook_get_n_pages(nb), ==, 2);
    /* A middle click on the label closes it */
    launcher_tab_open(app, nb);
    settle();
    GtkWidget* label = gtk_notebook_get_tab_label(nb, launcher_at(app, 2));
    GListModel* ctls = gtk_widget_observe_controllers(label);
    for (guint k = 0; k < g_list_model_get_n_items(ctls); k++) {
        GtkEventController* c = g_list_model_get_item(ctls, k);
        if (GTK_IS_GESTURE_CLICK(c)) g_signal_emit_by_name(c, "released", 1, 2.0, 2.0);
        g_object_unref(c);
    }
    g_object_unref(ctls);
    settle();
    g_assert_cmpint(gtk_notebook_get_n_pages(nb), ==, 2);
    g_assert_false(launcher_tab_close_shown(NULL));
    launcher_tab_workspace_hidden(app, NULL);
    world_free(&w);
}

int main(int argc, char** argv) {
    dir = g_dir_make_tmp("test-launcher-tab-XXXXXX", NULL);
    gchar* data = g_build_filename(dir, "data", NULL);
    g_setenv("XDG_DATA_HOME", data, TRUE);
    g_free(data);
    gchar* config = g_build_filename(dir, "config", NULL);
    g_setenv("XDG_CONFIG_HOME", config, TRUE);
    g_free(config);
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/launcher_tab/list", test_list);
    g_test_add_func("/launcher_tab/open", test_open);
    g_test_add_func("/launcher_tab/workspaces", test_workspaces);
    int status = g_test_run();
    gchar* argv_rm[] = {"rm", "-rf", dir, NULL};
    g_spawn_sync(NULL, argv_rm, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL, NULL, NULL, NULL, NULL);
    g_free(dir);
    return status;
}
