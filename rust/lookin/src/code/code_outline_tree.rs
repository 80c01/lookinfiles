//! Outline entries, Markdown headings and the outline tree
//! (code/code_outline_tree.rs)
#![forbid(unsafe_code)]

use crate::code::code_symbol::SymbolKind;
use crate::gettext::tr;
use crate::glib;
use std::ffi::{c_int, CString};

/// The order of the symbols of the outline
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum OutlineSort {
    Kind,
    Line,
}

// CodeOutlineSort

/// One line of an outline: a symbol (level 0) or a heading (level 1-8)
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CodeOutlineEntry {
    pub name: String,
    pub detail: Option<String>,
    pub container: Option<String>,
    pub kind: SymbolKind,
    pub level: c_int,
    pub declaration: bool,
    pub line: c_int,
    pub column: c_int,
}

/// A copy of s, None for None or ""
fn nonempty(s: Option<&str>) -> Option<String> {
    s.filter(|s| !s.is_empty()).map(str::to_owned)
}

impl CodeOutlineEntry {
    /// A symbol (an empty detail or container is none)
    pub fn new(
        name: &str,
        detail: Option<&str>,
        container: Option<&str>,
        kind: SymbolKind,
        line: c_int,
        column: c_int,
    ) -> CodeOutlineEntry {
        CodeOutlineEntry {
            name: name.to_owned(),
            detail: nonempty(detail),
            container: nonempty(container),
            kind,
            level: 0,
            declaration: false,
            line,
            column,
        }
    }

    /// A heading of text (up to a NUL; made valid UTF-8, its runs of spaces
    /// as one, trimmed), None when it has no text
    pub fn heading(text: &[u8], level: c_int, line: c_int) -> Option<CodeOutlineEntry> {
        let valid = glib::make_valid(glib::until_nul(text));
        let mut name = String::new();
        let mut space = false;
        for c in String::from_utf8_lossy(&valid).chars() {
            if is_unichar_space(c) {
                space = !name.is_empty();
                continue;
            }
            if space {
                name.push(' ');
            }
            space = false;
            name.push(c);
        }
        if name.is_empty() {
            return None;
        }
        let mut e = CodeOutlineEntry::new(&name, None, None, SymbolKind::Module, line, 0);
        e.level = level;
        Some(e)
    }
}

/// g_unichar_isspace(): \t \n \r \f and the Unicode separators (not \v nor
/// U+0085, which Rust counts as white space)
fn is_unichar_space(c: char) -> bool {
    c != '\u{b}' && c != '\u{85}' && c.is_whitespace()
}

/// Sort entries by line, then column (stable)
pub fn code_outline_sort(entries: &mut [CodeOutlineEntry]) {
    entries.sort_by_key(|x| (x.line, x.column));
}

// --- Markdown headings

fn is_blank_char(c: u8) -> bool {
    c == b' ' || c == b'\t'
}

/// Leading spaces of a line (tabs count as 4)
fn indent_of(l: &[u8]) -> usize {
    l.iter().take_while(|&&c| is_blank_char(c)).map(|&c| if c == b'\t' { 4 } else { 1 }).sum()
}

fn skip_blanks(l: &[u8]) -> &[u8] {
    let n = l.iter().take_while(|&&c| is_blank_char(c)).count();
    &l[n..]
}

fn trim_end_blanks(l: &[u8]) -> &[u8] {
    let n = l.iter().rev().take_while(|&&c| is_blank_char(c)).count();
    &l[..l.len() - n]
}

fn is_blank(l: &[u8]) -> bool {
    skip_blanks(l).is_empty()
}

/// A fence line (``` or ~~~, 3 or more): its character and length
fn fence_of(l: &[u8]) -> Option<(u8, usize)> {
    if indent_of(l) > 3 {
        return None;
    }
    let p = skip_blanks(l);
    let &ch = p.first()?;
    if ch != b'`' && ch != b'~' {
        return None;
    }
    let n = p.iter().take_while(|&&c| c == ch).count();
    (n >= 3).then_some((ch, n))
}

