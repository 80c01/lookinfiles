/* Unit tests of disk_usage_list (rust/lookin/src/diskuse/disk_usage_list.rs):
 * the column view in its scrolled window (columns, sorted by size, the
 * largest first); a folder's rows (folders, files, the other files summed
 * up, the row to select), their cells (an unreadable folder, a file's
 * empty count, the shares); a row activated (a folder with its node, a
 * file, not the other files); the keys (Backspace, Alt+Up, Left up; Right
 * into a folder only); the context menu (its items, reveal, copy, exclude);
 * the progress of a scan (the folders done so far and the root's files,
 * nothing new kept as it is, the row selected kept); the list cleared;
 * calls on NULL and on another widget. Needs a display: skipped without
 * one. */
#include "diskuse/disk_usage_list.h"
#include "core/app_events.h"
#include "display_test.h"

#include <string.h>

static GString* calls;

static void on_activate(gpointer data, DiskNode* folder, const gchar* path) {
    (void)data;
    g_string_append_printf(calls, "[activate %s %s]", folder != NULL ? folder->name : "-", path);
}

static void on_up(gpointer data) {
    (void)data;
    g_string_append(calls, "[up]");
}

static void on_reveal(gpointer data, const gchar* path) {
    (void)data;
    g_string_append_printf(calls, "[reveal %s]", path);
}

static void on_exclude(gpointer data, const gchar* path) {
    (void)data;
    g_string_append_printf(calls, "[exclude %s]", path);
}

static void on_selected(gpointer data, const gchar* name) {
    (void)data;
    g_string_append_printf(calls, "[selected %s]", name != NULL ? name : "(null)");
}

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

static GtkEventController* last_controller(GtkWidget* w, GType type, gint button) {
    GListModel* list = gtk_widget_observe_controllers(w);
    GtkEventController* found = NULL;
    for (guint i = 0; i < g_list_model_get_n_items(list); i++) {
        GtkEventController* c = g_list_model_get_item(list, i);
        if (G_TYPE_CHECK_INSTANCE_TYPE(c, type) &&
            (button < 0 || (gint)gtk_gesture_single_get_button(GTK_GESTURE_SINGLE(c)) == button)) {
            found = c;
        }
        g_object_unref(c);
    }
    g_object_unref(list);
    return found;
}

/* A key through the view's key controllers in order (the focus route's,
 * then the list's), as the capture phase goes */
static gboolean key(GtkWidget* view, guint keyval, GdkModifierType mods) {
    GListModel* list = gtk_widget_observe_controllers(view);
    gboolean handled = FALSE;
    for (guint i = 0; i < g_list_model_get_n_items(list) && !handled; i++) {
        GtkEventController* c = g_list_model_get_item(list, i);
        if (GTK_IS_EVENT_CONTROLLER_KEY(c)) g_signal_emit_by_name(c, "key-pressed", keyval, 0, mods, &handled);
        g_object_unref(c);
    }
    g_object_unref(list);
    return handled;
}

static GListModel* model_of(GtkWidget* view) {
    return G_LIST_MODEL(gtk_column_view_get_model(GTK_COLUMN_VIEW(view)));
}

/* The labels of the rows shown, "|" between */
static void labels_rec(GtkWidget* w, GString* out) {
    if (GTK_IS_LABEL(w) && gtk_widget_get_ancestor(w, GTK_TYPE_LIST_VIEW) != NULL) {
        g_string_append_printf(out, "%s|", gtk_label_get_text(GTK_LABEL(w)));
    }
    if (GTK_IS_POPOVER(w)) return;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        labels_rec(c, out);
    }
}

static gchar* cells(GtkWidget* view) {
    cairo_surface_destroy(display_test_render(view));
    GString* out = g_string_new(NULL);
    labels_rec(view, out);
    return g_string_free(out, FALSE);
}

