//! Symbol scanners of the built-in code index (code/code_scan.rs)
#![forbid(unsafe_code)]

use crate::code::code_scan_c::code_scan_c;
use crate::code::code_symbol::CodeLang;
use crate::code::code_symbol::SymbolKind;
use crate::code::code_symbol::{code_is_word_char, code_text_has_word, CodeSymbol};
use crate::glib;
use gtk4::glib::{Regex, RegexCompileFlags, RegexMatchFlags};
use std::cell::RefCell;
use std::ffi::c_int;

/// Rule flag: only at column 0
const RULE_TOP_ONLY: u32 = 1 << 0;
/// Rule flag: keep the last part of a dotted name (M.foo, A::B)
const RULE_LAST_PART: u32 = 1 << 1;
/// Rule flag: Makefile, several targets before ':'
const RULE_TARGETS: u32 = 1 << 2;
/// Rule flag: a declaration, not a definition
const RULE_DECL: u32 = 1 << 3;

// Line-scoped states for the blocks of Go and Rust
/// The block a line of Go or Rust is in
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Block {
    None,
    GoConst,
    GoVar,
    GoType,
    GoStruct,
    GoInterface,
    RustStruct,
    RustEnum,
}

struct Rule {
    lang: CodeLang,
    /// Block::None: anywhere outside blocks; else only inside it
    block: Block,
    /// The name is the group (?P<n>...)
    pattern: &'static str,
    /// Kind at column 0
    top: SymbolKind,
    indented: SymbolKind,
    flags: u32,
    /// Block entered after the line (Go, Rust)
    opens: Block,
}

