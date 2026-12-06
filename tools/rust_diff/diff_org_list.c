/* Differential test of org_list (tools/rust_difftest.sh src/org/org_list.c).
 * org_list has no header of its own (its functions are in org_doc.h) and
 * the old C includes org_doc_private.h, gone with the port, so:
 *   git show <port>~1:src/org/org_doc_private.h > <dir>/org/org_doc_private.h
 *   EXTRA_CFLAGS="-iquote <dir> $(for f in org_item_parse org_item_end org_item_at
 *     org_item_parent org_insert_item org_indent_item org_move_item
 *     org_cycle_bullet org_renumber_list org_toggle_checkbox org_ctrl_c_minus
 *     org_update_statistics; do printf ' -D%s=c_%s' $f $f; done)"
 * The old C (c_org_*) and the Rust (org_*), each on
 * its own copy of the same random Org document: 1 to 30 lines of headings
 * (levels 1 to 3, TODO / DONE / NEXT keywords of a #+TODO line, tags,
 * cookies), items (-, +, * indented, 1. 1) numbers up to 10 digits; spaces
 * and tabs of indent; checkboxes [ ] [X] [x] [-], broken ones), cookies
 * ([1/2], [%], [50%], [/], [1/], several on a line), plain and blank lines,
 * a final empty line. Then 1 to 12 random commands: item parse of every
 * line, end / at / parent of a random line (out of range too), insert
 * (with and without checkbox; the cursor before the bullet, in the text,
 * at the end), indent and outdent, move up and down (swap given or
 * NULL), cycle the bullet both ways, renumber, toggle the checkbox,
 * C-c -, update the statistics. Results, messages, cursors, swaps and the
 * whole document after each command must be the same.
 *
 * usage: run <rounds> <seed> */
#include "org/org_doc.h"

#include <string.h>

gboolean c_org_item_parse(const gchar* line, OrgItem* it);
gint c_org_item_end(GPtrArray* lines, gint i);
gint c_org_item_at(GPtrArray* lines, gint line);
gint c_org_item_parent(GPtrArray* lines, gint i);
gboolean c_org_insert_item(GPtrArray* lines, OrgPos* pos, gboolean checkbox);
gboolean c_org_indent_item(GPtrArray* lines, OrgPos* pos, gint dir, gchar** msg);
gboolean c_org_move_item(GPtrArray* lines, OrgPos* pos, gint dir, OrgSwap* swap, gchar** msg);
gboolean c_org_cycle_bullet(GPtrArray* lines, OrgPos* pos, gint dir);
void c_org_renumber_list(GPtrArray* lines, gint i);
gboolean c_org_toggle_checkbox(GPtrArray* lines, OrgPos* pos, gchar** msg);
gboolean c_org_ctrl_c_minus(GPtrArray* lines, OrgPos* pos);
gboolean c_org_update_statistics(GPtrArray* lines, const OrgTodoConfig* cfg);

static GRand* rnd;
static guint64 checks, differences;

static gint pick(gint n) {
    return g_rand_int_range(rnd, 0, n);
}

static void same(const gchar* what, guint round, const gchar* c, const gchar* r) {
    checks++;
    if (g_strcmp0(c, r) != 0) {
        differences++;
        if (differences < 10) g_print("DIFF %s round %u\n  C:    %s\n  Rust: %s\n", what, round, c, r);
    }
}

static void same_free(const gchar* what, guint round, gchar* c, gchar* r) {
    same(what, round, c, r);
    g_free(c);
    g_free(r);
}

static const gchar* indents[] = { "", "", "", "  ", "  ", "    ", "\t", " \t", "      ", "   " };
static const gchar* bullets[] = { "-", "+", "*", "1.", "2)", "10.", "3)", "1234567890.", "123456789.", "0.", "-x", "1.x" };
static const gchar* boxes[] = { "", "", "", "[ ] ", "[X] ", "[x] ", "[-] ", "[ ]", "[y] ", "[X]x " };
static const gchar* texts[] = { "", "task", "buy milk", "item [1/2]", "done [%]", "x [50%] y [0/0]", "[/] [1/]",
                                "a  b ", "é", "[", "]" };

