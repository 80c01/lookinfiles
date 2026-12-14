/* Unit tests of layout_switcher (rust/lookin/src/workspace/layout_switcher.rs)
 * on the real editor, terminal (VTE terminals, their "shell" a fake that
 * waits), editor_layout, layout_store, layouts and workspace modules
 * (workspace_switch() and workspace_show_panels() counted through their
 * chrome event). Without the top-bar button shown, the
 * Edit Layouts dialog; the rows (current, default, saved, Auto with open
 * files, the presets), the first selected; Alt+L or a second show selecting
 * the next (wrapping); a selected row previewed after the delay and put back
 * on Escape; a row activated applied; Ctrl+Q quitting; Edit Layouts…
 * opening the dialog once closed; NULL and a workspace out of range ignored.
 * Needs a display and VTE: skipped without. */
#include "workspace/layout_switcher.h"
#include "core/app_events.h"
#include "explorer/explorer_tree.h"
#include "editor/editor.h"
#include "terminal/terminal.h"
#include "widgets/dialog.h"
#include "workspace/editor_layout.h"
#include "workspace/layout_store.h"
#include "display_test.h"
#include <glib/gstdio.h>

#ifdef HAVE_VTE

static AppData* app;
static GtkWidget* win;
static gchar* dir;
static gint shows, switches, quits, dialogs;
static guint dismisser;

/* The real workspace: workspace_switch() and workspace_show_panels() seen
 * by the chrome event each emits while switching_ws is set, one per call
 * (until an event comes with switching_ws unset; a terminal spawned for the
 * panel emits one before, the rows selected after). A switch clears
 * game_mode_just_unlocked before its event, showing the panels does not:
 * the test keeps it set. */
static gint period; /* 0, or the call seen: 1 show, 2 switch */

static void on_any_event(AppData* a) {
    g_assert_true(a == app);
    if (!app->switching_ws) period = 0;
}

static void on_workspace_chrome(AppData* a) {
    on_any_event(a);
    if (!app->switching_ws) return;
    gint kind = app->game_mode_just_unlocked ? 1 : 2;
    app->game_mode_just_unlocked = TRUE;
    if (kind <= period) return; /* (a show seen first was the switch's) */
    if (period == 1) shows--;
    if (kind == 1) shows++;
    if (kind == 2) switches++;
    period = kind;
}

static void on_quit(AppData* a) {
    g_assert_true(a == app);
    quits++;
}

/* The Edit Layouts dialog runs its own loop: counted and dismissed */
static gboolean dismiss(gpointer data) {
    (void)data;
    if (app_dialog_is_open(GTK_WINDOW(win))) {
        dialogs++;
        app_dialog_dismiss_top(GTK_WINDOW(win));
    }
    return G_SOURCE_CONTINUE;
}

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

static void setup(gboolean button) {
    app = g_new0(AppData, 1);
    app->base_dir = g_strdup(dir);
    app->num_workspaces = 2;
    app->default_editor_mode = EDITOR_MODE_NOTEPAD;
    app->text_view = gtk_text_view_new();
    app->buffer = g_object_ref(gtk_text_view_get_buffer(GTK_TEXT_VIEW(app->text_view)));
    app->notebook = gtk_notebook_new();
    gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), gtk_label_new("preview"), gtk_label_new("Preview"));
    app->viewer_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_box_append(GTK_BOX(app->viewer_box), app->notebook);
    gtk_box_append(GTK_BOX(app->viewer_box), app->text_view);
    app->editor_box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    gtk_widget_set_hexpand(app->editor_box, TRUE);
    app->term_scroll = gtk_scrolled_window_new();
    GtkWidget* box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 0);
    gtk_box_append(GTK_BOX(box), app->viewer_box);
    gtk_box_append(GTK_BOX(box), app->editor_box);
    gtk_box_append(GTK_BOX(box), app->term_scroll);
    GtkWidget* top = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    app->layouts_btn = gtk_button_new_with_label("Layouts");
    gtk_widget_set_visible(app->layouts_btn, button);
    gtk_box_append(GTK_BOX(top), app->layouts_btn);
    gtk_box_append(GTK_BOX(top), box);
    win = display_test_window(app_dialog_window_overlay_new(top));
    gtk_window_set_default_size(GTK_WINDOW(win), 900, 500);
    app->window = GTK_WINDOW(win);
    /* The explorer the real workspace lists into (outside the window) */
    app->tree = explorer_tree_new();
    app->tree_view = g_object_ref_sink(explorer_tree_get_widget(app->tree));
    app->expanded_paths = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, NULL);
    terminal_init(app, app->term_scroll);
    for (gint w = 0; w < 2; w++) {
        VirtualLayout* ws = &app->workspaces[w];
        ws->files_vis = TRUE;
        ws->preview_vis = TRUE;
        ws->right_frac = 0.7;
        ws->editor_frac = 0.5;
        ws->editor_dedicated = TRUE;
        terminal_workspace_init(app, ws);
    }
    terminal_workspace_shown(app, &app->workspaces[0]);
    app->editor_dedicated = TRUE;
    app->editor_notebook = editor_notebook_new(app);
    gtk_box_append(GTK_BOX(app->editor_box), app->editor_notebook);
    app_events_subscribe(app, APP_EVENT_QUIT, on_quit);
    for (gint e = 0; e < APP_EVENT_COUNT; e++) {
        if (e != APP_EVENT_CHROME_CHANGED) app_events_subscribe(app, e, on_any_event);
    }
    app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, on_workspace_chrome);
    shows = switches = quits = dialogs = period = 0;
    app->game_mode_just_unlocked = TRUE;
    dismisser = g_timeout_add(20, dismiss, NULL);
    spin(50);
}