#[rustfmt::skip]
static RULES: [Rule; 46] = [
    Rule { lang: CodeLang::Python, block: Block::None, pattern: r#"^\s*(?:async\s+)?def\s+(?P<n>[A-Za-z_]\w*)"#, top: SymbolKind::Function, indented: SymbolKind::Method, flags: 0, opens: Block::None },
    Rule { lang: CodeLang::Python, block: Block::None, pattern: r#"^\s*class\s+(?P<n>[A-Za-z_]\w*)"#, top: SymbolKind::Class, indented: SymbolKind::Class, flags: 0, opens: Block::None },
    Rule { lang: CodeLang::Python, block: Block::None, pattern: r#"^\s+self\.(?P<n>[A-Za-z_]\w*)\s*(?::[^=]*)?=(?!=)"#, top: SymbolKind::Field, indented: SymbolKind::Field, flags: 0, opens: Block::None },
    Rule { lang: CodeLang::Python, block: Block::None, pattern: r#"^(?P<n>[A-Za-z_]\w*)\s*(?::[^=]*)?=(?!=)"#, top: SymbolKind::Variable, indented: SymbolKind::Variable, flags: RULE_TOP_ONLY, opens: Block::None },
    Rule { lang: CodeLang::Shell, block: Block::None, pattern: r#"^\s*function\s+(?P<n>[A-Za-z_][\w:.-]*)"#, top: SymbolKind::Function, indented: SymbolKind::Function, flags: 0, opens: Block::None },
    Rule { lang: CodeLang::Shell, block: Block::None, pattern: r#"^\s*(?P<n>[A-Za-z_][\w:.-]*)\s*\(\s*\)"#, top: SymbolKind::Function, indented: SymbolKind::Function, flags: 0, opens: Block::None },
    Rule { lang: CodeLang::Shell, block: Block::None, pattern: r#"^\s*(?:(?:export|local|readonly|declare|typeset)(?:\s+-\w+)*\s+)?(?P<n>[A-Za-z_]\w*)(?:\[[^\]]*\])?\+?="#, top: SymbolKind::Variable, indented: SymbolKind::Variable, flags: 0, opens: Block::None },
    Rule { lang: CodeLang::Js, block: Block::None, pattern: r#"^\s*(?:export\s+)?(?:default\s+)?(?:async\s+)?function\s*\*?\s*(?P<n>[\w$]+)"#, top: SymbolKind::Function, indented: SymbolKind::Function, flags: 0, opens: Block::None },
    Rule { lang: CodeLang::Js, block: Block::None, pattern: r#"^\s*(?:export\s+)?(?:default\s+)?(?:abstract\s+)?class\s+(?P<n>[\w$]+)"#, top: SymbolKind::Class, indented: SymbolKind::Class, flags: 0, opens: Block::None },
    Rule { lang: CodeLang::Js, block: Block::None, pattern: r#"^\s*(?:export\s+)?(?:declare\s+)?(?:const\s+)?(?:interface|type|enum)\s+(?P<n>[\w$]+)"#, top: SymbolKind::Type, indented: SymbolKind::Type, flags: 0, opens: Block::None },
    Rule { lang: CodeLang::Js, block: Block::None, pattern: r#"^\s*(?:export\s+)?(?:declare\s+)?(?:namespace|module)\s+(?P<n>[\w$.]+)"#, top: SymbolKind::Module, indented: SymbolKind::Module, flags: RULE_LAST_PART, opens: Block::None },
    Rule { lang: CodeLang::Js, block: Block::None, pattern: r#"^\s*(?:export\s+)?(?:declare\s+)?(?:const|let|var)\s+(?P<n>[\w$]+)"#, top: SymbolKind::Variable, indented: SymbolKind::Variable, flags: 0, opens: Block::None },
    Rule { lang: CodeLang::Js, block: Block::None, pattern: r#"^\s+(?:(?:static|async|get|set|public|private|protected|readonly|override)\s+)*(?P<n>[\w$]+)\s*(?:<[^>]*>)?\s*\([^)]*\)\s*(?::\s*[^={]+)?\{"#, top: SymbolKind::Method, indented: SymbolKind::Method, flags: 0, opens: Block::None },
    Rule { lang: CodeLang::Go, block: Block::None, pattern: r#"^func\s+\([^)]*\)\s*(?P<n>\w+)"#, top: SymbolKind::Method, indented: SymbolKind::Method, flags: 0, opens: Block::None },
    Rule { lang: CodeLang::Go, block: Block::None, pattern: r#"^func\s+(?P<n>\w+)"#, top: SymbolKind::Function, indented: SymbolKind::Function, flags: 0, opens: Block::None },
    Rule { lang: CodeLang::Go, block: Block::None, pattern: r#"^\s*type\s+(?P<n>\w+)\s+struct\s*\{\s*$"#, top: SymbolKind::Type, indented: SymbolKind::Type, flags: 0, opens: Block::GoStruct },
    Rule { lang: CodeLang::Go, block: Block::None, pattern: r#"^\s*type\s+(?P<n>\w+)\s+interface\s*\{\s*$"#, top: SymbolKind::Type, indented: SymbolKind::Type, flags: 0, opens: Block::GoInterface },
    Rule { lang: CodeLang::Go, block: Block::None, pattern: r#"^\s*type\s+(?P<n>\w+)"#, top: SymbolKind::Type, indented: SymbolKind::Type, flags: 0, opens: Block::None },
    Rule { lang: CodeLang::Go, block: Block::None, pattern: r#"^const\s+(?P<n>\w+)"#, top: SymbolKind::Constant, indented: SymbolKind::Constant, flags: 0, opens: Block::None },
    Rule { lang: CodeLang::Go, block: Block::None, pattern: r#"^var\s+(?P<n>\w+)"#, top: SymbolKind::Variable, indented: SymbolKind::Variable, flags: 0, opens: Block::None },
    Rule { lang: CodeLang::Go, block: Block::GoConst, pattern: r#"^\s+(?P<n>[A-Za-z_]\w*)"#, top: SymbolKind::Constant, indented: SymbolKind::Constant, flags: 0, opens: Block::None },
    Rule { lang: CodeLang::Go, block: Block::GoVar, pattern: r#"^\s+(?P<n>[A-Za-z_]\w*)"#, top: SymbolKind::Variable, indented: SymbolKind::Variable, flags: 0, opens: Block::None },
    Rule { lang: CodeLang::Go, block: Block::GoType, pattern: r#"^\s+(?P<n>[A-Za-z_]\w*)"#, top: SymbolKind::Type, indented: SymbolKind::Type, flags: 0, opens: Block::None },
    Rule { lang: CodeLang::Go, block: Block::GoStruct, pattern: r#"^\s+(?P<n>[A-Za-z_]\w*)(?:\s*,\s*\w+)*\s+[^\s/]"#, top: SymbolKind::Field, indented: SymbolKind::Field, flags: 0, opens: Block::None },
    Rule { lang: CodeLang::Go, block: Block::GoInterface, pattern: r#"^\s+(?P<n>[A-Za-z_]\w*)\s*\("#, top: SymbolKind::Method, indented: SymbolKind::Method, flags: RULE_DECL, opens: Block::None },
    Rule { lang: CodeLang::Rust, block: Block::None, pattern: r#"^\s*(?:pub(?:\([^)]*\))?\s+)?(?:(?:const|async|unsafe|extern\s+"[^"]*")\s+)*fn\s+(?P<n>\w+)"#, top: SymbolKind::Function, indented: SymbolKind::Method, flags: 0, opens: Block::None },
    Rule { lang: CodeLang::Rust, block: Block::None, pattern: r#"^\s*(?:pub(?:\([^)]*\))?\s+)?struct\s+(?P<n>\w+)[^;(]*\{\s*$"#, top: SymbolKind::Type, indented: SymbolKind::Type, flags: 0, opens: Block::RustStruct },
    Rule { lang: CodeLang::Rust, block: Block::None, pattern: r#"^\s*(?:pub(?:\([^)]*\))?\s+)?enum\s+(?P<n>\w+)[^;]*\{\s*$"#, top: SymbolKind::Type, indented: SymbolKind::Type, flags: 0, opens: Block::RustEnum },
    Rule { lang: CodeLang::Rust, block: Block::None, pattern: r#"^\s*(?:pub(?:\([^)]*\))?\s+)?(?:struct|enum|union|trait|type)\s+(?P<n>\w+)"#, top: SymbolKind::Type, indented: SymbolKind::Type, flags: 0, opens: Block::None },
    Rule { lang: CodeLang::Rust, block: Block::None, pattern: r#"^\s*(?:pub(?:\([^)]*\))?\s+)?mod\s+(?P<n>\w+)"#, top: SymbolKind::Module, indented: SymbolKind::Module, flags: 0, opens: Block::None },
    Rule { lang: CodeLang::Rust, block: Block::None, pattern: r#"^\s*(?:pub(?:\([^)]*\))?\s+)?(?:const|static)\s+(?:mut\s+)?(?P<n>\w+)\s*:"#, top: SymbolKind::Constant, indented: SymbolKind::Constant, flags: 0, opens: Block::None },
    Rule { lang: CodeLang::Rust, block: Block::None, pattern: r#"^\s*macro_rules!\s*(?P<n>\w+)"#, top: SymbolKind::Macro, indented: SymbolKind::Macro, flags: 0, opens: Block::None },
    Rule { lang: CodeLang::Rust, block: Block::RustStruct, pattern: r#"^\s+(?:pub(?:\([^)]*\))?\s+)?(?P<n>[a-z_]\w*)\s*:"#, top: SymbolKind::Field, indented: SymbolKind::Field, flags: 0, opens: Block::None },
    Rule { lang: CodeLang::Rust, block: Block::RustEnum, pattern: r#"^\s+(?P<n>[A-Z]\w*)"#, top: SymbolKind::Constant, indented: SymbolKind::Constant, flags: 0, opens: Block::None },
    Rule { lang: CodeLang::Lua, block: Block::None, pattern: r#"^\s*(?:local\s+)?function\s+(?P<n>[\w.:]+)"#, top: SymbolKind::Function, indented: SymbolKind::Function, flags: RULE_LAST_PART, opens: Block::None },
    Rule { lang: CodeLang::Lua, block: Block::None, pattern: r#"^\s*(?:local\s+)?(?P<n>[\w.]+)\s*=\s*function\b"#, top: SymbolKind::Function, indented: SymbolKind::Function, flags: RULE_LAST_PART, opens: Block::None },
    Rule { lang: CodeLang::Lua, block: Block::None, pattern: r#"^\s*local\s+(?P<n>[A-Za-z_]\w*)"#, top: SymbolKind::Variable, indented: SymbolKind::Variable, flags: 0, opens: Block::None },
    Rule { lang: CodeLang::Lua, block: Block::None, pattern: r#"^(?P<n>[A-Za-z_][\w.]*)\s*=(?!=)"#, top: SymbolKind::Variable, indented: SymbolKind::Variable, flags: RULE_TOP_ONLY | RULE_LAST_PART, opens: Block::None },
    Rule { lang: CodeLang::Ruby, block: Block::None, pattern: r#"^\s*def\s+(?:self\.)?(?P<n>\w+[?!=]?)"#, top: SymbolKind::Function, indented: SymbolKind::Method, flags: 0, opens: Block::None },
    Rule { lang: CodeLang::Ruby, block: Block::None, pattern: r#"^\s*class\s+(?P<n>[\w:]+)"#, top: SymbolKind::Class, indented: SymbolKind::Class, flags: RULE_LAST_PART, opens: Block::None },
    Rule { lang: CodeLang::Ruby, block: Block::None, pattern: r#"^\s*module\s+(?P<n>[\w:]+)"#, top: SymbolKind::Module, indented: SymbolKind::Module, flags: RULE_LAST_PART, opens: Block::None },
    Rule { lang: CodeLang::Ruby, block: Block::None, pattern: r#"^\s*attr_(?:reader|writer|accessor)\s+:(?P<n>\w+)"#, top: SymbolKind::Field, indented: SymbolKind::Field, flags: 0, opens: Block::None },
    Rule { lang: CodeLang::Ruby, block: Block::None, pattern: r#"^\s*(?P<n>[A-Z]\w*)\s*=(?!=)"#, top: SymbolKind::Constant, indented: SymbolKind::Constant, flags: 0, opens: Block::None },
    Rule { lang: CodeLang::Make, block: Block::None, pattern: r#"^define\s+(?P<n>[\w.-]+)"#, top: SymbolKind::Macro, indented: SymbolKind::Macro, flags: 0, opens: Block::None },
    Rule { lang: CodeLang::Make, block: Block::None, pattern: r#"^\s*(?:export\s+|override\s+)?(?P<n>[A-Za-z_][\w.-]*)\s*(?::::=|::=|:=|\?=|\+=|!=|=)"#, top: SymbolKind::Variable, indented: SymbolKind::Variable, flags: 0, opens: Block::None },
    Rule { lang: CodeLang::Make, block: Block::None, pattern: r#"^(?P<n>[^\s:=#$%.][^:=#]*?)\s*(?::(?![=:])|::(?!=))"#, top: SymbolKind::Target, indented: SymbolKind::Target, flags: RULE_TARGETS, opens: Block::None },
];

thread_local! {
    /// The compiled rules, None for a pattern that does not compile (a
    /// glib::Regex is not Send: compiled once in each thread that scans)
    static COMPILED: RefCell<Option<Vec<Option<Regex>>>> = const { RefCell::new(None) };
}

/// f with the compiled rules
fn with_compiled<R>(f: impl FnOnce(&[Option<Regex>]) -> R) -> R {
    COMPILED.with(|c| {
        let mut c = c.borrow_mut();
        let rules = c.get_or_insert_with(|| {
            RULES
                .iter()
                .map(|r| Regex::new(r.pattern, RegexCompileFlags::OPTIMIZE, RegexMatchFlags::empty()).ok().flatten())
                .collect()
        });
        f(rules)
    })
}

/// line with each byte of its invalid UTF-8 sequences replaced by 0x1A (the
/// byte offsets stay): GRegex does not check its subject, and PCRE2 reads
/// past the end of an invalid one (the C crashed or took bytes after the line).
/// A NUL is replaced too (a GStr has none): no pattern takes one.
fn valid_bytes(line: &[u8]) -> std::borrow::Cow<'_, [u8]> {
    if std::str::from_utf8(line).is_ok() && !line.contains(&0) {
        return std::borrow::Cow::Borrowed(line);
    }
    let mut out = line.to_vec();
    for b in out.iter_mut().filter(|b| **b == 0) {
        *b = 0x1A;
    }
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
fn match_name(re: &Regex, line: &[u8]) -> Option<(c_int, c_int)> {
    let line = valid_bytes(line);
    let Ok(text) = std::str::from_utf8(&line) else { return None };
    let subject = gtk4::glib::GString::from(text);
    let info = re.match_full(subject.as_gstr(), 0, RegexMatchFlags::empty()).ok()?;
    info.matches().then(|| info.fetch_named_pos("n").unwrap_or((-1, -1)))
}

fn is_word_char(lang: CodeLang, c: u8) -> bool {
    code_is_word_char(lang, c as u32)
}

pub fn code_scan_supported(lang: CodeLang) -> bool {
    // An enum without negative values: unsigned in C
    (lang != CodeLang::None && lang as u32 <= CodeLang::Objc as u32) || lang == CodeLang::Latex
}

pub fn code_scan_preferred(lang: CodeLang) -> bool {
    lang == CodeLang::Latex
}

struct Sink<'a> {
    only: Option<&'a [u8]>,
    out: RefCell<Vec<CodeSymbol>>,
}

/// Control keywords that look like a call followed by a block: if (x) {
fn is_control_word(s: &[u8]) -> bool {
    const WORDS: [&[u8]; 17] = [
        b"if",
        b"elif",
        b"else",
        b"for",
        b"foreach",
        b"while",
        b"until",
        b"do",
        b"switch",
        b"case",
        b"catch",
        b"return",
        b"function",
        b"with",
        b"typeof",
        b"await",
        b"yield",
    ];
    WORDS.contains(&s)
}

fn add(sink: &Sink, line: &[u8], line_no: c_int, s: usize, e: usize, kind: SymbolKind, decl: bool) {
    if e <= s || is_control_word(&line[s..e]) {
        return;
    }
    if sink.only.is_some_and(|o| o != &line[s..e]) {
        return;
    }
    sink.out.borrow_mut().push(CodeSymbol::new(&line[s..e], kind, decl, line_no, s as c_int, line));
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
            add(sink, line, line_no, w, i, SymbolKind::Target, false);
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

fn scan_lines(text: &[u8], lang: CodeLang, sink: &Sink) {
    with_compiled(|compiled| scan_lines_with(text, lang, sink, compiled));
}

fn scan_lines_with(text: &[u8], lang: CodeLang, sink: &Sink, compiled: &[Option<Regex>]) {
    let mut in_comment = false; // block comment, Python docstring, Ruby =begin
    let mut doc_quote: &[u8] = b""; // Python: the quotes that opened the docstring
    let mut block = Block::None;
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
        if lang == CodeLang::Python {
            if in_comment {
                if count_token(line, doc_quote) % 2 == 1 {
                    in_comment = false;
                }
                continue;
            }
        } else if lang == CodeLang::Ruby {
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
        } else if lang == CodeLang::Lua {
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
        } else if lang == CodeLang::Js || lang == CodeLang::Go || lang == CodeLang::Rust {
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
        if matches!(lang, CodeLang::Python | CodeLang::Shell | CodeLang::Ruby | CodeLang::Make) && t.starts_with(b"#") {
            continue;
        }
        if lang == CodeLang::Make && line.first() == Some(&b'\t') {
            continue; // recipe
        }

        // End of Go and Rust blocks
        if matches!(block, Block::GoConst | Block::GoVar | Block::GoType) {
            if t.starts_with(b")") {
                block = Block::None;
                continue;
            }
        } else if block != Block::None && t.starts_with(b"}") && (lang == CodeLang::Go || ind <= block_indent) {
            block = Block::None;
            continue;
        }
        if lang == CodeLang::Go && block == Block::None {
            if line.starts_with(b"const (") {
                block = Block::GoConst;
            } else if line.starts_with(b"var (") {
                block = Block::GoVar;
            } else if line.starts_with(b"type (") {
                block = Block::GoType;
            }
            if block != Block::None {
                continue;
            }
        }

        for (rule, re) in RULES.iter().zip(compiled) {
            let Some(re) = re.as_ref().filter(|_| rule.lang == lang && rule.block == block) else {
                continue;
            };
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
            if rule.opens != Block::None {
                block = rule.opens;
                block_indent = ind;
            }
            break;
        }

        // A docstring opened on this line (after its symbol, if any)
        if lang == CodeLang::Python {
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

/// The symbols of text: all of them, or those named only_name
pub fn code_scan_text(text: &[u8], lang: CodeLang, only_name: Option<&[u8]>) -> Vec<CodeSymbol> {
    let mut out = Vec::new();
    if !code_scan_supported(lang) {
        return out;
    }
    // The name as the C read it: up to a NUL
    let only_name = only_name.map(glib::until_nul);
    if only_name.is_some_and(|only| !code_text_has_word(text, only, lang)) {
        return out;
    }
    match lang {
        CodeLang::C | CodeLang::Cpp | CodeLang::Java | CodeLang::Csharp => code_scan_c(text, lang, only_name, &mut out),
        CodeLang::Objc => code_scan_c(text, CodeLang::C, only_name, &mut out),
        CodeLang::Latex => return crate::code::code_scan_tex::code_scan_tex(text, only_name),
        _ => {
            let sink = Sink { only: only_name, out: RefCell::new(out) };
            scan_lines(text, lang, &sink);
            return sink.out.into_inner();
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
fn find_in_line(line: &[u8], lang: CodeLang, name: &[u8], from: usize) -> Option<usize> {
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
fn first_occurrence(
    lines: &[&[u8]],
    first: i64,
    last: i64,
    lang: CodeLang,
    name: &[u8],
    cursor_line: i64,
    cursor_column: i64,
) -> Option<(c_int, c_int)> {
    let mut l = first;
    while l <= last && l < lines.len() as i64 {
        let s = lines[l as usize];
        let mut from = 0;
        while let Some(col) = find_in_line(s, lang, name, from) {
            let at_cursor =
                l == cursor_line && cursor_column >= col as i64 && cursor_column <= (col + name.len()) as i64;
            if !at_cursor {
                return Some((l as c_int, col as c_int));
            }
            from = col + name.len();
        }
        l += 1;
    }
    None
}

/// The first occurrence of name in the scope around the cursor, else in
/// the file: (line, column)
pub fn code_scan_local_definition(
    text: &[u8],
    lang: CodeLang,
    name: &[u8],
    cursor_line: c_int,
    cursor_column: c_int,
) -> Option<(c_int, c_int)> {
    let name = glib::until_nul(name);
    if name.is_empty() {
        return None;
    }
    let lines = split_lines(text, false);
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
    first_occurrence(&lines, scope, cursor_line, lang, name, cursor_line, cursor_column)
        .or_else(|| first_occurrence(&lines, 0, lines.len() as i64 - 1, lang, name, cursor_line, cursor_column))
}

// --- Help: documentation comments, calls, parameters ---

/// g_strndup() then g_strstrip()
fn trimmed(s: &[u8]) -> Vec<u8> {
    glib::strip(glib::until_nul(s)).to_vec()
}

/// '#' starts a comment in lang
fn hash_comments(lang: CodeLang) -> bool {
    matches!(
        lang,
        CodeLang::Python
            | CodeLang::Shell
            | CodeLang::Ruby
            | CodeLang::Make
            | CodeLang::Perl
            | CodeLang::R
            | CodeLang::Tcl
            | CodeLang::Elixir
            | CodeLang::Julia
    )
}

/// Remove comment markers of one line of a comment block
fn strip_marker(line: &[u8], lang: CodeLang) -> Vec<u8> {
    if lang == CodeLang::Latex {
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
            if prefix == b"--" && !(lang == CodeLang::Lua || lang == CodeLang::Haskell) {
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

fn is_comment_line(t: &[u8], lang: CodeLang) -> bool {
    if lang == CodeLang::Latex {
        return t.first() == Some(&b'%');
    }
    if t.starts_with(b"//") || t.starts_with(b"/*") || t.starts_with(b"*") || t.ends_with(b"*/") {
        return !matches!(lang, CodeLang::Python | CodeLang::Shell | CodeLang::Make);
    }
    if t.starts_with(b"#")
        && !t.starts_with(b"#include")
        && !t.starts_with(b"#define")
        && !t.starts_with(b"#if")
        && !t.starts_with(b"#!")
    {
        return hash_comments(lang);
    }
    if t.starts_with(b"--") {
        return lang == CodeLang::Lua || lang == CodeLang::Haskell;
    }
    false
}

fn doc_comment(text: &[u8], lang: CodeLang, line: usize) -> Option<Vec<u8>> {
    let lines = split_lines(text, true);
    if line >= lines.len() {
        return None;
    }
    let mut parts: Vec<Vec<u8>> = Vec::new();
    if lang == CodeLang::Python {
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
            let decorator = (t.first() == Some(&b'@') || t.starts_with(b"#[")) && lang != CodeLang::Shell;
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

/// The comment block just above (or at) a line, its markers removed
pub fn code_scan_doc_comment(text: &[u8], lang: CodeLang, line: c_int) -> Option<Vec<u8>> {
    if line < 0 {
        return None;
    }
    // A string of the C: up to a NUL
    doc_comment(text, lang, line as usize).map(|d| glib::until_nul(&d).to_vec())
}

/// The innermost call around index: (name start, name end, argument)
fn call_at(line: &[u8], index: usize, lang: CodeLang) -> Option<(usize, usize, c_int)> {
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

/// The innermost call around index in line: (name start, name end,
/// argument)
pub fn code_scan_call_at(line: &[u8], index: c_int, lang: CodeLang) -> Option<(c_int, c_int, c_int)> {
    let index = (index as i64).clamp(0, line.len() as i64) as usize;
    call_at(line, index, lang).map(|(s, e, a)| (s as c_int, e as c_int, a))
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

/// The byte range of parameter arg in a signature
pub fn code_scan_parameter_range(signature: &[u8], arg: c_int) -> Option<(c_int, c_int)> {
    if arg < 0 {
        return None;
    }
    parameter_range(glib::until_nul(signature), arg).map(|(a, b)| (a as c_int, b as c_int))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_utf8() {
        assert_eq!(&*valid_bytes(b"def \xff"), b"def \x1a");
        assert_eq!(&*valid_bytes(b"a\xe2\x82b\xc3\xa9\0"), b"a\x1a\x1ab\xc3\xa9\x1a");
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
        assert_eq!(strip_marker(b"/** doc */", CodeLang::C), b"doc");
        assert_eq!(strip_marker(b"# x", CodeLang::C), b"# x");
        assert_eq!(strip_marker(b"%% t", CodeLang::Latex), b"t");
    }
}
