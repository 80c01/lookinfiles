/* Unit tests of code_edits (rust/lookin/src/code/code_edits.rs): a line
 * of a buffer ("" out of range); edits applied to a buffer the last first
 * (several on a line), UTF-16 columns of a server converted, out-of-range
 * places clamped, one undo for all; a workspace edit applied to an open
 * tab at once and to a closed file on a worker, done called with the
 * counts, a missing file counted as failed. Needs a display (text
 * buffers): skipped without one. */
#include "code/code_edits.h"
#include "code/lsp_protocol.h"
#include "display_test.h"

#include <glib/gstdio.h>

static gchar* text_of(GtkTextBuffer* buf) {
    GtkTextIter a, b;
    gtk_text_buffer_get_bounds(buf, &a, &b);
    return gtk_text_buffer_get_text(buf, &a, &b, TRUE);
}

static LspTextEdit* edit_new(gint sl, gint sc, gint el, gint ec, const gchar* text) {
    LspTextEdit* e = g_new0(LspTextEdit, 1);
    e->start_line = sl;
    e->start_col = sc;
    e->end_line = el;
    e->end_col = ec;
    e->new_text = g_strdup(text);
    return e;
}

static GPtrArray* edits_new(void) {
    return g_ptr_array_new_with_free_func((GDestroyNotify)lsp_text_edit_free);
}

static void test_line(void) {
    if (no_display()) return;
    GtkTextBuffer* buf = gtk_text_buffer_new(NULL);
    gtk_text_buffer_set_text(buf, "one\ntwo\n", -1);
    gchar* t = code_edits_line(buf, 1);
    g_assert_cmpstr(t, ==, "two");
    g_free(t);
    t = code_edits_line(buf, 2);
    g_assert_cmpstr(t, ==, "");
    g_free(t);
    t = code_edits_line(buf, 3);
    g_assert_cmpstr(t, ==, "");
    g_free(t);
    t = code_edits_line(buf, -1);
    g_assert_cmpstr(t, ==, "");
    g_free(t);
    /* Before the first line: empty, not the last line */
    gtk_text_buffer_set_text(buf, "one\ntwo", -1);
    t = code_edits_line(buf, -1);
    g_assert_cmpstr(t, ==, "");
    g_free(t);
    t = code_edits_line(buf, 2);
    g_assert_cmpstr(t, ==, "");
    g_free(t);
    g_object_unref(buf);
}

static void test_buffer(void) {
    if (no_display()) return;
    GtkTextBuffer* buf = gtk_text_buffer_new(NULL);
    gtk_text_buffer_set_enable_undo(buf, TRUE);
    gtk_text_buffer_set_text(buf, "int a = b;\nint c;\n", -1);
    /* Given first to last: applied last first, so the places hold */
    GPtrArray* edits = edits_new();
    g_ptr_array_add(edits, edit_new(0, 4, 0, 5, "alpha"));
    g_ptr_array_add(edits, edit_new(0, 8, 0, 9, "beta"));
    g_ptr_array_add(edits, edit_new(1, 4, 1, 5, "gamma"));
    g_assert_cmpuint(code_edits_apply_buffer(buf, edits, TRUE), ==, 3);
    gchar* t = text_of(buf);
    g_assert_cmpstr(t, ==, "int alpha = beta;\nint gamma;\n");
    g_free(t);
    /* One undo takes all back */
    g_assert_true(gtk_text_buffer_get_can_undo(buf));
    gtk_text_buffer_undo(buf);
    t = text_of(buf);
    g_assert_cmpstr(t, ==, "int a = b;\nint c;\n");
    g_free(t);
    g_ptr_array_unref(edits);

    /* UTF-16 columns: 𝄞 counts two, é one */
    gtk_text_buffer_set_text(buf, "𝄞é x\n", -1);
    edits = edits_new();
    g_ptr_array_add(edits, edit_new(0, 4, 0, 5, "y"));
    g_assert_cmpuint(code_edits_apply_buffer(buf, edits, FALSE), ==, 1);
    t = text_of(buf);
    g_assert_cmpstr(t, ==, "𝄞é y\n");
    g_free(t);
    g_ptr_array_unref(edits);

    /* Out of range: clamped to the line ends and the last line (an end line
     * past the buffer reads as empty, its column 0: "cd" goes) */
    gtk_text_buffer_set_text(buf, "ab\ncd", -1);
    edits = edits_new();
    g_ptr_array_add(edits, edit_new(1, 9, 7, 9, "!"));
    g_ptr_array_add(edits, edit_new(0, 1, 0, 1, NULL));
    g_assert_cmpuint(code_edits_apply_buffer(buf, edits, TRUE), ==, 2);
    t = text_of(buf);
    g_assert_cmpstr(t, ==, "ab\n!");
    g_free(t);
    g_ptr_array_unref(edits);
    g_assert_cmpuint(code_edits_apply_buffer(buf, NULL, TRUE), ==, 0);
    g_object_unref(buf);
}

