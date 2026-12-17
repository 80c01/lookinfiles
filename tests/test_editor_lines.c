/* Unit tests of editor_lines (rust/lookin/src/editor/editor_lines.rs):
 * comment toggling (by path or name, unknown comments, the cursor
 * following the text), moving lines up and down (stops at the ends, the
 * selection following), duplicating up and down, deleting (middle, last
 * lines, the whole text), each one undo step. Needs a display (GTK):
 * skipped without one. */
#include "editor/editor_lines.h"
#include "display_test.h"

static gchar* text_of(GtkTextBuffer* b) {
    GtkTextIter s, e;
    gtk_text_buffer_get_bounds(b, &s, &e);
    return gtk_text_buffer_get_text(b, &s, &e, TRUE);
}

static void check_text(GtkTextBuffer* b, const gchar* want) {
    gchar* t = text_of(b);
    g_assert_cmpstr(t, ==, want);
    g_free(t);
}

static gint cursor(GtkTextBuffer* b) {
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_mark(b, &it, gtk_text_buffer_get_insert(b));
    return gtk_text_iter_get_offset(&it);
}

static gint bound(GtkTextBuffer* b) {
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_mark(b, &it, gtk_text_buffer_get_selection_bound(b));
    return gtk_text_iter_get_offset(&it);
}

static void place(GtkTextBuffer* b, gint ins, gint sel) {
    GtkTextIter a, z;
    gtk_text_buffer_get_iter_at_offset(b, &a, ins);
    gtk_text_buffer_get_iter_at_offset(b, &z, sel);
    gtk_text_buffer_select_range(b, &a, &z);
}

static EditorTab* tab_new(const gchar* path, const gchar* name, const gchar* text) {
    EditorTab* tab = g_new0(EditorTab, 1);
    tab->path = g_strdup(path);
    tab->name = g_strdup(name);
    tab->buffer = gtk_text_buffer_new(NULL);
    gtk_text_buffer_set_text(tab->buffer, text, -1);
    return tab;
}

static void tab_free(EditorTab* tab) {
    g_object_unref(tab->buffer);
    g_free(tab->path);
    g_free(tab->name);
    g_free(tab);
}

static void test_comment(void) {
    if (no_display()) return;
    EditorTab* tab = tab_new("/p/main.c", "main.c", "int a;\n  int b;\nint c;\n");
    GtkTextBuffer* b = tab->buffer;
    place(b, 3, 3); /* in "int a;" */
    g_assert_true(editor_lines_toggle_comment(tab));
    check_text(b, "// int a;\n  int b;\nint c;\n");
    g_assert_cmpint(cursor(b), ==, 6); /* follows the text */
    g_assert_true(gtk_text_buffer_get_can_undo(b));
    gtk_text_buffer_undo(b);
    check_text(b, "int a;\n  int b;\nint c;\n");
    /* Two lines, the selection ending at a line start leaves that line out */
    place(b, 0, 16);
    g_assert_true(editor_lines_toggle_comment(tab));
    check_text(b, "// int a;\n//   int b;\nint c;\n");
    g_assert_cmpint(cursor(b), ==, 0); /* at a line start: stays */
    /* All commented: uncommented */
    place(b, 0, 22);
    g_assert_true(editor_lines_toggle_comment(tab));
    check_text(b, "int a;\n  int b;\nint c;\n");
    tab_free(tab);
    /* By name when there is no path; unknown comments: FALSE */
    tab = tab_new(NULL, "x.py", "a = 1\n");
    place(tab->buffer, 0, 0);
    g_assert_true(editor_lines_toggle_comment(tab));
    check_text(tab->buffer, "# a = 1\n");
    tab_free(tab);
    tab = tab_new("/p/notes.txt", "notes.txt", "words\n");
    g_assert_false(editor_lines_toggle_comment(tab));
    check_text(tab->buffer, "words\n");
    g_assert_false(gtk_text_buffer_get_can_undo(tab->buffer));
    tab_free(tab);
    g_assert_false(editor_lines_toggle_comment(NULL));
    /* The path decides over the name */
    tab = tab_new("/p/tool.py", "main.c", "a = 1\n");
    place(tab->buffer, 0, 0);
    g_assert_true(editor_lines_toggle_comment(tab));
    check_text(tab->buffer, "# a = 1\n");
    tab_free(tab);
    /* Nothing to change (blank lines): no edit, no undo step */
    tab = tab_new("/p/main.c", "main.c", "  \n\t\nx;\n");
    place(tab->buffer, 1, 4);
    g_assert_true(editor_lines_toggle_comment(tab));
    check_text(tab->buffer, "  \n\t\nx;\n");
    g_assert_false(gtk_text_buffer_get_can_undo(tab->buffer));
    tab_free(tab);
    /* Both ends inside their lines: both follow the text */
    tab = tab_new("/p/main.c", "main.c", "int a;\nint b;\n");
    place(tab->buffer, 2, 9); /* "in|t a;" to "in|t b;" */
    g_assert_true(editor_lines_toggle_comment(tab));
    check_text(tab->buffer, "// int a;\n// int b;\n");
    g_assert_cmpint(cursor(tab->buffer), ==, 5);
    g_assert_cmpint(bound(tab->buffer), ==, 15);
    tab_free(tab);
}

