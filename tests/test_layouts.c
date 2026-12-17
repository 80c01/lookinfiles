/* Unit tests of layouts (rust/lookin/src/workspace/layouts.rs) on the real
 * editor, terminal (VTE terminals, their "shell" a fake that waits),
 * tagbar and tool tab modules and the real workspace (workspace_switch() and
 * workspace_show_panels() counted through their chrome event). Its own
 * configuration folder (layouts.ini, settings.ini). The capture (the
 * workspace's panels, the editor panel's shape, the tool tabs, tagbars),
 * the panels applied (never an empty window, NULL ignored), a layout
 * applied (dedicated panel and its splits, terminals, a tool tab opened,
 * the workspace re-applied, the tagbars saved, the event), previews (put
 * back as at the start, the tool tabs they opened closed, applied at
 * their end), the rows, titles and separators, and the Edit Layouts
 * dialog driven (save under a name, replace after the confirmation,
 * delete, the default saved and reset, apply). Needs a display and VTE:
 * skipped without. */
#include "workspace/layouts.h"
#include "core/app_events.h"
#include "explorer/explorer_tree.h"
#include "core/settings_store.h"
#include "editor/editor.h"
#include "terminal/terminal.h"
#include "widgets/dialog.h"
#include "display_test.h"
#include <glib/gstdio.h>

#ifdef HAVE_VTE

static AppData* app;
static GtkWidget* win;
static gchar* dir;
static gint switches, shows, changed;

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

static void on_changed(AppData* a) {
    (void)a;
    changed++;
}

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

static gchar* file_text(gchar* path) {
    gchar* text = NULL;
    if (!g_file_get_contents(path, &text, NULL, NULL)) text = g_strdup("");
    g_free(path);
    return text;
}

static void setup(void) {
    gchar* cfg = g_build_filename(dir, "lookinfiles", NULL);
    gchar* cmd = g_strdup_printf("rm -rf '%s'", cfg);
    g_assert_cmpint(system(cmd), ==, 0);
    g_free(cmd);
    g_free(cfg);
    app = g_new0(AppData, 1);
    app->base_dir = g_strdup(dir);
    app->num_workspaces = 2;
    app->current_ws = 1;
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
        terminal_workspace_init(app, ws);
    }
    terminal_workspace_shown(app, &app->workspaces[1]);
    app_events_subscribe(app, APP_EVENT_LAYOUT_CHANGED, on_changed);
    for (gint e = 0; e < APP_EVENT_COUNT; e++) {
        if (e != APP_EVENT_CHROME_CHANGED) app_events_subscribe(app, e, on_any_event);
    }
    app_events_subscribe(app, APP_EVENT_CHROME_CHANGED, on_workspace_chrome);
    switches = shows = changed = period = 0;
    app->game_mode_just_unlocked = TRUE;
}

static void teardown(void) {
    /* The listing the real workspace started ends with the window */
    if (app->dir_cancellable != NULL) g_cancellable_cancel(app->dir_cancellable);
    editor_free_tabs(app, app->editors, TRUE);
    app->editors = NULL;
    app->workspaces[0].editors = NULL;
    app->workspaces[1].editors = NULL;
    gtk_window_destroy(GTK_WINDOW(win));
    app->term_scroll = NULL;
    spin(30);
    terminal_free(app);
    app_events_free(app);
    g_object_unref(app->buffer);
    /* app kept: idle callbacks of the tool tabs may still point to it */
}

static guint count_vte(GtkWidget* w) {
    if (w == NULL) return 0;
    if (VTE_IS_TERMINAL(w)) return 1;
    guint n = 0;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) n += count_vte(c);
    return n;
}

/* Terminals of the current workspace's terminal panel */
static guint terminals(void) {
    return count_vte(terminal_workspace_box(&app->workspaces[app->current_ws]));
}