static void teardown(void) {
    /* The listing the real workspace started ends with the window */
    if (app->dir_cancellable != NULL) g_cancellable_cancel(app->dir_cancellable);
    spin(30);
    g_source_remove(dismisser);
    editor_free_tabs(app, app->editors, TRUE);
    app->editors = NULL;
    app->workspaces[0].editors = NULL;
    gtk_window_destroy(GTK_WINDOW(win));
    app->term_scroll = NULL;
    spin(30);
    terminal_free(app);
    app_events_free(app);
    g_object_unref(app->buffer);
    /* app kept: idle callbacks may still point to it */
}

static GtkWidget* popover(void) {
    for (GtkWidget* c = gtk_widget_get_first_child(app->layouts_btn); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (GTK_IS_POPOVER(c)) return c;
    }
    return NULL;
}

/* The switcher closed (polled: the workspace re-applied under load) */
static void wait_closed(void) {
    spin(30);
    for (gint i = 0; i < 300 && popover() != NULL; i++) spin(10);
}

static GtkListBox* list(void) {
    GtkWidget* p = popover();
    g_assert_nonnull(p);
    GtkWidget* l = gtk_widget_get_first_child(p);
    while (l != NULL && !GTK_IS_LIST_BOX(l)) {
        GtkWidget* c = gtk_widget_get_first_child(l);
        if (c == NULL) {
            /* back up to the next branch */
            while (l != p && gtk_widget_get_next_sibling(l) == NULL) l = gtk_widget_get_parent(l);
            l = l == p ? NULL : gtk_widget_get_next_sibling(l);
        } else {
            l = c;
        }
    }
    g_assert_nonnull(l);
    return GTK_LIST_BOX(l);
}

static gint rows(void) {
    gint n = 0;
    while (gtk_list_box_get_row_at_index(list(), n) != NULL) n++;
    return n;
}

static gint selected(void) {
    GtkListBoxRow* r = gtk_list_box_get_selected_row(list());
    return r != NULL ? gtk_list_box_row_get_index(r) : -1;
}

static const gchar* row_title(gint i) {
    GtkWidget* r = GTK_WIDGET(gtk_list_box_get_row_at_index(list(), i));
    for (GtkWidget* w = r; w != NULL;) {
        if (GTK_IS_LABEL(w)) return gtk_label_get_text(GTK_LABEL(w));
        GtkWidget* c = gtk_widget_get_first_child(w);
        w = c != NULL ? c : gtk_widget_get_next_sibling(w);
    }
    return NULL;
}

static gboolean key(guint keyval, GdkModifierType mods) {
    GListModel* ctls = gtk_widget_observe_controllers(popover());
    gboolean handled = FALSE; /* by any of them (the popover has its own) */
    for (guint i = 0; i < g_list_model_get_n_items(ctls); i++) {
        GObject* c = g_list_model_get_item(ctls, i);
        if (GTK_IS_EVENT_CONTROLLER_KEY(c)) {
            gboolean one = FALSE;
            g_signal_emit_by_name(c, "key-pressed", keyval, 0, mods, &one);
            handled |= one;
        }
        g_object_unref(c);
    }
    g_object_unref(ctls);
    return handled;
}

