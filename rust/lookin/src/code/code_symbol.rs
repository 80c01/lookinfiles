//! Languages, identifiers and symbols for code navigation
//! (code/code_symbol.rs): languages and their families, the identifier
//! under the cursor, and CodeSymbol, one definition or declaration found
//! by a scanner.

#![forbid(unsafe_code)]

use crate::gettext::ctr_static;
use crate::glib;

/// The language of a source file
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CodeLang {
    #[default]
    None,
    C,
    Cpp,
    Java,
    Csharp,
    Python,
    Shell,
    Js,
    Go,
    Rust,
    Lua,
    Ruby,
    Make,
    Objc,
    Php,
    Perl,
    Kotlin,
    Swift,
    Scala,
    Dart,
    Haskell,
    Elixir,
    Erlang,
    Julia,
    R,
    Tcl,
    Latex,
}

impl CodeLang {
    pub const ALL: [CodeLang; 27] = [
        CodeLang::None,
        CodeLang::C,
        CodeLang::Cpp,
        CodeLang::Java,
        CodeLang::Csharp,
        CodeLang::Python,
        CodeLang::Shell,
        CodeLang::Js,
        CodeLang::Go,
        CodeLang::Rust,
        CodeLang::Lua,
        CodeLang::Ruby,
        CodeLang::Make,
        CodeLang::Objc,
        CodeLang::Php,
        CodeLang::Perl,
        CodeLang::Kotlin,
        CodeLang::Swift,
        CodeLang::Scala,
        CodeLang::Dart,
        CodeLang::Haskell,
        CodeLang::Elixir,
        CodeLang::Erlang,
        CodeLang::Julia,
        CodeLang::R,
        CodeLang::Tcl,
        CodeLang::Latex,
    ];
}

/// What a symbol of the code is
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SymbolKind {
    #[default]
    Function,
    Method,
    Macro,
    Type,
    Class,
    Variable,
    Constant,
    Field,
    Module,
    Target,
    Label,
    Reference,
}

impl SymbolKind {
    pub const ALL: [SymbolKind; 12] = [
        SymbolKind::Function,
        SymbolKind::Method,
        SymbolKind::Macro,
        SymbolKind::Type,
        SymbolKind::Class,
        SymbolKind::Variable,
        SymbolKind::Constant,
        SymbolKind::Field,
        SymbolKind::Module,
        SymbolKind::Target,
        SymbolKind::Label,
        SymbolKind::Reference,
    ];
    pub const COUNT: usize = Self::ALL.len();

    /// The kind stored as i, None when there is none
    pub fn from_index(i: i32) -> Option<SymbolKind> {
        usize::try_from(i).ok().and_then(|i| Self::ALL.get(i)).copied()
    }
}

/// A definition or declaration found by a scanner
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CodeSymbol {
    pub name: String,
    pub kind: SymbolKind,
    pub declaration: bool, // prototype, extern variable, forward declaration
    pub line: i32,         // 0-based
    pub column: i32,       // byte index of the name in its line
    pub text: String,      // the source line, trimmed, valid UTF-8
    pub signature: Option<String>,
}

impl CodeSymbol {
    /// A symbol: name (up to a NUL), its line_text (up to a NUL; made
    /// valid UTF-8, tabs and CR as spaces, trimmed)
    pub fn new(
        name: &[u8],
        kind: SymbolKind,
        declaration: bool,
        line: i32,
        column: i32,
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
            name: glib::lossy(glib::until_nul(name)),
            kind,
            declaration,
            line,
            column,
            text: glib::lossy(strip(&raw)),
            signature: None,
        }
    }
}

