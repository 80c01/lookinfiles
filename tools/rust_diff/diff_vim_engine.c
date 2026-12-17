/* Differential test: old C vim_engine family (c_*: vim_engine.c and, given
 * as EXTRA_OBJS, its motions, insert, ops, normal, visual and ex parts) vs
 * the Rust port. Each round gives both engines the same random text (words,
 * numbers, hex, brackets, quotes, tabs, indents, blank lines, wide and
 * non-ASCII characters) in a buffer of their own, random options and a host
 * with a random set of callbacks (cmdline entry or internal command line,
 * visible lines, file name, definition / help / references / diagnostics /
 * node selection / folds answering yes or no), then runs up to 800 random
 * steps (fewer when the text grows past 20000 characters):
 * keys from a weighted alphabet (Normal, Visual, operator, register, mark,
 * macro and Insert keys, counts, Esc, Return, Tab, BS, Del, arrows, Ctrl
 * keys, non-ASCII and code points whose low byte is ASCII), with the text
 * view's part played when the engine leaves a key to it; key strings;
 * random Ex command lines (ranges, patterns, :s :g :d :y :m :t :j :> :<
 * :norm :sort :retab :set :reg :marks :ju :ce :ri :le :p := :r and host
 * commands); command line submits, cancels, incremental changes, history
 * and completion; clipboard changes; mouse selections and clicks; outside
 * edits (in and out of a user action); saves; resets; option changes. After
 * each step the buffer text, cursor and selection bound, mode and label,
 * pending keys, recording, modified, undoing, Visual range, 26 registers
 * (text and linewise), the options, the ranges of the three tags and the
 * host calls (messages, state changes, cmdline opens, Ex commands, scrolls,
 * clipboard sets, lookups) are compared.
 * usage: run <rounds> <seed> */
#include "vim/vim_engine.h"
#include "vim/vim_keys.h"

#include <glib/gstdio.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

VimEngine* c_vim_engine_new(GtkTextBuffer* buffer, const VimHost* host, gpointer host_data);
void c_vim_engine_free(VimEngine* engine);
gboolean c_vim_engine_feed(VimEngine* engine, gunichar key);
void c_vim_engine_feed_keys(VimEngine* engine, const gchar* keys);
VimMode c_vim_engine_mode(VimEngine* engine);
const gchar* c_vim_engine_mode_label(VimEngine* engine);
gchar* c_vim_engine_pending_keys(VimEngine* engine);
gunichar c_vim_engine_recording(VimEngine* engine);
void c_vim_engine_get_cursor(VimEngine* engine, GtkTextIter* iter);
gboolean c_vim_engine_visual_range(VimEngine* engine, GtkTextIter* start, GtkTextIter* end);
void c_vim_engine_select(VimEngine* engine, const GtkTextIter* start, const GtkTextIter* end);
gboolean c_vim_engine_cancel_pending(VimEngine* engine);
gboolean c_vim_engine_undoing(VimEngine* engine);
void c_vim_engine_reset(VimEngine* engine);
void c_vim_engine_cmdline_submit(VimEngine* engine, const gchar* text);
void c_vim_engine_cmdline_cancel(VimEngine* engine);
void c_vim_engine_cmdline_changed(VimEngine* engine, const gchar* text);
gchar* c_vim_engine_cmdline_history(VimEngine* engine, gint dir, const gchar* prefix);
gchar** c_vim_engine_cmdline_matches(VimEngine* engine, const gchar* text, gsize* word_start);
void c_vim_engine_ex(VimEngine* engine, const gchar* line);
void c_vim_engine_clipboard_changed(VimEngine* engine, const gchar* text);
VimOptions* c_vim_engine_options(VimEngine* engine);
const gchar* c_vim_engine_register(VimEngine* engine, gunichar name, gboolean* linewise);

typedef struct {
    VimEngine* (*new_)(GtkTextBuffer*, const VimHost*, gpointer);
    void (*free_)(VimEngine*);
    gboolean (*feed)(VimEngine*, gunichar);
    void (*feed_keys)(VimEngine*, const gchar*);
    VimMode (*mode)(VimEngine*);
    const gchar* (*mode_label)(VimEngine*);
    gchar* (*pending_keys)(VimEngine*);
    gunichar (*recording)(VimEngine*);
    void (*get_cursor)(VimEngine*, GtkTextIter*);
    gboolean (*visual_range)(VimEngine*, GtkTextIter*, GtkTextIter*);
    void (*select)(VimEngine*, const GtkTextIter*, const GtkTextIter*);
    gboolean (*cancel_pending)(VimEngine*);
    gboolean (*undoing)(VimEngine*);
    void (*reset)(VimEngine*);
    void (*submit)(VimEngine*, const gchar*);
    void (*cancel)(VimEngine*);
    void (*changed)(VimEngine*, const gchar*);
    gchar* (*history)(VimEngine*, gint, const gchar*);
    gchar** (*matches)(VimEngine*, const gchar*, gsize*);
    void (*ex)(VimEngine*, const gchar*);
    void (*clipboard_changed)(VimEngine*, const gchar*);
    VimOptions* (*options)(VimEngine*);
    const gchar* (*reg)(VimEngine*, gunichar, gboolean*);
} Api;

