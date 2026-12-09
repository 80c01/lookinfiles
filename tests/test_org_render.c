/* Unit tests of org_render (rust/lookin/src/org/org_render.rs): headings
 * (TODO badge, priority, tags, done text dimmed), folding by hand and by
 * the global state, lists with checkboxes and the first link kept as the
 * line's target, planning lines, the title block, drawers, source blocks,
 * tables, a missing picture as a glyph with its label, the preview banner,
 * empty and NULL texts. No display needed. */
#include <string.h>
#include "markup/md_out.h"
#include "org/org_render.h"

static MdOut* render(const gchar* org, GHashTable* folded, gint global, GPtrArray** maps) {
    return org_render_parse(org, "/nonexistent/doc.org", FALSE, NULL, 0, folded, global, maps);
}

static gchar* range_text(const MdOut* out, gint start, gint end) {
    const gchar* a = g_utf8_offset_to_pointer(out->text->str, start);
    const gchar* b = g_utf8_offset_to_pointer(out->text->str, end);
    return g_strndup(a, b - a);
}

/* The text of the n-th span of tag (NULL: none) */
static gchar* span_text(const MdOut* out, const gchar* tag, gint n) {
    for (guint i = 0; i < out->spans->len; i++) {
        const MdSpan* s = &g_array_index(out->spans, MdSpan, i);
        if (strcmp(s->tag, tag) == 0 && n-- == 0) return range_text(out, s->start, s->end);
    }
    return NULL;
}

static void check_span(const MdOut* out, const gchar* tag, gint n, const gchar* expected) {
    gchar* t = span_text(out, tag, n);
    g_assert_cmpstr(t, ==, expected);
    g_free(t);
}

static gboolean has_span(const MdOut* out, const gchar* tag, const gchar* expected) {
    for (gint n = 0;; n++) {
        gchar* t = span_text(out, tag, n);
        if (t == NULL) return FALSE;
        gboolean same = strcmp(t, expected) == 0;
        g_free(t);
        if (same) return TRUE;
    }
}

static const OrgLineInfo* info(GPtrArray* maps, guint i) {
    g_assert_cmpuint(i, <, maps->len);
    return g_ptr_array_index(maps, i);
}

static void test_heading(void) {
    GPtrArray* maps = NULL;
    MdOut* out = render("* TODO [#A] Fix *it* :work:\n** DONE Old =code=\t:x:y:\n*** CANCELLED   [#B] Gone :not tags\n", NULL,
                        ORG_GLOBAL_SHOW_ALL, &maps);
    g_assert_cmpstr(out->text->str, ==,
                    "▼  TODO  [#A] Fix it  :work:\n▼  DONE  Old code\t:x  :y:\n▼  CANCELLED  [#B] Gone :not tags\n  \n");
    check_span(out, "org_todo", 0, " TODO ");
    check_span(out, "org_prio_a", 0, "[#A] ");
    check_span(out, "org_bold", 0, "it");
    check_span(out, "org_tag", 0, ":work:");
    check_span(out, "org_tag", 1, ":y:"); /* only the last tag: the scan stops at a colon */
    check_span(out, "org_h1", 0, "▼  TODO  [#A] Fix it  :work:");
    check_span(out, "org_done", 0, " DONE ");
    check_span(out, "org_code", 0, "code");
    check_span(out, "org_done_text", 0, "Old ");
    check_span(out, "org_cancelled", 0, " CANCELLED ");
    check_span(out, "org_prio_b", 0, "[#B] ");
    g_assert_true(has_span(out, "org_done_text", "Gone :not tags"));
    g_assert_cmpuint(maps->len, ==, 4);
    g_assert_cmpint(info(maps, 0)->heading_level, ==, 1);
    g_assert_cmpstr(info(maps, 0)->todo_state, ==, "TODO");
    g_assert_cmpint(info(maps, 1)->heading_level, ==, 2);
    g_assert_cmpint(info(maps, 1)->buffer_line, ==, 1);
    g_assert_cmpstr(info(maps, 2)->todo_state, ==, "CANCELLED");
    g_assert_cmpint(info(maps, 3)->heading_level, ==, 0);
    md_out_free(out);
    g_ptr_array_unref(maps);
}

