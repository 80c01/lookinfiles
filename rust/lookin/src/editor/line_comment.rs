//! Comments of source files for the editor's comment toggle
//! (src/editor/line_comment.h)

use crate::glib::{self, cstr, strdup, Gboolean};
use std::ffi::{c_char, CStr};

/// LineCommentSyntax
#[repr(C)]
#[derive(Clone, Copy)]
pub struct LineCommentSyntax {
    pub line: *const c_char,
    pub open: *const c_char,
    pub close: *const c_char,
}

const fn line(marker: &'static CStr) -> LineCommentSyntax {
    LineCommentSyntax { line: marker.as_ptr(), open: std::ptr::null(), close: std::ptr::null() }
}

const fn block(open: &'static CStr, close: &'static CStr) -> LineCommentSyntax {
    LineCommentSyntax { line: std::ptr::null(), open: open.as_ptr(), close: close.as_ptr() }
}

const SLASH_EXTS: &[&str] = &[
    "c", "h", "cc", "cpp", "cxx", "c++", "hpp", "hh", "hxx", "h++", "ino", "m", "mm", "java", "js", "mjs", "cjs", "jsx", "ts", "mts", "cts", "tsx", "go",
    "rs", "swift", "kt", "kts", "scala", "sc", "dart", "cs", "php", "groovy", "gradle", "v", "zig", "proto", "jsonc", "json5", "scss", "less", "glsl",
    "vert", "frag", "hlsl", "d", "sol", "fs", "fsx", "hx", "vala", "qml", "odin",
];
const HASH_EXTS: &[&str] = &[
    "py", "pyw", "pyi", "sh", "bash", "zsh", "fish", "ksh", "rb", "pl", "pm", "r", "yaml", "yml", "toml", "conf", "cfg", "mk", "mak", "cmake", "nix",
    "tcl", "ps1", "psm1", "jl", "ex", "exs", "awk", "coffee", "cr", "nim", "gitignore", "gitattributes", "dockerignore", "properties", "desktop",
    "service", "env", "tf", "hcl", "rake", "gemspec", "pyx", "bzl", "star", "mojo",
];
const DASH_EXTS: &[&str] = &["sql", "lua", "hs", "lhs", "elm", "ada", "adb", "ads", "vhd", "vhdl", "purs", "agda", "idr"];
const SEMI_EXTS: &[&str] = &["lisp", "lsp", "el", "clj", "cljs", "cljc", "edn", "scm", "ss", "rkt", "asm", "s", "ini", "reg", "fnl"];
const PERCENT_EXTS: &[&str] = &["tex", "sty", "cls", "ltx", "dtx", "bib", "erl", "hrl"];
const QUOTE_EXTS: &[&str] = &["vim"];
const BANG_EXTS: &[&str] = &["f90", "f95", "f03", "f08"];
const APOS_EXTS: &[&str] = &["vb", "bas", "vbs"];
const XML_EXTS: &[&str] = &["html", "htm", "xhtml", "xml", "svg", "xsl", "xslt", "md", "markdown", "vue", "svelte", "plist", "xaml", "csproj", "ui"];
const CSS_EXTS: &[&str] = &["css"];

fn families() -> [(&'static [&'static str], LineCommentSyntax); 10] {
    [
        (SLASH_EXTS, line(c"//")),
        (HASH_EXTS, line(c"#")),
        (DASH_EXTS, line(c"--")),
        (SEMI_EXTS, line(c";")),
        (PERCENT_EXTS, line(c"%")),
        (QUOTE_EXTS, line(c"\"")),
        (BANG_EXTS, line(c"!")),
        (APOS_EXTS, line(c"'")),
        (XML_EXTS, block(c"<!--", c"-->")),
        (CSS_EXTS, block(c"/*", c"*/")),
    ]
}

/// Files known by their whole name, with a '#' comment
const HASH_NAMES: &[&str] = &[
    "makefile", "gnumakefile", "cmakelists.txt", "dockerfile", "containerfile", "pkgbuild", "rakefile", "gemfile", "vagrantfile", "justfile", ".bashrc",
    ".bash_profile", ".zshrc", ".profile", ".gitignore", ".gitconfig", "build", "workspace",
];

pub fn syntax(name: &[u8]) -> Option<LineCommentSyntax> {
    let lower = glib::basename(name).to_ascii_lowercase();
    if lower == b".vimrc" || lower == b"_vimrc" {
        return Some(line(c"\""));
    }
    if HASH_NAMES.iter().any(|n| n.as_bytes() == lower) {
        return Some(line(c"#"));
    }
    let ext = &lower[lower.iter().rposition(|&c| c == b'.')? + 1..];
    families().into_iter().find(|(exts, _)| exts.iter().any(|e| e.as_bytes() == ext)).map(|(_, s)| s)
}