/* The label of a cell holding text */
static GtkWidget* cell_label(GtkWidget* w, const gchar* text) {
    if (GTK_IS_LABEL(w) && g_strcmp0(gtk_label_get_text(GTK_LABEL(w)), text) == 0 &&
        gtk_widget_get_ancestor(w, GTK_TYPE_LIST_VIEW) != NULL) {
        return w;
    }
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* found = cell_label(c, text);
        if (found != NULL) return found;
    }
    return NULL;
}

static guint position_of(GtkWidget* view, const gchar* name) {
    GListModel* m = model_of(view);
    for (guint i = 0; i < g_list_model_get_n_items(m); i++) {
        gtk_single_selection_set_selected(GTK_SINGLE_SELECTION(m), i);
        gchar* n = disk_usage_list_selected_name(gtk_widget_get_parent(view));
        gboolean found = g_strcmp0(n, name) == 0;
        g_free(n);
        if (found) return i;
    }
    g_assert_not_reached();
    return 0;
}

static void file_add(DiskNode* n, const gchar* name, guint64 size) {
    if (n->files == NULL) n->files = g_array_new(FALSE, TRUE, sizeof(DiskFile));
    DiskFile f = {g_strdup(name), size, size, 1700000000};
    g_array_append_val(n->files, f);
    n->files_count++;
    n->files_size += size;
}

static DiskNode* dir_new(DiskNode* parent, const gchar* name, guint64 size) {
    DiskNode* n = g_new0(DiskNode, 1);
    n->name = g_strdup(name);
    n->parent = parent;
    n->size = size;
    if (parent != NULL) {
        if (parent->children == NULL) parent->children = g_ptr_array_new();
        g_ptr_array_add(parent->children, n);
    }
    return n;
}

/* /r: a (300 bytes, 4 files), b (100, unreadable), f.c (200), 2 more
 * files (50 bytes) */
static DiskNode* tree_new(void) {
    DiskNode* root = dir_new(NULL, "/r", 650);
    DiskNode* a = dir_new(root, "a", 300);
    a->n_files = 4;
    DiskNode* b = dir_new(root, "b", 100);
    b->unreadable = TRUE;
    file_add(root, "f.c", 200);
    root->files_count = 3;
    root->files_size = 250;
    return root;
}

static AppData* app_new(GtkWidget** win) {
    AppData* app = g_new0(AppData, 1);
    *win = gtk_window_new();
    app->window = GTK_WINDOW(*win);
    gtk_window_set_default_size(GTK_WINDOW(*win), 700, 400);
    return app;
}

static void show_window(GtkWidget* win, GtkWidget* list) {
    gtk_window_set_child(GTK_WINDOW(win), list);
    gtk_window_present(GTK_WINDOW(win));
    gint64 end = g_get_monotonic_time() + 2 * G_USEC_PER_SEC;
    while (!gtk_widget_get_mapped(list) && g_get_monotonic_time() < end) g_main_context_iteration(NULL, FALSE);
}

