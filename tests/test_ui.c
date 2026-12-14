/* Unit tests of ui (rust/lookin/src/chrome/ui.rs) on an application of its
 * own (a window with the explorer, the preview notebook and the terminal
 * box; no terminal, no editor): the pane pair built (viewer and terminal,
 * the viewer shrinking only beside, the event), its orientation set again
 * and toggled (the workspace's orientation, the events), the idle that
 * restores the shares, the focus cycle (explorer, preview, back; a hidden
 * explorer skipped), keys (Ctrl+Shift+L toggles, an unknown key not taken,
 * Ctrl+Q quits only a running loop and confirms first), close_shown_tab()
 * with nothing to close, ui_confirm_quit() without unsaved changes saving
 * the session. Needs a display: skipped without. */
#include "chrome/ui.h"
#include "core/app_events.h"
#include "widgets/dialog.h"
#include "workspace/session_store.h"
#include "display_test.h"
#include <glib/gstdio.h>

static AppData* app;
static GtkWidget* win;
static gchar* dir;
static gint rebuilt, changed;

static void on_rebuilt(AppData* a) {
    g_assert_true(a == app);
    rebuilt++;
}

static void on_changed(AppData* a) {
    g_assert_true(a == app);
    changed++;
}

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

static void setup(void) {
    app = g_new0(AppData, 1);
    app->base_dir = g_strdup(dir);
    app->num_workspaces = 1;
    VirtualLayout* ws = &app->workspaces[0];
    ws->files_vis = ws->preview_vis = TRUE;
    ws->base_dir = g_strdup(dir);
    ws->expanded_paths = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, NULL);
    app->expanded_paths = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, NULL);
    app->tree_view = gtk_entry_new();
    app->left_vbox = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_box_append(GTK_BOX(app->left_vbox), app->tree_view);
    app->text_view = gtk_text_view_new();
    app->buffer = g_object_ref(gtk_text_view_get_buffer(GTK_TEXT_VIEW(app->text_view)));
    app->notebook = gtk_notebook_new();
    gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), app->text_view, gtk_label_new("Preview"));
    app->viewer_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_box_append(GTK_BOX(app->viewer_box), app->notebook);
    app->term_scroll = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_widget_set_visible(app->term_scroll, FALSE);
    app->main_paned = gtk_paned_new(GTK_ORIENTATION_HORIZONTAL);
    gtk_paned_set_start_child(GTK_PANED(app->main_paned), app->left_vbox);
    gtk_paned_set_position(GTK_PANED(app->main_paned), 200);
    win = display_test_window(app_dialog_window_overlay_new(app->main_paned));
    gtk_window_set_default_size(GTK_WINDOW(win), 800, 500);
    app->window = GTK_WINDOW(win);
    app_events_subscribe(app, APP_EVENT_LAYOUT_REBUILT, on_rebuilt);
    app_events_subscribe(app, APP_EVENT_LAYOUT_CHANGED, on_changed);
    rebuilt = changed = 0;
}

static void teardown(void) {
    gtk_window_destroy(GTK_WINDOW(win));
    app_events_free(app);
    g_object_unref(app->buffer);
}

static void test_layout(void) {
    if (no_display()) return;
    setup();
    layout_build(app, GTK_ORIENTATION_HORIZONTAL);
    GtkWidget* rp = app->right_paned;
    g_assert_true(GTK_IS_PANED(rp));
    g_assert_true(gtk_paned_get_end_child(GTK_PANED(app->main_paned)) == rp);
    g_assert_true(gtk_paned_get_start_child(GTK_PANED(rp)) == app->viewer_box);
    g_assert_true(gtk_paned_get_end_child(GTK_PANED(rp)) == app->term_scroll);
    g_assert_false(gtk_paned_get_resize_start_child(GTK_PANED(rp)));
    g_assert_true(gtk_paned_get_resize_end_child(GTK_PANED(rp)));
    g_assert_true(gtk_paned_get_shrink_start_child(GTK_PANED(rp))); /* beside: the viewer shrinks */
    g_assert_true(gtk_paned_get_shrink_end_child(GTK_PANED(rp)));
    gint w = 0, h = 0;
    gtk_widget_get_size_request(app->term_scroll, &w, &h);
    g_assert_cmpint(w, ==, 120);
    g_assert_cmpint(h, ==, 80);
    g_assert_cmpint(rebuilt, ==, 1);
    /* Built again: the same pair, stacked; the viewer no longer shrinks */
    layout_build(app, GTK_ORIENTATION_VERTICAL);
    g_assert_true(app->right_paned == rp);
    g_assert_cmpint(gtk_orientable_get_orientation(GTK_ORIENTABLE(rp)), ==, GTK_ORIENTATION_VERTICAL);
    g_assert_false(gtk_paned_get_shrink_start_child(GTK_PANED(rp)));
    g_assert_cmpint(rebuilt, ==, 2);
    /* Toggled: beside again, the workspace records it */
    layout_toggle(app);
    g_assert_cmpint(gtk_orientable_get_orientation(GTK_ORIENTABLE(rp)), ==, GTK_ORIENTATION_HORIZONTAL);
    g_assert_cmpint(app->workspaces[0].right_orient, ==, GTK_ORIENTATION_HORIZONTAL);
    g_assert_true(gtk_paned_get_shrink_start_child(GTK_PANED(rp)));
    g_assert_cmpint(changed, ==, 1);
    g_assert_cmpint(rebuilt, ==, 3);
    /* Ctrl+Shift+L toggles too; a plain key is not the window's */
    g_assert_true(on_window_key_press(NULL, GDK_KEY_L, 0, GDK_CONTROL_MASK | GDK_SHIFT_MASK, app));
    g_assert_cmpint(app->workspaces[0].right_orient, ==, GTK_ORIENTATION_VERTICAL);
    g_assert_cmpint(changed, ==, 2);
    g_assert_false(on_window_key_press(NULL, GDK_KEY_a, 0, 0, app));
    g_assert_false(on_window_key_press(NULL, GDK_KEY_L, 0, GDK_SHIFT_MASK, app));
    g_assert_false(on_window_key_press(NULL, GDK_KEY_l, 0, GDK_CONTROL_MASK, app));
    g_assert_cmpint(changed, ==, 2);
    /* The idle restoring the shares: once */
    g_assert_false(layout_position_idle(app));
    g_assert_cmpint(rebuilt, ==, 5);
    teardown();
}