static void close_switcher(void) {
    gtk_popover_popdown(GTK_POPOVER(popover()));
    wait_closed();
    g_assert_null(popover());
}

static VirtualLayout* ws(void) {
    return &app->workspaces[app->current_ws];
}

static void write_layouts(const gchar* contents) {
    gchar* path = layout_store_default_path();
    gchar* d = g_path_get_dirname(path);
    g_mkdir_with_parents(d, 0700);
    g_free(d);
    if (contents != NULL) {
        g_file_set_contents(path, contents, -1, NULL);
    } else {
        g_unlink(path);
    }
    g_free(path);
}

static void test_no_button(void) {
    if (no_display()) return;
    setup(FALSE);
    write_layouts(NULL);
    layout_switcher_show(NULL);
    app->current_ws = 2;
    layout_switcher_show(app);
    app->current_ws = -1;
    layout_switcher_show(app);
    app->current_ws = 0;
    spin(30);
    g_assert_cmpint(dialogs, ==, 0);
    /* Hidden button: the dialog instead of the popover */
    layout_switcher_show(app);
    wait_closed();
    g_assert_null(popover());
    g_assert_cmpint(dialogs, ==, 1);
    /* No button at all */
    GtkWidget* keep = app->layouts_btn;
    app->layouts_btn = NULL;
    layout_switcher_show(app);
    spin(30);
    g_assert_cmpint(dialogs, ==, 2);
    app->layouts_btn = keep;
    teardown();
}

static void test_rows_next(void) {
    if (no_display()) return;
    setup(TRUE);
    write_layouts("[Layout 1]\nName=Mine\nExplorer=false\n");
    /* A workspace out of range: nothing, even with the button shown */
    app->current_ws = 2;
    layout_switcher_show(app);
    app->current_ws = 0;
    wait_closed();
    g_assert_null(popover());
    g_assert_cmpint(dialogs, ==, 0);
    layout_switcher_show(app);
    spin(30);
    g_assert_nonnull(popover());
    g_assert_true(gtk_widget_get_visible(popover()));
    /* Current, Default, Mine, then the presets Code, Terminal, Focus */
    g_assert_cmpint(rows(), ==, 6);
    g_assert_cmpstr(row_title(0), ==, "Current Layout");
    g_assert_cmpstr(row_title(2), ==, "Mine");
    g_assert_cmpstr(row_title(5), ==, "Focus (built-in)");
    g_assert_cmpint(selected(), ==, 0);
    /* The presets separated from the saved ones */
    g_assert_nonnull(gtk_list_box_row_get_header(gtk_list_box_get_row_at_index(list(), 3)));
    g_assert_null(gtk_list_box_row_get_header(gtk_list_box_get_row_at_index(list(), 2)));
    /* A second show and Alt+L: the next row, wrapping after the last */
    layout_switcher_show(app);
    g_assert_cmpint(selected(), ==, 1);
    g_assert_true(key(GDK_KEY_l, GDK_ALT_MASK));
    g_assert_cmpint(selected(), ==, 2);
    g_assert_true(key(GDK_KEY_L, GDK_ALT_MASK));
    g_assert_cmpint(selected(), ==, 3);
    g_assert_false(key(GDK_KEY_l, GDK_ALT_MASK | GDK_SHIFT_MASK));
    g_assert_false(key(GDK_KEY_l, 0));
    g_assert_false(key(GDK_KEY_x, GDK_CONTROL_MASK));
    g_assert_cmpint(selected(), ==, 3);
    layout_switcher_show(app);
    layout_switcher_show(app);
    g_assert_cmpint(selected(), ==, 5);
    layout_switcher_show(app);
    g_assert_cmpint(selected(), ==, 0);
    close_switcher();
    g_assert_cmpint(quits, ==, 0);
    g_assert_cmpint(dialogs, ==, 0);
    teardown();
}

