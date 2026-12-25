//! Languages, identifiers and symbols for code navigation
//! (code/code_symbol.rs): languages and their families, the identifier
//! under the cursor, and CodeSymbol, one definition or declaration found
//! by a scanner.

#![forbid(unsafe_code)]

use crate::gettext::ctr_static_cstr;
use crate::glib;
use std::ffi::{c_int, c_uint, CStr, CString};

/// CodeLang
pub const CODE_LANG_NONE: c_int = 0;
pub const CODE_LANG_C: c_int = 1;

/// CODE_LANG_LATEX
pub const CODE_LANG_LAST: c_int = 27;

// CodeLang
pub const LANG_NONE: c_int = 0;
pub const LANG_C: c_int = 1;
pub const LANG_CPP: c_int = 2;
pub const LANG_JAVA: c_int = 3;
pub const LANG_CSHARP: c_int = 4;
pub const LANG_PYTHON: c_int = 5;
pub const LANG_SHELL: c_int = 6;
pub const LANG_JS: c_int = 7;
pub const LANG_GO: c_int = 8;
pub const LANG_RUST: c_int = 9;
pub const LANG_LUA: c_int = 10;
pub const LANG_RUBY: c_int = 11;
pub const LANG_MAKE: c_int = 12;
pub const LANG_OBJC: c_int = 13;
pub const LANG_PHP: c_int = 14;
pub const LANG_PERL: c_int = 15;
pub const LANG_KOTLIN: c_int = 16;
pub const LANG_SWIFT: c_int = 17;
pub const LANG_SCALA: c_int = 18;
pub const LANG_DART: c_int = 19;
pub const LANG_HASKELL: c_int = 20;
pub const LANG_ELIXIR: c_int = 21;
pub const LANG_ERLANG: c_int = 22;
pub const LANG_JULIA: c_int = 23;
pub const LANG_R: c_int = 24;
pub const LANG_TCL: c_int = 25;
pub const LANG_LATEX: c_int = 26;

/// A definition or declaration found by a scanner
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CodeSymbol {
    pub name: CString,
    pub kind: c_int,
    pub declaration: bool, // prototype, extern variable, forward declaration
    pub line: c_int,       // 0-based
    pub column: c_int,     // byte index of the name in its line
    pub text: CString,     // the source line, trimmed, valid UTF-8
    pub signature: Option<CString>,
}

impl CodeSymbol {
    /// A symbol: name (up to a NUL), its line_text (up to a NUL; made
    /// valid UTF-8, tabs and CR as spaces, trimmed)
    pub fn new(
        name: &[u8],
        kind: c_int,
        declaration: bool,
        line: c_int,
        column: c_int,
        line_text: &[u8],
    ) -> CodeSymbol {
        let mut raw = glib::make_valid(glib::until_nul(line_text));
        // Tabs and trailing CR would show as odd characters in a one-line message
        for b in raw.iter_mut() {
            if *b == b'\t' || *b == b'\r' {
                *b = b' ';
            }
        }
        CodeSymbol {
            name: glib::cstring(glib::until_nul(name)),
            kind,
            declaration,
            line,
            column,
            text: glib::cstring(strip(&raw)),
            signature: None,
        }
    }
}

