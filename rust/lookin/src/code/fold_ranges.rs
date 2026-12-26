//! Folding ranges without a language server (code/fold_ranges.rs)
#![forbid(unsafe_code)]

use crate::code::code_symbol::code_lang_from_name;
use crate::code::code_symbol::CodeLang;

/// At most this many ranges are kept (the outermost first)
const MAX: usize = 5000;

// FoldKind
/// What a range that folds is
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FoldKind {
    Region,
    Comment,
    Imports,
}

// FoldStyle
/// How the blocks of a language are found
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FoldStyle {
    Indent,
    Braces,
    BracesHash,
    Markdown,
    Latex,
}

/// FoldRange
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FoldRange {
    pub start: i32,
    pub end: i32,
    pub kind: FoldKind,
}

/// The fold style of a file name (FoldStyle); None: FoldStyle::Indent
pub fn fold_style_for_name(name: Option<&[u8]>) -> FoldStyle {
    let Some(n) = name else { return FoldStyle::Indent };
    let base = n.iter().rposition(|&c| c == b'/').map_or(n, |i| &n[i + 1..]);
    if let Some(dot) = base.iter().rposition(|&c| c == b'.') {
        let ext = base[dot + 1..].to_ascii_lowercase();
        const MARKDOWN: [&[u8]; 4] = [b"md", b"markdown", b"mdown", b"mkd"];
        const BRACES: [&[u8]; 12] = [
            b"json", b"jsonc", b"json5", b"css", b"scss", b"less", b"glsl", b"hlsl", b"proto", b"zig", b"groovy",
            b"gradle",
        ];
        if MARKDOWN.contains(&ext.as_slice()) {
            return FoldStyle::Markdown;
        }
        if BRACES.contains(&ext.as_slice()) {
            return FoldStyle::Braces;
        }
    }
    match code_lang_from_name(n) {
        CodeLang::C
        | CodeLang::Cpp
        | CodeLang::Java
        | CodeLang::Csharp
        | CodeLang::Js
        | CodeLang::Go
        | CodeLang::Rust
        | CodeLang::Objc
        | CodeLang::Php
        | CodeLang::Kotlin
        | CodeLang::Swift
        | CodeLang::Scala
        | CodeLang::Dart => FoldStyle::Braces,
        CodeLang::Perl | CodeLang::R | CodeLang::Tcl => FoldStyle::BracesHash,
        CodeLang::Latex => FoldStyle::Latex,
        _ => FoldStyle::Indent,
    }
}

// --- Lines ---

struct Lines<'a> {
    text: &'a [u8],
    /// Byte offset of each line
    starts: Vec<usize>,
}

impl<'a> Lines<'a> {
    fn new(text: &'a [u8]) -> Self {
        let mut starts = vec![0];
        starts.extend(text.iter().enumerate().filter(|(_, &c)| c == b'\n').map(|(i, _)| i + 1));
        Lines { text, starts }
    }

    fn count(&self) -> i32 {
        self.starts.len() as i32
    }

    /// Where line starts in the text, and its text (without its break)
    fn at(&self, line: i32) -> (usize, &'a [u8]) {
        let l = line as usize;
        let s = self.starts[l];
        let mut e = if l + 1 < self.starts.len() { self.starts[l + 1] - 1 } else { self.text.len() };
        if e > s && self.text[e - 1] == b'\r' {
            e -= 1;
        }
        (s, &self.text[s..e])
    }

    /// Width of the leading blanks (a tab to the next multiple of 8), None
    /// for a blank line
    fn indent(&self, line: i32) -> Option<i32> {
        let mut w = 0;
        for &c in self.at(line).1 {
            match c {
                b' ' => w += 1,
                b'\t' => w = (w / 8 + 1) * 8,
                b'\x0c' => {}
                _ => return Some(w),
            }
        }
        None
    }

    /// The line without its leading blanks, and where that starts
    fn trimmed(&self, line: i32) -> (usize, &'a [u8]) {
        let (s, p) = self.at(line);
        let k = p.iter().take_while(|&&c| c == b' ' || c == b'\t').count();
        (s + k, &p[k..])
    }

    /// The last non-blank line in (after, before), else after
    fn last_filled(&self, after: i32, before: i32) -> i32 {
        let mut i = before - 1;
        while i > after {
            if self.indent(i).is_some() {
                return i;
            }
            i -= 1;
        }
        after
    }
}

