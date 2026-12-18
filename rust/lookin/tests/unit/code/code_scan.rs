//! code_symbol, code_scan and code_scan_c: languages, the identifier under
//! the cursor, and the symbol scanners of the built-in code index.

use crate::support::code_types::*;
use crate::support::{borrowed, cstr, owned, Suite};
use lookin::code::code_scan::{
    code_scan_call_at, code_scan_doc_comment, code_scan_local_definition, code_scan_parameter_range, code_scan_text,
};
use lookin::code::code_symbol::{
    code_lang_detect, code_lang_family, code_lang_from_name, code_symbol_copy, code_symbol_free, code_symbol_kind_name,
    code_symbol_new, code_text_has_word, code_word_at,
};
use lookin::glib::{ptr_array_items, GPtrArray};
use std::ffi::c_int;
use std::ptr::null;

pub const SUITE: Suite = Suite {
    name: "code_scan",
    cases: &[
        ("lang", lang),
        ("word_at", word_at),
        ("has_word", has_word),
        ("symbol", symbol),
        ("c_functions", c_functions),
        ("c_types", c_types),
        ("c_variables_and_macros", c_variables_and_macros),
        ("c_preprocessor_branches", c_preprocessor_branches),
        ("c_locals_skipped", c_locals_skipped),
        ("c_family_details", c_family_details),
        ("cpp", cpp),
        ("java_csharp", java_csharp),
        ("python", python),
        ("shell", shell),
        ("js", js),
        ("go", go),
        ("rust", rust),
        ("lua_ruby_make", lua_ruby_make),
        ("only_name", only_name),
        ("symbol_text", symbol_text),
        ("local_definition", local_definition),
        ("robustness", robustness),
        ("doc_comment", doc_comment),
        ("call_at", call_at),
        ("parameter_range", parameter_range),
    ],
    ..Suite::BASE
};

fn scan_text(text: &str, lang: c_int, only: Option<&str>) -> *mut GPtrArray {
    let only = only.map(cstr);
    // SAFETY: text is len bytes; only a C string or NULL
    unsafe { code_scan_text(text.as_ptr().cast(), text.len(), lang, only.as_ref().map_or(null(), |o| o.as_ptr())) }
}

fn symbols(syms: *mut GPtrArray) -> &'static [*mut CodeSymbol] {
    // SAFETY: an array of CodeSymbol (the layout of code_symbol.rs), alive
    // while the caller uses it
    unsafe { ptr_array_items::<CodeSymbol>(syms) }
}

fn unref(a: *mut GPtrArray) {
    // SAFETY: an array owned by the caller
    unsafe { glib::ffi::g_ptr_array_unref(a.cast()) };
}

/// Symbols as "kind:name@line" (1-based line, "!" for a declaration),
/// separated by spaces
fn scan(text: &str, lang: c_int, only: Option<&str>) -> String {
    let syms = scan_text(text, lang, only);
    let mut s = String::new();
    for &sym in symbols(syms) {
        if !s.is_empty() {
            s.push(' ');
        }
        // SAFETY: a CodeSymbol; a static kind name
        unsafe {
            s.push_str(&format!(
                "{}:{}@{}{}",
                borrowed(code_symbol_kind_name((*sym).kind)).unwrap(),
                borrowed((*sym).name).unwrap(),
                (*sym).line + 1,
                if (*sym).declaration != 0 { "!" } else { "" }
            ));
        }
    }
    unref(syms);
    s
}

#[track_caller]
fn assert_scan(text: &str, lang: c_int, expected: &str) {
    assert_eq!(scan(text, lang, None), expected);
}

fn from_name(name: &str) -> c_int {
    let n = cstr(name);
    // SAFETY: a C string
    unsafe { code_lang_from_name(n.as_ptr()) }
}

/// code_lang_detect(name, text, len): text holds len bytes (-1: up to its
/// NUL)
fn detect(name: &str, text: &[u8], len: isize) -> c_int {
    let n = cstr(name);
    let mut t = text.to_vec();
    t.push(0);
    // SAFETY: a C string; text NUL-terminated, len bytes or -1
    unsafe { code_lang_detect(n.as_ptr(), t.as_ptr().cast(), len) }
}