/// "# Title #": level and text range (offsets in l), None when the line is
/// no ATX heading
fn atx_heading(l: &[u8]) -> Option<(c_int, usize, usize)> {
    if indent_of(l) > 3 {
        return None;
    }
    let mut p = l.len() - skip_blanks(l).len();
    let mut level = 0;
    while p < l.len() && l[p] == b'#' && level < 7 {
        level += 1;
        p += 1;
    }
    if level == 0 || level > 6 || (p < l.len() && !is_blank_char(l[p])) {
        return None;
    }
    p += l[p..].len() - skip_blanks(&l[p..]).len();
    let mut e = p + trim_end_blanks(&l[p..]).len();
    // Closing sequence: #s after a space (or the whole text)
    let mut h = e;
    while h > p && l[h - 1] == b'#' {
        h -= 1;
    }
    if h < e && (h == p || is_blank_char(l[h - 1])) {
        e = p + trim_end_blanks(&l[p..h]).len();
    }
    Some((level, p, e))
}

/// "====" (1) or "----" (2) alone on a line: Setext underline level, else 0
fn setext_level(l: &[u8]) -> c_int {
    if indent_of(l) > 3 {
        return 0;
    }
    let p = skip_blanks(l);
    let Some(&c) = p.first() else { return 0 };
    if c != b'=' && c != b'-' {
        return 0;
    }
    let n = p.iter().take_while(|&&x| x == c).count();
    if !is_blank(&p[n..]) {
        return 0;
    }
    if c == b'=' {
        1
    } else {
        2
    }
}

/// A line that can be the text of a Setext heading (not a list item,
/// quote, table, code)
fn is_paragraph_text(l: &[u8]) -> bool {
    if is_blank(l) || indent_of(l) > 3 {
        return false;
    }
    let p = skip_blanks(l);
    if matches!(p[0], b'>' | b'|' | b'<') {
        return false;
    }
    if matches!(p[0], b'-' | b'*' | b'+') && (p.len() == 1 || is_blank_char(p[1])) {
        return false;
    }
    let d = p.iter().take_while(|c| c.is_ascii_digit()).count();
    !(d > 0 && d < p.len() && (p[d] == b'.' || p[d] == b')'))
}

/// The heading level of a text tag of the previews (md_h1...), 0 for
/// another tag
pub fn code_outline_heading_tag_level(tag_name: &[u8]) -> c_int {
    for prefix in [&b"md_h"[..], b"html_h", b"org_h", b"pd_h", b"pd_outline_h"] {
        if let Some(d) = tag_name.strip_prefix(prefix) {
            if let [c @ b'1'..=b'6'] = d {
                return (c - b'0') as c_int;
            }
        }
    }
    0
}

fn add_heading(out: &mut Vec<CodeOutlineEntry>, text: &[u8], start: usize, stop: usize, level: c_int, line: c_int) {
    if stop <= start {
        return;
    }
    // g_strndup(): up to a NUL
    let name = glib::make_valid(glib::until_nul(&text[start..stop]));
    let line_start = text[..start].iter().rposition(|&c| c == b'\n').map_or(0, |i| i + 1);
    let mut e = CodeOutlineEntry::new(
        &String::from_utf8_lossy(&name),
        None,
        None,
        SymbolKind::Module,
        line,
        (start - line_start) as c_int,
    );
    e.level = level;
    out.push(e);
}

/// The headings of a Markdown text (ATX and Setext; not in fenced code nor
/// in the front matter)
pub fn code_outline_markdown(t: &[u8]) -> Vec<CodeOutlineEntry> {
    let mut out = Vec::new();
    let mut p = 0;
    let mut line: c_int = 0;
    let mut fence: Option<(u8, usize)> = None;
    let mut front_matter = false;
    // The previous line, when it may be a Setext heading's text
    let mut prev: Option<(usize, usize)> = None;
    while p < t.len() {
        let nl = t[p..].iter().position(|&c| c == b'\n').map(|i| p + i);
        let mut le = nl.unwrap_or(t.len());
        if le > p && t[le - 1] == b'\r' {
            le -= 1;
        }
        let l = &t[p..le];
        let mut candidate = false;
        if line == 0 && l == b"---" {
            front_matter = true;
        } else if front_matter {
            if l == b"---" || l == b"..." {
                front_matter = false;
            }
        } else if let Some((ch, n)) = fence {
            if let Some((c, count)) = fence_of(l) {
                if c == ch && count >= n && is_blank(&skip_blanks(l)[count..]) {
                    fence = None;
                }
            }
        } else if let Some(f) = fence_of(l) {
            fence = Some(f);
        } else {
            let atx = atx_heading(l);
            let under = if prev.is_some() { setext_level(l) } else { 0 };
            if let Some((level, start, stop)) = atx {
                add_heading(&mut out, t, p + start, p + stop, level, line);
            } else if under > 0 {
                let (ps, pe) = prev.unwrap_or_default();
                let pl = &t[ps..pe];
                let s = ps + (pl.len() - skip_blanks(pl).len());
                let e = s + trim_end_blanks(&t[s..pe]).len();
                add_heading(&mut out, t, s, e, under, line - 1);
            } else {
                candidate = is_paragraph_text(l);
            }
        }
        prev = candidate.then_some((p, le));
        line += 1;
        p = nl.map_or(t.len(), |i| i + 1);
    }
    out
}