static void test_capture_panels(void) {
    if (no_display()) return;
    setup();
    VirtualLayout* ws = &app->workspaces[1];
    ws->files_vis = FALSE;
    ws->term_vis = TRUE;
    ws->right_orient = GTK_ORIENTATION_VERTICAL;
    ws->main_frac = 0.25;
    ws->right_frac = 0.4;
    ws->editor_first = TRUE;
    app->settings.tagbar = TRUE;
    app->editor_tagbar_width = -3;
    SavedLayout* l = layouts_capture(app, "Mine");
    g_assert_cmpint(changed, ==, 1);
    g_assert_cmpstr(l->name, ==, "Mine");
    g_assert_false(l->files_vis);
    g_assert_true(l->preview_vis && l->term_vis && l->stacked && l->editor_left);
    g_assert_false(l->editor_dedicated);
    g_assert_cmpfloat(l->main_frac, ==, 0.25);
    g_assert_cmpfloat(l->right_frac, ==, 0.4);
    g_assert_cmpstr(l->editor_splits, ==, "");
    g_assert_true(l->tagbars && l->editor_tagbar && l->editor_tagbar_as_is);
    g_assert_cmpint(l->tagbar_width, ==, 0);
    /* Panels only: never an empty window */
    l->files_vis = l->preview_vis = l->term_vis = FALSE;
    l->stacked = FALSE;
    l->main_frac = 0.5;
    layouts_apply_panels(app, l);
    g_assert_true(ws->preview_vis);
    g_assert_false(ws->files_vis || ws->term_vis);
    g_assert_cmpint(ws->right_orient, ==, GTK_ORIENTATION_HORIZONTAL);
    g_assert_cmpfloat(ws->main_frac, ==, 0.5);
    g_assert_cmpint(shows, ==, 1);
    g_assert_cmpint(switches, ==, 0);
    layouts_apply_panels(NULL, l);
    layouts_apply_panels(app, NULL);
    g_assert_cmpint(shows, ==, 1);
    /* With the dedicated editor panel, the window is not empty */
    app->editor_dedicated = TRUE;
    layouts_apply_panels(app, l);
    g_assert_true(ws->editor_dedicated);
    g_assert_false(ws->preview_vis);
    saved_layout_free(l);
    teardown();
}

static void test_apply(void) {
    if (no_display()) return;
    setup();
    EditorTab* a = editor_open_untitled(app, GTK_NOTEBOOK(app->notebook), EDITOR_MODE_NOTEPAD);
    EditorTab* b = editor_open_untitled(app, GTK_NOTEBOOK(app->notebook), EDITOR_MODE_NOTEPAD);
    SavedLayout* l = saved_layout_new("X");
    l->files_vis = TRUE;
    l->term_vis = TRUE;
    l->editor_dedicated = TRUE;
    g_free(l->editor_splits);
    l->editor_splits = g_strdup("H:0.300([0],[0])");
    g_free(l->terminals);
    l->terminals = g_strdup("H:0.500(T,T)");
    g_free(l->tool_tabs);
    l->tool_tabs = g_strdup("problems=e1");
    l->tagbars = TRUE;
    l->preview_tagbar = TRUE;
    l->editor_tagbar = TRUE; /* shown: the preference becomes TRUE */
    layouts_apply(app, l);
    spin(30);
    g_assert_cmpint(switches, ==, 1);
    g_assert_cmpint(changed, >=, 1); /* (editor_set_dedicated() emits it too) */
    g_assert_true(app->editor_dedicated);
    g_assert_true(app->workspaces[1].editor_dedicated && app->workspaces[1].term_vis);
    g_assert_false(app->workspaces[0].term_vis);
    GtkWidget* top = gtk_widget_get_first_child(app->editor_box);
    g_assert_true(GTK_IS_PANED(top));
    GtkWidget* right = gtk_paned_get_end_child(GTK_PANED(top));
    g_assert_nonnull(app->problems_page);
    g_assert_true(gtk_widget_get_ancestor(app->problems_page, GTK_TYPE_NOTEBOOK) == right);
    g_assert_true(gtk_widget_get_ancestor(a->container, GTK_TYPE_NOTEBOOK) != GTK_WIDGET(app->notebook));
    g_assert_true(gtk_widget_get_ancestor(b->container, GTK_TYPE_NOTEBOOK) != GTK_WIDGET(app->notebook));
    g_assert_cmpuint(terminals(), ==, 2);
    gchar* settings = file_text(settings_store_path());
    g_assert_nonnull(strstr(settings, "[Preview]\ntagbar=true"));
    g_assert_nonnull(strstr(settings, "tagbar=true\nminimap"));
    g_free(settings);
    /* A layout without tagbars leaves settings.ini alone */
    gchar* path = settings_store_path();
    g_unlink(path);
    l->tagbars = FALSE;
    layouts_apply(app, l);
    g_assert_false(g_file_test(path, G_FILE_TEST_EXISTS));
    g_free(path);
    g_assert_cmpint(switches, ==, 2);
    saved_layout_free(l);
    teardown();
}

