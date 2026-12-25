//! The main document of a LaTeX file (latex/latex_root.rs)

#![forbid(unsafe_code)]

use crate::glib;
use std::ffi::{c_int, CStr};

/// The program that builds a LaTeX document
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LatexEngine {
    PdfLatex,
    XeLatex,
    LuaLatex,
}

/// Magic comments are read in the first lines only
const MAGIC_LINES: usize = 20;

fn skip_blanks(s: &[u8]) -> &[u8] {
    let n = s.iter().position(|&c| c != b' ' && c != b'\t').unwrap_or(s.len());
    &s[n..]
}

fn strip_prefix_ci<'a>(s: &'a [u8], prefix: &[u8]) -> Option<&'a [u8]> {
    s.get(..prefix.len()).filter(|p| p.eq_ignore_ascii_case(prefix)).map(|_| &s[prefix.len()..])
}

/// g_strstrip()
fn strip(s: &[u8]) -> &[u8] {
    let start = s.iter().position(|&c| !crate::glib::is_space(c)).unwrap_or(s.len());
    let end = s.iter().rposition(|&c| !crate::glib::is_space(c)).map_or(start, |e| e + 1);
    &s[start..end.max(start)]
}

/// The value of "% !TEX key = value" in the first lines of text
fn magic_value(text: &[u8], key: &[u8]) -> Option<Vec<u8>> {
    let text = &text[..text.iter().position(|&c| c == 0).unwrap_or(text.len())];
    let mut lines = text.split(|&c| c == b'\n');
    let mut rest = text;
    for _ in 0..MAGIC_LINES {
        if rest.is_empty() {
            break;
        }
        let line = lines.next()?;
        rest = rest.get(line.len() + 1..).unwrap_or_default();
        let found = (|| {
            let s = skip_blanks(line).strip_prefix(b"%")?;
            let s = skip_blanks(s).strip_prefix(b"!")?;
            let s = strip_prefix_ci(skip_blanks(s), b"TEX")?;
            let s = strip_prefix_ci(skip_blanks(s), key)?;
            let s = skip_blanks(s).strip_prefix(b"=")?;
            Some(strip(s))
        })();
        if let Some(v) = found.filter(|v| !v.is_empty()) {
            return Some(v.to_vec());
        }
    }
    None
}

/// text without its comments (from an unescaped % to the end of the line)
fn uncommented(text: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    let mut i = 0;
    while i < text.len() {
        let c = text[i];
        if c == b'\\' && i + 1 < text.len() {
            out.extend_from_slice(&text[i..i + 2]);
            i += 1;
        } else if c == b'%' {
            match text[i..].iter().position(|&c| c == b'\n') {
                Some(nl) => {
                    i += nl;
                    out.push(b'\n');
                }
                None => break,
            }
        } else {
            out.push(c);
        }
        i += 1;
    }
    out
}

/// The offsets of every occurrence of pat in t
fn occurrences<'a>(t: &'a [u8], pat: &'a [u8]) -> impl Iterator<Item = usize> + 'a {
    (0..t.len().saturating_sub(pat.len() - 1)).filter(move |&i| t[i..].starts_with(pat))
}

/// Whether the command cmd is used in t: not followed by a letter
fn uses_command(t: &[u8], cmd: &[u8]) -> bool {
    occurrences(t, cmd).any(|at| !t.get(at + cmd.len()).is_some_and(u8::is_ascii_alphabetic))
}

fn skip_space_nl(t: &[u8], mut p: usize) -> usize {
    while matches!(t.get(p), Some(b' ' | b'\n')) {
        p += 1;
    }
    p
}

/// Whether t loads package (in \usepackage{a,package,b} or \RequirePackage)
fn uses_package(t: &[u8], package: &[u8]) -> bool {
    for cmd in [&b"\\usepackage"[..], b"\\RequirePackage"] {
        for at in occurrences(t, cmd) {
            let mut p = skip_space_nl(t, at + cmd.len());
            if t.get(p) == Some(&b'[') {
                let Some(close) = t[p..].iter().position(|&c| c == b']') else { break };
                p = skip_space_nl(t, p + close + 1);
            }
            if t.get(p) != Some(&b'{') {
                continue;
            }
            let Some(end) = t[p..].iter().position(|&c| c == b'}') else { break };
            let list = &t[p + 1..p + end];
            if list.split(|&c| matches!(c, b' ' | b',' | b'\n')).any(|name| name == package) {
                return true;
            }
        }
    }
    false
}

