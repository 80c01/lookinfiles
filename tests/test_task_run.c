/* Unit tests of task_run (rust/lookin/src/tasks/task_run.rs), on projects
 * written in a temporary folder: no build file (said, the wait told no
 * task), a broken tasks file (said), F7 running the default task (its
 * output and messages on the Build page, the notice, the end told to the
 * one waiting), unsaved files counted, Shift+F7 choosing a task (kept in
 * tasks.ini, run by the next F7), Run Again from the Build page, Ctrl+F7
 * stopping a long task (twice: killed), a wait replaced by another, the
 * state freed while a task runs; calls on NULL. Needs a display: skipped
 * without one. */
#include "tasks/task_run.h"
#include "tasks/task_page.h"
#include "core/app_events.h"
#include "widgets/dialog.h"
#include "display_test.h"

#include <glib/gstdio.h>
#include <string.h>

static gchar* tmp;
static GString* told;

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

static void on_done(AppData* app, TaskRunResult result, gpointer data) {
    g_string_append_printf(told, "[%s %d %s]", (const gchar*)data, app != NULL,
                           result == TASK_RUN_OK ? "ok" : result == TASK_RUN_FAILED ? "failed" : "no task");
}

static void write_text(const gchar* dir, const gchar* rel, const gchar* text) {
    gchar* path = g_build_filename(dir, rel, NULL);
    gchar* parent = g_path_get_dirname(path);
    g_mkdir_with_parents(parent, 0755);
    g_assert_true(g_file_set_contents(path, text, -1, NULL));
    g_free(parent);
    g_free(path);
}

static const gchar* notice_of(AppData* app) {
    return app_notice_get(app, NULL, NULL);
}

static GtkWidget* find(GtkWidget* w, GType type, gint* k) {
    if (G_TYPE_CHECK_INSTANCE_TYPE(w, type) && (*k)-- == 0) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* found = find(c, type, k);
        if (found != NULL) return found;
    }
    return NULL;
}

static GtkWidget* nth(GtkWidget* w, GType type, gint k) {
    return find(w, type, &k);
}

static const gchar* header(AppData* app) {
    return gtk_label_get_label(GTK_LABEL(nth(app->build_page, GTK_TYPE_LABEL, 0)));
}

static gchar* output(AppData* app) {
    GtkTextBuffer* buf = gtk_text_view_get_buffer(GTK_TEXT_VIEW(nth(app->build_page, GTK_TYPE_TEXT_VIEW, 0)));
    GtkTextIter a, b;
    gtk_text_buffer_get_bounds(buf, &a, &b);
    return gtk_text_buffer_get_text(buf, &a, &b, TRUE);
}

static guint rows(AppData* app) {
    GtkWidget* list = nth(app->build_page, GTK_TYPE_LIST_VIEW, 0);
    return g_list_model_get_n_items(G_LIST_MODEL(gtk_list_view_get_model(GTK_LIST_VIEW(list))));
}

/* Until told has n entries (20 s at most) */
static void wait_told(guint n) {
    gint64 end = g_get_monotonic_time() + 20 * G_USEC_PER_SEC;
    for (;;) {
        guint have = 0;
        for (const gchar* c = told->str; *c != '\0'; c++) have += *c == '[';
        if (have >= n || g_get_monotonic_time() > end) break;
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(2000);
    }
    spin(30);
}

/* Until the notice changes from before (10 s at most) */
static void wait_notice(AppData* app, guint before) {
    gint64 end = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    guint serial = before;
    while (serial == before && g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(2000);
        app_notice_get(app, NULL, &serial);
    }
}

static guint serial_of(AppData* app) {
    guint serial = 0;
    app_notice_get(app, NULL, &serial);
    return serial;
}

typedef struct {
    AppData* app;
    GtkWidget* win;
} World;

static void world_new(World* w, const gchar* base) {
    told = g_string_new(NULL);
    w->app = g_new0(AppData, 1);
    w->win = gtk_window_new();
    w->app->window = GTK_WINDOW(w->win);
    gtk_window_set_default_size(GTK_WINDOW(w->win), 800, 600);
    w->app->notebook = gtk_notebook_new();
    gtk_notebook_append_page(GTK_NOTEBOOK(w->app->notebook), gtk_button_new_with_label("p"), gtk_label_new("t"));
    gtk_window_set_child(GTK_WINDOW(w->win), app_dialog_window_overlay_new(w->app->notebook));
    gtk_window_present(GTK_WINDOW(w->win));
    w->app->base_dir = g_build_filename(tmp, base, NULL);
    g_mkdir_with_parents(w->app->base_dir, 0755);
    spin(50);
}

static void world_free(World* w) {
    task_run_free(w->app);
    gtk_window_destroy(GTK_WINDOW(w->win));
    spin(30);
    g_free(w->app->base_dir);
    g_string_free(told, TRUE);
}

