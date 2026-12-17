/* Unit tests of task_picker (rust/lookin/src/tasks/task_picker.rs): the
 * dialog (title, field, rows, note), the task chosen selected first, the
 * filter (label and command, case ignored), the keys of the field (arrows,
 * pages, their ends, Escape), Enter and a row activated running the task
 * (a copy, with the project), Cancel; not shown without a window nor over
 * another dialog. Needs a display: skipped without one. */
#include "tasks/task_picker.h"
#include "widgets/dialog.h"
#include "display_test.h"
#include "theme/palette.h"

#include <string.h>

static GString* calls;

static void on_run(AppData* app, const TaskDef* def, const gchar* project) {
    g_string_append_printf(calls, "[run %d %s %s %s]", app != NULL, def->label, def->dir, project);
}

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

static GtkWidget* find(GtkWidget* w, GType type) {
    if (G_TYPE_CHECK_INSTANCE_TYPE(w, type)) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* found = find(c, type);
        if (found != NULL) return found;
    }
    return NULL;
}

static gboolean has_label(GtkWidget* w, const gchar* text) {
    if (GTK_IS_LABEL(w) && strcmp(gtk_label_get_label(GTK_LABEL(w)), text) == 0) return TRUE;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        if (has_label(c, text)) return TRUE;
    }
    return FALSE;
}

static gboolean key(GtkWidget* w, guint keyval) {
    GListModel* list = gtk_widget_observe_controllers(w);
    gboolean handled = FALSE;
    for (guint i = 0; i < g_list_model_get_n_items(list) && !handled; i++) {
        GtkEventController* c = g_list_model_get_item(list, i);
        if (GTK_IS_EVENT_CONTROLLER_KEY(c)) g_signal_emit_by_name(c, "key-pressed", keyval, 0, 0, &handled);
        g_object_unref(c);
    }
    g_object_unref(list);
    return handled;
}

static TaskDef* task(const gchar* label, const gchar* detail, const gchar* dir) {
    const gchar* argv[] = {"make", label, NULL};
    TaskDef* def = task_def_new(label, argv, dir);
    def->detail = g_strdup(detail);
    return def;
}

typedef struct {
    AppData app;
    GtkWidget* win;
    GPtrArray* tasks;
} World;

static void world_new(World* w) {
    memset(w, 0, sizeof *w);
    calls = g_string_new(NULL);
    w->win = gtk_window_new();
    gtk_window_set_child(GTK_WINDOW(w->win), app_dialog_window_overlay_new(gtk_label_new("x")));
    gtk_window_present(GTK_WINDOW(w->win));
    w->app.window = GTK_WINDOW(w->win);
    w->tasks = g_ptr_array_new_with_free_func((GDestroyNotify)task_def_free);
    g_ptr_array_add(w->tasks, task("make", NULL, "/p/proj"));
    g_ptr_array_add(w->tasks, task("make test", NULL, "/p/proj/sub"));
    g_ptr_array_add(w->tasks, task("Fast <b>", "./run --fast", "/p/proj"));
    for (gint i = 0; i < 20; i++) {
        gchar* l = g_strdup_printf("target%02d", i);
        g_ptr_array_add(w->tasks, task(l, NULL, "/p/proj"));
        g_free(l);
    }
    spin(50);
}

static void world_free(World* w) {
    gtk_window_destroy(GTK_WINDOW(w->win));
    spin(30);
    g_ptr_array_unref(w->tasks);
    g_string_free(calls, TRUE);
}

static GtkSingleSelection* selection_of(GtkWidget* win) {
    return GTK_SINGLE_SELECTION(gtk_list_view_get_model(GTK_LIST_VIEW(find(win, GTK_TYPE_LIST_VIEW))));
}

