/* Unit tests of quick_open (rust/lookin/src/search/quick_open.rs), with the
 * real recent places (nav_history, the configuration in a temporary
 * folder): Ctrl+P lists the files of the project (a temporary folder) in a
 * worker, the note counts them; typing filters them by fuzzy matching, best
 * first, the letters matched in bold; nothing typed: the recent files of
 * the project first; Up / Down / Ctrl+N / Ctrl+P / Page Down move the
 * selection, Escape closes; a file gone: a notice. Alt+R lists the recent
 * folders (not the one shown) then the recent files.
 * Needs a display: skipped without one. */
#include "search/quick_open.h"
#include "core/app_events.h"
#include "explorer/nav_history.h"
#include "widgets/dialog.h"
#include "display_test.h"

#include <glib/gstdio.h>
#include <stdlib.h>
#include <string.h>

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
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

typedef struct {
    AppData* app;
    GtkWidget* win;
    gchar* dir;
} World;

static const gchar* const FILES[] = {"main.c", "README.md", "src/util.c", "src/deep/main_loop.h", "docs/guide.md"};

static World world_new(void) {
    World w;
    AppData* app = w.app = g_new0(AppData, 1);
    app->viewer_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    app->notebook = gtk_notebook_new();
    gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), gtk_label_new("preview"), gtk_label_new("Preview"));
    gtk_box_append(GTK_BOX(app->viewer_box), app->notebook);
    w.win = display_test_window(app_dialog_window_overlay_new(app->viewer_box));
    gtk_window_set_default_size(GTK_WINDOW(w.win), 1000, 700);
    app->window = GTK_WINDOW(w.win);
    w.dir = g_dir_make_tmp("qopen-XXXXXX", NULL);
    for (guint i = 0; i < G_N_ELEMENTS(FILES); i++) {
        gchar* path = g_build_filename(w.dir, FILES[i], NULL);
        gchar* parent = g_path_get_dirname(path);
        g_mkdir_with_parents(parent, 0700);
        g_file_set_contents(path, "x", -1, NULL);
        g_free(parent);
        g_free(path);
    }
    app->base_dir = g_strdup(w.dir);
    return w;
}

static void world_free(World* w) {
    app_dialog_dismiss_top(GTK_WINDOW(w->win));
    spin(50);
    gtk_window_destroy(GTK_WINDOW(w->win));
    spin(50);
    gchar* cmd = g_strdup_printf("rm -rf '%s'", w->dir);
    (void)!system(cmd);
    g_free(cmd);
    g_free(w->dir);
    app_events_free(w->app);
    g_free(w->app->base_dir);
}

static GtkWidget* dialog_of(World* w) {
    return find_type(gtk_window_get_child(GTK_WINDOW(w->win)), APP_TYPE_DIALOG);
}

static GtkSingleSelection* selection_of(World* w) {
    GtkWidget* list = find_type(dialog_of(w), GTK_TYPE_LIST_VIEW);
    return GTK_SINGLE_SELECTION(gtk_list_view_get_model(GTK_LIST_VIEW(list)));
}

/* Row i of the list (its relative path), or NULL */
static const gchar* row(World* w, guint i) {
    GListModel* m = G_LIST_MODEL(selection_of(w));
    if (i >= g_list_model_get_n_items(m)) return NULL;
    GtkStringObject* o = g_list_model_get_item(m, i);
    const gchar* s = gtk_string_object_get_string(o);
    g_object_unref(o); /* the list keeps it */
    return s;
}

static guint rows(World* w) {
    return g_list_model_get_n_items(G_LIST_MODEL(selection_of(w)));
}

/* The note under the list: the last label of the dialog's content */
static const gchar* note(World* w) {
    GtkWidget* list = find_type(dialog_of(w), GTK_TYPE_SCROLLED_WINDOW);
    GtkWidget* label = gtk_widget_get_next_sibling(list);
    return gtk_label_get_text(GTK_LABEL(label));
}

/* Row i once the search shows want, or what it shows after 3 s (the search
 * runs after a delay, later under load) */
static const gchar* wait_row(World* w, guint i, const gchar* want) {
    gint64 end = g_get_monotonic_time() + 3 * G_USEC_PER_SEC;
    while (g_strcmp0(row(w, i), want) != 0 && g_get_monotonic_time() < end) spin(10);
    return row(w, i);
}

/* *data: the text waited for, NULL once searched */
static void on_searched(GtkSearchEntry* entry, gpointer data) {
    const gchar** want = data;
    if (g_strcmp0(gtk_editable_get_text(GTK_EDITABLE(entry)), *want) == 0) *want = NULL;
}

