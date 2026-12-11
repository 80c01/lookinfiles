//! Folding ranges without a language server (src/code/fold_ranges.h)

use crate::glib::{self, cstr, GArray};
use std::ffi::{c_char, c_int, c_void};

/// At most this many ranges are kept (the outermost first)
const MAX: usize = 5000;

// FoldKind
const KIND_REGION: c_int = 0;
const KIND_COMMENT: c_int = 1;
const KIND_IMPORTS: c_int = 2;

// FoldStyle
const STYLE_INDENT: c_int = 0;
const STYLE_BRACES: c_int = 1;
const STYLE_BRACES_HASH: c_int = 2;
const STYLE_MARKDOWN: c_int = 3;
const STYLE_LATEX: c_int = 4;

// CodeLang (code_symbol.h)
const LANG_C: c_int = 1;
const LANG_CPP: c_int = 2;
const LANG_JAVA: c_int = 3;
const LANG_CSHARP: c_int = 4;
const LANG_JS: c_int = 7;
const LANG_GO: c_int = 8;
const LANG_RUST: c_int = 9;
const LANG_OBJC: c_int = 13;
const LANG_PHP: c_int = 14;
const LANG_PERL: c_int = 15;
const LANG_KOTLIN: c_int = 16;
const LANG_SWIFT: c_int = 17;
const LANG_SCALA: c_int = 18;
const LANG_DART: c_int = 19;
const LANG_R: c_int = 24;
const LANG_TCL: c_int = 25;
const LANG_LATEX: c_int = 26;

/// FoldRange
#[repr(C)]
#[derive(Clone, Copy)]
pub struct FoldRange {
    pub start: c_int,
    pub end: c_int,
    pub kind: c_int,
}

extern "C" {
    fn code_lang_from_name(name: *const c_char) -> c_int;
    fn g_array_sort(array: *mut GArray, compare: unsafe extern "C" fn(*const c_void, *const c_void) -> c_int);
    fn g_array_set_size(array: *mut GArray, length: u32) -> *mut GArray;
}

/// # Safety
/// `name` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn fold_style_for_name(name: *const c_char) -> c_int {
    let Some(n) = cstr(name) else { return STYLE_INDENT };
    let base = n.iter().rposition(|&c| c == b'/').map_or(n, |i| &n[i + 1..]);
    if let Some(dot) = base.iter().rposition(|&c| c == b'.') {
        let ext = base[dot + 1..].to_ascii_lowercase();
        const MARKDOWN: [&[u8]; 4] = [b"md", b"markdown", b"mdown", b"mkd"];
        const BRACES: [&[u8]; 12] = [b"json", b"jsonc", b"json5", b"css", b"scss", b"less", b"glsl", b"hlsl", b"proto", b"zig", b"groovy", b"gradle"];
        if MARKDOWN.contains(&ext.as_slice()) {
            return STYLE_MARKDOWN;
        }
        if BRACES.contains(&ext.as_slice()) {
            return STYLE_BRACES;
        }
    }
    match code_lang_from_name(name) {
        LANG_C | LANG_CPP | LANG_JAVA | LANG_CSHARP | LANG_JS | LANG_GO | LANG_RUST | LANG_OBJC | LANG_PHP | LANG_KOTLIN | LANG_SWIFT | LANG_SCALA | LANG_DART => STYLE_BRACES,
        LANG_PERL | LANG_R | LANG_TCL => STYLE_BRACES_HASH,
        LANG_LATEX => STYLE_LATEX,
        _ => STYLE_INDENT,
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

    fn count(&self) -> c_int {
        self.starts.len() as c_int
    }

    /// Where line starts in the text, and its text (without its break)
    fn at(&self, line: c_int) -> (usize, &'a [u8]) {
        let l = line as usize;
        let s = self.starts[l];
        let mut e = if l + 1 < self.starts.len() { self.starts[l + 1] - 1 } else { self.text.len() };
        if e > s && self.text[e - 1] == b'\r' {
            e -= 1;
        }
        (s, &self.text[s..e])
    }

    /// Width of the leading blanks (a tab to the next multiple of 8), -1
    /// for a blank line
    fn indent(&self, line: c_int) -> c_int {
        let mut w = 0;
        for &c in self.at(line).1 {
            match c {
                b' ' => w += 1,
                b'\t' => w = (w / 8 + 1) * 8,
                b'\x0c' => {}
                _ => return w,
            }
        }
        -1
    }

    /// The line without its leading blanks, and where that starts
    fn trimmed(&self, line: c_int) -> (usize, &'a [u8]) {
        let (s, p) = self.at(line);
        let k = p.iter().take_while(|&&c| c == b' ' || c == b'\t').count();
        (s + k, &p[k..])
    }

    /// The last non-blank line in (after, before), else after
    fn last_filled(&self, after: c_int, before: c_int) -> c_int {
        let mut i = before - 1;
        while i > after {
            if self.indent(i) >= 0 {
                return i;
            }
            i -= 1;
        }
        after
    }
}

