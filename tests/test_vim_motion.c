/* Unit tests for src/vim/vim_motion (motions on GtkTextIter; the text
 * objects are tested in test_vim_regex.c). Texts mark the cursor with '|'. */
#include "vim/vim_motion.h"

#include <string.h>

static GtkTextBuffer* buffer_with(const gchar* text, GtkTextIter* at) {
    GtkTextBuffer* buf = gtk_text_buffer_new(NULL);
    const gchar* bar = strchr(text, '|');
    GString* s = g_string_new(text);
    gint cur = bar != NULL ? (gint)g_utf8_pointer_to_offset(text, bar) : 0;
    if (bar != NULL) g_string_erase(s, bar - text, 1);
    gtk_text_buffer_set_text(buf, s->str, -1);
    g_string_free(s, TRUE);
    gtk_text_buffer_get_iter_at_offset(buf, at, cur);
    return buf;
}

typedef enum { W_FWD, W_FWD_OP, W_END, W_BACK, W_END_BACK, FIND, MATCH, UNMATCHED, PARA, SENT } Kind;

/* Offset after the motion, -1 when it fails */
static gint move(const gchar* text, Kind kind, gint count, gboolean flag, gunichar c) {
    GtkTextIter it;
    GtkTextBuffer* buf = buffer_with(text, &it);
    gboolean ok = FALSE;
    switch (kind) {
        case W_FWD: ok = vim_motion_word_forward(&it, count, flag, FALSE); break;
        case W_FWD_OP: ok = vim_motion_word_forward(&it, count, flag, TRUE); break;
        case W_END: ok = vim_motion_word_end(&it, count, flag); break;
        case W_BACK: ok = vim_motion_word_backward(&it, count, flag); break;
        case W_END_BACK: ok = vim_motion_word_end_backward(&it, count, flag); break;
        case FIND: ok = vim_motion_find_char(&it, c, count, flag, FALSE, FALSE); break;
        case MATCH: ok = vim_motion_match_pair(&it); break;
        case UNMATCHED: ok = vim_motion_unmatched(&it, c, count); break;
        case PARA: ok = vim_motion_paragraph(&it, count, flag); break;
        case SENT: ok = vim_motion_sentence(&it, count, flag); break;
    }
    gint off = ok ? gtk_text_iter_get_offset(&it) : -1;
    g_object_unref(buf);
    return off;
}

static void test_char_class(void) {
    g_assert_cmpint(vim_char_class(' ', FALSE), ==, 0);
    g_assert_cmpint(vim_char_class(0xA0, FALSE), ==, 0);
    g_assert_cmpint(vim_char_class('\n', TRUE), ==, 0);
    g_assert_cmpint(vim_char_class('a', FALSE), ==, 2);
    g_assert_cmpint(vim_char_class('_', FALSE), ==, 2);
    g_assert_cmpint(vim_char_class('.', FALSE), ==, 1);
    g_assert_cmpint(vim_char_class('.', TRUE), ==, 2);
    g_assert_cmpint(vim_char_class(0x65E5, FALSE), ==, 2); /* 日 */
    g_assert_cmpint(vim_char_class(0x3002, FALSE), ==, 1); /* 。 */
}

static void test_vcol(void) {
    GtkTextIter it;
    GtkTextBuffer* buf = buffer_with("\tab日|c", &it);
    g_assert_cmpint(vim_iter_vcol(&it, 8), ==, 12);
    g_assert_cmpint(vim_iter_vcol(&it, 0), ==, 12);
    g_assert_cmpint(vim_iter_vcol(&it, 4), ==, 8);
    g_assert_cmpint(vim_iter_vcol_end(&it, 4), ==, 9);
    gtk_text_iter_set_line_offset(&it, 3);
    g_assert_cmpint(vim_iter_vcol_end(&it, 4), ==, 8); /* wide */
    vim_iter_set_vcol(&it, 7, 4);
    g_assert_cmpint(gtk_text_iter_get_line_offset(&it), ==, 3);
    vim_iter_set_vcol(&it, 2, 4);
    g_assert_cmpint(gtk_text_iter_get_line_offset(&it), ==, 0);
    vim_iter_set_vcol(&it, 99, 4);
    g_assert_true(vim_iter_at_line_end(&it));
    g_assert_cmpint(vim_iter_vcol_end(&it, 4), ==, 10);
    g_object_unref(buf);
}

