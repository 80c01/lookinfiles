/* Differential test: old C task_parse (c_*) vs the Rust port */
#include "tasks/task_parse.h"

#include <stdio.h>
#include <string.h>

TaskParser* c_task_parser_new(const gchar* dir);
void c_task_parser_free(TaskParser* p);
gboolean c_task_parser_add_matcher(TaskParser* p, const gchar* pattern);
guint c_task_parser_feed(TaskParser* p, const gchar* line);
guint c_task_parser_finish(TaskParser* p);
const GPtrArray* c_task_parser_messages(const TaskParser* p);
guint c_task_parser_count(const TaskParser* p, TaskMsgKind kind);
gchar* c_task_parse_clean_line(const gchar* line);

static GRand* rnd;
static gint R(gint n) { return g_rand_int_range(rnd, 0, n); }
static gint failures;

static void same(const gchar* what, const gchar* input, gchar* c, gchar* r) {
    if (g_strcmp0(c, r) != 0 && failures++ < 5) printf("DIFF %s\n  input: %s\n  C:    %s\n  Rust: %s\n", what, input, c, r);
    g_free(c);
    g_free(r);
}

static const gchar* LINES[] = {
    "src/main.c:12:5: error: 'x' undeclared",
    "src/main.c:12:5: note: each undeclared",
    "src/util.h:7:13: warning: unused [-Wunused-function]",
    "src/main.c:20: error: no column",
    "main.c:3: fatal error : stdio.h missing",
    "  C:\\proj\\a.c:4:1: remark: windows",
    "make: *** [Makefile:12: build/main.o] Error 1",
    "make[1]: Entering directory '/proj/sub'",
    "make[2]: Entering directory '/abs/other'",
    "make[1]: Leaving directory '/proj/sub'",
    "ninja: Entering directory `build'",
    "gmake.exe[3]: Entering directory \xe2\x80\x98rel/dir\xe2\x80\x99",
    "/usr/bin/ld: main.c:5: undefined reference to `f'",
    "collect2: error: ld returned 1 exit status",
    "ld.lld: error: undefined symbol: f",
    "error[E0308]: mismatched types",
    "warning: unused variable: `x`",
    "error: could not compile `app`",
    "  --> src/main.rs:4:9",
    "   --> src/lib.rs:10:1",
    "thread 'main' panicked at src/main.rs:2:5:",
    "attempt to divide by zero",
    "thread 'main' panicked at 'boom', src/x.rs:7:3",
    "src/a.ts(3,7): error TS2322: Type 'x' is not assignable",
    "src/b.ts:4:2 - warning TS6133: unused",
    "my file.ts(1,1): error TS1: spaced",
    "/proj/src/app.js",
    "C:/proj/win.js",
    "  4:10  error  'a' is defined but never used  no-unused-vars",
    "  12:1  warning  Missing semicolon  semi  ",
    "Traceback (most recent call last):",
    "  File \"/proj/app.py\", line 12, in <module>",
    "  File \"/usr/lib/python3/site-packages/lib.py\", line 99, in f",
    "  File \"<frozen importlib._bootstrap>\", line 1, in x",
    "  File \"rel/mod.py\", line 3, in g",
    "    raise ValueError(\"bad\")",
    "ValueError: bad",
    "x.py:12: DeprecationWarning: old",
    "x.py:13: UserWarning:no space",
    "Note:12: plain word",
    "12:30: time of day",
    "a.c:99999999999:1: error: huge line",
    "",
    "   ",
    "\x1b[1;31msrc/c.c:1:2:\x1b[0m \x1b[1merror:\x1b[0m coloured",
    "10%\r20%\rsrc/d.c:2:3: warning: progress",
    "\x1b]8;;file:///x\x07link\x1b]8;;\x1b\\ text",
    "trailing\r",
    "bad \xff\xfe utf8.c:1:1: error: x",
    "[WARN] lib/a.lua line 4, col 2: shadowed",
    "[ERROR] lib/b.lua line 9: nil call",
    "[note] lib/c.lua line 0: zero line",
    "[Hint] lib/d.lua line 2:",
    "\x1b",
    "\x1b[",
    "\x1b]unterminated",
};

