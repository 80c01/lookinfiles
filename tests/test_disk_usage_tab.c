/* Unit tests of disk_usage_tab (rust/lookin/src/diskuse/disk_usage_tab.rs),
 * on a folder written here: the page inserted after the result pages and
 * shown (the preview panel shown when hidden), its header, its paneds
 * placed, the reading and its summary; a folder opened from the breakdown and the way up (button
 * and its sensitivity); F5, Escape, v; an entry excluded (the summary, the
 * include button and its tooltip) and included again; a group of the
 * statistics searched with the excluded entries as patterns; the page
 * closed (Ctrl+W only when current, its close button, a middle click on
 * its tab); the workspaces' pages put aside, back and removed; calls on
 * NULL. Needs a display: skipped without one. */
#include "diskuse/disk_usage_tab.h"
#include "core/app_events.h"
#include "diskuse/disk_usage_list.h"
#include "display_test.h"

#include <string.h>

static GString* calls;

static void on_chrome(AppData* app) {
    (void)app;
    g_string_append(calls, "[chrome]");
}

static void on_rebuilt(AppData* app) {
    g_string_append(calls, "[rebuilt]");
    app_layout_release(app);
}

static void on_search(AppData* app) {
    const DeepSearchRequest* r = app->deep_search_request;
    g_string_append_printf(calls, "[search %s exclude %s]", r->folder, r->exclude ? r->exclude : "-");
}

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

typedef struct {
    AppData* app;
    GtkWidget* win;
    GtkWidget* viewer;
    gchar* root;
} World;

static void write_file(const gchar* dir, const gchar* name, gsize size) {
    gchar* path = g_build_filename(dir, name, NULL);
    gchar* data = g_malloc0(size + 1);
    g_assert_true(g_file_set_contents(path, data, (gssize)size, NULL));
    g_free(data);
    g_free(path);
}

/* root: a.c (3000), sub/x.png (20000), sub/y.c (10), "a,b"/z (5) */
static void world_new(World* w, gboolean viewer_hidden) {
    calls = g_string_new(NULL);
    w->app = g_new0(AppData, 1);
    app_events_subscribe(w->app, APP_EVENT_CHROME_CHANGED, on_chrome);
    app_events_subscribe(w->app, APP_EVENT_LAYOUT_REBUILT, on_rebuilt);
    app_events_subscribe(w->app, APP_EVENT_RUN_DEEP_SEARCH, on_search);
    w->win = gtk_window_new();
    w->app->window = GTK_WINDOW(w->win);
    gtk_window_set_default_size(GTK_WINDOW(w->win), 1000, 700);
    w->viewer = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    w->app->viewer_box = w->viewer;
    w->app->notebook = gtk_notebook_new();
    gtk_widget_set_vexpand(w->app->notebook, TRUE);
    gtk_box_append(GTK_BOX(w->viewer), w->app->notebook);
    /* page 0, help (1), page 2 */
    for (gint i = 0; i < 3; i++) {
        GtkWidget* p = gtk_label_new("page");
        gtk_notebook_append_page(GTK_NOTEBOOK(w->app->notebook), p, gtk_label_new("page"));
        if (i == 1) w->app->help_page = p;
    }
    gtk_widget_set_visible(w->viewer, !viewer_hidden);
    gtk_window_set_child(GTK_WINDOW(w->win), w->viewer);
    gtk_window_present(GTK_WINDOW(w->win));
    w->app->num_workspaces = 2;
    w->root = g_dir_make_tmp("test_du_tab_XXXXXX", NULL);
    write_file(w->root, "a.c", 3000);
    gchar* sub = g_build_filename(w->root, "sub", NULL);
    g_mkdir(sub, 0755);
    write_file(sub, "x.png", 20000);
    write_file(sub, "y.c", 10);
    g_free(sub);
    gchar* ab = g_build_filename(w->root, "a,b", NULL);
    g_mkdir(ab, 0755);
    write_file(ab, "z", 5);
    g_free(ab);
    spin(50);
}

