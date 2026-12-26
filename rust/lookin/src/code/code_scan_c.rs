//! Symbol scanner for the C family (C, C++, Java, C#)
//! (code/code_scan_c.rs): a state machine over comments, string
//! literals, preprocessor lines, braces and statements, without a real
//! parser. Only the first branch of #if / #else is read.

#![forbid(unsafe_code)]

use super::code_symbol::{code_text_has_word, CodeSymbol};
use crate::code::code_symbol::CodeLang;
use crate::code::code_symbol::SymbolKind;
use std::cell::RefCell;

#[derive(Clone, Copy, PartialEq)]
enum BlkKind {
    Top,    // file scope
    Scope,  // extern "C" { }, namespace { }: still file scope
    Struct, // struct / union / class body: fields and methods
    Enum,   // enum body: constants
    Body,   // function body, initializer...: skipped
}

#[derive(Clone, Copy)]
struct Blk {
    kind: BlkKind,
    is_typedef: bool,
}

struct CScan<'a> {
    text: &'a [u8],
    lang: CodeLang,
    only: Option<&'a [u8]>,
    out: RefCell<&'a mut Vec<CodeSymbol>>,
    lines: Vec<usize>, // byte offset of each line start
    blocks: Vec<Blk>,
    acc: Vec<u8>,      // current statement, comments and literals blanked
    apos: Vec<usize>,  // source offset of each acc byte
    paren: i32,        // ( depth inside acc
    after_close: bool, // a struct / enum body just closed: names may follow
    after_close_typedef: bool,
    angles: bool, // < > are brackets in declarations (C++, Java, C#)
}

/// Words that are never a symbol name
const KEYWORDS: &[&[u8]] = &[
    b"_Alignas",
    b"_Alignof",
    b"_Atomic",
    b"_Bool",
    b"_Complex",
    b"_Noreturn",
    b"_Static_assert",
    b"_Thread_local",
    b"__asm",
    b"__asm__",
    b"__attribute",
    b"__attribute__",
    b"__declspec",
    b"__extension__",
    b"__inline",
    b"__inline__",
    b"__restrict",
    b"__restrict__",
    b"__typeof__",
    b"__volatile__",
    b"abstract",
    b"alignas",
    b"alignof",
    b"asm",
    b"async",
    b"auto",
    b"await",
    b"bool",
    b"break",
    b"byte",
    b"case",
    b"catch",
    b"char",
    b"class",
    b"const",
    b"consteval",
    b"constexpr",
    b"constinit",
    b"continue",
    b"decltype",
    b"default",
    b"defined",
    b"delegate",
    b"delete",
    b"do",
    b"double",
    b"else",
    b"enum",
    b"event",
    b"explicit",
    b"export",
    b"extends",
    b"extern",
    b"false",
    b"final",
    b"float",
    b"for",
    b"friend",
    b"goto",
    b"if",
    b"implements",
    b"import",
    b"inline",
    b"int",
    b"interface",
    b"internal",
    b"long",
    b"mutable",
    b"namespace",
    b"native",
    b"new",
    b"noexcept",
    b"null",
    b"nullptr",
    b"operator",
    b"override",
    b"package",
    b"partial",
    b"private",
    b"protected",
    b"public",
    b"readonly",
    b"record",
    b"register",
    b"restrict",
    b"return",
    b"sealed",
    b"short",
    b"signed",
    b"sizeof",
    b"static",
    b"static_assert",
    b"struct",
    b"switch",
    b"synchronized",
    b"template",
    b"this",
    b"throw",
    b"throws",
    b"transient",
    b"true",
    b"try",
    b"typedef",
    b"typename",
    b"typeof",
    b"union",
    b"unsigned",
    b"using",
    b"var",
    b"virtual",
    b"void",
    b"volatile",
    b"while",
];

fn is_keyword(w: &[u8]) -> bool {
    KEYWORDS.contains(&w)
}

/// The byte i of s, NUL past its end
fn at(s: &[u8], i: usize) -> u8 {
    s.get(i).copied().unwrap_or(0)
}

fn id_start(c: u8) -> bool {
    c.is_ascii_alphabetic() || c == b'_' || c == b'$'
}

fn id_char(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_' || c == b'$'
}

/// g_ascii_isspace(): no \v
fn is_space(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | b'\x0c' | b'\r')
}

/// Macro-like name: no lower-case letter, at least two characters
fn all_caps(w: &[u8]) -> bool {
    w.len() >= 2 && !w.iter().any(|c| c.is_ascii_lowercase())
}