static void test_rows(void) {
    if (no_display()) return;
    calls = g_string_new(NULL);
    GtkWidget* win = NULL;
    AppData* app = app_new(&win);
    DiskUsageListHandlers h = {on_activate, on_up, on_reveal, on_exclude, on_selected, NULL};
    GtkWidget* list = disk_usage_list_new(app, &h);
    show_window(win, list);
    g_assert_true(GTK_IS_SCROLLED_WINDOW(list));
    GtkWidget* view = disk_usage_list_view(list);
    g_assert_true(GTK_IS_COLUMN_VIEW(view));
    g_assert_cmpstr(gtk_widget_get_name(view), ==, "disk-usage-list");
    g_assert_true(gtk_widget_has_css_class(view, "data-table"));
    GListModel* cols = gtk_column_view_get_columns(GTK_COLUMN_VIEW(view));
    g_assert_cmpuint(g_list_model_get_n_items(cols), ==, 5);
    const gchar* titles[] = {"Name", "Share", "Size", "Files", "Last Change"};
    for (guint i = 0; i < 5; i++) {
        GtkColumnViewColumn* c = g_list_model_get_item(cols, i);
        g_assert_cmpstr(gtk_column_view_column_get_title(c), ==, titles[i]);
        g_object_unref(c);
    }
    g_assert_null(disk_usage_list_selected_name(list));

    DiskNode* root = tree_new();
    disk_usage_list_show_node(list, root, NULL);
    g_assert_cmpuint(g_list_model_get_n_items(model_of(view)), ==, 4);
    gchar* name = disk_usage_list_selected_name(list);
    g_assert_cmpstr(name, ==, "a");
    g_free(name);
    g_assert_cmpstr(calls->str, ==, "[selected a]");
    g_string_truncate(calls, 0);
    gchar* shown = cells(view);
    gchar* date = g_date_time_format(g_date_time_new_from_unix_local(1700000000), "%Y-%m-%d");
    gchar* want = g_strdup_printf("a|46.2%%|300 bytes|4||f.c|30.8%%|200 bytes||%s|"
                                  "b (unreadable)|15.4%%|?|?||2 other files|7.7%%|50 bytes|2||",
                                  date);
    g_assert_cmpstr(shown, ==, want);
    g_free(want);
    g_free(date);
    g_free(shown);
    g_assert_true(gtk_widget_has_css_class(cell_label(view, "b (unreadable)"), "cell-muted"));
    g_assert_true(gtk_widget_has_css_class(cell_label(view, "2 other files"), "cell-muted"));
    g_assert_false(gtk_widget_has_css_class(cell_label(view, "a"), "cell-muted"));
    g_assert_cmpstr(gtk_widget_get_tooltip_text(cell_label(view, "f.c")), ==, "/r/f.c");

    /* The row to select, and select() */
    disk_usage_list_show_node(list, root, "b");
    name = disk_usage_list_selected_name(list);
    g_assert_cmpstr(name, ==, "b");
    g_free(name);
    disk_usage_list_select(list, "f.c");
    name = disk_usage_list_selected_name(list);
    g_assert_cmpstr(name, ==, "f.c");
    g_free(name);
    disk_usage_list_select(list, NULL);
    name = disk_usage_list_selected_name(list);
    g_assert_cmpstr(name, ==, "f.c");
    g_free(name);
    disk_usage_list_select(list, "gone");
    name = disk_usage_list_selected_name(list);
    g_assert_cmpstr(name, ==, "a");
    g_free(name);
    g_string_truncate(calls, 0);

    /* Activated: a folder with its node, a file, not the other files */
    guint pos_a = position_of(view, "a"), pos_f = position_of(view, "f.c");
    guint pos_other = position_of(view, "2 other files");
    g_string_truncate(calls, 0);
    g_signal_emit_by_name(view, "activate", pos_a);
    g_signal_emit_by_name(view, "activate", pos_f);
    g_signal_emit_by_name(view, "activate", pos_other);
    g_assert_cmpstr(calls->str, ==, "[activate a /r/a][activate - /r/f.c]");
    g_string_truncate(calls, 0);

    /* Keys */
    g_assert_true(key(view, GDK_KEY_BackSpace, 0));
    g_assert_true(key(view, GDK_KEY_Up, GDK_ALT_MASK));
    g_assert_true(key(view, GDK_KEY_Left, 0));
    g_assert_false(key(view, GDK_KEY_BackSpace, GDK_CONTROL_MASK));
    g_assert_false(key(view, GDK_KEY_F7, 0));
    g_assert_cmpstr(calls->str, ==, "[up][up][up]");
    position_of(view, "f.c");
    g_string_truncate(calls, 0);
    g_assert_true(key(view, GDK_KEY_Right, 0)); /* a file: nothing */
    position_of(view, "a");
    g_assert_true(key(view, GDK_KEY_Right, 0));
    g_assert_cmpstr(calls->str, ==, "[selected a][activate a /r/a]");
    g_string_truncate(calls, 0);
    app->default_editor_mode = EDITOR_MODE_VIM;
    g_assert_true(key(view, GDK_KEY_h, 0));
    g_assert_true(key(view, GDK_KEY_l, 0));
    g_assert_cmpstr(calls->str, ==, "[up][activate a /r/a]");
    g_string_truncate(calls, 0);
    app->default_editor_mode = EDITOR_MODE_NOTEPAD;

    /* Cleared */
    disk_usage_list_clear(list);
    g_assert_cmpuint(g_list_model_get_n_items(model_of(view)), ==, 0);
    g_assert_null(disk_usage_list_selected_name(list));
    g_assert_cmpstr(calls->str, ==, "[selected (null)]");

    /* Calls on NULL and on another widget */
    disk_usage_list_show_node(NULL, root, NULL);
    disk_usage_list_clear(NULL);
    disk_usage_list_select(NULL, "a");
    g_assert_null(disk_usage_list_view(NULL));
    g_assert_null(disk_usage_list_selected_name(NULL));
    GtkWidget* label = g_object_ref_sink(gtk_label_new("x"));
    disk_usage_list_show_node(label, root, NULL);
    disk_usage_list_show_progress(label, "/r", NULL);
    g_assert_null(disk_usage_list_view(label));
    g_object_unref(label);
    gtk_window_destroy(GTK_WINDOW(win));
    g_string_free(calls, TRUE);
}