static void test_no_task(void) {
    if (no_display()) return;
    World w;
    world_new(&w, "empty");
    AppData* app = w.app;
    guint before = serial_of(app);
    task_run_build_then(app, on_done, "a");
    wait_told(1);
    g_assert_cmpstr(told->str, ==, "[a 1 no task]");
    gchar* want = g_strdup_printf("No build file in %s or above (Makefile, Cargo.toml, package.json, go.mod…)",
                                  app->base_dir);
    g_assert_cmpuint(serial_of(app), !=, before);
    g_assert_cmpstr(notice_of(app), ==, want);
    g_free(want);
    g_assert_null(app->build_page);
    g_assert_false(task_run_stop(app));
    /* A broken tasks file: said */
    write_text(app->base_dir, ".lookinfiles/tasks.toml", "[[task]]\nname = broken\n");
    before = serial_of(app);
    task_run_again(app);
    wait_notice(app, before);
    g_assert_true(g_str_has_prefix(notice_of(app), "Tasks file left out: "));
    /* Shift+F7 without tasks: no list */
    before = serial_of(app);
    task_run_choose(app);
    wait_notice(app, before);
    g_assert_false(app_dialog_is_open(GTK_WINDOW(w.win)));
    /* A document saved without a main one */
    write_text(app->base_dir, "loose.tex", "just text\n");
    app->latex_saved_path = g_build_filename(app->base_dir, "loose.tex", NULL);
    before = serial_of(app);
    task_run_latex_saved(app);
    g_assert_null(app->latex_saved_path);
    wait_notice(app, before);
    g_assert_cmpstr(notice_of(app), ==, "loose.tex: no main document found (add a “% !TEX root = main.tex” line)");
    task_run_latex_saved(app); /* nothing saved: nothing */
    /* Calls on NULL */
    task_run_again(NULL);
    task_run_choose(NULL);
    task_run_build_then(NULL, on_done, "x");
    task_run_latex_saved(NULL);
    g_assert_false(task_run_stop(NULL));
    task_run_free(NULL);
    world_free(&w);
}

static const gchar TASKS[] = "[[task]]\nname = \"first <b>\"\ncommand = \"echo one; echo 'src/a.c:3:4: error: bad'; "
                             "echo 'src/b.c:1:1: warning: meh'; exit 3\"\n"
                             "[[task]]\nname = \"second\"\ncommand = \"echo two\"\n"
                             "[[task]]\nname = \"long\"\ncommand = \"echo start; sleep 30; echo never\"\n";

static void choose(World* w, const gchar* filter) {
    guint before = serial_of(w->app);
    task_run_choose(w->app);
    gint64 end = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    while (!app_dialog_is_open(GTK_WINDOW(w->win)) && g_get_monotonic_time() < end) g_main_context_iteration(NULL, FALSE);
    g_assert_true(app_dialog_is_open(GTK_WINDOW(w->win)));
    GtkWidget* entry = nth(w->win, GTK_TYPE_SEARCH_ENTRY, 0);
    gtk_editable_set_text(GTK_EDITABLE(entry), filter);
    g_signal_emit_by_name(entry, "search-changed");
    g_signal_emit_by_name(entry, "activate");
    wait_notice(w->app, before);
}