/// strchr(s + from, c) != NULL: up to the first NUL
fn has_before_nul(s: &[u8], from: usize, c: u8) -> bool {
    s.get(from..).unwrap_or(&[]).iter().take_while(|&&b| b != 0).any(|&b| b == c)
}

/// g_strstr_len(t + from, max, "*/"): the index of the "*/", stopping at
/// a NUL
fn comment_end(t: &[u8], from: usize, max: usize) -> Option<usize> {
    if max < 2 {
        return None;
    }
    (0..=max - 2)
        .take_while(|&p| t[from + p] != 0)
        .find(|&p| t[from + p] == b'*' && t[from + p + 1] == b'/')
        .map(|p| from + p)
}

// ---- Output ----

impl CScan<'_> {
    fn line_of(&self, off: usize) -> usize {
        // the last line starting at or before off
        self.lines.partition_point(|&start| start <= off).max(1) - 1
    }

    fn emit_at(&self, off: usize, n: usize, kind: SymbolKind, decl: bool) {
        let name = &self.text[off..off + n];
        if self.only.is_some_and(|only| only != name) {
            return;
        }
        let line = self.line_of(off);
        let start = self.lines[line];
        let end = self.text[start..].iter().position(|&c| c == b'\n').map_or(self.text.len(), |p| start + p);
        let sym = CodeSymbol::new(name, kind, decl, line as i32, (off - start) as i32, &self.text[start..end]);
        self.out.borrow_mut().push(sym);
    }

    /// A name found at acc index i (identifiers are copied contiguously)
    fn emit(&self, i: usize, n: usize, kind: SymbolKind, decl: bool) {
        if n > 0 {
            self.emit_at(self.apos[i], n, kind, decl);
        }
    }

    fn acc_add(&mut self, c: u8, off: usize) {
        self.acc.push(c);
        self.apos.push(off);
    }

    fn acc_clear(&mut self) {
        self.acc.clear();
        self.apos.clear();
        self.paren = 0;
    }

    fn ctx_kind(&self) -> BlkKind {
        self.blocks[self.blocks.len() - 1].kind
    }

    fn push_block(&mut self, kind: BlkKind, is_typedef: bool) {
        self.blocks.push(Blk { kind, is_typedef });
    }
}

// ---- Statement analysis (on acc) ----

/// The identifier starting at i (0 when s[i] does not start one)
fn ident_len(s: &[u8], i: usize, e: usize) -> usize {
    if i >= e || !id_start(s[i]) {
        return 0;
    }
    (i..e).take_while(|&j| id_char(s[j])).count()
}

fn skip_spaces(s: &[u8], mut i: usize, e: usize) -> usize {
    while i < e && is_space(s[i]) {
        i += 1;
    }
    i
}

/// Depth tracker over (), [], {} and, when angles, <>
#[derive(Default)]
struct Depth {
    depth: i32,
    angle: i32,
}

impl Depth {
    /// Update the depth for s[i]; true when s[i] is at depth 0 (outside
    /// any bracket, the bracket characters themselves excluded)
    fn step(&mut self, angles: bool, s: &[u8], i: usize) -> bool {
        let c = s[i];
        if c == b'(' || c == b'[' || c == b'{' {
            self.depth += 1;
            return false;
        }
        if c == b')' || c == b']' || c == b'}' {
            if self.depth > 0 {
                self.depth -= 1;
            }
            return false;
        }
        if angles && self.depth == 0 {
            if c == b'<' && (i == 0 || s[i - 1] != b'<') && at(s, i + 1) != b'<' && at(s, i + 1) != b'=' {
                self.angle += 1;
                return false;
            }
            if c == b'>' && self.angle > 0 && (i == 0 || s[i - 1] != b'-') {
                self.angle -= 1;
                return false;
            }
        }
        self.depth == 0 && self.angle == 0
    }
}

/// First '=' at depth 0 that is an assignment
fn top_assign(angles: bool, s: &[u8], b: usize, e: usize) -> Option<usize> {
    let mut d = Depth::default();
    let mut i = b;
    while i < e {
        if d.step(angles, s, i) && s[i] == b'=' {
            if i + 1 < e && s[i + 1] == b'=' {
                i += 2;
                continue;
            }
            // strchr() of the operators also finds the NUL of its string
            let prev_op = i > b && (s[i - 1] == 0 || b"=!<>+-*/%&|^".contains(&s[i - 1]));
            if !prev_op {
                return Some(i);
            }
        }
        i += 1;
    }
    None
}