const EXTENSIONS: &[(&[u8], CodeLang)] = &[
    (b"c", CodeLang::C),
    (b"h", CodeLang::C),
    (b"cc", CodeLang::Cpp),
    (b"cpp", CodeLang::Cpp),
    (b"cxx", CodeLang::Cpp),
    (b"c++", CodeLang::Cpp),
    (b"hh", CodeLang::Cpp),
    (b"hpp", CodeLang::Cpp),
    (b"hxx", CodeLang::Cpp),
    (b"h++", CodeLang::Cpp),
    (b"ipp", CodeLang::Cpp),
    (b"tpp", CodeLang::Cpp),
    (b"inl", CodeLang::Cpp),
    (b"ino", CodeLang::Cpp),
    (b"java", CodeLang::Java),
    (b"cs", CodeLang::Csharp),
    (b"py", CodeLang::Python),
    (b"pyw", CodeLang::Python),
    (b"pyi", CodeLang::Python),
    (b"sh", CodeLang::Shell),
    (b"bash", CodeLang::Shell),
    (b"zsh", CodeLang::Shell),
    (b"ksh", CodeLang::Shell),
    (b"dash", CodeLang::Shell),
    (b"js", CodeLang::Js),
    (b"mjs", CodeLang::Js),
    (b"cjs", CodeLang::Js),
    (b"jsx", CodeLang::Js),
    (b"ts", CodeLang::Js),
    (b"tsx", CodeLang::Js),
    (b"mts", CodeLang::Js),
    (b"cts", CodeLang::Js),
    (b"go", CodeLang::Go),
    (b"rs", CodeLang::Rust),
    (b"lua", CodeLang::Lua),
    (b"rb", CodeLang::Ruby),
    (b"rake", CodeLang::Ruby),
    (b"gemspec", CodeLang::Ruby),
    (b"mk", CodeLang::Make),
    (b"mak", CodeLang::Make),
    (b"m", CodeLang::Objc),
    (b"mm", CodeLang::Objc),
    (b"php", CodeLang::Php),
    (b"phtml", CodeLang::Php),
    (b"pl", CodeLang::Perl),
    (b"pm", CodeLang::Perl),
    (b"kt", CodeLang::Kotlin),
    (b"kts", CodeLang::Kotlin),
    (b"swift", CodeLang::Swift),
    (b"scala", CodeLang::Scala),
    (b"sc", CodeLang::Scala),
    (b"dart", CodeLang::Dart),
    (b"hs", CodeLang::Haskell),
    (b"ex", CodeLang::Elixir),
    (b"exs", CodeLang::Elixir),
    (b"erl", CodeLang::Erlang),
    (b"hrl", CodeLang::Erlang),
    (b"jl", CodeLang::Julia),
    (b"r", CodeLang::R),
    (b"tcl", CodeLang::Tcl),
    (b"tex", CodeLang::Latex),
    (b"ltx", CodeLang::Latex),
    (b"latex", CodeLang::Latex),
    (b"sty", CodeLang::Latex),
    (b"cls", CodeLang::Latex),
    (b"bib", CodeLang::Latex),
];

const NAMES: &[(&[u8], CodeLang)] = &[
    (b"Makefile", CodeLang::Make),
    (b"makefile", CodeLang::Make),
    (b"GNUmakefile", CodeLang::Make),
    (b"Rakefile", CodeLang::Ruby),
    (b"Gemfile", CodeLang::Ruby),
    (b".bashrc", CodeLang::Shell),
    (b".bash_profile", CodeLang::Shell),
    (b".profile", CodeLang::Shell),
    (b".zshrc", CodeLang::Shell),
    (b".kshrc", CodeLang::Shell),
];

/// g_strstrip(): without the ASCII spaces of GLib around (not \v,
/// as g_ascii_isspace())
fn strip(b: &[u8]) -> &[u8] {
    b.trim_ascii()
}

fn lang_from_name(name: &[u8]) -> CodeLang {
    let base = name.rsplit(|&b| b == b'/').next().unwrap_or(name);
    if let Some(&(_, lang)) = NAMES.iter().find(|(n, _)| *n == base) {
        return lang;
    }
    let Some(dot) = base.iter().rposition(|&b| b == b'.') else { return CodeLang::None };
    if dot == 0 {
        return CodeLang::None;
    }
    let ext = base[dot + 1..].to_ascii_lowercase();
    let mut lang = EXTENSIONS.iter().find(|(e, _)| *e == ext.as_slice()).map_or(CodeLang::None, |&(_, l)| l);
    // .C and .H (upper case) are C++ by convention
    if lang == CodeLang::C && matches!(base.get(dot + 1), Some(b'C' | b'H')) {
        lang = CodeLang::Cpp;
    }
    lang
}

/// Language of a file name or path; CodeLang::None when unknown
pub fn code_lang_from_name(name: &[u8]) -> CodeLang {
    lang_from_name(name)
}

/// Language of the interpreter of a #! line
fn lang_of_interpreter(first: &[u8]) -> CodeLang {
    let first = strip(first);
    let interp = first
        .split(|&b| b == b' ' || b == b'\t')
        .filter(|w| !w.is_empty() && w[0] != b'-')
        .map(|w| w.rsplit(|&b| b == b'/').next().unwrap_or(w))
        .find(|b| *b != b"env");
    let Some(interp) = interp else { return CodeLang::None };
    match interp {
        b"sh" | b"bash" | b"zsh" | b"ksh" | b"dash" => CodeLang::Shell,
        _ if interp.starts_with(b"python") => CodeLang::Python,
        b"node" | b"deno" | b"bun" => CodeLang::Js,
        _ if interp.starts_with(b"lua") => CodeLang::Lua,
        b"ruby" => CodeLang::Ruby,
        b"make" => CodeLang::Make,
        b"perl" => CodeLang::Perl,
        b"php" => CodeLang::Php,
        b"tclsh" | b"wish" => CodeLang::Tcl,
        _ => CodeLang::None,
    }
}

