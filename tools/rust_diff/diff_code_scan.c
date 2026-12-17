/* Differential test: old C code_scan (c_*, tools/rust_diff/code_scan_old.c)
 * vs the Rust port. usage: run <iterations> <seed> [source files...]. Random sources
 * built from the constructs of every scanned language (comments, docstrings,
 * Go and Rust blocks, Makefile targets...), some damaged, and the files
 * given, read in each language: code_scan_text() (all symbols and those of
 * one name), code_scan_local_definition(), code_scan_doc_comment(),
 * code_scan_call_at() and code_scan_parameter_range() compared. */
#include "code/code_scan.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

gboolean c_code_scan_supported(CodeLang lang);
gboolean c_code_scan_preferred(CodeLang lang);
GPtrArray* c_code_scan_text(const gchar* text, gsize len, CodeLang lang, const gchar* only_name);
gboolean c_code_scan_local_definition(const gchar* text, gsize len, CodeLang lang, const gchar* name, gint cursor_line,
                                      gint cursor_column, gint* line, gint* column);
gchar* c_code_scan_doc_comment(const gchar* text, gsize len, CodeLang lang, gint line);
gboolean c_code_scan_call_at(const gchar* line, gssize len, gint index, CodeLang lang, gint* name_start,
                             gint* name_end, gint* argument);
gboolean c_code_scan_parameter_range(const gchar* signature, gint arg, gint* start, gint* end);

static GRand* rnd;
static gint R(gint n) { return g_rand_int_range(rnd, 0, n); }
static gint failures;
static glong symbols, calls;

static void same(const gchar* what, const gchar* input, gchar* c, gchar* r) {
    calls++;
    if (g_strcmp0(c, r) != 0 && failures++ < 5) {
        gsize i = 0;
        while (c[i] != '\0' && c[i] == r[i]) i++;
        gsize from = i > 100 ? i - 100 : 0;
        printf("DIFF %s at %zu\n  input: %.400s\n  C:    %.300s\n  Rust: %.300s\n", what, i, input, c + from, r + from);
    }
    g_free(c);
    g_free(r);
}

static gchar* dump(GPtrArray* syms) {
    GString* s = g_string_new(NULL);
    for (guint i = 0; i < syms->len; i++) {
        CodeSymbol* y = g_ptr_array_index(syms, i);
        symbols++;
        g_string_append_printf(s, "[%s k%d d%d %d:%d t=%s sig=%s]", y->name, y->kind, y->declaration, y->line,
                               y->column, y->text, y->signature ? y->signature : "(null)");
    }
    g_ptr_array_unref(syms);
    return g_string_free(s, FALSE);
}

static gchar* local(gboolean rust, const gchar* text, gsize len, CodeLang lang, const gchar* name, gint cl, gint cc) {
    gint l = -7, c = -7;
    gboolean ok = rust ? code_scan_local_definition(text, len, lang, name, cl, cc, &l, &c)
                       : c_code_scan_local_definition(text, len, lang, name, cl, cc, &l, &c);
    return g_strdup_printf("%d %d %d", ok, l, c);
}

static gchar* call(gboolean rust, const gchar* line, gssize len, gint index, CodeLang lang) {
    gint s = -7, e = -7, a = -7;
    gboolean ok = rust ? code_scan_call_at(line, len, index, lang, &s, &e, &a)
                       : c_code_scan_call_at(line, len, index, lang, &s, &e, &a);
    return g_strdup_printf("%d %d %d %d", ok, s, e, a);
}

static gchar* param(gboolean rust, const gchar* sig, gint arg) {
    gint s = -7, e = -7;
    gboolean ok = rust ? code_scan_parameter_range(sig, arg, &s, &e) : c_code_scan_parameter_range(sig, arg, &s, &e);
    return g_strdup_printf("%d %d %d", ok, s, e);
}

/* A word of the text (to look up), or a random one */
static gchar* some_word(const gchar* text, gsize len) {
    static const gchar* WORDS[] = { "x", "foo", "main", "self", "if", "a.b" };
    if (len == 0 || R(8) == 0) return g_strdup(WORDS[R(6)]);
    for (gint tries = 0; tries < 20; tries++) {
        gsize at = (gsize)R((gint)len);
        while (at > 0 && (g_ascii_isalnum(text[at - 1]) || text[at - 1] == '_')) at--;
        gsize e = at;
        while (e < len && (g_ascii_isalnum(text[e]) || text[e] == '_')) e++;
        if (e > at) return g_strndup(text + at, e - at);
    }
    return g_strdup("x");
}

