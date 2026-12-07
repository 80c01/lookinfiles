/* Unit tests of focus_route (rust/lookin/src/widgets/focus_route.rs): the
 * area of the focus (explorer, preview, page, editor tab, terminal), the
 * tab of a page, tab steps over hidden pages, the widget a page focuses, the
 * panes given the focus back when a page closes, the history held, Escape
 * back from the Preview page, panel actions as events, and the keys of a
 * list page and of its filter field (their controllers called as GTK
 * would). Needs a display: skipped without one. */
#include "widgets/focus_route.h"
#include "core/app_events.h"
#include "display_test.h"

typedef struct {
    AppData* app;
    GtkWidget* win;
    GtkWidget* explorer;
    GtkWidget* preview_nb;
    GtkWidget* list_page;
    GtkWidget* list;
    GtkWidget* filter;
    GtkSingleSelection* sel;
    GtkWidget* marked_page;
    GtkWidget* marked;
    GtkWidget* hidden_page;
    GtkWidget* editor_nb;
    EditorTab tabs[2];
    GtkWidget* terms;
    GtkWidget* term;
} World;

static gint emitted[3];
static void on_next(AppData* app) {
    (void)app;
    emitted[0]++;
}
static void on_prev(AppData* app) {
    (void)app;
    emitted[1]++;
}
static void on_close(AppData* app) {
    (void)app;
    emitted[2]++;
}

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

static void setup_row(GtkSignalListItemFactory* f, GtkListItem* item, gpointer data) {
    (void)f;
    (void)data;
    gtk_list_item_set_child(item, gtk_label_new("row"));
}

static GtkWidget* new_list(gint n, GtkSingleSelection** out) {
    GtkStringList* rows = gtk_string_list_new(NULL);
    for (gint i = 0; i < n; i++) gtk_string_list_append(rows, "row");
    GtkSingleSelection* sel = gtk_single_selection_new(G_LIST_MODEL(rows));
    gtk_single_selection_set_autoselect(sel, FALSE);
    gtk_single_selection_set_can_unselect(sel, TRUE);
    gtk_single_selection_set_selected(sel, GTK_INVALID_LIST_POSITION);
    GtkListItemFactory* f = gtk_signal_list_item_factory_new();
    g_signal_connect(f, "setup", G_CALLBACK(setup_row), NULL);
    if (out != NULL) *out = sel;
    return gtk_list_view_new(GTK_SELECTION_MODEL(sel), f);
}

static void on_focus_widget(GObject* win, GParamSpec* pspec, gpointer data) {
    (void)win;
    (void)pspec;
    focus_route_focus_changed(data);
}

