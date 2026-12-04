//! Symbol scanners of the built-in code index (src/code/code_scan.h)

use crate::glib::{self, GPtrArray, Gboolean};
use std::ffi::{c_char, c_int, c_void};
use std::ptr::null_mut;
use std::sync::OnceLock;

extern "C" {
    fn code_symbol_new(name: *const c_char, name_len: usize, kind: c_int, declaration: Gboolean, line: c_int, column: c_int, line_text: *const c_char, line_len: usize) -> *mut c_void;
    fn code_symbol_free(sym: *mut c_void);
    fn code_text_has_word(text: *const c_char, len: usize, word: *const c_char, lang: c_int) -> Gboolean;
    fn code_is_word_char(lang: c_int, c: u32) -> Gboolean;
    fn code_scan_c(text: *const c_char, len: usize, lang: c_int, only_name: *const c_char, out: *mut GPtrArray);
    fn g_regex_new(pattern: *const c_char, compile: c_int, matching: c_int, error: *mut *mut c_void) -> *mut c_void;
    fn g_regex_match_full(regex: *const c_void, string: *const c_char, len: isize, start: c_int, options: c_int, info: *mut *mut c_void, error: *mut *mut c_void) -> Gboolean;
    fn g_match_info_fetch_named_pos(info: *const c_void, name: *const c_char, start: *mut c_int, end: *mut c_int) -> Gboolean;
    fn g_match_info_free(info: *mut c_void);
}

// CodeLang
const LANG_NONE: c_int = 0;
const LANG_C: c_int = 1;
const LANG_CPP: c_int = 2;
const LANG_JAVA: c_int = 3;
const LANG_CSHARP: c_int = 4;
const LANG_PYTHON: c_int = 5;
const LANG_SHELL: c_int = 6;
const LANG_JS: c_int = 7;
const LANG_GO: c_int = 8;
const LANG_RUST: c_int = 9;
const LANG_LUA: c_int = 10;
const LANG_RUBY: c_int = 11;
const LANG_MAKE: c_int = 12;
const LANG_OBJC: c_int = 13;
const LANG_PERL: c_int = 15;
const LANG_HASKELL: c_int = 20;
const LANG_ELIXIR: c_int = 21;
const LANG_JULIA: c_int = 23;
const LANG_R: c_int = 24;
const LANG_TCL: c_int = 25;
const LANG_LATEX: c_int = 26;

// CodeSymbolKind
const SYM_FUNCTION: c_int = 0;
const SYM_METHOD: c_int = 1;
const SYM_MACRO: c_int = 2;
const SYM_TYPE: c_int = 3;
const SYM_CLASS: c_int = 4;
const SYM_VARIABLE: c_int = 5;
const SYM_CONSTANT: c_int = 6;
const SYM_FIELD: c_int = 7;
const SYM_MODULE: c_int = 8;
const SYM_TARGET: c_int = 9;

/// Rule flag: only at column 0
const RULE_TOP_ONLY: u32 = 1 << 0;
/// Rule flag: keep the last part of a dotted name (M.foo, A::B)
const RULE_LAST_PART: u32 = 1 << 1;
/// Rule flag: Makefile, several targets before ':'
const RULE_TARGETS: u32 = 1 << 2;
/// Rule flag: a declaration, not a definition
const RULE_DECL: u32 = 1 << 3;

// Line-scoped states for the blocks of Go and Rust
const BLOCK_NONE: u8 = 0;
const BLOCK_GO_CONST: u8 = 1;
const BLOCK_GO_VAR: u8 = 2;
const BLOCK_GO_TYPE: u8 = 3;
const BLOCK_GO_STRUCT: u8 = 4;
const BLOCK_GO_INTERFACE: u8 = 5;
const BLOCK_RUST_STRUCT: u8 = 6;
const BLOCK_RUST_ENUM: u8 = 7;

/// GRegexCompileFlags G_REGEX_OPTIMIZE
const REGEX_OPTIMIZE: c_int = 1 << 13;

struct Rule {
    lang: c_int,
    /// BLOCK_NONE: anywhere outside blocks; else only inside it
    block: u8,
    /// The name is the group (?P<n>...)
    pattern: &'static str,
    /// Kind at column 0
    top: c_int,
    indented: c_int,
    flags: u32,
    /// Block entered after the line (Go, Rust)
    opens: u8,
}