static gchar* random_line(void) {
    switch (pick(9)) {
    case 0: {
        static const gchar* kws[] = { "", "TODO ", "DONE ", "NEXT ", "WAIT " };
        static const gchar* tags[] = { "", "", " :a:", "     :work:home:" };
        return g_strdup_printf("%.*s %s%s%s", 1 + pick(3), "***", kws[pick(G_N_ELEMENTS(kws))],
                               texts[pick(G_N_ELEMENTS(texts))], tags[pick(G_N_ELEMENTS(tags))]);
    }
    case 1: return g_strdup("");
    case 2: return g_strdup_printf("%s%s", indents[pick(G_N_ELEMENTS(indents))], texts[pick(G_N_ELEMENTS(texts))]);
    case 3: return g_strdup(pick(2) == 0 ? "  " : "\t");
    default:
        return g_strdup_printf("%s%s%s%s%s", indents[pick(G_N_ELEMENTS(indents))], bullets[pick(G_N_ELEMENTS(bullets))],
                               pick(8) == 0 ? "" : pick(6) == 0 ? "  " : " ", boxes[pick(G_N_ELEMENTS(boxes))],
                               texts[pick(G_N_ELEMENTS(texts))]);
    }
}

/* A checklist of 1 to 3 levels: parents and children of every state */
static void add_checklist(GPtrArray* lines) {
    static const gchar* states[] = { "[ ]", "[X]", "[-]", "[x]" };
    for (gint i = pick(8) + 1; i > 0; i--) {
        gint depth = pick(3);
        const gchar* bullet = pick(4) == 0 ? "1." : "-";
        g_ptr_array_add(lines, g_strdup_printf("%*s%s %s t%d", depth * 2, "", bullet, states[pick(G_N_ELEMENTS(states))], i));
    }
}

static GPtrArray* copy_lines(GPtrArray* lines) {
    GPtrArray* c = g_ptr_array_new_with_free_func(g_free);
    for (guint i = 0; i < lines->len; i++) g_ptr_array_add(c, g_strdup(g_ptr_array_index(lines, i)));
    return c;
}

static gchar* join(GPtrArray* lines) {
    GString* s = g_string_new(NULL);
    for (guint i = 0; i < lines->len; i++) g_string_append_printf(s, "%s\\n", (const gchar*)g_ptr_array_index(lines, i));
    return g_string_free(s, FALSE);
}

static gchar* item_text(gboolean ok, const OrgItem* it) {
    return g_strdup_printf("%d:%d,%s,%d,%d,%d,%d", ok, it->indent, it->bullet, it->ordered, it->number, it->checkbox,
                           it->content);
}

