/* Unit tests of the entry point (rust/lookin/src/app/main_app.rs,
 * main_window.rs): lookin_main() on command lines that end before GTK
 * (version, help, the option errors and their exit status), then the
 * application run whole in a subprocess of its own, its folders the
 * test's: a folder given (first launch: the Welcome tab, the configuration
 * folder made; the window, its panels and AppData wired; APP_EVENT_QUIT
 * ends it with 0), a file given (the dedicated editor, the explorer and the
 * preview hidden; the window closed ends it), a note given (-n: the Notes
 * view). Needs a display for the runs: skipped without one. */
#include "core/app_events.h"
#include "core/app_types.h"
#include "display_test.h"

#include <glib/gstdio.h>
#include <string.h>
#include <unistd.h>

int lookin_main(int argc, char** argv);

static gchar* root;

static gint run_main(const gchar* first, ...) {
    GPtrArray* argv = g_ptr_array_new_with_free_func(g_free);
    g_ptr_array_add(argv, g_strdup("lookinfiles"));
    va_list ap;
    va_start(ap, first);
    for (const gchar* a = first; a != NULL; a = va_arg(ap, const gchar*)) g_ptr_array_add(argv, g_strdup(a));
    va_end(ap);
    g_ptr_array_add(argv, NULL);
    gint rc = lookin_main((gint)argv->len - 1, (gchar**)argv->pdata);
    g_ptr_array_unref(argv);
    return rc;
}

/* The command line alone: these end before gtk_init() */
static void test_cli(void) {
    if (g_test_subprocess()) {
        g_print("version %d\n", run_main("--version", NULL));
        g_print("help %d\n", run_main("-h", NULL));
        g_print("unknown %d\n", run_main("--zzz", NULL));
        g_print("two %d\n", run_main("a", "b", NULL));
        g_print("note %d\n", run_main("-n", NULL));
        g_print("editor %d\n", run_main("--editor=ed", NULL));
        g_print("after-dashes %d\n", run_main("--", "-V", "x", NULL));
        return;
    }
    g_test_trap_subprocess(NULL, 30 * G_USEC_PER_SEC, G_TEST_SUBPROCESS_DEFAULT);
    g_test_trap_assert_passed();
    g_test_trap_assert_stdout("LookinFiles *\nversion 0\n*Usage: lookinfiles [options] [<file>|<folder>]\n*"
                              "  -s, --size WIDTHxHEIGHT          window size (e.g. 1920x1080)\nhelp 0\n"
                              "unknown 2\ntwo 2\nnote 2\neditor 2\nafter-dashes 2\n");
    g_test_trap_assert_stderr("*lookinfiles: unknown option '--zzz'\nUsage: lookinfiles*"
                              "lookinfiles: only one file or folder can be given\n*"
                              "lookinfiles: option '-n' needs a note name\n*"
                              "lookinfiles: unknown editor 'ed' (expected emacs, vim or notepad)\n*"
                              "lookinfiles: only one file or folder can be given\n*");
}

/* A missing value exits at once with 2 */
static void test_missing_value(void) {
    if (g_test_subprocess()) {
        run_main("-s", NULL);
        g_print("not reached\n");
        return;
    }
    g_test_trap_subprocess(NULL, 30 * G_USEC_PER_SEC, G_TEST_SUBPROCESS_DEFAULT);
    g_test_trap_assert_failed();
    g_test_trap_assert_stdout_unmatched("*not reached*");
    g_test_trap_assert_stderr("lookinfiles: option '-s' requires an argument\nUsage: *");
}

