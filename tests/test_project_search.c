/* Unit tests of project_search (rust/lookin/src/search/project_search.rs),
 * with the real Search tab (code_refs, in a notebook): Ctrl+Shift+F asks
 * for a text, its options (Alt+M / W / R / L, regex and letters in order
 * exclusive, whole word off with letters in order) and the files to include
 * / exclude; an invalid regular expression is shown and cannot be
 * searched; Search fills the Search tab with the matches of the project's
 * files; the next prompt has the last text, options and filters; the
 * selection of the editor tab on one line comes first; the notes form has
 * no filters; a workspace hidden takes its Search tab, shown gives it back,
 * removed drops it.
 * Needs a display: skipped without one. */
#include "search/project_search.h"
#include "core/app_events.h"
#include "widgets/dialog.h"
#include "display_test.h"

#include <glib/gstdio.h>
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
    gchar* dir;
} World;

static void put(const gchar* dir, const gchar* rel, const gchar* text) {
    gchar* path = g_build_filename(dir, rel, NULL);
    gchar* parent = g_path_get_dirname(path);
    g_mkdir_with_parents(parent, 0700);
    g_assert_true(g_file_set_contents(path, text, -1, NULL));
    g_free(parent);
    g_free(path);
}

static void world_init(World* w) {
    w->dir = g_dir_make_tmp("lookin-psearch-XXXXXX", NULL);
    put(w->dir, "a.c", "int alpha = 1;\nbeta\n");
    put(w->dir, "src/b.txt", "Alpha and alphabet\n");
    put(w->dir, "docs/c.md", "nothing here\n");
    w->app = g_new0(AppData, 1);
    w->app->base_dir = g_strdup(w->dir);
    w->app->num_workspaces = 2;
    w->app->current_ws = 0;
    w->app->notebook = gtk_notebook_new();
    gtk_notebook_set_show_tabs(GTK_NOTEBOOK(w->app->notebook), FALSE); /* its tabs' gizmo warns, unthemed */
    w->app->viewer_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_box_append(GTK_BOX(w->app->viewer_box), w->app->notebook);
    w->win = display_test_window(app_dialog_window_overlay_new(w->app->viewer_box));
    gtk_window_set_default_size(GTK_WINDOW(w->win), 900, 600);
    w->app->window = GTK_WINDOW(w->win);
    spin(30);
}

static void remove_tree(const gchar* path) {
    GDir* d = g_dir_open(path, 0, NULL);
    if (d != NULL) {
        const gchar* name;
        while ((name = g_dir_read_name(d)) != NULL) {
            gchar* child = g_build_filename(path, name, NULL);
            remove_tree(child);
            g_free(child);
        }
        g_dir_close(d);
    }
    g_remove(path);
}

static void world_free(World* w) {
    app_dialog_dismiss_top(GTK_WINDOW(w->win));
    for (gint k = 0; k < w->app->num_workspaces; k++) project_search_workspace_removed(w->app, &w->app->workspaces[k]);
    spin(30);
    gtk_window_destroy(GTK_WINDOW(w->win));
    spin(50);
    app_events_free(w->app);
    g_free(w->app->base_dir);
    g_free(w->app);
    remove_tree(w->dir);
    g_free(w->dir);
}

static GtkWidget* find_type(GtkWidget* root, GType type) {
    if (root == NULL) return NULL;
    if (G_TYPE_CHECK_INSTANCE_TYPE(root, type)) return root;
    for (GtkWidget* c = gtk_widget_get_first_child(root); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* found = find_type(c, type);
        if (found != NULL) return found;
    }
    return NULL;
}

static void collect(GtkWidget* w, GType type, GPtrArray* out) {
    if (G_TYPE_CHECK_INSTANCE_TYPE(w, type)) g_ptr_array_add(out, w);
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) collect(c, type, out);
}

static GtkWidget* dialog_of(World* w) {
    return find_type(gtk_window_get_child(GTK_WINDOW(w->win)), APP_TYPE_DIALOG);
}