static void test_one(guint round) {
    GPtrArray* a = g_ptr_array_new_with_free_func(g_free);
    if (pick(3) == 0) g_ptr_array_add(a, g_strdup("#+TODO: TODO NEXT | DONE"));
    for (gint i = pick(30) + 1; i > 0; i--) {
        if (pick(8) == 0) add_checklist(a);
        else g_ptr_array_add(a, random_line());
    }
    if (pick(2) == 0) g_ptr_array_add(a, g_strdup(""));
    GPtrArray* b = copy_lines(a);
    OrgTodoConfig* cfg = org_todo_config_new(a);
    for (gint ops = pick(12) + 1; ops > 0; ops--) {
        gint n = (gint)a->len;
        gint line = pick(12) == 0 ? n + pick(3) - 1 : pick(n);
        gint w = org_utf8_width(org_line(a, line));
        OrgPos pa = { line, pick(w + 3) - (pick(10) == 0 ? 1 : 0) };
        OrgPos pb = pa;
        gint dir = pick(2) == 0 ? 1 : -1;
        gchar *ma = NULL, *mb = NULL;
        gboolean ra = FALSE, rb = FALSE;
        gint op = pick(12);
        gchar* what = g_strdup_printf("op%d line %d col %d dir %d", op, pa.line, pa.col, dir);
        switch (op) {
        case 0:
            for (gint i = 0; i < n; i++) {
                OrgItem x, y;
                memset(&x, 0x55, sizeof x);
                memset(&y, 0x55, sizeof y);
                gboolean ox = c_org_item_parse(org_line(a, i), &x), oy = org_item_parse(org_line(b, i), &y);
                same_free("item_parse", round, item_text(ox, &x), item_text(oy, &y));
            }
            {
                OrgItem x, y;
                memset(&x, 0x55, sizeof x);
                memset(&y, 0x55, sizeof y);
                gboolean ox = c_org_item_parse(NULL, &x), oy = org_item_parse(NULL, &y);
                same_free("item_parse NULL", round, item_text(ox, &x), item_text(oy, &y));
            }
            break;
        case 1:
            same_free("item_end/at/parent", round,
                      g_strdup_printf("%d %d %d", line < n && line >= 0 ? c_org_item_end(a, line) : -9, c_org_item_at(a, line),
                                      line < n && line >= 0 ? c_org_item_parent(a, line) : -9),
                      g_strdup_printf("%d %d %d", line < n && line >= 0 ? org_item_end(b, line) : -9, org_item_at(b, line),
                                      line < n && line >= 0 ? org_item_parent(b, line) : -9));
            break;
        case 2: {
            gboolean box = pick(2);
            if (line >= 0 && line < n) {
                ra = c_org_insert_item(a, &pa, box);
                rb = org_insert_item(b, &pb, box);
            }
            break;
        }
        case 3:
            if (line >= 0 && line < n) {
                gboolean with = pick(4) > 0;
                ra = c_org_indent_item(a, &pa, dir, with ? &ma : NULL);
                rb = org_indent_item(b, &pb, dir, with ? &mb : NULL);
            }
            break;
        case 4: {
            OrgSwap sa = { -1, -1, -1 }, sb = { -1, -1, -1 };
            gboolean with = pick(3) > 0;
            if (line >= 0 && line < n) {
                ra = c_org_move_item(a, &pa, dir, with ? &sa : NULL, &ma);
                rb = org_move_item(b, &pb, dir, with ? &sb : NULL, &mb);
            }
            same_free("swap", round, g_strdup_printf("%d %d %d", sa.start, sa.mid, sa.end),
                      g_strdup_printf("%d %d %d", sb.start, sb.mid, sb.end));
            break;
        }
        case 5:
            if (line >= 0 && line < n) {
                ra = c_org_cycle_bullet(a, &pa, dir);
                rb = org_cycle_bullet(b, &pb, dir);
            }
            break;
        case 6:
            if (line >= 0 && line < n) {
                c_org_renumber_list(a, line);
                org_renumber_list(b, line);
            }
            break;
        case 7:
        case 8:
            if (line >= 0 && line < n) {
                ra = c_org_toggle_checkbox(a, &pa, &ma);
                rb = org_toggle_checkbox(b, &pb, &mb);
            }
            break;
        case 9:
            if (line >= 0 && line < n) {
                ra = c_org_ctrl_c_minus(a, &pa);
                rb = org_ctrl_c_minus(b, &pb);
            }
            break;
        default:
            ra = c_org_update_statistics(a, cfg);
            rb = org_update_statistics(b, cfg);
            break;
        }
        same_free(what, round, g_strdup_printf("%d %d,%d %s", ra, pa.line, pa.col, ma != NULL ? ma : "-"),
                  g_strdup_printf("%d %d,%d %s", rb, pb.line, pb.col, mb != NULL ? mb : "-"));
        same_free(what, round, join(a), join(b));
        g_free(what);
        g_free(ma);
        g_free(mb);
    }
    org_todo_config_free(cfg);
    g_ptr_array_unref(a);
    g_ptr_array_unref(b);
}

int main(int argc, char** argv) {
    if (argc < 3) {
        g_printerr("usage: run <rounds> <seed>\n");
        return 2;
    }
    guint rounds = (guint)atoi(argv[1]);
    rnd = g_rand_new_with_seed((guint32)atoi(argv[2]));
    for (guint round = 0; round < rounds; round++) test_one(round);
    g_print("%u rounds, %" G_GUINT64_FORMAT " checks, %" G_GUINT64_FORMAT " differences\n", rounds, checks, differences);
    g_rand_free(rnd);
    return differences == 0 ? 0 : 1;
}