static const Api C_API = {c_vim_engine_new, c_vim_engine_free, c_vim_engine_feed, c_vim_engine_feed_keys,
                          c_vim_engine_mode, c_vim_engine_mode_label, c_vim_engine_pending_keys,
                          c_vim_engine_recording, c_vim_engine_get_cursor, c_vim_engine_visual_range,
                          c_vim_engine_select, c_vim_engine_cancel_pending, c_vim_engine_undoing,
                          c_vim_engine_reset, c_vim_engine_cmdline_submit, c_vim_engine_cmdline_cancel,
                          c_vim_engine_cmdline_changed, c_vim_engine_cmdline_history, c_vim_engine_cmdline_matches,
                          c_vim_engine_ex, c_vim_engine_clipboard_changed, c_vim_engine_options, c_vim_engine_register};
static const Api R_API = {vim_engine_new, vim_engine_free, vim_engine_feed, vim_engine_feed_keys,
                          vim_engine_mode, vim_engine_mode_label, vim_engine_pending_keys,
                          vim_engine_recording, vim_engine_get_cursor, vim_engine_visual_range,
                          vim_engine_select, vim_engine_cancel_pending, vim_engine_undoing,
                          vim_engine_reset, vim_engine_cmdline_submit, vim_engine_cmdline_cancel,
                          vim_engine_cmdline_changed, vim_engine_cmdline_history, vim_engine_cmdline_matches,
                          vim_engine_ex, vim_engine_clipboard_changed, vim_engine_options, vim_engine_register};

typedef struct {
    const Api* api;
    GtkTextBuffer* buf;
    VimEngine* e;
    GString* log; /* host calls since the last comparison */
    gboolean answer; /* the round's yes / no for lookups */
    const gchar* file;
} Side;

static GRand* rnd;
static gint R(gint n) { return g_rand_int_range(rnd, 0, n); }
static gint failures;
static glong checks;
static GString* trail; /* the steps of the round, for the report */
static gchar* read_path;

/* ------------------------------------------------------------------------- */
/* Host                                                                      */
/* ------------------------------------------------------------------------- */

