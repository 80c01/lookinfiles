/* Unit tests of new_tab_menu (rust/lookin/src/chrome/new_tab_menu.rs), on
 * the real editor and Applications tab: the + button goes at the end of a
 * notebook's tab bar (also of each editor notebook made after
 * new_tab_menu_init()), its menu lists Applications, Editor, Terminal and
 * Diagnostics (Terminal greyed out with why without VTE) and opens them in
 * that notebook; a menu of a notebook gone opens nothing. Needs a display:
 * skipped without one. */
#include "chrome/new_tab_menu.h"
#include "editor/editor.h"
#include "widgets/dialog.h"
#include "display_test.h"

#include <glib/gstdio.h>

typedef struct {
    AppData* app;
    GtkWidget* win;
} World;

static gchar* dir;

static void settle(void) {
    gint64 end = g_get_monotonic_time() + 100 * 1000;
    while (g_get_monotonic_time() < end) g_main_context_iteration(NULL, FALSE);
}

static void world_new(World* w) {
    AppData* app = w->app = g_new0(AppData, 1);
    app->num_workspaces = 1;
    app->default_editor_mode = EDITOR_MODE_EMACS;
    app->settings.update_preview = TRUE;
    app->text_view = gtk_text_view_new();
    app->buffer = g_object_ref(gtk_text_view_get_buffer(GTK_TEXT_VIEW(app->text_view)));
    app->notebook = gtk_notebook_new();
    gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), gtk_label_new("preview"), gtk_label_new("Preview"));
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
    editor_set_notebook_hook(NULL);
    gtk_window_destroy(GTK_WINDOW(w->win));
    settle();
    /* app and its editor tabs leak: their views may still be bound */
}

static GtkWidget* plus_of(GtkWidget* nb) {
    return gtk_notebook_get_action_widget(GTK_NOTEBOOK(nb), GTK_PACK_END);
}

/* The open menu's box of items */
static GtkWidget* menu_of(GtkWidget* plus) {
    for (GtkWidget* c = gtk_widget_get_first_child(plus); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (GTK_IS_POPOVER(c)) return gtk_popover_get_child(GTK_POPOVER(c));
    }
    return NULL;
}

static GtkWidget* item_at(GtkWidget* menu, gint k) {
    GtkWidget* c = gtk_widget_get_first_child(menu);
    for (gint i = 0; i < k; i++) c = gtk_widget_get_next_sibling(c);
    return c;
}

/* Click item k of menu. The popover is held meanwhile: its "closed"
 * handler unparents it, which frees it inside gtk_popover_popdown() when
 * nothing else holds it (the same in the C; GTK then warns about a freed
 * popover) */
static void click_item(GtkWidget* menu, gint k) {
    GtkWidget* popover = gtk_widget_get_ancestor(menu, GTK_TYPE_POPOVER);
    if (popover != NULL) g_object_ref(popover);
    g_signal_emit_by_name(item_at(menu, k), "clicked");
    if (popover != NULL) g_object_unref(popover);
}

static const gchar* item_text(GtkWidget* item) {
    return gtk_label_get_text(GTK_LABEL(gtk_button_get_child(GTK_BUTTON(item))));
}

