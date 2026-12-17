/* Differential test: old C org_doc (c_*, git show <port>~1) vs the Rust port.
 * usage: run <iterations> <seed>. Random Org documents (headings with TODO
 * keywords, priorities and tags, planning lines with repeaters, drawers,
 * clocks, lists, links, blocks, #+TODO / #+STARTUP / #+TAGS lines, UTF-8),
 * then the same random commands on a C and a Rust copy: every line, the
 * cursor, the result, the message and the swap compared after each; and
 * the queries (headings, folds, tags, links, columns, the configuration).
 * org_list.c stays C: both sides share it. */
#include "org/org_doc.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

/* The old C calls the org_list.c functions by their renamed names */
gboolean c_org_item_parse(const gchar* line, OrgItem* it) { return org_item_parse(line, it); }
gboolean c_org_update_statistics(GPtrArray* lines, const OrgTodoConfig* cfg) { return org_update_statistics(lines, cfg); }

GPtrArray* c_org_lines_new(const gchar* text);
gchar* c_org_lines_join(GPtrArray* lines);
const gchar* c_org_line(GPtrArray* lines, gint i);
gint c_org_utf8_width(const gchar* s);
gint c_org_col_to_byte(const gchar* s, gint col);
gint c_org_byte_to_col(const gchar* s, gint byte);
OrgStartupVisibility c_org_startup_visibility(GPtrArray* lines);
OrgTodoConfig* c_org_todo_config_new(GPtrArray* lines);
void c_org_todo_config_free(OrgTodoConfig* cfg);
gboolean c_org_todo_is_keyword(const OrgTodoConfig* cfg, const gchar* word);
gboolean c_org_todo_is_done(const OrgTodoConfig* cfg, const gchar* word);
gint c_org_heading_level(const gchar* line);
gboolean c_org_heading_parse(const gchar* line, const OrgTodoConfig* cfg, OrgHeading* h);
void c_org_heading_clear(OrgHeading* h);
gchar* c_org_heading_build(const OrgHeading* h);
gint c_org_heading_at(GPtrArray* lines, gint line);
gint c_org_heading_parent(GPtrArray* lines, gint h);
gint c_org_subtree_end(GPtrArray* lines, gint h);
gint c_org_entry_end(GPtrArray* lines, gint h);
gint c_org_heading_next(GPtrArray* lines, gint line, gint dir, gboolean same_level);
gint c_org_heading_find_title(GPtrArray* lines, const OrgTodoConfig* cfg, const gchar* title);
OrgFoldKind c_org_fold_kind(GPtrArray* lines, gint line, gint* last);
gboolean c_org_promote(GPtrArray* lines, OrgPos* pos, gint dir, gboolean subtree, gchar** msg);
gboolean c_org_move_subtree(GPtrArray* lines, OrgPos* pos, gint dir, OrgSwap* swap, gchar** msg);
gboolean c_org_insert_heading(GPtrArray* lines, OrgPos* pos, const OrgTodoConfig* cfg, gboolean respect_content,
                              gboolean todo);
gboolean c_org_toggle_heading(GPtrArray* lines, OrgPos* pos);
gboolean c_org_todo_cycle(GPtrArray* lines, OrgPos* pos, gint h, const OrgTodoConfig* cfg, gint dir, GDateTime* now,
                          gchar** msg);
gboolean c_org_todo_set(GPtrArray* lines, OrgPos* pos, gint h, const OrgTodoConfig* cfg, const gchar* keyword,
                        GDateTime* now, gchar** msg);
gboolean c_org_priority(GPtrArray* lines, OrgPos* pos, gint h, const OrgTodoConfig* cfg, gint dir, gchar set);
gchar* c_org_get_tags(GPtrArray* lines, gint h, const OrgTodoConfig* cfg);
gboolean c_org_set_tags(GPtrArray* lines, OrgPos* pos, gint h, const OrgTodoConfig* cfg, const gchar* tags);
GPtrArray* c_org_collect_tags(GPtrArray* lines, const OrgTodoConfig* cfg);
gboolean c_org_set_planning(GPtrArray* lines, OrgPos* pos, gint h, const gchar* keyword, const gchar* ts_text);
gboolean c_org_clock_in(GPtrArray* lines, OrgPos* pos, gint h, GDateTime* now, gchar** msg);
gboolean c_org_clock_out(GPtrArray* lines, OrgPos* pos, GDateTime* now, gchar** msg);
gint c_org_clock_running(GPtrArray* lines);
gchar* c_org_link_at(const gchar* line, gint col);
gchar* c_org_link_format(const gchar* target, const gchar* desc);
gint c_org_link_find_internal(GPtrArray* lines, const OrgTodoConfig* cfg, const gchar* target);
gboolean c_org_expand_template(GPtrArray* lines, OrgPos* pos);

