/* Unit tests of editor_remote (rust/lookin/src/editor/editor_remote.rs):
 * the "ssh" run is this test program again, serving SFTP on its standard
 * input and output (sftp_test_server.h) over a temporary folder; its master
 * socket is a plain file. editor_remote_get_contents() of remote and local
 * files (NUL ended, length optional, errors), editor_remote_open() opening
 * a real editor tab with the text, the messages in the preview buffer for
 * a missing file, a dead machine and a file over the editing cap, and the
 * tab already open shown again. Needs a display: skipped without one. */
#include "editor/editor_remote.h"
#include "core/ssh_session.h"
#include "core/vfs.h"
#include "editor/editor.h"
#include "editor/editor_private.h"
#include "display_test.h"
#include "sftp_test_server.h"

#include <string.h>

static gchar* root;
static gchar* program;
static const SshTarget TARGET = {.host = "editor-remote-test-host"};

static gboolean is_ssh_call(int argc, char** argv) {
    return argc >= 3 && strcmp(argv[argc - 1], "sftp") == 0 && strcmp(argv[argc - 3], "-s") == 0;
}

static void spin_until(GtkTextBuffer* buffer, const gchar* before, AppData* app, guint tabs) {
    gint64 end = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    while (g_get_monotonic_time() < end) {
        GtkTextIter a, b;
        gtk_text_buffer_get_bounds(buffer, &a, &b);
        gchar* text = gtk_text_buffer_get_text(buffer, &a, &b, FALSE);
        gboolean changed = g_strcmp0(text, before) != 0;
        g_free(text);
        if (changed || g_list_length(app->editors) != tabs) break;
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
    for (gint i = 0; i < 50; i++) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
}

static gchar* buffer_text(GtkTextBuffer* buffer) {
    GtkTextIter a, b;
    gtk_text_buffer_get_bounds(buffer, &a, &b);
    return gtk_text_buffer_get_text(buffer, &a, &b, FALSE);
}

static void put(const gchar* name, const gchar* data, gssize len) {
    gchar* p = g_build_filename(root, name, NULL);
    g_assert_true(g_file_set_contents(p, data, len, NULL));
    g_free(p);
}

static void test_get_contents(void) {
    put("a.txt", "hello\nworld", -1);
    put("bin.dat", "a\0b", 3);
    gchar* contents = NULL;
    gsize len = 0;
    GError* error = NULL;
    g_assert_true(editor_remote_get_contents("/virtual/er/a.txt", &contents, &len, &error));
    g_assert_no_error(error);
    g_assert_cmpuint(len, ==, 11);
    g_assert_cmpstr(contents, ==, "hello\nworld");
    g_free(contents);
    g_assert_true(editor_remote_get_contents("/virtual/er/bin.dat", &contents, &len, NULL));
    g_assert_cmpuint(len, ==, 3);
    g_assert_cmpint(memcmp(contents, "a\0b\0", 4), ==, 0);
    g_free(contents);
    contents = NULL;
    g_assert_true(editor_remote_get_contents("/virtual/er/a.txt", &contents, NULL, NULL));
    g_assert_cmpstr(contents, ==, "hello\nworld");
    g_free(contents);
    contents = NULL;
    g_assert_false(editor_remote_get_contents("/virtual/er/none.txt", &contents, &len, &error));
    g_assert_nonnull(error);
    g_assert_true(error->domain == G_IO_ERROR);
    g_clear_error(&error);
    g_assert_null(contents);
    g_assert_false(editor_remote_get_contents("/virtual/er/none.txt", &contents, NULL, NULL));
    g_assert_false(editor_remote_get_contents("/virtual/dead/x", &contents, NULL, &error));
    g_assert_nonnull(error);
    g_clear_error(&error);
    /* Local: g_file_get_contents() */
    gchar* local = g_build_filename(root, "a.txt", NULL);
    g_assert_true(editor_remote_get_contents(local, &contents, &len, NULL));
    g_assert_cmpuint(len, ==, 11);
    g_free(contents);
    g_free(local);
    g_assert_false(editor_remote_get_contents("/no/such/file", &contents, &len, &error));
    g_assert_error(error, G_FILE_ERROR, G_FILE_ERROR_NOENT);
    g_clear_error(&error);
}

static void test_open(void) {
    if (no_display()) return;
    AppData* app = g_new0(AppData, 1);
    app->buffer = gtk_text_buffer_new(NULL);
    app->notebook = gtk_notebook_new();
    gtk_notebook_append_page(GTK_NOTEBOOK(app->notebook), gtk_label_new("preview"), gtk_label_new("Preview"));
    GtkWidget* win = display_test_window(app->notebook);
    app->window = GTK_WINDOW(win);
    put("open.txt", "line one\nline two\n", -1);
    /* Missing, dead machine: the message in the preview buffer */
    gtk_text_buffer_set_text(app->buffer, "before", -1);
    editor_remote_open(app, "none.txt", "/virtual/er/none.txt");
    spin_until(app->buffer, "before", app, 0);
    gchar* text = buffer_text(app->buffer);
    g_assert_cmpstr(text, ==, "[ Cannot read: none.txt ]");
    g_free(text);
    gtk_text_buffer_set_text(app->buffer, "before", -1);
    editor_remote_open(app, "x.txt", "/virtual/dead/x.txt");
    spin_until(app->buffer, "before", app, 0);
    text = buffer_text(app->buffer);
    g_assert_cmpstr(text, ==, "[ Cannot read: x.txt ]");
    g_free(text);
    /* Over the cap: too large; at the cap: opened */
    gchar* big = g_malloc(EDIT_MAX_BYTES + 1);
    memset(big, 'x', EDIT_MAX_BYTES + 1);
    put("over.txt", big, EDIT_MAX_BYTES + 1);
    gtk_text_buffer_set_text(app->buffer, "before", -1);
    editor_remote_open(app, "over.txt", "/virtual/er/over.txt");
    spin_until(app->buffer, "before", app, 0);
    text = buffer_text(app->buffer);
    gchar* want = g_strdup_printf("[ over.txt is too large to edit (%d bytes, limit %d) ]", EDIT_MAX_BYTES + 1,
                                  EDIT_MAX_BYTES);
    g_assert_cmpstr(text, ==, want);
    g_free(want);
    g_free(text);
    g_assert_null(app->editors);
    put("cap.txt", big, EDIT_MAX_BYTES);
    g_free(big);
    editor_remote_open(app, "cap.txt", "/virtual/er/cap.txt");
    spin_until(app->buffer, "before", app, 0);
    g_assert_cmpuint(g_list_length(app->editors), ==, 1);
    EditorTab* cap = app->editors->data;
    g_assert_cmpint(gtk_text_buffer_get_char_count(cap->buffer), ==, EDIT_MAX_BYTES);
    /* A text file: a tab with its text, named and with the remote path */
    gtk_text_buffer_set_text(app->buffer, "before", -1);
    editor_remote_open(app, "open.txt", "/virtual/er/open.txt");
    spin_until(app->buffer, "before", app, 1);
    g_assert_cmpuint(g_list_length(app->editors), ==, 2);
    EditorTab* tab = editor_find_tab(app, "/virtual/er/open.txt");
    g_assert_nonnull(tab);
    g_assert_cmpstr(tab->name, ==, "open.txt");
    text = buffer_text(tab->buffer);
    g_assert_cmpstr(text, ==, "line one\nline two"); /* the final newline kept aside */
    g_free(text);
    text = buffer_text(app->buffer);
    g_assert_cmpstr(text, ==, "before");
    g_free(text);
    /* Opened again: that tab shown, no second one */
    gtk_notebook_set_current_page(GTK_NOTEBOOK(app->notebook), 0);
    editor_remote_open(app, "open.txt", "/virtual/er/open.txt");
    gint64 end = g_get_monotonic_time() + 5 * G_USEC_PER_SEC;
    while (gtk_notebook_get_current_page(GTK_NOTEBOOK(app->notebook)) == 0 && g_get_monotonic_time() < end) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
    g_assert_cmpuint(g_list_length(app->editors), ==, 2);
    g_assert_true(gtk_notebook_get_nth_page(GTK_NOTEBOOK(app->notebook),
                                            gtk_notebook_get_current_page(GTK_NOTEBOOK(app->notebook))) ==
                  tab->container);
    gtk_window_destroy(GTK_WINDOW(win));
    for (gint i = 0; i < 20; i++) g_main_context_iteration(NULL, FALSE);
}

int main(int argc, char** argv) {
    if (is_ssh_call(argc, argv)) {
        Server s = {.fd = 0, .out_fd = 1};
        server_main(&s);
        return 0;
    }
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    program = g_canonicalize_filename(argv[0], NULL);
    ssh_session_set_program(program);
    gchar* runtime = g_dir_make_tmp("editor-remote-run-XXXXXX", NULL);
    g_setenv("XDG_RUNTIME_DIR", runtime, TRUE);
    root = g_dir_make_tmp("editor-remote-XXXXXX", NULL);
    gchar* sock = ssh_session_control_path(&TARGET);
    g_assert_nonnull(sock);
    g_assert_true(g_file_set_contents(sock, "", 0, NULL));
    vfs_mount("/virtual/er", &TARGET, root);
    SshTarget dead = {.host = "editor-remote-dead-host"};
    vfs_mount("/virtual/dead", &dead, "/srv");
    g_test_add_func("/editor_remote/get_contents", test_get_contents);
    g_test_add_func("/editor_remote/open", test_open);
    int status = g_test_run();
    vfs_shutdown();
    const gchar* rm_argv[] = {"rm", "-rf", root, runtime, NULL};
    g_spawn_sync(NULL, (gchar**)rm_argv, NULL, G_SPAWN_SEARCH_PATH, NULL, NULL, NULL, NULL, NULL, NULL);
    g_free(sock);
    g_free(root);
    g_free(runtime);
    g_free(program);
    return status;
}