/// A syntax with its markers as bytes
struct Markers<'a> {
    line: Option<&'a [u8]>,
    open: &'a [u8],
    close: &'a [u8],
}

fn indent_of(line: &[u8]) -> usize {
    line.iter().position(|&c| c != b' ' && c != b'\t').unwrap_or(line.len())
}

fn is_blank(line: &[u8]) -> bool {
    indent_of(line) == line.len()
}

/// The length of line without its trailing blanks
fn trimmed_len(line: &[u8]) -> usize {
    line.iter().rposition(|&c| !matches!(c, b' ' | b'\t' | b'\r')).map_or(0, |e| e + 1)
}

fn is_commented(line: &[u8], s: &Markers) -> bool {
    let indent = indent_of(line);
    let p = &line[indent..];
    if let Some(m) = s.line {
        return p.starts_with(m);
    }
    let len = trimmed_len(line);
    p.starts_with(s.open) && indent + s.open.len() + s.close.len() <= len && line[..len].ends_with(s.close)
}

fn uncomment(out: &mut Vec<u8>, line: &[u8], s: &Markers) {
    let indent = indent_of(line);
    out.extend_from_slice(&line[..indent]);
    let mut p = indent;
    if let Some(m) = s.line {
        p += m.len();
        if line.get(p) == Some(&b' ') {
            p += 1;
        }
        out.extend_from_slice(&line[p..]);
        return;
    }
    p += s.open.len();
    if line.get(p) == Some(&b' ') {
        p += 1;
    }
    let len = trimmed_len(line);
    let mut end = len - s.close.len();
    if end > p && line[end - 1] == b' ' {
        end -= 1;
    }
    if end > p {
        out.extend_from_slice(&line[p..end]);
    }
    out.extend_from_slice(&line[len..]); // the trailing blanks, as they were
}

fn comment(out: &mut Vec<u8>, line: &[u8], at: usize, s: &Markers) {
    out.extend_from_slice(&line[..at]);
    if let Some(m) = s.line {
        out.extend_from_slice(m);
        out.push(b' ');
        out.extend_from_slice(&line[at..]);
        return;
    }
    let len = trimmed_len(line);
    out.extend_from_slice(s.open);
    out.push(b' ');
    out.extend_from_slice(&line[at..len.max(at)]);
    out.push(b' ');
    out.extend_from_slice(s.close);
}

fn toggle(text: &[u8], s: &Markers) -> Vec<u8> {
    let lines: Vec<&[u8]> = text.split(|&c| c == b'\n').collect();
    let content = lines.iter().filter(|l| !is_blank(l));
    let any = content.clone().next().is_some();
    let all = content.clone().all(|l| is_commented(l, s));
    let at = content.map(|l| indent_of(l)).min().unwrap_or(0);
    let mut out = Vec::with_capacity(text.len() + lines.len() * 4);
    for (i, l) in lines.iter().enumerate() {
        if i > 0 {
            out.push(b'\n');
        }
        if !any || is_blank(l) {
            out.extend_from_slice(l);
        } else if all {
            uncomment(&mut out, l, s);
        } else {
            comment(&mut out, l, at, s);
        }
    }
    out
}

/// # Safety
/// `name` is NULL or a C string; `out` is NULL or valid.
#[no_mangle]
pub unsafe extern "C" fn line_comment_syntax(name: *const c_char, out: *mut LineCommentSyntax) -> Gboolean {
    match (cstr(name).and_then(syntax), out.is_null()) {
        (Some(s), false) => {
            *out = s;
            1
        }
        _ => 0,
    }
}

/// # Safety
/// `text` is NULL or a C string; `syntax` is NULL or valid.
#[no_mangle]
pub unsafe extern "C" fn line_comment_toggle(text: *const c_char, syntax: *const LineCommentSyntax) -> *mut c_char {
    let Some(text) = cstr(text) else { return strdup(b"") };
    let Some(s) = syntax.as_ref() else { return strdup(text) };
    if s.line.is_null() && (s.open.is_null() || s.close.is_null()) {
        return strdup(text);
    }
    let markers = Markers { line: cstr(s.line), open: cstr(s.open).unwrap_or_default(), close: cstr(s.close).unwrap_or_default() };
    strdup(&toggle(text, &markers))
}
