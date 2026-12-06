/* Differential test of code_scan_c (tools/rust_difftest.sh src/code/code_scan_c.c):
 * the old C (c_code_scan_c) and the Rust (code_scan_c) on the same texts, as
 * C, C++, Java and C#: random sequences of fragments (prototypes and
 * definitions, K&R and GNU styles, macros before keywords, attributes,
 * typedefs of structs, enums, function pointers and arrays of them, enum
 * class, bitfields, initializers, extern "C", namespaces, classes with
 * access labels and Qt slots, templates and << >> operators, constructor
 * initializer lists, Java enums with bodies and members, annotations, C#
 * properties, records, using aliases; #define, #if / #else / #elif / #endif
 * nesting, continuation lines; comments of both kinds, unterminated ones;
 * string and character literals with escapes, raw strings R"x(...)x",
 * verbatim @"...", text blocks """...""", digit separators 1'000;
 * CRLF, tabs, \v, \f, NUL bytes, random bytes), cut at a random length,
 * and every .c and .h file of the source tree (args after the seed),
 * whole, cut short and with random bytes changed. Each text is scanned for
 * all symbols and for one name (a name found, a keyword, a random word).
 * The symbols (name, kind, declaration, line, column, text) must be the
 * same, in the same order.
 *
 * usage: run <rounds> <seed> [files...] */
#include "code/code_scan_c.h"

#include <string.h>

void c_code_scan_c(const gchar* text, gsize len, CodeLang lang, const gchar* only_name, GPtrArray* out);

static GRand* rnd;
static guint64 checks, differences;

static gint pick(gint n) {
    return g_rand_int_range(rnd, 0, n);
}