/// Last identifier at depth 0 in [b, e) that is not a keyword and not
/// followed by '(' (attributes)
fn last_name(angles: bool, s: &[u8], b: usize, e: usize) -> Option<(usize, usize)> {
    let mut d = Depth::default();
    let mut found = None;
    let mut i = b;
    while i < e {
        let top = d.step(angles, s, i);
        if !top || !id_start(s[i]) || (i > b && id_char(s[i - 1])) {
            i += 1;
            continue;
        }
        let len = ident_len(s, i, e);
        let after = skip_spaces(s, i + len, e);
        if !is_keyword(&s[i..i + len]) && !(after < e && s[after] == b'(') {
            found = Some((i, len));
        }
        i += len;
    }
    found
}

/// Number of tokens (identifiers, '*', '&') at depth 0 in [b, e)
fn count_tokens(angles: bool, s: &[u8], b: usize, e: usize) -> i32 {
    let mut d = Depth::default();
    let mut count = 0;
    let mut i = b;
    while i < e {
        if d.step(angles, s, i) {
            if s[i] == b'*' || s[i] == b'&' {
                count += 1;
            } else if id_start(s[i]) && (i == b || !id_char(s[i - 1])) {
                count += 1;
                i += ident_len(s, i, e);
                continue;
            }
        }
        i += 1;
    }
    count
}

/// A "(*name)" group (function pointer): the name inside
fn pointer_group(s: &[u8], open: usize, close: usize) -> Option<(usize, usize)> {
    let mut i = skip_spaces(s, open + 1, close);
    let mut star = false;
    while i < close && (s[i] == b'*' || s[i] == b'&' || s[i] == b'^' || is_space(s[i])) {
        if !is_space(s[i]) {
            star = true;
        }
        i += 1;
    }
    let len = ident_len(s, i, close);
    if !star || len == 0 {
        return None;
    }
    let mut j = skip_spaces(s, i + len, close);
    // Arrays of function pointers: (*name[4])
    if j < close && s[j] == b'[' {
        while j < close && s[j] != b']' {
            j += 1;
        }
        j = skip_spaces(s, j + 1, close);
    }
    (j == close).then_some((i, len))
}

/// Paren groups at depth 0 of [b, e): (open, close) indexes
fn top_groups(s: &[u8], b: usize, e: usize) -> Vec<(usize, usize)> {
    let mut groups = Vec::new();
    let mut depth = 0;
    let mut open = 0;
    for i in b..e {
        if s[i] == b'(' {
            if depth == 0 {
                open = i;
            }
            depth += 1;
        } else if s[i] == b')' && depth > 0 {
            depth -= 1;
            if depth == 0 {
                groups.push((open, i));
            }
        }
    }
    groups
}

/// Name of a function declared or defined by [b, e): the identifier before
/// its parameter list (the last paren group not preceded by an attribute
/// or a macro), or the name of a function pointer "(*name)(...)" (true)
fn function_name(s: &[u8], b: usize, e: usize) -> Option<(usize, usize, bool)> {
    let groups = top_groups(s, b, e);
    let n = groups.len();
    for (k, &(open, close)) in groups.iter().enumerate().rev() {
        if k + 1 < n {
            if let Some((at, len)) = pointer_group(s, open, close) {
                return Some((at, len, true));
            }
        }
    }
    for pass in 0..2 {
        for &(open, _) in groups.iter().rev() {
            let mut j = open;
            while j > b && is_space(s[j - 1]) {
                j -= 1;
            }
            let end = j;
            while j > b && id_char(s[j - 1]) {
                j -= 1;
            }
            let len = end - j;
            if len == 0 || !id_start(s[j]) || is_keyword(&s[j..end]) {
                continue;
            }
            // Pass 0 skips macro calls (G_GNUC_PRINTF (1, 2), G_DEFINE_TYPE (...))
            if pass == 0 && all_caps(&s[j..end]) {
                continue;
            }
            return Some((j, len, false));
        }
    }
    None
}

