/* Differential test of code_symbol (tools/rust_difftest.sh src/code/code_symbol.c):
 * the old C (c_code_*) and the Rust (code_*) on the same random inputs:
 * file names of every extension of the table and variants (upper case,
 * .C/.H, no extension, a leading dot, folders with dots, well-known names,
 * NULL); #! lines (env and its options, paths, versions such as python3,
 * spaces, tabs, \v, CR, NUL bytes, no newline, short texts, lengths -1
 * and cut); every language and out-of-range ones for families and names;
 * every kind for names and masks (shifts past 31); code points for word
 * characters; lines of ASCII, UTF-8, invalid bytes, digits, '-', '$',
 * ':', '?', '!', '=' with every index (and out of range) and language
 * for the word at the cursor (NULL outputs too); whole-word searches;
 * symbols made (names cut by a NUL, lines with tabs, CR, \v, invalid
 * UTF-8, NULL), copied (signature set or not) and freed.
 *
 * usage: run <rounds> <seed> */
#include "code/code_symbol.h"

#include <string.h>

CodeLang c_code_lang_from_name(const gchar* name);
CodeLang c_code_lang_detect(const gchar* name, const gchar* text, gssize len);
CodeLang c_code_lang_family(CodeLang lang);
const gchar* c_code_lang_name(CodeLang lang);
const gchar* c_code_symbol_kind_name(CodeSymbolKind kind);
gboolean c_code_symbol_kind_in(CodeSymbolKind kind, guint kinds);
gboolean c_code_is_word_char(CodeLang lang, gunichar c);
gboolean c_code_word_at(const gchar* line, gssize len, gint index, CodeLang lang, gint* start, gint* end);
gboolean c_code_text_has_word(const gchar* text, gsize len, const gchar* word, CodeLang lang);
CodeSymbol* c_code_symbol_new(const gchar* name, gsize name_len, CodeSymbolKind kind, gboolean declaration, gint line,
                              gint column, const gchar* line_text, gsize line_len);
CodeSymbol* c_code_symbol_copy(const CodeSymbol* sym);
void c_code_symbol_free(CodeSymbol* sym);

static GRand* rnd;
static guint64 checks, differences;

static gint pick(gint n) {
    return g_rand_int_range(rnd, 0, n);
}

static void same(const gchar* what, guint round, const gchar* c, const gchar* r) {
    checks++;
    if (g_strcmp0(c, r) != 0) {
        differences++;
        if (differences < 20) g_print("DIFF %s round %u\n  C:    %s\n  Rust: %s\n", what, round, c, r);
    }
}

static void same_free(const gchar* what, guint round, gchar* c, gchar* r) {
    same(what, round, c, r);
    g_free(c);
    g_free(r);
}

static const gchar* exts[] = { "c", "h", "cc", "cpp", "cxx", "c++", "hh", "hpp", "hxx", "h++", "ipp", "tpp", "inl",
                               "ino", "java", "cs", "py", "pyw", "pyi", "sh", "bash", "zsh", "ksh", "dash", "js",
                               "mjs", "cjs", "jsx", "ts", "tsx", "mts", "cts", "go", "rs", "lua", "rb", "rake",
                               "gemspec", "mk", "mak", "m", "mm", "php", "phtml", "pl", "pm", "kt", "kts", "swift",
                               "scala", "sc", "dart", "hs", "ex", "exs", "erl", "hrl", "jl", "r", "tcl", "tex", "ltx",
                               "latex", "sty", "cls", "bib", "C", "H", "Cpp", "PY", "txt", "", "x", "cP", "hH" };
static const gchar* known[] = { "Makefile", "makefile", "GNUmakefile", "Rakefile", "Gemfile", ".bashrc",
                                ".bash_profile", ".profile", ".zshrc", ".kshrc", "MAKEFILE", "Makefile.am", ".c",
                                "", "a.b.c", "noext" };

static gchar* random_name(void) {
    const gchar* dir = (const gchar*[]){ "", "src/", "/a.b/", "x.py/", "./" }[pick(5)];
    if (pick(4) == 0) return g_strconcat(dir, known[pick(G_N_ELEMENTS(known))], NULL);
    return g_strconcat(dir, pick(6) == 0 ? "" : "file", pick(8) == 0 ? "" : ".", exts[pick(G_N_ELEMENTS(exts))], NULL);
}