/* The folders of a run: HOME and XDG_* under root, a work folder with files */
static void own_folders(void) {
    root = g_dir_make_tmp("test-main-XXXXXX", NULL);
    static const gchar* const XDG[] = {"XDG_CACHE_HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_STATE_HOME", "HOME"};
    for (guint i = 0; i < G_N_ELEMENTS(XDG); i++) {
        gchar* sub = g_build_filename(root, XDG[i], NULL);
        g_mkdir_with_parents(sub, 0700);
        g_setenv(XDG[i], sub, TRUE);
        g_free(sub);
    }
    gchar* work = g_build_filename(root, "work", NULL);
    g_mkdir_with_parents(work, 0700);
    gchar* a = g_build_filename(work, "a.txt", NULL);
    g_file_set_contents(a, "first line\nsecond line\n", -1, NULL);
    g_free(a);
    if (chdir(work) != 0) g_print("no chdir\n");
    g_free(work);
    g_setenv("LANGUAGE", "C", TRUE);
    g_setenv("LOOKIN_SYSMON_FROZEN", "1", TRUE);
    g_setenv("LOOKIN_CLOCK_FROZEN", "1", TRUE);
    /* The application's own warnings (no session bus...) are not this
     * test's failures: what it checks is printed */
    g_log_set_always_fatal(G_LOG_FATAL_MASK);
}

static AppData* found_app;

static void find_app(GtkWidget* w) {
    if (found_app != NULL) return;
    gpointer app = g_object_get_data(G_OBJECT(w), "app");
    if (app != NULL && GTK_IS_TEXT_VIEW(w)) {
        found_app = app;
        return;
    }
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) find_app(c);
}

typedef void (*CheckFunc)(AppData* app);

/* Once the main loop runs the window: check it, then leave */
static gboolean on_poll(gpointer data) {
    static gint polls;
    if (polls++ > 300) {
        g_print("no window\n");
        exit(3);
    }
    GList* tops = gtk_window_list_toplevels();
    for (GList* l = tops; l != NULL && found_app == NULL; l = l->next) {
        if (gtk_widget_get_mapped(l->data)) find_app(l->data);
    }
    g_list_free(tops);
    if (found_app == NULL || !g_main_loop_is_running(found_app->main_loop)) {
        found_app = NULL;
        return G_SOURCE_CONTINUE;
    }
    /* What arrives at idle (the listing, the preview) first */
    for (gint i = 0; i < 200; i++) g_main_context_iteration(NULL, FALSE);
    ((CheckFunc)data)(found_app);
    return G_SOURCE_REMOVE;
}

static gint notebook_pages(GtkWidget* nb) {
    return nb != NULL ? gtk_notebook_get_n_pages(GTK_NOTEBOOK(nb)) : -1;
}

static void check_folder_run(AppData* app) {
    g_print("title %s\n", gtk_window_get_title(app->window));
    gint w = 0, h = 0;
    gtk_window_get_default_size(app->window, &w, &h); /* the width grows to the panels' minimum */
    g_print("size %dx%d\n", w, h);
    gchar* work = g_build_filename(root, "work", NULL);
    g_print("base %d start %d\n", g_strcmp0(app->base_dir, work) == 0, g_strcmp0(app->start_dir, work) == 0);
    g_free(work);
    g_print("panels %d %d %d %d\n", gtk_widget_get_visible(app->left_vbox), gtk_widget_get_visible(app->viewer_box),
            gtk_widget_get_visible(app->editor_box), gtk_widget_get_visible(app->term_scroll));
    g_print("names %s %s %s %s\n", gtk_widget_get_name(app->tree_view), gtk_widget_get_name(app->left_vbox),
            gtk_widget_get_name(app->editor_paned), gtk_widget_get_name(app->preview_stack));
    /* Preview first, then the Welcome tab of a first launch */
    g_print("welcome %d\n", app->welcome_page != NULL && notebook_pages(app->notebook) >= 2);
    g_print("wired %d %d %d\n", app->selection_changed_id != 0, app->help_window != NULL,
            app->workspace_hbox != NULL && gtk_widget_get_parent(app->help_window) == app->workspace_hbox);
    g_print("buffer %d\n", app->buffer == gtk_text_view_get_buffer(GTK_TEXT_VIEW(app->text_view)));
    g_print("prgname %s app %s theme %s\n", g_get_prgname(), g_get_application_name(), g_getenv("GTK_THEME"));
    /* Made before the main loop: the next launch is not a first one */
    gchar* config = g_build_filename(g_get_user_config_dir(), "lookinfiles", NULL);
    g_print("config while running %d\n", g_file_test(config, G_FILE_TEST_IS_DIR));
    g_free(config);
    app_emit(app, APP_EVENT_QUIT);
}

