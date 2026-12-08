/* Unit tests of debug_config_view (rust/lookin/src/debug/debug_config_view.rs):
 * the folded section without a tab or a debugger, a compiled project's
 * fields and a Python one's, a change kept at once (a module makes the
 * script field insensitive, an open quote is an error) and written to
 * debug.ini after a moment, a save that fails told in the window's notice,
 * the checks, the store set to NULL writing the changes. Needs a display:
 * skipped without one. */
#include "debug/debug_config_view.h"
#include "debug/debug_config.h"
#include "core/app_events.h"
#include "display_test.h"

#include <glib/gstdio.h>
#include <string.h>

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

static gchar* dir;

static gchar* put(const gchar* rel, const gchar* text) {
    gchar* path = g_build_filename(dir, rel, NULL);
    gchar* d = g_path_get_dirname(path);
    g_mkdir_with_parents(d, 0755);
    g_file_set_contents(path, text, -1, NULL);
    g_free(d);
    return path;
}

static GtkWidget* entry(GtkWidget* view, gint n) {
    GtkWidget* grid = gtk_widget_get_last_child(gtk_expander_get_child(GTK_EXPANDER(view)));
    GtkWidget* e = gtk_grid_get_child_at(GTK_GRID(grid), 1, n);
    g_assert_true(GTK_IS_ENTRY(e));
    return e;
}

static GtkWidget* label(GtkWidget* view, gint n) {
    GtkWidget* grid = gtk_widget_get_last_child(gtk_expander_get_child(GTK_EXPANDER(view)));
    return gtk_grid_get_child_at(GTK_GRID(grid), 0, n);
}

static GtkWidget* check(GtkWidget* view, gint n) {
    GtkWidget* grid = gtk_widget_get_last_child(gtk_expander_get_child(GTK_EXPANDER(view)));
    GtkWidget* c = gtk_widget_get_first_child(gtk_grid_get_child_at(GTK_GRID(grid), 1, 6));
    for (gint i = 0; i < n; i++) c = gtk_widget_get_next_sibling(c);
    return c;
}

static GtkWidget* empty_label(GtkWidget* view) {
    return gtk_widget_get_first_child(gtk_expander_get_child(GTK_EXPANDER(view)));
}

/* In a window large enough for the section unfolded (it grows) */
static GtkWidget* show(GtkWidget* view) {
    GtkWidget* scroll = gtk_scrolled_window_new();
    gtk_scrolled_window_set_child(GTK_SCROLLED_WINDOW(scroll), view);
    GtkWidget* win = display_test_window(scroll);
    gtk_window_set_default_size(GTK_WINDOW(win), 700, 800);
    return win;
}

static const gchar* title(GtkWidget* view) {
    return gtk_label_get_text(GTK_LABEL(gtk_expander_get_label_widget(GTK_EXPANDER(view))));
}

static gboolean wait_file(const gchar* file, const gchar* needle) {
    gint64 end = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    while (g_get_monotonic_time() < end) {
        gchar* text = NULL;
        gboolean found = g_file_get_contents(file, &text, NULL, NULL) && strstr(text, needle) != NULL;
        g_free(text);
        if (found) return TRUE;
        spin(50);
    }
    return FALSE;
}

static void test_empty(void) {
    if (no_display()) return;
    AppData* app = g_new0(AppData, 1);
    GtkWidget* view = debug_config_view_new(app);
    g_object_ref_sink(view);
    g_assert_true(gtk_widget_has_css_class(view, "debug-config"));
    g_assert_false(gtk_expander_get_expanded(GTK_EXPANDER(view)));
    g_assert_cmpstr(title(view), ==, "Configuration");
    debug_config_view_refresh(view);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(empty_label(view))), ==,
                    "Open a file of the program to debug: its project's configuration shows here.");
    g_assert_true(gtk_widget_get_visible(empty_label(view)));
    /* A file without a debugger */
    EditorTab tab = {0};
    tab.path = put("t/readme.txt", "");
    app->editors = g_list_append(NULL, &tab);
    debug_config_view_refresh(view);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(empty_label(view))), ==, "No debugger for this kind of file");
    debug_config_view_refresh(NULL);
    g_object_unref(view);
    g_list_free(app->editors);
    g_free(tab.path);
    g_free(app);
}