fn lang() {
    assert_eq!(from_name("src/main.c"), CODE_LANG_C);
    assert_eq!(from_name("a.h"), CODE_LANG_C);
    assert_eq!(from_name("a.hpp"), CODE_LANG_CPP);
    assert_eq!(from_name("A.C"), CODE_LANG_CPP);
    assert_eq!(from_name("x.TS"), CODE_LANG_JS);
    assert_eq!(from_name("thesis/main.tex"), CODE_LANG_LATEX);
    assert_eq!(from_name("refs.bib"), CODE_LANG_LATEX);
    assert_eq!(from_name("mystyle.sty"), CODE_LANG_LATEX);
    assert_eq!(from_name("/p/Makefile"), CODE_LANG_MAKE);
    assert_eq!(from_name("rules.mk"), CODE_LANG_MAKE);
    assert_eq!(from_name("notes.txt"), CODE_LANG_NONE);
    assert_eq!(from_name(".hidden"), CODE_LANG_NONE);
    assert_eq!(code_lang_family(CODE_LANG_CPP), CODE_LANG_C);
    assert_eq!(code_lang_family(CODE_LANG_JAVA), CODE_LANG_JAVA);
    let script = b"#!/usr/bin/env python3\nprint(1)\n";
    assert_eq!(detect("tool", script, -1), CODE_LANG_PYTHON);
    assert_eq!(detect("run", b"#!/bin/bash -e\n", -1), CODE_LANG_SHELL);
    assert_eq!(detect("run", b"plain text", -1), CODE_LANG_NONE);
    assert_eq!(detect("run", b"#!/usr/bin/env -S node --x\n", -1), CODE_LANG_JS);
    assert_eq!(detect("run", b"#!/bin/sh\0python\n", 17), CODE_LANG_SHELL); // up to a NUL
    assert_eq!(detect("run", b"#!\x0bpython\n", -1), CODE_LANG_NONE); // \v is no space
    assert_eq!(from_name("x.H"), CODE_LANG_CPP);
}

/// Symbols made: the line trimmed, tabs and CR made spaces, valid UTF-8
fn symbol() {
    let line = b"\tint\tfoo(void);\r\x0b";
    // SAFETY: the name holds 7 bytes, the line its length; the symbols
    // (the layout of code_symbol.rs) freed once
    unsafe {
        let sym: *mut CodeSymbol =
            code_symbol_new(b"foo\0bar".as_ptr().cast(), 7, CODE_SYM_FUNCTION, 1, 3, 4, line.as_ptr().cast(), line.len()).cast();
        assert_eq!(borrowed((*sym).name), Some("foo"));
        assert_eq!(borrowed((*sym).text), Some("int foo(void); \x0b"));
        assert_ne!((*sym).declaration, 0);
        (*sym).signature = glib::ffi::g_strdup(c"(void)".as_ptr());
        let copy: *mut CodeSymbol = code_symbol_copy(sym.cast()).cast();
        assert_eq!(borrowed((*copy).signature), Some("(void)"));
        assert_eq!((*copy).line, 3);
        code_symbol_free(copy.cast());
        code_symbol_free(sym.cast());
        let sym: *mut CodeSymbol =
            code_symbol_new(c"x".as_ptr(), 1, CODE_SYM_VARIABLE, 0, 0, 0, b"a \xff b\0".as_ptr().cast(), 6).cast();
        assert_eq!(borrowed((*sym).text), Some("a \u{fffd} b"));
        code_symbol_free(sym.cast());
        assert!(code_symbol_copy(null()).is_null());
    }
}

/// code_word_at(line, -1, index, lang): Some((start, end)) when on a word
fn word(line: &str, index: c_int, lang: c_int) -> Option<(c_int, c_int)> {
    let l = cstr(line);
    let (mut s, mut e) = (0, 0);
    // SAFETY: a C string, two ints
    (unsafe { code_word_at(l.as_ptr(), -1, index, lang, &mut s, &mut e) } != 0).then_some((s, e))
}