/* The texts of the visible labels under root, between "|" */
static gchar* texts(GtkWidget* root) {
    GPtrArray* labels = g_ptr_array_new();
    collect(root, GTK_TYPE_LABEL, labels);
    GString* s = g_string_new(NULL);
    for (guint i = 0; i < labels->len; i++) {
        GtkWidget* l = g_ptr_array_index(labels, i);
        if (gtk_widget_is_visible(l)) g_string_append_printf(s, "%s|", gtk_label_get_text(GTK_LABEL(l)));
    }
    g_ptr_array_unref(labels);
    return g_string_free(s, FALSE);
}

static gboolean alt_key(GtkWidget* d, guint keyval, GdkModifierType mods) {
    GListModel* list = gtk_widget_observe_controllers(d);
    gboolean handled = FALSE;
    for (guint i = 0; i < g_list_model_get_n_items(list) && !handled; i++) {
        GtkEventController* c = g_list_model_get_item(list, i);
        if (GTK_IS_EVENT_CONTROLLER_KEY(c) && gtk_event_controller_get_propagation_phase(c) == GTK_PHASE_CAPTURE) {
            g_signal_emit_by_name(c, "key-pressed", keyval, 0, mods, &handled);
        }
        g_object_unref(c);
    }
    g_object_unref(list);
    return handled;
}

/* The option toggles: case, word, regex, letters in order */
static GtkToggleButton* option(GtkWidget* d, guint k) {
    GPtrArray* t = g_ptr_array_new();
    collect(d, GTK_TYPE_TOGGLE_BUTTON, t);
    g_assert_cmpuint(t->len, ==, 4);
    GtkToggleButton* b = g_ptr_array_index(t, k);
    g_ptr_array_unref(t);
    return b;
}

static GtkWidget* entry_n(GtkWidget* d, guint k) {
    GPtrArray* e = g_ptr_array_new();
    collect(d, GTK_TYPE_ENTRY, e);
    GtkWidget* w = k < e->len ? g_ptr_array_index(e, k) : NULL;
    g_ptr_array_unref(e);
    return w;
}

/* The header of the Search tab once the search ended (at most 10 s) */
static gchar* searched(World* w) {
    for (gint i = 0; i < 1000; i++) {
        spin(10);
        if (w->app->search_page == NULL) continue;
        gchar* t = texts(w->app->search_page);
        if (strstr(t, "Searching") == NULL) return t;
        g_free(t);
    }
    g_assert_not_reached();
    return NULL;
}

static void test_prompt(void) {
    if (no_display()) return;
    World w;
    world_init(&w);
    project_search_show(NULL);
    project_search_show(w.app);
    GtkWidget* d = dialog_of(&w);
    g_assert_nonnull(d);
    gchar* t = texts(d);
    g_assert_nonnull(strstr(t, "Search in Files|"));
    g_assert_nonnull(strstr(t, "Files to include|"));
    g_assert_nonnull(strstr(t, "In the files of "));
    g_free(t);
    /* A second prompt: not while one is open */
    project_search_show(w.app);
    GtkWidget* entry = entry_n(d, 0);
    g_assert_cmpstr(gtk_editable_get_text(GTK_EDITABLE(entry)), ==, "");
    /* Alt+R then Alt+L: exclusive; letters in order make whole word insensitive */
    g_assert_true(alt_key(d, GDK_KEY_r, GDK_ALT_MASK));
    g_assert_true(gtk_toggle_button_get_active(option(d, 2)));
    g_assert_true(alt_key(d, GDK_KEY_L, GDK_ALT_MASK));
    g_assert_false(gtk_toggle_button_get_active(option(d, 2)));
    g_assert_true(gtk_toggle_button_get_active(option(d, 3)));
    g_assert_false(gtk_widget_get_sensitive(GTK_WIDGET(option(d, 1))));
    g_assert_true(alt_key(d, GDK_KEY_w, GDK_ALT_MASK)); /* taken, nothing done */
    g_assert_false(gtk_toggle_button_get_active(option(d, 1)));
    g_assert_false(alt_key(d, GDK_KEY_m, GDK_ALT_MASK | GDK_CONTROL_MASK));
    g_assert_false(alt_key(d, GDK_KEY_x, GDK_ALT_MASK));
    g_assert_false(gtk_toggle_button_get_active(option(d, 0)));
    /* An invalid regular expression: shown, Search insensitive and refused */
    g_assert_true(alt_key(d, GDK_KEY_r, GDK_ALT_MASK));
    g_assert_true(gtk_widget_get_sensitive(GTK_WIDGET(option(d, 1))));
    gtk_editable_set_text(GTK_EDITABLE(entry), "(");
    g_assert_true(gtk_widget_has_css_class(entry, "error"));
    app_dialog_response(APP_DIALOG(d), 1);
    g_assert_true(dialog_of(&w) == d);
    g_assert_null(w.app->search_page);
    gtk_editable_set_text(GTK_EDITABLE(entry), "x");
    g_assert_false(gtk_widget_has_css_class(entry, "error"));
    app_dialog_response(APP_DIALOG(d), APP_RESPONSE_CANCEL);
    spin(30);
    g_assert_null(dialog_of(&w));
    g_assert_null(w.app->search_page); /* cancelled: no search */
    world_free(&w);
}