/* The context menu of the row named name: its items' texts */
static GtkWidget* menu(GtkWidget* view, const gchar* name, GString* items) {
    cairo_surface_destroy(display_test_render(view));
    GtkWidget* l = cell_label(view, name);
    g_assert_nonnull(l);
    GtkWidget* box = gtk_widget_get_parent(l);
    g_signal_emit_by_name(last_controller(box, GTK_TYPE_GESTURE_CLICK, GDK_BUTTON_SECONDARY), "pressed", 1, 5.0, 5.0);
    GtkWidget* pop = NULL;
    for (GtkWidget* c = gtk_widget_get_first_child(view); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (GTK_IS_POPOVER(c) && gtk_widget_get_visible(c)) pop = c;
    }
    if (pop == NULL) return NULL;
    GtkWidget* bx = gtk_popover_get_child(GTK_POPOVER(pop));
    for (GtkWidget* b = gtk_widget_get_first_child(bx); b != NULL; b = gtk_widget_get_next_sibling(b)) {
        if (!GTK_IS_BUTTON(b)) {
            g_string_append(items, "-|");
            continue;
        }
        GtkWidget* row = gtk_button_get_child(GTK_BUTTON(b));
        for (GtkWidget* t = gtk_widget_get_first_child(row); t != NULL; t = gtk_widget_get_next_sibling(t)) {
            g_string_append_printf(items, "%s ", gtk_label_get_text(GTK_LABEL(t)));
        }
        g_string_append(items, "|");
    }
    return pop;
}

/* The menus left (a popover never shown is never closed) unparented */
static void menus_drop(GtkWidget* view) {
    spin(50);
    GtkWidget* c = gtk_widget_get_first_child(view);
    while (c != NULL) {
        GtkWidget* next = gtk_widget_get_next_sibling(c);
        if (GTK_IS_POPOVER(c)) gtk_widget_unparent(c);
        c = next;
    }
}

/* Click item k of the menu, then let its action run */
static void menu_click(GtkWidget* pop, gint k) {
    GtkWidget* b = gtk_widget_get_first_child(gtk_popover_get_child(GTK_POPOVER(pop)));
    while (k-- > 0) b = gtk_widget_get_next_sibling(b);
    g_signal_emit_by_name(b, "clicked");
    spin(100);
}