static guint got_edits, got_files, got_failed;
static gint got_calls;

static void on_done(AppData* app, guint edits, guint files, guint failed, gpointer data) {
    (void)app;
    g_assert_cmpstr(data, ==, "data");
    got_edits = edits;
    got_files = files;
    got_failed = failed;
    got_calls++;
}

static void test_workspace(void) {
    if (no_display()) return;
    gchar* dir = g_dir_make_tmp("edits-test-XXXXXX", NULL);
    gchar* open_path = g_build_filename(dir, "open.c", NULL);
    gchar* disk_path = g_build_filename(dir, "disk.c", NULL);
    gchar* missing = g_build_filename(dir, "missing.c", NULL);
    g_file_set_contents(open_path, "on disk\n", -1, NULL);
    g_file_set_contents(disk_path, "int old;\nint old2;\n", -1, NULL);

    AppData* app = g_new0(AppData, 1);
    EditorTab* tab = g_new0(EditorTab, 1);
    tab->path = g_strdup(open_path);
    tab->buffer = gtk_text_buffer_new(NULL);
    gtk_text_buffer_set_text(tab->buffer, "in the tab\n", -1);
    app->editors = g_list_append(NULL, tab);

    /* Only the open tab: done at once */
    LspWorkspaceEdit* e = g_new0(LspWorkspaceEdit, 1);
    e->files = g_ptr_array_new_with_free_func((GDestroyNotify)lsp_file_edits_free);
    LspFileEdits* fe = g_new0(LspFileEdits, 1);
    fe->path = g_strdup(open_path);
    fe->edits = edits_new();
    g_ptr_array_add(fe->edits, edit_new(0, 0, 0, 2, "IN"));
    g_ptr_array_add(e->files, fe);
    got_calls = 0;
    code_edits_apply(app, e, TRUE, on_done, "data");
    g_assert_cmpint(got_calls, ==, 1);
    g_assert_cmpuint(got_edits, ==, 1);
    g_assert_cmpuint(got_files, ==, 1);
    g_assert_cmpuint(got_failed, ==, 0);
    gchar* t = text_of(tab->buffer);
    g_assert_cmpstr(t, ==, "IN the tab\n");
    g_free(t);

    /* A closed file and a missing one: on a worker */
    fe = g_new0(LspFileEdits, 1);
    fe->path = g_strdup(disk_path);
    fe->edits = edits_new();
    g_ptr_array_add(fe->edits, edit_new(0, 4, 0, 7, "new"));
    g_ptr_array_add(fe->edits, edit_new(1, 4, 1, 8, "new2"));
    g_ptr_array_add(e->files, fe);
    fe = g_new0(LspFileEdits, 1);
    fe->path = g_strdup(missing);
    fe->edits = edits_new();
    g_ptr_array_add(fe->edits, edit_new(0, 0, 0, 0, "x"));
    g_ptr_array_add(e->files, fe);
    fe = g_new0(LspFileEdits, 1); /* no edits: skipped */
    fe->path = g_strdup(disk_path);
    fe->edits = edits_new();
    g_ptr_array_add(e->files, fe);
    got_calls = 0;
    code_edits_apply(app, e, TRUE, on_done, "data");
    lsp_workspace_edit_free(e);
    g_assert_cmpint(got_calls, ==, 0);
    gint64 deadline = g_get_monotonic_time() + 10 * G_USEC_PER_SEC;
    while (got_calls == 0 && g_get_monotonic_time() < deadline) {
        if (!g_main_context_iteration(NULL, FALSE)) g_usleep(1000);
    }
    g_assert_cmpint(got_calls, ==, 1);
    g_assert_cmpuint(got_edits, ==, 3);
    g_assert_cmpuint(got_files, ==, 2);
    g_assert_cmpuint(got_failed, ==, 1);
    gchar* content = NULL;
    g_assert_true(g_file_get_contents(disk_path, &content, NULL, NULL));
    g_assert_cmpstr(content, ==, "int new;\nint new2;\n");
    g_free(content);
    g_assert_true(g_file_get_contents(open_path, &content, NULL, NULL));
    g_assert_cmpstr(content, ==, "on disk\n"); /* the tab was edited, not the file */
    g_free(content);
    g_assert_false(g_file_test(missing, G_FILE_TEST_EXISTS));
    t = text_of(tab->buffer);
    g_assert_cmpstr(t, ==, "IN the tab\n"); /* edited again */
    g_free(t);

    g_list_free(app->editors);
    g_object_unref(tab->buffer);
    g_free(tab->path);
    g_free(tab);
    g_free(app);
    g_remove(open_path);
    g_remove(disk_path);
    g_rmdir(dir);
    g_free(open_path);
    g_free(disk_path);
    g_free(missing);
    g_free(dir);
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/code_edits/line", test_line);
    g_test_add_func("/code_edits/buffer", test_buffer);
    g_test_add_func("/code_edits/workspace", test_workspace);
    return g_test_run();
}