static GRand* rnd;
static gint R(gint n) { return g_rand_int_range(rnd, 0, n); }
static gint failures;
static glong compared, commands;
static gchar* doc_text;

static void same(const gchar* what, gchar* c, gchar* r) {
    compared++;
    if (g_strcmp0(c, r) != 0 && failures++ < 5) {
        gsize i = 0;
        while (c && r && c[i] != '\0' && c[i] == r[i]) i++;
        gsize from = i > 120 ? i - 120 : 0;
        printf("DIFF %s at %zu\n  doc: %.600s\n  C:    %.500s\n  Rust: %.500s\n", what, i, doc_text,
               c ? c + from : "(null)", r ? r + from : "(null)");
    }
    g_free(c);
    g_free(r);
}

static gchar* num(gint n) { return g_strdup_printf("%d", n); }

/* --- Documents --- */

/* g_string_append() is a macro: no compound literal inside it */
static void add1(GString* s, const gchar* t) { g_string_append(s, t); }

static const gchar* KEYWORDS[] = { "TODO", "DONE", "WAIT", "RUNNING", "CANCELLED", "NEXT", "todo", "" };
static const gchar* WORDS[] = { "Title", "été", "plan", "[[x][y]]", "x", "a b", "<<t>>", "[1/3]", "[50%]", "tâche",
                                "https://a.b/c)", "[#B]", "", ":tag:" };

static void heading(GString* s) {
    gint level = 1 + R(4);
    for (gint i = 0; i < level; i++) g_string_append_c(s, '*');
    g_string_append_c(s, R(15) ? ' ' : 'x');
    if (R(2)) g_string_append_printf(s, "%s ", KEYWORDS[R(G_N_ELEMENTS(KEYWORDS))]);
    if (R(4) == 0) g_string_append_printf(s, "[#%c] ", "ABCZ1a"[R(6)]);
    for (gint n = R(4); n > 0; n--) g_string_append_printf(s, "%s ", WORDS[R(G_N_ELEMENTS(WORDS))]);
    if (R(3) == 0) g_string_append_printf(s, "%*s%s", R(30), "", (const gchar*[]){ ":a:", ":a:b:", ":é:x:", "::", ":a b:" }[R(5)]);
    if (R(5) == 0) g_string_append(s, "  ");
}

static void timestamp(GString* s) {
    static const gchar* TS[] = { "<2026-11-02 Mon>", "<2026-11-02 Mon 10:00 +1w>", "<2026-10-30 Fri ++2d>",
                                 "<2026-10-01 Thu .+1m>", "[2026-10-29 Thu 19:48]", "<bad>", "<2026-02-30 Mon +1y>" };
    g_string_append(s, TS[R(G_N_ELEMENTS(TS))]);
}

static void random_line(GString* s) {
    switch (R(22)) {
    case 0: case 1: case 2: case 3: heading(s); break;
    case 4: g_string_append(s, R(2) ? "  " : ""); add1(s, (const gchar*[]){ "SCHEDULED: ", "DEADLINE: ", "CLOSED: " }[R(3)]); timestamp(s);
        if (R(2)) { g_string_append(s, " DEADLINE: "); timestamp(s); }
        break;
    case 5: g_string_append(s, R(2) ? ":PROPERTIES:" : "  :properties:"); break;
    case 6: g_string_append(s, R(3) ? ":END:" : "  :end:  "); break;
    case 7: add1(s, (const gchar*[]){ ":CUSTOM_ID: cid", ":LOGBOOK:", ":my_drawer-1:", ":: x" }[R(4)]); break;
    case 8: g_string_append(s, "CLOCK: "); timestamp(s); if (R(2)) { g_string_append(s, "--"); timestamp(s); g_string_append(s, " =>  1:00"); } break;
    case 9: g_string_append_printf(s, "%*s%s %s%s", R(3) * 2, "", (const gchar*[]){ "-", "+", "*", "1.", "2)" }[R(5)],
                                   (const gchar*[]){ "", "[ ] ", "[X] ", "[-] " }[R(4)], WORDS[R(G_N_ELEMENTS(WORDS))]); break;
    case 10: add1(s, (const gchar*[]){ "#+TODO: TODO(t) WAIT(w@/!) | DONE(d!) CANCELLED(c@)",
                                                  "#+SEQ_TODO: NEXT RUNNING(r!) | DONE", "#+todo: A B", "#+TYP_TODO: |",
                                                  "#+TODO: (x) | ()" }[R(5)]); break;
    case 11: add1(s, (const gchar*[]){ "#+STARTUP: logdone logdrawer", "#+startup: content nologdone",
                                                  "#+STARTUP: showall", "#+STARTUP: overview lognotedone nologdrawer",
                                                  "#+STARTUP: fold" }[R(5)]); break;
    case 12: add1(s, (const gchar*[]){ "#+TAGS: { a b } work(w) @home", "#+tags: x:y z" }[R(2)]); break;
    case 13: add1(s, (const gchar*[]){ "#+begin_src c", "#+BEGIN_QUOTE", "#+end_src", "#+END_QUOTE", "#+begin_" }[R(5)]); break;
    case 14: add1(s, (const gchar*[]){ "<s", "  <s python", "<q", "<l", "<z", "<sx", "<C" }[R(7)]); break;
    case 15: add1(s, (const gchar*[]){ "#+NAME: tbl", "see <<t>> here", "  ", "" }[R(4)]); break;
    default: for (gint n = R(5); n > 0; n--) g_string_append_printf(s, "%s ", WORDS[R(G_N_ELEMENTS(WORDS))]); break;
    }
}