/* Typed, until the list is filtered: the entry's search-changed comes after
 * its delay (later under load), the list's own handler first; 5 s at most.
 * (Replacing a text empties the entry first, which is searched at once.) */
static void type(World* w, const gchar* text) {
    GtkWidget* entry = find_type(dialog_of(w), GTK_TYPE_SEARCH_ENTRY);
    const gchar* want = text;
    gulong id = g_signal_connect(entry, "search-changed", G_CALLBACK(on_searched), &want);
    gtk_editable_set_text(GTK_EDITABLE(entry), text);
    gint64 end = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    while (want != NULL && g_get_monotonic_time() < end) spin(10);
    g_signal_handler_disconnect(entry, id);
    g_assert_null(want);
}

static gboolean key(World* w, guint keyval, GdkModifierType mods) {
    GtkWidget* entry = find_type(dialog_of(w), GTK_TYPE_SEARCH_ENTRY);
    GListModel* list = gtk_widget_observe_controllers(entry);
    gboolean handled = FALSE;
    for (guint i = 0; i < g_list_model_get_n_items(list); i++) {
        GtkEventController* c = g_list_model_get_item(list, i);
        if (GTK_IS_EVENT_CONTROLLER_KEY(c) && gtk_event_controller_get_propagation_phase(c) == GTK_PHASE_CAPTURE) {
            g_signal_emit_by_name(c, "key-pressed", keyval, 0, mods, &handled);
        }
        g_object_unref(c);
    }
    g_object_unref(list);
    return handled;
}

static void wait_listed(World* w) {
    gint64 end = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    while (strstr(note(w), "Listing") != NULL && g_get_monotonic_time() < end) spin(10);
}

static void test_list(void) {
    if (no_display()) return;
    World w = world_new();
    quick_open_show(NULL);
    quick_open_show(w.app);
    GtkWidget* d = dialog_of(&w);
    g_assert_nonnull(d);
    quick_open_show(w.app); /* a dialog open: nothing more */
    g_assert_true(dialog_of(&w) == d);
    wait_listed(&w);
    g_assert_cmpuint(rows(&w), ==, G_N_ELEMENTS(FILES));
    g_assert_cmpstr(note(&w), ==, "5 of 5 files · Enter shows it, Ctrl+Enter edits it");
    /* Relative paths */
    for (guint i = 0; i < rows(&w); i++) g_assert_false(g_path_is_absolute(row(&w, i)));
    /* Typed: the fuzzy matches, best first */
    type(&w, "main");
    g_assert_cmpuint(rows(&w), ==, 2);
    g_assert_cmpstr(wait_row(&w, 0, "main.c"), ==, "main.c");
    g_assert_cmpstr(wait_row(&w, 1, "src/deep/main_loop.h"), ==, "src/deep/main_loop.h");
    g_assert_cmpstr(note(&w), ==, "2 of 5 files · Enter shows it, Ctrl+Enter edits it");
    g_assert_cmpuint(gtk_single_selection_get_selected(selection_of(&w)), ==, 0);
    /* The letters matched in bold, the folder after the name */
    GtkWidget* list = find_type(dialog_of(&w), GTK_TYPE_LIST_VIEW);
    spin(50);
    gboolean bold = FALSE;
    for (GtkWidget* r = gtk_widget_get_first_child(list); r != NULL; r = gtk_widget_get_next_sibling(r)) {
        GtkWidget* label = find_type(r, GTK_TYPE_LABEL);
        if (label != NULL && strstr(gtk_label_get_label(GTK_LABEL(label)), "<b>m</b>") != NULL) bold = TRUE;
    }
    g_assert_true(bold);
    /* Letters matched in the folder: bold there too */
    type(&w, "deep");
    g_assert_cmpstr(wait_row(&w, 0, "src/deep/main_loop.h"), ==, "src/deep/main_loop.h");
    spin(50);
    bold = FALSE;
    for (GtkWidget* r = gtk_widget_get_first_child(list); r != NULL; r = gtk_widget_get_next_sibling(r)) {
        GtkWidget* label = find_type(r, GTK_TYPE_LABEL);
        if (label != NULL && gtk_widget_get_mapped(label) &&
            strstr(gtk_label_get_label(GTK_LABEL(label)), "main_loop.h  <span") != NULL &&
            strstr(gtk_label_get_label(GTK_LABEL(label)), "<b>d</b>") != NULL) {
            bold = TRUE;
        }
    }
    g_assert_true(bold);
    type(&w, "zzzz");
    g_assert_cmpuint(rows(&w), ==, 0);
    g_assert_cmpstr(note(&w), ==, "0 of 5 files · Enter shows it, Ctrl+Enter edits it");
    /* Keys */
    type(&w, "");
    g_assert_true(key(&w, GDK_KEY_Down, 0));
    g_assert_cmpuint(gtk_single_selection_get_selected(selection_of(&w)), ==, 1);
    g_assert_true(key(&w, GDK_KEY_n, GDK_CONTROL_MASK));
    g_assert_cmpuint(gtk_single_selection_get_selected(selection_of(&w)), ==, 2);
    g_assert_true(key(&w, GDK_KEY_k, GDK_CONTROL_MASK));
    g_assert_cmpuint(gtk_single_selection_get_selected(selection_of(&w)), ==, 1);
    g_assert_true(key(&w, GDK_KEY_Page_Down, 0));
    g_assert_cmpuint(gtk_single_selection_get_selected(selection_of(&w)), ==, 4);
    g_assert_true(key(&w, GDK_KEY_Up, 0));
    g_assert_cmpuint(gtk_single_selection_get_selected(selection_of(&w)), ==, 3);
    g_assert_true(key(&w, GDK_KEY_Page_Up, 0));
    g_assert_cmpuint(gtk_single_selection_get_selected(selection_of(&w)), ==, 0);
    g_assert_false(key(&w, GDK_KEY_a, 0));
    g_assert_true(key(&w, GDK_KEY_Escape, 0));
    spin(50);
    g_assert_null(dialog_of(&w));
    world_free(&w);
}