static void test_run(void) {
    if (no_display()) return;
    World w;
    world_new(&w, "proj");
    AppData* app = w.app;
    write_text(app->base_dir, ".lookinfiles/tasks.toml", TASKS);
    gchar* sub = g_build_filename(app->base_dir, "sub", NULL);
    g_mkdir_with_parents(sub, 0755);
    /* F7 from a folder below: the default task, its output and messages */
    g_free(app->base_dir);
    app->base_dir = sub;
    gchar* proj = g_path_get_dirname(sub);
    /* An unsaved file of the project, one of a folder of a longer name, a buffer */
    EditorTab tabs[3] = {{0}};
    const gchar* paths[] = {"src/a.c", NULL, "src/c.c"};
    for (gint i = 0; i < 3; i++) {
        tabs[i].path = i == 1 ? g_strconcat(proj, "-other/x.c", NULL) : g_build_filename(proj, paths[i], NULL);
        tabs[i].name = g_path_get_basename(tabs[i].path);
        tabs[i].buffer = gtk_text_buffer_new(NULL);
        gtk_text_buffer_set_modified(tabs[i].buffer, TRUE);
        tabs[i].is_buffer = i == 2;
        app->editors = g_list_append(app->editors, &tabs[i]);
    }
    guint before = serial_of(app);
    task_run_build_then(app, on_done, "a");
    wait_notice(app, before);
    g_assert_cmpstr(notice_of(app), ==, "Running first <b>… (1 unsaved file)");
    g_assert_nonnull(app->build_page);
    g_assert_true(gtk_notebook_get_current_page(GTK_NOTEBOOK(app->notebook)) ==
                  gtk_notebook_page_num(GTK_NOTEBOOK(app->notebook), app->build_page));
    wait_told(1);
    g_assert_cmpstr(told->str, ==, "[a 1 failed]");
    g_assert_cmpstr(notice_of(app), ==, "first <b>: 1 error (Build tab)");
    gchar* text = output(app);
    g_assert_cmpstr(text, ==, "one\nsrc/a.c:3:4: error: bad\nsrc/b.c:1:1: warning: meh\n");
    g_free(text);
    g_assert_cmpuint(rows(app), ==, 2);
    g_assert_true(strstr(header(app), "1 error, 1 warning, failed (exit status 3) · ") != NULL);
    g_assert_true(strstr(header(app), "<b>first &lt;b&gt;</b>") != NULL);
    g_list_free(app->editors);
    app->editors = NULL;

    /* Shift+F7: the second one, kept */
    g_string_truncate(told, 0);
    choose(&w, "second");
    g_assert_cmpstr(notice_of(app), ==, "Running second…");
    spin(300);
    gchar* ini = g_build_filename(g_get_user_config_dir(), "lookinfiles", "tasks.ini", NULL);
    gchar* saved = NULL;
    g_assert_true(g_file_get_contents(ini, &saved, NULL, NULL));
    g_assert_true(strstr(saved, proj) != NULL);
    g_assert_true(strstr(saved, "second") != NULL);
    g_free(saved);
    /* F7 now runs it */
    task_run_build_then(app, on_done, "b");
    wait_told(1);
    g_assert_cmpstr(told->str, ==, "[b 1 ok]");
    g_assert_cmpstr(notice_of(app), ==, "second done");
    text = output(app);
    g_assert_cmpstr(text, ==, "two\n");
    g_free(text);
    g_assert_true(strstr(header(app), "done · ") != NULL);

    /* The long one: a wait replaced, stopped, stopped again */
    g_string_truncate(told, 0);
    choose(&w, "long");
    g_assert_cmpstr(notice_of(app), ==, "Running long…");
    spin(200);
    g_assert_true(strstr(header(app), "running…") != NULL);
    g_assert_true(task_run_stop(app));
    g_assert_true(task_run_stop(app));
    gint64 end = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    while (strstr(header(app), "stopped") == NULL && g_get_monotonic_time() < end) g_main_context_iteration(NULL, FALSE);
    g_assert_true(strstr(header(app), "stopped · ") != NULL);
    g_assert_cmpstr(notice_of(app), ==, "long stopped");
    spin(100);
    g_assert_false(task_run_stop(app));
    g_assert_cmpstr(told->str, ==, "");

    /* Run Again from the Build page: the task run last */
    task_run_build_then(app, on_done, "c");
    task_run_build_then(app, on_done, "d"); /* c replaced */
    wait_told(1);
    g_assert_cmpstr(told->str, ==, "[c 1 failed]");
    before = serial_of(app);
    wait_notice(app, before);
    g_assert_cmpstr(notice_of(app), ==, "Running long…"); /* the one chosen; d waits for it */
    spin(100);
    gtk_widget_grab_focus(nth(app->build_page, GTK_TYPE_TEXT_VIEW, 0));
    g_assert_true(gtk_widget_is_ancestor(gtk_window_get_focus(app->window), app->build_page));
    before = serial_of(app);
    task_run_again(app);
    g_assert_cmpuint(serial_of(app), !=, before); /* at once: no search */
    g_assert_cmpstr(notice_of(app), ==, "Running long…");
    g_assert_cmpstr(told->str, ==, "[c 1 failed][d 1 failed]"); /* d's run replaced */
    /* The Build page's Run Again: replaces the run (stopped) */
    g_signal_emit_by_name(nth(app->build_page, GTK_TYPE_BUTTON, 0), "clicked");
    g_assert_cmpstr(notice_of(app), ==, "Running long…");
    spin(100);
    /* Freed while it runs */
    task_run_free(app);
    g_assert_null(app->task_run);
    task_run_free(app);
    g_free(ini);
    g_free(proj);
    for (gint i = 0; i < 3; i++) {
        g_free(tabs[i].path);
        g_free(tabs[i].name);
        g_object_unref(tabs[i].buffer);
    }
    world_free(&w);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    tmp = g_dir_make_tmp("test_task_run_XXXXXX", NULL);
    gchar* config = g_build_filename(tmp, "config", NULL);
    g_setenv("XDG_CONFIG_HOME", config, TRUE);
    g_free(config);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/task_run/no_task", test_no_task);
    g_test_add_func("/task_run/run", test_run);
    gint rc = g_test_run();
    gchar* argv_rm[] = {"rm", "-rf", tmp, NULL};
    g_spawn_sync(NULL, argv_rm, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL, NULL, NULL, NULL, NULL);
    g_free(tmp);
    return rc;
}