static void test_search(void) {
    if (no_display()) return;
    World w;
    world_init(&w);
    project_search_show(w.app);
    GtkWidget* d = dialog_of(&w);
    gtk_editable_set_text(GTK_EDITABLE(entry_n(d, 0)), "alpha");
    gtk_editable_set_text(GTK_EDITABLE(entry_n(d, 2)), "docs/");
    app_dialog_response(APP_DIALOG(d), 1);
    spin(30);
    g_assert_null(dialog_of(&w));
    gchar* t = searched(&w);
    /* Any case: both files, "docs/" excluded */
    g_assert_nonnull(strstr(t, "a.c"));
    g_assert_nonnull(strstr(t, "b.txt"));
    g_assert_nonnull(strstr(t, "not in docs/"));
    g_free(t);
    /* The next prompt: the same text, options and filters */
    project_search_show(w.app);
    d = dialog_of(&w);
    g_assert_cmpstr(gtk_editable_get_text(GTK_EDITABLE(entry_n(d, 0))), ==, "alpha");
    g_assert_cmpstr(gtk_editable_get_text(GTK_EDITABLE(entry_n(d, 1))), ==, "");
    g_assert_cmpstr(gtk_editable_get_text(GTK_EDITABLE(entry_n(d, 2))), ==, "docs/");
    /* Match case, only the .txt files */
    g_assert_true(alt_key(d, GDK_KEY_m, GDK_ALT_MASK));
    gtk_editable_set_text(GTK_EDITABLE(entry_n(d, 1)), "*.txt");
    app_dialog_response(APP_DIALOG(d), 1);
    t = searched(&w);
    g_assert_null(strstr(t, "a.c"));
    g_assert_nonnull(strstr(t, "b.txt"));
    g_assert_nonnull(strstr(t, "in *.txt"));
    g_free(t);
    project_search_show(w.app);
    d = dialog_of(&w);
    g_assert_true(gtk_toggle_button_get_active(option(d, 0)));
    /* An empty text: no search */
    gtk_editable_set_text(GTK_EDITABLE(entry_n(d, 0)), "");
    app_dialog_response(APP_DIALOG(d), 1);
    spin(30);
    g_assert_null(dialog_of(&w));
    /* The editor's selection on one line comes first */
    EditorTab tab = {0};
    tab.buffer = gtk_text_buffer_new(NULL);
    gtk_text_buffer_set_text(tab.buffer, "int beta;\nnext", -1);
    GtkTextIter a, b;
    gtk_text_buffer_get_iter_at_offset(tab.buffer, &a, 4);
    gtk_text_buffer_get_iter_at_offset(tab.buffer, &b, 8);
    gtk_text_buffer_select_range(tab.buffer, &a, &b);
    w.app->editors = g_list_append(NULL, &tab);
    w.app->last_focused_editor = &tab;
    project_search_show(w.app);
    d = dialog_of(&w);
    g_assert_cmpstr(gtk_editable_get_text(GTK_EDITABLE(entry_n(d, 0))), ==, "beta");
    app_dialog_response(APP_DIALOG(d), APP_RESPONSE_CANCEL);
    spin(30);
    /* On two lines: the last search */
    gtk_text_buffer_get_iter_at_offset(tab.buffer, &b, 12);
    gtk_text_buffer_select_range(tab.buffer, &a, &b);
    project_search_show(w.app);
    d = dialog_of(&w);
    g_assert_cmpstr(gtk_editable_get_text(GTK_EDITABLE(entry_n(d, 0))), ==, "alpha");
    app_dialog_response(APP_DIALOG(d), APP_RESPONSE_CANCEL);
    spin(30);
    w.app->last_focused_editor = NULL;
    g_list_free(w.app->editors);
    w.app->editors = NULL;
    g_object_unref(tab.buffer);
    world_free(&w);
}