/// Same, then the #! line of text (None: none) when the name says nothing
pub fn code_lang_detect(name: &[u8], text: Option<&[u8]>) -> CodeLang {
    let lang = code_lang_from_name(name);
    let Some(text) = text.filter(|_| lang == CodeLang::None) else { return lang };
    if text.len() < 3 || text[0] != b'#' || text[1] != b'!' {
        return CodeLang::None;
    }
    let line = &text[2..];
    let line = &line[..line.iter().position(|&b| b == b'\n').unwrap_or(line.len())];
    // as g_strndup(): up to a NUL
    let line = &line[..line.iter().position(|&b| b == 0).unwrap_or(line.len())];
    lang_of_interpreter(line)
}

impl CodeLang {
    /// Languages whose files see each other's symbols: C, C++ and
    /// Objective-C share CodeLang::C
    pub fn family(self) -> CodeLang {
        if self == CodeLang::Cpp || self == CodeLang::Objc {
            CodeLang::C
        } else {
            self
        }
    }

    /// Short name for messages ("C", "Python"...)
    pub fn name(self) -> &'static str {
        let name: &'static str = match self {
            CodeLang::C => "C",
            CodeLang::Cpp => "C++",
            CodeLang::Java => "Java",
            CodeLang::Csharp => "C#",
            CodeLang::Python => "Python",
            CodeLang::Shell => "Shell",
            CodeLang::Js => "JavaScript",
            CodeLang::Go => "Go",
            CodeLang::Rust => "Rust",
            CodeLang::Lua => "Lua",
            CodeLang::Ruby => "Ruby",
            CodeLang::Make => "Makefile",
            CodeLang::Objc => "Objective-C",
            CodeLang::Php => "PHP",
            CodeLang::Perl => "Perl",
            CodeLang::Kotlin => "Kotlin",
            CodeLang::Swift => "Swift",
            CodeLang::Scala => "Scala",
            CodeLang::Dart => "Dart",
            CodeLang::Haskell => "Haskell",
            CodeLang::Elixir => "Elixir",
            CodeLang::Erlang => "Erlang",
            CodeLang::Julia => "Julia",
            CodeLang::R => "R",
            CodeLang::Tcl => "Tcl",
            CodeLang::Latex => "LaTeX",
            _ => "text",
        };
        name
    }
}

impl SymbolKind {
    /// "function", "macro", "field"...
    pub fn name(self) -> &'static str {
        match self {
            SymbolKind::Function => ctr_static("symbol kind", "function"),
            SymbolKind::Method => ctr_static("symbol kind", "method"),
            SymbolKind::Macro => ctr_static("symbol kind", "macro"),
            SymbolKind::Type => ctr_static("symbol kind", "type"),
            SymbolKind::Class => ctr_static("symbol kind", "class"),
            SymbolKind::Variable => ctr_static("symbol kind", "variable"),
            SymbolKind::Constant => ctr_static("symbol kind", "constant"),
            SymbolKind::Field => ctr_static("symbol kind", "field"),
            SymbolKind::Module => ctr_static("symbol kind", "module"),
            SymbolKind::Target => ctr_static("symbol kind", "target"),
            SymbolKind::Label => ctr_static("symbol kind", "label"),
            SymbolKind::Reference => ctr_static("symbol kind", "bibliography entry"),
        }
    }

    /// kind is in the set kinds (one bit each; 0: every kind)
    pub fn is_in(self, kinds: u32) -> bool {
        kinds == 0 || kinds & (1 << self as u32) != 0
    }
}

impl CodeLang {
    /// true when c can be part of an identifier in lang
    pub fn is_word_char(self, c: u32) -> bool {
        if c == u32::from(b'_') || glib::unichar_isalnum(c) {
            true
        } else if c == u32::from(b'$') {
            self == CodeLang::Js
        } else if c == u32::from(b'-') {
            self == CodeLang::Make || self == CodeLang::Latex
        } else if c == u32::from(b':') {
            self == CodeLang::Latex // \label{sec:intro}
        } else {
            false
        }
    }
}

fn word_char(lang: CodeLang, c: u32) -> bool {
    lang.is_word_char(c)
}

fn ascii_word_byte(lang: CodeLang, b: u8) -> bool {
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
fn word_at(line: &[u8], index: usize, lang: CodeLang) -> Option<(usize, usize)> {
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
    if (lang == CodeLang::Ruby || lang == CodeLang::Elixir)
        && e < lim
        && (line[e] == b'?' || line[e] == b'!')
        && (e + 1 >= lim || line[e + 1] != b'=')
    {
        e += 1;
    }
    // Makefile words do not start or end with '-'
    if lang == CodeLang::Make {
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
pub fn code_word_at(line: &[u8], index: i32, lang: CodeLang) -> Option<(i32, i32)> {
    if index < 0 || index as usize > line.len() {
        return None;
    }
    let (s, e) = word_at(line, index as usize, lang)?;
    Some((s as i32, e as i32))
}

/// Whether text contains word as a whole identifier
pub fn code_text_has_word(text: &[u8], word: &[u8], lang: CodeLang) -> bool {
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