pub fn engine(text: Option<&[u8]>) -> LatexEngine {
    let program = text.and_then(|t| magic_value(t, b"program").or_else(|| magic_value(t, b"TS-program")));
    if let Some(p) = program {
        let p = p.to_ascii_lowercase();
        let has = |s: &[u8]| p.windows(s.len()).any(|w| w == s);
        return if has(b"xe") {
            LatexEngine::XeLatex
        } else if has(b"lua") {
            LatexEngine::LuaLatex
        } else {
            LatexEngine::PdfLatex
        };
    }
    let Some(text) = text else { return LatexEngine::PdfLatex };
    let t = uncommented(text);
    if ["luacode", "luatexbase", "luaotfload"].iter().any(|p| uses_package(&t, p.as_bytes()))
        || uses_command(&t, b"\\directlua")
    {
        LatexEngine::LuaLatex
    } else if ["fontspec", "unicode-math", "polyglossia", "xeCJK"].iter().any(|p| uses_package(&t, p.as_bytes())) {
        LatexEngine::XeLatex
    } else {
        LatexEngine::PdfLatex
    }
}

/// Whether t includes stem: \input{stem}, \include{stem.tex}, \subfile{./stem}, \input stem
fn includes(t: &[u8], stem: &[u8]) -> bool {
    for cmd in [&b"\\input"[..], b"\\include", b"\\subfile", b"\\InputIfFileExists"] {
        for at in occurrences(t, cmd) {
            let mut p = at + cmd.len();
            let at_p = |p: usize| t.get(p).copied().unwrap_or(0);
            if at_p(p).is_ascii_alphabetic() {
                continue;
            }
            while at_p(p) == b' ' {
                p += 1;
            }
            let brace = at_p(p) == b'{';
            if brace {
                p += 1;
            }
            while at_p(p) == b' ' {
                p += 1;
            }
            if t[p..].starts_with(b"./") {
                p += 2;
            }
            if !t[p..].starts_with(stem) {
                continue;
            }
            p += stem.len();
            if t[p..].starts_with(b".tex") {
                p += 4;
            }
            let c = at_p(p);
            if if brace { c == b'}' || c == b' ' } else { matches!(c, 0 | b' ' | b'\n' | b'\\') } {
                return true;
            }
        }
    }
    false
}

/// The file named by a "% !TEX root = file" comment
pub fn latex_root_magic(text: &[u8]) -> Option<Vec<u8>> {
    magic_value(text, b"root")
}

/// Whether text is a main document (\documentclass)
pub fn latex_root_is_main(text: &[u8]) -> bool {
    let t = uncommented(text);
    uses_command(&t, b"\\documentclass") || uses_command(&t, b"\\documentstyle")
}

/// The engine (PDFLATEX...) text asks for
pub fn latex_root_engine(text: &[u8]) -> LatexEngine {
    engine(Some(text))
}

/// The program of an engine
pub fn latex_root_engine_name(engine: LatexEngine) -> &'static CStr {
    match engine {
        LatexEngine::XeLatex => c"xelatex",
        LatexEngine::LuaLatex => c"lualatex",
        _ => c"pdflatex",
    }
}

/// The main document of a chapter among candidates (name, text, stem of
/// the chapter): the one that includes it, else the only one, else
/// main.tex; -1 when none fits
pub fn latex_root_choose(candidates: &[(&[u8], &[u8], &[u8])]) -> c_int {
    let (mut including, mut main_tex) = (-1, -1);
    for (i, &(name, text, stem)) in candidates.iter().enumerate() {
        let t = uncommented(text);
        if including < 0 && includes(&t, stem) {
            including = i as c_int;
        }
        if main_tex < 0 && glib::basename(name) == b"main.tex" {
            main_tex = i as c_int;
        }
    }
    if including >= 0 {
        including
    } else if candidates.len() == 1 {
        0
    } else {
        main_tex
    }
}
