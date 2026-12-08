/* Unit tests of debug_session (rust/lookin/src/debug/debug_session.rs),
 * against tests/fixtures/fake_dap.py standing for debugpy (a python3 of a
 * folder of its own, the only one in PATH): the keys refused without a
 * session or a tab, a file without a debugger, a compiled program without
 * lldb-dap nor GDB, F9 toggling a breakpoint; a Python file debugged:
 * started (the tab's console, the adapter's stderr), stopped on its
 * breakpoint (the call stack, the status), an expression evaluated, F5
 * continuing to the program's output, its exit code and the end, then
 * debugged again and stopped with Shift+F5. Needs a display: skipped
 * without one. */
#include "debug/debug_session.h"
#include "debug/debug_tab.h"
#include "core/app_events.h"
#include "display_test.h"

#include <glib/gstdio.h>
#include <string.h>

static gchar* dir;

static void spin(gint ms) {
    gint64 end = g_get_monotonic_time() + (gint64)ms * 1000;
    while (g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

static gchar* put(const gchar* rel, const gchar* text) {
    gchar* path = g_build_filename(dir, rel, NULL);
    gchar* d = g_path_get_dirname(path);
    g_mkdir_with_parents(d, 0755);
    g_file_set_contents(path, text, -1, NULL);
    g_free(d);
    return path;
}

static GtkWidget* find(GtkWidget* w, GType t, gint* n) {
    if (G_TYPE_CHECK_INSTANCE_TYPE(w, t) && (*n)-- == 0) return w;
    for (GtkWidget* c = gtk_widget_get_first_child(w); c != NULL; c = gtk_widget_get_next_sibling(c)) {
        GtkWidget* f = find(c, t, &*n);
        if (f != NULL) return f;
    }
    return NULL;
}

static GtkWidget* nth(GtkWidget* w, GType t, gint n) {
    return find(w, t, &n);
}

static gchar* console_text(AppData* app) {
    if (app->debug_page == NULL) return g_strdup("");
    GtkTextBuffer* buf = gtk_text_view_get_buffer(GTK_TEXT_VIEW(nth(app->debug_page, GTK_TYPE_TEXT_VIEW, 0)));
    GtkTextIter a, b;
    gtk_text_buffer_get_bounds(buf, &a, &b);
    return gtk_text_buffer_get_text(buf, &a, &b, FALSE);
}

/* Spin until the console holds text (5 s at most) */
static gboolean wait_console(AppData* app, const gchar* text) {
    gint64 end = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    while (g_get_monotonic_time() < end) {
        gchar* c = console_text(app);
        gboolean found = strstr(c, text) != NULL;
        g_free(c);
        if (found) return TRUE;
        spin(20);
    }
    gchar* c = console_text(app);
    g_printerr("console: %s\n", c);
    g_free(c);
    return FALSE;
}

static const gchar* status_text(AppData* app) {
    return gtk_label_get_text(GTK_LABEL(nth(app->debug_page, GTK_TYPE_LABEL, 0)));
}

static gboolean wait_status(AppData* app, const gchar* prefix) {
    gint64 end = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    while (g_get_monotonic_time() < end) {
        if (app->debug_page != NULL && g_str_has_prefix(status_text(app), prefix)) return TRUE;
        spin(20);
    }
    g_printerr("status: %s\n", app->debug_page != NULL ? status_text(app) : "(no tab)");
    return FALSE;
}

typedef struct {
    AppData* app;
    GtkWidget* win;
    EditorTab py, c, txt;
} Fixture;

static void tab_init(EditorTab* t, AppData* app, const gchar* rel, const gchar* text) {
    memset(t, 0, sizeof *t);
    t->path = put(rel, text);
    t->buffer = gtk_text_buffer_new(NULL);
    gtk_text_buffer_set_text(t->buffer, text, -1);
    gtk_text_buffer_set_modified(t->buffer, FALSE);
    t->view = gtk_text_view_new_with_buffer(t->buffer);
    t->app = app;
    app->editors = g_list_append(app->editors, t);
}

static void setup(Fixture* f) {
    f->app = g_new0(AppData, 1);
    f->app->num_workspaces = 1;
    f->app->notebook = gtk_notebook_new();
    gtk_notebook_append_page(GTK_NOTEBOOK(f->app->notebook), gtk_label_new("preview"), NULL);
    f->win = display_test_window(f->app->notebook);
    gtk_window_set_default_size(GTK_WINDOW(f->win), 900, 700);
    f->app->window = GTK_WINDOW(f->win);
    g_free(put("proj/.git/HEAD", "ref: refs/heads/main\n"));
    tab_init(&f->py, f->app, "proj/app.py", "a = 1\nb = 2\nc = 3\n");
    tab_init(&f->c, f->app, "proj/main.c", "int main(void) {\n    return 0;\n}\n");
    tab_init(&f->txt, f->app, "proj/readme.txt", "read me\n");
    debug_init(f->app);
    g_assert_nonnull(f->app->debug);
    gpointer session = f->app->debug;
    debug_init(f->app); /* once */
    g_assert_true(f->app->debug == session);
}

static void teardown(Fixture* f) {
    debug_free(f->app);
    g_assert_null(f->app->debug);
    debug_free(f->app);
    spin(100);
    gtk_window_destroy(GTK_WINDOW(f->win));
    spin(20);
    g_clear_object(&f->app->debug_parked_page);
    EditorTab* tabs[] = {&f->py, &f->c, &f->txt};
    for (guint i = 0; i < G_N_ELEMENTS(tabs); i++) {
        g_free(tabs[i]->path);
        g_object_ref_sink(tabs[i]->view);
        g_object_unref(tabs[i]->view);
        g_object_unref(tabs[i]->buffer);
    }
    g_list_free(f->app->editors);
    f->app->editors = NULL;
}

static void test_keys(void) {
    if (no_display()) return;
    Fixture f;
    setup(&f);
    AppData* app = f.app;
    /* Without a session: the stepping keys are not taken */
    g_assert_false(debug_handle_key(app, &f.py, GDK_KEY_F6, 0));
    g_assert_false(debug_handle_key(app, &f.py, GDK_KEY_F10, 0));
    g_assert_false(debug_handle_key(app, &f.py, GDK_KEY_F11, 0));
    g_assert_false(debug_handle_key(app, &f.py, GDK_KEY_F11, GDK_SHIFT_MASK));
    g_assert_false(debug_handle_key(app, &f.py, GDK_KEY_F4, 0));
    g_assert_false(debug_handle_key(app, &f.py, GDK_KEY_F5, GDK_ALT_MASK));
    g_assert_false(debug_handle_key(app, NULL, GDK_KEY_F9, 0));
    g_assert_false(debug_handle_key(app, &f.py, GDK_KEY_F9, GDK_CONTROL_MASK));
    g_assert_false(debug_handle_key(NULL, &f.py, GDK_KEY_F5, 0));
    g_assert_false(debug_active(app));
    /* F5 without a tab, on a file without a debugger, on C without one */
    g_assert_true(debug_handle_key(app, NULL, GDK_KEY_F5, 0));
    g_assert_cmpstr(app_notice_get(app, NULL, NULL), ==, "Open a file of the program to debug, then F5");
    g_assert_true(debug_handle_key(app, &f.txt, GDK_KEY_F5, 0));
    g_assert_cmpstr(app_notice_get(app, NULL, NULL), ==, "No debugger for this kind of file");
    debug_start_or_continue(app, &f.c);
    g_assert_cmpstr(app_notice_get(app, NULL, NULL), ==, "Debugging needs lldb-dap, or GDB 14 or later (gdb -i dap)");
    g_assert_false(debug_active(app));
    /* F9 toggles a breakpoint (the line of the cursor) */
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_line(f.py.buffer, &it, 1);
    gtk_text_buffer_place_cursor(f.py.buffer, &it);
    g_assert_true(debug_handle_key(app, &f.py, GDK_KEY_F9, 0));
    g_assert_true(debug_handle_key(app, &f.py, GDK_KEY_F9, 0));
    teardown(&f);
}

static void test_session(void) {
    if (no_display()) return;
    Fixture f;
    setup(&f);
    AppData* app = f.app;
    debug_toggle_breakpoint(app, &f.py);
    g_assert_true(debug_handle_key(app, &f.py, GDK_KEY_F5, 0));
    g_assert_true(debug_active(app));
    g_assert_nonnull(app->debug_page);
    g_assert_true(wait_console(app, "Debugging app.py with debugpy\n"));
    g_assert_true(wait_console(app, "fake-dap ready\n"));
    /* Stopped on the breakpoint: the call stack, the status */
    g_assert_true(wait_status(app, "Paused  main  main.c:7"));
    g_assert_cmpstr(status_text(app), ==, "Paused  main  main.c:7 (breakpoint)");
    GtkSelectionModel* frames = gtk_list_view_get_model(GTK_LIST_VIEW(nth(app->debug_page, GTK_TYPE_LIST_VIEW, 0)));
    g_assert_cmpuint(g_list_model_get_n_items(G_LIST_MODEL(frames)), ==, 2);
    GtkStringObject* o = g_list_model_get_item(G_LIST_MODEL(frames), 0);
    g_assert_cmpstr(gtk_string_object_get_string(o), ==, "main  main.c:7");
    g_object_unref(o);
    o = g_list_model_get_item(G_LIST_MODEL(frames), 1);
    g_assert_cmpstr(gtk_string_object_get_string(o), ==, "_start");
    g_object_unref(o);
    /* The scopes: Locals unfolded and read */
    GListModel* vars = G_LIST_MODEL(gtk_list_view_get_model(GTK_LIST_VIEW(nth(app->debug_page, GTK_TYPE_LIST_VIEW, 1))));
    gint64 end = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    while (g_list_model_get_n_items(vars) < 3 && g_get_monotonic_time() < end) spin(20);
    g_assert_cmpuint(g_list_model_get_n_items(vars), ==, 3); /* Locals, x, p */
    /* An expression: the fake reverses it */
    GtkWidget* entry = nth(app->debug_page, GTK_TYPE_ENTRY, 0);
    for (gint k = 1; entry != NULL && !gtk_widget_has_css_class(entry, "debug-eval"); k++) {
        entry = nth(app->debug_page, GTK_TYPE_ENTRY, k);
    }
    g_assert_nonnull(entry);
    gtk_editable_set_text(GTK_EDITABLE(entry), "abc");
    g_signal_emit_by_name(entry, "activate");
    g_assert_true(wait_console(app, "> abc\ncba\n"));
    /* F5 goes on: the program's output, its end */
    g_assert_true(debug_handle_key(app, &f.py, GDK_KEY_F5, 0));
    g_assert_true(wait_console(app, "The debug session ended\n"));
    gchar* text = console_text(app);
    gchar* at = strstr(text, "hello\nThe program exited with code 3\nThe debug session ended\n");
    g_assert_nonnull(at);
    /* The program's output without a tag, the session's messages dimmed */
    GtkTextBuffer* buf = gtk_text_view_get_buffer(GTK_TEXT_VIEW(nth(app->debug_page, GTK_TYPE_TEXT_VIEW, 0)));
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_offset(buf, &it, (gint)g_utf8_pointer_to_offset(text, at));
    GSList* tags = gtk_text_iter_get_tags(&it);
    g_assert_null(tags);
    gtk_text_buffer_get_iter_at_offset(buf, &it, (gint)g_utf8_pointer_to_offset(text, at) + 6);
    tags = gtk_text_iter_get_tags(&it);
    g_assert_cmpint(g_slist_length(tags), ==, 1);
    gchar* name = NULL;
    g_object_get(tags->data, "name", &name, NULL);
    g_assert_cmpstr(name, ==, "debug-info");
    g_free(name);
    g_slist_free(tags);
    g_free(text);
    g_assert_false(debug_active(app));
    g_assert_true(wait_status(app, "Not debugging"));
    /* Again, stopped by Shift+F5 */
    g_assert_true(debug_handle_key(app, &f.py, GDK_KEY_F5, 0));
    g_assert_true(wait_status(app, "Paused"));
    text = console_text(app);
    g_assert_true(g_str_has_prefix(text, "Debugging app.py with debugpy\n")); /* cleared */
    g_free(text);
    g_assert_true(debug_handle_key(app, &f.py, GDK_KEY_F5, GDK_SHIFT_MASK));
    g_assert_true(wait_console(app, "The debug session ended\n"));
    g_assert_false(debug_active(app));
    teardown(&f);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    dir = g_dir_make_tmp("test-debug-session-XXXXXX", NULL);
    /* The configuration (debug.ini) of the test, debugpy the fake adapter */
    gchar* config = g_build_filename(dir, "config", NULL);
    g_setenv("XDG_CONFIG_HOME", config, TRUE);
    g_free(config);
    gchar* cwd = g_get_current_dir();
    gchar* script = g_build_filename(cwd, "tests", "fixtures", "fake_dap.py", NULL);
    gchar* python = g_strdup_printf("#!/bin/sh\nexec /usr/bin/python3 '%s'\n", script);
    gchar* fake = put("bin/python3", python);
    g_chmod(fake, 0755);
    gchar* bin = g_path_get_dirname(fake);
    gchar* old_path = g_strdup(g_getenv("PATH"));
    g_setenv("PATH", bin, TRUE);
    g_free(bin);
    g_free(fake);
    g_free(python);
    g_free(script);
    g_free(cwd);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/debug_session/keys", test_keys);
    g_test_add_func("/debug_session/session", test_session);
    int rc = g_test_run();
    /* rm from the PATH of the start (the test's PATH holds the fake only) */
    gchar** envp = g_environ_setenv(g_get_environ(), "PATH", old_path != NULL ? old_path : "/usr/bin:/bin", TRUE);
    const gchar* rm[] = {"rm", "-rf", dir, NULL};
    if (!g_spawn_sync(NULL, (gchar**)rm, envp, G_SPAWN_SEARCH_PATH_FROM_ENVP, NULL, NULL, NULL, NULL, NULL, NULL))
        g_printerr("%s not removed\n", dir);
    g_strfreev(envp);
    g_free(old_path);
    return rc;
}