const EXTENSIONS: &[(&[u8], c_int)] = &[
    (b"c", LANG_C),
    (b"h", LANG_C),
    (b"cc", LANG_CPP),
    (b"cpp", LANG_CPP),
    (b"cxx", LANG_CPP),
    (b"c++", LANG_CPP),
    (b"hh", LANG_CPP),
    (b"hpp", LANG_CPP),
    (b"hxx", LANG_CPP),
    (b"h++", LANG_CPP),
    (b"ipp", LANG_CPP),
    (b"tpp", LANG_CPP),
    (b"inl", LANG_CPP),
    (b"ino", LANG_CPP),
    (b"java", LANG_JAVA),
    (b"cs", LANG_CSHARP),
    (b"py", LANG_PYTHON),
    (b"pyw", LANG_PYTHON),
    (b"pyi", LANG_PYTHON),
    (b"sh", LANG_SHELL),
    (b"bash", LANG_SHELL),
    (b"zsh", LANG_SHELL),
    (b"ksh", LANG_SHELL),
    (b"dash", LANG_SHELL),
    (b"js", LANG_JS),
    (b"mjs", LANG_JS),
    (b"cjs", LANG_JS),
    (b"jsx", LANG_JS),
    (b"ts", LANG_JS),
    (b"tsx", LANG_JS),
    (b"mts", LANG_JS),
    (b"cts", LANG_JS),
    (b"go", LANG_GO),
    (b"rs", LANG_RUST),
    (b"lua", LANG_LUA),
    (b"rb", LANG_RUBY),
    (b"rake", LANG_RUBY),
    (b"gemspec", LANG_RUBY),
    (b"mk", LANG_MAKE),
    (b"mak", LANG_MAKE),
    (b"m", LANG_OBJC),
    (b"mm", LANG_OBJC),
    (b"php", LANG_PHP),
    (b"phtml", LANG_PHP),
    (b"pl", LANG_PERL),
    (b"pm", LANG_PERL),
    (b"kt", LANG_KOTLIN),
    (b"kts", LANG_KOTLIN),
    (b"swift", LANG_SWIFT),
    (b"scala", LANG_SCALA),
    (b"sc", LANG_SCALA),
    (b"dart", LANG_DART),
    (b"hs", LANG_HASKELL),
    (b"ex", LANG_ELIXIR),
    (b"exs", LANG_ELIXIR),
    (b"erl", LANG_ERLANG),
    (b"hrl", LANG_ERLANG),
    (b"jl", LANG_JULIA),
    (b"r", LANG_R),
    (b"tcl", LANG_TCL),
    (b"tex", LANG_LATEX),
    (b"ltx", LANG_LATEX),
    (b"latex", LANG_LATEX),
    (b"sty", LANG_LATEX),
    (b"cls", LANG_LATEX),
    (b"bib", LANG_LATEX),
];

const NAMES: &[(&[u8], c_int)] = &[
    (b"Makefile", LANG_MAKE),
    (b"makefile", LANG_MAKE),
    (b"GNUmakefile", LANG_MAKE),
    (b"Rakefile", LANG_RUBY),
    (b"Gemfile", LANG_RUBY),
    (b".bashrc", LANG_SHELL),
    (b".bash_profile", LANG_SHELL),
    (b".profile", LANG_SHELL),
    (b".zshrc", LANG_SHELL),
    (b".kshrc", LANG_SHELL),
];

/// g_strstrip(): without the ASCII spaces of GLib around (not \v,
/// as g_ascii_isspace())
fn strip(b: &[u8]) -> &[u8] {
    b.trim_ascii()
}

fn lang_from_name(name: &[u8]) -> c_int {
    let base = name.rsplit(|&b| b == b'/').next().unwrap_or(name);
    if let Some(&(_, lang)) = NAMES.iter().find(|(n, _)| *n == base) {
        return lang;
    }
    let Some(dot) = base.iter().rposition(|&b| b == b'.') else { return LANG_NONE };
    if dot == 0 {
        return LANG_NONE;
    }
    let ext = base[dot + 1..].to_ascii_lowercase();
    let mut lang = EXTENSIONS.iter().find(|(e, _)| *e == ext.as_slice()).map_or(LANG_NONE, |&(_, l)| l);
    // .C and .H (upper case) are C++ by convention
    if lang == LANG_C && matches!(base.get(dot + 1), Some(b'C' | b'H')) {
        lang = LANG_CPP;
    }
    lang
}

/// Language of a file name or path; CODE_LANG_NONE when unknown
pub fn code_lang_from_name(name: &[u8]) -> c_int {
    lang_from_name(name)
}