static World* world(void) {
    World* w = g_new0(World, 1);
    AppData* app = g_malloc0(sizeof(AppData));
    w->app = app;
    memset(emitted, 0, sizeof emitted);
    app_events_subscribe(app, APP_EVENT_FOCUS_NEXT_PANEL, on_next);
    app_events_subscribe(app, APP_EVENT_FOCUS_PREV_PANEL, on_prev);
    app_events_subscribe(app, APP_EVENT_CLOSE_TAB, on_close);
    GtkWidget* row = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);

    w->explorer = new_list(5, NULL);
    app->tree_view = w->explorer;
    gtk_box_append(GTK_BOX(row), w->explorer);

    w->preview_nb = gtk_notebook_new();
    app->notebook = w->preview_nb;
    GtkWidget* preview = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    app->text_view = gtk_text_view_new();
    focus_route_mark_nav(app->text_view);
    gtk_box_append(GTK_BOX(preview), app->text_view);
    gtk_notebook_append_page(GTK_NOTEBOOK(w->preview_nb), preview, NULL);
    w->list_page = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    w->filter = gtk_entry_new();
    gtk_box_append(GTK_BOX(w->list_page), w->filter);
    w->list = new_list(100, &w->sel);
    GtkWidget* scroll = gtk_scrolled_window_new();
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), w->list);
    gtk_widget_set_size_request(scroll, 200, 200);
    gtk_box_append(GTK_BOX(w->list_page), scroll);
    focus_route_attach_list(app, w->list, w->sel);
    focus_route_list_search(app, w->list, w->filter);
    gtk_notebook_append_page(GTK_NOTEBOOK(w->preview_nb), w->list_page, NULL);
    w->hidden_page = gtk_button_new();
    gtk_notebook_append_page(GTK_NOTEBOOK(w->preview_nb), w->hidden_page, NULL);
    gtk_widget_set_visible(w->hidden_page, FALSE);
    w->marked_page = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_box_append(GTK_BOX(w->marked_page), gtk_button_new_with_label("first"));
    w->marked = gtk_entry_new();
    focus_route_mark_focus(w->marked);
    gtk_box_append(GTK_BOX(w->marked_page), w->marked);
    gtk_notebook_append_page(GTK_NOTEBOOK(w->preview_nb), w->marked_page, NULL);
    focus_route_attach_notebook(app, w->preview_nb);
    gtk_box_append(GTK_BOX(row), w->preview_nb);

    w->editor_nb = gtk_notebook_new();
    gtk_notebook_set_group_name(GTK_NOTEBOOK(w->editor_nb), "editor-tabs");
    for (gint i = 0; i < 2; i++) {
        w->tabs[i].container = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
        w->tabs[i].view = gtk_text_view_new();
        gtk_box_append(GTK_BOX(w->tabs[i].container), w->tabs[i].view);
        gtk_notebook_append_page(GTK_NOTEBOOK(w->editor_nb), w->tabs[i].container, NULL);
        app->editors = g_list_append(app->editors, &w->tabs[i]);
    }
    gtk_box_append(GTK_BOX(row), w->editor_nb);

    w->terms = gtk_notebook_new();
    gtk_notebook_set_group_name(GTK_NOTEBOOK(w->terms), "term-tabs");
    w->term = gtk_entry_new();
    focus_route_mark_nav(w->term);
    gtk_notebook_append_page(GTK_NOTEBOOK(w->terms), w->term, NULL);
    gtk_box_append(GTK_BOX(row), w->terms);

    w->win = display_test_window(row);
    app->window = GTK_WINDOW(w->win);
    g_signal_connect(w->win, "notify::focus-widget", G_CALLBACK(on_focus_widget), app);
    spin(50);
    return w;
}

static void world_free(World* w) {
    g_signal_handlers_disconnect_by_func(w->win, on_focus_widget, w->app);
    /* The program's window outlives its idles; this one does not */
    w->app->window = NULL;
    gtk_window_destroy(GTK_WINDOW(w->win));
    spin(30);
    g_list_free(w->app->editors);
    /* app leaked: an idle of the module may still name it */
    g_free(w);
}

static FocusInfo info_of(World* w) {
    FocusInfo info;
    focus_route_get(w->app, &info);
    return info;
}

static void test_get(void) {
    if (no_display()) return;
    World* w = world();
    FocusInfo info;
    focus_route_get(NULL, &info);
    g_assert_cmpint(info.area, ==, FOCUS_AREA_NONE);

    gtk_widget_grab_focus(w->explorer);
    info = info_of(w);
    g_assert_cmpint(info.area, ==, FOCUS_AREA_EXPLORER);

    gtk_widget_grab_focus(w->app->text_view);
    info = info_of(w);
    g_assert_cmpint(info.area, ==, FOCUS_AREA_PREVIEW);
    g_assert_true(info.nav_keys);
    g_assert_true(info.notebook == GTK_NOTEBOOK(w->preview_nb));

    gtk_widget_grab_focus(w->tabs[1].view);
    info = info_of(w);
    g_assert_cmpint(info.area, ==, FOCUS_AREA_EDITOR);
    g_assert_true(info.tab == &w->tabs[1]);
    g_assert_true(info.page == w->tabs[1].container);
    g_assert_false(info.nav_keys);
    g_assert_true(focus_route_page_tab(w->app, w->tabs[0].container) == &w->tabs[0]);
    g_assert_null(focus_route_page_tab(w->app, w->list_page));

    /* A terminal page: none of the areas, its mark dropped */
    gtk_widget_grab_focus(w->term);
    info = info_of(w);
    g_assert_cmpint(info.area, ==, FOCUS_AREA_NONE);
    g_assert_false(info.nav_keys);
    world_free(w);
}