static gchar* random_shebang(gsize* len) {
    static const gchar* interps[] = { "/bin/sh", "/bin/bash", "zsh", "/usr/bin/ksh", "dash", "/usr/bin/python3",
                                      "python", "python2.7", "pythonx", "/usr/bin/node", "deno", "bun", "lua5.4",
                                      "luajit", "ruby", "make", "perl", "php", "tclsh", "wish", "awk", "env",
                                      "/usr/bin/env", "-S", "-f", "", "bash/", "/" };
    static const gchar* seps[] = { " ", "\t", "  ", "\v", "\r", " \t " };
    GString* s = g_string_new(pick(10) == 0 ? "#" : pick(10) == 0 ? "!#" : "#!");
    if (pick(3) == 0) g_string_append(s, seps[pick(G_N_ELEMENTS(seps))]);
    for (gint i = pick(4); i >= 0; i--) {
        g_string_append(s, interps[pick(G_N_ELEMENTS(interps))]);
        if (pick(5) == 0) g_string_append_c(s, '\0');
        g_string_append(s, seps[pick(G_N_ELEMENTS(seps))]);
    }
    if (pick(2) == 0) g_string_append(s, pick(2) == 0 ? "\nprint(1)\n" : "\n");
    *len = s->len;
    return g_string_free(s, FALSE);
}

static gchar* random_line(gsize* len) {
    static const gchar* parts[] = { "foo", "bar_baz", "x1", "42", "3abc", "é", "日本", "\xff", "\xc3", "\xe2\x82",
                                    "-", "--", "$", ":", "?", "!", "=", " ", "\t", "(", ")", "\\label{sec:a}",
                                    "empty?", "save!", "x?=", "a-b", "-c-", "$el", "_", "\r", "\v", "\0", "ü1" };
    GString* s = g_string_new(NULL);
    for (gint i = pick(8); i > 0; i--) {
        const gchar* p = parts[pick(G_N_ELEMENTS(parts))];
        g_string_append_len(s, p, p[0] == '\0' ? 1 : (gssize)strlen(p));
    }
    *len = s->len;
    return g_string_free(s, FALSE);
}

static gchar* symbol_text(const CodeSymbol* s) {
    if (s == NULL) return g_strdup("NULL");
    return g_strdup_printf("%s|%d|%d|%d|%d|%s|%s", s->name != NULL ? s->name : "(NULL)", s->kind, s->declaration,
                           s->line, s->column, s->text, s->signature != NULL ? s->signature : "(NULL)");
}