fn word_at() {
    let line = "  app->viewed_kind = file_kind(x);";
    assert_eq!(word(line, 8, CODE_LANG_C), Some((7, 18)));
    // Right after a word
    assert_eq!(word(line, 5, CODE_LANG_C), Some((2, 5)));
    // Between two non-word characters
    assert_eq!(word(line, 1, CODE_LANG_C), None);
    // Numbers are not identifiers
    assert_eq!(word("x = 42;", 5, CODE_LANG_C), None);
    // Language word characters
    assert_eq!(word("$(BUILD_DIR)/ui-test", 16, CODE_LANG_MAKE), Some((13, 20)));
    assert_eq!(word("x: -all- y", 5, CODE_LANG_MAKE), Some((4, 7))); // no '-' at the ends
    assert_eq!(word("const $el = 1", 7, CODE_LANG_JS).unwrap().0, 6);
    assert_eq!(word("list.empty? ", 6, CODE_LANG_RUBY).unwrap().1, 11);
    // UTF-8 identifiers
    assert_eq!(word("été = 1", 0, CODE_LANG_PYTHON).unwrap().1, 5);
}

fn has(text: &str, len: usize, w: &str) -> bool {
    let t = cstr(text);
    let w = cstr(w);
    // SAFETY: text holds len bytes; a C string
    unsafe { code_text_has_word(t.as_ptr(), len, w.as_ptr(), CODE_LANG_C) != 0 }
}

fn has_word() {
    let t = "int foobar; int foo_x; call(foo);";
    assert!(has(t, t.len(), "foo"));
    assert!(!has(t, t.len(), "oba"));
    assert!(!has("foobar", 6, "foo"));
    assert!(has("foo", 3, "foo"));
}

fn c_functions() {
    assert_scan(concat!("static int add(int a, int b) {\n    return a + b;\n}\n", "void run(void);\n", "gboolean\n", "gnu_style (const char *s)\n", "{\n  if (s) { return TRUE; }\n  return FALSE;\n}\n"), CODE_LANG_C, "function:add@1 function:run@4! function:gnu_style@6");
    // Attributes and macros after the parameters, macro calls before
    assert_scan(concat!("void log_msg(const char* fmt, ...) G_GNUC_PRINTF(1, 2);\n", "G_DEFINE_TYPE (Foo, foo, G_TYPE_OBJECT)\n", "static void foo_init (Foo *self) { }\n", "static gchar* name_of(int x) __attribute__((unused));\n"), CODE_LANG_C, "function:log_msg@1! function:foo_init@3 function:name_of@4!");
    // Function pointers
    assert_scan(concat!("static void (*handler)(int sig);\n", "typedef gboolean (*FilterFunc)(gpointer item);\n"), CODE_LANG_C, "variable:handler@1 type:FilterFunc@2");
}

fn c_types() {
    assert_scan(concat!("typedef struct {\n    gchar* path;\n    gint line, column;\n    void (*free_fn)(gpointer);\n", "    unsigned flags : 3;\n} JumpItem;\n"), CODE_LANG_C, "field:path@2 field:line@3 field:column@3 field:free_fn@4 field:flags@5 type:JumpItem@6");
    assert_scan(concat!("struct node {\n  struct node* next;\n  union { int i; float f; };\n};\n", "struct node;\nstruct node* make_node(void);\n"), CODE_LANG_C, "type:node@1 field:next@2 field:i@3 field:f@3 type:node@5! function:make_node@6!");
    assert_scan(concat!("typedef enum {\n    MODE_A = 0,\n    MODE_B, /* comment */\n    MODE_C\n} Mode;\n", "enum color { RED = 1 << 0, GREEN };\n"), CODE_LANG_C, concat!("constant:MODE_A@2 constant:MODE_B@3 constant:MODE_C@4 type:Mode@5 type:color@6 ", "constant:RED@6 constant:GREEN@6"));
    assert_scan("typedef struct _Foo Foo;\ntypedef unsigned long Size, *SizePtr;\n", CODE_LANG_C, "type:Foo@1 type:Size@2 type:SizePtr@2");
}