static void test_step_tab(void) {
    if (no_display()) return;
    World* w = world();
    GtkNotebook* nb = GTK_NOTEBOOK(w->preview_nb);
    gtk_notebook_set_current_page(nb, 1);
    /* Page 2 is hidden: 1 -> 3 */
    g_assert_true(focus_route_step_tab(w->app, nb, 1, TRUE));
    g_assert_cmpint(gtk_notebook_get_current_page(nb), ==, 3);
    spin(20);
    /* The page's marked widget took the focus */
    g_assert_true(gtk_widget_has_focus(w->marked) || gtk_widget_is_ancestor(gtk_window_get_focus(GTK_WINDOW(w->win)), w->marked));
    /* Wraps around: 3 -> 0 */
    g_assert_true(focus_route_step_tab(w->app, nb, 1, FALSE));
    g_assert_cmpint(gtk_notebook_get_current_page(nb), ==, 0);
    g_assert_true(focus_route_step_tab(w->app, nb, -1, FALSE));
    g_assert_cmpint(gtk_notebook_get_current_page(nb), ==, 3);
    g_assert_false(focus_route_step_tab(w->app, GTK_NOTEBOOK(w->terms), 1, TRUE));
    g_assert_false(focus_route_step_tab(w->app, NULL, 1, TRUE));
    world_free(w);
}

static void test_focus_page(void) {
    if (no_display()) return;
    World* w = world();
    focus_route_focus_page(w->app, w->tabs[0].container);
    g_assert_true(gtk_widget_has_focus(w->tabs[0].view));
    gtk_notebook_set_current_page(GTK_NOTEBOOK(w->preview_nb), 0);
    focus_route_focus_page(w->app, gtk_notebook_get_nth_page(GTK_NOTEBOOK(w->preview_nb), 0));
    g_assert_true(gtk_widget_has_focus(w->app->text_view));
    /* A list page: its list (not the filter field above it) */
    gtk_notebook_set_current_page(GTK_NOTEBOOK(w->preview_nb), 1);
    spin(20);
    gtk_single_selection_set_selected(w->sel, 3);
    focus_route_focus_page(w->app, w->list_page);
    GtkWidget* f = gtk_window_get_focus(GTK_WINDOW(w->win));
    g_assert_true(f == w->list || gtk_widget_is_ancestor(f, w->list));
    world_free(w);
}

static void test_return(void) {
    if (no_display()) return;
    World* w = world();
    /* (The window may have put its first focus there already: no change) */
    gtk_widget_grab_focus(w->app->text_view);
    spin(10);
    gtk_widget_grab_focus(w->explorer);
    spin(10);
    gtk_widget_grab_focus(w->tabs[0].view);
    spin(10);
    /* The pane before the tab: the explorer */
    GtkWidget* target = focus_route_return_target(w->app, w->tabs[0].container);
    g_assert_true(target == w->explorer);
    g_assert_null(focus_route_return_target(w->app, w->tabs[1].container)); /* not focused there */
    gtk_notebook_remove_page(GTK_NOTEBOOK(w->editor_nb), 0);
    w->app->editors = g_list_remove(w->app->editors, &w->tabs[0]);
    focus_route_return(w->app, target, NULL);
    GtkWidget* f = gtk_window_get_focus(GTK_WINDOW(w->win)); /* a row of the list, or the list */
    g_assert_true(f == w->explorer || gtk_widget_is_ancestor(f, w->explorer));

    /* Held (calls nest): the preview focused is not recorded; the pane
     * before the tab is then still the explorer */
    focus_route_hold_history(w->app, TRUE);
    focus_route_hold_history(w->app, TRUE);
    focus_route_hold_history(w->app, FALSE);
    gtk_widget_grab_focus(w->app->text_view);
    spin(10);
    focus_route_hold_history(w->app, FALSE);
    focus_route_hold_history(w->app, FALSE); /* never below 0: */
    focus_route_hold_history(w->app, TRUE);  /* held again */
    gtk_widget_grab_focus(w->term);          /* not recorded */
    spin(10);
    focus_route_hold_history(w->app, FALSE);
    gtk_widget_grab_focus(w->tabs[1].view);
    spin(10);
    GtkWidget* t2 = focus_route_return_target(w->app, w->tabs[1].container);
    g_assert_true(t2 == w->explorer);
    g_object_unref(t2);
    gtk_widget_grab_focus(w->explorer);
    spin(10);
    g_assert_null(focus_route_return_target(w->app, w->tabs[1].container)); /* the focus left */
    world_free(w);
}

