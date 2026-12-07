/* Unit tests of panels (rust/lookin/src/widgets/panels.rs): the navigation
 * style of each mode, the explorer's default width, the workspace width
 * and its fallbacks, the focused-panel and focused-notebook highlights
 * (the notebook of the editor focused last; one out of the list ignored),
 * a handle drag (pressed on the separator: the size badge, the fraction
 * recorded into the workspace, the layout events; released: the badge
 * hidden) and the fraction of another paned kept on it. The drag is told
 * through the click gesture's signals. Needs a display: skipped without
 * one. */
#include "widgets/panels.h"
#include "core/app_events.h"
#include "display_test.h"

static guint emits;

static void on_layout(AppData* app) {
    (void)app;
    emits++;
}

static void test_nav_style(void) {
    AppData app = {0};
    g_assert_cmpint(app_nav_style(NULL), ==, NAV_STYLE_NOTEPAD);
    app.default_editor_mode = EDITOR_MODE_VIM;
    g_assert_cmpint(app_nav_style(&app), ==, NAV_STYLE_VIM);
    app.default_editor_mode = EDITOR_MODE_EMACS;
    g_assert_cmpint(app_nav_style(&app), ==, NAV_STYLE_EMACS);
    app.default_editor_mode = EDITOR_MODE_ORGMODE;
    g_assert_cmpint(app_nav_style(&app), ==, NAV_STYLE_EMACS);
    app.default_editor_mode = 9;
    g_assert_cmpint(app_nav_style(&app), ==, NAV_STYLE_NOTEPAD);
    g_assert_cmpint(panels_explorer_default_width(NULL), ==, 0);
    g_assert_cmpint(panels_explorer_default_width(&app), ==, 0);
    g_assert_false(panels_is_resizing(NULL));
    g_assert_false(panels_is_resizing(&app));
    panels_free(NULL);
    panels_free(&app);
}

static void test_width(void) {
    if (no_display()) return;
    AppData app = {0};
    g_assert_cmpint(get_workspace_total_width(NULL), ==, 0);
    g_assert_cmpint(get_workspace_total_width(&app), ==, 0);
    /* Not laid out: the main paned (0) and a help panel shown but not
     * measured yet (400) */
    app.main_paned = g_object_ref_sink(gtk_paned_new(GTK_ORIENTATION_HORIZONTAL));
    app.help_window = g_object_ref_sink(gtk_box_new(GTK_ORIENTATION_VERTICAL, 0));
    g_assert_cmpint(get_workspace_total_width(&app), ==, 400);
    gtk_widget_set_visible(app.help_window, FALSE);
    g_assert_cmpint(get_workspace_total_width(&app), ==, 0);
    /* Laid out: the workspace box first */
    app.workspace_hbox = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    gtk_widget_set_size_request(app.workspace_hbox, 500, 100);
    GtkWidget* win = display_test_window(app.workspace_hbox);
    cairo_surface_destroy(display_test_render(app.workspace_hbox));
    g_assert_cmpint(get_workspace_total_width(&app), ==, gtk_widget_get_width(app.workspace_hbox));
    g_assert_cmpint(get_workspace_total_width(&app), >=, 500);
    /* Too narrow: the window */
    gtk_widget_set_size_request(app.workspace_hbox, 40, 100);
    gtk_window_set_default_size(GTK_WINDOW(win), 40, 100);
    cairo_surface_destroy(display_test_render(app.workspace_hbox));
    app.window = GTK_WINDOW(win);
    if (gtk_widget_get_width(app.workspace_hbox) <= 60 && gtk_widget_get_width(win) > 60) {
        g_assert_cmpint(get_workspace_total_width(&app), ==, gtk_widget_get_width(win));
    }
    gtk_window_destroy(GTK_WINDOW(win));
    g_object_unref(app.main_paned);
    g_object_unref(app.help_window);
}

/* A field in a new notebook page */
static GtkWidget* page(GtkWidget* nb) {
    GtkWidget* e = gtk_entry_new();
    gtk_notebook_append_page(GTK_NOTEBOOK(nb), e, NULL);
    return e;
}