static void test_compiled(void) {
    if (no_display()) return;
    gchar* ini = g_build_filename(dir, "c.ini", NULL);
    DebugConfigStore* store = debug_config_store_new(ini);
    debug_config_view_set_store(store);
    g_free(put("c/.git/HEAD", "ref: refs/heads/main\n"));
    EditorTab tab = {0};
    tab.path = put("c/src/main.c", "int main(void) { return 0; }\n");
    AppData* app = g_new0(AppData, 1);
    app->editors = g_list_append(NULL, &tab);
    GtkWidget* view = debug_config_view_new(app);
    GtkWidget* win = show(view);
    gtk_expander_set_expanded(GTK_EXPANDER(view), TRUE);
    spin(50);
    gchar* root = g_build_filename(dir, "c", NULL);
    g_assert_cmpstr(title(view), ==, "Configuration  c");
    g_assert_cmpstr(gtk_widget_get_tooltip_text(gtk_expander_get_label_widget(GTK_EXPANDER(view))), ==, root);
    g_assert_false(gtk_widget_get_visible(empty_label(view)));
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(label(view, 0))), ==, "Program");
    g_assert_cmpstr(gtk_entry_get_placeholder_text(GTK_ENTRY(entry(view, 0))), ==, "Asked at the first F5");
    g_assert_false(gtk_widget_get_visible(entry(view, 1))); /* Module: Python only */
    g_assert_false(gtk_widget_get_visible(entry(view, 5)));
    g_assert_true(gtk_widget_get_visible(check(view, 1)));  /* Build First */
    g_assert_false(gtk_widget_get_visible(check(view, 2))); /* Just My Code */
    g_assert_true(gtk_check_button_get_active(GTK_CHECK_BUTTON(check(view, 1))));
    /* Changes kept at once */
    gtk_editable_set_text(GTK_EDITABLE(entry(view, 2)), "a 'b");
    g_assert_true(gtk_widget_has_css_class(entry(view, 2), "error"));
    gtk_editable_set_text(GTK_EDITABLE(entry(view, 2)), "a 'b c'");
    g_assert_false(gtk_widget_has_css_class(entry(view, 2), "error"));
    gtk_editable_set_text(GTK_EDITABLE(entry(view, 4)), "A");
    g_assert_true(gtk_widget_has_css_class(entry(view, 4), "error"));
    gtk_check_button_set_active(GTK_CHECK_BUTTON(check(view, 0)), TRUE);
    gtk_check_button_set_active(GTK_CHECK_BUTTON(check(view, 1)), FALSE);
    DebugConfig* c = debug_config_store_get(store, root);
    g_assert_cmpstr(c->args, ==, "a 'b c'");
    g_assert_cmpstr(c->env, ==, "A");
    g_assert_true(c->stop_on_entry);
    g_assert_false(c->build_first);
    /* Written shortly after */
    g_assert_true(wait_file(ini, "args=a 'b c'"));
    g_assert_true(wait_file(ini, "build-first=false"));
    /* Shown again from the configuration */
    g_free(c->program);
    c->program = g_strdup("build/demo");
    debug_config_view_refresh(view);
    g_assert_cmpstr(gtk_editable_get_text(GTK_EDITABLE(entry(view, 0))), ==, "build/demo");
    /* A change, then the store gone: written first */
    gtk_editable_set_text(GTK_EDITABLE(entry(view, 3)), "out");
    debug_config_view_set_store(NULL);
    gchar* text = NULL;
    g_assert_true(g_file_get_contents(ini, &text, NULL, NULL));
    g_assert_nonnull(strstr(text, "cwd=out"));
    g_free(text);
    gtk_window_destroy(GTK_WINDOW(win));
    spin(20);
    debug_config_store_free(store);
    g_list_free(app->editors);
    g_free(tab.path);
    g_free(root);
    g_free(ini);
    g_free(app);
}

