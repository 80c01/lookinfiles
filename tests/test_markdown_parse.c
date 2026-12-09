/* Unit tests of markdown_parse (rust/lookin/src/markup/markdown_parse.rs),
 * beside tests/test_md_out.c: lists (bullets by level, ordered, tasks,
 * continuation lines and paragraphs), GitHub alerts, fences (labels of
 * diagram sources, math and katex fences, closing fences), setext headings
 * and the rule under h1 / h2 only, rules, the gap of blank lines, emphasis
 * edge cases (snake_case, escapes, empty), prices that are not math, a
 * NULL text. No display needed. */
#include <string.h>
#include "markup/md_out.h"
#include "markup/markdown_parse.h"

static MdOut* parse(const gchar* md) {
    return markdown_parse(md, NULL, FALSE, NULL, 0, TRUE);
}

static gchar* range_text(const MdOut* out, gint start, gint end) {
    const gchar* a = g_utf8_offset_to_pointer(out->text->str, start);
    const gchar* b = g_utf8_offset_to_pointer(out->text->str, end);
    return g_strndup(a, b - a);
}

/* The text of the first span of tag (NULL: none) */
static gchar* span_text(const MdOut* out, const gchar* tag) {
    for (guint i = 0; i < out->spans->len; i++) {
        const MdSpan* s = &g_array_index(out->spans, MdSpan, i);
        if (strcmp(s->tag, tag) == 0) return range_text(out, s->start, s->end);
    }
    return NULL;
}

static gint count_spans(const MdOut* out, const gchar* tag) {
    gint n = 0;
    for (guint i = 0; i < out->spans->len; i++) n += strcmp(g_array_index(out->spans, MdSpan, i).tag, tag) == 0;
    return n;
}

static void check_span(const MdOut* out, const gchar* tag, const gchar* expected) {
    gchar* t = span_text(out, tag);
    g_assert_cmpstr(t, ==, expected);
    g_free(t);
}

static void test_lists(void) {
    MdOut* out = parse("- one\n  - two\n    - three\n1. first\n2) second\n- [ ] todo\n- [x] done\n- [/] doing\n");
    g_assert_cmpstr(out->text->str, ==,
                    "●\tone\n○\ttwo\n■\tthree\n1.\tfirst\n2)\tsecond\n☐\ttodo\n☑\tdone\n◧\tdoing\n\n"); /* the last blank line: a gap */
    check_span(out, "md_li_ul_d0", "●\tone");
    check_span(out, "md_li_ul_d1", "○\ttwo");
    check_span(out, "md_li_ul_d2", "■\tthree");
    check_span(out, "md_li_ol_d0", "1.\tfirst");
    check_span(out, "md_list_task_done", "☑\t");
    check_span(out, "md_list_task_running", "◧\t");
    check_span(out, "md_list_task_todo", "☐\t");
    g_assert_cmpint(count_spans(out, "md_list_disc"), ==, 3);
    md_out_free(out);

    /* Continuation lines join the item; a paragraph after a blank line is aligned with it */
    out = parse("- item\n  wrapped *on*\nlazy\n\n  more text\n");
    g_assert_true(g_str_has_prefix(out->text->str, "●\titem wrapped on lazy\n"));
    check_span(out, "md_italic", "on");
    gchar* p = span_text(out, "md_li_p_ul_d0");
    g_assert_nonnull(p);
    g_assert_true(strstr(p, "more text") != NULL);
    g_free(p);
    md_out_free(out);
}

static void test_alerts(void) {
    MdOut* out = parse("> [!WARNING]\n> Be careful\n\n> plain quote\n");
    check_span(out, "md_alert_warning", "▌ ");
    g_assert_true(strstr(out->text->str, "Warning") != NULL);
    g_assert_true(strstr(out->text->str, "Be careful") != NULL);
    g_assert_cmpint(count_spans(out, "md_quote_bar"), ==, 1);
    g_assert_cmpint(count_spans(out, "md_quote"), ==, 3);
    md_out_free(out);
}