static void test_menu(void) {
    if (no_display()) return;
    calls = g_string_new(NULL);
    GtkWidget* win = NULL;
    AppData* app = app_new(&win);
    DiskUsageListHandlers h = {on_activate, on_up, on_reveal, on_exclude, NULL, NULL};
    GtkWidget* list = disk_usage_list_new(app, &h);
    show_window(win, list);
    GtkWidget* view = disk_usage_list_view(list);
    DiskNode* root = tree_new();
    disk_usage_list_show_node(list, root, NULL);
    GString* items = g_string_new(NULL);
    GtkWidget* pop = menu(view, "f.c", items);
    g_assert_nonnull(pop);
    g_assert_cmpstr(items->str, ==, "Show in Explorer Enter |Copy Path |-|Exclude from the Calculation |");
    gchar* name = disk_usage_list_selected_name(list);
    g_assert_cmpstr(name, ==, "f.c");
    g_free(name);
    menu_click(pop, 0);
    g_assert_cmpstr(calls->str, ==, "[reveal /r/f.c]");
    g_string_truncate(calls, 0);
    g_string_truncate(items, 0);
    pop = menu(view, "a", items);
    g_assert_cmpstr(items->str, ==, "Open Folder Enter |Show in Explorer |Copy Path |-|Exclude from the Calculation |");
    menu_click(pop, 4);
    g_string_truncate(items, 0);
    pop = menu(view, "a", items);
    menu_click(pop, 0);
    g_assert_cmpstr(calls->str, ==, "[exclude /r/a][activate a /r/a]");
    g_string_truncate(calls, 0);
    g_string_truncate(items, 0);
    pop = menu(view, "a", items);
    menu_click(pop, 2);
    g_assert_cmpstr(app_notice_get(app, NULL, NULL), ==, "Copied “/r/a”");
    /* The other files: no menu */
    g_string_truncate(items, 0);
    g_assert_null(menu(view, "2 other files", items));
    g_assert_cmpstr(calls->str, ==, "");
    menus_drop(view);
    gtk_window_destroy(GTK_WINDOW(win));

    /* No exclude handler: no such item; a folder without its node (while
     * the scan runs): no Open Folder */
    win = NULL;
    app = app_new(&win);
    DiskUsageListHandlers h2 = {on_activate, on_up, on_reveal, NULL, NULL, NULL};
    list = disk_usage_list_new(app, &h2);
    show_window(win, list);
    view = disk_usage_list_view(list);
    DiskScanSnapshot snap = {0};
    snap.top = g_ptr_array_new();
    g_ptr_array_add(snap.top, g_ptr_array_index(root->children, 0));
    snap.size = 650;
    disk_usage_list_show_progress(list, "/r", &snap);
    g_string_truncate(items, 0);
    pop = menu(view, "a", items);
    g_assert_cmpstr(items->str, ==, "Show in Explorer |Copy Path |");
    gtk_popover_popdown(GTK_POPOVER(pop));
    menus_drop(view);
    g_ptr_array_unref(snap.top);
    g_string_free(items, TRUE);
    gtk_window_destroy(GTK_WINDOW(win));
    spin(50);
    g_string_free(calls, TRUE);
}