static void h_message(gpointer d, const gchar* text, gboolean error) {
    g_string_append_printf(((Side*)d)->log, "msg%d[%s] ", error, text);
}
static void h_state(gpointer d) { g_string_append(((Side*)d)->log, "st "); }
static void h_cmdline_open(gpointer d, gunichar prompt, const gchar* text) {
    g_string_append_printf(((Side*)d)->log, "open[%u %s] ", prompt, text);
}
static gboolean h_ex(gpointer d, const gchar* name, gboolean bang, const gchar* args, gchar** error) {
    Side* s = d;
    g_string_append_printf(s->log, "ex[%s %d %s %d] ", name, bang, args, error != NULL);
    if (strcmp(name, "set") == 0) {
        if (g_str_has_prefix(args, "nu") || g_str_has_prefix(args, "wrap") || g_str_has_prefix(args, "nowrap")) return TRUE;
        if (g_str_has_prefix(args, "bad") && error != NULL) *error = g_strdup("E474: Invalid argument (host)");
        return FALSE;
    }
    if (strcmp(name, "write") == 0 || strcmp(name, "tabnext") == 0 || strcmp(name, "tabprevious") == 0) return TRUE;
    if (strcmp(name, "quit") == 0 || strcmp(name, "xit") == 0) {
        if (error != NULL && s->answer) *error = g_strdup("E37: No write since last change (host)");
        return TRUE;
    }
    if (strcmp(name, "edit") == 0 && error != NULL) *error = g_strdup("E32: host error");
    return FALSE;
}
static void h_scroll(gpointer d, VimScroll how, gint lines) {
    g_string_append_printf(((Side*)d)->log, "scroll[%d %d] ", how, lines);
}
static gboolean h_visible(gpointer d, gint* first, gint* last) {
    (void)d;
    *first = 2;
    *last = 9;
    return TRUE;
}
static void h_clip(gpointer d, const gchar* text) { g_string_append_printf(((Side*)d)->log, "clip[%s] ", text); }
static const gchar* h_file(gpointer d) { return ((Side*)d)->file; }
static gboolean h_def(gpointer d, const gchar* word, gboolean decl) {
    Side* s = d;
    g_string_append_printf(s->log, "def[%s %d] ", word, decl);
    return s->answer;
}
static gboolean h_jump(gpointer d, gboolean older) {
    g_string_append_printf(((Side*)d)->log, "jump[%d] ", older);
    return older;
}
static gboolean h_help(gpointer d, const gchar* word) {
    g_string_append_printf(((Side*)d)->log, "help[%s] ", word);
    return strlen(word) > 3;
}
static gboolean h_refs(gpointer d) {
    g_string_append(((Side*)d)->log, "refs ");
    return ((Side*)d)->answer;
}
static gboolean h_diag(gpointer d, gboolean fwd) {
    g_string_append_printf(((Side*)d)->log, "diag[%d] ", fwd);
    return fwd;
}
static gboolean h_pair(gpointer d, GtkTextIter* pos) {
    Side* s = d;
    g_string_append_printf(s->log, "pair[%d] ", gtk_text_iter_get_offset(pos));
    if (!s->answer || gtk_text_iter_get_char(pos) != '$') return FALSE;
    GtkTextIter p = *pos;
    while (gtk_text_iter_forward_char(&p)) {
        if (gtk_text_iter_get_char(&p) == '$') {
            *pos = p;
            return TRUE;
        }
    }
    return FALSE;
}
static gboolean h_node(gpointer d, gboolean grow, gint count) {
    Side* s = d;
    g_string_append_printf(s->log, "node[%d %d] ", grow, count);
    if (!grow) return FALSE;
    GtkTextIter a, b;
    s->api->get_cursor(s->e, &a);
    b = a;
    gtk_text_iter_set_line_offset(&a, 0);
    if (!gtk_text_iter_ends_line(&b)) gtk_text_iter_forward_to_line_end(&b);
    s->api->select(s->e, &a, &b);
    return TRUE;
}
static gboolean h_impl(gpointer d, gboolean type_def) {
    g_string_append_printf(((Side*)d)->log, "impl[%d] ", type_def);
    return type_def && ((Side*)d)->answer;
}
static gboolean h_fold(gpointer d, gunichar cmd) {
    g_string_append_printf(((Side*)d)->log, "fold[%u] ", cmd);
    return cmd == 'a' || cmd == 'o';
}

/* ------------------------------------------------------------------------- */
/* Random input                                                              */
/* ------------------------------------------------------------------------- */

static const gchar* const WORDS[] = {
    "foo", "bar", "Baz", "x", "if", "(a)", "[b, c]", "{", "}", "\"q\"", "'s'", "a.b", "0x1F", "0xff", "42", "-7",
    "007", "9", "日本", "é", "Łódź", "$", "\\", "/", "foo_bar", "end.", "Two!", "x=1;", "<tag>", "</tag>", "~",
};

static gchar* random_text(void) {
    GString* s = g_string_new(NULL);
    gint lines = 1 + R(12);
    for (gint l = 0; l < lines; l++) {
        if (l > 0) g_string_append_c(s, '\n');
        gint k = R(10);
        if (k == 0) continue; /* empty */
        if (k == 1) {
            g_string_append(s, R(2) ? "   " : "\t ");
            continue;
        }
        if (R(3) == 0) g_string_append(s, R(2) ? "    " : "\t");
        gint n = R(7);
        for (gint i = 0; i < n; i++) {
            if (i > 0) g_string_append(s, R(6) ? " " : R(2) ? "\t" : "  ");
            g_string_append(s, WORDS[R(G_N_ELEMENTS(WORDS))]);
        }
    }
    if (R(3) == 0) g_string_append_c(s, '\n');
    return g_string_free(s, FALSE);
}

static gunichar random_key(void) {
    static const gchar* normal = "hjklwbeWBE0^$GgfFtT;,%{}()HMLnN*#`'mxXsSCDYpPJrR~uU.iaIAoOvV:/?&q@zZdcy<>=K[]|_-+";
    static const gchar* text = "abcxyz ABC.,;(){}\"'-_123";
    gint k = R(100);
    if (k < 45) return (gunichar)normal[R(strlen(normal))];
    if (k < 60) return (gunichar)text[R(strlen(text))];
    if (k < 68) return '1' + R(4);
    if (k < 74) return VIM_KEY_ESC;
    if (k < 77) return VIM_KEY_CR;
    if (k < 79) return VIM_KEY_BS;
    if (k < 80) return VIM_KEY_TAB;
    if (k < 81) return VIM_KEY_DEL;
    if (k < 82) return VIM_KEY_NL;
    if (k < 84) return VIM_KEY_LEFT + R(10); /* arrows, Home, End, PageUp/Down, Insert */
    if (k < 93) return VIM_KEY_CTRL("axrovwutdnpeyfbg]cl@qhkjs"[R(25)]);
    if (k < 95) return "ab\"0+*%/:.-_AZ"[R(14)];
    if (k < 97) {
        static const gunichar odd[] = {0xE9, 0x65E5, 0x141, 0x161, 0x130, 0x100, 0x167, 0x2003, 0x1F600, 0x22};
        return odd[R(G_N_ELEMENTS(odd))];
    }
    if (k < 98) return VIM_KEY_CTRL('v'); /* Visual block mode */
    return "uU.pP"[R(5)];
}