static void test_lines(void) {
    GtkTextIter it;
    GtkTextBuffer* buf = buffer_with("  \tx|y\n\n \t\nab", &it);
    g_assert_false(vim_line_is_empty(buf, 0));
    g_assert_true(vim_line_is_empty(buf, 1));
    g_assert_true(vim_line_is_blank(buf, 2));
    g_assert_false(vim_line_is_empty(buf, 2));
    g_assert_cmpint(vim_line_indent(buf, 0, 4), ==, 4);
    g_assert_cmpint(vim_line_indent(buf, 3, 4), ==, 0);
    GtkTextIter p = it;
    vim_iter_first_nonblank(&p);
    g_assert_cmpint(gtk_text_iter_get_offset(&p), ==, 3);
    vim_iter_line_end(&p);
    g_assert_cmpint(gtk_text_iter_get_offset(&p), ==, 5);
    vim_iter_clamp_normal(&p);
    g_assert_cmpint(gtk_text_iter_get_offset(&p), ==, 4);
    vim_iter_line_start(&p);
    g_assert_cmpint(gtk_text_iter_get_offset(&p), ==, 0);
    gtk_text_buffer_get_iter_at_line(buf, &p, 1);
    vim_iter_clamp_normal(&p); /* empty line: stays */
    g_assert_cmpint(gtk_text_iter_get_offset(&p), ==, 6);
    g_object_unref(buf);
}

static void test_words(void) {
    g_assert_cmpint(move("|foo.bar baz", W_FWD, 1, FALSE, 0), ==, 3);
    g_assert_cmpint(move("|foo.bar baz", W_FWD, 1, TRUE, 0), ==, 8);
    g_assert_cmpint(move("|foo.bar baz", W_FWD, 3, FALSE, 0), ==, 8);
    g_assert_cmpint(move("fo|o\n\nbar", W_FWD, 1, FALSE, 0), ==, 4); /* stops on the empty line */
    g_assert_cmpint(move("fo|o  \nbar", W_FWD_OP, 1, FALSE, 0), ==, 5); /* dw keeps the newline */
    g_assert_cmpint(move("fo|o  \nbar", W_FWD, 1, FALSE, 0), ==, 6);
    g_assert_cmpint(move("fo|o\nbar baz", W_FWD_OP, 2, FALSE, 0), ==, 8); /* only the last word keeps it */
    g_assert_cmpint(move("foo ba|r", W_FWD, 1, FALSE, 0), ==, 7);
    g_assert_cmpint(move("foo bar|", W_FWD, 1, FALSE, 0), ==, -1);
    g_assert_cmpint(move("|foo bar", W_END, 1, FALSE, 0), ==, 2);
    g_assert_cmpint(move("fo|o bar", W_END, 1, FALSE, 0), ==, 6);
    g_assert_cmpint(move("|a.b c", W_END, 1, TRUE, 0), ==, 2);
    g_assert_cmpint(move("foo ba|r", W_END, 1, FALSE, 0), ==, -1);
    g_assert_cmpint(move("foo b|ar", W_BACK, 1, FALSE, 0), ==, 4);
    g_assert_cmpint(move("foo |bar", W_BACK, 1, FALSE, 0), ==, 0);
    g_assert_cmpint(move("a.b |c", W_BACK, 1, TRUE, 0), ==, 0);
    g_assert_cmpint(move("foo\n\n|bar", W_BACK, 1, FALSE, 0), ==, 4); /* the empty line */
    g_assert_cmpint(move("|foo", W_BACK, 1, FALSE, 0), ==, -1);
    g_assert_cmpint(move("foo b|ar", W_END_BACK, 1, FALSE, 0), ==, 2);
    g_assert_cmpint(move("foo bar b|az", W_END_BACK, 2, FALSE, 0), ==, 2);
    g_assert_cmpint(move("f|oo", W_END_BACK, 1, FALSE, 0), ==, -1);
}