/// Language of the interpreter of a #! line
fn lang_of_interpreter(first: &[u8]) -> c_int {
    let first = strip(first);
    let interp = first
        .split(|&b| b == b' ' || b == b'\t')
        .filter(|w| !w.is_empty() && w[0] != b'-')
        .map(|w| w.rsplit(|&b| b == b'/').next().unwrap_or(w))
        .find(|b| *b != b"env");
    let Some(interp) = interp else { return LANG_NONE };
    match interp {
        b"sh" | b"bash" | b"zsh" | b"ksh" | b"dash" => LANG_SHELL,
        _ if interp.starts_with(b"python") => LANG_PYTHON,
        b"node" | b"deno" | b"bun" => LANG_JS,
        _ if interp.starts_with(b"lua") => LANG_LUA,
        b"ruby" => LANG_RUBY,
        b"make" => LANG_MAKE,
        b"perl" => LANG_PERL,
        b"php" => LANG_PHP,
        b"tclsh" | b"wish" => LANG_TCL,
        _ => LANG_NONE,
    }
}

/// Same, then the #! line of text (None: none) when the name says nothing
pub fn code_lang_detect(name: &[u8], text: Option<&[u8]>) -> c_int {
    let lang = code_lang_from_name(name);
    let Some(text) = text.filter(|_| lang == LANG_NONE) else { return lang };
    if text.len() < 3 || text[0] != b'#' || text[1] != b'!' {
        return LANG_NONE;
    }
    let line = &text[2..];
    let line = &line[..line.iter().position(|&b| b == b'\n').unwrap_or(line.len())];
    // as g_strndup(): up to a NUL
    let line = &line[..line.iter().position(|&b| b == 0).unwrap_or(line.len())];
    lang_of_interpreter(line)
}

/// Languages whose files see each other's symbols: C, C++ and
/// Objective-C share CODE_LANG_C
pub fn code_lang_family(lang: c_int) -> c_int {
    if lang == LANG_CPP || lang == LANG_OBJC {
        LANG_C
    } else {
        lang
    }
}

/// Short name for messages ("C", "Python"...)
pub fn code_lang_name(lang: c_int) -> &'static CStr {
    let name: &'static CStr = match lang {
        LANG_C => c"C",
        LANG_CPP => c"C++",
        LANG_JAVA => c"Java",
        LANG_CSHARP => c"C#",
        LANG_PYTHON => c"Python",
        LANG_SHELL => c"Shell",
        LANG_JS => c"JavaScript",
        LANG_GO => c"Go",
        LANG_RUST => c"Rust",
        LANG_LUA => c"Lua",
        LANG_RUBY => c"Ruby",
        LANG_MAKE => c"Makefile",
        LANG_OBJC => c"Objective-C",
        LANG_PHP => c"PHP",
        LANG_PERL => c"Perl",
        LANG_KOTLIN => c"Kotlin",
        LANG_SWIFT => c"Swift",
        LANG_SCALA => c"Scala",
        LANG_DART => c"Dart",
        LANG_HASKELL => c"Haskell",
        LANG_ELIXIR => c"Elixir",
        LANG_ERLANG => c"Erlang",
        LANG_JULIA => c"Julia",
        LANG_R => c"R",
        LANG_TCL => c"Tcl",
        LANG_LATEX => c"LaTeX",
        _ => c"text",
    };
    name
}

/// "function", "macro", "field"...
pub fn code_symbol_kind_name(kind: c_int) -> &'static CStr {
    match kind {
        0 => ctr_static_cstr("symbol kind", "function"),
        1 => ctr_static_cstr("symbol kind", "method"),
        2 => ctr_static_cstr("symbol kind", "macro"),
        3 => ctr_static_cstr("symbol kind", "type"),
        4 => ctr_static_cstr("symbol kind", "class"),
        5 => ctr_static_cstr("symbol kind", "variable"),
        6 => ctr_static_cstr("symbol kind", "constant"),
        7 => ctr_static_cstr("symbol kind", "field"),
        8 => ctr_static_cstr("symbol kind", "module"),
        9 => ctr_static_cstr("symbol kind", "target"),
        10 => ctr_static_cstr("symbol kind", "label"),
        11 => ctr_static_cstr("symbol kind", "bibliography entry"),
        _ => ctr_static_cstr("symbol kind", "symbol"),
    }
}