/* Ctrl-V / Ctrl-Q then Esc or a Ctrl key would put a control character in
 * the text (Esc, Ctrl-C, Ctrl-O...): typed again by a repeat (. or an
 * Insert count) it leaves Insert mode, and a repeat holding . recurses until
 * the stack overflows, in the C as in the port (reported as a C bug). The
 * key after Ctrl-V / Ctrl-Q is a plain one. */
static gunichar after_literal(gunichar prev, gunichar k) {
    gboolean literal = prev == VIM_KEY_CTRL('v') || prev == VIM_KEY_CTRL('q');
    if (literal && (k == VIM_KEY_ESC || VIM_KEY_IS_CTRL(k))) return 'v';
    return k;
}

/* A change is repeated by replaying its keys: when the replayed command
 * fails (cj on the last line), the text it inserted runs as Normal mode
 * keys, and a . there replays the same change again, until the stack
 * overflows, in the C as in the port (reported as a C bug). So no . is
 * typed as text: in Insert or Replace mode, and inside key strings after
 * their first key, it becomes a , */
static gunichar no_dot_text(gboolean text, gunichar k) {
    return text && k == '.' ? ',' : k;
}

/* Counts stay at two digits: a third one would multiply the work (an Insert
 * repeated thousands of times, then repeated again by a .) */
static gunichar short_count(gunichar prev2, gunichar prev, gunichar k) {
    gboolean digits = g_ascii_isdigit(prev2) && g_ascii_isdigit(prev);
    return digits && g_ascii_isdigit(k) ? 'l' : k;
}

static gboolean typing_text(Side* s) {
    VimMode m = s->api->mode(s->e);
    return m == VIM_MODE_INSERT || m == VIM_MODE_REPLACE;
}

static gchar* random_keys(gboolean text) {
    GString* s = g_string_new(NULL);
    gint n = 1 + R(8);
    gunichar prev = 0, prev2 = 0;
    for (gint i = 0; i < n; i++) {
        gunichar k = short_count(prev2, prev, no_dot_text(text || i > 0, after_literal(prev, random_key())));
        g_string_append_unichar(s, k);
        prev2 = prev;
        prev = k;
    }
    return g_string_free(s, FALSE);
}

static gchar* random_range(void) {
    static const gchar* const ranges[] = {"",    "",     "%",   "1",      "2,4",   ".",     ".,+2", "$",    "'<,'>",
                                          "'a",  "/foo/", "?bar?", "\\/", "3;+1", "1,$",   "0",    "99",  "-1",
                                          ".,.+1", "'x",  "/b/+1", "2,1", "\\&"};
    return g_strdup(ranges[R(G_N_ELEMENTS(ranges))]);
}

static gchar* random_ex(void) {
    static const gchar* const cmds[] = {
        "s/foo/X/", "s/o/0/g", "s/o/0/gg", "&g", "s/a\\(.\\)/\\1\\1/ge", "s/x/~/", "s//Y/n", "s", "&&", "~", "s/\\d\\+/N/gi 2",
        "g/foo/d", "g/a/s/a/b/", "v/x/normal Ax", "g//p", "g/^$/d", "d", "d a", "d 2", "y b", "y 3", "yank A",
        "m 0", "m $", "m 2", "t .", "copy 0", "co 3", "j", "j!", "j 3", ">", "> 2", "<<", ">>2", "normal dd",
        "norm! Ahi", "sort", "sort!", "sort n", "sort u", "sort i", "retab", "retab 4", "set ts=4", "set sw=2 et",
        "set noet", "set invhls", "set ic?", "set ts", "set ts+=2", "set sts=-1", "set tw^=2", "set cb=", "set cb=unnamedplus",
        "set nu", "set bad", "set wat", "set noic scs", "set", "set all", "reg", "registers a\"", "marks", "ju",
        "jumps", "mark a", "k b", "ce", "ri 20", "le 2", "center 10", "p", "print", "=", "file", "noh", "u",
        "redo", "w", "q", "x", "e", "foo", "tabnext", "r", "r !printf 'x\\ny'", "r !exit 3", "r nofile.txt",
        "r READ", "pu", "pu! a", "put +", "d _", "s/(/[/g", "s/$/;/", "s/^/  /", "1", "$", "+3", "'a", "/x/",
        "undo", "s/\\v(\\w+)/<\\1>/", "g/b/m0", "g!/a/j", "*", "help", ">>>", "4<", "yank", "nohlsearch"};
    gchar* r = random_range();
    const gchar* c = cmds[R(G_N_ELEMENTS(cmds))];
    gchar* out;
    if (strcmp(c, "r READ") == 0) out = g_strdup_printf("%sr %s", r, read_path);
    else out = g_strdup_printf("%s%s%s", R(8) == 0 ? ":" : "", R(3) == 0 ? r : "", c);
    g_free(r);
    return out;
}