fn add_range(out: &mut Vec<FoldRange>, start: c_int, end: c_int, kind: c_int) {
    if end > start {
        out.push(FoldRange { start, end, kind });
    }
}

// --- Indentation ---

fn indent_ranges(l: &Lines, out: &mut Vec<FoldRange>) {
    let mut stack: Vec<c_int> = Vec::new(); // lines opening a block
    let n = l.count();
    let mut prev = -1; // last non-blank line
    for i in 0..=n {
        let d = if i < n { l.indent(i) } else { 0 };
        if i < n && d < 0 {
            continue;
        }
        while let Some(&top) = stack.last() {
            if i < n && l.indent(top) < d {
                break;
            }
            add_range(out, top, prev, KIND_REGION);
            stack.pop();
        }
        if i < n {
            stack.push(i);
        }
        prev = i;
    }
}

// --- Braces ---

/// A comment marker of a region: "#region", "// #region", "#pragma region"
fn region_marker(mut p: &[u8]) -> c_int {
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
    [&b"#include"[..], b"#import", b"import ", b"use ", b"using ", b"require ", b"require_once "].iter().any(|w| p.starts_with(w))
}

/// Runs of at least two lines that all match: comments, imports
fn line_runs(l: &Lines, out: &mut Vec<FoldRange>, hash: bool) {
    let n = l.count();
    let (mut comment_from, mut import_from, mut last_import) = (-1, -1, -1);
    for i in 0..=n {
        let p: &[u8] = if i < n { l.trimmed(i).1 } else { b"" };
        let marker = i < n && region_marker(p) != 0;
        let comment = i < n && !marker && p.starts_with(if hash { b"#" } else { b"//" });
        if comment && comment_from < 0 {
            comment_from = i;
        }
        if !comment && comment_from >= 0 {
            add_range(out, comment_from, i - 1, KIND_COMMENT);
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
            add_range(out, import_from, last_import, KIND_IMPORTS);
            import_from = -1;
        }
    }
}

fn brace_ranges(l: &Lines, out: &mut Vec<FoldRange>, hash: bool) {
    let mut stack: Vec<(c_int, u8)> = Vec::new();
    let mut regions: Vec<c_int> = Vec::new();
    let t = l.text;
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
                add_range(out, comment_start, line, KIND_COMMENT);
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
            let marker = region_marker(l.trimmed(line).1);
            if marker > 0 {
                regions.push(line);
            } else if marker < 0 {
                if let Some(r) = regions.pop() {
                    add_range(out, r, line, KIND_REGION);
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
                let (at, p) = l.trimmed(line);
                let end = if !p.is_empty() && at == i { line - 1 } else { line };
                add_range(out, open_line, end, KIND_REGION);
            }
        }
        i += 1;
    }
    line_runs(l, out, hash);
}

// --- Markdown ---

fn markdown_heading(p: &[u8]) -> c_int {
    let level = p.iter().take_while(|&&c| c == b'#').count();
    if level == 0 || level > 6 {
        return 0;
    }
    if level == p.len() || p[level] == b' ' || p[level] == b'\t' {
        level as c_int
    } else {
        0
    }
}

fn close_sections(l: &Lines, out: &mut Vec<FoldRange>, open: &mut Vec<c_int>, level: c_int, before: c_int) {
    while let Some(&top) = open.last() {
        if markdown_heading(l.at(top).1) < level {
            break;
        }
        add_range(out, top, l.last_filled(top, before), KIND_REGION);
        open.pop();
    }
}

fn markdown_ranges(l: &Lines, out: &mut Vec<FoldRange>) {
    let mut open = Vec::new();
    let n = l.count();
    let mut fence = -1;
    let mut fence_char = 0u8;
    for i in 0..n {
        let p = l.trimmed(i).1;
        let is_fence = p.len() >= 3 && (p[0] == b'`' || p[0] == b'~') && p[1] == p[0] && p[2] == p[0];
        if fence >= 0 {
            if is_fence && p[0] == fence_char {
                add_range(out, fence, i, KIND_REGION);
                fence = -1;
            }
            continue;
        }
        if is_fence {
            fence = i;
            fence_char = p[0];
            continue;
        }
        let level = markdown_heading(l.at(i).1);
        if level == 0 {
            continue;
        }
        close_sections(l, out, &mut open, level, i);
        open.push(i);
    }
    close_sections(l, out, &mut open, 0, n);
}

// --- LaTeX ---