fn c_variables_and_macros() {
    assert_scan(concat!("#include <stdio.h>\n#define MAX_LEN 64\n#  define SQUARE(x) ((x) * (x))\n", "static const char* const NAMES[] = {\n    \"a\", \"b\",\n};\n", "extern int verbose;\nint count = 0, *ptr, table[4];\n"), CODE_LANG_C, concat!("macro:MAX_LEN@2 macro:SQUARE@3 variable:NAMES@4 variable:verbose@7! ", "variable:count@8 variable:ptr@8 variable:table@8"));
    // Multi-line macro, strings and comments with braces
    assert_scan(concat!("#define BLOCK(x) do { \\\n  foo(x); \\\n} while (0)\n", "const char* s = \"{ not a block\";\n/* } */ // {\nint after;\n"), CODE_LANG_C, "macro:BLOCK@1 variable:s@4 variable:after@6");
}

fn c_preprocessor_branches() {
    // Only the first branch is read: braces stay balanced
    assert_scan("#ifdef A\nvoid f(int a) {\n#else\nvoid f(void) {\n#endif\n}\nint g(void) { return 1; }\n", CODE_LANG_C, "function:f@2 function:g@7");
    assert_scan("#ifdef __cplusplus\nextern \"C\" {\n#endif\nvoid api(void);\n#ifdef __cplusplus\n}\n#endif\n", CODE_LANG_C, "function:api@4!");
    assert_scan("G_BEGIN_DECLS\ntypedef struct _Bar Bar;\nG_END_DECLS\n", CODE_LANG_C, "type:Bar@2");
}

fn c_locals_skipped() {
    assert_scan("int f(void) {\n  int local = 1;\n  struct { int x; } s;\n  return local;\n}\nint g;\n", CODE_LANG_C, "function:f@1 variable:g@6");
}

fn c_family_details() {
    assert_scan("#if A\nint first;\n#else\n#if B\n#endif\nint skipped;\n#endif\nint after;\n", CODE_LANG_C, "variable:first@2 variable:after@8");
    assert_scan("string v = @\"a \"\" b\n} int notme; \";\nint after;\n", CODE_LANG_CSHARP, "variable:v@1 variable:after@3");
    assert_scan("String b = \"\"\"\n  { int notme; \\\"\"\" \"\"\";\nint after;\n", CODE_LANG_JAVA, "variable:b@1 variable:after@3");
    assert_scan("auto r = R\"d(text )x\" ; int hidden; )d\";\nint after;\n", CODE_LANG_CPP, "variable:r@1 variable:after@2");
    assert_scan("bool lt = a <= b, ok;\nint x = c < d;\n", CODE_LANG_CPP, "variable:lt@1 variable:ok@1 variable:x@2");
    assert_scan("class W {\npublic slots:\n  void on();\nprivate:\n  unsigned a : WIDTH;\n  int b : 2, c : 3;\n};\n", CODE_LANG_CPP, "class:W@1 method:on@3! field:a@5 field:b@6 field:c@6");
    assert_scan("struct S { int (*ops[4])(void); } s1, *s2;\ntypedef enum { ONE } Num, *PNum;\nenum class M : int { A };\n", CODE_LANG_CPP, "type:S@1 field:ops@1 variable:s1@1 variable:s2@1 constant:ONE@2 type:Num@2 type:PNum@2 type:M@3 constant:A@3");
}

fn cpp() {
    assert_scan(concat!("namespace app {\nclass Widget : public Base {\npublic:\n  Widget(int w);\n", "  int width() const { return w_; }\nprivate:\n  int w_ = 0;\n  std::map<int, int> cache_;\n};\n", "Widget::Widget(int w) : Base(w), w_(w) {}\n", "template <typename T> T max_of(T a, T b) { return a > b ? a : b; }\n", "enum class Color : int { Red, Green };\nusing Id = unsigned;\n}\n"), CODE_LANG_CPP, concat!("module:app@1 class:Widget@2 method:Widget@4! method:width@5 field:w_@7 field:cache_@8 ", "method:Widget@10 function:max_of@11 type:Color@12 constant:Red@12 constant:Green@12 ", "type:Id@13"));
    assert_scan("int n = 1'000'000;\nconst char* raw = R\"x(a { b)x\";\nint after;\n", CODE_LANG_CPP, "variable:n@1 variable:raw@2 variable:after@3");
}

