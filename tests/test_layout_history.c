/* Unit tests of layout_history (rust/lookin/src/workspace/layout_history.rs)
 * on the real editor, terminal (VTE terminals, their "shell" a fake that
 * waits), editor_layout, layouts and workspace modules
 * (workspace_show_panels() counted through its chrome event). The first
 * entry at init, a change recorded once settled (the same arrangement not twice, a tab moved to
 * another pane a step), back and forward putting the panels and the editor
 * tabs back, what holds recording
 * (switching workspace, a held layout, a preview), flush, another
 * workspace seeded, reset, a workspace's history removed, can_go out of
 * range, everything freed. Needs a display and VTE: skipped without. */
#include "workspace/layout_history.h"
#include "core/app_events.h"
#include "editor/editor.h"
#include "terminal/terminal.h"
#include "widgets/dialog.h"
#include "workspace/editor_layout.h"
#include "workspace/layout_history_stack.h"
#include "workspace/layouts.h"
#include "display_test.h"
#include <glib/gstdio.h>

#ifdef HAVE_VTE

static AppData* app;
static GtkWidget* win;
static gchar* dir;
static gint shows, chrome;

/* The real workspace: workspace_show_panels() seen by the chrome event it
 * emits while switching_ws is set, once per call (until an event comes
 * with switching_ws unset). workspace_switch() clears
 * game_mode_just_unlocked before its event, showing the panels does not:
 * the test keeps it set. */
static gint period; /* 0, or the call seen: 1 show, 2 switch */

static void on_any_event(AppData* a) {
    g_assert_true(a == app);
    if (!app->switching_ws) period = 0;
}

static void on_chrome(AppData* a) {
    on_any_event(a);
    if (!app->switching_ws) {
        chrome++;
        return;
    }
    gint kind = app->game_mode_just_unlocked ? 1 : 2;
    app->game_mode_just_unlocked = TRUE;
    if (kind <= period) return; /* (a show seen first was the switch's) */
    if (period == 1) shows--;
    if (kind == 1) shows++;
    period = kind;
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
    win = display_test_window(app_dialog_window_overlay_new(box));
    gtk_window_set_default_size(GTK_WINDOW(win), 900, 500);
    app->window = GTK_WINDOW(win);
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
    app_events_subscribe(app, APP_EVENT_LAYOUT_CHANGED, layout_history_on_change);
    for (gint e = 0; e < APP_EVENT_COUNT; e++) {
        if (e != APP_EVENT_CHROME_CHANGED) app_events_subscribe(app, e, on_any_event);
    }
    app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, on_chrome);
    shows = chrome = period = 0;
    app->game_mode_just_unlocked = TRUE;
}