static void check_text(const gchar* label, const gchar* text, gsize len, CodeLang lang) {
    gchar* input = g_strdup_printf("%s lang %d: %.*s", label, lang, (gint)MIN(len, 300), text);
    same("supported", input, g_strdup_printf("%d %d", c_code_scan_supported(lang), c_code_scan_preferred(lang)),
         g_strdup_printf("%d %d", code_scan_supported(lang), code_scan_preferred(lang)));
    same("scan", input, dump(c_code_scan_text(text, len, lang, NULL)), dump(code_scan_text(text, len, lang, NULL)));
    gchar* w = some_word(text, len);
    same("scan only", input, dump(c_code_scan_text(text, len, lang, w)), dump(code_scan_text(text, len, lang, w)));
    gint lines = 1;
    for (gsize i = 0; i < len; i++) lines += text[i] == '\n';
    for (gint k = 0; k < 3; k++) {
        gint cl = R(lines + 2) - (R(10) == 0 ? 3 : 0);
        gint cc = R(40) - 2;
        same("local", input, local(FALSE, text, len, lang, w, cl, cc), local(TRUE, text, len, lang, w, cl, cc));
        gint dl = R(lines + 2) - 1;
        same("doc", input, c_code_scan_doc_comment(text, len, lang, dl), code_scan_doc_comment(text, len, lang, dl));
    }
    /* Doc comments of the symbols found */
    GPtrArray* syms = code_scan_text(text, len, lang, NULL);
    for (guint i = 0; i < syms->len && i < 30; i++) {
        gint l = ((CodeSymbol*)g_ptr_array_index(syms, i))->line;
        same("doc sym", input, c_code_scan_doc_comment(text, len, lang, l), code_scan_doc_comment(text, len, lang, l));
    }
    g_ptr_array_unref(syms);
    /* Calls on some lines */
    for (gint k = 0; k < 4 && len > 0; k++) {
        gsize at = (gsize)R((gint)len);
        while (at > 0 && text[at - 1] != '\n') at--;
        gsize e = at;
        while (e < len && text[e] != '\n') e++;
        gint index = R((gint)(e - at) + 3) - 1;
        same("call", input, call(FALSE, text + at, (gssize)(e - at), index, lang),
             call(TRUE, text + at, (gssize)(e - at), index, lang));
    }
    g_free(w);
    g_free(input);
}

static const gchar* TOKENS[] = {
    "def ", "async def ", "class ", "self.", "function ", "local ", "export ", "readonly ", "declare -a ", "const ",
    "let ", "var ", "interface ", "type ", "enum ", "namespace ", "module ", "static ", "get ", "func ", "func (r *T) ",
    "struct ", "pub ", "pub(crate) ", "fn ", "unsafe ", "extern \"C\" ", "mod ", "mut ", "macro_rules! ", "union ",
    "trait ", "attr_reader :", "attr_accessor :", "define ", "override ", "foo", "Bar", "baz_2", "M.foo", "A::B",
    "a.b.c", "x", "_y", "$z", "if", "while", "return", "for", "(", ")", "()", "(a, b)", "{", "}", "[", "]", "<T>",
    ":", "::", "=", "==", ":=", "?=", "+=", "!=", "::=", " = function", ",", ";", " ", "  ", "\t", "\n", "\n", "\n",
    "\r\n", "#", "# comment\n", "#!", "#include", "#[derive(Debug)]\n", "@decorator\n", "//", "/// doc\n", "/*",
    "*/", "/** doc */\n", " * x\n", "--", "--[[", "--[=[", "]]", "=begin\n", "=end\n", "\"\"\"", "'''", "\"", "'",
    "`", "\\", "%", "$(X)", ".PHONY", "%.o", "all: ", "a b: c", "\tcmd\n", "const (\n", "var (\n", "type (\n", ")\n",
    "type T struct {\n", "type I interface {\n", "struct S {\n", "pub enum E {\n", "    field: u32,\n",
    "    Variant,\n", "\tName string\n", "\tM(x int)\n", "é", "\xff", "\xc3", "\0", "0x1", "42", "void", "TAG",
    "\\section{A}", "\\label{l}", "\\newcommand{\\m}", "@article{k,", "% c\n", "%% d\n",
};

static void random_text(GString* s) {
    gint n = R(60);
    for (gint i = 0; i < n; i++) {
        const gchar* t = TOKENS[R(G_N_ELEMENTS(TOKENS))];
        if (strcmp(t, "\0") == 0) g_string_append_len(s, "", 1);
        else g_string_append(s, t);
    }
}

static void damage(GString* s) {
    for (gint k = 1 + R(3); k > 0 && s->len > 0; k--) {
        gsize at = (gsize)R((gint)s->len);
        gchar b = (gchar)R(256);
        gint op = R(3);
        if (op == 0) g_string_insert_c(s, (gssize)at, b);
        else if (op == 1) g_string_erase(s, (gssize)at, 1);
        else s->str[at] = b;
    }
}