static void test_preview_back(void) {
    if (no_display()) return;
    World* w = world();
    g_assert_false(focus_route_preview_back(w->app));
    gtk_widget_grab_focus(w->tabs[1].view);
    spin(10);
    focus_route_preview_from(w->app, w->tabs[1].view);
    spin(10);
    g_assert_true(gtk_widget_has_focus(w->app->text_view));
    g_assert_true(focus_route_preview_back(w->app));
    g_assert_true(gtk_widget_has_focus(w->tabs[1].view));
    g_assert_false(focus_route_preview_back(w->app)); /* once */
    /* The focus left the preview: no way back */
    focus_route_preview_from(w->app, w->explorer);
    spin(10);
    gtk_widget_grab_focus(w->tabs[1].view);
    spin(10);
    g_assert_false(focus_route_preview_back(w->app));
    world_free(w);
}

static void test_panel_action(void) {
    if (no_display()) return;
    World* w = world();
    focus_route_panel_action(w->app, NULL, NAV_PANEL_NEXT);
    focus_route_panel_action(w->app, NULL, NAV_PANEL_PREV);
    focus_route_panel_action(w->app, NULL, NAV_TAB_CLOSE);
    focus_route_panel_action(w->app, NULL, NAV_DOWN);
    focus_route_panel_action(NULL, NULL, NAV_PANEL_NEXT);
    g_assert_cmpint(emitted[0], ==, 1);
    g_assert_cmpint(emitted[1], ==, 1);
    g_assert_cmpint(emitted[2], ==, 1);
    gtk_notebook_set_current_page(GTK_NOTEBOOK(w->editor_nb), 0);
    focus_route_panel_action(w->app, w->tabs[0].view, NAV_TAB_NEXT);
    g_assert_cmpint(gtk_notebook_get_current_page(GTK_NOTEBOOK(w->editor_nb)), ==, 1);
    world_free(w);
}

/* key-pressed of the key controller of widget in phase, as GTK sends it */
static gboolean press(GtkWidget* widget, GtkPropagationPhase phase, guint keyval, GdkModifierType state) {
    GListModel* ctrls = gtk_widget_observe_controllers(widget);
    gboolean handled = FALSE;
    for (guint i = 0; i < g_list_model_get_n_items(ctrls); i++) {
        GtkEventController* c = g_list_model_get_item(ctrls, i);
        if (GTK_IS_EVENT_CONTROLLER_KEY(c) && gtk_event_controller_get_propagation_phase(c) == phase) {
            g_signal_emit_by_name(c, "key-pressed", keyval, 0, state, &handled);
        }
        g_object_unref(c);
    }
    g_object_unref(ctrls);
    return handled;
}