static void test_fold(void) {
    const gchar* doc = "* A\nbody\n** B\ntext\n* C\n- item";
    GHashTable* folded = g_hash_table_new(g_direct_hash, g_direct_equal);
    g_hash_table_add(folded, GINT_TO_POINTER(0));
    GPtrArray* maps = NULL;
    MdOut* out = render(doc, folded, ORG_GLOBAL_SHOW_ALL, &maps);
    g_assert_cmpstr(out->text->str, ==, "▶ A ...\n▼ C\n  • item\n");
    check_span(out, "org_fold_cookie", 0, " ...");
    g_assert_cmpuint(maps->len, ==, 3);
    g_assert_cmpint(info(maps, 1)->file_line, ==, 4);
    g_assert_cmpint(info(maps, 2)->file_line, ==, 5);
    g_assert_cmpint(info(maps, 2)->buffer_line, ==, 2);
    md_out_free(out);
    g_ptr_array_unref(maps);

    g_hash_table_remove_all(folded);
    g_hash_table_add(folded, GINT_TO_POINTER(2));
    out = render(doc, folded, ORG_GLOBAL_SHOW_ALL, &maps);
    g_assert_cmpstr(out->text->str, ==, "▼ A\n  body\n▶ B ...\n▼ C\n  • item\n");
    md_out_free(out);
    g_ptr_array_unref(maps);

    out = render(doc, NULL, ORG_GLOBAL_OVERVIEW, &maps);
    g_assert_cmpstr(out->text->str, ==, "▶ A ...\n▶ C ...\n");
    md_out_free(out);
    g_ptr_array_unref(maps);
    out = render(doc, NULL, ORG_GLOBAL_CONTENTS, &maps);
    g_assert_cmpstr(out->text->str, ==, "▶ A ...\n▶ C ...\n");
    md_out_free(out);
    g_ptr_array_unref(maps);
    g_hash_table_unref(folded);
}

static void test_lists(void) {
    GPtrArray* maps = NULL;
    MdOut* out = render("- [X] done /it/\n  2) [-] part\n\t+ [x] low\n- [[http://x.org][X]] [[file:y.org]]\n3. [ ]plain", NULL,
                        ORG_GLOBAL_SHOW_ALL, &maps);
    g_assert_cmpstr(out->text->str, ==,
                    "  ☑ done it\n    ⊟ part\n   ☑ low\n  • X file:y.org\n  ☐ plain\n");
    check_span(out, "org_checkbox_checked", 0, "☑ ");
    check_span(out, "org_checkbox_checked", 1, "☑ ");
    check_span(out, "org_checkbox_partial", 0, "⊟ ");
    check_span(out, "org_checkbox_unchecked", 0, "☐ ");
    check_span(out, "org_italic", 0, "it");
    check_span(out, "org_done_text", 0, "done ");
    check_span(out, "org_done_text", 1, "it");
    check_span(out, "org_link", 0, "X");
    check_span(out, "org_link", 1, "file:y.org");
    g_assert_cmpuint(maps->len, ==, 5);
    g_assert_true(info(maps, 0)->is_checkbox);
    g_assert_true(info(maps, 0)->checkbox_done);
    g_assert_true(info(maps, 1)->is_checkbox);
    g_assert_false(info(maps, 1)->checkbox_done);
    g_assert_true(info(maps, 2)->checkbox_done);
    g_assert_false(info(maps, 3)->is_checkbox);
    g_assert_cmpstr(info(maps, 3)->link_target, ==, "http://x.org");
    g_assert_true(info(maps, 4)->is_checkbox);
    md_out_free(out);
    g_ptr_array_unref(maps);
}

static void test_planning(void) {
    GPtrArray* maps = NULL;
    MdOut* out = render("  SCHEDULED: <2026-10-28 Wed> DEADLINE:[2026-11-01]  \nCLOSED: <open é", NULL, ORG_GLOBAL_SHOW_ALL, &maps);
    g_assert_cmpstr(out->text->str, ==,
                    "    SCHEDULED: <2026-10-28 Wed>  DEADLINE: [2026-11-01]\n    CLOSED: <open é\n");
    check_span(out, "org_scheduled_label", 0, "SCHEDULED: ");
    check_span(out, "org_deadline_label", 0, "DEADLINE: ");
    check_span(out, "org_closed_label", 0, "CLOSED: ");
    check_span(out, "org_timestamp", 0, "<2026-10-28 Wed>");
    check_span(out, "org_inactive_ts", 0, "[2026-11-01]");
    g_assert_null(span_text(out, "org_timestamp", 1));
    g_assert_cmpuint(maps->len, ==, 0);
    md_out_free(out);
    g_ptr_array_unref(maps);
}