static void test_preview(void) {
    if (no_display()) return;
    setup();
    g_assert_false(layouts_preview_active());
    LayoutsPreview* p = layouts_preview_begin(app);
    g_assert_true(layouts_preview_active());
    SavedLayout* l = saved_layout_new("P");
    l->term_vis = TRUE;
    l->files_vis = FALSE;
    g_free(l->terminals);
    l->terminals = g_strdup("T3");
    g_free(l->tool_tabs);
    l->tool_tabs = g_strdup("build=p;problems=p");
    layouts_preview_show(p, l);
    g_assert_cmpint(shows, ==, 1);
    g_assert_cmpuint(terminals(), ==, 3);
    g_assert_nonnull(app->build_page);
    g_assert_nonnull(app->problems_page);
    g_assert_true(app->workspaces[1].term_vis);
    g_assert_false(app->workspaces[1].files_vis);
    /* The start again: the tool tabs it opened close */
    layouts_preview_show(p, NULL);
    g_assert_null(app->build_page);
    g_assert_null(app->problems_page);
    g_assert_false(app->workspaces[1].term_vis);
    g_assert_true(app->workspaces[1].files_vis);
    g_assert_false(layouts_preview_end(p, NULL));
    g_assert_false(layouts_preview_active());
    g_assert_cmpint(switches, ==, 0);
    g_assert_cmpint(changed, ==, 1); /* the capture of the start */
    /* Ended with a layout: applied */
    p = layouts_preview_begin(app);
    layouts_preview_show(p, l);
    g_assert_true(layouts_preview_end(p, l));
    g_assert_false(layouts_preview_active());
    g_assert_cmpint(switches, ==, 1);
    g_assert_cmpint(changed, ==, 3);
    g_assert_cmpuint(terminals(), ==, 3);
    g_assert_nonnull(app->build_page);
    saved_layout_free(l);
    teardown();
}

static void test_rows(void) {
    if (no_display()) return;
    SavedLayout* def = layout_store_builtin_default();
    gchar* t = layouts_default_title(def);
    g_assert_cmpstr(t, ==, "Default — new workspaces (built-in)");
    g_free(t);
    def->term_vis = TRUE;
    t = layouts_default_title(def);
    g_assert_cmpstr(t, ==, "Default — new workspaces");
    g_free(t);
    t = layouts_preset_title(def);
    g_assert_cmpstr(t, ==, "Default (built-in)");
    g_free(t);
    GtkWidget* list = gtk_list_box_new();
    for (gint i = 0; i < 3; i++) {
        GtkWidget* row = layouts_row_new("Name", def);
        g_assert_true(gtk_widget_has_css_class(row, "layout-row"));
        GtkWidget* name = gtk_widget_get_first_child(row);
        GtkWidget* summary = gtk_widget_get_next_sibling(name);
        g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(name)), ==, "Name");
        g_assert_true(gtk_widget_has_css_class(name, "layout-name"));
        gchar* s = saved_layout_summary(def);
        g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(summary)), ==, s);
        g_free(s);
        g_assert_true(gtk_widget_has_css_class(summary, "dim-label"));
        g_assert_true(gtk_widget_has_css_class(summary, "layout-summary"));
        gtk_list_box_append(GTK_LIST_BOX(list), row);
    }
    GtkWidget* w = display_test_window(list);
    layouts_list_separate_at(GTK_LIST_BOX(list), 2);
    spin(30);
    g_assert_null(gtk_list_box_row_get_header(gtk_list_box_get_row_at_index(GTK_LIST_BOX(list), 0)));
    g_assert_null(gtk_list_box_row_get_header(gtk_list_box_get_row_at_index(GTK_LIST_BOX(list), 1)));
    g_assert_true(GTK_IS_SEPARATOR(gtk_list_box_row_get_header(gtk_list_box_get_row_at_index(GTK_LIST_BOX(list), 2))));
    /* The first row never gets one, -1 removes them */
    layouts_list_separate_at(GTK_LIST_BOX(list), 0);
    spin(30);
    for (gint i = 0; i < 3; i++) {
        g_assert_null(gtk_list_box_row_get_header(gtk_list_box_get_row_at_index(GTK_LIST_BOX(list), i)));
    }
    layouts_list_separate_at(GTK_LIST_BOX(list), 1);
    spin(30);
    g_assert_nonnull(gtk_list_box_row_get_header(gtk_list_box_get_row_at_index(GTK_LIST_BOX(list), 1)));
    layouts_list_separate_at(GTK_LIST_BOX(list), -1);
    gtk_list_box_invalidate_headers(GTK_LIST_BOX(list));
    spin(30);
    gtk_window_destroy(GTK_WINDOW(w));
    saved_layout_free(def);
}

