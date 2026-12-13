/* Unit tests of sidebar (rust/lookin/src/chrome/sidebar.rs): the explorer
 * panel header over a real explorer tree (file list, bookmarks, notes,
 * machines) of a folder of the test. The header without an application;
 * the title and the action bar of each view; the folder section; the
 * hidden files toggle; the games switch shown after the unlock; the view
 * switches (a click on the shown view focuses its list); the collapse
 * toggle following the rows at idle and after a model swap; an action's
 * dialog; sidebar_free(). Needs a display: skipped without one. */
#include "chrome/sidebar.h"
#include "core/app_events.h"
#include "explorer/bookmarks.h"
#include "explorer/explorer_row.h"
#include "explorer/explorer_tree.h"
#include "explorer/file_list.h"
#include "explorer/remote.h"
#include "explorer/tree_nav.h"
#include "notes/notes.h"
#include "widgets/dialog.h"
#include "display_test.h"

#include <glib/gstdio.h>
#include <string.h>

static gchar* root;
static AppData* app;
static GtkWidget* win;
static GtkWidget* header;
static GtkWidget* entry;
static GString* events;

static void on_chrome(AppData* a) {
    (void)a;
    g_string_append(events, "[chrome]");
}
static void on_files(AppData* a) {
    (void)a;
    g_string_append(events, "[files]");
}

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

static void write_file(const gchar* rel, const gchar* text) {
    gchar* p = g_build_filename(root, rel, NULL);
    gchar* dir = g_path_get_dirname(p);
    g_mkdir_with_parents(dir, 0700);
    g_file_set_contents(p, text, -1, NULL);
    g_free(dir);
    g_free(p);
}

static const gchar* title_text(void);

static void setup(void) {
    if (app != NULL) return;
    events = g_string_new(NULL);
    app = g_new0(AppData, 1);
    app->expanded_paths = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, NULL);
    app->num_workspaces = 1;
    app->tree = explorer_tree_new();
    app->tree_view = explorer_tree_get_widget(app->tree);
    g_signal_connect(app->tree, "row-toggled", G_CALLBACK(on_tree_row_toggled), app);
    app->text_view = gtk_text_view_new();
    app->buffer = gtk_text_view_get_buffer(GTK_TEXT_VIEW(app->text_view));
    app->notebook = gtk_notebook_new();
    gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), gtk_label_new("p"), gtk_label_new("Preview"));
    app->viewer_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    entry = gtk_entry_new();
    gtk_box_append(GTK_BOX(app->viewer_box), entry);
    gtk_box_append(GTK_BOX(app->viewer_box), app->notebook);
    app->left_vbox = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    GtkWidget* scroll = gtk_scrolled_window_new();
    gtk_widget_set_size_request(scroll, 300, 300);
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), app->tree_view);
    gtk_box_append(GTK_BOX(app->left_vbox), scroll);
    GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    gtk_box_append(GTK_BOX(box), app->left_vbox);
    gtk_box_append(GTK_BOX(box), app->viewer_box);
    win = gtk_window_new();
    gtk_window_set_default_size(GTK_WINDOW(win), 700, 500);
    gtk_window_set_child(GTK_WINDOW(win), app_dialog_window_overlay_new(box));
    gtk_window_present(GTK_WINDOW(win));
    app->window = GTK_WINDOW(win);
    app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, on_chrome);
    app_events_subscribe(app, APP_EVENT_FILES_CHANGED, on_files);
    bookmarks_init(app);
    notes_init(app);
    remote_init(app);
    app->sidebar_view = SIDEBAR_VIEW_FILES;
    app->base_dir = g_strdup(root);
    reload_directory(app, root);
    header = create_sidebar_header(app);
    gtk_box_prepend(GTK_BOX(app->left_vbox), header);
    /* The title comes with the first update */
    g_assert_cmpstr(title_text(), ==, "");
    g_assert_true(sidebar_header_update(app));
    spin(100);
}

/* The button of the header whose tooltip is tip */
static GtkWidget* button(const gchar* tip) {
    for (GtkWidget* w = gtk_widget_get_first_child(header); w != NULL; w = gtk_widget_get_next_sibling(w)) {
        for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
            if (GTK_IS_BUTTON(c) && g_strcmp0(gtk_widget_get_tooltip_text(c), tip) == 0) return c;
        }
    }
    return NULL;
}

static GtkWidget* named(const gchar* name) {
    for (GtkWidget* w = gtk_widget_get_first_child(header); w != NULL; w = gtk_widget_get_next_sibling(w)) {
        if (g_strcmp0(gtk_widget_get_name(w), name) == 0) return w;
        for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
            if (g_strcmp0(gtk_widget_get_name(c), name) == 0) return c;
        }
    }
    return NULL;
}

static const gchar* title_text(void) {
    return gtk_label_get_text(GTK_LABEL(named("sidebar-title")));
}