static void test_move(void) {
    if (no_display()) return;
    EditorTab* tab = tab_new("/p/a.txt", "a.txt", "one\ntwo\nthree");
    GtkTextBuffer* b = tab->buffer;
    place(b, 5, 5); /* "t|wo" */
    g_assert_false(editor_lines_move(tab, 0));
    g_assert_true(editor_lines_move(tab, -1));
    check_text(b, "two\none\nthree");
    g_assert_cmpint(cursor(b), ==, 1);
    g_assert_false(editor_lines_move(tab, -1)); /* at the top */
    g_assert_true(editor_lines_move(tab, 1));
    g_assert_true(editor_lines_move(tab, 1));
    check_text(b, "one\nthree\ntwo");
    g_assert_cmpint(cursor(b), ==, 11);
    g_assert_false(editor_lines_move(tab, 1)); /* at the bottom */
    /* A selection of two lines moves as one, the selection with it */
    place(b, 0, 6);
    g_assert_true(editor_lines_move(tab, 1));
    check_text(b, "two\none\nthree");
    g_assert_cmpint(cursor(b), ==, 4);
    g_assert_cmpint(bound(b), ==, 10);
    gtk_text_buffer_undo(b);
    check_text(b, "one\nthree\ntwo");
    tab_free(tab);
}

static void test_duplicate(void) {
    if (no_display()) return;
    EditorTab* tab = tab_new("/p/a.txt", "a.txt", "ab\ncd\n");
    GtkTextBuffer* b = tab->buffer;
    place(b, 1, 1);
    editor_lines_duplicate(tab, 1);
    check_text(b, "ab\nab\ncd\n");
    g_assert_cmpint(cursor(b), ==, 4); /* the lower copy */
    editor_lines_duplicate(tab, -1);
    check_text(b, "ab\nab\nab\ncd\n");
    g_assert_cmpint(cursor(b), ==, 4); /* stays on the upper copy */
    place(b, 6, 11);
    editor_lines_duplicate(tab, 1);
    check_text(b, "ab\nab\nab\ncd\nab\ncd\n");
    g_assert_cmpint(cursor(b), ==, 12);
    g_assert_cmpint(bound(b), ==, 17);
    editor_lines_duplicate(NULL, 1);
    tab_free(tab);
}

static void test_delete(void) {
    if (no_display()) return;
    EditorTab* tab = tab_new("/p/a.txt", "a.txt", "alpha\nbeta\ngamma");
    GtkTextBuffer* b = tab->buffer;
    place(b, 8, 8); /* "be|ta" */
    editor_lines_delete(tab);
    check_text(b, "alpha\ngamma");
    g_assert_cmpint(cursor(b), ==, 8); /* column 2 of the next line */
    place(b, 10, 10); /* the last line */
    editor_lines_delete(tab);
    check_text(b, "alpha");
    g_assert_cmpint(cursor(b), ==, 4);
    editor_lines_delete(tab);
    check_text(b, "");
    gtk_text_buffer_undo(b);
    check_text(b, "alpha");
    editor_lines_delete(NULL);
    tab_free(tab);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/editor_lines/comment", test_comment);
    g_test_add_func("/editor_lines/move", test_move);
    g_test_add_func("/editor_lines/duplicate", test_duplicate);
    g_test_add_func("/editor_lines/delete", test_delete);
    return g_test_run();
}