static gchar* random_pattern(void) {
    static const gchar* const pats[] = {"foo", "b", "a\\|x", "\\<x\\>", "[0-9]\\+", "", "^", "$", "\\(", "日",
                                        "Ba", "\\cbaz", "o\\{2}", "e\\.", "nomatch"};
    return g_strdup(pats[R(G_N_ELEMENTS(pats))]);
}

/* ------------------------------------------------------------------------- */
/* Comparison                                                                */
/* ------------------------------------------------------------------------- */

static void tag_ranges(GString* s, GtkTextBuffer* buf, const gchar* name) {
    GtkTextTag* tag = gtk_text_tag_table_lookup(gtk_text_buffer_get_tag_table(buf), name);
    g_string_append_printf(s, " %s:", name);
    if (tag == NULL) return;
    GtkTextIter it;
    gtk_text_buffer_get_start_iter(buf, &it);
    do {
        if (gtk_text_iter_starts_tag(&it, tag) || gtk_text_iter_ends_tag(&it, tag)) {
            g_string_append_printf(s, "%d,", gtk_text_iter_get_offset(&it));
        }
    } while (gtk_text_iter_forward_to_tag_toggle(&it, tag));
    if (gtk_text_iter_ends_tag(&it, tag)) g_string_append_printf(s, "%d", gtk_text_iter_get_offset(&it));
}

static gchar* snapshot(Side* s) {
    GString* o = g_string_new(NULL);
    GtkTextIter a, b;
    gtk_text_buffer_get_bounds(s->buf, &a, &b);
    gchar* text = gtk_text_buffer_get_text(s->buf, &a, &b, TRUE);
    g_string_append_printf(o, "text[%s]\n", text);
    g_free(text);
    GtkTextIter ins, bound;
    gtk_text_buffer_get_iter_at_mark(s->buf, &ins, gtk_text_buffer_get_insert(s->buf));
    gtk_text_buffer_get_iter_at_mark(s->buf, &bound, gtk_text_buffer_get_selection_bound(s->buf));
    s->api->get_cursor(s->e, &a);
    gchar* pend = s->api->pending_keys(s->e);
    g_string_append_printf(o, "cur %d bound %d get %d mode %d [%s] pend[%s] rec %u mod %d undoing %d\n",
                           gtk_text_iter_get_offset(&ins), gtk_text_iter_get_offset(&bound),
                           gtk_text_iter_get_offset(&a), s->api->mode(s->e), s->api->mode_label(s->e), pend,
                           s->api->recording(s->e), gtk_text_buffer_get_modified(s->buf), s->api->undoing(s->e));
    g_free(pend);
    if (s->api->visual_range(s->e, &a, &b)) {
        g_string_append_printf(o, "vis %d-%d\n", gtk_text_iter_get_offset(&a), gtk_text_iter_get_offset(&b));
    }
    const gchar* names = "\"0123456789abxz-.:/+*%AZ_q";
    for (const gchar* p = names; *p; p++) {
        gboolean lw = 7;
        const gchar* r = s->api->reg(s->e, (gunichar)*p, &lw);
        if (r != NULL) g_string_append_printf(o, "r%c%d[%s] ", *p, lw, r);
    }
    g_string_append_printf(o, "\nr0? %d\n", s->api->reg(s->e, 0, NULL) != NULL);
    VimOptions* op = s->api->options(s->e);
    g_string_append_printf(o, "opt %d %d %d %d %d %d %d %d %d %d %d %d %d %d\n", op->ignorecase, op->smartcase,
                           op->hlsearch, op->incsearch, op->wrapscan, op->expandtab, op->autoindent, op->autoread,
                           op->unnamedplus, op->shiftwidth, op->tabstop, op->softtabstop, op->textwidth,
                           op->fixendofline);
    tag_ranges(o, s->buf, "vim-visual");
    tag_ranges(o, s->buf, "vim-search");
    tag_ranges(o, s->buf, "vim-incsearch");
    g_string_append_printf(o, "\nlog %s", s->log->str);
    g_string_truncate(s->log, 0);
    return g_string_free(o, FALSE);
}