static void test_highlight(void) {
    if (no_display()) return;
    AppData app = {0};
    app.left_vbox = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    GtkWidget* left_field = gtk_entry_new();
    gtk_box_append(GTK_BOX(app.left_vbox), left_field);
    app.editor_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    GtkWidget* editor_button = gtk_button_new_with_label("x");
    gtk_box_append(GTK_BOX(app.editor_box), editor_button);
    GtkWidget* nb_a = gtk_notebook_new();
    GtkWidget* nb_b = gtk_notebook_new();
    GtkWidget* field_a = page(nb_a);
    GtkWidget* field_b = page(nb_b);
    gtk_box_append(GTK_BOX(app.editor_box), nb_a);
    gtk_box_append(GTK_BOX(app.editor_box), nb_b);
    GtkWidget* top = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    gtk_box_append(GTK_BOX(top), app.left_vbox);
    gtk_box_append(GTK_BOX(top), app.editor_box);
    GtkWidget* outside = gtk_entry_new();
    gtk_box_append(GTK_BOX(top), outside);
    GtkWidget* win = display_test_window(top);
    app.window = GTK_WINDOW(win);

    gtk_widget_grab_focus(field_b);
    g_assert_true(update_active_panel_highlight(&app));
    g_assert_true(gtk_widget_has_css_class(app.editor_box, "panel-focused"));
    g_assert_true(gtk_widget_has_css_class(nb_b, "notebook-focused"));
    g_assert_false(gtk_widget_has_css_class(nb_a, "notebook-focused"));
    /* The same panel: FALSE */
    g_assert_false(update_active_panel_highlight(&app));
    /* Another panel */
    gtk_widget_grab_focus(left_field);
    g_assert_true(update_active_panel_highlight(&app));
    g_assert_true(gtk_widget_has_css_class(app.left_vbox, "panel-focused"));
    g_assert_false(gtk_widget_has_css_class(app.editor_box, "panel-focused"));
    g_assert_false(gtk_widget_has_css_class(nb_b, "notebook-focused"));

    /* Focus in the panel outside the notebooks: the notebook of the editor
     * focused last, when it is in the list, else the first one */
    EditorTab tab = {0};
    tab.container = field_b;
    app.last_focused_editor = &tab;
    gtk_widget_grab_focus(editor_button);
    g_assert_true(update_active_panel_highlight(&app));
    g_assert_true(gtk_widget_has_css_class(nb_a, "notebook-focused"));
    g_assert_false(gtk_widget_has_css_class(nb_b, "notebook-focused"));
    app.editors = g_list_append(NULL, &tab);
    g_assert_false(update_active_panel_highlight(&app));
    g_assert_true(gtk_widget_has_css_class(nb_b, "notebook-focused"));
    g_assert_false(gtk_widget_has_css_class(nb_a, "notebook-focused"));
    /* The last editor's notebook in another panel: the first one of this
     * panel */
    GtkWidget* nb_left = gtk_notebook_new();
    GtkWidget* field_left = page(nb_left);
    gtk_box_append(GTK_BOX(app.left_vbox), nb_left);
    tab.container = field_left;
    g_assert_false(update_active_panel_highlight(&app));
    g_assert_true(gtk_widget_has_css_class(nb_a, "notebook-focused"));
    g_assert_false(gtk_widget_has_css_class(nb_left, "notebook-focused"));
    tab.container = field_b;
    g_assert_false(update_active_panel_highlight(&app));
    g_assert_true(gtk_widget_has_css_class(nb_b, "notebook-focused"));
    (void)field_a;

    /* Outside every panel */
    gtk_widget_grab_focus(outside);
    g_assert_true(update_active_panel_highlight(&app));
    g_assert_false(gtk_widget_has_css_class(app.editor_box, "panel-focused"));
    g_assert_false(gtk_widget_has_css_class(nb_b, "notebook-focused"));
    g_assert_false(update_active_panel_highlight(&app));
    g_list_free(app.editors);
    gtk_window_destroy(GTK_WINDOW(win));
    panels_free(&app);
    g_assert_null(app.panels);
}

static GtkGesture* click_of(GtkWidget* w) {
    GListModel* list = gtk_widget_observe_controllers(w);
    GtkGesture* found = NULL;
    for (guint i = 0; i < g_list_model_get_n_items(list); i++) {
        GObject* c = g_list_model_get_item(list, i);
        if (GTK_IS_GESTURE_CLICK(c) && found == NULL) found = GTK_GESTURE(c);
        g_object_unref(c);
    }
    g_object_unref(list);
    return found;
}

/* The badge: the overlay's child named dim-window */
static GtkWidget* badge(GtkWidget* overlay) {
    for (GtkWidget* c = gtk_widget_get_first_child(overlay); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (g_strcmp0(gtk_widget_get_name(c), "dim-window") == 0) return c;
    }
    return NULL;
}

static GtkWidget* sized(gint w) {
    GtkWidget* b = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_widget_set_size_request(b, w, 200);
    gtk_widget_set_hexpand(b, TRUE);
    return b;
}