static void test_progress(void) {
    if (no_display()) return;
    calls = g_string_new(NULL);
    GtkWidget* win = NULL;
    AppData* app = app_new(&win);
    DiskUsageListHandlers h = {on_activate, NULL, NULL, NULL, on_selected, NULL};
    GtkWidget* list = disk_usage_list_new(app, &h);
    show_window(win, list);
    GtkWidget* view = disk_usage_list_view(list);
    DiskNode* root = tree_new();
    DiskNode* a = g_ptr_array_index(root->children, 0);
    DiskNode* b = g_ptr_array_index(root->children, 1);
    DiskScanSnapshot snap = {0};
    snap.top = g_ptr_array_new();
    snap.size = 1000;
    /* Nothing yet: no row */
    disk_usage_list_show_progress(list, "/r", &snap);
    g_assert_cmpuint(g_list_model_get_n_items(model_of(view)), ==, 0);
    g_ptr_array_add(snap.top, b);
    disk_usage_list_show_progress(list, "/r", &snap);
    g_assert_cmpuint(g_list_model_get_n_items(model_of(view)), ==, 1);
    g_assert_cmpstr(calls->str, ==, "[selected b]");
    g_string_truncate(calls, 0);
    /* A folder more, the root's files: the row selected kept */
    g_ptr_array_add(snap.top, a);
    snap.top_total = 2;
    snap.root_files_count = 3;
    snap.root_files_size = 250;
    disk_usage_list_show_progress(list, "/r", &snap);
    g_assert_cmpuint(g_list_model_get_n_items(model_of(view)), ==, 3);
    gchar* name = disk_usage_list_selected_name(list);
    g_assert_cmpstr(name, ==, "b");
    g_free(name);
    gchar* shown = cells(view);
    g_assert_true(g_str_has_prefix(shown, "a|30.0%|300 bytes|4||3 files|25.0%|250 bytes|3||b (unreadable)|"));
    g_free(shown);
    /* While it runs a folder has no node */
    g_string_truncate(calls, 0);
    g_signal_emit_by_name(view, "activate", 0);
    g_assert_cmpstr(calls->str, ==, "[activate - /r/a]");
    g_string_truncate(calls, 0);
    /* Cleared: shown again; then nothing new (the same folders, the files
     * still there): kept as it is */
    disk_usage_list_clear(list);
    g_string_truncate(calls, 0);
    disk_usage_list_show_progress(list, "/r", &snap);
    g_assert_cmpuint(g_list_model_get_n_items(model_of(view)), ==, 3);
    disk_usage_list_select(list, "a");
    snap.root_files_size = 1;
    disk_usage_list_show_progress(list, "/r", &snap);
    name = disk_usage_list_selected_name(list);
    g_assert_cmpstr(name, ==, "a");
    g_free(name);
    shown = cells(view);
    g_assert_nonnull(strstr(shown, "|3 files|25.0%|250 bytes|")); /* nothing new: as it was */
    g_free(shown);
    /* Without the root's files: cleared, all shown again */
    snap.top_total = 0;
    snap.root_files_count = 0;
    snap.root_files_size = 0;
    disk_usage_list_show_progress(list, "/r", &snap);
    g_assert_cmpuint(g_list_model_get_n_items(model_of(view)), ==, 2);
    disk_usage_list_clear(list);
    g_assert_cmpuint(g_list_model_get_n_items(model_of(view)), ==, 0);
    disk_usage_list_show_progress(list, "/r", &snap);
    g_assert_cmpuint(g_list_model_get_n_items(model_of(view)), ==, 2);
    snap.top_total = 2;
    snap.root_files_count = 3;
    snap.root_files_size = 250;
    /* A folder shown afterwards: the progress starts again */
    disk_usage_list_show_node(list, root, NULL);
    disk_usage_list_show_progress(list, "/r", &snap);
    g_assert_cmpuint(g_list_model_get_n_items(model_of(view)), ==, 3);
    shown = cells(view);
    g_assert_nonnull(strstr(shown, "|3 files|"));
    g_free(shown);
    /* No top: nothing */
    GPtrArray* top = snap.top;
    snap.top = NULL;
    disk_usage_list_show_progress(list, "/r", &snap);
    disk_usage_list_show_progress(list, "/r", NULL);
    g_assert_cmpuint(g_list_model_get_n_items(model_of(view)), ==, 3);
    g_ptr_array_unref(top);
    gtk_window_destroy(GTK_WINDOW(win));
    g_string_free(calls, TRUE);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/disk_usage_list/rows", test_rows);
    g_test_add_func("/disk_usage_list/menu", test_menu);
    g_test_add_func("/disk_usage_list/progress", test_progress);
    return g_test_run();
}