/* ---- the dialog ----------------------------------------------------------- */

typedef struct {
    gint row;          /* row to select in the list, -1: keep */
    gint response;     /* response given */
    const gchar* text; /* typed in the entry first (NULL: none) */
} Answer;

static const Answer* script;
static gint script_len, script_at;
static GString* titles;

static GtkWidget* find_dialog(void) {
    GtkWidget* stack[512];
    gint n = 0;
    stack[n++] = gtk_window_get_child(GTK_WINDOW(win));
    GtkWidget* found = NULL;
    while (n > 0) {
        GtkWidget* w = stack[--n];
        if (w == NULL) continue;
        if (APP_IS_DIALOG(w) && gtk_widget_get_visible(w)) found = w;
        for (GtkWidget* c = gtk_widget_get_last_child(w); c != NULL && n < 512; c = gtk_widget_get_prev_sibling(c)) {
            stack[n++] = c;
        }
    }
    return found;
}

static GtkWidget* find_type(GtkWidget* w, GType type) {
    if (g_type_is_a(G_OBJECT_TYPE(w), type)) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = find_type(c, type);
        if (f != NULL) return f;
    }
    return NULL;
}

static gboolean drive(gpointer data) {
    (void)data;
    GtkWidget* dialog = find_dialog();
    if (dialog == NULL) return G_SOURCE_CONTINUE;
    GtkWidget* title = find_type(dialog, GTK_TYPE_LABEL);
    g_string_append_printf(titles, "%s|", gtk_label_get_text(GTK_LABEL(title)));
    const Answer* a = script_at < script_len ? &script[script_at] : NULL;
    script_at++;
    if (a == NULL) {
        app_dialog_dismiss_top(GTK_WINDOW(win));
        return G_SOURCE_CONTINUE;
    }
    GtkWidget* list = find_type(dialog, GTK_TYPE_LIST_BOX);
    if (list != NULL && a->row >= 0) {
        gtk_list_box_select_row(GTK_LIST_BOX(list), gtk_list_box_get_row_at_index(GTK_LIST_BOX(list), a->row));
    }
    GtkWidget* entry = find_type(dialog, GTK_TYPE_ENTRY);
    if (entry != NULL && a->text != NULL) gtk_editable_set_text(GTK_EDITABLE(entry), a->text);
    app_dialog_response(APP_DIALOG(dialog), a->response);
    return G_SOURCE_CONTINUE;
}

static void run_dialog(const Answer* answers, gint n) {
    script = answers;
    script_len = n;
    script_at = 0;
    g_string_truncate(titles, 0);
    guint id = g_timeout_add(20, drive, NULL);
    layouts_show_dialog(app);
    g_source_remove(id);
}

enum { SAVE = 1, DELETE = 2 };