static void test_show(void) {
    if (no_display()) return;
    World w;
    world_new(&w);
    TaskDef* chosen = task("Fast <b>", "./run --fast", "/p/proj");
    task_picker_show(&w.app, "/p/proj", w.tasks, chosen, on_run);
    spin(50);
    g_assert_true(app_dialog_is_open(GTK_WINDOW(w.win)));
    GtkWidget* d = find(w.win, APP_TYPE_DIALOG);
    g_assert_true(has_label(d, "Run a Task of proj"));
    g_assert_true(has_label(d, "In /p/proj"));
    g_assert_true(has_label(d, "_Run"));
    g_assert_true(has_label(d, "_Cancel"));
    GtkWidget* entry = find(d, GTK_TYPE_SEARCH_ENTRY);
    g_assert_cmpstr(gtk_search_entry_get_placeholder_text(GTK_SEARCH_ENTRY(entry)), ==, "Filter the tasks");
    GtkSingleSelection* sel = selection_of(d);
    g_assert_cmpuint(g_list_model_get_n_items(G_LIST_MODEL(sel)), ==, 23);
    g_assert_cmpuint(gtk_single_selection_get_selected(sel), ==, 2); /* the one chosen */
    /* The rows: label in bold, the command, else the folder when not the project's */
    spin(100);
    const gchar* rows[][2] = {{"make", ""}, {"make test", "/p/proj/sub"}, {"Fast &lt;b&gt;", "./run --fast"}};
    for (guint i = 0; i < G_N_ELEMENTS(rows); i++) {
        gchar* want = g_strdup_printf("<b>%s</b>  <span foreground=\"%s\">%s</span>", rows[i][0],
                                      palette_color(PAL_FG_SUBTLE), rows[i][1]);
        g_assert_true(has_label(d, want));
        g_free(want);
    }
    /* A second picker over it: not shown */
    task_picker_show(&w.app, "/p/proj", w.tasks, NULL, on_run);
    /* Keys */
    g_assert_true(key(entry, GDK_KEY_Down));
    g_assert_cmpuint(gtk_single_selection_get_selected(sel), ==, 3);
    g_assert_true(key(entry, GDK_KEY_KP_Up));
    g_assert_true(key(entry, GDK_KEY_Up));
    g_assert_cmpuint(gtk_single_selection_get_selected(sel), ==, 1);
    g_assert_true(key(entry, GDK_KEY_Page_Up));
    g_assert_cmpuint(gtk_single_selection_get_selected(sel), ==, 0);
    g_assert_true(key(entry, GDK_KEY_Page_Down));
    g_assert_true(key(entry, GDK_KEY_KP_Page_Down));
    g_assert_cmpuint(gtk_single_selection_get_selected(sel), ==, 20);
    g_assert_true(key(entry, GDK_KEY_KP_Page_Down));
    g_assert_cmpuint(gtk_single_selection_get_selected(sel), ==, 22);
    g_assert_true(key(entry, GDK_KEY_KP_Down));
    g_assert_cmpuint(gtk_single_selection_get_selected(sel), ==, 22);
    g_assert_false(key(entry, GDK_KEY_a));
    /* The filter: label or command, case ignored */
    gtk_editable_set_text(GTK_EDITABLE(entry), "TEST");
    g_signal_emit_by_name(entry, "search-changed");
    g_assert_cmpuint(g_list_model_get_n_items(G_LIST_MODEL(sel)), ==, 1);
    gtk_editable_set_text(GTK_EDITABLE(entry), "--FAST");
    g_signal_emit_by_name(entry, "search-changed");
    g_assert_cmpuint(g_list_model_get_n_items(G_LIST_MODEL(sel)), ==, 1);
    g_assert_cmpuint(gtk_single_selection_get_selected(sel), ==, 0);
    /* A new filter selects its first row (not the one selected before) */
    gtk_editable_set_text(GTK_EDITABLE(entry), "a");
    g_signal_emit_by_name(entry, "search-changed");
    g_assert_cmpuint(g_list_model_get_n_items(G_LIST_MODEL(sel)), ==, 23);
    g_assert_cmpuint(gtk_single_selection_get_selected(sel), ==, 0);
    gtk_editable_set_text(GTK_EDITABLE(entry), "zz");
    g_signal_emit_by_name(entry, "search-changed");
    g_assert_cmpuint(g_list_model_get_n_items(G_LIST_MODEL(sel)), ==, 0);
    g_assert_true(key(entry, GDK_KEY_Down)); /* nothing to move */
    g_signal_emit_by_name(entry, "activate"); /* nothing to run */
    g_assert_true(app_dialog_is_open(GTK_WINDOW(w.win)));
    gtk_editable_set_text(GTK_EDITABLE(entry), "make");
    g_signal_emit_by_name(entry, "search-changed");
    g_assert_cmpuint(g_list_model_get_n_items(G_LIST_MODEL(sel)), ==, 2);
    key(entry, GDK_KEY_Down);
    g_assert_cmpstr(calls->str, ==, "");
    g_signal_emit_by_name(entry, "activate");
    g_assert_cmpstr(calls->str, ==, "[run 1 make test /p/proj/sub /p/proj]");
    spin(50);
    g_assert_false(app_dialog_is_open(GTK_WINDOW(w.win)));
    task_def_free(chosen);

    /* A row activated; nothing chosen: the first selected */
    g_string_truncate(calls, 0);
    task_picker_show(&w.app, "/p/proj", w.tasks, NULL, on_run);
    d = find(w.win, APP_TYPE_DIALOG);
    g_assert_cmpuint(gtk_single_selection_get_selected(selection_of(d)), ==, 0);
    g_signal_emit_by_name(find(d, GTK_TYPE_LIST_VIEW), "activate", 4);
    g_assert_cmpstr(calls->str, ==, "[run 1 target01 /p/proj /p/proj]");
    spin(50);

    /* The Run button; Escape; Cancel */
    g_string_truncate(calls, 0);
    task_picker_show(&w.app, "/p/other/proj", w.tasks, NULL, on_run);
    d = find(w.win, APP_TYPE_DIALOG);
    g_assert_true(has_label(d, "In /p/other/proj"));
    g_signal_emit_by_name(app_dialog_get_widget_for_response(APP_DIALOG(d), 1), "clicked");
    g_assert_cmpstr(calls->str, ==, "[run 1 make /p/proj /p/other/proj]");
    spin(50);
    task_picker_show(&w.app, "/p/proj", w.tasks, NULL, on_run);
    d = find(w.win, APP_TYPE_DIALOG);
    g_assert_true(key(find(d, GTK_TYPE_SEARCH_ENTRY), GDK_KEY_Escape));
    spin(50);
    g_assert_false(app_dialog_is_open(GTK_WINDOW(w.win)));
    task_picker_show(&w.app, "/p/proj", w.tasks, NULL, on_run);
    d = find(w.win, APP_TYPE_DIALOG);
    g_signal_emit_by_name(app_dialog_get_widget_for_response(APP_DIALOG(d), APP_RESPONSE_CANCEL), "clicked");
    spin(50);
    g_assert_false(app_dialog_is_open(GTK_WINDOW(w.win)));
    g_assert_cmpstr(calls->str, ==, "[run 1 make /p/proj /p/other/proj]");

    /* No window: nothing */
    w.app.window = NULL;
    task_picker_show(&w.app, "/p/proj", w.tasks, NULL, on_run);
    g_assert_false(app_dialog_is_open(GTK_WINDOW(w.win)));
    world_free(&w);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/task_picker/show", test_show);
    return g_test_run();
}