static void test_focus(void) {
    if (no_display()) return;
    setup();
    layout_build(app, GTK_ORIENTATION_HORIZONTAL);
    spin(100);
    gtk_widget_grab_focus(app->tree_view);
    focus_next_panel(app);
    spin(30);
    GtkWidget* f = gtk_window_get_focus(GTK_WINDOW(win));
    g_assert_true(f == app->text_view);
    focus_next_panel(app); /* two panels: back to the explorer */
    spin(30);
    f = gtk_window_get_focus(GTK_WINDOW(win));
    g_assert_true(f == app->tree_view || gtk_widget_is_ancestor(f, app->tree_view));
    focus_prev_panel(app);
    spin(30);
    g_assert_true(gtk_window_get_focus(GTK_WINDOW(win)) == app->text_view);
    /* Alt+Left / Alt+Right: the same cycle */
    g_assert_true(on_window_key_press(NULL, GDK_KEY_Left, 0, GDK_ALT_MASK, app));
    spin(30);
    f = gtk_window_get_focus(GTK_WINDOW(win));
    g_assert_true(f == app->tree_view || gtk_widget_is_ancestor(f, app->tree_view));
    /* The explorer hidden: only the preview */
    gtk_widget_set_visible(app->left_vbox, FALSE);
    focus_adjacent_panel(1, app);
    spin(30);
    g_assert_true(gtk_window_get_focus(GTK_WINDOW(win)) == app->text_view);
    focus_adjacent_panel(-1, app);
    spin(30);
    g_assert_true(gtk_window_get_focus(GTK_WINDOW(win)) == app->text_view);
    /* Nothing to close */
    close_shown_tab(app);
    g_assert_cmpint(gtk_notebook_get_n_pages(GTK_NOTEBOOK(app->notebook)), ==, 1);
    teardown();
}

static void test_quit(void) {
    if (no_display()) return;
    setup();
    layout_build(app, GTK_ORIENTATION_HORIZONTAL);
    gchar* session = session_default_path();
    g_unlink(session);
    /* No unsaved change: confirmed, the session saved */
    g_assert_true(ui_confirm_quit(app));
    g_assert_true(g_file_test(session, G_FILE_TEST_EXISTS));
    /* Ctrl+Q: taken; a loop that does not run is left alone */
    app->main_loop = g_main_loop_new(NULL, FALSE);
    g_unlink(session);
    g_assert_true(on_window_key_press(NULL, GDK_KEY_q, 0, GDK_CONTROL_MASK, app));
    g_assert_true(g_file_test(session, G_FILE_TEST_EXISTS)); /* confirmed first */
    g_assert_false(g_main_loop_is_running(app->main_loop));
    /* A running loop: left */
    g_idle_add_once((GSourceOnceFunc)ui_quit, app);
    g_main_loop_run(app->main_loop); /* returns once ui_quit() leaves it */
    g_assert_false(g_main_loop_is_running(app->main_loop));
    g_main_loop_unref(app->main_loop);
    app->main_loop = NULL;
    ui_quit(app); /* no loop: nothing */
    g_free(session);
    teardown();
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    dir = g_dir_make_tmp("test_ui-XXXXXX", NULL);
    gchar* cfg = g_build_filename(dir, "config", NULL);
    gchar* data = g_build_filename(dir, "data", NULL);
    g_setenv("XDG_CONFIG_HOME", cfg, TRUE);
    g_setenv("XDG_DATA_HOME", data, TRUE);
    g_free(cfg);
    g_free(data);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/ui/layout", test_layout);
    g_test_add_func("/ui/focus", test_focus);
    g_test_add_func("/ui/quit", test_quit);
    gint rc = g_test_run();
    gchar* argv_rm[] = {"rm", "-rf", dir, NULL};
    g_spawn_sync(NULL, argv_rm, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL, NULL, NULL, NULL, NULL);
    g_free(dir);
    return rc;
}