static void check_params(void) {
    static const gchar* SIGS[] = { "f()", "f(void)", "f( void )", "int f(int a, char* b)", "g(a<b, c>, d)",
                                   "h(x, (y, z), [1, 2], {k})", "noparen", "", "f(a,", "f(,)", "f( , b)",
                                   "f(a) (b, c)", "fn f<T>(x: Vec<T>, y: &str) -> u8", "m(a > b, c)" };
    for (gsize i = 0; i < G_N_ELEMENTS(SIGS); i++) {
        for (gint arg = -1; arg < 5; arg++) same("param", SIGS[i], param(FALSE, SIGS[i], arg), param(TRUE, SIGS[i], arg));
    }
    for (gint k = 0; k < 2000; k++) {
        GString* s = g_string_new(NULL);
        static const gchar* PARTS[] = { "f", "(", ")", ",", " ", "a", "<", ">", "[", "]", "{", "}", "void", "int b" };
        for (gint n = R(16); n > 0; n--) g_string_append(s, PARTS[R(14)]);
        gint arg = R(5) - 1;
        same("param", s->str, param(FALSE, s->str, arg), param(TRUE, s->str, arg));
        g_string_free(s, TRUE);
    }
    same("param", "NULL", param(FALSE, NULL, 0), param(TRUE, NULL, 0));
    same("call", "NULL", call(FALSE, NULL, -1, 0, CODE_LANG_C), call(TRUE, NULL, -1, 0, CODE_LANG_C));
    const gchar* line = "foo(a, \"x,y\", bar[1, 2], baz (c, 'd\\'', e";
    for (gint i = -1; i < (gint)strlen(line) + 2; i++) {
        same("call", line, call(FALSE, line, -1, i, CODE_LANG_PYTHON), call(TRUE, line, -1, i, CODE_LANG_PYTHON));
    }
}

int main(int argc, char** argv) {
    gint iters = argc > 1 ? atoi(argv[1]) : 3000;
    rnd = g_rand_new_with_seed(argc > 2 ? atoi(argv[2]) : 1);
    check_params();
    for (CodeLang lang = 0; lang <= CODE_LANG_LAST + 1; lang++) {
        check_text("empty", "", 0, lang);
        same("scan NULL", "", dump(c_code_scan_text(NULL, 0, lang, NULL)), dump(code_scan_text(NULL, 0, lang, NULL)));
        same("doc NULL", "", c_code_scan_doc_comment(NULL, 0, lang, 0), code_scan_doc_comment(NULL, 0, lang, 0));
        same("local NULL", "", local(FALSE, "a a", 3, lang, NULL, 0, 0), local(TRUE, "a a", 3, lang, NULL, 0, 0));
        same("local empty", "", local(FALSE, "a a", 3, lang, "", 0, 0), local(TRUE, "a a", 3, lang, "", 0, 0));
    }
    /* Lines that are not valid UTF-8 before what GRegex could read past */
    static const gchar* INVALID[] = { "def \xff\r\nabc", "def \xff\r\n\r\n", "fn \xe2\x82\x80\x80x\n", "class A\xc3",
                                      "local \xf0\x9f\x98", "x\xff = 1\nfoo: bar\xfe\n" };
    for (gsize i = 0; i < G_N_ELEMENTS(INVALID); i++) {
        for (CodeLang lang = CODE_LANG_PYTHON; lang <= CODE_LANG_MAKE; lang++) {
            check_text("invalid", INVALID[i], strlen(INVALID[i]), lang);
        }
    }
    for (gint it = 0; it < iters; it++) {
        GString* s = g_string_new(NULL);
        random_text(s);
        if (R(4) == 0) damage(s);
        /* The scanned languages most of the time */
        CodeLang lang = R(5) ? (CodeLang)(5 + R(8)) : (CodeLang)R(CODE_LANG_LAST + 1);
        check_text("random", s->str, s->len, lang);
        g_string_free(s, TRUE);
    }
    gint files = 0;
    for (gint a = 3; a < argc; a++) {
        gchar* data;
        gsize len;
        if (!g_file_get_contents(argv[a], &data, &len, NULL)) continue;
        files++;
        for (CodeLang lang = CODE_LANG_PYTHON; lang <= CODE_LANG_MAKE; lang++) check_text(argv[a], data, len, lang);
        check_text(argv[a], data, len, (CodeLang)R(CODE_LANG_LAST + 1));
        g_free(data);
    }
    printf("%d iterations, %d files, %ld calls, %ld symbols compared, %d differences\n", iters, files, calls,
           symbols / 2, failures);
    return failures != 0;
}