static const gchar* fragments[] = {
    "int add(int a, int b) {\n    return a + b;\n}\n",
    "static void run(void);\n",
    "gboolean\ngnu_style (const char *s)\n{\n  return TRUE;\n}\n",
    "int old(a, b)\nint a; int b;\n{ return 0; }\n",
    "G_BEGIN_DECLS\ntypedef struct _Foo Foo;\nG_END_DECLS\n",
    "EXPORT_API extern int counter;\n",
    "typedef struct {\n    int x, y;\n    unsigned flag : 1;\n    char name[16];\n} Point, *PPoint;\n",
    "struct node { struct node* next; void (*cb)(int); int (*table[4])(void); };\n",
    "struct fwd;\n",
    "enum color { RED, GREEN = 2, BLUE = RED + 1 };\n",
    "enum class Mode : int { A, B };\n",
    "typedef enum { ONE = 1, TWO } Num;\n",
    "typedef int (*Handler)(void* data, int n);\n",
    "typedef unsigned long size_type;\n",
    "int x = 1, *y = &x, z[3] = {1, 2, 3};\n",
    "extern const char* names[];\n",
    "static const struct ops table = { .open = f, .close = g };\n",
    "#define MAX(a, b) ((a) > (b) ? (a) : (b))\n",
    "#define LONG_MACRO \\\n    do { } while (0)\n",
    "#  define  SPACED 1\n",
    "#if defined(X)\nint in_if;\n#else\nint in_else;\n#endif\n",
    "#ifdef A\n#if B\nint nested;\n#endif\n#elif C\nint elif_branch;\n#endif\n",
    "#if 0 /* comment */\nint a;\n#endif // tail\n",
    "/* block comment int notme; */\n",
    "// line comment int notme;\n",
    "/* unterminated comment\n",
    "const char* s = \"str \\\" with ; { } quote\";\n",
    "char c = '{', d = '\\'';\n",
    "auto raw = R\"x(raw ; { \" string)x\";\n",
    "auto raw2 = R\"(no delim)\";\n",
    "string v = @\"verbatim \"\" { ; \";\n",
    "String block = \"\"\"\n  text { ; \\\"\"\" \"\"\";\n",
    "long big = 1'000'000;\n",
    "extern \"C\" {\nint c_linkage(void);\n}\n",
    "extern \"C\" int single(void);\n",
    "namespace ns {\nnamespace inner { int v; }\n}\n",
    "class EXPORT Widget final : public Base {\npublic:\n    Widget();\n    ~Widget();\n    int size() const;\n"
    "public slots:\n    void onClick();\nprivate:\n    int m_size;\n    static int s_count;\n};\n",
    "Foo::Foo() : a(1), b(2) {\n}\n",
    "int Foo::bar(int x) const { return x; }\n",
    "template <typename T> T maxof(T a, T b) { return a > b ? a : b; }\n",
    "std::map<int, std::vector<int>> table;\n",
    "int shifted = 1 << 3 >> 1;\n",
    "bool cmp = a <= b && c >= d;\n",
    "using Alias = std::vector<int>;\nusing namespace std;\n",
    "public enum Planet {\n    MERCURY(1.0), @Deprecated VENUS(2.0) { void f() {} };\n"
    "    private final double mass;\n    Planet(double m) { mass = m; }\n}\n",
    "public class Main extends Base implements Runnable {\n    private int count;\n    public void run() { }\n"
    "    @Override\n    public String toString() { return \"\"; }\n}\n",
    "interface Shape { double area(); }\n",
    "public record Pair(int a, int b) { }\n",
    "public int Count { get; set; }\n",
    "class Props {\n    public int Count { get; set; }\n    public string Name => name;\n}\n",
    "[[nodiscard]] int attr(void);\n",
    "__attribute__((packed)) struct packed { char c; };\n",
    "int printf_like(const char*, ...) G_GNUC_PRINTF(1, 2);\n",
    "G_DEFINE_TYPE(Foo, foo, G_TYPE_OBJECT)\n",
    "void (*signal(int sig, void (*func)(int)))(int);\n",
    "return 0;\ngoto out;\n",
    "static_assert(sizeof(int) == 4, \"x\");\n",
    "unsigned a:3, :0, b:5;\n",
    "x == y;\na != b;\n",
    "operator int() const;\n",
    "struct S { int a; } s1, *s2;\n",
    "union U { int i; float f; };\n",
    "{ { } }\n",
    "}\n}\n",
    "(((\n",
    ");;\n",
    "\r\n",
    "\t\v\f",
    "#\n",
    "  #define INDENTED 2\n",
    "int a; # not a directive\n",
    "a <= b;\nc<=d;\nint lt = e <= f;\n",
    "auto r = R\"delim(text )x\" ; int hidden; )delim\";\n",
    "string v2 = @\"a \"\" b\nint notme; \";\n",
    "#if A\nint first;\n#else\n#if B\n#endif\nint skipped;\n#endif\nint after;\n",
    "struct BF { unsigned a : WIDTH; int b : 2, c : BITS; };\n",
};

static GString* random_text(void) {
    GString* t = g_string_new(NULL);
    for (gint i = pick(14) + 1; i > 0; i--) {
        switch (pick(12)) {
        case 0: {
            static const gchar junk[] = "{}();,:=<>*&[]\"'#/\\ \n\tabcXY_$09@\r";
            for (gint k = pick(12); k > 0; k--) g_string_append_c(t, junk[pick(sizeof junk - 1)]);
            break;
        }
        case 1: g_string_append_c(t, pick(3) == 0 ? '\0' : (gchar)g_rand_int_range(rnd, 1, 256)); break;
        case 2:
            if (pick(2) == 0) {
                static const gchar nul_eq[] = "int q\0= 5, r;\nx\0=y;\n"; /* a NUL just before '=' */
                g_string_append_len(t, nul_eq, sizeof nul_eq - 1);
                break;
            }
            g_string_append(t, fragments[pick(G_N_ELEMENTS(fragments))]);
            break;
        default: g_string_append(t, fragments[pick(G_N_ELEMENTS(fragments))]); break;
        }
    }
    if (pick(4) == 0) g_string_truncate(t, (gsize)pick((gint)t->len + 1));
    return t;
}