static gchar* random_doc(void) {
    GString* s = g_string_new(NULL);
    for (gint n = R(25); n > 0; n--) {
        random_line(s);
        g_string_append_c(s, '\n');
    }
    if (R(3) == 0 && s->len > 0) g_string_truncate(s, s->len - 1);
    return g_string_free(s, FALSE);
}

/* --- Comparisons --- */

static gchar* cfg_dump(OrgTodoConfig* cfg, gboolean rust) {
    GString* s = g_string_new(NULL);
    for (guint i = 0; i < cfg->sequences->len; i++) {
        GPtrArray* seq = g_ptr_array_index(cfg->sequences, i);
        g_string_append(s, "[");
        for (guint k = 0; k < seq->len; k++) g_string_append_printf(s, "%s ", (gchar*)g_ptr_array_index(seq, k));
        g_string_append(s, "]");
    }
    static const gchar* W[] = { "TODO", "DONE", "WAIT", "RUNNING", "CANCELLED", "NEXT", "A", "B", "x", "", "todo" };
    for (gsize i = 0; i < G_N_ELEMENTS(W); i++) {
        g_string_append_printf(s, " %s:%d%d%d%d", W[i], rust ? org_todo_is_keyword(cfg, W[i]) : c_org_todo_is_keyword(cfg, W[i]),
                               rust ? org_todo_is_done(cfg, W[i]) : c_org_todo_is_done(cfg, W[i]),
                               g_hash_table_contains(cfg->log_enter, W[i]), g_hash_table_contains(cfg->log_leave, W[i]));
    }
    g_string_append_printf(s, " ld%d li%d d%u e%u l%u", cfg->log_done, cfg->log_into_drawer, g_hash_table_size(cfg->done),
                           g_hash_table_size(cfg->log_enter), g_hash_table_size(cfg->log_leave));
    return g_string_free(s, FALSE);
}

static gchar* parse_dump(const gchar* line, OrgTodoConfig* cfg, gboolean rust) {
    OrgHeading h;
    gboolean ok = rust ? org_heading_parse(line, cfg, &h) : c_org_heading_parse(line, cfg, &h);
    gchar* built = rust ? org_heading_build(&h) : c_org_heading_build(&h);
    gchar* s = g_strdup_printf("%d l%d k=%s p%d t=%s g=%s b=%s lv%d", ok, h.level, h.keyword ? h.keyword : "-",
                               h.priority, h.title ? h.title : "-", h.tags ? h.tags : "-", built,
                               rust ? org_heading_level(line) : c_org_heading_level(line));
    g_free(built);
    if (rust) org_heading_clear(&h);
    else c_org_heading_clear(&h);
    return s;
}

static gchar* strv_dump(GPtrArray* a) {
    GString* s = g_string_new(NULL);
    for (guint i = 0; i < a->len; i++) g_string_append_printf(s, "%s|", (gchar*)g_ptr_array_index(a, i));
    g_ptr_array_unref(a);
    return g_string_free(s, FALSE);
}