static gboolean same(const gchar* what, gchar* c, gchar* r) {
    checks++;
    gboolean ok = g_strcmp0(c, r) == 0;
    if (!ok && failures++ < 5) {
        printf("DIFF %s\n  steps: %.3000s\n  C:    %.4000s\n  Rust: %.4000s\n", what, trail->str, c, r);
    }
    g_free(c);
    g_free(r);
    return ok;
}

/* The last snapshots both sides agreed on (DIFF_HISTORY=n: shown with a difference) */
#define HIST 40
static gchar* hist[HIST];
static gint hist_n;

static gboolean compare(Side* c, Side* r, const gchar* what) {
    gchar* sc = snapshot(c);
    gchar* keep = g_strdup_printf("== %s\n%s", what, sc);
    gboolean ok = same(what, sc, snapshot(r));
    if (!ok && failures <= 1 && g_getenv("DIFF_HISTORY") != NULL) {
        gint n = MIN(atoi(g_getenv("DIFF_HISTORY")), MIN(hist_n, HIST));
        for (gint i = n; i >= 1; i--) printf("%s\n", hist[(hist_n - i) % HIST]);
    }
    g_free(hist[hist_n % HIST]);
    hist[hist_n++ % HIST] = keep;
    return ok;
}

/* ------------------------------------------------------------------------- */
/* Steps                                                                     */
/* ------------------------------------------------------------------------- */

/* What GtkTextView does with a key the engine leaves to it */
static void view_key(Side* s, gunichar k) {
    GtkTextBuffer* buf = s->buf;
    GtkTextIter cur;
    gtk_text_buffer_get_iter_at_mark(buf, &cur, gtk_text_buffer_get_insert(buf));
    VimMode m = s->api->mode(s->e);
    if (m != VIM_MODE_INSERT && m != VIM_MODE_REPLACE) return;
    if (k == VIM_KEY_BS) {
        gtk_text_buffer_backspace(buf, &cur, TRUE, TRUE);
    } else if (k == VIM_KEY_DEL) {
        GtkTextIter t = cur;
        if (gtk_text_iter_forward_char(&t)) {
            gtk_text_buffer_begin_user_action(buf);
            gtk_text_buffer_delete(buf, &cur, &t);
            gtk_text_buffer_end_user_action(buf);
        }
    } else if (k == VIM_KEY_TAB) {
        gtk_text_buffer_insert_interactive_at_cursor(buf, "\t", -1, TRUE);
    } else if (!VIM_KEY_IS_SPECIAL(k) && k >= ' ') {
        gchar u[8] = {0};
        g_unichar_to_utf8(k, u);
        gtk_text_buffer_insert_interactive_at_cursor(buf, u, -1, TRUE);
    }
}

static gboolean has_cmdline_host;