static void test_menu(void) {
    if (no_display()) return;
    World w;
    world_new(&w);
    AppData* app = w.app;
    GtkNotebook* nb = GTK_NOTEBOOK(app->notebook);
    new_tab_menu_attach(NULL, nb);
    new_tab_menu_attach(app, NULL);
    g_assert_null(plus_of(app->notebook));
    new_tab_menu_attach(app, nb);
    GtkWidget* plus = plus_of(app->notebook);
    g_assert_nonnull(plus);
    g_assert_cmpstr(gtk_widget_get_name(plus), ==, "tab-new-btn");
    g_assert_false(gtk_widget_get_focusable(plus));
    g_assert_cmpstr(gtk_widget_get_tooltip_text(plus), ==, "New Tab");
    g_signal_emit_by_name(plus, "clicked");
    settle();
    GtkWidget* menu = menu_of(plus);
    g_assert_nonnull(menu);
    static const gchar* const ITEMS[] = {"Applications", "Editor", "Terminal", "Diagnostics"};
    for (gint k = 0; k < 4; k++) {
        GtkWidget* item = item_at(menu, k);
        g_assert_cmpstr(item_text(item), ==, ITEMS[k]);
        g_assert_cmpstr(gtk_widget_get_name(item), ==, "tab-context-btn");
    }
    g_assert_null(item_at(menu, 4));
#ifdef HAVE_VTE
    g_assert_true(gtk_widget_get_sensitive(item_at(menu, 2)));
#else
    g_assert_false(gtk_widget_get_sensitive(item_at(menu, 2)));
    g_assert_cmpstr(gtk_widget_get_tooltip_text(item_at(menu, 2)), ==, "Needs VTE for GTK 4");
#endif
    /* Editor: an editor tab in the mode of the Preferences; the menu goes */
    click_item(menu, 1);
    settle();
    g_assert_null(menu_of(plus));
    g_assert_cmpuint(g_list_length(app->editors), ==, 1);
    EditorTab* tab = app->editors->data;
    g_assert_cmpint(tab->mode, ==, EDITOR_MODE_EMACS);
    g_assert_cmpint(gtk_notebook_page_num(nb, tab->container), >=, 0);
    /* Applications: the Applications tab in that notebook */
    g_signal_emit_by_name(plus, "clicked");
    settle();
    click_item(menu_of(plus), 0);
    settle();
    GtkWidget* cur = gtk_notebook_get_nth_page(nb, gtk_notebook_get_current_page(nb));
    g_assert_true(gtk_widget_has_css_class(cur, "launcher"));
    world_free(&w);
}

static void test_editor_notebooks(void) {
    if (no_display()) return;
    World w;
    world_new(&w);
    AppData* app = w.app;
    GtkWidget* before = editor_notebook_new(app);
    gtk_box_append(GTK_BOX(app->editor_box), before);
    g_assert_null(plus_of(before));
    new_tab_menu_init();
    GtkWidget* enb = editor_notebook_new(app);
    gtk_box_append(GTK_BOX(app->editor_box), enb);
    settle();
    GtkWidget* plus = plus_of(enb);
    g_assert_nonnull(plus);
    /* Applications there */
    g_signal_emit_by_name(plus, "clicked");
    settle();
    click_item(menu_of(plus), 0);
    settle();
    g_assert_cmpint(gtk_notebook_get_n_pages(GTK_NOTEBOOK(enb)), ==, 1);
    g_assert_true(gtk_widget_has_css_class(gtk_notebook_get_nth_page(GTK_NOTEBOOK(enb), 0), "launcher"));
    /* A notebook taken out of the window while its menu is open: nothing */
    g_signal_emit_by_name(plus, "clicked");
    settle();
    GtkWidget* menu = menu_of(plus);
    g_object_ref(menu);
    g_object_ref(enb);
    gtk_box_remove(GTK_BOX(app->editor_box), enb);
    click_item(menu, 1);
    settle();
    g_assert_cmpuint(g_list_length(app->editors), ==, 0);
    g_object_unref(menu);
    g_object_unref(enb);
    world_free(&w);
}

int main(int argc, char** argv) {
    dir = g_dir_make_tmp("test-new-tab-menu-XXXXXX", NULL);
    gchar* data = g_build_filename(dir, "data", NULL);
    g_setenv("XDG_DATA_HOME", data, TRUE);
    g_free(data);
    gchar* config = g_build_filename(dir, "config", NULL);
    g_setenv("XDG_CONFIG_HOME", config, TRUE);
    g_free(config);
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/new_tab_menu/menu", test_menu);
    g_test_add_func("/new_tab_menu/editor_notebooks", test_editor_notebooks);
    int status = g_test_run();
    gchar* argv_rm[] = {"rm", "-rf", dir, NULL};
    g_spawn_sync(NULL, argv_rm, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL, NULL, NULL, NULL, NULL);
    g_free(dir);
    return status;
}