/// struct / union / enum / class / interface / record keyword at depth 0:
/// the index after the last one (0 when none), its kind, whether an enum,
/// and the index after the last '(' at depth 0
fn aggregate_keyword(angles: bool, lang: CodeLang, s: &[u8], b: usize, e: usize) -> (usize, SymbolKind, bool, usize) {
    let mut d = Depth::default();
    let (mut after, mut kind, mut is_enum, mut last_paren) = (0, SymbolKind::Type, false, 0);
    let mut i = b;
    while i < e {
        if s[i] == b'(' && d.depth == 0 && d.angle == 0 {
            last_paren = i + 1;
        }
        if !d.step(angles, s, i) || !id_start(s[i]) || (i > b && id_char(s[i - 1])) {
            i += 1;
            continue;
        }
        let len = ident_len(s, i, e);
        let w = &s[i..i + len];
        // "enum class Name" / "enum struct Name": still an enum
        let enum_tag = is_enum && after > 0 && skip_spaces(s, after, e) == i;
        if w == b"struct" || w == b"union" {
            if !enum_tag {
                kind = SymbolKind::Type;
                is_enum = false;
            }
            after = i + len;
        } else if w == b"enum" {
            kind = SymbolKind::Type;
            is_enum = true;
            after = i + len;
        } else if w == b"class" || w == b"interface" || w == b"record" {
            if !enum_tag {
                kind = if lang == CodeLang::C { SymbolKind::Type } else { SymbolKind::Class };
                is_enum = false;
            }
            after = i + len;
        }
        i += len;
    }
    (after, kind, is_enum, last_paren)
}

