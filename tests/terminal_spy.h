/* The real terminal panel for the unit tests of modules that open
 * terminals (terminal.h is Rust: a test may not wrap it, see
 * tools/check_rust_wraps.sh). term_spy_setup() gives the app the panel (a
 * panel of its own when it has none) and SHELL a fake that logs its folder
 * then waits; term_spy_next() gives the folder of the next shell opened.
 * Programs (terminal_open_command, ssh) are the test's own fakes. Include
 * after the module's headers. */
#ifndef TERMINAL_SPY_H
#define TERMINAL_SPY_H

#include "terminal/terminal.h"
#include <glib/gstdio.h>
#include <stdlib.h>
#include <string.h>

static gchar* term_spy_dir;
static gchar* term_spy_log;
static gboolean term_spy_own_panel;

static inline void term_spy_script(const gchar* name, const gchar* text) {
    gchar* path = g_build_filename(term_spy_dir, name, NULL);
    g_assert_true(g_file_set_contents(path, text, -1, NULL));
    g_chmod(path, 0755);
    g_free(path);
}

static inline void term_spy_setup(AppData* app) {
    term_spy_dir = g_dir_make_tmp("term-spy-XXXXXX", NULL);
    term_spy_log = g_build_filename(term_spy_dir, "log", NULL);
    g_setenv("TERM_SPY_LOG", term_spy_log, TRUE);
    term_spy_script("shell", "#!/bin/sh\nprintf '%s\\n' \"$PWD\" >> \"$TERM_SPY_LOG\"\nexec cat > /dev/null\n");
    gchar* shell = g_build_filename(term_spy_dir, "shell", NULL);
    g_setenv("SHELL", shell, TRUE);
    g_free(shell);
    term_spy_own_panel = app->term_scroll == NULL;
    if (term_spy_own_panel) app->term_scroll = g_object_ref_sink(gtk_scrolled_window_new());
    terminal_init(app, app->term_scroll);
    if (app->num_workspaces < 1) app->num_workspaces = 1;
    for (gint i = 0; i < app->num_workspaces; i++) terminal_workspace_init(app, &app->workspaces[i]);
    if (app->current_ws >= 0 && app->current_ws < app->num_workspaces)
        terminal_workspace_shown(app, &app->workspaces[app->current_ws]);
}

/* The folder of the next shell opened (waits for its log, at most 10 s;
 * NULL if none came, and always without VTE) */
static inline gchar* term_spy_next(void) {
#ifdef HAVE_VTE
    gint64 end = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    gchar* text = NULL;
    while (g_get_monotonic_time() < end) {
        g_free(text);
        text = NULL;
        g_file_get_contents(term_spy_log, &text, NULL, NULL);
        if (text != NULL && strchr(text, '\n') != NULL) break;
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(2000);
    }
    gchar* nl = text != NULL ? strchr(text, '\n') : NULL;
    gchar* line = nl != NULL ? g_strndup(text, (gsize)(nl - text)) : NULL;
    if (nl != NULL) g_file_set_contents(term_spy_log, nl + 1, -1, NULL);
    g_free(text);
    return line;
#else
    return NULL;
#endif
}

static inline void term_spy_teardown(AppData* app) {
    if (term_spy_own_panel) g_clear_object(&app->term_scroll);
    terminal_free(app);
    gchar* cmd = g_strdup_printf("rm -rf '%s'", term_spy_dir);
    g_assert_cmpint(system(cmd), ==, 0);
    g_free(cmd);
    g_clear_pointer(&term_spy_dir, g_free);
    g_clear_pointer(&term_spy_log, g_free);
}

#endif /* TERMINAL_SPY_H */