fn add_range(out: &mut Vec<FoldRange>, start: i32, end: i32, kind: FoldKind) {
    if end > start {
        out.push(FoldRange { start, end, kind });
    }
}

// --- Indentation ---

impl Lines<'_> {
    fn indent_ranges(&self, out: &mut Vec<FoldRange>) {
        let mut stack: Vec<i32> = Vec::new(); // lines opening a block
        let n = self.count();
        let mut prev = -1; // last non-blank line
        for i in 0..=n {
            let Some(d) = (if i < n { self.indent(i) } else { Some(0) }) else { continue };
            while let Some(&top) = stack.last() {
                if i < n && self.indent(top) < Some(d) {
                    break;
                }
                add_range(out, top, prev, FoldKind::Region);
                stack.pop();
            }
            if i < n {
                stack.push(i);
            }
            prev = i;
        }
    }
}

// --- Braces ---

/// A comment marker of a region: "#region", "// #region", "#pragma region"
fn region_marker(mut p: &[u8]) -> i32 {
    if let Some(rest) = p.strip_prefix(b"//") {
        p = &rest[rest.iter().take_while(|&&c| c == b' ').count()..];
    }
    if let Some(rest) = p.strip_prefix(b"#pragma ") {
        return if rest.starts_with(b"region") {
            1
        } else if rest.starts_with(b"endregion") {
            -1
        } else {
            0
        };
    }
    if p.starts_with(b"#region") {
        1
    } else if p.starts_with(b"#endregion") {
        -1
    } else {
        0
    }
}

fn is_import(p: &[u8]) -> bool {
    [&b"#include"[..], b"#import", b"import ", b"use ", b"using ", b"require ", b"require_once "]
        .iter()
        .any(|w| p.starts_with(w))
}

impl Lines<'_> {
    /// Runs of at least two lines that all match: comments, imports
    fn line_runs(&self, out: &mut Vec<FoldRange>, hash: bool) {
        let n = self.count();
        let (mut comment_from, mut import_from, mut last_import) = (-1, -1, -1);
        for i in 0..=n {
            let p: &[u8] = if i < n { self.trimmed(i).1 } else { b"" };
            let marker = i < n && region_marker(p) != 0;
            let comment = i < n && !marker && p.starts_with(if hash { b"#" } else { b"//" });
            if comment && comment_from < 0 {
                comment_from = i;
            }
            if !comment && comment_from >= 0 {
                add_range(out, comment_from, i - 1, FoldKind::Comment);
                comment_from = -1;
            }
            if hash {
                continue;
            }
            if i < n && is_import(p) {
                if import_from < 0 {
                    import_from = i;
                }
                last_import = i;
            } else if import_from >= 0 && (i == n || !p.is_empty()) {
                // Blank lines between imports keep the run
                add_range(out, import_from, last_import, FoldKind::Imports);
                import_from = -1;
            }
        }
    }

    fn brace_ranges(&self, out: &mut Vec<FoldRange>, hash: bool) {
        let mut stack: Vec<(i32, u8)> = Vec::new();
        let mut regions: Vec<i32> = Vec::new();
        let t = self.text;
        let len = t.len();
        let mut line = 0;
        let mut comment_start = -1; // line of an open block comment
        let mut quote = 0u8; // open string
        let mut line_start = true;
        let mut i = 0;
        while i < len {
            let c = t[i];
            if c == b'\n' {
                line += 1;
                line_start = true;
                if quote != b'`' {
                    quote = 0; // strings end with their line (but templates)
                }
                i += 1;
                continue;
            }
            if comment_start >= 0 {
                if c == b'*' && i + 1 < len && t[i + 1] == b'/' {
                    add_range(out, comment_start, line, FoldKind::Comment);
                    comment_start = -1;
                    i += 1;
                }
                i += 1;
                continue;
            }
            if quote != 0 {
                if c == b'\\' {
                    i += 1;
                } else if c == quote {
                    quote = 0;
                }
                i += 1;
                continue;
            }
            if line_start && c != b' ' && c != b'\t' {
                line_start = false;
                let marker = region_marker(self.trimmed(line).1);
                if marker > 0 {
                    regions.push(line);
                } else if marker < 0 {
                    if let Some(r) = regions.pop() {
                        add_range(out, r, line, FoldKind::Region);
                    }
                }
                if c == b'#' && !hash {
                    // A preprocessor line: its braces do not count
                    while i + 1 < len && t[i + 1] != b'\n' {
                        i += 1;
                    }
                    i += 1;
                    continue;
                }
            }
            if if hash { c == b'#' } else { c == b'/' && i + 1 < len && t[i + 1] == b'/' } {
                while i + 1 < len && t[i + 1] != b'\n' {
                    i += 1;
                }
                i += 1;
                continue;
            }
            if !hash && c == b'/' && i + 1 < len && t[i + 1] == b'*' {
                comment_start = line;
                i += 2;
                continue;
            }
            if c == b'"' || c == b'`' {
                quote = c;
                i += 1;
                continue;
            }
            if c == b'\'' {
                // A character literal ('a', '\n'), else a lifetime or an apostrophe
                if i + 2 < len && t[i + 1] == b'\\' {
                    quote = b'\'';
                    i += 1;
                } else if i + 2 < len && t[i + 2] == b'\'' {
                    i += 2;
                } else if hash {
                    quote = b'\'';
                }
                i += 1;
                continue;
            }
            if c == b'{' || c == b'[' || c == b'(' {
                stack.push((line, c));
            } else if c == b'}' || c == b']' || c == b')' {
                let want = match c {
                    b'}' => b'{',
                    b']' => b'[',
                    _ => b'(',
                };
                // Unbalanced: drop the opens the close skips
                if let Some(k) = stack.iter().rposition(|&(_, o)| o == want) {
                    let open_line = stack[k].0;
                    stack.truncate(k);
                    // The closing line stays shown when it starts with the close
                    let (at, p) = self.trimmed(line);
                    let end = if !p.is_empty() && at == i { line - 1 } else { line };
                    add_range(out, open_line, end, FoldKind::Region);
                }
            }
            i += 1;
        }
        self.line_runs(out, hash);
    }
}