/// Name of an aggregate after its keyword: the last identifier before ':',
/// '<', '{', extends / implements ("class EXPORT Name final : Base")
fn aggregate_name(s: &[u8], from: usize, e: usize) -> Option<(usize, usize)> {
    let mut found = None;
    let mut i = from;
    while i < e {
        i = skip_spaces(s, i, e);
        if i >= e {
            break;
        }
        let c = s[i];
        if c == b':' && i + 1 < e && s[i + 1] == b':' {
            i += 2;
            continue;
        }
        if matches!(c, b':' | b'<' | b'{' | b';' | b'=' | b',') {
            break;
        }
        if c == b'(' || c == b'[' {
            // Attribute arguments: __attribute__((packed)), [[nodiscard]]
            let (open, close) = if c == b'(' { (b'(', b')') } else { (b'[', b']') };
            let mut depth = 0;
            while i < e {
                if s[i] == open {
                    depth += 1;
                } else if s[i] == close {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                i += 1;
            }
            i += 1;
            continue;
        }
        let len = ident_len(s, i, e);
        if len == 0 {
            i += 1;
            continue;
        }
        let w = &s[i..i + len];
        if w == b"extends" || w == b"implements" || w == b"where" || w == b"permits" {
            break;
        }
        let after = skip_spaces(s, i + len, e);
        if !is_keyword(w) && !(after < e && s[after] == b'(') {
            found = Some((i, len));
        }
        i += len;
    }
    found
}

/// Statement start: skip macros written before a keyword (G_BEGIN_DECLS
/// typedef ..., EXPORT_API extern ...)
fn statement_start(s: &[u8], mut b: usize, e: usize) -> usize {
    loop {
        let len = ident_len(s, b, e);
        if len == 0 || !all_caps(&s[b..b + len]) {
            return b;
        }
        let next = skip_spaces(s, b + len, e);
        let nlen = ident_len(s, next, e);
        if nlen == 0 || !is_keyword(&s[next..next + nlen]) {
            return b;
        }
        b = next;
    }
}

/// Index of a top-level word in [b, e)
fn find_word(angles: bool, s: &[u8], b: usize, e: usize, word: &[u8]) -> Option<usize> {
    let mut d = Depth::default();
    let mut i = b;
    while i < e {
        if !d.step(angles, s, i) || !id_start(s[i]) || (i > b && id_char(s[i - 1])) {
            i += 1;
            continue;
        }
        let len = ident_len(s, i, e);
        if &s[i..i + len] == word {
            return Some(i);
        }
        i += len;
    }
    None
}

/// C++ constructor initializer list: "Foo::Foo() : a(1), b(2)" ends at ':'
fn cut_initializers(s: &[u8], b: usize, e: usize) -> usize {
    let mut depth = 0;
    for i in b..e {
        if s[i] == b'(' {
            depth += 1;
        } else if s[i] == b')' && depth > 0 {
            depth -= 1;
            if depth == 0 {
                let j = skip_spaces(s, i + 1, e);
                if j < e && s[j] == b':' && (j + 1 >= e || s[j + 1] != b':') {
                    return i + 1;
                }
                return e;
            }
        }
    }
    e
}

impl CScan<'_> {
    /// Names of a declaration list "type a = 1, *b[2], ": each part's
    /// name. need_type: the first part must have a type before its name.
    fn emit_names(&self, b: usize, e: usize, kind: SymbolKind, decl: bool, need_type: bool) {
        let s = &self.acc[..];
        let bitfields = kind == SymbolKind::Field && (self.lang == CodeLang::C || self.lang == CodeLang::Cpp);
        let mut part = b;
        let mut d = Depth::default();
        for i in b..=e {
            let top = if i < e { d.step(self.angles, s, i) } else { true };
            if i < e && !(top && s[i] == b',') {
                continue;
            }
            // One part: [part, i)
            let mut pe = i;
            if let Some(eq) = top_assign(self.angles, s, part, pe) {
                pe = eq;
            }
            if bitfields {
                if let Some(j) = (part..pe)
                    .find(|&j| s[j] == b':' && (j + 1 >= pe || s[j + 1] != b':') && (j == part || s[j - 1] != b':'))
                {
                    pe = j;
                }
            }
            let ok = !need_type || part != b || count_tokens(self.angles, s, part, pe) >= 2;
            if ok {
                if let Some((at, n)) = last_name(self.angles, s, part, pe) {
                    self.emit(at, n, kind, decl);
                }
            }
            part = i + 1;
        }
    }

    /// One complete statement in acc, ended by '{' (brace) or ';'
    fn classify(&mut self, brace: bool) {
        let (push, push_typedef) = self.classify_statement(brace);
        if brace {
            self.push_block(push, push_typedef);
        }
        self.acc_clear();
    }

    /// The block a '{' opens after the statement
    fn classify_statement(&mut self, brace: bool) -> (BlkKind, bool) {
        let angles = self.angles;
        let after_close = std::mem::replace(&mut self.after_close, false);
        let s = &self.acc[..];
        let len = s.len();
        let mut b = skip_spaces(s, 0, len);
        let mut e = len;
        while e > b && is_space(s[e - 1]) {
            e -= 1;
        }
        let in_struct = self.ctx_kind() == BlkKind::Struct;
        let var_kind = if in_struct { SymbolKind::Field } else { SymbolKind::Variable };
        const BODY: (BlkKind, bool) = (BlkKind::Body, false);

        if after_close {
            // "} Name, *PName;" after a struct / enum body
            if b < e {
                self.emit_names(b, e, if self.after_close_typedef { SymbolKind::Type } else { var_kind }, false, false);
            }
            return BODY;
        }
        if b >= e {
            return BODY;
        }
        b = statement_start(s, b, e);

        let flen = ident_len(s, b, e);
        let first = &s[b..b + flen];
        const SKIPPED: [&[u8]; 12] = [
            b"return",
            b"goto",
            b"break",
            b"continue",
            b"import",
            b"package",
            b"static_assert",
            b"_Static_assert",
            b"friend",
            b"case",
            b"throw",
            b"delete",
        ];
        if SKIPPED.contains(&first) {
            return BODY;
        }
        if first == b"using" {
            // using Name = type; (using namespace std; declares nothing)
            if let Some(eq) = top_assign(angles, s, b, e) {
                if let Some((at, n)) = last_name(angles, s, b + flen, eq) {
                    self.emit(at, n, SymbolKind::Type, false);
                }
            }
            return BODY;
        }
        if first == b"namespace" {
            if let Some((at, n)) = aggregate_name(s, b + flen, e) {
                self.emit(at, n, SymbolKind::Module, false);
            }
            return (BlkKind::Scope, false);
        }
        if first == b"extern" && brace {
            let next = skip_spaces(s, b + flen, e);
            if next < e && s[next] == b'"' && !has_before_nul(s, next, b'(') {
                return (BlkKind::Scope, false);
            }
        }

        let tdef = find_word(angles, s, b, e, b"typedef");
        let is_typedef = tdef.is_some();
        if let Some(t) = tdef {
            b = t;
        }
        let is_extern = find_word(angles, s, b, e, b"extern").is_some();

        if top_assign(angles, s, b, e).is_some() && !is_typedef {
            // Initialized variable: int x = 1, y; Foo bar = { ... }
            self.emit_names(b, e, var_kind, is_extern, true);
            return BODY;
        }

        let (agg, agg_kind, is_enum, last_paren) = aggregate_keyword(angles, self.lang, s, b, e);
        if agg > 0 && last_paren < agg {
            let named = aggregate_name(s, agg, e);
            if brace {
                if let Some((at, n)) = named {
                    self.emit(at, n, agg_kind, false);
                }
                return (if is_enum { BlkKind::Enum } else { BlkKind::Struct }, is_typedef);
            }
            if !is_typedef {
                let after = skip_spaces(s, agg, e);
                let len = ident_len(s, after, e);
                if len > 0 && skip_spaces(s, after + len, e) == e {
                    // Forward declaration: struct foo;
                    self.emit(after, len, agg_kind, true);
                } else {
                    self.emit_names(agg, e, var_kind, is_extern, false);
                }
                return BODY;
            }
        }

        if is_typedef && !brace {
            match function_name(s, b, e).filter(|_| has_before_nul(s, b, b'(')) {
                Some((at, n, _)) => self.emit(at, n, SymbolKind::Type, false),
                None => self.emit_names(b + b"typedef".len(), e, SymbolKind::Type, false, true),
            }
            return BODY;
        }

        if s[b..e].contains(&b'(') {
            let fe = if self.lang == CodeLang::Cpp { cut_initializers(s, b, e) } else { e };
            if let Some((at, n, pointer)) = function_name(s, b, fe) {
                if pointer {
                    self.emit(at, n, var_kind, is_extern);
                } else {
                    let method = in_struct || (at >= 2 && s[at - 1] == b':' && s[at - 2] == b':');
                    self.emit(at, n, if method { SymbolKind::Method } else { SymbolKind::Function }, !brace);
                }
                return BODY;
            }
        }

        if brace {
            // C# property: public int Count { get; set; }
            if in_struct && count_tokens(angles, s, b, e) >= 2 {
                if let Some((at, n)) = last_name(angles, s, b, e) {
                    self.emit(at, n, SymbolKind::Field, false);
                }
            }
            return BODY;
        }
        self.emit_names(b, e, var_kind, is_extern, true);
        BODY
    }

    /// One enum constant (the text before ',' or '}')
    fn enum_item(&mut self) {
        let s = &self.acc[..];
        let e = s.len();
        let mut i = skip_spaces(s, 0, e);
        // Annotations (@Deprecated) and attributes ([[deprecated]])
        while i < e && (s[i] == b'@' || s[i] == b'[') {
            if s[i] == b'[' {
                while i < e && s[i] != b']' {
                    i += 1;
                }
                while i < e && s[i] == b']' {
                    i += 1;
                }
            } else {
                i += 1;
                i += ident_len(s, i, e);
                let mut j = skip_spaces(s, i, e);
                if j < e && s[j] == b'(' {
                    let mut depth = 0;
                    while j < e {
                        if s[j] == b'(' {
                            depth += 1;
                        } else if s[j] == b')' {
                            depth -= 1;
                            if depth == 0 {
                                break;
                            }
                        }
                        j += 1;
                    }
                    i = j + 1;
                }
            }
            i = skip_spaces(s, i, e);
        }
        let len = ident_len(s, i, e);
        if len > 0 && !is_keyword(&s[i..i + len]) {
            self.emit(i, len, SymbolKind::Constant, false);
        }
        self.acc_clear();
    }

    fn close_block(&mut self) {
        if self.blocks.len() <= 1 {
            self.acc_clear();
            return;
        }
        let top = self.blocks[self.blocks.len() - 1];
        if top.kind == BlkKind::Enum {
            self.enum_item();
        }
        self.blocks.pop();
        // Java and C# bodies are never followed by declarator names
        let names_follow = self.lang == CodeLang::C || self.lang == CodeLang::Cpp;
        self.after_close = names_follow && (top.kind == BlkKind::Struct || top.kind == BlkKind::Enum);
        self.after_close_typedef = top.is_typedef;
        self.acc_clear();
    }

    // ---- Lexing ----

    /// Index of the last character of the string or character literal
    /// opened at i (the quote); an unterminated literal ends before the
    /// newline
    fn skip_literal(&self, i: usize) -> usize {
        let t = self.text;
        let len = t.len();
        let q = t[i];
        if q == b'"' && self.lang == CodeLang::Cpp && i > 0 && t[i - 1] == b'R' {
            // Raw string R"delim( ... )delim"
            let mut open = i + 1;
            while open < len && t[open] != b'(' && t[open] != b'\n' && open - i <= 17 {
                open += 1;
            }
            if open < len && t[open] == b'(' {
                let dlen = open - i - 1;
                let mut j = open + 1;
                while j + dlen + 1 < len {
                    if t[j] == b')' && t[j + 1..j + 1 + dlen] == t[i + 1..i + 1 + dlen] && t[j + dlen + 1] == b'"' {
                        return j + dlen + 1;
                    }
                    j += 1;
                }
                return len - 1;
            }
        }
        if q == b'"' && self.lang == CodeLang::Csharp && i > 0 && t[i - 1] == b'@' {
            // Verbatim string: no escapes, "" is a quote
            let mut j = i + 1;
            while j < len {
                if t[j] == b'"' {
                    if j + 1 < len && t[j + 1] == b'"' {
                        j += 1;
                    } else {
                        return j;
                    }
                }
                j += 1;
            }
            return len - 1;
        }
        if q == b'"'
            && i + 2 < len
            && t[i + 1] == b'"'
            && t[i + 2] == b'"'
            && (self.lang == CodeLang::Java || self.lang == CodeLang::Csharp)
        {
            // Text block """ ... """
            let mut j = i + 3;
            while j + 2 < len {
                if t[j] == b'\\' {
                    j += 2;
                    continue;
                }
                if t[j] == b'"' && t[j + 1] == b'"' && t[j + 2] == b'"' {
                    return j + 2;
                }
                j += 1;
            }
            return len - 1;
        }
        let mut j = i + 1;
        while j < len {
            if t[j] == b'\\' {
                j += 2;
                continue;
            }
            if t[j] == q {
                return j;
            }
            if t[j] == b'\n' {
                return j - 1;
            }
            j += 1;
        }
        len - 1
    }

    /// A preprocessor line starting at i ('#'): the index of its newline
    /// (or len). Defines macros; skips the #else branches.
    fn directive(&self, i: usize, pp: &mut PpState) -> usize {
        let t = self.text;
        let len = t.len();
        let mut j = i + 1;
        while j < len && (t[j] == b' ' || t[j] == b'\t') {
            j += 1;
        }
        let w = j;
        while j < len && t[j].is_ascii_alphabetic() {
            j += 1;
        }
        let word = &t[w..j];
        if word == b"if" || word == b"ifdef" || word == b"ifndef" {
            if pp.skipping {
                pp.nest += 1;
            }
        } else if word == b"else" || word == b"elif" || word == b"elifdef" || word == b"elifndef" {
            if !pp.skipping {
                pp.skipping = true;
                pp.nest = 0;
            }
        } else if word == b"endif" {
            if pp.skipping {
                if pp.nest == 0 {
                    pp.skipping = false;
                } else {
                    pp.nest -= 1;
                }
            }
        } else if word == b"define"
            && !pp.skipping
            && (self.lang == CodeLang::C || self.lang == CodeLang::Cpp || self.lang == CodeLang::Csharp)
        {
            while j < len && (t[j] == b' ' || t[j] == b'\t') {
                j += 1;
            }
            let n = t[j..].iter().take_while(|&&c| id_char(c)).count();
            if n > 0 && id_start(t[j]) {
                self.emit_at(j, n, SymbolKind::Macro, false);
            }
        }
        // To the end of the line, with \ continuations and comments
        while j < len {
            if t[j] == b'\\' && j + 1 < len && (t[j + 1] == b'\n' || t[j + 1] == b'\r') {
                j += 1;
                if t[j] == b'\r' && j + 1 < len && t[j + 1] == b'\n' {
                    j += 1;
                }
                j += 1;
                continue;
            }
            if t[j] == b'/' && j + 1 < len && t[j + 1] == b'*' {
                j = comment_end(t, j + 2, len - j - 2).map_or(len, |end| end + 1);
                j += 1;
                continue;
            }
            if t[j] == b'/' && j + 1 < len && t[j + 1] == b'/' {
                while j < len && t[j] != b'\n' {
                    j += 1;
                }
                return j;
            }
            if t[j] == b'\n' {
                return j;
            }
            j += 1;
        }
        len
    }
}