static gboolean tree_focused(void) {
    GtkWidget* f = gtk_window_get_focus(GTK_WINDOW(win));
    return f != NULL && (f == app->tree_view || gtk_widget_is_ancestor(f, app->tree_view));
}

static gchar* icon_of(GtkWidget* btn) {
    GtkWidget* im = gtk_button_get_child(GTK_BUTTON(btn));
    if (im == NULL || !GTK_IS_IMAGE(im) || gtk_image_get_storage_type(GTK_IMAGE(im)) != GTK_IMAGE_GICON) {
        return g_strdup("");
    }
    return g_icon_to_string(gtk_image_get_gicon(GTK_IMAGE(im)));
}

/* A dialog shown on the window: its title kept, cancelled */
static gchar* dialog_title;
static gboolean cancel_dialog(gpointer data) {
    (void)data;
    for (GtkWidget* w = gtk_widget_get_first_child(gtk_window_get_child(GTK_WINDOW(win))); w != NULL;
         w = gtk_widget_get_next_sibling(w)) {
        if (APP_IS_DIALOG(w) && gtk_widget_get_visible(w)) {
            GtkWidget* l = w;
            while (l != NULL && !GTK_IS_LABEL(l)) l = gtk_widget_get_first_child(l);
            g_free(dialog_title);
            dialog_title = g_strdup(l != NULL ? gtk_label_get_text(GTK_LABEL(l)) : "-");
            app_dialog_response(APP_DIALOG(w), APP_RESPONSE_CANCEL);
        }
    }
    return G_SOURCE_CONTINUE;
}

static void show_view(gint view) {
    explorer_set_view(app, view);
    if (view == SIDEBAR_VIEW_BOOKMARKS) bookmarks_refresh(app);
    else if (view == SIDEBAR_VIEW_NOTES) notes_refresh(app);
    else if (view == SIDEBAR_VIEW_REMOTE) remote_refresh(app);
    g_assert_true(sidebar_header_update(app));
}

static void test_no_app(void) {
    if (no_display()) return;
    GtkWidget* lone = g_object_ref_sink(create_sidebar_header(NULL));
    /* The files bar shown, the games switch hidden, Explorer active */
    gint shown = 0;
    for (GtkWidget* w = gtk_widget_get_first_child(lone); w != NULL; w = gtk_widget_get_next_sibling(w)) {
        if (gtk_widget_get_visible(w)) shown++;
    }
    g_assert_cmpint(shown, ==, 2);
    GtkWidget* row = gtk_widget_get_first_child(lone);
    GtkWidget* files = gtk_widget_get_next_sibling(gtk_widget_get_first_child(row));
    g_assert_true(gtk_widget_has_css_class(files, "sidebar-icon-active"));
    g_assert_false(gtk_widget_get_visible(gtk_widget_get_last_child(row)));
    g_assert_false(sidebar_header_update(NULL));
    g_object_unref(lone);
}

static void test_views(void) {
    if (no_display()) return;
    setup();
    g_assert_cmpstr(title_text(), ==, "EXPLORER");
    gchar* upper = g_utf8_strup(strrchr(root, '/') + 1, -1);
    gchar* section = g_strdup_printf("▾ %s", upper);
    GtkWidget* sec = named("sidebar-section");
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(sec)), ==, section);
    g_assert_cmpstr(gtk_widget_get_tooltip_text(sec), ==, root);
    g_free(section);
    g_free(upper);
    g_assert_true(gtk_widget_get_visible(named("sidebar-files-toolbar")));
    g_assert_false(gtk_widget_get_visible(named("sidebar-bm-toolbar")));

    static const struct {
        gint view;
        const gchar* title;
        const gchar* bar;
        const gchar* switch_tip;
    } VIEWS[] = {
        {SIDEBAR_VIEW_BOOKMARKS, "BOOKMARKS", "sidebar-bm-toolbar", "Bookmarks (Ctrl+A)"},
        {SIDEBAR_VIEW_NOTES, "NOTES", "sidebar-buf-toolbar", "Notes (Ctrl+U)"},
        {SIDEBAR_VIEW_REMOTE, "MACHINES", "sidebar-remote-toolbar", "Machines (Ctrl+Shift+R)"},
        {SIDEBAR_VIEW_GAMES, "GAMES", "sidebar-games-toolbar", "Games (Game Mode)"},
        {SIDEBAR_VIEW_FILES, "EXPLORER", "sidebar-files-toolbar", "Explorer (Ctrl+A)"},
    };
    static const gchar* const BARS[] = {"sidebar-files-toolbar", "sidebar-bm-toolbar", "sidebar-buf-toolbar",
                                        "sidebar-remote-toolbar", "sidebar-games-toolbar"};
    for (guint i = 0; i < G_N_ELEMENTS(VIEWS); i++) {
        show_view(VIEWS[i].view);
        g_assert_cmpstr(title_text(), ==, VIEWS[i].title);
        for (guint b = 0; b < G_N_ELEMENTS(BARS); b++) {
            g_assert_cmpint(gtk_widget_get_visible(named(BARS[b])), ==, g_strcmp0(BARS[b], VIEWS[i].bar) == 0);
        }
        g_assert_true(gtk_widget_has_css_class(button(VIEWS[i].switch_tip), "sidebar-icon-active"));
        g_assert_false(gtk_widget_has_css_class(button(i == 0 ? "Notes (Ctrl+U)" : "Bookmarks (Ctrl+A)"),
                                                "sidebar-icon-active"));
    }
    /* Hidden files, the games switch */
    GtkWidget* hidden = button("Toggle Hidden Files (i / I)");
    app->show_hidden = TRUE;
    app->game_mode_unlocked = TRUE;
    g_assert_true(sidebar_header_update(app));
    g_assert_true(gtk_widget_has_css_class(hidden, "sidebar-icon-active"));
    g_assert_true(gtk_widget_get_visible(button("Games (Game Mode)")));
    app->show_hidden = FALSE;
    app->game_mode_unlocked = FALSE;
    g_assert_true(sidebar_header_update(app));
    g_assert_false(gtk_widget_has_css_class(hidden, "sidebar-icon-active"));
    g_assert_false(gtk_widget_get_visible(button("Games (Game Mode)")));
}