static gchar* random_line(void) {
    GString* s = g_string_new(NULL);
    if (R(8) == 0) {
        /* noise */
        static const gchar* P[] = { ":", "1", "a", ".c", "/", "\\", " ", "\t", "\x1b[", "m", "\r", "error", "warning",
                                    "(", ")", ",", "-->", "'", "\"", "File", "line", "panicked at ", "TS1", "é", "\xff" };
        gint n = R(12);
        for (gint i = 0; i < n; i++) g_string_append(s, P[R(G_N_ELEMENTS(P))]);
    } else {
        g_string_append(s, LINES[R(G_N_ELEMENTS(LINES))]);
        if (R(10) == 0) g_string_insert(s, R((gint)s->len + 1), R(2) ? "\x1b[0m" : "\r");
    }
    return g_string_free(s, FALSE);
}

static gchar* dump(const GPtrArray* msgs, guint e, guint w, guint n) {
    GString* s = g_string_new(NULL);
    g_string_append_printf(s, "counts %u/%u/%u;", e, w, n);
    for (guint i = 0; i < msgs->len; i++) {
        const TaskMessage* m = g_ptr_array_index(msgs, i);
        g_string_append_printf(s, "{%d|%s|%d|%d|%s|%u}", m->kind, m->file ? m->file : "NULL", m->line, m->column, m->text,
                               m->output_line);
    }
    return g_string_free(s, FALSE);
}

static const gchar* MATCHERS[] = {
    "^\\[(?<severity>\\w+)\\] (?<file>\\S+) line (?<line>\\d+)(?:, col (?<column>\\d+))?: (?<message>.*)$",
    "^(?<file>[^:]+):(?<line>\\d+)",
    "(",
    "^(?<file>.*)$",
    "(?<line>\\d+) (?<file>x)",
};

int main(int argc, char** argv) {
    gint iters = argc > 1 ? atoi(argv[1]) : 3000;
    rnd = g_rand_new_with_seed(argc > 2 ? atoi(argv[2]) : 42);
    gint total = 0;
    for (gint it = 0; it < iters; it++) {
        static const gchar* DIRS[] = { "/proj", "/proj/", "rel", NULL, "/" };
        const gchar* dir = DIRS[R(G_N_ELEMENTS(DIRS))];
        TaskParser* pc = c_task_parser_new(dir);
        TaskParser* pr = task_parser_new(dir);
        gint nm = R(3) == 0 ? R(3) : 0;
        for (gint i = 0; i < nm; i++) {
            const gchar* m = R(8) ? MATCHERS[R(G_N_ELEMENTS(MATCHERS))] : NULL;
            same("add_matcher", m ? m : "NULL", g_strdup_printf("%d", c_task_parser_add_matcher(pc, m)),
                 g_strdup_printf("%d", task_parser_add_matcher(pr, m)));
        }
        gint n = R(40);
        GString* input = g_string_new(NULL);
        for (gint i = 0; i < n; i++) {
            gchar* line = R(50) ? random_line() : NULL;
            g_string_append_printf(input, "%s\\n", line ? line : "(NULL)");
            same("clean_line", line ? line : "NULL", c_task_parse_clean_line(line), task_parse_clean_line(line));
            guint ac = c_task_parser_feed(pc, line);
            guint ar = task_parser_feed(pr, line);
            same("feed", input->str, g_strdup_printf("%u", ac), g_strdup_printf("%u", ar));
            g_free(line);
        }
        guint fc = c_task_parser_finish(pc);
        guint fr = task_parser_finish(pr);
        same("finish", input->str, g_strdup_printf("%u", fc), g_strdup_printf("%u", fr));
        total += c_task_parser_messages(pc)->len;
        same("messages", input->str,
             dump(c_task_parser_messages(pc), c_task_parser_count(pc, 0), c_task_parser_count(pc, 1), c_task_parser_count(pc, 2) + c_task_parser_count(pc, 7) + c_task_parser_count(pc, -1)),
             dump(task_parser_messages(pr), task_parser_count(pr, 0), task_parser_count(pr, 1), task_parser_count(pr, 2) + task_parser_count(pr, 7) + task_parser_count(pr, -1)));
        g_string_free(input, TRUE);
        c_task_parser_free(pc);
        task_parser_free(pr);
    }
    printf("%d iterations, %d differences (%d messages)\n", iters, failures, total);
    return failures != 0;
}