// --- Markdown ---

fn markdown_heading(p: &[u8]) -> i32 {
    let level = p.iter().take_while(|&&c| c == b'#').count();
    if level == 0 || level > 6 {
        return 0;
    }
    if level == p.len() || p[level] == b' ' || p[level] == b'\t' {
        level as i32
    } else {
        0
    }
}

impl Lines<'_> {
    fn close_sections(&self, out: &mut Vec<FoldRange>, open: &mut Vec<i32>, level: i32, before: i32) {
        while let Some(&top) = open.last() {
            if markdown_heading(self.at(top).1) < level {
                break;
            }
            add_range(out, top, self.last_filled(top, before), FoldKind::Region);
            open.pop();
        }
    }

    fn markdown_ranges(&self, out: &mut Vec<FoldRange>) {
        let mut open = Vec::new();
        let n = self.count();
        let mut fence = -1;
        let mut fence_char = 0u8;
        for i in 0..n {
            let p = self.trimmed(i).1;
            let is_fence = p.len() >= 3 && (p[0] == b'`' || p[0] == b'~') && p[1] == p[0] && p[2] == p[0];
            if fence >= 0 {
                if is_fence && p[0] == fence_char {
                    add_range(out, fence, i, FoldKind::Region);
                    fence = -1;
                }
                continue;
            }
            if is_fence {
                fence = i;
                fence_char = p[0];
                continue;
            }
            let level = markdown_heading(self.at(i).1);
            if level == 0 {
                continue;
            }
            self.close_sections(out, &mut open, level, i);
            open.push(i);
        }
        self.close_sections(out, &mut open, 0, n);
    }
}

// --- LaTeX ---

fn latex_level(p: &[u8]) -> i32 {
    const NAMES: [&[u8]; 7] =
        [b"\\part", b"\\chapter", b"\\section", b"\\subsection", b"\\subsubsection", b"\\paragraph", b"\\subparagraph"];
    for k in (0..NAMES.len()).rev() {
        let w = NAMES[k].len();
        if p.len() > w && p.starts_with(NAMES[k]) && matches!(p[w], b'{' | b'*' | b'[') {
            return k as i32 + 1;
        }
    }
    0
}

/// name of \begin{name} / \end{name} at p, up to a NUL as g_strndup() keeps it
fn latex_env<'a>(p: &'a [u8], cmd: &[u8]) -> Option<&'a [u8]> {
    let w = cmd.len();
    if p.len() <= w + 1 || !p.starts_with(cmd) || p[w] != b'{' {
        return None;
    }
    let rest = &p[w + 1..];
    let close = rest.iter().position(|&c| c == b'}')?;
    let name = &rest[..close];
    Some(&name[..name.iter().position(|&c| c == 0).unwrap_or(name.len())])
}