static void test_gone(void) {
    if (no_display()) return;
    World w = world_new();
    quick_open_show(w.app);
    wait_listed(&w);
    type(&w, "guide");
    g_assert_cmpstr(wait_row(&w, 0, "docs/guide.md"), ==, "docs/guide.md");
    gchar* path = g_build_filename(w.dir, "docs/guide.md", NULL);
    g_unlink(path);
    g_assert_true(key(&w, GDK_KEY_Return, 0));
    spin(50);
    g_assert_null(dialog_of(&w));
    gchar* expected = g_strdup_printf("“%s” no longer exists", path);
    g_assert_cmpstr(app_notice_get(w.app, NULL, NULL), ==, expected);
    g_free(expected);
    g_free(path);
    world_free(&w);
}

static void test_recent(void) {
    if (no_display()) return;
    World w = world_new();
    gchar* guide = g_build_filename(w.dir, "docs/guide.md", NULL);
    gchar* util = g_build_filename(w.dir, "src/util.c", NULL);
    nav_history_file_opened(w.app, guide);
    nav_history_file_opened(w.app, util); /* the most recent */
    /* Nothing typed: the recent files of the project first, most recent first */
    quick_open_show(w.app);
    wait_listed(&w);
    g_assert_cmpstr(wait_row(&w, 0, "src/util.c"), ==, "src/util.c");
    g_assert_cmpstr(wait_row(&w, 1, "docs/guide.md"), ==, "docs/guide.md");
    app_dialog_dismiss_top(GTK_WINDOW(w.win));
    spin(50);
    /* Alt+R: the recent places, folders first but the one shown */
    gchar* other = g_build_filename(w.dir, "src", NULL);
    nav_history_folder_changed(w.app, NULL, w.dir, NULL);
    nav_history_folder_changed(w.app, NULL, other, NULL);
    quick_open_show_recent(NULL);
    quick_open_show_recent(w.app);
    g_assert_nonnull(dialog_of(&w));
    g_assert_cmpstr(wait_row(&w, 0, other), ==, other);
    g_assert_cmpstr(wait_row(&w, 1, util), ==, util);
    g_assert_cmpstr(wait_row(&w, 2, guide), ==, guide);
    g_assert_cmpstr(note(&w), ==,
                    "3 of 3 recent places · Enter opens a folder or shows a file, Ctrl+Enter edits a file");
    g_free(other);
    type(&w, "guide");
    g_assert_cmpuint(rows(&w), ==, 1);
    g_assert_cmpstr(wait_row(&w, 0, guide), ==, guide);
    g_free(guide);
    g_free(util);
    world_free(&w);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    gchar* home = g_dir_make_tmp("qopen-home-XXXXXX", NULL);
    g_setenv("XDG_CONFIG_HOME", home, TRUE);
    g_setenv("XDG_DATA_HOME", home, TRUE);
    g_setenv("XDG_STATE_HOME", home, TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/quick_open/list", test_list);
    g_test_add_func("/quick_open/gone", test_gone);
    g_test_add_func("/quick_open/recent", test_recent);
    gint rc = g_test_run();
    gchar* cmd = g_strdup_printf("rm -rf '%s'", home);
    (void)!system(cmd);
    g_free(cmd);
    g_free(home);
    return rc;
}