static void test_find(void) {
    g_assert_cmpint(move("|a b a b", FIND, 1, TRUE, 'b'), ==, 2);
    g_assert_cmpint(move("|a b a b", FIND, 2, TRUE, 'b'), ==, 6);
    g_assert_cmpint(move("|a b a b", FIND, 3, TRUE, 'b'), ==, -1);
    g_assert_cmpint(move("|a b\nb", FIND, 2, TRUE, 'b'), ==, -1);
    g_assert_cmpint(move("a b a |b", FIND, 1, FALSE, 'a'), ==, 4);
    GtkTextIter it;
    GtkTextBuffer* buf = buffer_with("|a b a b", &it);
    g_assert_true(vim_motion_find_char(&it, 'b', 1, TRUE, TRUE, FALSE));
    g_assert_cmpint(gtk_text_iter_get_offset(&it), ==, 1); /* t stops before */
    g_assert_true(vim_motion_find_char(&it, 'b', 1, TRUE, TRUE, TRUE));
    g_assert_cmpint(gtk_text_iter_get_offset(&it), ==, 5); /* ; skips the adjacent one */
    g_assert_true(vim_motion_find_char(&it, 'a', 1, FALSE, TRUE, FALSE));
    g_assert_cmpint(gtk_text_iter_get_offset(&it), ==, 5); /* T stops after */
    g_object_unref(buf);
}

static void test_brackets(void) {
    g_assert_cmpint(move("|x (a [b] c) d", MATCH, 1, FALSE, 0), ==, 10);
    g_assert_cmpint(move("x (a [b] c|) d", MATCH, 1, FALSE, 0), ==, 2);
    g_assert_cmpint(move("x (a [|b] c) d", MATCH, 1, FALSE, 0), ==, 5);
    g_assert_cmpint(move("|x (a", MATCH, 1, FALSE, 0), ==, -1);
    g_assert_cmpint(move("no |brackets", MATCH, 1, FALSE, 0), ==, -1);
    g_assert_cmpint(move("{ ( |a ) }", UNMATCHED, 1, FALSE, '('), ==, 2);
    g_assert_cmpint(move("{ ( |a ) }", UNMATCHED, 1, FALSE, '}'), ==, 8);
    g_assert_cmpint(move("( ( |a ) )", UNMATCHED, 2, FALSE, ')'), ==, 8);
    g_assert_cmpint(move("( ( |a ) )", UNMATCHED, 5, FALSE, ')'), ==, 8); /* as far as it goes */
    g_assert_cmpint(move("|a ) )", UNMATCHED, 1, FALSE, '('), ==, -1);
    g_assert_cmpint(move("|a", UNMATCHED, 1, FALSE, 'x'), ==, -1);
}

static void test_paragraphs_sentences(void) {
    g_assert_cmpint(move("|a\nb\n\nc\n\nd", PARA, 1, TRUE, 0), ==, 4);
    g_assert_cmpint(move("|a\nb\n\nc\n\nd", PARA, 2, TRUE, 0), ==, 7);
    g_assert_cmpint(move("|a\nb\n\nc\n\nd", PARA, 3, TRUE, 0), ==, 9); /* the end */
    g_assert_cmpint(move("a\nb\n\nc\n\n|d", PARA, 1, FALSE, 0), ==, 7);
    g_assert_cmpint(move("a\n|b", PARA, 1, FALSE, 0), ==, 0);
    g_assert_cmpint(move("|a", PARA, 1, FALSE, 0), ==, -1);
    g_assert_cmpint(move("|One. Two! Three", SENT, 1, TRUE, 0), ==, 5);
    g_assert_cmpint(move("|One. Two! Three", SENT, 2, TRUE, 0), ==, 10);
    g_assert_cmpint(move("|(One.) Two", SENT, 1, TRUE, 0), ==, 7);
    g_assert_cmpint(move("|One.\" Two", SENT, 1, TRUE, 0), ==, 6);
    g_assert_cmpint(move("|One.' Two", SENT, 1, TRUE, 0), ==, 6);
    g_assert_cmpint(move("|a.b c", SENT, 1, TRUE, 0), ==, 5); /* no space after the dot */
    g_assert_cmpint(move("One. Two. Thr|ee", SENT, 1, FALSE, 0), ==, 10);
    g_assert_cmpint(move("One.\n\n|Two", SENT, 1, FALSE, 0), ==, 5);
    g_assert_cmpint(move("|One", SENT, 1, FALSE, 0), ==, -1);
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/vim_motion/char_class", test_char_class);
    g_test_add_func("/vim_motion/vcol", test_vcol);
    g_test_add_func("/vim_motion/lines", test_lines);
    g_test_add_func("/vim_motion/words", test_words);
    g_test_add_func("/vim_motion/find", test_find);
    g_test_add_func("/vim_motion/brackets", test_brackets);
    g_test_add_func("/vim_motion/paragraphs_sentences", test_paragraphs_sentences);
    return g_test_run();
}