fn java_csharp() {
    assert_scan(concat!("package a.b;\nimport java.util.*;\n@Entity\npublic class Shop<T> extends Base implements Api {\n", "  private final Map<String, Integer> stock = new HashMap<>();\n", "  @Override\n  public String name() { return \"x\"; }\n", "  enum Size { SMALL(1), LARGE(2); int v; Size(int v) { this.v = v; } }\n", "  interface Listener { void changed(int n); }\n}\n"), CODE_LANG_JAVA, concat!("class:Shop@4 field:stock@5 method:name@7 type:Size@8 constant:SMALL@8 constant:LARGE@8 ", "field:v@8 method:Size@8 class:Listener@9 method:changed@9!"));
    assert_scan(concat!("using System;\nnamespace App.Core;\n[Serializable]\npublic partial class Cart {\n", "  public int Count { get; set; }\n  public void Add(Item i) { }\n}\n"), CODE_LANG_CSHARP, "module:Core@2 class:Cart@4 field:Count@5 method:Add@6");
}

fn python() {
    assert_scan(concat!("import os\nMAX = 3\nclass Shop:\n    \"\"\"Docs.\n    def fake(): pass\n    \"\"\"\n", "    def __init__(self):\n        self.items = []\n\n    async def load(self): pass\n", "def main(argv: list) -> int:\n    total: int = 0\n    return total\n"), CODE_LANG_PYTHON, "variable:MAX@2 class:Shop@3 method:__init__@7 field:items@8 method:load@10 function:main@11");
}

fn shell() {
    assert_scan(concat!("#!/bin/sh\n# helper() {\nhelper() {\n  local dir=\"$1\"\n}\nfunction clean_up {\n", "  :\n}\nexport PATH=\"$HOME/bin:$PATH\"\nCOUNT+=1\nif [ \"$a\" = b ]; then :; fi\n"), CODE_LANG_SHELL, "function:helper@3 variable:dir@4 function:clean_up@6 variable:PATH@9 variable:COUNT@10");
}

fn js() {
    assert_scan(concat!("// function fake() {}\n/* class Fake {}\n*/\nexport async function load(url) {\n", "  const res = await fetch(url);\n}\nexport default class Store {\n", "  static create(opts) {\n    if (opts) { }\n  }\n}\n", "export interface Item { id: number }\ntype Id = string;\nlet count = 0;\n"), CODE_LANG_JS, concat!("function:load@4 variable:res@5 class:Store@7 method:create@8 type:Item@12 type:Id@13 ", "variable:count@14"));
}

fn go() {
    assert_scan(concat!("package main\n\nconst (\n\tA = iota\n\tB\n)\n\ntype Point struct {\n\tX, Y int\n\tlabel string\n}\n", "type Shape interface {\n\tArea() float64\n}\n", "func (p *Point) Move(dx int) {}\nfunc main() {\n\tx := 1\n}\nvar debug = false\n"), CODE_LANG_GO, concat!("constant:A@4 constant:B@5 type:Point@8 field:X@9 field:label@10 type:Shape@12 ", "method:Area@13! method:Move@15 function:main@16 variable:debug@19"));
}

fn rust() {
    assert_scan(concat!("pub struct Config {\n    pub name: String,\n    retries: u32,\n}\nenum State {\n    Idle,\n", "    Busy(u32),\n}\nimpl Config {\n    pub fn new() -> Self { todo!() }\n}\n", "pub(crate) async fn run() {}\nconst MAX: usize = 4;\nmacro_rules! log { () => {} }\nmod net;\n"), CODE_LANG_RUST, concat!("type:Config@1 field:name@2 field:retries@3 type:State@5 constant:Idle@6 constant:Busy@7 ", "method:new@10 function:run@12 constant:MAX@13 macro:log@14 module:net@15"));
}