static void queries(GPtrArray* lc, GPtrArray* lr, OrgTodoConfig* cc, OrgTodoConfig* cr) {
    gint n = (gint)lc->len;
    same("cfg", cfg_dump(cc, FALSE), cfg_dump(cr, TRUE));
    same("startup", num(c_org_startup_visibility(lc)), num(org_startup_visibility(lr)));
    same("tags", strv_dump(c_org_collect_tags(lc, cc)), strv_dump(org_collect_tags(lr, cr)));
    same("clock", num(c_org_clock_running(lc)), num(org_clock_running(lr)));
    for (gint i = -1; i <= n; i++) {
        const gchar* l = c_org_line(lc, i);
        same("line", g_strdup(l), g_strdup(org_line(lr, i)));
        same("parse", parse_dump(l, cc, FALSE), parse_dump(org_line(lr, i), cr, TRUE));
        gint lastc = -9, lastr = -9;
        gint fc = c_org_fold_kind(lc, i, &lastc), fr = org_fold_kind(lr, i, &lastr);
        same("structure",
             g_strdup_printf("%d %d %d %d %d %d %d %d %d %d", c_org_heading_at(lc, i), c_org_heading_parent(lc, i),
                             c_org_subtree_end(lc, i), c_org_entry_end(lc, i), c_org_heading_next(lc, i, 1, FALSE),
                             c_org_heading_next(lc, i, -1, TRUE), c_org_heading_next(lc, i, 1, TRUE), fc, lastc,
                             c_org_utf8_width(l)),
             g_strdup_printf("%d %d %d %d %d %d %d %d %d %d", org_heading_at(lr, i), org_heading_parent(lr, i),
                             org_subtree_end(lr, i), org_entry_end(lr, i), org_heading_next(lr, i, 1, FALSE),
                             org_heading_next(lr, i, -1, TRUE), org_heading_next(lr, i, 1, TRUE), fr, lastr,
                             org_utf8_width(org_line(lr, i))));
        same("tags of", c_org_get_tags(lc, i, cc), org_get_tags(lr, i, cr));
        gint col = R((gint)strlen(l) + 3) - 1;
        same("columns", g_strdup_printf("%d %d", c_org_col_to_byte(l, col), c_org_byte_to_col(l, col)),
             g_strdup_printf("%d %d", org_col_to_byte(l, col), org_byte_to_col(l, col)));
        same("link at", c_org_link_at(l, col), org_link_at(l, col));
    }
    static const gchar* TARGETS[] = { "*Title", "*title", "#cid", "#nope", "t", "tbl", "plan", "", NULL, "*" };
    for (gsize i = 0; i < G_N_ELEMENTS(TARGETS); i++) {
        same("find internal", num(c_org_link_find_internal(lc, cc, TARGETS[i])), num(org_link_find_internal(lr, cr, TARGETS[i])));
    }
    const gchar* desc = (const gchar*[]){ "b", "a", "", NULL }[R(4)];
    same("link format", c_org_link_format("a", desc), org_link_format("a", desc));
}

static GDateTime* now;