static const SearchArea AREA = {"*.md", NULL, NULL, NULL};

static void test_notes_and_workspaces(void) {
    if (no_display()) return;
    World w;
    world_init(&w);
    project_search_show_notes(w.app, NULL, &AREA);
    project_search_show_notes(w.app, w.dir, NULL);
    g_assert_null(dialog_of(&w));
    project_search_show_notes(w.app, w.dir, &AREA);
    GtkWidget* d = dialog_of(&w);
    g_assert_nonnull(d);
    gchar* t = texts(d);
    g_assert_nonnull(strstr(t, "Search in Notes|"));
    g_assert_nonnull(strstr(t, "In the notes ("));
    g_assert_null(strstr(t, "Files to include"));
    g_free(t);
    gtk_editable_set_text(GTK_EDITABLE(entry_n(d, 0)), "here");
    app_dialog_response(APP_DIALOG(d), 1);
    t = searched(&w);
    g_assert_null(strstr(t, "c.md")); /* excluded by the area */
    g_free(t);
    /* The workspace left takes its Search tab; shown, it comes back */
    GtkWidget* page = w.app->search_page;
    g_assert_nonnull(page);
    project_search_workspace_hidden(w.app, &w.app->workspaces[0]);
    g_assert_cmpint(gtk_notebook_page_num(GTK_NOTEBOOK(w.app->notebook), page), ==, -1);
    w.app->current_ws = 1;
    project_search_workspace_shown(w.app, &w.app->workspaces[1]); /* none */
    w.app->current_ws = 0;
    project_search_workspace_shown(w.app, &w.app->workspaces[0]);
    g_assert_cmpint(gtk_notebook_page_num(GTK_NOTEBOOK(w.app->notebook), page), >=, 0);
    /* The notes' search does not change the project's filters */
    project_search_show(w.app);
    d = dialog_of(&w);
    g_assert_cmpstr(gtk_editable_get_text(GTK_EDITABLE(entry_n(d, 0))), ==, "here");
    g_assert_cmpstr(gtk_editable_get_text(GTK_EDITABLE(entry_n(d, 2))), ==, "");
    app_dialog_response(APP_DIALOG(d), APP_RESPONSE_CANCEL);
    spin(30);
    /* Removed: its tab goes, its state too */
    project_search_workspace_removed(w.app, &w.app->workspaces[0]);
    g_assert_null(w.app->workspaces[0].search_state);
    g_assert_cmpint(gtk_notebook_get_n_pages(GTK_NOTEBOOK(w.app->notebook)), ==, 0);
    world_free(&w);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/project_search/prompt", test_prompt);
    g_test_add_func("/project_search/search", test_search);
    g_test_add_func("/project_search/notes_and_workspaces", test_notes_and_workspaces);
    return g_test_run();
}