static void test_drag(void) {
    if (no_display()) return;
    AppData* app = g_malloc0(sizeof(AppData));
    emits = 0;
    app_events_subscribe(app, APP_EVENT_LAYOUT_CHANGED, on_layout);
    app->num_workspaces = 1;
    app->current_ws = 0;
    VirtualLayout* ws = &app->workspaces[0];
    ws->files_vis = TRUE;
    ws->preview_vis = TRUE;
    app->left_vbox = sized(100);
    app->main_paned = gtk_paned_new(GTK_ORIENTATION_HORIZONTAL);
    GtkWidget* other = gtk_paned_new(GTK_ORIENTATION_HORIZONTAL);
    gtk_paned_set_start_child(GTK_PANED(other), sized(50));
    gtk_paned_set_end_child(GTK_PANED(other), sized(50));
    gtk_paned_set_start_child(GTK_PANED(app->main_paned), app->left_vbox);
    gtk_paned_set_end_child(GTK_PANED(app->main_paned), other);
    app->workspace_hbox = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    gtk_box_append(GTK_BOX(app->workspace_hbox), app->main_paned);
    gtk_widget_set_hexpand(app->main_paned, TRUE);
    gtk_widget_set_size_request(app->workspace_hbox, 600, 200);
    GtkWidget* overlay = gtk_overlay_new();
    gtk_overlay_set_child(GTK_OVERLAY(overlay), app->workspace_hbox);
    panels_size_popup_attach(app, GTK_OVERLAY(overlay));
    wire_paned_controllers(app->main_paned, app);
    wire_paned_controllers(other, app);
    g_assert_true(gtk_paned_get_wide_handle(GTK_PANED(app->main_paned)));
    GtkWidget* win = display_test_window(overlay);
    app->window = GTK_WINDOW(win);
    gtk_paned_set_position(GTK_PANED(app->main_paned), 200);
    cairo_surface_destroy(display_test_render(overlay));
    /* Not dragging: a position set by the program is not recorded */
    g_assert_cmpfloat(ws->main_frac, ==, 0.0);
    g_assert_cmpuint(emits, ==, 0);

    /* Pressed on the separator: dragging, the badge shown */
    GtkGesture* click = click_of(app->main_paned);
    g_assert_nonnull(click);
    gdouble x = gtk_paned_get_position(GTK_PANED(app->main_paned)) + 2;
    g_signal_emit_by_name(click, "pressed", 1, x, 100.0);
    g_assert_true(panels_is_resizing(app));
    GtkWidget* b = badge(overlay);
    g_assert_nonnull(b);
    g_assert_true(gtk_widget_get_visible(b));
    const gchar* text = gtk_label_get_text(GTK_LABEL(gtk_widget_get_first_child(b)));
    g_assert_nonnull(strstr(text, "\xc3\x97"));
    g_assert_nonnull(strstr(text, "  |  "));
    /* Moved: the share recorded, a layout event */
    gtk_paned_set_position(GTK_PANED(app->main_paned), 300);
    gint total = get_workspace_total_width(app);
    g_assert_cmpfloat_with_epsilon(ws->main_frac, 300.0 / total, 1e-9);
    g_assert_cmpuint(emits, ==, 1);
    /* Kept 5 % from the edges */
    gtk_paned_set_position(GTK_PANED(app->main_paned), 1);
    g_assert_cmpfloat(ws->main_frac, ==, 0.05);
    /* Released: no longer dragging, the badge hidden */
    g_signal_emit_by_name(click, "released", 1, x, 100.0);
    g_assert_false(panels_is_resizing(app));
    g_assert_false(gtk_widget_get_visible(b));
    guint after = emits;
    gtk_paned_set_position(GTK_PANED(app->main_paned), 250);
    g_assert_cmpuint(emits, ==, after);

    /* Pressed far from the separator: no drag */
    g_signal_emit_by_name(click, "pressed", 1, 590.0, 100.0);
    g_assert_false(panels_is_resizing(app));

    /* Another paned: its share kept on it */
    cairo_surface_destroy(display_test_render(overlay));
    GtkGesture* click2 = click_of(other);
    gdouble x2 = gtk_paned_get_position(GTK_PANED(other)) + 2;
    g_signal_emit_by_name(click2, "pressed", 1, x2, 100.0);
    g_assert_true(panels_is_resizing(app));
    gint len = gtk_widget_get_width(other);
    gtk_paned_set_position(GTK_PANED(other), len / 4);
    gdouble* frac = g_object_get_data(G_OBJECT(other), "term-paned-frac");
    g_assert_nonnull(frac);
    g_assert_cmpfloat_with_epsilon(*frac, (gdouble)(len / 4) / len, 1e-9);
    g_signal_emit_by_name(click2, "released", 1, x2, 100.0);

    gtk_window_destroy(GTK_WINDOW(win));
    panels_free(app);
    app_events_free(app);
    g_free(app);
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/panels/nav_style", test_nav_style);
    g_test_add_func("/panels/width", test_width);
    g_test_add_func("/panels/highlight", test_highlight);
    g_test_add_func("/panels/drag", test_drag);
    return g_test_run();
}