fn latex_level(p: &[u8]) -> c_int {
    const NAMES: [&[u8]; 7] = [b"\\part", b"\\chapter", b"\\section", b"\\subsection", b"\\subsubsection", b"\\paragraph", b"\\subparagraph"];
    for k in (0..NAMES.len()).rev() {
        let w = NAMES[k].len();
        if p.len() > w && p.starts_with(NAMES[k]) && matches!(p[w], b'{' | b'*' | b'[') {
            return k as c_int + 1;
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

fn latex_close(l: &Lines, out: &mut Vec<FoldRange>, sections: &mut Vec<(c_int, c_int)>, level: c_int, before: c_int) {
    while let Some(&(line, s_level)) = sections.last() {
        if s_level < level {
            break;
        }
        add_range(out, line, l.last_filled(line, before), KIND_REGION);
        sections.pop();
    }
}

fn latex_ranges(l: &Lines, out: &mut Vec<FoldRange>) {
    let mut sections: Vec<(c_int, c_int)> = Vec::new();
    let mut envs: Vec<(&[u8], c_int)> = Vec::new();
    let n = l.count();
    for i in 0..n {
        let p = l.trimmed(i).1;
        if p.is_empty() || p[0] == b'%' {
            continue;
        }
        let level = latex_level(p);
        if level > 0 {
            latex_close(l, out, &mut sections, level, i);
            sections.push((i, level));
            continue;
        }
        if let Some(name) = latex_env(p, b"\\begin") {
            envs.push((name, i));
            continue;
        }
        let Some(name) = latex_env(p, b"\\end") else { continue };
        if name == b"document" {
            latex_close(l, out, &mut sections, 0, i);
        }
        if let Some(k) = envs.iter().rposition(|&(e, _)| e == name) {
            add_range(out, envs[k].1, i - 1, KIND_REGION);
            envs.truncate(k);
        }
    }
    latex_close(l, out, &mut sections, 0, n);
}

// --- Results ---

/// # Safety
/// `text` is NULL, a C string (len < 0) or len bytes.
#[no_mangle]
pub unsafe extern "C" fn fold_ranges_compute(text: *const c_char, len: isize, style: c_int) -> *mut GArray {
    let bytes: &[u8] = if text.is_null() {
        b""
    } else if len < 0 {
        cstr(text).unwrap_or_default()
    } else if len == 0 {
        b""
    } else {
        std::slice::from_raw_parts(text.cast(), len as usize)
    };
    let l = Lines::new(bytes);
    let mut out = Vec::new();
    match style {
        STYLE_BRACES => brace_ranges(&l, &mut out, false),
        STYLE_BRACES_HASH => brace_ranges(&l, &mut out, true),
        STYLE_MARKDOWN => markdown_ranges(&l, &mut out),
        STYLE_LATEX => latex_ranges(&l, &mut out),
        STYLE_INDENT => indent_ranges(&l, &mut out),
        _ => {}
    }
    let a = glib::array_from(&out);
    fold_ranges_normalize(a, l.count());
    a
}

unsafe extern "C" fn compare_ranges(a: *const c_void, b: *const c_void) -> c_int {
    let (x, y) = (&*(a as *const FoldRange), &*(b as *const FoldRange));
    if x.start != y.start {
        return if x.start < y.start { -1 } else { 1 };
    }
    if x.end != y.end {
        return if x.end > y.end { -1 } else { 1 };
    }
    0
}

/// The items of a GArray of FoldRange, to change
unsafe fn items_mut<'a>(a: *mut GArray) -> &'a mut [FoldRange] {
    match a.as_ref() {
        Some(r) if r.len > 0 => std::slice::from_raw_parts_mut(r.data as *mut FoldRange, r.len as usize),
        _ => &mut [],
    }
}

/// # Safety
/// `ranges` is NULL or a GArray of FoldRange.
#[no_mangle]
pub unsafe extern "C" fn fold_ranges_normalize(ranges: *mut GArray, n_lines: c_int) {
    if ranges.is_null() {
        return;
    }
    for r in items_mut(ranges).iter_mut() {
        if n_lines >= 0 && r.end > n_lines - 1 {
            r.end = n_lines - 1;
        }
    }
    // g_array_sort() as C did: ties keep the order GLib gives them
    g_array_sort(ranges, compare_ranges);
    let items = items_mut(ranges);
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
    g_array_set_size(ranges, kept.min(MAX) as u32);
}

/// # Safety
/// `ranges` is NULL or a GArray of FoldRange.
#[no_mangle]
pub unsafe extern "C" fn fold_ranges_innermost(ranges: *const GArray, line: c_int) -> c_int {
    let mut best = -1;
    for (i, r) in glib::array_items::<FoldRange>(ranges).iter().enumerate() {
        if r.start > line {
            break;
        }
        if line <= r.end {
            best = i as c_int;
        }
    }
    best
}

/// # Safety
/// `ranges` is NULL or a GArray of FoldRange.
#[no_mangle]
pub unsafe extern "C" fn fold_ranges_starting(ranges: *const GArray, line: c_int) -> c_int {
    let items = glib::array_items::<FoldRange>(ranges);
    let (mut lo, mut hi) = (0i64, items.len() as i64 - 1);
    while lo <= hi {
        let mid = (lo + hi) / 2;
        let s = items[mid as usize].start;
        if s == line {
            return mid as c_int;
        }
        if s < line {
            lo = mid + 1;
        } else {
            hi = mid - 1;
        }
    }
    -1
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