static void test_list_keys(void) {
    if (no_display()) return;
    World* w = world();
    gtk_notebook_set_current_page(GTK_NOTEBOOK(w->preview_nb), 1);
    spin(30);
    w->app->default_editor_mode = 0; /* Notepad */
    g_assert_true(press(w->list, GTK_PHASE_CAPTURE, GDK_KEY_Down, 0));
    g_assert_cmpuint(gtk_single_selection_get_selected(w->sel), ==, 0); /* none: the first */
    press(w->list, GTK_PHASE_CAPTURE, GDK_KEY_Down, 0);
    press(w->list, GTK_PHASE_CAPTURE, GDK_KEY_Down, 0);
    g_assert_cmpuint(gtk_single_selection_get_selected(w->sel), ==, 2);
    press(w->list, GTK_PHASE_CAPTURE, GDK_KEY_Up, 0);
    g_assert_cmpuint(gtk_single_selection_get_selected(w->sel), ==, 1);
    press(w->list, GTK_PHASE_CAPTURE, GDK_KEY_End, GDK_CONTROL_MASK);
    g_assert_cmpuint(gtk_single_selection_get_selected(w->sel), ==, 99);
    press(w->list, GTK_PHASE_CAPTURE, GDK_KEY_Home, GDK_CONTROL_MASK);
    g_assert_cmpuint(gtk_single_selection_get_selected(w->sel), ==, 0);
    /* Page Down: the rows shown less one */
    GtkAdjustment* adj = gtk_scrollable_get_vadjustment(GTK_SCROLLABLE(w->list));
    guint rows = (guint)(gtk_adjustment_get_page_size(adj) * 100 / gtk_adjustment_get_upper(adj));
    press(w->list, GTK_PHASE_CAPTURE, GDK_KEY_Page_Down, 0);
    g_assert_cmpuint(gtk_single_selection_get_selected(w->sel), ==, rows > 1 ? rows - 1 : 1);
    /* Enter is the list's */
    g_assert_false(press(w->list, GTK_PHASE_CAPTURE, GDK_KEY_Return, 0));
    /* F6: the next panel */
    press(w->list, GTK_PHASE_CAPTURE, GDK_KEY_F6, 0);
    g_assert_cmpint(emitted[0], ==, 1);
    /* Ctrl+F: the filter field, its text selected */
    gtk_editable_set_text(GTK_EDITABLE(w->filter), "ab");
    press(w->list, GTK_PHASE_CAPTURE, GDK_KEY_f, GDK_CONTROL_MASK);
    GtkWidget* f = gtk_window_get_focus(GTK_WINDOW(w->win));
    g_assert_true(f == w->filter || gtk_widget_is_ancestor(f, w->filter));
    /* Escape empties the field, then goes back to the list */
    g_assert_true(press(w->filter, GTK_PHASE_CAPTURE, GDK_KEY_Escape, 0));
    g_assert_cmpstr(gtk_editable_get_text(GTK_EDITABLE(w->filter)), ==, "");
    f = gtk_window_get_focus(GTK_WINDOW(w->win));
    g_assert_true(f == w->filter || gtk_widget_is_ancestor(f, w->filter));
    press(w->filter, GTK_PHASE_CAPTURE, GDK_KEY_Escape, 0);
    f = gtk_window_get_focus(GTK_WINDOW(w->win));
    g_assert_true(f == w->list || gtk_widget_is_ancestor(f, w->list));
    /* Down from the field: the list, on its first row when none is selected */
    gtk_single_selection_set_selected(w->sel, GTK_INVALID_LIST_POSITION);
    gtk_widget_grab_focus(w->filter);
    g_assert_true(press(w->filter, GTK_PHASE_CAPTURE, GDK_KEY_Down, 0));
    g_assert_cmpuint(gtk_single_selection_get_selected(w->sel), ==, 0);
    g_assert_false(press(w->filter, GTK_PHASE_CAPTURE, GDK_KEY_a, 0));
    world_free(w);
}

static void test_vim_prefix(void) {
    if (no_display()) return;
    World* w = world();
    gtk_notebook_set_current_page(GTK_NOTEBOOK(w->preview_nb), 1);
    spin(30);
    w->app->default_editor_mode = 1; /* Vim */
    gtk_widget_grab_focus(w->list);
    spin(10);
    press(w->list, GTK_PHASE_CAPTURE, GDK_KEY_G, GDK_SHIFT_MASK);
    g_assert_cmpuint(gtk_single_selection_get_selected(w->sel), ==, 99);
    g_assert_true(press(w->list, GTK_PHASE_CAPTURE, GDK_KEY_g, 0));
    g_assert_cmpint(w->app->nav_prefix, ==, NAV_PREFIX_G);
    press(w->list, GTK_PHASE_CAPTURE, GDK_KEY_g, 0);
    g_assert_cmpuint(gtk_single_selection_get_selected(w->sel), ==, 0);
    g_assert_cmpint(w->app->nav_prefix, ==, NAV_PREFIX_NONE);
    /* The focus moving drops a prefix */
    press(w->list, GTK_PHASE_CAPTURE, GDK_KEY_g, 0);
    gtk_widget_grab_focus(w->explorer);
    g_assert_cmpint(w->app->nav_prefix, ==, NAV_PREFIX_NONE);
    world_free(w);
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/focus_route/get", test_get);
    g_test_add_func("/focus_route/step_tab", test_step_tab);
    g_test_add_func("/focus_route/focus_page", test_focus_page);
    g_test_add_func("/focus_route/return", test_return);
    g_test_add_func("/focus_route/preview_back", test_preview_back);
    g_test_add_func("/focus_route/panel_action", test_panel_action);
    g_test_add_func("/focus_route/list_keys", test_list_keys);
    g_test_add_func("/focus_route/vim_prefix", test_vim_prefix);
    return g_test_run();
}