static void test_fences(void) {
    MdOut* out = parse("```mermaid\ngraph A\n```\n````\n```\nin\n````\n");
    check_span(out, "md_code_label", "Mermaid diagram (source)\n");
    g_assert_cmpint(count_spans(out, "md_code_block"), ==, 2);
    g_assert_true(strstr(out->text->str, "```\nin\n") != NULL);
    guint codes = 0;
    for (guint i = 0; i < out->objects->len; i++) codes += g_array_index(out->objects, MdObject, i).kind == MD_OBJECT_CODE;
    g_assert_cmpuint(codes, ==, 2);
    md_out_free(out);

    out = parse("```math\nx^2\n```\n```KaTeX\n\\frac12\n```\n```mathx\ny\n```\n");
    guint maths = 0;
    for (guint i = 0; i < out->objects->len; i++) maths += g_array_index(out->objects, MdObject, i).kind == MD_OBJECT_MATH;
    g_assert_cmpuint(maths, ==, 2);
    g_assert_cmpint(count_spans(out, "md_code_block"), ==, 1);
    md_out_free(out);

    /* An unclosed fence takes the rest */
    out = parse("```\na\nb");
    check_span(out, "md_code_block", "a\nb\n");
    md_out_free(out);
}

static void test_headings(void) {
    MdOut* out = parse("Title\n===\nSub\n--\n### Three ###\n####### seven\n");
    check_span(out, "md_h1", "Title\n");
    check_span(out, "md_h2", "Sub\n");
    check_span(out, "md_h3", "Three\n");
    g_assert_cmpint(count_spans(out, "md_rule"), ==, 2);
    g_assert_true(strstr(out->text->str, "####### seven") != NULL);
    md_out_free(out);

    out = parse("a\n\n\n\n***\nb\n");
    g_assert_cmpint(count_spans(out, "md_hr"), ==, 1);
    /* one gap for the blank lines, two around the rule, one for the empty last line */
    g_assert_cmpint(count_spans(out, "md_gap"), ==, 4);
    md_out_free(out);
}

static void test_inline(void) {
    MdOut* out = parse("snake_case_name and \\*not\\* and ** and $5 to $10");
    g_assert_null(span_text(out, "md_italic"));
    g_assert_cmpstr(out->text->str, ==, "snake_case_name and *not* and ** and $5 to $10\n");
    g_assert_cmpuint(out->objects->len, ==, 0);
    md_out_free(out);

    /* Inside a word, after another underscore: no emphasis */
    out = parse("x__y_ end");
    g_assert_null(span_text(out, "md_italic"));
    md_out_free(out);

    /* A formula; a closing dollar needs no space before it and no digit after */
    out = parse("$x$ and $a $b$2 c$\n");
    g_assert_cmpuint(out->objects->len, ==, 2);
    g_assert_cmpstr(g_array_index(out->objects, MdObject, 0).text, ==, "x");
    g_assert_cmpstr(g_array_index(out->objects, MdObject, 1).text, ==, "a $b$2 c");
    md_out_free(out);

    out = parse("[a [nested] label](http://x \"t\") and <https://auto>\n");
    g_assert_cmpuint(out->links->len, ==, 2);
    g_assert_cmpstr(g_array_index(out->links, MdLinkSpan, 0).url, ==, "http://x");
    g_assert_cmpstr(g_array_index(out->links, MdLinkSpan, 1).url, ==, "https://auto");
    md_out_free(out);

    out = parse(NULL);
    g_assert_cmpint(out->n_chars, ==, 0);
    md_out_free(out);
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_setenv("LANGUAGE", "C", TRUE);
    g_test_add_func("/markdown_parse/lists", test_lists);
    g_test_add_func("/markdown_parse/alerts", test_alerts);
    g_test_add_func("/markdown_parse/fences", test_fences);
    g_test_add_func("/markdown_parse/headings", test_headings);
    g_test_add_func("/markdown_parse/inline", test_inline);
    return g_test_run();
}