static void test_one(guint round) {
    gchar* name = pick(20) == 0 ? NULL : random_name();
    same_free("lang_from_name", round, g_strdup_printf("%d", c_code_lang_from_name(name)),
              g_strdup_printf("%d", code_lang_from_name(name)));
    gsize len = 0;
    gchar* text = random_shebang(&len);
    const gchar* dname = pick(2) == 0 ? name : "noext";
    gssize l = pick(4) == 0 ? -1 : pick(4) == 0 ? (gssize)pick((gint)len + 1) : (gssize)len;
    const gchar* t = pick(20) == 0 ? NULL : text;
    CodeLang da = c_code_lang_detect(dname, t, l), db = code_lang_detect(dname, t, l);
    gchar* shown = t != NULL ? g_strescape(t, NULL) : g_strdup("NULL"); /* up to a NUL */
    same_free("lang_detect", round, g_strdup_printf("%d (%s, %" G_GSSIZE_FORMAT ")", da, shown, l),
              g_strdup_printf("%d (%s, %" G_GSSIZE_FORMAT ")", db, shown, l));
    g_free(shown);
    g_free(text);
    g_free(name);

    CodeLang lang = pick(8) == 0 ? (CodeLang)(pick(40) - 5) : (CodeLang)pick(CODE_LANG_LAST + 1);
    same_free("lang_family", round, g_strdup_printf("%d", c_code_lang_family(lang)),
              g_strdup_printf("%d", code_lang_family(lang)));
    same("lang_name", round, c_code_lang_name(lang), code_lang_name(lang));
    CodeSymbolKind kind = pick(6) == 0 ? (CodeSymbolKind)(pick(80) - 10) : (CodeSymbolKind)pick(CODE_SYM_N_KINDS);
    same("kind_name", round, c_code_symbol_kind_name(kind), code_symbol_kind_name(kind));
    guint kinds = pick(4) == 0 ? 0 : pick(2) == 0 ? g_rand_int(rnd) : 1u << pick(32);
    same_free("kind_in", round, g_strdup_printf("%d", c_code_symbol_kind_in(kind, kinds)),
              g_strdup_printf("%d", code_symbol_kind_in(kind, kinds)));
    static const gunichar chars[] = { '_', '$', '-', ':', 'a', 'Z', '0', ' ', '?', 0xe9, 0x65e5, 0x2160, 0x0660,
                                      0x200d, 0, (gunichar)-1, (gunichar)-2, 0x10ffff, 0x110000 };
    gunichar ch = pick(3) == 0 ? (gunichar)pick(0x3000) : chars[pick(G_N_ELEMENTS(chars))];
    same_free("is_word_char", round, g_strdup_printf("%d", c_code_is_word_char(lang, ch)),
              g_strdup_printf("%d", code_is_word_char(lang, ch)));

    gchar* line = random_line(&len);
    gssize ll = pick(6) == 0 ? -1 : (gssize)len;
    gint index = pick(8) == 0 ? pick(5) - 2 + (gint)len : pick((gint)len + 2) - (pick(10) == 0 ? 1 : 0);
    gint sa = -7, ea = -7, sb = -7, eb = -7;
    gboolean with = pick(5) > 0;
    const gchar* lp = pick(30) == 0 ? NULL : line;
    gboolean a = c_code_word_at(lp, ll, index, lang, with ? &sa : NULL, with ? &ea : NULL);
    gboolean b = code_word_at(lp, ll, index, lang, with ? &sb : NULL, with ? &eb : NULL);
    same_free("word_at", round, g_strdup_printf("%d %d %d", a, sa, ea), g_strdup_printf("%d %d %d", b, sb, eb));
    static const gchar* words[] = { "foo", "bar", "x1", "a", "b", "sec:a", "label", "-c", "c", "save", "é", "", NULL };
    const gchar* word = words[pick(G_N_ELEMENTS(words))];
    const gchar* tx = pick(30) == 0 ? NULL : line;
    gsize tl = pick(5) == 0 ? (gsize)pick((gint)len + 1) : len;
    same_free("text_has_word", round, g_strdup_printf("%d", c_code_text_has_word(tx, tl, word, lang)),
              g_strdup_printf("%d", code_text_has_word(tx, tl, word, lang)));

    /* Symbols */
    gsize nl = 0;
    gchar* sname = random_line(&nl);
    gsize cut = pick(4) == 0 ? (gsize)pick((gint)nl + 1) : nl;
    const gchar* lt = pick(10) == 0 ? NULL : line;
    gsize ltl = pick(4) == 0 ? (gsize)pick((gint)len + 1) : len;
    gint ln = pick(1000), col = pick(80);
    gboolean decl = pick(2);
    CodeSymbol* x = c_code_symbol_new(sname, cut, kind, decl, ln, col, lt, ltl);
    CodeSymbol* y = code_symbol_new(sname, cut, kind, decl, ln, col, lt, ltl);
    same_free("symbol_new", round, symbol_text(x), symbol_text(y));
    if (pick(2) == 0) {
        x->signature = g_strdup("(int a)");
        y->signature = g_strdup("(int a)");
    }
    CodeSymbol* cx = c_code_symbol_copy(pick(10) == 0 ? NULL : x);
    CodeSymbol* cy = code_symbol_copy(cx == NULL ? NULL : y);
    if (cx == NULL) {
        cy = code_symbol_copy(NULL);
    }
    same_free("symbol_copy", round, symbol_text(cx), symbol_text(cy));
    c_code_symbol_free(cx);
    code_symbol_free(cy);
    c_code_symbol_free(x);
    code_symbol_free(y);
    c_code_symbol_free(NULL);
    code_symbol_free(NULL);
    g_free(sname);
    g_free(line);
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