static void test_clicks(void) {
    if (no_display()) return;
    setup();
    show_view(SIDEBAR_VIEW_FILES);
    /* A click on the view shown: its list focused */
    gtk_widget_grab_focus(entry);
    g_string_truncate(events, 0);
    g_signal_emit_by_name(button("Explorer (Ctrl+A)"), "clicked");
    g_assert_true(tree_focused());
    g_assert_cmpstr(events->str, ==, "");
    /* Another view: switched to */
    g_signal_emit_by_name(button("Notes (Ctrl+U)"), "clicked");
    g_assert_cmpint(app->sidebar_view, ==, SIDEBAR_VIEW_NOTES);
    gtk_widget_grab_focus(entry);
    g_signal_emit_by_name(button("Notes (Ctrl+U)"), "clicked");
    g_assert_cmpint(app->sidebar_view, ==, SIDEBAR_VIEW_NOTES);
    g_assert_true(tree_focused());
    g_signal_emit_by_name(button("Bookmarks (Ctrl+A)"), "clicked");
    g_assert_cmpint(app->sidebar_view, ==, SIDEBAR_VIEW_BOOKMARKS);
    g_signal_emit_by_name(button("Machines (Ctrl+Shift+R)"), "clicked");
    g_assert_cmpint(app->sidebar_view, ==, SIDEBAR_VIEW_REMOTE);
    /* Back to the files: both events */
    g_string_truncate(events, 0);
    g_signal_emit_by_name(button("Explorer (Ctrl+A)"), "clicked");
    g_assert_cmpint(app->sidebar_view, ==, SIDEBAR_VIEW_FILES);
    g_assert_cmpstr(events->str, ==, "[chrome][files]");
    /* The title pressed: the list focused */
    gtk_widget_grab_focus(entry);
    GtkWidget* title = named("sidebar-title");
    GListModel* ctl = gtk_widget_observe_controllers(title);
    for (guint i = 0; i < g_list_model_get_n_items(ctl); i++) {
        GObject* c = g_list_model_get_item(ctl, i);
        if (GTK_IS_GESTURE_CLICK(c)) g_signal_emit_by_name(c, "pressed", 1, 1.0, 1.0);
        g_object_unref(c);
    }
    g_object_unref(ctl);
    g_assert_true(tree_focused());
    /* Hidden files toggled by its button */
    gboolean hidden = app->show_hidden;
    g_signal_emit_by_name(button("Toggle Hidden Files (i / I)"), "clicked");
    g_assert_cmpint(app->show_hidden, ==, !hidden);
    g_signal_emit_by_name(button("Toggle Hidden Files (i / I)"), "clicked");
    g_assert_cmpint(app->show_hidden, ==, hidden);
    /* New Folder: its dialog (run by the click, cancelled from a timeout) */
    dialog_title = NULL;
    guint id = g_timeout_add(20, cancel_dialog, NULL);
    g_signal_emit_by_name(button("New Folder (Shift+A)"), "clicked");
    g_source_remove(id);
    g_assert_cmpstr(dialog_title, ==, "New Folder");
    g_free(dialog_title);
    dialog_title = NULL;
    id = g_timeout_add(20, cancel_dialog, NULL);
    g_signal_emit_by_name(button("New File (a)"), "clicked");
    g_source_remove(id);
    g_assert_cmpstr(dialog_title, ==, "New File");
    g_free(dialog_title);
}