static void test_blocks(void) {
    GPtrArray* maps = NULL;
    MdOut* out = render("#+TITLE: The  Title \n#+author: Me\n#+DATE: today\n:PROPERTIES:\n:ID: 1\n:END:\n"
                        "#+begin_src c\nx *y* z\n#+END_SRC\n| a | b |\n|---+---|\n|=|\nSee <2026-01-02 Fri> and [[a][]]",
                        NULL, ORG_GLOBAL_SHOW_ALL, &maps);
    g_assert_cmpstr(out->text->str, ==,
                    "The  Title\nBy Me  •  today\n\n#+TITLE: The  Title\n#+author: Me\n#+DATE: today\n"
                    "  :PROPERTIES:\n  :ID: 1\n  :END:\n  #+begin_src c\nx *y* z\n  #+END_SRC\n\n"
                    "  | a | b |\n  |---+---|\n  |=|\n  See <2026-01-02 Fri> and a\n");
    check_span(out, "org_title", 0, "The  Title\n");
    check_span(out, "org_meta", 0, "By Me  •  today\n\n");
    check_span(out, "org_drawer", 0, "  :PROPERTIES:\n");
    check_span(out, "org_drawer", 2, "  :END:\n");
    check_span(out, "org_drawer", 3, "  |---+---|\n");
    check_span(out, "org_drawer", 4, "  |=|\n");
    check_span(out, "org_src_block", 0, "x *y* z\n");
    check_span(out, "org_table", 0, "  | a | b |\n");
    g_assert_null(span_text(out, "org_bold", 0));
    g_assert_cmpuint(maps->len, ==, 1);
    g_assert_cmpstr(info(maps, 0)->link_target, ==, "a");
    md_out_free(out);
    g_ptr_array_unref(maps);

    /* an author alone, a date alone, no title */
    out = render("#+AUTHOR: A\n#+TITLE: T", NULL, ORG_GLOBAL_SHOW_ALL, &maps);
    g_assert_true(g_str_has_prefix(out->text->str, "T\nBy A\n\n#+AUTHOR"));
    md_out_free(out);
    g_ptr_array_unref(maps);
    out = render("#+TITLE: T\n#+date: D", NULL, ORG_GLOBAL_SHOW_ALL, &maps);
    g_assert_true(g_str_has_prefix(out->text->str, "T\nBy D\n\n#+TITLE"));
    md_out_free(out);
    g_ptr_array_unref(maps);
    out = render("#+TITLE:  \n#+AUTHOR: A", NULL, ORG_GLOBAL_SHOW_ALL, &maps);
    g_assert_true(g_str_has_prefix(out->text->str, "#+TITLE:\n"));
    md_out_free(out);
    g_ptr_array_unref(maps);
}

static void test_picture_banner(void) {
    GPtrArray* maps = NULL;
    MdOut* out = org_render_parse("[[file:missing.png][Pic]]", "/nonexistent/doc.org", TRUE, "doc.org", 1234, NULL,
                                  ORG_GLOBAL_SHOW_ALL, &maps);
    g_assert_true(g_str_has_prefix(out->text->str, "  [ PREVIEW ] doc.org (1234 bytes total)  •  Org-mode\n\n  "));
    g_assert_true(g_str_has_suffix(out->text->str, "[Pic]\n"));
    g_assert_cmpuint(out->objects->len, ==, 1);
    g_assert_cmpint(g_array_index(out->objects, MdObject, 0).kind, ==, MD_OBJECT_GLYPH);
    g_assert_null(info(maps, 0)->link_target);
    md_out_free(out);
    g_ptr_array_unref(maps);

    out = org_render_parse("", NULL, TRUE, NULL, 5, NULL, ORG_GLOBAL_SHOW_ALL, &maps);
    g_assert_cmpstr(out->text->str, ==, "");
    g_assert_cmpuint(maps->len, ==, 0);
    md_out_free(out);
    g_ptr_array_unref(maps);
    out = org_render_parse(NULL, NULL, FALSE, NULL, 0, NULL, ORG_GLOBAL_SHOW_ALL, &maps);
    g_assert_cmpstr(out->text->str, ==, "");
    g_assert_nonnull(maps);
    md_out_free(out);
    g_ptr_array_unref(maps);
}

int main(int argc, char** argv) {
    g_test_init(&argc, &argv, NULL);
    g_test_add_func("/org_render/heading", test_heading);
    g_test_add_func("/org_render/fold", test_fold);
    g_test_add_func("/org_render/lists", test_lists);
    g_test_add_func("/org_render/planning", test_planning);
    g_test_add_func("/org_render/blocks", test_blocks);
    g_test_add_func("/org_render/picture_banner", test_picture_banner);
    return g_test_run();
}