// --- Tree

/// A row of the outline tree: an entry (its index) or a group of symbols of
/// one kind (entry -1)
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CodeOutlineNode {
    pub entry: c_int,
    pub group: SymbolKind,
    pub children: Vec<CodeOutlineNode>,
}

/// Order of the groups
const GROUP_ORDER: [SymbolKind; 12] = [
    SymbolKind::Module,
    SymbolKind::Class,
    SymbolKind::Type,
    SymbolKind::Function,
    SymbolKind::Method,
    SymbolKind::Macro,
    SymbolKind::Constant,
    SymbolKind::Variable,
    SymbolKind::Field,
    SymbolKind::Target,
    SymbolKind::Label,
    SymbolKind::Reference,
];

/// The title of a group of symbols of a kind
pub fn code_outline_group_label(kind: SymbolKind) -> CString {
    match kind {
        SymbolKind::Function => tr("Functions"),
        SymbolKind::Method => tr("Methods"),
        SymbolKind::Macro => tr("Macros"),
        SymbolKind::Type => tr("Types"),
        SymbolKind::Class => tr("Classes"),
        SymbolKind::Variable => tr("Variables"),
        SymbolKind::Constant => tr("Constants"),
        SymbolKind::Field => tr("Fields"),
        SymbolKind::Module => tr("Modules"),
        SymbolKind::Target => tr("Targets"),
        SymbolKind::Label => tr("Labels"),
        SymbolKind::Reference => tr("Bibliography"),
    }
}

/// Index of the parent of entry i, or None
fn parent_of(entries: &[CodeOutlineEntry], i: usize) -> Option<usize> {
    let e = &entries[i];
    (0..i).rev().find(|&j| {
        let p = &entries[j];
        if e.level > 0 {
            p.level > 0 && p.level < e.level
        } else if let Some(container) = &e.container {
            p.level == 0 && &p.name == container
        } else {
            p.level > 0 // LaTeX: a label under its section
        }
    })
}

/// The tree of entries: headings nested by level, symbols under their
/// container; with sort BY_KIND, the top symbols grouped by kind
pub fn code_outline_tree(list: &[CodeOutlineEntry], sort: OutlineSort) -> Vec<CodeOutlineNode> {
    // A parent comes before its children: built from the end, each node
    // takes its children's nodes
    let parents: Vec<Option<usize>> = (0..list.len()).map(|i| parent_of(list, i)).collect();
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); list.len()];
    let mut top: Vec<usize> = Vec::new();
    for (i, parent) in parents.iter().enumerate() {
        match parent {
            Some(p) => children[*p].push(i),
            None => top.push(i),
        }
    }
    let mut built: Vec<Option<CodeOutlineNode>> = vec![None; list.len()];
    for i in (0..list.len()).rev() {
        let kids = children[i].iter().filter_map(|&c| built[c].take()).collect();
        built[i] = Some(CodeOutlineNode { entry: i as c_int, group: SymbolKind::default(), children: kids });
    }
    let mut take = |i: usize| built[i].take().unwrap_or_default();
    let mut roots = Vec::new();
    if sort == OutlineSort::Line {
        roots.extend(top.iter().map(|&i| take(i)));
        return roots;
    }
    // Headings first, as they are (a Markdown file has no symbols)
    for &i in &top {
        if list[i].level > 0 {
            roots.push(take(i));
        }
    }
    for kind in GROUP_ORDER {
        let members: Vec<usize> = top.iter().copied().filter(|&i| list[i].level == 0 && list[i].kind == kind).collect();
        if !members.is_empty() {
            let kids = members.into_iter().map(&mut take).collect();
            roots.push(CodeOutlineNode { entry: -1, group: kind, children: kids });
        }
    }
    roots
}

/// The last entry at or before line (entries sorted), -1 when none
pub fn code_outline_entry_at_line(entries: &[CodeOutlineEntry], line: c_int) -> c_int {
    let mut best = -1;
    for (i, e) in entries.iter().enumerate() {
        if e.line > line {
            break;
        }
        best = i as c_int;
    }
    best
}