static void test_auto_row(void) {
    if (no_display()) return;
    setup(TRUE);
    write_layouts(NULL);
    layout_switcher_show(app);
    spin(30);
    g_assert_cmpint(rows(), ==, 5); /* no file open: no Auto */
    g_assert_cmpstr(row_title(1), !=, "Auto");
    close_switcher();
    /* (the preview notebook: closing put the editor panel back anew) */
    editor_open_untitled(app, GTK_NOTEBOOK(app->notebook), EDITOR_MODE_NOTEPAD);
    editor_open_untitled(app, GTK_NOTEBOOK(app->notebook), EDITOR_MODE_NOTEPAD);
    spin(30);
    g_assert_cmpuint(editor_layout_file_count(app), ==, 2);
    layout_switcher_show(app);
    spin(30);
    g_assert_cmpint(rows(), ==, 6);
    g_assert_cmpstr(row_title(2), ==, "Auto (built-in)");
    g_assert_nonnull(gtk_list_box_row_get_header(gtk_list_box_get_row_at_index(list(), 2)));
    close_switcher();
    /* A saved layout named Auto takes its place */
    write_layouts("[Layout 1]\nName=Auto\nExplorer=false\n");
    layout_switcher_show(app);
    spin(30);
    g_assert_cmpint(rows(), ==, 6);
    g_assert_cmpstr(row_title(2), ==, "Auto");
    g_assert_null(gtk_list_box_row_get_header(gtk_list_box_get_row_at_index(list(), 2)));
    g_assert_nonnull(gtk_list_box_row_get_header(gtk_list_box_get_row_at_index(list(), 3)));
    close_switcher();
    teardown();
}

static void test_preview_escape(void) {
    if (no_display()) return;
    setup(TRUE);
    write_layouts(NULL);
    layout_switcher_show(app);
    spin(30);
    /* Focus selected: nothing before the delay, then shown in full */
    gtk_list_box_select_row(list(), gtk_list_box_get_row_at_index(list(), 4));
    spin(40);
    g_assert_true(ws()->files_vis);
    gint before = shows;
    spin(200);
    g_assert_false(ws()->files_vis);
    g_assert_cmpint(shows, >, before);
    g_assert_true(gtk_widget_has_focus(GTK_WIDGET(gtk_list_box_get_row_at_index(list(), 4))));
    /* Back to the current row: the start again */
    gtk_list_box_select_row(list(), gtk_list_box_get_row_at_index(list(), 0));
    spin(200);
    g_assert_true(ws()->files_vis);
    /* Moving on before the delay: only the last row previewed */
    gtk_list_box_select_row(list(), gtk_list_box_get_row_at_index(list(), 4));
    spin(40);
    gtk_list_box_select_row(list(), gtk_list_box_get_row_at_index(list(), 2));
    spin(100);
    g_assert_true(ws()->files_vis);
    spin(150);
    gtk_list_box_select_row(list(), gtk_list_box_get_row_at_index(list(), 4));
    spin(200);
    g_assert_false(ws()->files_vis);
    /* Away and back before the delay: the row shown is not shown again */
    before = shows;
    gtk_list_box_select_row(list(), gtk_list_box_get_row_at_index(list(), 2));
    spin(30);
    gtk_list_box_select_row(list(), gtk_list_box_get_row_at_index(list(), 4));
    spin(200);
    g_assert_cmpint(shows, ==, before);
    g_assert_false(ws()->files_vis);
    /* Escape (popdown): put back, nothing applied */
    gtk_list_box_select_row(list(), gtk_list_box_get_row_at_index(list(), 2));
    close_switcher();
    spin(200);
    g_assert_true(ws()->files_vis);
    g_assert_cmpint(switches, ==, 0);
    g_assert_cmpint(dialogs, ==, 0);
    teardown();
}

static void test_activate_quit_edit(void) {
    if (no_display()) return;
    setup(TRUE);
    write_layouts(NULL);
    /* Activating a row applies it */
    layout_switcher_show(app);
    spin(30);
    g_signal_emit_by_name(gtk_list_box_get_row_at_index(list(), 4), "activate");
    wait_closed();
    g_assert_null(popover());
    g_assert_false(ws()->files_vis);
    g_assert_cmpint(switches, ==, 1);
    /* Activating the current one changes nothing */
    layout_switcher_show(app);
    spin(30);
    g_signal_emit_by_name(gtk_list_box_get_row_at_index(list(), 0), "activate");
    wait_closed();
    g_assert_null(popover());
    g_assert_false(ws()->files_vis);
    g_assert_cmpint(switches, ==, 1);
    /* Ctrl+Q (any shift): closes and quits */
    layout_switcher_show(app);
    spin(30);
    g_assert_true(key(GDK_KEY_Q, GDK_CONTROL_MASK | GDK_SHIFT_MASK));
    spin(30);
    g_assert_cmpint(quits, ==, 1);
    g_assert_null(popover());
    layout_switcher_show(app);
    spin(30);
    g_assert_true(key(GDK_KEY_q, GDK_CONTROL_MASK));
    spin(30);
    g_assert_cmpint(quits, ==, 2);
    g_assert_cmpint(dialogs, ==, 0);
    /* Edit Layouts…: the dialog once closed, the panels put back */
    layout_switcher_show(app);
    spin(30);
    gtk_list_box_select_row(list(), gtk_list_box_get_row_at_index(list(), 2));
    spin(200);
    g_assert_true(ws()->files_vis); /* Code shows the explorer */
    GtkWidget* edit = NULL;
    for (GtkWidget* w = gtk_widget_get_first_child(gtk_popover_get_child(GTK_POPOVER(popover()))); w != NULL;
         w = gtk_widget_get_next_sibling(w)) {
        if (GTK_IS_BUTTON(w)) edit = w;
    }
    g_assert_nonnull(edit);
    g_signal_emit_by_name(edit, "clicked");
    wait_closed();
    g_assert_null(popover());
    spin(60);
    g_assert_cmpint(dialogs, ==, 1);
    g_assert_false(ws()->files_vis);
    g_assert_cmpint(switches, ==, 1);
    teardown();
}