struct PpState {
    skipping: bool, // inside an #else / #elif branch
    nest: i32,      // #if nesting inside the skipped branch
}

/// Access specifiers that end with ':' in a class body
const ACCESS_LABELS: [&[u8]; 13] = [
    b"public",
    b"protected",
    b"private",
    b"internal",
    b"signals",
    b"Q_SIGNALS",
    b"Q_SLOTS",
    b"public slots",
    b"protected slots",
    b"private slots",
    b"public Q_SLOTS",
    b"protected Q_SLOTS",
    b"private Q_SLOTS",
];

impl CScan<'_> {
    fn scan(&mut self) {
        let text = self.text;
        let len = text.len();
        let lang = self.lang;
        let mut pp = PpState { skipping: false, nest: 0 };
        let mut line_blank = true;
        let mut i = 0;
        while i < len {
            let c = text[i];
            let ctx = self.ctx_kind();
            let collect = !pp.skipping && ctx != BlkKind::Body;
            if c == b'\n' {
                line_blank = true;
                if collect {
                    self.acc_add(b' ', i);
                }
            } else if c == b' ' || c == b'\t' || c == b'\r' || c == b'\x0c' || c == b'\x0b' {
                if collect {
                    self.acc_add(b' ', i);
                }
            } else if c == b'/' && i + 1 < len && text[i + 1] == b'/' {
                while i + 1 < len && text[i + 1] != b'\n' {
                    i += 1;
                }
            } else if c == b'/' && i + 1 < len && text[i + 1] == b'*' {
                i = comment_end(text, i + 2, len - i - 2).map_or(len, |end| end + 1);
                if collect {
                    self.acc_add(b' ', if i < len { i } else { len - 1 });
                }
            } else if line_blank && c == b'#' {
                i = self.directive(i, &mut pp) - 1;
            } else {
                line_blank = false;
                let separator = c == b'\''
                    && lang == CodeLang::Cpp
                    && i > 0
                    && text[i - 1].is_ascii_hexdigit()
                    && i + 1 < len
                    && text[i + 1].is_ascii_hexdigit();
                if separator {
                    // digit separator: 1'000'000
                } else if c == b'"' || c == b'\'' {
                    let start = i;
                    i = self.skip_literal(i);
                    if collect {
                        self.acc_add(b'"', start);
                    }
                } else if pp.skipping {
                } else if ctx == BlkKind::Body {
                    if c == b'{' {
                        self.push_block(BlkKind::Body, false);
                    } else if c == b'}' {
                        self.close_block();
                    }
                } else {
                    self.statement_char(ctx, c, i);
                }
            }
            i += 1;
        }
    }

    /// A character of a statement outside function bodies
    fn statement_char(&mut self, ctx: BlkKind, c: u8, i: usize) {
        let text = self.text;
        match c {
            b'(' => {
                self.paren += 1;
                self.acc_add(c, i);
            }
            b')' => {
                if self.paren > 0 {
                    self.paren -= 1;
                }
                self.acc_add(c, i);
            }
            b'{' => {
                if self.paren > 0 {
                    self.acc_add(c, i);
                } else if ctx == BlkKind::Enum {
                    // Java enum constant with a body: RED { ... }
                    self.enum_item();
                    self.push_block(BlkKind::Body, false);
                } else {
                    self.classify(true);
                }
            }
            b'}' => {
                if self.paren > 0 {
                    self.acc_add(c, i);
                } else {
                    self.close_block();
                }
            }
            b';' => {
                if self.paren > 0 {
                    self.acc_add(c, i);
                } else if ctx == BlkKind::Enum {
                    // Java: the constants end, members follow
                    self.enum_item();
                    let last = self.blocks.len() - 1;
                    self.blocks[last].kind = BlkKind::Struct;
                } else {
                    self.classify(false);
                }
            }
            b',' => {
                if ctx == BlkKind::Enum && self.paren == 0 {
                    self.enum_item();
                } else {
                    self.acc_add(c, i);
                }
            }
            b':' => {
                if ctx == BlkKind::Struct
                    && self.paren == 0
                    && (i + 1 >= text.len() || text[i + 1] != b':')
                    && (i == 0 || text[i - 1] != b':')
                {
                    // Access specifiers: public: protected: private: (Qt: public slots:)
                    let label = &self.acc[..self.acc.iter().position(|&b| b == 0).unwrap_or(self.acc.len())];
                    if ACCESS_LABELS.contains(&label.trim_ascii()) {
                        self.acc_clear();
                        return;
                    }
                }
                self.acc_add(c, i);
            }
            _ => self.acc_add(c, i),
        }
    }
}

/// Append the symbols of text to out: all of them, or only those named
/// only_name
pub fn code_scan_c(text: &[u8], lang: CodeLang, only_name: Option<&[u8]>, out: &mut Vec<CodeSymbol>) {
    if only_name.is_some_and(|only| !code_text_has_word(text, only, lang)) {
        return;
    }
    let mut lines = vec![0];
    lines.extend(text.iter().enumerate().filter(|(_, &c)| c == b'\n').map(|(k, _)| k + 1));
    let mut sc = CScan {
        text,
        lang,
        only: only_name,
        out: RefCell::new(out),
        lines,
        blocks: vec![Blk { kind: BlkKind::Top, is_typedef: false }],
        acc: Vec::new(),
        apos: Vec::new(),
        paren: 0,
        after_close: false,
        after_close_typedef: false,
        angles: lang == CodeLang::Cpp || lang == CodeLang::Java || lang == CodeLang::Csharp,
    };
    sc.scan();
}