static void test_folder(void) {
    if (no_display()) return;
    if (g_test_subprocess()) {
        own_folders();
        gchar* config = g_build_filename(g_get_user_config_dir(), "lookinfiles", NULL);
        g_print("config before %d\n", g_file_test(config, G_FILE_TEST_IS_DIR));
        g_timeout_add(20, on_poll, check_folder_run);
        gchar* work = g_build_filename(root, "work", NULL);
        gint rc = run_main("-s", "900x620", work, NULL);
        g_print("rc %d config after %d\n", rc, g_file_test(config, G_FILE_TEST_IS_DIR));
        g_free(work);
        g_free(config);
        return;
    }
    g_test_trap_subprocess(NULL, 120 * G_USEC_PER_SEC, G_TEST_SUBPROCESS_DEFAULT);
    g_test_trap_assert_passed();
    g_test_trap_assert_stdout("config before 0\ntitle LookinFiles *\nsize *x620\nbase 1 start 1\npanels 1 1 0 0\n"
                              "names file-tree left-sidebar editor-paned preview-stack\nwelcome 1\nwired 1 1 1\n"
                              "buffer 1\nprgname lookinfiles app LookinFiles theme Default:dark\nconfig while running 1\nrc 0 config after 1\n");
}

static void check_file_run(AppData* app) {
    g_print("dedicated %d panels %d %d %d\n", app->editor_dedicated, gtk_widget_get_visible(app->left_vbox),
            gtk_widget_get_visible(app->viewer_box), gtk_widget_get_visible(app->editor_box));
    g_print("editor tabs %d\n", notebook_pages(app->editor_notebook));
    g_print("welcome %d\n", app->welcome_page != NULL);
    gtk_window_close(app->window);
}

static void test_file(void) {
    if (no_display()) return;
    if (g_test_subprocess()) {
        own_folders();
        gchar* config = g_build_filename(g_get_user_config_dir(), "lookinfiles", NULL);
        g_mkdir_with_parents(config, 0700); /* not a first launch */
        g_timeout_add(20, on_poll, check_file_run);
        gint rc = run_main("a.txt", NULL);
        g_print("rc %d\n", rc);
        g_free(config);
        return;
    }
    g_test_trap_subprocess(NULL, 120 * G_USEC_PER_SEC, G_TEST_SUBPROCESS_DEFAULT);
    g_test_trap_assert_passed();
    g_test_trap_assert_stdout("dedicated 1 panels 0 0 1\neditor tabs 1\nwelcome 0\nrc 0\n");
}

static void check_note_run(AppData* app) {
    g_print("view %d dedicated %d\n", app->sidebar_view, app->editor_dedicated);
    app_emit(app, APP_EVENT_QUIT);
}

static void test_note(void) {
    if (no_display()) return;
    if (g_test_subprocess()) {
        own_folders();
        gchar* config = g_build_filename(g_get_user_config_dir(), "lookinfiles", NULL);
        g_mkdir_with_parents(config, 0700);
        g_timeout_add(20, on_poll, check_note_run);
        gint rc = run_main("-n", "Inbox/First", NULL);
        g_print("rc %d\n", rc);
        g_free(config);
        return;
    }
    g_test_trap_subprocess(NULL, 120 * G_USEC_PER_SEC, G_TEST_SUBPROCESS_DEFAULT);
    g_test_trap_assert_passed();
    g_test_trap_assert_stdout("view 2 dedicated 1\nrc 0\n");
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/main_app/cli", test_cli);
    g_test_add_func("/main_app/missing_value", test_missing_value);
    g_test_add_func("/main_app/folder", test_folder);
    g_test_add_func("/main_app/file", test_file);
    g_test_add_func("/main_app/note", test_note);
    return g_test_run();
}