static void world_free(World* w) {
    gtk_window_destroy(GTK_WINDOW(w->win));
    spin(50);
    gchar* cmd = g_strdup_printf("rm -rf '%s'", w->root);
    g_assert_cmpint(system(cmd), ==, 0);
    g_free(cmd);
    g_free(w->root);
    g_string_free(calls, TRUE);
}

/* The header's buttons: up, read again, include, stop, close */
static GtkWidget* header_button(GtkWidget* page, gint k) {
    GtkWidget* bar = gtk_widget_get_first_child(page);
    gint n = 0;
    for (GtkWidget* c = gtk_widget_get_first_child(bar); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (GTK_IS_BUTTON(c) && n++ == k) return c;
    }
    return NULL;
}

static GtkWidget* title_of(GtkWidget* page) {
    return gtk_widget_get_next_sibling(gtk_widget_get_first_child(gtk_widget_get_first_child(page)));
}

static GtkWidget* progress_of(GtkWidget* page) {
    return gtk_widget_get_next_sibling(gtk_widget_get_first_child(page));
}

static const gchar* status_of(GtkWidget* page) {
    return gtk_label_get_text(GTK_LABEL(gtk_widget_get_next_sibling(progress_of(page))));
}

static const gchar* current_of(GtkWidget* page) {
    return gtk_label_get_text(GTK_LABEL(gtk_widget_get_next_sibling(gtk_widget_get_next_sibling(progress_of(page)))));
}

static GtkWidget* find(GtkWidget* w, GType type) {
    if (G_TYPE_CHECK_INSTANCE_TYPE(w, type)) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* found = find(c, type);
        if (found != NULL) return found;
    }
    return NULL;
}

static GtkWidget* find_label(GtkWidget* w, const gchar* text) {
    if (GTK_IS_LABEL(w) && g_strcmp0(gtk_label_get_text(GTK_LABEL(w)), text) == 0) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* found = find_label(c, text);
        if (found != NULL) return found;
    }
    return NULL;
}

static GtkWidget* nth_paned(GtkWidget* w, gint* k) {
    if (GTK_IS_PANED(w) && (*k)-- == 0) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* found = nth_paned(c, k);
        if (found != NULL) return found;
    }
    return NULL;
}

/* The paneds of the page: the breakdown and the statistics (0), the list
 * and the views (1) */
static GtkWidget* paned_of(GtkWidget* page, gint k) {
    return nth_paned(page, &k);
}

static gboolean reading(GtkWidget* page) {
    return gtk_widget_get_visible(header_button(page, 3));
}