static void teardown(void) {
    /* A listing the real workspace started ends with the window */
    if (app->dir_cancellable != NULL) g_cancellable_cancel(app->dir_cancellable);
    layout_history_free(app);
    g_assert_null(app->layout_history_state);
    g_assert_null(app->workspaces[0].layout_history);
    g_assert_null(app->workspaces[1].layout_history);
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

/* Entries in a workspace's history (struct LayoutHistory starts with its stack) */
static guint length(gint w) {
    VirtualLayout* ws = &app->workspaces[w];
    return ws->layout_history != NULL ? layout_history_stack_length(*(LayoutHistoryStack**)ws->layout_history) : 0;
}

static guint position(gint w) {
    return layout_history_stack_position(*(LayoutHistoryStack**)app->workspaces[w].layout_history);
}

/* Wait for the debounced recording (however loaded the machine): until
 * workspace w's history has n entries, up to 5 s */
static void wait_length(gint w, guint n) {
    gint64 end = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    while (length(w) != n && g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

/* Let any late recording land (a split settles its panes after the call
 * that made it), then record what is pending: the length read next is the
 * length of the history as it stands */
static void settle_history(void) {
    gint64 end = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    guint n = length(0);
    gint64 stable_since = g_get_monotonic_time();
    while (g_get_monotonic_time() < end && g_get_monotonic_time() - stable_since < 500 * 1000) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
        if (length(0) != n) {
            n = length(0);
            stable_since = g_get_monotonic_time();
        }
    }
    layout_history_flush(app);
}

/* The explorer shown or hidden by hand, then the change announced */
static void toggle_files(void) {
    VirtualLayout* ws = &app->workspaces[app->current_ws];
    ws->files_vis = !ws->files_vis;
    app_emit(app, APP_EVENT_LAYOUT_CHANGED);
}

static void test_record_step(void) {
    if (no_display()) return;
    setup();
    /* Not enabled before init */
    toggle_files();
    spin(250);
    g_assert_cmpuint(length(0), ==, 0);
    g_assert_false(layout_history_can_go(app, TRUE));
    toggle_files();
    layout_history_init(app);
    g_assert_cmpuint(length(0), ==, 1);
    g_assert_cmpint(chrome, ==, 1);
    g_assert_false(layout_history_can_go(app, TRUE) || layout_history_can_go(app, FALSE));
    /* Recorded once settled, the same arrangement not twice */
    toggle_files();
    g_assert_cmpuint(length(0), ==, 1);
    wait_length(0, 2);
    g_assert_cmpuint(length(0), ==, 2);
    g_assert_cmpint(chrome, ==, 2);
    app_emit(app, APP_EVENT_LAYOUT_CHANGED);
    spin(250);
    g_assert_cmpuint(length(0), ==, 2);
    g_assert_cmpint(chrome, ==, 2);
    g_assert_true(layout_history_can_go(app, TRUE));
    g_assert_false(layout_history_can_go(app, FALSE));
    /* An editor split is a step */
    guint plain = length(0);
    EditorTab* a = editor_open_untitled(app, GTK_NOTEBOOK(app->editor_notebook), EDITOR_MODE_NOTEPAD);
    EditorTab* b = editor_open_untitled(app, GTK_NOTEBOOK(app->editor_notebook), EDITOR_MODE_NOTEPAD);
    app_emit(app, APP_EVENT_LAYOUT_CHANGED); /* the tabs in the panel: a step */
    wait_length(0, plain + 1);
    guint before = length(0);
    g_assert_cmpuint(before, ==, plain + 1);
    editor_layout_apply(app, "H:0.500([0],[0])");
    app_emit(app, APP_EVENT_LAYOUT_CHANGED);
    wait_length(0, before + 1);
    g_assert_cmpuint(length(0), ==, before + 1);
    g_assert_true(GTK_IS_PANED(gtk_widget_get_first_child(app->editor_box)));
    GtkWidget* holder_b = gtk_widget_get_ancestor(b->container, GTK_TYPE_NOTEBOOK);
    g_assert_true(holder_b != gtk_widget_get_ancestor(a->container, GTK_TYPE_NOTEBOOK));
    /* Back: one notebook again, the panels shown */
    layout_history_back(app);
    g_assert_cmpuint(position(0), ==, before - 1);
    g_assert_true(GTK_IS_NOTEBOOK(gtk_widget_get_first_child(app->editor_box)));
    g_assert_true(gtk_widget_get_ancestor(a->container, GTK_TYPE_NOTEBOOK) ==
                  gtk_widget_get_ancestor(b->container, GTK_TYPE_NOTEBOOK));
    g_assert_cmpint(shows, ==, 1);
    g_assert_true(layout_history_can_go(app, FALSE));
    /* The step back itself is not recorded */
    spin(250);
    g_assert_cmpuint(length(0), ==, before + 1);
    /* Forward: split again */
    layout_history_forward(app);
    g_assert_true(GTK_IS_PANED(gtk_widget_get_first_child(app->editor_box)));
    g_assert_cmpint(shows, ==, 2);
    g_assert_false(layout_history_can_go(app, FALSE));
    layout_history_forward(app); /* at the end: nothing */
    g_assert_cmpint(shows, ==, 2);
    /* A tab moved to the other pane, the panel's shape the same: a step */
    GtkWidget* left = gtk_widget_get_ancestor(a->container, GTK_TYPE_NOTEBOOK);
    settle_history();
    guint without_c = length(0);
    EditorTab* c = editor_open_untitled(app, GTK_NOTEBOOK(left), EDITOR_MODE_NOTEPAD);
    app_emit(app, APP_EVENT_LAYOUT_CHANGED);
    wait_length(0, without_c + 1);
    settle_history();
    guint with_c = length(0);
    g_assert_cmpuint(with_c, ==, without_c + 1);
    editor_move_tab_to(app, c, GTK_NOTEBOOK(gtk_widget_get_ancestor(b->container, GTK_TYPE_NOTEBOOK)), -1, FALSE);
    app_emit(app, APP_EVENT_LAYOUT_CHANGED);
    wait_length(0, with_c + 1);
    g_assert_cmpuint(length(0), ==, with_c + 1);
    layout_history_back(app);
    /* With a again, not with b (the step makes new notebooks: left is gone) */
    GtkWidget* holder_c = gtk_widget_get_ancestor(c->container, GTK_TYPE_NOTEBOOK);
    g_assert_true(holder_c == gtk_widget_get_ancestor(a->container, GTK_TYPE_NOTEBOOK));
    g_assert_true(holder_c != gtk_widget_get_ancestor(b->container, GTK_TYPE_NOTEBOOK));
    layout_history_forward(app);
    g_assert_false(layout_history_can_go(app, FALSE));
    /* Back to the first: the explorer as it was */
    while (layout_history_can_go(app, TRUE)) layout_history_back(app);
    g_assert_cmpuint(position(0), ==, 0);
    g_assert_true(app->workspaces[0].files_vis);
    layout_history_back(app);
    g_assert_cmpuint(position(0), ==, 0);
    /* A change after stepping back drops the forward entries */
    toggle_files();
    wait_length(0, 2);
    g_assert_cmpuint(length(0), ==, 2);
    g_assert_false(layout_history_can_go(app, FALSE));
    teardown();
}

static void test_held(void) {
    if (no_display()) return;
    setup();
    layout_history_init(app);
    /* Switching workspace: ignored */
    app->switching_ws = TRUE;
    toggle_files();
    spin(250);
    g_assert_cmpuint(length(0), ==, 1);
    toggle_files(); /* back as recorded */
    app->switching_ws = FALSE;
    /* A held layout: recorded once released */
    app_layout_hold(app);
    toggle_files();
    spin(250);
    g_assert_cmpuint(length(0), ==, 1);
    app_layout_release(app);
    wait_length(0, 2);
    g_assert_cmpuint(length(0), ==, 2);
    /* During a preview: nothing, not even a step */
    LayoutsPreview* p = layouts_preview_begin(app);
    toggle_files();
    spin(250);
    g_assert_cmpuint(length(0), ==, 2);
    layout_history_back(app);
    g_assert_cmpuint(position(0), ==, 1);
    layouts_preview_end(p, NULL);
    /* Flush: a pending change recorded now; without one, nothing */
    toggle_files();
    layout_history_flush(app);
    g_assert_cmpuint(length(0), ==, 3);
    layout_history_flush(app);
    g_assert_cmpuint(length(0), ==, 3);
    spin(250);
    g_assert_cmpuint(length(0), ==, 3);
    /* Flush while switching: the pending change dropped */
    toggle_files();
    app->switching_ws = TRUE;
    layout_history_flush(app);
    app->switching_ws = FALSE;
    spin(250);
    g_assert_cmpuint(length(0), ==, 3);
    teardown();
}

static void test_workspaces(void) {
    if (no_display()) return;
    setup();
    /* Before init: nothing */
    layout_history_workspace_changed(app);
    layout_history_reset_current(app);
    g_assert_null(app->workspaces[0].layout_history);
    layout_history_init(app);
    toggle_files();
    wait_length(0, 2);
    g_assert_cmpuint(length(0), ==, 2);
    /* Another workspace: seeded once */
    app->current_ws = 1;
    terminal_workspace_shown(app, &app->workspaces[1]);
    gint c = chrome;
    layout_history_workspace_changed(app);
    g_assert_cmpuint(length(1), ==, 1);
    g_assert_cmpint(chrome, ==, c + 1);
    toggle_files();
    wait_length(1, 2);
    layout_history_workspace_changed(app);
    g_assert_cmpuint(length(1), ==, 2);
    /* Reset: one entry */
    layout_history_reset_current(app);
    g_assert_cmpuint(length(1), ==, 1);
    g_assert_cmpuint(length(0), ==, 2);
    /* Removed: freed; NULL ignored */
    layout_history_workspace_removed(&app->workspaces[1]);
    g_assert_null(app->workspaces[1].layout_history);
    layout_history_workspace_removed(NULL);
    layout_history_workspace_removed(&app->workspaces[1]);
    /* can_go out of range or NULL */
    app->current_ws = 2;
    g_assert_false(layout_history_can_go(app, TRUE));
    app->current_ws = -1;
    g_assert_false(layout_history_can_go(app, TRUE));
    g_assert_false(layout_history_can_go(NULL, TRUE));
    layout_history_back(app);
    app->current_ws = 0;
    g_assert_true(layout_history_can_go(app, TRUE));
    layout_history_init(NULL);
    layout_history_free(NULL);
    layout_history_on_change(NULL);
    layout_history_flush(NULL);
    layout_history_back(NULL);
    teardown();
}

#endif

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
#ifdef HAVE_VTE
    dir = g_dir_make_tmp("test-layout-history-XXXXXX", NULL);
    g_setenv("XDG_CONFIG_HOME", dir, TRUE);
    gchar* shell = g_build_filename(dir, "shell", NULL);
    g_file_set_contents(shell, "#!/bin/sh\nexec sleep 600\n", -1, NULL);
    g_chmod(shell, 0755);
    g_setenv("SHELL", shell, TRUE);
    g_free(shell);
#endif
    g_test_init(&argc, &argv, NULL);
#ifdef HAVE_VTE
    g_test_add_func("/layout_history/record_step", test_record_step);
    g_test_add_func("/layout_history/held", test_held);
    g_test_add_func("/layout_history/workspaces", test_workspaces);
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