/* One random command on both copies */
static void command(GPtrArray* lc, GPtrArray* lr, OrgTodoConfig* cc, OrgTodoConfig* cr) {
    gint n = (gint)lc->len;
    OrgPos pc = { R(n), R(40) - (R(20) == 0 ? 2 : 0) }; /* the editor's cursor is on a line */
    if (R(3) == 0) pc.col = c_org_utf8_width(c_org_line(lc, pc.line));
    OrgPos pr = pc;
    gint h = R(3) ? c_org_heading_at(lc, pc.line) : R(n + 1);
    gchar* mc = R(4) ? NULL : g_strdup("before");
    gchar* mr = g_strdup(mc);
    OrgSwap sc = { -7, -7, -7 }, sr = { -7, -7, -7 };
    gboolean oc = FALSE, or = FALSE;
    gint dir = R(2) ? 1 : -1;
    gint which = R(17);
    const gchar* kws[] = { "TODO", "DONE", "WAIT", "RUNNING", "CANCELLED", NULL, "x" };
    const gchar* kw = kws[R(G_N_ELEMENTS(kws))];
    gboolean b1 = R(2), b2 = R(2);
    gchar set = "\0\0 AbZ"[R(6)];
    const gchar* tags = (const gchar*[]){ "a b", ":x:y:", "", NULL, "é, z\tw" }[R(5)];
    const gchar* pk = (const gchar*[]){ "SCHEDULED", "DEADLINE", "CLOSED" }[R(3)];
    const gchar* ts = (const gchar*[]){ "<2026-12-01 Tue>", NULL, "[2026-01-01 Thu 09:00]" }[R(3)];
    gchar** msgp_c = R(5) ? &mc : NULL;
    gchar** msgp_r = msgp_c ? &mr : NULL;
    if (h >= n) h = n - 1;
    if (h < 0 && which >= 4 && which <= 10) which = 0;
    switch (which) {
    case 0: oc = c_org_promote(lc, &pc, dir, b1, msgp_c); or = org_promote(lr, &pr, dir, b1, msgp_r); break;
    case 1: oc = c_org_move_subtree(lc, &pc, dir, &sc, msgp_c); or = org_move_subtree(lr, &pr, dir, &sr, msgp_r); break;
    case 3: oc = c_org_toggle_heading(lc, &pc); or = org_toggle_heading(lr, &pr); break;
    case 4: oc = c_org_todo_cycle(lc, &pc, h, cc, dir, b1 ? now : NULL, msgp_c); or = org_todo_cycle(lr, &pr, h, cr, dir, b1 ? now : NULL, msgp_r); break;
    case 5: oc = c_org_todo_set(lc, &pc, h, cc, kw, b1 ? now : NULL, msgp_c); or = org_todo_set(lr, &pr, h, cr, kw, b1 ? now : NULL, msgp_r); break;
    case 6: oc = c_org_priority(lc, &pc, h, cc, dir, set); or = org_priority(lr, &pr, h, cr, dir, set); break;
    case 7: oc = c_org_set_tags(lc, &pc, h, cc, tags); or = org_set_tags(lr, &pr, h, cr, tags); break;
    case 8: oc = c_org_set_planning(lc, &pc, h, pk, ts); or = org_set_planning(lr, &pr, h, pk, ts); break;
    case 9: oc = c_org_clock_in(lc, &pc, h, now, msgp_c); or = org_clock_in(lr, &pr, h, now, msgp_r); break;
    case 10: oc = c_org_todo_cycle(lc, &pc, h, cc, 1, now, msgp_c); or = org_todo_cycle(lr, &pr, h, cr, 1, now, msgp_r); break;
    case 11: oc = c_org_clock_out(lc, &pc, now, msgp_c); or = org_clock_out(lr, &pr, now, msgp_r); break;
    case 12: oc = c_org_expand_template(lc, &pc); or = org_expand_template(lr, &pr); break;
    default: { /* insert_heading */
        gboolean todo = R(2);
        oc = c_org_insert_heading(lc, &pc, b2 ? cc : NULL, b1, todo);
        or = org_insert_heading(lr, &pr, b2 ? cr : NULL, b1, todo);
        break;
    }
    }
    commands++;
    gchar* jc = c_org_lines_join(lc);
    gchar* jr = org_lines_join(lr);
    gchar* label = g_strdup_printf("command %d", which);
    same(label, g_strdup_printf("%d %d:%d %s s%d,%d,%d\n%s", oc, pc.line, pc.col, mc ? mc : "-", sc.start, sc.mid, sc.end, jc),
         g_strdup_printf("%d %d:%d %s s%d,%d,%d\n%s", or, pr.line, pr.col, mr ? mr : "-", sr.start, sr.mid, sr.end, jr));
    g_free(label);
    g_free(jc);
    g_free(jr);
    g_free(mc);
    g_free(mr);
}

int main(int argc, char** argv) {
    gint iters = argc > 1 ? atoi(argv[1]) : 2000;
    rnd = g_rand_new_with_seed(argc > 2 ? atoi(argv[2]) : 1);
    GTimeZone* utc = g_time_zone_new_utc();
    now = g_date_time_new(utc, 2026, 12, 4, 15, 37, 0);
    same("empty", c_org_lines_join(c_org_lines_new(NULL)), org_lines_join(org_lines_new(NULL)));
    for (gint it = 0; it < iters; it++) {
        doc_text = random_doc();
        GPtrArray* lc = c_org_lines_new(doc_text);
        GPtrArray* lr = org_lines_new(doc_text);
        same("lines", c_org_lines_join(lc), org_lines_join(lr));
        for (gint k = R(12); k >= 0; k--) {
            gboolean from_lines = R(10) != 0;
            OrgTodoConfig* cc = c_org_todo_config_new(from_lines ? lc : NULL);
            OrgTodoConfig* cr = org_todo_config_new(from_lines ? lr : NULL);
            if (k % 4 == 0) queries(lc, lr, cc, cr);
            command(lc, lr, cc, cr);
            c_org_todo_config_free(cc);
            org_todo_config_free(cr);
        }
        g_ptr_array_unref(lc);
        g_ptr_array_unref(lr);
        g_free(doc_text);
    }
    printf("%d documents, %ld commands, %ld comparisons, %d differences\n", iters, commands, compared, failures);
    return failures != 0;
}