static gchar* symbols_text(GPtrArray* out) {
    GString* s = g_string_new(NULL);
    for (guint i = 0; i < out->len; i++) {
        CodeSymbol* sym = g_ptr_array_index(out, i);
        g_string_append_printf(s, "%s|%d|%d|%d|%d|%s\n", sym->name, sym->kind, sym->declaration, sym->line, sym->column,
                               sym->text);
    }
    return g_string_free(s, FALSE);
}

static void check(const gchar* what, const gchar* text, gsize len, CodeLang lang, const gchar* only) {
    GPtrArray* a = g_ptr_array_new_with_free_func((GDestroyNotify)code_symbol_free);
    GPtrArray* b = g_ptr_array_new_with_free_func((GDestroyNotify)code_symbol_free);
    c_code_scan_c(text, len, lang, only, a);
    code_scan_c(text, len, lang, only, b);
    gchar* sa = symbols_text(a);
    gchar* sb = symbols_text(b);
    checks++;
    if (strcmp(sa, sb) != 0) {
        differences++;
        if (differences < 6) {
            gchar* shown = g_strescape(text, NULL);
            g_print("DIFF %s lang %d only %s\n  text: %.800s\n  C:\n%.1500s  Rust:\n%.1500s", what, lang,
                    only != NULL ? only : "NULL", shown, sa, sb);
            g_free(shown);
        }
    }
    /* Then for one name: one found, a keyword, a random word */
    if (only == NULL) {
        static const gchar* words[] = { "int", "x", "Foo", "run", "zzz", "" };
        const gchar* name = a->len > 0 && pick(3) > 0 ? ((CodeSymbol*)g_ptr_array_index(a, pick((gint)a->len)))->name
                                                      : words[pick(G_N_ELEMENTS(words))];
        gchar* copy = g_strdup(name);
        g_free(sa);
        g_free(sb);
        g_ptr_array_unref(a);
        g_ptr_array_unref(b);
        check(what, text, len, lang, copy);
        g_free(copy);
        return;
    }
    g_free(sa);
    g_free(sb);
    g_ptr_array_unref(a);
    g_ptr_array_unref(b);
}

static const CodeLang langs[] = { CODE_LANG_C, CODE_LANG_CPP, CODE_LANG_JAVA, CODE_LANG_CSHARP };

int main(int argc, char** argv) {
    if (argc < 3) {
        g_printerr("usage: run <rounds> <seed> [files...]\n");
        return 2;
    }
    guint rounds = (guint)atoi(argv[1]);
    rnd = g_rand_new_with_seed((guint32)atoi(argv[2]));
    for (guint round = 0; round < rounds; round++) {
        GString* t = random_text();
        check("random", t->str, t->len, langs[pick(G_N_ELEMENTS(langs))], NULL);
        g_string_free(t, TRUE);
    }
    for (gint f = 3; f < argc; f++) {
        gchar* text = NULL;
        gsize len = 0;
        if (!g_file_get_contents(argv[f], &text, &len, NULL)) continue;
        for (gsize l = 0; l < G_N_ELEMENTS(langs); l++) check(argv[f], text, len, langs[l], NULL);
        check(argv[f], text, (gsize)pick((gint)len + 1), langs[pick(G_N_ELEMENTS(langs))], NULL);
        for (gint k = pick(6) + 1; k > 0 && len > 0; k--) text[pick((gint)len)] = "{}();\"'/*#\n\0x"[pick(13)];
        check(argv[f], text, len, langs[pick(G_N_ELEMENTS(langs))], NULL);
        g_free(text);
    }
    g_print("%u rounds, %" G_GUINT64_FORMAT " checks, %" G_GUINT64_FORMAT " differences\n", rounds, checks, differences);
    g_rand_free(rnd);
    return differences == 0 ? 0 : 1;
}