/// kind is in the set kinds (a mask of CODE_SYM_KIND_BIT(); 0: every kind)
pub fn code_symbol_kind_in(kind: c_int, kinds: c_uint) -> bool {
    // as the C shift on x86: the count taken modulo 32
    kinds == 0 || kinds & 1u32.wrapping_shl(kind as u32) != 0
}

/// true when c can be part of an identifier in lang
pub fn code_is_word_char(lang: c_int, c: u32) -> bool {
    if c == u32::from(b'_') || glib::unichar_isalnum(c) {
        true
    } else if c == u32::from(b'$') {
        lang == LANG_JS
    } else if c == u32::from(b'-') {
        lang == LANG_MAKE || lang == LANG_LATEX
    } else if c == u32::from(b':') {
        lang == LANG_LATEX // \label{sec:intro}
    } else {
        false
    }
}

fn word_char(lang: c_int, c: u32) -> bool {
    code_is_word_char(lang, c)
}

fn ascii_word_byte(lang: c_int, b: u8) -> bool {
    b < 0x80 && word_char(lang, u32::from(b))
}

/// The character at i of line (lim its end), as g_utf8_get_char_validated()
fn char_at(line: &[u8], i: usize, lim: usize) -> u32 {
    glib::utf8_get_char_validated(&line[i..lim])
}

/// g_utf8_find_prev_char(): the start of the character before p
fn prev_char(line: &[u8], p: usize) -> Option<usize> {
    (0..p).rev().find(|&q| line[q] & 0xc0 != 0x80)
}

/// The length of the character starting with byte b (g_utf8_skip)
fn utf8_skip(b: u8) -> usize {
    match b {
        0xc0..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0..=0xf7 => 4,
        0xf8..=0xfb => 5,
        0xfc..=0xfd => 6,
        _ => 1,
    }
}

/// The identifier at index of line (or just before it): its byte range
fn word_at(line: &[u8], index: usize, lang: c_int) -> Option<(usize, usize)> {
    let lim = line.len();
    let mut at = index;
    // On a word character, or right after one
    let on = at < lim && word_char(lang, char_at(line, at, lim));
    if !on {
        if at == 0 {
            return None;
        }
        let prev = prev_char(line, at)?;
        if !word_char(lang, char_at(line, prev, at)) {
            return None;
        }
        at = prev;
    }
    let mut s = at;
    while s > 0 {
        let Some(prev) = prev_char(line, s) else { break };
        if !word_char(lang, char_at(line, prev, s)) {
            break;
        }
        s = prev;
    }
    let mut e = at;
    while e < lim {
        let c = char_at(line, e, lim);
        if c == u32::MAX || c == u32::MAX - 1 || !word_char(lang, c) {
            break;
        }
        e += utf8_skip(line[e]);
    }
    // Ruby predicates and bang methods: empty? save!
    if (lang == LANG_RUBY || lang == LANG_ELIXIR)
        && e < lim
        && (line[e] == b'?' || line[e] == b'!')
        && (e + 1 >= lim || line[e + 1] != b'=')
    {
        e += 1;
    }
    // Makefile words do not start or end with '-'
    if lang == LANG_MAKE {
        while s < e && line[s] == b'-' {
            s += 1;
        }
        while e > s && line[e - 1] == b'-' {
            e -= 1;
        }
    }
    if s >= e || line[s].is_ascii_digit() {
        return None;
    }
    Some((s, e))
}

/// The identifier at byte index in line (or ending just before it): its
/// byte range
pub fn code_word_at(line: &[u8], index: c_int, lang: c_int) -> Option<(c_int, c_int)> {
    if index < 0 || index as usize > line.len() {
        return None;
    }
    let (s, e) = word_at(line, index as usize, lang)?;
    Some((s as c_int, e as c_int))
}

/// Whether text contains word as a whole identifier
pub fn code_text_has_word(text: &[u8], word: &[u8], lang: c_int) -> bool {
    let len = text.len();
    if word.is_empty() || word.len() > len {
        return false;
    }
    let w = word.len();
    (0..=len - w).any(|i| {
        text[i..i + w] == *word
            && (i == 0 || !ascii_word_byte(lang, text[i - 1]))
            && (i + w == len || !ascii_word_byte(lang, text[i + w]))
    })
}