static void wait_read(GtkWidget* page) {
    gint64 end = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    while (reading(page) && g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
    g_assert_false(reading(page));
    spin(20);
}

/* A paned's first placement and its max position then: the tab places it
 * once, at its first width; on a loaded machine a later layout can change
 * the width after that, and the placement stays */
typedef struct {
    gint pos;
    gint max;
} Placed;

static void on_placed(GObject* paned, GParamSpec* pspec, gpointer data) {
    (void)pspec;
    Placed* p = data;
    gboolean set = FALSE;
    g_object_get(paned, "position-set", &set, NULL);
    if (p->max >= 0 || !set) return; /* GTK's own placement before the tab's */
    p->pos = gtk_paned_get_position(GTK_PANED(paned));
    g_object_get(paned, "max-position", &p->max, NULL);
}

static void watch_placed(GtkWidget* paned, Placed* p) {
    p->pos = p->max = -1;
    g_signal_connect(paned, "notify::position", G_CALLBACK(on_placed), p);
}

static void wait_placed(Placed* p) {
    gint64 end = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    while (p->max < 0 && g_get_monotonic_time() < end) spin(10);
    g_assert_cmpint(p->max, >=, 100);
}

static gboolean key(GtkWidget* w, guint keyval, GdkModifierType mods) {
    GListModel* list = gtk_widget_observe_controllers(w);
    gboolean handled = FALSE;
    for (guint i = 0; i < g_list_model_get_n_items(list) && !handled; i++) {
        GtkEventController* c = g_list_model_get_item(list, i);
        if (GTK_IS_EVENT_CONTROLLER_KEY(c)) g_signal_emit_by_name(c, "key-pressed", keyval, 0, mods, &handled);
        g_object_unref(c);
    }
    g_object_unref(list);
    return handled;
}

/* Select the row named name of the breakdown */
static void select_row(GtkWidget* page, const gchar* name) {
    GtkWidget* view = find(page, GTK_TYPE_COLUMN_VIEW);
    GtkSingleSelection* sel = GTK_SINGLE_SELECTION(gtk_column_view_get_model(GTK_COLUMN_VIEW(view)));
    for (guint i = 0; i < g_list_model_get_n_items(G_LIST_MODEL(sel)); i++) {
        gtk_single_selection_set_selected(sel, i);
        gchar* n = disk_usage_list_selected_name(gtk_widget_get_parent(view));
        gboolean found = g_strcmp0(n, name) == 0;
        g_free(n);
        if (found) return;
    }
    g_assert_not_reached();
}

/* A right click on the row named name, then the item named item */
static void menu_item(GtkWidget* page, const gchar* name, const gchar* item) {
    GtkWidget* view = find(page, GTK_TYPE_COLUMN_VIEW);
    cairo_surface_destroy(display_test_render(view));
    GtkWidget* label = find_label(view, name);
    g_assert_nonnull(label);
    GtkWidget* cell = gtk_widget_get_parent(label);
    GListModel* list = gtk_widget_observe_controllers(cell);
    for (guint i = 0; i < g_list_model_get_n_items(list); i++) {
        GtkEventController* c = g_list_model_get_item(list, i);
        if (GTK_IS_GESTURE_CLICK(c)) g_signal_emit_by_name(c, "pressed", 1, 5.0, 5.0);
        g_object_unref(c);
    }
    g_object_unref(list);
    GtkWidget* pop = NULL;
    for (GtkWidget* c = gtk_widget_get_first_child(view); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (GTK_IS_POPOVER(c) && gtk_widget_get_visible(c)) pop = c;
    }
    g_assert_nonnull(pop);
    GtkWidget* l = find_label(pop, item);
    g_assert_nonnull(l);
    g_signal_emit_by_name(gtk_widget_get_ancestor(l, GTK_TYPE_BUTTON), "clicked");
    spin(100);
}

static void test_tab(void) {
    if (no_display()) return;
    World w;
    world_new(&w, TRUE);
    AppData* app = w.app;
    GtkNotebook* nb = GTK_NOTEBOOK(app->notebook);
    disk_usage_tab_show(app, w.root);
    GtkWidget* page = app->disk_usage_page;
    g_assert_nonnull(page);
    Placed body, split;
    watch_placed(paned_of(page, 0), &body);
    watch_placed(paned_of(page, 1), &split);
    g_assert_true(gtk_widget_has_css_class(page, "disk-usage"));
    g_assert_cmpint(gtk_notebook_page_num(nb, page), ==, 2); /* after the help */
    g_assert_cmpint(gtk_notebook_get_current_page(nb), ==, 2);
    g_assert_true(gtk_widget_get_visible(w.viewer));
    g_assert_cmpstr(calls->str, ==, "[chrome][chrome][rebuilt]");
    g_string_truncate(calls, 0);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(title_of(page))), ==, w.root);
    g_assert_cmpstr(gtk_widget_get_tooltip_text(title_of(page)), ==, w.root);
    GtkWidget* tab = gtk_notebook_get_tab_label(nb, page);
    g_assert_nonnull(find_label(tab, "Disk Usage"));
    g_assert_cmpstr(gtk_widget_get_tooltip_text(header_button(page, 0)), ==, "Parent Folder (Backspace / Left)");
    g_assert_cmpstr(gtk_widget_get_tooltip_text(header_button(page, 1)), ==, "Read Again (F5)");
    g_assert_cmpstr(gtk_widget_get_tooltip_text(header_button(page, 3)), ==, "Stop Reading (Escape)");
    g_assert_cmpstr(gtk_widget_get_tooltip_text(header_button(page, 4)), ==, "Close Disk Usage");
    g_assert_false(gtk_widget_get_visible(header_button(page, 2)));
    wait_read(page);
    /* Placed once sized: the statistics 380 wide, the list and the views half each */
    wait_placed(&body);
    g_assert_cmpint(body.pos, ==, MAX(body.max - 380, body.max / 2));
    wait_placed(&split);
    g_assert_cmpint(split.pos, ==, split.max / 2);
    g_assert_false(gtk_widget_get_visible(progress_of(page)));
    g_assert_true(gtk_widget_get_visible(header_button(page, 1)));
    gchar* size = g_format_size(23015);
    gchar* prefix = g_strdup_printf("4 files · 2 folders · %s (", size);
    g_assert_true(g_str_has_prefix(status_of(page), prefix));
    g_free(prefix);
    g_free(size);
    g_assert_nonnull(strstr(status_of(page), " on disk) · read in "));
    g_assert_true(g_str_has_suffix(status_of(page), " s"));
    g_assert_cmpstr(current_of(page), ==, w.root);
    g_assert_false(gtk_widget_get_sensitive(header_button(page, 0)));

    /* Into sub (Right on it), and back up (the button) */
    GtkWidget* view = find(page, GTK_TYPE_COLUMN_VIEW);
    select_row(page, "sub");
    g_assert_true(key(view, GDK_KEY_Right, 0));
    gchar* sub = g_build_filename(w.root, "sub", NULL);
    g_assert_cmpstr(current_of(page), ==, sub);
    g_assert_true(gtk_widget_get_sensitive(header_button(page, 0)));
    g_assert_nonnull(find_label(view, "x.png"));
    g_signal_emit_by_name(header_button(page, 0), "clicked");
    g_assert_cmpstr(current_of(page), ==, w.root);
    g_assert_false(gtk_widget_get_sensitive(header_button(page, 0)));
    g_assert_nonnull(find_label(view, "sub"));
    gchar* sel = disk_usage_list_selected_name(gtk_widget_get_parent(view));
    g_assert_cmpstr(sel, ==, "sub"); /* the folder come from */
    g_free(sel);
    /* The same from the smallest folder (not the first row) */
    select_row(page, "a,b");
    g_assert_true(key(view, GDK_KEY_Right, 0));
    g_signal_emit_by_name(header_button(page, 0), "clicked");
    sel = disk_usage_list_selected_name(gtk_widget_get_parent(view));
    g_assert_cmpstr(sel, ==, "a,b");
    g_free(sel);

    /* Keys: v the next view, Escape only while it reads, F5 again */
    GtkStack* stack = GTK_STACK(find(page, GTK_TYPE_STACK));
    g_assert_cmpstr(gtk_stack_get_visible_child_name(stack), ==, "map");
    g_assert_true(key(page, GDK_KEY_v, 0));
    g_assert_cmpstr(gtk_stack_get_visible_child_name(stack), ==, "wheel");
    g_assert_false(key(page, GDK_KEY_v, GDK_CONTROL_MASK));
    g_assert_false(key(page, GDK_KEY_Escape, 0));
    g_assert_true(key(page, GDK_KEY_F5, 0));
    g_assert_cmpstr(status_of(page), ==, "Reading…");
    wait_read(page);
    g_assert_true(g_str_has_prefix(status_of(page), "4 files · 2 folders"));

    /* sub excluded: read again without it; the include button */
    menu_item(page, "sub", "Exclude from the Calculation");
    wait_read(page);
    g_assert_true(g_str_has_prefix(status_of(page), "2 files · 1 folder · "));
    g_assert_nonnull(strstr(status_of(page), " · 1 excluded"));
    GtkWidget* include = header_button(page, 2);
    g_assert_true(gtk_widget_get_visible(include));
    g_assert_nonnull(find_label(include, "1 excluded"));
    gchar* tip = g_strdup_printf("Include the Excluded Entries Again\n%s", sub);
    g_assert_cmpstr(gtk_widget_get_tooltip_text(include), ==, tip);
    g_free(tip);
    /* "a,b" too: a name a pattern cannot hold */
    menu_item(page, "a,b", "Exclude from the Calculation");
    gint64 end = g_get_monotonic_time() + 10 * G_USEC_PER_SEC; /* the read may start late */
    while (!find_label(include, "2 excluded") && g_get_monotonic_time() < end) spin(10);
    wait_read(page);
    g_assert_nonnull(find_label(include, "2 excluded"));
    /* A group of the statistics: the excluded entries as patterns */
    g_string_truncate(calls, 0);
    GtkWidget* stats = gtk_paned_get_end_child(GTK_PANED(find(page, GTK_TYPE_PANED)));
    GtkWidget* age = find_label(stats, "Less than a day");
    g_assert_nonnull(age);
    g_signal_emit_by_name(gtk_widget_get_ancestor(age, GTK_TYPE_BUTTON), "clicked");
    gchar* want = g_strdup_printf("[search %s exclude /sub]", w.root);
    g_assert_cmpstr(calls->str, ==, want);
    g_free(want);
    g_assert_null(app->deep_search_request);
    /* Included again */
    g_signal_emit_by_name(include, "clicked");
    wait_read(page);
    g_assert_false(gtk_widget_get_visible(include));
    g_assert_true(g_str_has_prefix(status_of(page), "4 files · 2 folders"));
    g_assert_null(strstr(status_of(page), "excluded"));

    /* Another folder: from the start */
    disk_usage_tab_show(app, sub);
    wait_read(page);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(title_of(page))), ==, sub);
    g_assert_true(g_str_has_prefix(status_of(page), "2 files · 0 folders"));
    g_assert_cmpint(gtk_notebook_get_n_pages(nb), ==, 4); /* the same page */

    /* Ctrl+W: only when current in the preview notebook (shown elsewhere:
     * another notebook of the window, as an editor panel's, not closed) */
    gtk_notebook_set_current_page(nb, 0);
    g_assert_false(disk_usage_tab_close_shown(app));
    GtkWidget* label = g_object_ref(gtk_notebook_get_tab_label(nb, page));
    g_object_ref(page);
    gtk_notebook_remove_page(nb, gtk_notebook_page_num(nb, page));
    GtkWidget* other = gtk_notebook_new();
    gtk_box_append(GTK_BOX(w.viewer), other);
    gtk_notebook_append_page(GTK_NOTEBOOK(other), page, label);
    spin(50);
    g_assert_true(gtk_widget_get_mapped(page));
    g_assert_false(disk_usage_tab_close_shown(app));
    gtk_notebook_remove_page(GTK_NOTEBOOK(other), 0);
    gtk_box_remove(GTK_BOX(w.viewer), other);
    gtk_notebook_append_page(nb, page, label);
    g_object_unref(label);
    g_object_unref(page);
    gtk_notebook_set_current_page(nb, gtk_notebook_page_num(nb, page));
    spin(50);
    g_string_truncate(calls, 0);
    g_assert_true(disk_usage_tab_close_shown(app));
    g_assert_null(app->disk_usage_page);
    g_assert_cmpint(gtk_notebook_get_n_pages(nb), ==, 3);
    g_assert_cmpstr(calls->str, ==, "[chrome]");
    g_assert_false(disk_usage_tab_close_shown(app));

    /* The close button, the middle click on the tab */
    disk_usage_tab_show(app, w.root);
    page = app->disk_usage_page;
    wait_read(page);
    g_signal_emit_by_name(header_button(page, 4), "clicked");
    g_assert_null(app->disk_usage_page);
    disk_usage_tab_show(app, w.root);
    page = app->disk_usage_page;
    wait_read(page);
    tab = gtk_notebook_get_tab_label(nb, page);
    GListModel* list = gtk_widget_observe_controllers(tab);
    for (guint i = 0; i < g_list_model_get_n_items(list); i++) {
        GtkEventController* c = g_list_model_get_item(list, i);
        if (GTK_IS_GESTURE_CLICK(c)) {
            g_assert_cmpuint(gtk_gesture_single_get_button(GTK_GESTURE_SINGLE(c)), ==, GDK_BUTTON_MIDDLE);
            g_signal_emit_by_name(c, "released", 1, 5.0, 5.0);
        }
        g_object_unref(c);
    }
    g_object_unref(list);
    g_assert_null(app->disk_usage_page);
    g_free(sub);
    world_free(&w);
}

