/* Differential test of org_render (tools/rust_difftest.sh
 * src/org/org_render.c), on the frame of gtk_side.h.
 *
 * Each round: a random Org document of lines (headings of every level
 * with TODO keywords, keywords not followed by a space, priorities of any
 * letter, tags at the end or not quite, titles with inline markup; title,
 * author and date directives in either case; planning lines with active,
 * inactive and unclosed timestamps and text between them; drawers; source
 * blocks in either case, left open or cut by a heading; lists with every
 * bullet, numbers, checkboxes of every state and nested lines; tables with
 * rules; paragraphs with emphasis of each kind after spaces and brackets,
 * not closed, closed before punctuation or a letter, links with and
 * without labels, empty parts, file: prefixes, pictures next to the
 * document, by absolute path, missing or unreadable, timestamps short and
 * too long or just short enough; tags after a tab; tabs, carriage
 * returns, UTF-8, empty lines), sometimes empty or NULL, with or without a document path, as a preview or not (with a
 * file name or none, any size), with headings folded by hand (lines that
 * are headings or not) or none, and each global fold state (and invalid
 * ones). Compared: the MdOut of org_render_parse() (text, spans, links,
 * objects with the pictures' sizes, source lines) and every OrgLineInfo
 * (lines, level, TODO state, checkbox, link target); every message logged.
 *
 * usage: run <rounds> <seed> (gtk_side.h) */
#include "org/org_render.h"
#include "markup/md_out.h"
#include "gtk_side.h"
#include "text_dump.h"

#include <glib/gstdio.h>

MdOut* c_org_render_parse(const gchar* org_text, const gchar* doc_path, gboolean is_preview, const gchar* file_name,
                          gint64 total_size, GHashTable* folded_lines, gint global_fold, GPtrArray** line_maps);

#define C (gtk_side_me == 0)
#define CALL(f) (C ? c_##f : f)

static gchar* doc_dir;

static const gchar* const STARS[] = {"* ", "** ", "*** ", "**** ", "***** ", "****** ", "******* ", "*  "};
static const gchar* const KEYWORDS[] = {"TODO ", "DONE ", "NEXT ", "RUNNING ", "WAITING ", "CANCELLED ", "TODO",
                                        "DONE", "TODOX ", "todo ", "CANCELLED  "};
static const gchar* const PRIOS[] = {"[#A] ", "[#B] ", "[#C] ", "[#Z]", "[#] ", "[#AB] ", "[#é] ", "[#A]x "};
static const gchar* const TAGS[] = {":work:", " :a:b:", "  :urgent:", "\t:t:", " x:", " :", " ::", " a:b:",
                                    " :one: two:", ":", " :a:\tb:", "\t:a:b\tc:"};
static const gchar* const INLINE[] = {
    "text", " ", "  ", "word *bold* end", " /italic/ ", " _under_ ", " =verb= ", " ~code~ ", " +strike+ ",
    "(*b*)", "{/i/}", " *b c", " * x*", " *b*c", " *b*.", " *b*,", " **", " *é*", " =a=b=", "x*y*", " ~~ ",
    "[[http://x.org][X org]]", "[[http://x.org]]", "[[file:notes.org][Notes]]", "[[file:pic.png][Pic]]",
    "[[file:pic.png]]", "[[pic.PNG][Up]]", "[[missing.jpg][Gone]]", "[[file:bad.gif][Bad]]", "[[][empty]]",
    "[[a][]]", "[[unclosed", "[[x]", "[[a][b][c]]", "<2026-10-28 Wed>", "[2026-10-28 Wed 10:00]",
    "<1 a long timestamp that goes well past forty bytes>", "<2026-10-28 Wed 10:00-11:30 +1w>",
    "[2026-10-28 Wed 10:00 .+1d/3d -2d]", "<2026-10-28 Wed 10:00 +1w -2d xxxxxxxxx>", "<2026-10-28 Wed 10:00 +1w -2d xxxxxxxxxx>", "[1", "<12>", "[a]", "<x>", "ünïcødé", "日本",
    "\t", "x\r", "+", "~", "<", "["};
static const gchar* const PLAN[] = {"SCHEDULED: <2026-10-28 Wed>", "DEADLINE: [2026-01-01]",
                                    "CLOSED: [2026-10-28 Wed 10:00] SCHEDULED: <2026-11-01>",
                                    "SCHEDULED:<a>  <b> tail", "DEADLINE: <unclosed", "  CLOSED: é [x]",
                                    "x SCHEDULED: y", "DEADLINE:", "SCHEDULED: [a]   "};
static const gchar* const OTHER[] = {
    ":PROPERTIES:", ":ID: 42", ":END:", "  :LOGBOOK:", "- State DONE", ":END:x", "#+BEGIN_SRC python",
    "#+begin_src c", "  code *not bold*", "#+END_SRC", "#+end_src", "#+TITLE: My doc", "#+title:   ",
    "#+TITLE:  Second ", "#+AUTHOR: Me", "#+author:", "#+DATE: today", "#+date: <2026-01-01>", "#+OPTIONS: x",
    "#+", "| a | b |", "|---+---|", "|=|", "  | x |", "|", "", " ", "\t", "plain paragraph", "**", "*", "*bold* start",
    "   indented text"};
static const gchar* const BULLETS[] = {"- ", "+ ", "  - ", "  * ", "* ", "1. ", "2) ", "10.", "3", "\t- ", "-", "  1.)) "};
static const gchar* const BOXES[] = {"[ ] ", "[X] ", "[x] ", "[-] ", "[ ]", "[y] ", "[X]x ", ""};