static void test_pointer(void) {
    if (no_display()) return;
    setup(TRUE);
    write_layouts(NULL);
    layout_switcher_show(app);
    spin(60);
    GtkListBox* l = list();
    GtkEventController* motion = NULL;
    GListModel* ctls = gtk_widget_observe_controllers(GTK_WIDGET(l));
    for (guint i = 0; i < g_list_model_get_n_items(ctls); i++) {
        GObject* c = g_list_model_get_item(ctls, i);
        if (GTK_IS_EVENT_CONTROLLER_MOTION(c)) motion = GTK_EVENT_CONTROLLER(c);
        g_object_unref(c);
    }
    g_object_unref(ctls);
    g_assert_nonnull(motion);
    graphene_rect_t r;
    g_assert_true(gtk_widget_compute_bounds(GTK_WIDGET(gtk_list_box_get_row_at_index(l, 4)), GTK_WIDGET(l), &r));
    gdouble y = r.origin.y + r.size.height / 2;
    /* Entering over a row selects it, focuses it, previews it */
    g_signal_emit_by_name(motion, "enter", 5.0, y);
    g_assert_cmpint(selected(), ==, 4);
    g_assert_true(gtk_widget_has_focus(GTK_WIDGET(gtk_list_box_get_row_at_index(l, 4))));
    spin(200);
    g_assert_false(ws()->files_vis);
    /* Moving within the selected row keeps the focus where it is */
    gtk_widget_grab_focus(gtk_widget_get_last_child(gtk_popover_get_child(GTK_POPOVER(popover()))));
    g_signal_emit_by_name(motion, "motion", 5.0, y);
    g_assert_false(gtk_widget_has_focus(GTK_WIDGET(gtk_list_box_get_row_at_index(l, 4))));
    /* Below the rows: nothing */
    g_signal_emit_by_name(motion, "motion", 5.0, 5000.0);
    g_assert_cmpint(selected(), ==, 4);
    close_switcher();
    spin(200);
    g_assert_true(ws()->files_vis);
    teardown();
}

#endif

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
#ifdef HAVE_VTE
    dir = g_dir_make_tmp("test-layout-switcher-XXXXXX", NULL);
    g_setenv("XDG_CONFIG_HOME", dir, TRUE);
    gchar* shell = g_build_filename(dir, "shell", NULL);
    g_file_set_contents(shell, "#!/bin/sh\nexec sleep 600\n", -1, NULL);
    g_chmod(shell, 0755);
    g_setenv("SHELL", shell, TRUE);
    g_free(shell);
#endif
    g_test_init(&argc, &argv, NULL);
#ifdef HAVE_VTE
    g_test_add_func("/layout_switcher/no_button", test_no_button);
    g_test_add_func("/layout_switcher/rows_next", test_rows_next);
    g_test_add_func("/layout_switcher/auto_row", test_auto_row);
    g_test_add_func("/layout_switcher/preview_escape", test_preview_escape);
    g_test_add_func("/layout_switcher/activate_quit_edit", test_activate_quit_edit);
    g_test_add_func("/layout_switcher/pointer", test_pointer);
#endif
    int rc = g_test_run();
#ifdef HAVE_VTE
    gchar* cmd = g_strdup_printf("rm -rf '%s'", dir);
    if (system(cmd) != 0) rc = 1;
    g_free(cmd);
    g_free(dir);
#endif
    return rc;
}