static void step(Side* c, Side* r) {
    gint k = R(1000);
    gchar* what = NULL;
    static gunichar prev_key, prev_key2;
    if (k < 760) {
        gunichar key = no_dot_text(typing_text(c), after_literal(prev_key, random_key()));
        key = short_count(prev_key2, prev_key, key);
        /* $ in Visual block mode: the block goes to each line end */
        if (c->api->mode(c->e) == VIM_MODE_VISUAL_BLOCK && R(8) == 0) key = '$';
        prev_key2 = prev_key;
        prev_key = key;
        g_string_append_unichar(trail, key < 0xE000 ? key : 0xB7);
        gboolean hc = c->api->feed(c->e, key);
        gboolean hr = r->api->feed(r->e, key);
        same("feed returns", g_strdup_printf("%d", hc), g_strdup_printf("%d", hr));
        if (!hc) view_key(c, key);
        if (!hr) view_key(r, key);
        what = g_strdup_printf("key %u", key);
    } else if (k < 790) {
        gchar* keys = random_keys(typing_text(c));
        g_string_append_printf(trail, "{keys %s}", keys);
        c->api->feed_keys(c->e, keys);
        r->api->feed_keys(r->e, keys);
        what = g_strdup_printf("keys %s", keys);
        g_free(keys);
    } else if (k < 860) {
        gchar* ex = random_ex();
        g_string_append_printf(trail, "{ex %s}", ex);
        c->api->ex(c->e, ex);
        r->api->ex(r->e, ex);
        what = g_strdup_printf("ex %s", ex);
        g_free(ex);
    } else if (k < 900) {
        /* Command line typed in the host entry */
        if (c->api->mode(c->e) != VIM_MODE_CMDLINE) {
            gunichar p = "/?:"[R(3)];
            c->api->feed(c->e, p);
            r->api->feed(r->e, p);
        }
        gchar* text = R(2) ? random_pattern() : random_ex();
        gint how = R(6);
        if (how == 0) {
            c->api->changed(c->e, text);
            r->api->changed(r->e, text);
        } else if (how == 1) {
            gint dir = R(2) ? -1 : 1;
            const gchar* prefix = R(2) ? text : "";
            gchar* hc = c->api->history(c->e, dir, prefix);
            gchar* hr = r->api->history(r->e, dir, prefix);
            same("history", hc, hr);
        } else if (how == 2) {
            gsize wc = 0, wr = 0;
            gchar** mc = c->api->matches(c->e, text, &wc);
            gchar** mr = r->api->matches(r->e, text, &wr);
            gchar* jc = mc != NULL ? g_strjoinv(",", mc) : g_strdup("(null)");
            gchar* jr = mr != NULL ? g_strjoinv(",", mr) : g_strdup("(null)");
            same("matches", g_strdup_printf("%s @%zu", jc, wc), g_strdup_printf("%s @%zu", jr, wr));
            g_free(jc);
            g_free(jr);
            g_strfreev(mc);
            g_strfreev(mr);
        } else if (how == 3) {
            c->api->cancel(c->e);
            r->api->cancel(r->e);
        } else {
            c->api->submit(c->e, text);
            r->api->submit(r->e, text);
        }
        g_string_append_printf(trail, "{cl%d %s}", how, text);
        what = g_strdup_printf("cmdline %d %s", how, text);
        g_free(text);
    } else if (k < 915) {
        static const gchar* const clips[] = {"clip", "line\n", "a\nb", "", "日\n\n"};
        const gchar* t = clips[R(G_N_ELEMENTS(clips))];
        c->api->clipboard_changed(c->e, t);
        r->api->clipboard_changed(r->e, t);
        g_string_append_printf(trail, "{clip %s}", t);
        what = g_strdup("clipboard");
    } else if (k < 935) {
        /* Mouse: a click or a drag selection */
        gint n = gtk_text_buffer_get_char_count(c->buf);
        gint a = R(n + 1), b = R(3) ? a : R(n + 1);
        Side* sides[2] = {c, r};
        for (gint i = 0; i < 2; i++) {
            GtkTextIter ia, ib;
            gtk_text_buffer_get_iter_at_offset(sides[i]->buf, &ia, a);
            gtk_text_buffer_get_iter_at_offset(sides[i]->buf, &ib, b);
            gtk_text_buffer_select_range(sides[i]->buf, &ib, &ia);
        }
        g_string_append_printf(trail, "{mouse %d %d}", a, b);
        what = g_strdup_printf("mouse %d %d", a, b);
    } else if (k < 950) {
        /* An outside edit (an Org command, a paste), in a user action or not */
        gint n = gtk_text_buffer_get_char_count(c->buf);
        gint a = R(n + 1), b = MIN(n, a + R(3));
        gboolean action = R(2);
        const gchar* t = R(2) ? "ins" : "";
        Side* sides[2] = {c, r};
        for (gint i = 0; i < 2; i++) {
            GtkTextIter ia, ib;
            if (action) gtk_text_buffer_begin_user_action(sides[i]->buf);
            gtk_text_buffer_get_iter_at_offset(sides[i]->buf, &ia, a);
            gtk_text_buffer_get_iter_at_offset(sides[i]->buf, &ib, b);
            gtk_text_buffer_delete(sides[i]->buf, &ia, &ib);
            gtk_text_buffer_insert(sides[i]->buf, &ia, t, -1);
            if (action) gtk_text_buffer_end_user_action(sides[i]->buf);
        }
        g_string_append_printf(trail, "{edit %d %d %s %d}", a, b, t, action);
        what = g_strdup("outside edit");
    } else if (k < 960) {
        gtk_text_buffer_set_modified(c->buf, FALSE);
        gtk_text_buffer_set_modified(r->buf, FALSE);
        g_string_append(trail, "{save}");
        what = g_strdup("save");
    } else if (k < 970) {
        gint how = R(3);
        if (how == 0) {
            c->api->reset(c->e);
            r->api->reset(r->e);
        } else if (how == 1) {
            same("cancel_pending", g_strdup_printf("%d", c->api->cancel_pending(c->e)),
                 g_strdup_printf("%d", r->api->cancel_pending(r->e)));
        } else {
            gint n = gtk_text_buffer_get_char_count(c->buf);
            gint a = R(n + 1), b = R(n + 1);
            Side* sides[2] = {c, r};
            for (gint i = 0; i < 2; i++) {
                GtkTextIter ia, ib;
                gtk_text_buffer_get_iter_at_offset(sides[i]->buf, &ia, a);
                gtk_text_buffer_get_iter_at_offset(sides[i]->buf, &ib, b);
                sides[i]->api->select(sides[i]->e, &ia, &ib);
            }
        }
        g_string_append_printf(trail, "{reset%d}", how);
        what = g_strdup_printf("reset %d", how);
    } else if (k < 985) {
        VimOptions* oc = c->api->options(c->e);
        VimOptions* or = r->api->options(r->e);
        gint which = R(8), v = R(10) - 2;
        gint* fc[] = {&oc->tabstop, &oc->shiftwidth, &oc->softtabstop, &oc->textwidth, &oc->expandtab,
                      &oc->autoindent, &oc->wrapscan, &oc->ignorecase};
        gint* fr[] = {&or->tabstop, &or->shiftwidth, &or->softtabstop, &or->textwidth, &or->expandtab,
                      &or->autoindent, &or->wrapscan, &or->ignorecase};
        if (which == 0 && v <= 0) v = 3; /* tabstop 0 divides by zero in both */
        if (which >= 4) v = v & 1;
        *fc[which] = v;
        *fr[which] = v;
        g_string_append_printf(trail, "{opt %d=%d}", which, v);
        what = g_strdup("option");
    } else {
        /* Insert mode typing through the text view (the engine records it) */
        const gchar* t = R(2) ? "word" : "\n";
        Side* sides[2] = {c, r};
        for (gint i = 0; i < 2; i++) {
            VimMode m = sides[i]->api->mode(sides[i]->e);
            if (m == VIM_MODE_INSERT || m == VIM_MODE_REPLACE) {
                gtk_text_buffer_insert_interactive_at_cursor(sides[i]->buf, t, -1, TRUE);
            }
        }
        g_string_append(trail, "{type}");
        what = g_strdup("type");
    }
    (void)has_cmdline_host;
    compare(c, r, what);
    g_free(what);
}