fn lua_ruby_make() {
    assert_scan(concat!("local M = {}\nfunction M.start(x)\nend\nlocal function helper() end\nM.stop = function() end\n", "--[[ function fake() end ]]\nVERSION = \"1\"\n"), CODE_LANG_LUA, "variable:M@1 function:start@2 function:helper@4 function:stop@5 variable:VERSION@7");
    assert_scan(concat!("module Shop\n  class Cart < Base\n    attr_reader :items\n    LIMIT = 10\n", "    def empty?\n    end\n    def self.build; end\n  end\nend\n"), CODE_LANG_RUBY, "module:Shop@1 class:Cart@2 field:items@3 constant:LIMIT@4 method:empty?@5 method:build@7");
    assert_scan(concat!("CC = gcc\nBUILD_DIR := build\n.PHONY: all test\nall test: $(TARGET)\n\t@echo done\n", "$(BUILD_DIR)/%.o: src/%.c\nui-test: all\ndefine HELP\nendef\n"), CODE_LANG_MAKE, "variable:CC@1 variable:BUILD_DIR@2 target:all@4 target:test@4 target:ui-test@7 macro:HELP@8");
}

fn only_name() {
    assert_eq!(scan("int foo;\nint bar(void) { return foo; }\nvoid foo_x(void);\n", CODE_LANG_C, Some("foo")), "variable:foo@1");
    assert_eq!(scan("def a(): pass\n", CODE_LANG_PYTHON, Some("zzz")), "");
}

fn symbol_text() {
    let src = "\tstatic   int add(int a);\r\n";
    let syms = scan_text(src, CODE_LANG_C, None);
    assert_eq!(symbols(syms).len(), 1);
    let sym = symbols(syms)[0];
    // SAFETY: a CodeSymbol of the array
    unsafe {
        assert_eq!(borrowed((*sym).text), Some("static   int add(int a);"));
        assert_eq!((*sym).column, 14);
    }
    unref(syms);
}

/// code_scan_local_definition(): Some((line, column)) when found
fn local(src: &str, lang: c_int, name: &str, line: c_int, column: c_int) -> Option<(c_int, c_int)> {
    let n = cstr(name);
    let (mut l, mut c) = (-1, -1);
    // SAFETY: src is len bytes; a C string; two ints
    (unsafe { code_scan_local_definition(src.as_ptr().cast(), src.len(), lang, n.as_ptr(), line, column, &mut l, &mut c) } != 0)
        .then_some((l, c))
}

fn local_definition() {
    let src = concat!(
        "int total;\n",
        "int f(int n)\n",
        "{\n",
        "    int sum = 0;\n",
        "    for (int i = 0; i < n; i++) sum += i;\n",
        "    return sum;\n",
        "}\n"
    );
    // Cursor on "sum" in the return line: its first use in the function
    assert_eq!(local(src, CODE_LANG_C, "sum", 5, 11), Some((3, 8)));
    // Parameter: on the function head line
    assert_eq!(local(src, CODE_LANG_C, "n", 4, 24).unwrap().0, 1);
    // Only occurrence: at the cursor itself
    assert_eq!(local(src, CODE_LANG_C, "total", 0, 4), None);
    // Not in the scope: first occurrence of the file
    let two = "x = 1\ndef g():\n    return x\n";
    assert_eq!(local(two, CODE_LANG_PYTHON, "x", 2, 11), Some((0, 0)));
}

fn robustness() {
    // Unbalanced and truncated input must not crash
    let bad = [
        "}}}} int x;", "struct {", "void f(", "\"unterminated\nint y;", "/* open comment", "#define",
        "enum { A, B", "typedef", "R\"(", "'", "class A : public", "", "\n\n\n",
    ];
    for b in bad {
        for l in CODE_LANG_C..=CODE_LANG_MAKE {
            unref(scan_text(b, l, None));
        }
    }
    assert_eq!(scan("}}}} int x;", CODE_LANG_C, None), "variable:x@1");
}