static void test_workspaces(void) {
    if (no_display()) return;
    World w;
    world_new(&w, FALSE);
    AppData* app = w.app;
    GtkNotebook* nb = GTK_NOTEBOOK(app->notebook);
    disk_usage_tab_show(app, w.root);
    g_assert_cmpstr(calls->str, ==, "[chrome]"); /* the panel was shown */
    GtkWidget* page = app->disk_usage_page;
    wait_read(page);
    /* Put aside with workspace 0, back */
    disk_usage_tab_workspace_hidden(app, &app->workspaces[0]);
    g_assert_null(app->disk_usage_page);
    g_assert_true(app->workspaces[0].disk_usage_page == page);
    g_assert_cmpint(gtk_notebook_get_n_pages(nb), ==, 3);
    disk_usage_tab_workspace_shown(app, &app->workspaces[1]); /* none there */
    g_assert_null(app->disk_usage_page);
    disk_usage_tab_workspace_shown(app, &app->workspaces[0]);
    g_assert_true(app->disk_usage_page == page);
    g_assert_null(app->workspaces[0].disk_usage_page);
    g_assert_cmpint(gtk_notebook_page_num(nb, page), ==, 2);
    g_assert_nonnull(find_label(gtk_notebook_get_tab_label(nb, page), "Disk Usage"));
    /* Removed: the workspace shown takes its page away, another its own */
    app->current_ws = 1;
    disk_usage_tab_workspace_removed(app, &app->workspaces[0]);
    g_assert_true(app->disk_usage_page == page);
    disk_usage_tab_workspace_removed(app, &app->workspaces[1]);
    g_assert_null(app->disk_usage_page);
    g_assert_cmpint(gtk_notebook_get_n_pages(nb), ==, 3);
    disk_usage_tab_show(app, w.root);
    page = app->disk_usage_page;
    disk_usage_tab_workspace_hidden(app, &app->workspaces[0]);
    disk_usage_tab_workspace_removed(app, &app->workspaces[0]);
    g_assert_null(app->workspaces[0].disk_usage_page);
    g_assert_null(app->disk_usage_page);
    spin(300); /* the reading stopped ends */
    /* Calls on NULL */
    disk_usage_tab_show(NULL, w.root);
    disk_usage_tab_show(app, NULL);
    g_assert_null(app->disk_usage_page);
    g_assert_false(disk_usage_tab_close_shown(NULL));
    disk_usage_tab_workspace_hidden(NULL, &app->workspaces[0]);
    disk_usage_tab_workspace_hidden(app, NULL);
    disk_usage_tab_workspace_shown(app, NULL);
    disk_usage_tab_workspace_removed(NULL, NULL);
    /* No notebook: no page */
    GtkWidget* notebook = app->notebook;
    app->notebook = NULL;
    disk_usage_tab_show(app, w.root);
    g_assert_null(app->disk_usage_page);
    app->notebook = notebook;
    world_free(&w);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/disk_usage_tab/tab", test_tab);
    g_test_add_func("/disk_usage_tab/workspaces", test_workspaces);
    return g_test_run();
}