impl Lines<'_> {
    fn latex_close(&self, out: &mut Vec<FoldRange>, sections: &mut Vec<(i32, i32)>, level: i32, before: i32) {
        while let Some(&(line, s_level)) = sections.last() {
            if s_level < level {
                break;
            }
            add_range(out, line, self.last_filled(line, before), FoldKind::Region);
            sections.pop();
        }
    }

    fn latex_ranges(&self, out: &mut Vec<FoldRange>) {
        let mut sections: Vec<(i32, i32)> = Vec::new();
        let mut envs: Vec<(&[u8], i32)> = Vec::new();
        let n = self.count();
        for i in 0..n {
            let p = self.trimmed(i).1;
            if p.is_empty() || p[0] == b'%' {
                continue;
            }
            let level = latex_level(p);
            if level > 0 {
                self.latex_close(out, &mut sections, level, i);
                sections.push((i, level));
                continue;
            }
            if let Some(name) = latex_env(p, b"\\begin") {
                envs.push((name, i));
                continue;
            }
            let Some(name) = latex_env(p, b"\\end") else { continue };
            if name == b"document" {
                self.latex_close(out, &mut sections, 0, i);
            }
            if let Some(k) = envs.iter().rposition(|&(e, _)| e == name) {
                add_range(out, envs[k].1, i - 1, FoldKind::Region);
                envs.truncate(k);
            }
        }
        self.latex_close(out, &mut sections, 0, n);
    }
}

// --- Results ---

/// The ranges of a text in a style (FoldStyle), normalized
pub fn fold_ranges_compute(bytes: &[u8], style: FoldStyle) -> Vec<FoldRange> {
    let l = Lines::new(bytes);
    let mut out = Vec::new();
    match style {
        FoldStyle::Braces => l.brace_ranges(&mut out, false),
        FoldStyle::BracesHash => l.brace_ranges(&mut out, true),
        FoldStyle::Markdown => l.markdown_ranges(&mut out),
        FoldStyle::Latex => l.latex_ranges(&mut out),
        FoldStyle::Indent => l.indent_ranges(&mut out),
    }
    fold_ranges_normalize(&mut out, l.count());
    out
}

/// Ends past the last line (n_lines >= 0) moved to it; sorted by start,
/// outermost first; empty ranges and later ones of a start dropped; at
/// most MAX kept
pub fn fold_ranges_normalize(items: &mut Vec<FoldRange>, n_lines: i32) {
    for r in items.iter_mut() {
        if n_lines >= 0 && r.end > n_lines - 1 {
            r.end = n_lines - 1;
        }
    }
    // A stable sort, as g_array_sort() is
    items.sort_by(|x, y| x.start.cmp(&y.start).then(y.end.cmp(&x.end)));
    let mut kept = 0;
    for i in 0..items.len() {
        let r = items[i];
        if r.start < 0 || r.end <= r.start {
            continue;
        }
        if kept > 0 && items[kept - 1].start == r.start {
            continue;
        }
        items[kept] = r;
        kept += 1;
    }
    items.truncate(kept.min(MAX));
}

/// The innermost range holding line (an index of normalized ranges), or -1
pub fn fold_ranges_innermost(ranges: &[FoldRange], line: i32) -> i32 {
    let mut best = -1;
    for (i, r) in ranges.iter().enumerate() {
        if r.start > line {
            break;
        }
        if line <= r.end {
            best = i as i32;
        }
    }
    best
}

/// The range starting at line (an index of normalized ranges), if any
pub fn fold_ranges_starting(items: &[FoldRange], line: i32) -> Option<usize> {
    let (mut lo, mut hi) = (0i64, items.len() as i64 - 1);
    while lo <= hi {
        let mid = (lo + hi) / 2;
        let s = items[mid as usize].start;
        if s == line {
            return Some(mid as usize);
        }
        if s < line {
            lo = mid + 1;
        } else {
            hi = mid - 1;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markers() {
        assert_eq!(region_marker(b"//   #region x"), 1);
        assert_eq!(region_marker(b"#pragma endregion"), -1);
        assert_eq!(region_marker(b"#pragma once"), 0);
        assert_eq!(markdown_heading(b"## a"), 2);
        assert_eq!(markdown_heading(b"#a"), 0);
        assert_eq!(latex_level(b"\\subsection{x}"), 4);
        assert_eq!(latex_env(b"\\begin{doc}x", b"\\begin"), Some(&b"doc"[..]));
    }
}