fn doc(text: &str, lang: c_int, line: c_int) -> Option<String> {
    // SAFETY: text is len bytes; the result g_malloc'd or NULL
    unsafe { owned(code_scan_doc_comment(text.as_ptr().cast(), text.len(), lang, line)) }
}

fn doc_comment() {
    let c = concat!(
        "#include <a.h>\n\n/* Adds two numbers.\n * Returns the sum. */\nint add(int a, int b);\n",
        "// Line one\n// line two\nint sub(int a);\n\nint none(void);\n"
    );
    assert_eq!(doc(c, CODE_LANG_C, 4).as_deref(), Some("Adds two numbers.\nReturns the sum."));
    assert_eq!(doc(c, CODE_LANG_C, 7).as_deref(), Some("Line one\nline two"));
    assert_eq!(doc(c, CODE_LANG_C, 9), None);
    let py = concat!(
        "# Module helper\ndef f(x):\n    \"\"\"Return x.\n\n    More text.\n    \"\"\"\n    return x\n",
        "@decorator\ndef g():\n    '''One line.'''\n"
    );
    assert_eq!(doc(py, CODE_LANG_PYTHON, 1).as_deref(), Some("Return x.\n\nMore text."));
    assert_eq!(doc(py, CODE_LANG_PYTHON, 8).as_deref(), Some("One line."));
    // No docstring: the comment above
    assert_eq!(doc("# Square it\ndef sq(x):\n    return x * x\n", CODE_LANG_PYTHON, 1).as_deref(), Some("Square it"));
    // '#' is not a comment in C (preprocessor)
    assert_eq!(doc("#define A 1\nint x;\n", CODE_LANG_C, 1), None);
    assert_eq!(doc("x", CODE_LANG_C, 5), None);
}

/// code_scan_call_at(line, -1, index, C): Some((start, end, argument))
fn call(line: &str, index: c_int) -> Option<(c_int, c_int, c_int)> {
    let l = cstr(line);
    let (mut s, mut e, mut arg) = (0, 0, -1);
    // SAFETY: a C string, three ints
    (unsafe { code_scan_call_at(l.as_ptr(), -1, index, CODE_LANG_C, &mut s, &mut e, &mut arg) } != 0).then_some((s, e, arg))
}

fn call_at() {
    let line = "    total = add(1, mul(2, 3), \"a, b\", x";
    // Inside add(), fourth argument (the string's comma does not count)
    assert_eq!(call(line, line.len() as c_int), Some((12, 15, 3)));
    // Inside mul(), second argument
    let (s, _, arg) = call(line, 26).unwrap();
    assert_eq!(s, 19);
    assert_eq!(arg, 1);
    // Right after "add("
    assert_eq!(call(line, 16).unwrap().2, 0);
    // Outside any call, in brackets, after a closed call
    assert_eq!(call(line, 5), None);
    assert_eq!(call("x = a[1, 2", 10), None);
    assert_eq!(call("f(1) + 2", 8), None);
}

/// code_scan_parameter_range(): Some((start, end))
fn param(sig: &str, arg: c_int) -> Option<(c_int, c_int)> {
    let s_ = cstr(sig);
    let (mut s, mut e) = (0, 0);
    // SAFETY: a C string, two ints
    (unsafe { code_scan_parameter_range(s_.as_ptr(), arg, &mut s, &mut e) } != 0).then_some((s, e))
}

fn parameter_range() {
    let sig = "int add(int a, const char* b , gint (*cb)(int, int))";
    assert_eq!(param(sig, 0), Some((8, 13)));
    let (s, e) = param(sig, 1).unwrap();
    assert_eq!(&sig[s as usize..e as usize], "const char* b");
    let (s, e) = param(sig, 2).unwrap();
    assert_eq!(&sig[s as usize..e as usize], "gint (*cb)(int, int)");
    assert_eq!(param(sig, 3), None);
    assert_eq!(param("void f()", 0), None);
    assert_eq!(param("int answer(void)", 0), None);
    assert!(param("int f(void* p)", 0).is_some());
    assert_eq!(param("no parens", 0), None);
}