static void test_python(void) {
    if (no_display()) return;
    gchar* ini = g_build_filename(dir, "py", "file", "debug.ini", NULL); /* under a file: not saved */
    g_free(put("py/file", ""));
    g_free(put("py/.git/HEAD", "ref: refs/heads/main\n"));
    g_free(put("py/b.py", ""));
    g_free(put("py/.hidden.py", ""));
    g_free(put("py/a.py", ""));
    DebugConfigStore* store = debug_config_store_new(ini);
    debug_config_view_set_store(store);
    EditorTab tab = {0};
    tab.path = put("py/tool.py", "print(1)\n");
    AppData* app = g_new0(AppData, 1);
    app->editors = g_list_append(NULL, &tab);
    GtkWidget* view = debug_config_view_new(app);
    gtk_expander_set_expanded(GTK_EXPANDER(view), TRUE);
    GtkWidget* win = show(view);
    spin(50);
    g_assert_cmpstr(gtk_label_get_text(GTK_LABEL(label(view, 0))), ==, "Script");
    g_assert_cmpstr(gtk_entry_get_placeholder_text(GTK_ENTRY(entry(view, 0))), ==, "The file of the tab (tool.py)");
    g_assert_true(g_str_has_prefix(gtk_entry_get_placeholder_text(GTK_ENTRY(entry(view, 5))), "Automatic ("));
    g_assert_true(gtk_widget_get_visible(entry(view, 1)));
    g_assert_true(gtk_widget_get_visible(entry(view, 5)));
    g_assert_false(gtk_widget_get_visible(check(view, 1)));
    g_assert_true(gtk_widget_get_visible(check(view, 2)));
    g_assert_true(gtk_widget_get_sensitive(entry(view, 0)));
    /* A module runs in place of the script */
    gtk_editable_set_text(GTK_EDITABLE(entry(view, 1)), "pkg.main");
    g_assert_false(gtk_widget_get_sensitive(entry(view, 0)));
    gtk_editable_set_text(GTK_EDITABLE(entry(view, 1)), "");
    g_assert_true(gtk_widget_get_sensitive(entry(view, 0)));
    /* The scripts of the folder suggested, sorted, the hidden one left out */
    GtkWidget* e = entry(view, 0);
    gtk_widget_grab_focus(e);
    gtk_editable_set_text(GTK_EDITABLE(e), "x");
    gtk_editable_set_text(GTK_EDITABLE(e), "");
    spin(100);
    GtkWidget* pop = NULL;
    for (GtkWidget* ch = gtk_widget_get_first_child(e); ch != NULL; ch = gtk_widget_get_next_sibling(ch)) {
        if (GTK_IS_POPOVER(ch)) pop = ch;
    }
    g_assert_nonnull(pop);
    g_assert_true(gtk_widget_get_visible(pop));
    {
        GtkWidget* scroll = gtk_popover_get_child(GTK_POPOVER(pop));
        GtkWidget* list = gtk_scrolled_window_get_child(GTK_SCROLLED_WINDOW(scroll));
        GListModel* m = G_LIST_MODEL(gtk_list_view_get_model(GTK_LIST_VIEW(list)));
        GString* got = g_string_new(NULL);
        for (guint i = 0; i < g_list_model_get_n_items(m); i++) {
            GtkStringObject* o = g_list_model_get_item(m, i);
            g_string_append_printf(got, "%s;", gtk_string_object_get_string(o));
            g_object_unref(o);
        }
        g_assert_cmpstr(got->str, ==, "a.py;b.py;tool.py;");
        g_string_free(got, TRUE);
        gtk_popover_popdown(GTK_POPOVER(pop));
        spin(20);
    }
    /* The save fails: told */
    gtk_check_button_set_active(GTK_CHECK_BUTTON(check(view, 2)), FALSE);
    gint64 end = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    while (app_notice_get(app, NULL, NULL) == NULL && g_get_monotonic_time() < end) spin(50);
    g_assert_true(g_str_has_prefix(app_notice_get(app, NULL, NULL), "The debug configuration was not saved: "));
    /* No tab: the empty section */
    g_list_free(app->editors);
    app->editors = NULL;
    debug_config_view_refresh(view);
    g_assert_true(gtk_widget_get_visible(empty_label(view)));
    g_assert_cmpstr(title(view), ==, "Configuration");
    gtk_window_destroy(GTK_WINDOW(win));
    spin(20);
    debug_config_view_set_store(NULL);
    debug_config_store_free(store);
    g_free(tab.path);
    g_free(ini);
    /* app kept: its notice */
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    dir = g_dir_make_tmp("test-debug-config-view-XXXXXX", NULL);
    g_test_add_func("/debug_config_view/empty", test_empty);
    g_test_add_func("/debug_config_view/compiled", test_compiled);
    g_test_add_func("/debug_config_view/python", test_python);
    int rc = g_test_run();
    gchar* cmd = g_strdup_printf("rm -rf '%s'", dir);
    if (system(cmd) != 0) g_printerr("%s not removed\n", dir);
    g_free(cmd);
    return rc;
}