static void add_inline(GString* h) {
    gint n = gtk_side_pick(4);
    for (gint i = 0; i < n; i++) {
        if (gtk_side_pick(15) == 0) {
            g_string_append_printf(h, "[[file:%s/pic.png][abs]]", doc_dir);
        } else {
            g_string_append(h, GTK_SIDE_SOME(INLINE));
        }
    }
}

static gchar* random_org(void) {
    GString* h = g_string_new(NULL);
    gint lines = gtk_side_pick(25);
    for (gint i = 0; i < lines; i++) {
        if (i > 0) g_string_append_c(h, '\n');
        gint k = gtk_side_pick(10);
        if (k <= 2) {
            g_string_append(h, GTK_SIDE_SOME(STARS));
            if (gtk_side_pick(2)) g_string_append(h, GTK_SIDE_SOME(KEYWORDS));
            if (gtk_side_pick(3) == 0) g_string_append(h, GTK_SIDE_SOME(PRIOS));
            add_inline(h);
            if (gtk_side_pick(3) == 0) g_string_append(h, GTK_SIDE_SOME(TAGS));
        } else if (k == 3) {
            g_string_append(h, GTK_SIDE_SOME(PLAN));
        } else if (k <= 5) {
            g_string_append(h, GTK_SIDE_SOME(OTHER));
        } else if (k <= 7) {
            g_string_append(h, GTK_SIDE_SOME(BULLETS));
            if (gtk_side_pick(2)) g_string_append(h, GTK_SIDE_SOME(BOXES));
            add_inline(h);
        } else {
            add_inline(h);
        }
    }
    if (gtk_side_pick(4) == 0) g_string_append_c(h, '\n');
    return g_string_free(h, FALSE);
}

static void run(guint rounds) {
    doc_dir = g_dir_make_tmp("diff_org_render_XXXXXX", NULL);
    GdkPixbuf* pix = gdk_pixbuf_new(GDK_COLORSPACE_RGB, TRUE, 8, 40, 20);
    gdk_pixbuf_fill(pix, 0x336699ff);
    gchar* file = g_build_filename(doc_dir, "pic.png", NULL);
    gdk_pixbuf_save(pix, file, "png", NULL, NULL);
    g_object_unref(pix);
    gchar* bad = g_build_filename(doc_dir, "bad.gif", NULL);
    g_file_set_contents(bad, "not a picture", -1, NULL);
    gchar* doc_path = g_build_filename(doc_dir, "doc.org", NULL);

    for (guint round = 0; round < rounds; round++) {
        gchar* org = gtk_side_pick(20) == 0 ? NULL : gtk_side_pick(12) == 0 ? g_strdup("") : random_org();
        gboolean preview = gtk_side_pick(4) == 0;
        const gchar* path = gtk_side_pick(4) == 0 ? NULL : doc_path;
        const gchar* name = gtk_side_pick(5) == 0 ? NULL : "doc.org";
        gint64 size = gtk_side_pick(3) == 0 ? -5 : (gint64)gtk_side_pick(5000000);
        GHashTable* folded = NULL;
        GString* s = g_string_new(NULL);
        g_string_append_printf(s, "org[%s] preview %d path %d name %s size %" G_GINT64_FORMAT " folded", org ? org : "NULL",
                               preview, path != NULL, name ? name : "NULL", size);
        if (gtk_side_pick(2)) {
            folded = g_hash_table_new(g_direct_hash, g_direct_equal);
            gint n = gtk_side_pick(6);
            for (gint i = 0; i < n; i++) {
                gint line = gtk_side_pick(20) == 0 ? -1 : gtk_side_pick(25);
                g_hash_table_add(folded, GINT_TO_POINTER(line));
                g_string_append_printf(s, " %d", line);
            }
        }
        gint global = gtk_side_pick(8) == 0 ? (gint)gtk_side_pick(3) * 7 - 4 : gtk_side_pick(2) ? 0 : 1 + gtk_side_pick(2);
        g_string_append_printf(s, " global %d\n", global);
        GPtrArray* maps = NULL;
        MdOut* md = CALL(org_render_parse)(org, path, preview, name, size, folded, global, &maps);
        text_dump_md_out(s, md);
        md_out_free(md);
        g_string_append_printf(s, "maps %u:", maps->len);
        for (guint i = 0; i < maps->len; i++) {
            const OrgLineInfo* m = g_ptr_array_index(maps, i);
            g_string_append_printf(s, " [%d %d h%d %s box %d %d %s]", m->buffer_line, m->file_line, m->heading_level,
                                   m->todo_state ? m->todo_state : "NULL", m->is_checkbox, m->checkbox_done,
                                   m->link_target ? m->link_target : "NULL");
        }
        g_string_append_c(s, '\n');
        g_ptr_array_unref(maps);
        if (folded != NULL) g_hash_table_unref(folded);
        /* the temporary directory: not the same in the two processes */
        gchar** parts = g_strsplit(s->str, doc_dir, -1);
        gchar* state = g_strjoinv("DIR", parts);
        g_strfreev(parts);
        gchar* l = g_strdup_printf("round %u", round);
        gtk_side_record(l, state);
        g_free(state);
        g_free(l);
        g_string_free(s, TRUE);
        g_free(org);
    }
    g_unlink(file);
    g_unlink(bad);
    g_rmdir(doc_dir);
    g_free(file);
    g_free(bad);
    g_free(doc_path);
}

int main(int argc, char** argv) {
    return gtk_side_main(argc, argv, "org_render", run);
}