static void test_dialog(void) {
    if (no_display()) return;
    setup();
    titles = g_string_new(NULL);
    gchar* path = layout_store_default_path();
    app->workspaces[1].term_vis = TRUE; /* not the built-in default */
    /* Save Current… on the default's row: "Default" suggested, replaced
     * after the confirmation (Cancel first, then Replace) */
    const Answer save_default[] = {
        {0, SAVE, NULL}, {-1, APP_RESPONSE_OK, NULL}, {-1, APP_RESPONSE_CANCEL, NULL},
        {-1, APP_RESPONSE_OK, "default"}, {-1, APP_RESPONSE_OK, NULL}, {-1, APP_RESPONSE_CLOSE, NULL}};
    run_dialog(save_default, G_N_ELEMENTS(save_default));
    g_assert_cmpstr(titles->str, ==,
                    "Workspace Layouts|Save Layout|Replace Default Layout|Save Layout|Replace Default Layout|"
                    "Workspace Layouts|");
    gchar* text = file_text(g_strdup(path));
    g_assert_nonnull(strstr(text, "[Default]\n"));
    g_free(text);
    /* A new name (blank names asked again), then the same name: replaced */
    const Answer save_mine[] = {{1, SAVE, NULL}, {-1, APP_RESPONSE_OK, "  "}, {-1, APP_RESPONSE_OK, " Mine "},
                                {-1, SAVE, NULL}, {-1, APP_RESPONSE_OK, "Mine"}, {-1, APP_RESPONSE_OK, NULL},
                                {-1, APP_RESPONSE_CLOSE, NULL}};
    run_dialog(save_mine, G_N_ELEMENTS(save_mine));
    g_assert_cmpstr(titles->str, ==,
                    "Workspace Layouts|Save Layout|Save Layout|Workspace Layouts|Save Layout|Replace Layout|"
                    "Workspace Layouts|");
    text = file_text(g_strdup(path));
    g_assert_nonnull(strstr(text, "Name=Mine\n"));
    g_free(text);
    /* A preset's name: confirmed as the built-in replaced */
    const Answer save_code[] = {{-1, SAVE, NULL}, {-1, APP_RESPONSE_OK, "Code"}, {-1, APP_RESPONSE_OK, NULL},
                                {-1, APP_RESPONSE_CLOSE, NULL}};
    run_dialog(save_code, G_N_ELEMENTS(save_code));
    g_assert_cmpstr(titles->str, ==, "Workspace Layouts|Save Layout|Replace Layout|Workspace Layouts|");
    text = file_text(g_strdup(path));
    g_assert_nonnull(strstr(text, "Name=Code\n"));
    g_free(text);
    /* Delete Mine (row 1) after its confirmation; Reset the default */
    const Answer del[] = {{1, DELETE, NULL}, {-1, APP_RESPONSE_OK, NULL}, {0, DELETE, NULL},
                          {-1, APP_RESPONSE_OK, NULL}, {-1, APP_RESPONSE_CLOSE, NULL}};
    run_dialog(del, G_N_ELEMENTS(del));
    g_assert_cmpstr(titles->str, ==,
                    "Workspace Layouts|Delete Layout|Workspace Layouts|Reset Default Layout|Workspace Layouts|");
    text = file_text(g_strdup(path));
    g_assert_null(strstr(text, "Name=Mine\n"));
    g_assert_null(strstr(text, "[Default]"));
    g_assert_nonnull(strstr(text, "Name=Code\n"));
    g_free(text);
    /* Apply a preset (the last row: Focus, preview only) */
    g_assert_cmpint(switches, ==, 0);
    const Answer apply[] = {{3, APP_RESPONSE_OK, NULL}};
    run_dialog(apply, G_N_ELEMENTS(apply));
    g_assert_cmpint(switches, ==, 1);
    g_assert_false(app->workspaces[1].files_vis);
    g_assert_true(app->workspaces[1].preview_vis);
    /* Dismissed, NULL, out of range: nothing */
    run_dialog(NULL, 0);
    layouts_show_dialog(NULL);
    app->current_ws = 2;
    layouts_show_dialog(app);
    app->current_ws = 1;
    g_assert_cmpint(switches, ==, 1);
    g_free(path);
    g_string_free(titles, TRUE);
    teardown();
}

#endif

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
#ifdef HAVE_VTE
    dir = g_dir_make_tmp("test-layouts-XXXXXX", NULL);
    g_setenv("XDG_CONFIG_HOME", dir, TRUE);
    gchar* shell = g_build_filename(dir, "shell", NULL);
    g_file_set_contents(shell, "#!/bin/sh\nexec sleep 600\n", -1, NULL);
    g_chmod(shell, 0755);
    g_setenv("SHELL", shell, TRUE);
    g_free(shell);
#endif
    g_test_init(&argc, &argv, NULL);
#ifdef HAVE_VTE
    g_test_add_func("/layouts/capture_panels", test_capture_panels);
    g_test_add_func("/layouts/apply", test_apply);
    g_test_add_func("/layouts/preview", test_preview);
    g_test_add_func("/layouts/rows", test_rows);
    g_test_add_func("/layouts/dialog", test_dialog);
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