static ExplorerRow* row_named(const gchar* name) {
    ExplorerRow* r = explorer_tree_get_root(app->tree);
    for (guint i = 0; i < explorer_row_n_children(r); i++) {
        ExplorerRow* c = explorer_row_child(r, i);
        if (g_strcmp0(c->name, name) == 0) return c;
    }
    return NULL;
}

/* The collapse toggle of the files bar until it shows icon (a few seconds) */
static gboolean collapse_shows(const gchar* icon, const gchar* tip) {
    gint64 end = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    for (;;) {
        GtkWidget* btn = gtk_widget_get_last_child(named("sidebar-files-toolbar"));
        gchar* now = icon_of(btn);
        gboolean ok = strstr(now, icon) != NULL && g_strcmp0(gtk_widget_get_tooltip_text(btn), tip) == 0;
        g_free(now);
        if (ok) return TRUE;
        if (g_get_monotonic_time() > end) return FALSE;
        g_main_context_iteration(NULL, FALSE);
    }
}

static void test_collapse(void) {
    if (no_display()) return;
    setup();
    show_view(SIDEBAR_VIEW_FILES);
    reload_directory(app, root);
    g_assert_true(collapse_shows("pan-down", "Expand All Folders"));
    ExplorerRow* sub = NULL;
    gint64 end = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    while ((sub = row_named("sub")) == NULL && g_get_monotonic_time() < end) g_main_context_iteration(NULL, FALSE);
    g_assert_nonnull(sub);
    explorer_tree_set_expanded(app->tree, sub, TRUE);
    g_assert_true(collapse_shows("pan-up", "Collapse All Folders"));
    /* Its click collapses them all */
    g_signal_emit_by_name(gtk_widget_get_last_child(named("sidebar-files-toolbar")), "clicked");
    g_assert_true(collapse_shows("pan-down", "Expand All Folders"));
    /* A new model (workspace switch): followed */
    ExplorerTreeState* saved = explorer_tree_swap_state(app->tree, NULL);
    reload_directory(app, root);
    end = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    while ((sub = row_named("sub")) == NULL && g_get_monotonic_time() < end) g_main_context_iteration(NULL, FALSE);
    g_assert_nonnull(sub);
    explorer_tree_set_expanded(app->tree, sub, TRUE);
    g_assert_true(collapse_shows("pan-up", "Collapse All Folders"));
    explorer_tree_state_free(explorer_tree_swap_state(app->tree, saved));
    reload_directory(app, root);
    g_assert_true(collapse_shows("pan-down", "Expand All Folders"));
    /* The other bars' tooltips */
    g_assert_cmpstr(gtk_widget_get_tooltip_text(gtk_widget_get_last_child(named("sidebar-bm-toolbar"))), ==,
                    "Expand All Bookmark Folders");
    g_assert_cmpstr(gtk_widget_get_tooltip_text(gtk_widget_get_last_child(named("sidebar-buf-toolbar"))), ==,
                    "Collapse All Notebooks"); /* the notes' first notebook is open */
}

static void test_free(void) {
    if (no_display()) return;
    setup();
    /* Made again: the new widgets are updated */
    gtk_box_remove(GTK_BOX(app->left_vbox), header);
    header = create_sidebar_header(app);
    gtk_box_prepend(GTK_BOX(app->left_vbox), header);
    show_view(SIDEBAR_VIEW_NOTES);
    g_assert_cmpstr(title_text(), ==, "NOTES");
    show_view(SIDEBAR_VIEW_FILES);
    sidebar_free(app);
    g_assert_null(app->sidebar_header);
    g_assert_false(sidebar_header_update(app));
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    root = g_dir_make_tmp("sidebar-XXXXXX", NULL);
    gchar* home = g_build_filename(root, ".home", NULL);
    g_setenv("HOME", home, TRUE);
    gchar* data = g_build_filename(home, ".data", NULL);
    g_setenv("XDG_DATA_HOME", data, TRUE);
    g_setenv("XDG_CONFIG_HOME", data, TRUE);
    g_setenv("PATH", "/usr/bin:/bin", TRUE);
    write_file("a.txt", "text\n");
    write_file("sub/s.txt", "s\n");
    write_file("sub/deep/d.txt", "d\n");
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/sidebar/no_app", test_no_app);
    g_test_add_func("/sidebar/views", test_views);
    g_test_add_func("/sidebar/clicks", test_clicks);
    g_test_add_func("/sidebar/collapse", test_collapse);
    g_test_add_func("/sidebar/free", test_free);
    int status = g_test_run();
    const gchar* rm_argv[] = {"rm", "-rf", root, NULL};
    g_spawn_sync(NULL, (gchar**)rm_argv, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL, NULL, NULL, NULL, NULL);
    g_free(data);
    g_free(home);
    return status;
}
