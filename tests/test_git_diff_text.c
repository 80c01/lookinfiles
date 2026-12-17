/* Unit tests of git_diff_text (rust/lookin/src/git/git_diff_text.rs): a
 * text cut after its lines with the note of how many are left out (a last
 * line without a line break counted, nothing cut when it fits, NULL), and
 * a patch laid out with the tags of its lines (the +/- lines of a commit
 * message plain, the tags made once). Needs a display for the text buffer:
 * skipped without one. */
#include "git/git_diff_text.h"
#include "display_test.h"

static void test_cut(void) {
    g_assert_null(git_diff_text_cut(NULL, 3));
    gchar* t = git_diff_text_cut(g_strdup("a\nb\nc\n"), 3);
    g_assert_cmpstr(t, ==, "a\nb\nc\n");
    g_free(t);
    t = git_diff_text_cut(g_strdup("a\nb"), 5);
    g_assert_cmpstr(t, ==, "a\nb");
    g_free(t);
    t = git_diff_text_cut(g_strdup("a\nb\nc\nd\n"), 2);
    g_assert_cmpstr(t, ==, "a\nb\n\n… 2 more lines not shown\n");
    g_free(t);
    t = git_diff_text_cut(g_strdup("a\nb\nc"), 2);
    g_assert_cmpstr(t, ==, "a\nb\n\n… 1 more line not shown\n");
    g_free(t);
    t = git_diff_text_cut(g_strdup("a\nb\nc\nd"), 2);
    g_assert_cmpstr(t, ==, "a\nb\n\n… 1 more line not shown\n"); /* the last line without break: not counted */
    g_free(t);
    t = git_diff_text_cut(g_strdup("x\n"), 0);
    g_assert_cmpstr(t, ==, "\n… 1 more line not shown\n");
    g_free(t);
    t = git_diff_text_cut(g_strdup(""), 0);
    g_assert_cmpstr(t, ==, "");
    g_free(t);
}

/* The name of the tag on line n ("" for none) */
static gchar* tag_of_line(GtkTextBuffer* buf, gint n) {
    GtkTextIter it;
    gtk_text_buffer_get_iter_at_line(buf, &it, n);
    GSList* tags = gtk_text_iter_get_tags(&it);
    gchar* name = NULL;
    if (tags != NULL) g_object_get(tags->data, "name", &name, NULL);
    g_assert_true(tags == NULL || tags->next == NULL);
    g_slist_free(tags);
    return name != NULL ? name : g_strdup("");
}

static void test_show(void) {
    if (no_display()) return;
    GtkTextBuffer* buf = gtk_text_buffer_new(NULL);
    const gchar* patch = "commit 123\nAuthor: Ann\nDate:   today\n\n    +not added\n -x\n"
                         "diff --git a/f b/f\nindex 1..2\n--- a/f\n+++ b/f\n@@ -1 +1 @@\n+new\n-old\n same";
    git_diff_text_show(buf, patch);
    static const gchar* const WANT[] = {"diff_header", "diff_header", "diff_header", "", "", "", "diff_dim",
                                        "diff_dim", "diff_dim", "diff_dim", "diff_hunk", "diff_add", "diff_del", ""};
    for (gsize i = 0; i < G_N_ELEMENTS(WANT); i++) {
        gchar* tag = tag_of_line(buf, (gint)i);
        g_assert_cmpstr(tag, ==, WANT[i]);
        g_free(tag);
    }
    GtkTextIter start, end;
    gtk_text_buffer_get_bounds(buf, &start, &end);
    gchar* text = gtk_text_buffer_get_text(buf, &start, &end, FALSE);
    gchar* want = g_strconcat(patch, "\n", NULL);
    g_assert_cmpstr(text, ==, want);
    g_free(want);
    g_free(text);
    GtkTextTagTable* table = gtk_text_buffer_get_tag_table(buf);
    g_assert_cmpint(gtk_text_tag_table_get_size(table), ==, 5);
    gint weight = 0;
    g_object_get(gtk_text_tag_table_lookup(table, "diff_header"), "weight", &weight, NULL);
    g_assert_cmpint(weight, ==, PANGO_WEIGHT_BOLD);
    /* Again: the same tags, the text replaced */
    git_diff_text_show(buf, "+x");
    g_assert_cmpint(gtk_text_tag_table_get_size(table), ==, 5);
    g_assert_cmpint(gtk_text_buffer_get_char_count(buf), ==, 3);
    gchar* tag = tag_of_line(buf, 0);
    g_assert_cmpstr(tag, ==, ""); /* no diff yet: plain */
    g_free(tag);
    git_diff_text_show(buf, NULL);
    g_assert_cmpint(gtk_text_buffer_get_char_count(buf), ==, 0);
    git_diff_text_show(buf, "x");
    git_diff_text_show(buf, "");
    g_assert_cmpint(gtk_text_buffer_get_char_count(buf), ==, 0);
    g_object_unref(buf);
}

int main(int argc, char** argv) {
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/git_diff_text/cut", test_cut);
    g_test_add_func("/git_diff_text/show", test_show);
    return g_test_run();
}