#[rustfmt::skip]
static RULES: [Rule; 46] = [
    Rule { lang: LANG_PYTHON, block: BLOCK_NONE, pattern: r#"^\s*(?:async\s+)?def\s+(?P<n>[A-Za-z_]\w*)"#, top: SYM_FUNCTION, indented: SYM_METHOD, flags: 0, opens: BLOCK_NONE },
    Rule { lang: LANG_PYTHON, block: BLOCK_NONE, pattern: r#"^\s*class\s+(?P<n>[A-Za-z_]\w*)"#, top: SYM_CLASS, indented: SYM_CLASS, flags: 0, opens: BLOCK_NONE },
    Rule { lang: LANG_PYTHON, block: BLOCK_NONE, pattern: r#"^\s+self\.(?P<n>[A-Za-z_]\w*)\s*(?::[^=]*)?=(?!=)"#, top: SYM_FIELD, indented: SYM_FIELD, flags: 0, opens: BLOCK_NONE },
    Rule { lang: LANG_PYTHON, block: BLOCK_NONE, pattern: r#"^(?P<n>[A-Za-z_]\w*)\s*(?::[^=]*)?=(?!=)"#, top: SYM_VARIABLE, indented: SYM_VARIABLE, flags: RULE_TOP_ONLY, opens: BLOCK_NONE },
    Rule { lang: LANG_SHELL, block: BLOCK_NONE, pattern: r#"^\s*function\s+(?P<n>[A-Za-z_][\w:.-]*)"#, top: SYM_FUNCTION, indented: SYM_FUNCTION, flags: 0, opens: BLOCK_NONE },
    Rule { lang: LANG_SHELL, block: BLOCK_NONE, pattern: r#"^\s*(?P<n>[A-Za-z_][\w:.-]*)\s*\(\s*\)"#, top: SYM_FUNCTION, indented: SYM_FUNCTION, flags: 0, opens: BLOCK_NONE },
    Rule { lang: LANG_SHELL, block: BLOCK_NONE, pattern: r#"^\s*(?:(?:export|local|readonly|declare|typeset)(?:\s+-\w+)*\s+)?(?P<n>[A-Za-z_]\w*)(?:\[[^\]]*\])?\+?="#, top: SYM_VARIABLE, indented: SYM_VARIABLE, flags: 0, opens: BLOCK_NONE },
    Rule { lang: LANG_JS, block: BLOCK_NONE, pattern: r#"^\s*(?:export\s+)?(?:default\s+)?(?:async\s+)?function\s*\*?\s*(?P<n>[\w$]+)"#, top: SYM_FUNCTION, indented: SYM_FUNCTION, flags: 0, opens: BLOCK_NONE },
    Rule { lang: LANG_JS, block: BLOCK_NONE, pattern: r#"^\s*(?:export\s+)?(?:default\s+)?(?:abstract\s+)?class\s+(?P<n>[\w$]+)"#, top: SYM_CLASS, indented: SYM_CLASS, flags: 0, opens: BLOCK_NONE },
    Rule { lang: LANG_JS, block: BLOCK_NONE, pattern: r#"^\s*(?:export\s+)?(?:declare\s+)?(?:const\s+)?(?:interface|type|enum)\s+(?P<n>[\w$]+)"#, top: SYM_TYPE, indented: SYM_TYPE, flags: 0, opens: BLOCK_NONE },
    Rule { lang: LANG_JS, block: BLOCK_NONE, pattern: r#"^\s*(?:export\s+)?(?:declare\s+)?(?:namespace|module)\s+(?P<n>[\w$.]+)"#, top: SYM_MODULE, indented: SYM_MODULE, flags: RULE_LAST_PART, opens: BLOCK_NONE },
    Rule { lang: LANG_JS, block: BLOCK_NONE, pattern: r#"^\s*(?:export\s+)?(?:declare\s+)?(?:const|let|var)\s+(?P<n>[\w$]+)"#, top: SYM_VARIABLE, indented: SYM_VARIABLE, flags: 0, opens: BLOCK_NONE },
    Rule { lang: LANG_JS, block: BLOCK_NONE, pattern: r#"^\s+(?:(?:static|async|get|set|public|private|protected|readonly|override)\s+)*(?P<n>[\w$]+)\s*(?:<[^>]*>)?\s*\([^)]*\)\s*(?::\s*[^={]+)?\{"#, top: SYM_METHOD, indented: SYM_METHOD, flags: 0, opens: BLOCK_NONE },
    Rule { lang: LANG_GO, block: BLOCK_NONE, pattern: r#"^func\s+\([^)]*\)\s*(?P<n>\w+)"#, top: SYM_METHOD, indented: SYM_METHOD, flags: 0, opens: BLOCK_NONE },
    Rule { lang: LANG_GO, block: BLOCK_NONE, pattern: r#"^func\s+(?P<n>\w+)"#, top: SYM_FUNCTION, indented: SYM_FUNCTION, flags: 0, opens: BLOCK_NONE },
    Rule { lang: LANG_GO, block: BLOCK_NONE, pattern: r#"^\s*type\s+(?P<n>\w+)\s+struct\s*\{\s*$"#, top: SYM_TYPE, indented: SYM_TYPE, flags: 0, opens: BLOCK_GO_STRUCT },
    Rule { lang: LANG_GO, block: BLOCK_NONE, pattern: r#"^\s*type\s+(?P<n>\w+)\s+interface\s*\{\s*$"#, top: SYM_TYPE, indented: SYM_TYPE, flags: 0, opens: BLOCK_GO_INTERFACE },
    Rule { lang: LANG_GO, block: BLOCK_NONE, pattern: r#"^\s*type\s+(?P<n>\w+)"#, top: SYM_TYPE, indented: SYM_TYPE, flags: 0, opens: BLOCK_NONE },
    Rule { lang: LANG_GO, block: BLOCK_NONE, pattern: r#"^const\s+(?P<n>\w+)"#, top: SYM_CONSTANT, indented: SYM_CONSTANT, flags: 0, opens: BLOCK_NONE },
    Rule { lang: LANG_GO, block: BLOCK_NONE, pattern: r#"^var\s+(?P<n>\w+)"#, top: SYM_VARIABLE, indented: SYM_VARIABLE, flags: 0, opens: BLOCK_NONE },
    Rule { lang: LANG_GO, block: BLOCK_GO_CONST, pattern: r#"^\s+(?P<n>[A-Za-z_]\w*)"#, top: SYM_CONSTANT, indented: SYM_CONSTANT, flags: 0, opens: BLOCK_NONE },
    Rule { lang: LANG_GO, block: BLOCK_GO_VAR, pattern: r#"^\s+(?P<n>[A-Za-z_]\w*)"#, top: SYM_VARIABLE, indented: SYM_VARIABLE, flags: 0, opens: BLOCK_NONE },
    Rule { lang: LANG_GO, block: BLOCK_GO_TYPE, pattern: r#"^\s+(?P<n>[A-Za-z_]\w*)"#, top: SYM_TYPE, indented: SYM_TYPE, flags: 0, opens: BLOCK_NONE },
    Rule { lang: LANG_GO, block: BLOCK_GO_STRUCT, pattern: r#"^\s+(?P<n>[A-Za-z_]\w*)(?:\s*,\s*\w+)*\s+[^\s/]"#, top: SYM_FIELD, indented: SYM_FIELD, flags: 0, opens: BLOCK_NONE },
    Rule { lang: LANG_GO, block: BLOCK_GO_INTERFACE, pattern: r#"^\s+(?P<n>[A-Za-z_]\w*)\s*\("#, top: SYM_METHOD, indented: SYM_METHOD, flags: RULE_DECL, opens: BLOCK_NONE },
    Rule { lang: LANG_RUST, block: BLOCK_NONE, pattern: r#"^\s*(?:pub(?:\([^)]*\))?\s+)?(?:(?:const|async|unsafe|extern\s+"[^"]*")\s+)*fn\s+(?P<n>\w+)"#, top: SYM_FUNCTION, indented: SYM_METHOD, flags: 0, opens: BLOCK_NONE },
    Rule { lang: LANG_RUST, block: BLOCK_NONE, pattern: r#"^\s*(?:pub(?:\([^)]*\))?\s+)?struct\s+(?P<n>\w+)[^;(]*\{\s*$"#, top: SYM_TYPE, indented: SYM_TYPE, flags: 0, opens: BLOCK_RUST_STRUCT },
    Rule { lang: LANG_RUST, block: BLOCK_NONE, pattern: r#"^\s*(?:pub(?:\([^)]*\))?\s+)?enum\s+(?P<n>\w+)[^;]*\{\s*$"#, top: SYM_TYPE, indented: SYM_TYPE, flags: 0, opens: BLOCK_RUST_ENUM },
    Rule { lang: LANG_RUST, block: BLOCK_NONE, pattern: r#"^\s*(?:pub(?:\([^)]*\))?\s+)?(?:struct|enum|union|trait|type)\s+(?P<n>\w+)"#, top: SYM_TYPE, indented: SYM_TYPE, flags: 0, opens: BLOCK_NONE },
    Rule { lang: LANG_RUST, block: BLOCK_NONE, pattern: r#"^\s*(?:pub(?:\([^)]*\))?\s+)?mod\s+(?P<n>\w+)"#, top: SYM_MODULE, indented: SYM_MODULE, flags: 0, opens: BLOCK_NONE },
    Rule { lang: LANG_RUST, block: BLOCK_NONE, pattern: r#"^\s*(?:pub(?:\([^)]*\))?\s+)?(?:const|static)\s+(?:mut\s+)?(?P<n>\w+)\s*:"#, top: SYM_CONSTANT, indented: SYM_CONSTANT, flags: 0, opens: BLOCK_NONE },
    Rule { lang: LANG_RUST, block: BLOCK_NONE, pattern: r#"^\s*macro_rules!\s*(?P<n>\w+)"#, top: SYM_MACRO, indented: SYM_MACRO, flags: 0, opens: BLOCK_NONE },
    Rule { lang: LANG_RUST, block: BLOCK_RUST_STRUCT, pattern: r#"^\s+(?:pub(?:\([^)]*\))?\s+)?(?P<n>[a-z_]\w*)\s*:"#, top: SYM_FIELD, indented: SYM_FIELD, flags: 0, opens: BLOCK_NONE },
    Rule { lang: LANG_RUST, block: BLOCK_RUST_ENUM, pattern: r#"^\s+(?P<n>[A-Z]\w*)"#, top: SYM_CONSTANT, indented: SYM_CONSTANT, flags: 0, opens: BLOCK_NONE },
    Rule { lang: LANG_LUA, block: BLOCK_NONE, pattern: r#"^\s*(?:local\s+)?function\s+(?P<n>[\w.:]+)"#, top: SYM_FUNCTION, indented: SYM_FUNCTION, flags: RULE_LAST_PART, opens: BLOCK_NONE },
    Rule { lang: LANG_LUA, block: BLOCK_NONE, pattern: r#"^\s*(?:local\s+)?(?P<n>[\w.]+)\s*=\s*function\b"#, top: SYM_FUNCTION, indented: SYM_FUNCTION, flags: RULE_LAST_PART, opens: BLOCK_NONE },
    Rule { lang: LANG_LUA, block: BLOCK_NONE, pattern: r#"^\s*local\s+(?P<n>[A-Za-z_]\w*)"#, top: SYM_VARIABLE, indented: SYM_VARIABLE, flags: 0, opens: BLOCK_NONE },
    Rule { lang: LANG_LUA, block: BLOCK_NONE, pattern: r#"^(?P<n>[A-Za-z_][\w.]*)\s*=(?!=)"#, top: SYM_VARIABLE, indented: SYM_VARIABLE, flags: RULE_TOP_ONLY | RULE_LAST_PART, opens: BLOCK_NONE },
    Rule { lang: LANG_RUBY, block: BLOCK_NONE, pattern: r#"^\s*def\s+(?:self\.)?(?P<n>\w+[?!=]?)"#, top: SYM_FUNCTION, indented: SYM_METHOD, flags: 0, opens: BLOCK_NONE },
    Rule { lang: LANG_RUBY, block: BLOCK_NONE, pattern: r#"^\s*class\s+(?P<n>[\w:]+)"#, top: SYM_CLASS, indented: SYM_CLASS, flags: RULE_LAST_PART, opens: BLOCK_NONE },
    Rule { lang: LANG_RUBY, block: BLOCK_NONE, pattern: r#"^\s*module\s+(?P<n>[\w:]+)"#, top: SYM_MODULE, indented: SYM_MODULE, flags: RULE_LAST_PART, opens: BLOCK_NONE },
    Rule { lang: LANG_RUBY, block: BLOCK_NONE, pattern: r#"^\s*attr_(?:reader|writer|accessor)\s+:(?P<n>\w+)"#, top: SYM_FIELD, indented: SYM_FIELD, flags: 0, opens: BLOCK_NONE },
    Rule { lang: LANG_RUBY, block: BLOCK_NONE, pattern: r#"^\s*(?P<n>[A-Z]\w*)\s*=(?!=)"#, top: SYM_CONSTANT, indented: SYM_CONSTANT, flags: 0, opens: BLOCK_NONE },
    Rule { lang: LANG_MAKE, block: BLOCK_NONE, pattern: r#"^define\s+(?P<n>[\w.-]+)"#, top: SYM_MACRO, indented: SYM_MACRO, flags: 0, opens: BLOCK_NONE },
    Rule { lang: LANG_MAKE, block: BLOCK_NONE, pattern: r#"^\s*(?:export\s+|override\s+)?(?P<n>[A-Za-z_][\w.-]*)\s*(?::::=|::=|:=|\?=|\+=|!=|=)"#, top: SYM_VARIABLE, indented: SYM_VARIABLE, flags: 0, opens: BLOCK_NONE },
    Rule { lang: LANG_MAKE, block: BLOCK_NONE, pattern: r#"^(?P<n>[^\s:=#$%.][^:=#]*?)\s*(?::(?![=:])|::(?!=))"#, top: SYM_TARGET, indented: SYM_TARGET, flags: RULE_TARGETS, opens: BLOCK_NONE },
];

/// The compiled rules (GRegex matches from any thread)
struct Compiled(Vec<*mut c_void>);
// SAFETY: a GRegex is immutable and thread-safe once compiled
unsafe impl Send for Compiled {}
// SAFETY: as above
unsafe impl Sync for Compiled {}

fn compiled() -> &'static [*mut c_void] {
    static RE: OnceLock<Compiled> = OnceLock::new();
    &RE.get_or_init(|| {
        Compiled(
            RULES
                .iter()
                .map(|r| {
                    let p = glib::cstring(r.pattern.as_bytes());
                    // SAFETY: a C string; NULL when the pattern does not compile
                    unsafe { g_regex_new(p.as_ptr(), REGEX_OPTIMIZE, 0, null_mut()) }
                })
                .collect(),
        )
    })
    .0
}

/// line with each byte of its invalid UTF-8 sequences replaced by 0x1A (the
/// byte offsets stay): GRegex does not check its subject, and PCRE2 reads
/// past the end of an invalid one (the C crashed or took bytes after the line)
fn valid_bytes(line: &[u8]) -> std::borrow::Cow<'_, [u8]> {
    if std::str::from_utf8(line).is_ok() {
        return std::borrow::Cow::Borrowed(line);
    }
    let mut out = line.to_vec();
    let mut i = 0;
    while let Err(e) = std::str::from_utf8(&line[i..]) {
        i += e.valid_up_to();
        let n = e.error_len().unwrap_or(line.len() - i);
        out[i..i + n].fill(0x1A);
        i += n;
    }
    std::borrow::Cow::Owned(out)
}

/// Start and end of the group n when re matches line (-1 when the group
/// took no part)
fn match_name(re: *mut c_void, line: &[u8]) -> Option<(c_int, c_int)> {
    let line = valid_bytes(line);
    let mut mi = null_mut();
    let (mut s, mut e) = (-1, -1);
    // SAFETY: a compiled regex, line.len() bytes at its pointer
    unsafe {
        let ok = g_regex_match_full(re, line.as_ptr().cast(), line.len() as isize, 0, 0, &mut mi, null_mut()) != 0;
        if ok {
            g_match_info_fetch_named_pos(mi, c"n".as_ptr(), &mut s, &mut e);
        }
        g_match_info_free(mi);
        ok.then_some((s, e))
    }
}

fn is_word_char(lang: c_int, c: u8) -> bool {
    // SAFETY: a plain call
    unsafe { code_is_word_char(lang, c as u32) != 0 }
}

#[no_mangle]
pub extern "C" fn code_scan_supported(lang: c_int) -> Gboolean {
    // An enum without negative values: unsigned in C
    ((lang != LANG_NONE && lang as u32 <= LANG_OBJC as u32) || lang == LANG_LATEX) as Gboolean
}

#[no_mangle]
pub extern "C" fn code_scan_preferred(lang: c_int) -> Gboolean {
    (lang == LANG_LATEX) as Gboolean
}

struct Sink<'a> {
    only: Option<&'a [u8]>,
    out: *mut GPtrArray,
}

/// Control keywords that look like a call followed by a block: if (x) {
fn is_control_word(s: &[u8]) -> bool {
    const WORDS: [&[u8]; 17] = [
        b"if", b"elif", b"else", b"for", b"foreach", b"while", b"until", b"do", b"switch", b"case", b"catch", b"return",
        b"function", b"with", b"typeof", b"await", b"yield",
    ];
    WORDS.contains(&s)
}

fn add(sink: &Sink, line: &[u8], line_no: c_int, s: usize, e: usize, kind: c_int, decl: bool) {
    if e <= s || is_control_word(&line[s..e]) {
        return;
    }
    if sink.only.is_some_and(|o| o != &line[s..e]) {
        return;
    }
    // SAFETY: pointers into line with their lengths
    unsafe {
        let sym = code_symbol_new(line[s..].as_ptr().cast(), e - s, kind, decl as Gboolean, line_no, s as c_int, line.as_ptr().cast(), line.len());
        glib::g_ptr_array_add(sink.out, sym);
    }
}

/// Makefile targets "a b: deps": each name, special and pattern targets excluded
fn add_targets(sink: &Sink, line: &[u8], line_no: c_int, s: usize, e: usize) {
    let mut i = s;
    while i < e {
        while i < e && glib::is_space(line[i]) {
            i += 1;
        }
        let w = i;
        while i < e && !glib::is_space(line[i]) {
            i += 1;
        }
        if i > w && line[w] != b'.' && !line[w..i].contains(&b'$') && !line[w..i].contains(&b'%') {
            add(sink, line, line_no, w, i, SYM_TARGET, false);
        }
    }
}

/// Leading whitespace length
fn indent_of(line: &[u8]) -> usize {
    line.iter().position(|&c| c != b' ' && c != b'\t').unwrap_or(line.len())
}

/// Occurrences of tok in line, not overlapping (for docstrings)
fn count_token(line: &[u8], tok: &[u8]) -> usize {
    let mut n = 0;
    let mut i = 0;
    while i + tok.len() <= line.len() {
        if &line[i..i + tok.len()] == tok {
            n += 1;
            i += tok.len();
        } else {
            i += 1;
        }
    }
    n
}

fn scan_lines(text: &[u8], lang: c_int, sink: &Sink) {
    let compiled = compiled();
    let mut in_comment = false; // block comment, Python docstring, Ruby =begin
    let mut doc_quote: &[u8] = b""; // Python: the quotes that opened the docstring
    let mut block = BLOCK_NONE;
    let mut block_indent = 0;
    let mut line_no: c_int = 0;
    let mut p = 0;
    while p < text.len() {
        let rest = &text[p..];
        let nl = rest.iter().position(|&c| c == b'\n');
        let mut line = &rest[..nl.unwrap_or(rest.len())];
        p = nl.map_or(text.len(), |n| p + n + 1);
        let this_line = line_no;
        line_no += 1;
        if line.last() == Some(&b'\r') {
            line = &line[..line.len() - 1];
        }
        let ind = indent_of(line);
        let t = &line[ind..];

        // Comments
        if lang == LANG_PYTHON {
            if in_comment {
                if count_token(line, doc_quote) % 2 == 1 {
                    in_comment = false;
                }
                continue;
            }
        } else if lang == LANG_RUBY {
            if in_comment {
                if line.starts_with(b"=end") {
                    in_comment = false;
                }
                continue;
            }
            if line.starts_with(b"=begin") {
                in_comment = true;
                continue;
            }
        } else if lang == LANG_LUA {
            if in_comment {
                if count_token(line, b"]]") > 0 {
                    in_comment = false;
                }
                continue;
            }
            if t.starts_with(b"--[[") || t.starts_with(b"--[=[") {
                in_comment = count_token(line, b"]]") == 0;
                continue;
            }
            if t.starts_with(b"--") {
                continue;
            }
        } else if lang == LANG_JS || lang == LANG_GO || lang == LANG_RUST {
            if in_comment {
                if count_token(line, b"*/") > 0 {
                    in_comment = false;
                }
                continue;
            }
            if t.starts_with(b"/*") {
                in_comment = count_token(t, b"*/") == 0;
                continue;
            }
            if t.starts_with(b"//") || t.starts_with(b"*") {
                continue;
            }
        }
        if matches!(lang, LANG_PYTHON | LANG_SHELL | LANG_RUBY | LANG_MAKE) && t.starts_with(b"#") {
            continue;
        }
        if lang == LANG_MAKE && line.first() == Some(&b'\t') {
            continue; // recipe
        }

        // End of Go and Rust blocks
        if matches!(block, BLOCK_GO_CONST | BLOCK_GO_VAR | BLOCK_GO_TYPE) {
            if t.starts_with(b")") {
                block = BLOCK_NONE;
                continue;
            }
        } else if block != BLOCK_NONE && t.starts_with(b"}") && (lang == LANG_GO || ind <= block_indent) {
            block = BLOCK_NONE;
            continue;
        }
        if lang == LANG_GO && block == BLOCK_NONE {
            if line.starts_with(b"const (") {
                block = BLOCK_GO_CONST;
            } else if line.starts_with(b"var (") {
                block = BLOCK_GO_VAR;
            } else if line.starts_with(b"type (") {
                block = BLOCK_GO_TYPE;
            }
            if block != BLOCK_NONE {
                continue;
            }
        }

        for (rule, &re) in RULES.iter().zip(compiled) {
            if rule.lang != lang || rule.block != block || re.is_null() {
                continue;
            }
            if rule.flags & RULE_TOP_ONLY != 0 && ind > 0 {
                continue;
            }
            let Some((mut s, e)) = match_name(re, line) else {
                continue;
            };
            if s < 0 || e <= s {
                continue;
            }
            if rule.flags & RULE_LAST_PART != 0 {
                for k in (s + 1..e).rev() {
                    if line[k as usize] == b'.' || line[k as usize] == b':' {
                        s = k + 1;
                        break;
                    }
                }
            }
            let kind = if ind > 0 { rule.indented } else { rule.top };
            if rule.flags & RULE_TARGETS != 0 {
                add_targets(sink, line, this_line, s as usize, e as usize);
            } else {
                add(sink, line, this_line, s as usize, e as usize, kind, rule.flags & RULE_DECL != 0);
            }
            if rule.opens != BLOCK_NONE {
                block = rule.opens;
                block_indent = ind;
            }
            break;
        }

        // A docstring opened on this line (after its symbol, if any)
        if lang == LANG_PYTHON {
            if count_token(line, b"\"\"\"") % 2 == 1 {
                in_comment = true;
                doc_quote = b"\"\"\"";
            } else if count_token(line, b"'''") % 2 == 1 {
                in_comment = true;
                doc_quote = b"'''";
            }
        }
    }
}

/// # Safety
/// `text` holds len bytes (or is NULL), `only_name` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn code_scan_text(text: *const c_char, len: usize, lang: c_int, only_name: *const c_char) -> *mut GPtrArray {
    let out = glib::g_ptr_array_new_with_free_func(Some(code_symbol_free));
    if text.is_null() || code_scan_supported(lang) == 0 {
        return out;
    }
    if !only_name.is_null() && code_text_has_word(text, len, only_name, lang) == 0 {
        return out;
    }
    match lang {
        LANG_C | LANG_CPP | LANG_JAVA | LANG_CSHARP => code_scan_c(text, len, lang, only_name, out),
        LANG_OBJC => code_scan_c(text, len, LANG_C, only_name, out),
        LANG_LATEX => {
            glib::g_ptr_array_unref(out);
            return crate::code::code_scan_tex::code_scan_tex(text, len, only_name);
        }
        _ => {
            let sink = Sink { only: glib::cstr(only_name), out };
            scan_lines(std::slice::from_raw_parts(text.cast(), len), lang, &sink);
        }
    }
    out
}

/// The lines of text, without their '\n' (an empty last line after a final
/// '\n'), nor the '\r' before it when cr
fn split_lines(text: &[u8], cr: bool) -> Vec<&[u8]> {
    text.split(|&c| c == b'\n')
        .map(|l| match l.last() {
            Some(b'\r') if cr => &l[..l.len() - 1],
            _ => l,
        })
        .collect()
}

/// Byte column of the first whole-word occurrence of name in line, from
/// index from
fn find_in_line(line: &[u8], lang: c_int, name: &[u8], from: usize) -> Option<usize> {
    let nlen = name.len();
    let mut i = from;
    while i + nlen <= line.len() {
        if &line[i..i + nlen] == name {
            let before = i == 0 || line[i - 1] >= 0x80 || !is_word_char(lang, line[i - 1]);
            let after = i + nlen == line.len() || line[i + nlen] >= 0x80 || !is_word_char(lang, line[i + nlen]);
            if before && after {
                return Some(i);
            }
        }
        i += 1;
    }
    None
}

/// First occurrence of name in lines [first, last] other than the cursor
fn first_occurrence(lines: &[&[u8]], first: i64, last: i64, lang: c_int, name: &[u8], cursor_line: i64, cursor_column: i64) -> Option<(c_int, c_int)> {
    let mut l = first;
    while l <= last && l < lines.len() as i64 {
        let s = lines[l as usize];
        let mut from = 0;
        while let Some(col) = find_in_line(s, lang, name, from) {
            let at_cursor = l == cursor_line && cursor_column >= col as i64 && cursor_column <= (col + name.len()) as i64;
            if !at_cursor {
                return Some((l as c_int, col as c_int));
            }
            from = col + name.len();
        }
        l += 1;
    }
    None
}

/// # Safety
/// `text` holds len bytes (or is NULL), `name` is NULL or a C string, `line`
/// and `column` can be written.
#[no_mangle]
pub unsafe extern "C" fn code_scan_local_definition(text: *const c_char, len: usize, lang: c_int, name: *const c_char, cursor_line: c_int, cursor_column: c_int, line: *mut c_int, column: *mut c_int) -> Gboolean {
    let Some(name) = glib::cstr(name) else {
        return 0;
    };
    if text.is_null() || name.is_empty() {
        return 0;
    }
    let lines = split_lines(std::slice::from_raw_parts(text.cast(), len), false);
    let cursor_line = (cursor_line as i64).min(lines.len() as i64 - 1);
    // Scope start: the nearest line at or above the cursor that starts at
    // column 0 with code (not a brace, comment or preprocessor line; the C
    // strchr() also took a NUL for one of them)
    let mut scope = 0;
    let mut l = cursor_line;
    while l >= 0 {
        let s = lines[l as usize];
        if !s.is_empty() && !glib::is_space(s[0]) && !b"{}#/*)\0".contains(&s[0]) {
            scope = l;
            break;
        }
        l -= 1;
    }
    let cursor_column = cursor_column as i64;
    let found = first_occurrence(&lines, scope, cursor_line, lang, name, cursor_line, cursor_column)
        .or_else(|| first_occurrence(&lines, 0, lines.len() as i64 - 1, lang, name, cursor_line, cursor_column));
    match found {
        Some((l, c)) => {
            *line = l;
            *column = c;
            1
        }
        None => 0,
    }
}

// --- Help: documentation comments, calls, parameters ---

/// g_strndup() then g_strstrip()
fn trimmed(s: &[u8]) -> Vec<u8> {
    glib::strip(glib::until_nul(s)).to_vec()
}

/// '#' starts a comment in lang
fn hash_comments(lang: c_int) -> bool {
    matches!(lang, LANG_PYTHON | LANG_SHELL | LANG_RUBY | LANG_MAKE | LANG_PERL | LANG_R | LANG_TCL | LANG_ELIXIR | LANG_JULIA)
}

/// Remove comment markers of one line of a comment block
fn strip_marker(line: &[u8], lang: c_int) -> Vec<u8> {
    if lang == LANG_LATEX {
        let start = line.iter().position(|&c| c != b'%').unwrap_or(line.len());
        return glib::strip(&line[start..]).to_vec();
    }
    const PREFIXES: [&[u8]; 11] = [b"///", b"//!", b"//", b"/**", b"/*!", b"/*", b"*/", b"*", b"#", b"--", b";"];
    let mut t = line;
    for prefix in PREFIXES {
        if t.starts_with(prefix) {
            // '#' and '--' only in their languages
            if prefix == b"#" && !hash_comments(lang) {
                continue;
            }
            if prefix == b"--" && !(lang == LANG_LUA || lang == LANG_HASKELL) {
                continue;
            }
            if prefix == b";" {
                continue;
            }
            t = &t[prefix.len()..];
            break;
        }
    }
    if t.ends_with(b"*/") {
        t = &t[..t.len() - 2];
    }
    glib::strip(t).to_vec()
}

fn is_comment_line(t: &[u8], lang: c_int) -> bool {
    if lang == LANG_LATEX {
        return t.first() == Some(&b'%');
    }
    if t.starts_with(b"//") || t.starts_with(b"/*") || t.starts_with(b"*") || t.ends_with(b"*/") {
        return !matches!(lang, LANG_PYTHON | LANG_SHELL | LANG_MAKE);
    }
    if t.starts_with(b"#") && !t.starts_with(b"#include") && !t.starts_with(b"#define") && !t.starts_with(b"#if") && !t.starts_with(b"#!") {
        return hash_comments(lang);
    }
    if t.starts_with(b"--") {
        return lang == LANG_LUA || lang == LANG_HASKELL;
    }
    false
}

fn doc_comment(text: &[u8], lang: c_int, line: usize) -> Option<Vec<u8>> {
    let lines = split_lines(text, true);
    if line >= lines.len() {
        return None;
    }
    let mut parts: Vec<Vec<u8>> = Vec::new();
    if lang == LANG_PYTHON {
        // Docstring: first statement of the body, after the def / class line(s)
        let mut l = line + 1;
        while l < lines.len() && trimmed(lines[l]).is_empty() {
            l += 1;
        }
        let first = if l < lines.len() { trimmed(lines[l]) } else { Vec::new() };
        let quote: Option<&[u8]> = if first.starts_with(b"\"\"\"") {
            Some(b"\"\"\"")
        } else if first.starts_with(b"'''") {
            Some(b"'''")
        } else {
            None
        };
        if let Some(quote) = quote {
            let mut rest = first[3..].to_vec();
            loop {
                let close = rest.windows(3).position(|w| w == quote);
                if let Some(c) = close {
                    rest.truncate(c);
                }
                parts.push(glib::strip(&rest).to_vec());
                l += 1;
                if close.is_some() || l >= lines.len() {
                    break;
                }
                rest = glib::until_nul(lines[l]).to_vec();
            }
        }
    }
    if parts.is_empty() {
        // Comment block right above (attributes / decorators skipped)
        let mut l = line as i64 - 1;
        while l >= 0 {
            let t = trimmed(lines[l as usize]);
            let decorator = (t.first() == Some(&b'@') || t.starts_with(b"#[")) && lang != LANG_SHELL;
            if !decorator {
                break;
            }
            l -= 1;
        }
        let last = l;
        while l >= 0 {
            let t = trimmed(lines[l as usize]);
            if t.is_empty() || !is_comment_line(&t, lang) {
                break;
            }
            l -= 1;
        }
        for i in l + 1..=last {
            parts.push(strip_marker(&trimmed(lines[i as usize]), lang));
        }
    }
    // Drop empty lines at both ends, join the rest
    let start = parts.iter().position(|p| !p.is_empty())?;
    let end = parts.iter().rposition(|p| !p.is_empty())? + 1;
    Some(parts[start..end].join(&b'\n'))
}

/// # Safety
/// `text` holds len bytes, or is NULL.
#[no_mangle]
pub unsafe extern "C" fn code_scan_doc_comment(text: *const c_char, len: usize, lang: c_int, line: c_int) -> *mut c_char {
    if text.is_null() || line < 0 {
        return null_mut();
    }
    doc_comment(std::slice::from_raw_parts(text.cast(), len), lang, line as usize).map_or(null_mut(), |d| glib::strdup(&d))
}

/// The innermost call around index: (name start, name end, argument)
fn call_at(line: &[u8], index: usize, lang: c_int) -> Option<(usize, usize, c_int)> {
    let mut in_string = false;
    let mut quote = 0u8;
    // Unclosed '(' '[' '{' with the commas seen at their level
    let mut opens: Vec<(usize, c_int)> = Vec::new();
    let mut i = 0;
    while i < index {
        let c = line[i];
        if in_string {
            if c == b'\\' {
                i += 1;
            } else if c == quote {
                in_string = false;
            }
            i += 1;
            continue;
        }
        match c {
            b'"' | b'\'' | b'`' => {
                in_string = true;
                quote = c;
            }
            b'(' | b'[' | b'{' => opens.push((i, 0)),
            b')' | b']' | b'}' => {
                opens.pop();
            }
            b',' => {
                if let Some(o) = opens.last_mut() {
                    o.1 += 1;
                }
            }
            _ => {}
        }
        i += 1;
    }
    // The innermost '(' (brackets and braces are not calls)
    let &(open, argument) = opens.iter().rev().find(|o| line[o.0] == b'(')?;
    let mut e = open;
    while e > 0 && (line[e - 1] == b' ' || line[e - 1] == b'\t') {
        e -= 1;
    }
    let mut s = e;
    while s > 0 && (line[s - 1] >= 0x80 || is_word_char(lang, line[s - 1])) {
        s -= 1;
    }
    (s < e && !line[s].is_ascii_digit()).then_some((s, e, argument))
}

/// # Safety
/// `line` is NULL or holds len bytes (a C string when len < 0); the out
/// pointers can be written.
#[no_mangle]
pub unsafe extern "C" fn code_scan_call_at(line: *const c_char, len: isize, index: c_int, lang: c_int, name_start: *mut c_int, name_end: *mut c_int, argument: *mut c_int) -> Gboolean {
    if line.is_null() {
        return 0;
    }
    let len = if len < 0 { std::ffi::CStr::from_ptr(line).to_bytes().len() } else { len as usize };
    let line = std::slice::from_raw_parts(line.cast::<u8>(), len);
    let index = (index as i64).clamp(0, len as i64) as usize;
    match call_at(line, index, lang) {
        Some((s, e, a)) => {
            *name_start = s as c_int;
            *name_end = e as c_int;
            *argument = a;
            1
        }
        None => 0,
    }
}

fn parameter_range(sig: &[u8], arg: c_int) -> Option<(usize, usize)> {
    let open = sig.iter().position(|&c| c == b'(')?;
    let mut depth = 0;
    let mut current = 0;
    let mut s = open + 1;
    for (i, &c) in sig.iter().enumerate().skip(s) {
        if matches!(c, b'(' | b'[' | b'{' | b'<') {
            depth += 1;
        } else if matches!(c, b')' | b']' | b'}' | b'>') && depth > 0 {
            depth -= 1;
        } else if (c == b',' || c == b')') && depth == 0 {
            if current == arg {
                let (mut a, mut b) = (s, i);
                while a < b && sig[a] == b' ' {
                    a += 1;
                }
                while b > a && sig[b - 1] == b' ' {
                    b -= 1;
                }
                // "f()" and C's "f(void)" have no parameter
                if a == b || (c == b')' && current == 0 && &sig[a..b] == b"void") {
                    return None;
                }
                return Some((a, b));
            }
            if c == b')' {
                return None;
            }
            current += 1;
            s = i + 1;
        }
    }
    None
}

/// # Safety
/// `signature` is NULL or a C string; the out pointers can be written.
#[no_mangle]
pub unsafe extern "C" fn code_scan_parameter_range(signature: *const c_char, arg: c_int, start: *mut c_int, end: *mut c_int) -> Gboolean {
    let Some(sig) = glib::cstr(signature) else {
        return 0;
    };
    if arg < 0 {
        return 0;
    }
    match parameter_range(sig, arg) {
        Some((a, b)) => {
            *start = a as c_int;
            *end = b as c_int;
            1
        }
        None => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_utf8() {
        assert_eq!(&*valid_bytes(b"def \xff"), b"def \x1a");
        assert_eq!(&*valid_bytes(b"a\xe2\x82b\xc3\xa9\0"), b"a\x1a\x1ab\xc3\xa9\0");
        assert_eq!(&*valid_bytes(b"x\xf0\x9f"), b"x\x1a\x1a");
    }

    #[test]
    fn tokens() {
        assert_eq!(count_token(b"\"\"\"\"\"\"", b"\"\"\""), 2);
        assert_eq!(count_token(b"aaaa", b"aa"), 2);
    }

    #[test]
    fn parameters() {
        assert_eq!(parameter_range(b"f(int a, char* b)", 1), Some((9, 16)));
        assert_eq!(parameter_range(b"f(void)", 0), None);
        assert_eq!(parameter_range(b"f(a<b, c>, d)", 1), Some((11, 12)));
    }

    #[test]
    fn markers() {
        assert_eq!(strip_marker(b"/** doc */", LANG_C), b"doc");
        assert_eq!(strip_marker(b"# x", LANG_C), b"# x");
        assert_eq!(strip_marker(b"%% t", LANG_LATEX), b"t");
    }
}