static void setup(Side* s, const Api* api, const VimHost* host, const gchar* text, gboolean answer, const gchar* file) {
    s->api = api;
    s->buf = gtk_text_buffer_new(NULL);
    gtk_text_buffer_set_text(s->buf, text, -1);
    gtk_text_buffer_set_modified(s->buf, FALSE);
    s->log = g_string_new(NULL);
    s->answer = answer;
    s->file = file;
    s->e = api->new_(s->buf, host, s);
}

static void teardown(Side* s) {
    s->api->free_(s->e);
    g_object_unref(s->buf);
    g_string_free(s->log, TRUE);
}

int main(int argc, char** argv) {
    gint rounds = argc > 1 ? atoi(argv[1]) : 10;
    rnd = g_rand_new_with_seed(argc > 2 ? atoi(argv[2]) : 1);
    read_path = g_build_filename(g_get_tmp_dir(), "diff_vim_engine_read.txt", NULL);
    g_file_set_contents(read_path, "read one\nread two", -1, NULL);
    trail = g_string_new(NULL);
    for (gint round = 0; round < rounds; round++) {
        VimHost host = {0};
        host.message = h_message;
        host.state_changed = h_state;
        if (R(2)) host.cmdline_open = h_cmdline_open;
        if (R(4)) host.ex_command = h_ex;
        host.scroll = h_scroll;
        if (R(2)) host.visible_lines = h_visible;
        host.clipboard_set = h_clip;
        if (R(3)) host.file_name = h_file;
        if (R(2)) {
            host.goto_definition = h_def;
            host.jump_history = h_jump;
            host.keyword_help = h_help;
            host.references = h_refs;
            host.diagnostic_step = h_diag;
            host.match_pair = h_pair;
            host.select_node = h_node;
            host.goto_implementation = h_impl;
            host.fold = h_fold;
        }
        has_cmdline_host = host.cmdline_open != NULL;
        gboolean answer = R(2);
        static const gchar* const files[] = {NULL, "", "/tmp/vimdiff/x.txt", "rel.c"};
        const gchar* file = files[R(4)];
        gchar* text = random_text();
        Side c, r;
        setup(&c, &C_API, &host, text, answer, file);
        setup(&r, &R_API, &host, text, answer, file);
        g_string_assign(trail, "");
        compare(&c, &r, "new");
        /* A round ends early when the text grew past 20000 characters */
        for (gint i = 0; i < 800 && failures < 5 && gtk_text_buffer_get_char_count(c.buf) < 20000; i++) step(&c, &r);
        teardown(&c);
        teardown(&r);
        g_free(text);
    }
    g_unlink(read_path);
    printf("%s: %d rounds, %ld checks, %d differences\n", failures ? "FAIL" : "OK", rounds, checks, failures);
    return failures ? 1 : 0;
}
