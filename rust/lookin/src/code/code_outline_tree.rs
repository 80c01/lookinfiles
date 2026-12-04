//! Outline entries, Markdown headings and the outline tree
//! (src/code/code_outline_tree.h)

use crate::gettext::tr_static;
use crate::glib::{self, cstr, cstring, strdup, Gboolean, GPtrArray};
use std::ffi::{c_char, c_int, c_void};
use std::ptr::null_mut;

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
const SYM_LABEL: c_int = 10;
const SYM_REFERENCE: c_int = 11;
// CodeOutlineSort
const BY_LINE: c_int = 1;

extern "C" {
    fn g_unichar_isspace(c: u32) -> Gboolean;
}

/// CodeOutlineEntry
#[repr(C)]
pub struct CodeOutlineEntry {
    pub name: *mut c_char,
    pub detail: *mut c_char,
    pub container: *mut c_char,
    pub kind: c_int,
    pub level: c_int,
    pub declaration: Gboolean,
    pub line: c_int,
    pub column: c_int,
}

/// CodeOutlineNode
#[repr(C)]
pub struct CodeOutlineNode {
    pub entry: c_int,
    pub group: c_int,
    pub children: *mut GPtrArray,
}

/// A copy of s, NULL for NULL or ""
unsafe fn dup_nonempty(s: *const c_char) -> *mut c_char {
    match cstr(s) {
        Some(b) if !b.is_empty() => glib::g_strdup(s),
        _ => null_mut(),
    }
}

/// # Safety
/// The strings are NULL or C strings.
#[no_mangle]
pub unsafe extern "C" fn code_outline_entry_new(name: *const c_char, detail: *const c_char, container: *const c_char, kind: c_int, line: c_int, column: c_int) -> *mut CodeOutlineEntry {
    let e = glib::g_malloc0(std::mem::size_of::<CodeOutlineEntry>()) as *mut CodeOutlineEntry;
    let r = &mut *e;
    r.name = if name.is_null() { strdup(b"") } else { glib::g_strdup(name) };
    r.detail = dup_nonempty(detail);
    r.container = dup_nonempty(container);
    r.kind = kind;
    r.line = line;
    r.column = column;
    e
}

/// # Safety
/// `entry` is NULL or a CodeOutlineEntry.
#[no_mangle]
pub unsafe extern "C" fn code_outline_entry_free(entry: *mut CodeOutlineEntry) {
    let Some(e) = entry.as_ref() else { return };
    for p in [e.name, e.detail, e.container] {
        glib::g_free(p.cast());
    }
    glib::g_free(entry.cast());
}

unsafe extern "C" fn entry_free(p: *mut c_void) {
    code_outline_entry_free(p.cast());
}

#[no_mangle]
pub extern "C" fn code_outline_entries_new() -> *mut GPtrArray {
    // SAFETY: a new array
    unsafe { glib::g_ptr_array_new_with_free_func(Some(entry_free)) }
}

unsafe fn items_mut<'a>(a: *mut GPtrArray) -> &'a mut [*mut CodeOutlineEntry] {
    match a.as_ref() {
        Some(r) if r.len > 0 => std::slice::from_raw_parts_mut(r.pdata.cast(), r.len as usize),
        _ => &mut [],
    }
}

/// # Safety
/// `entries` is an array of CodeOutlineEntry*.
#[no_mangle]
pub unsafe extern "C" fn code_outline_sort(entries: *mut GPtrArray) {
    // g_ptr_array_sort() is stable, as sort_by()
    items_mut(entries).sort_by(|&x, &y| ((*x).line, (*x).column).cmp(&((*y).line, (*y).column)));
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

/// # Safety
/// `tag_name` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn code_outline_heading_tag_level(tag_name: *const c_char) -> c_int {
    let Some(t) = cstr(tag_name) else { return 0 };
    for prefix in [&b"md_h"[..], b"html_h", b"org_h", b"pd_h", b"pd_outline_h"] {
        if let Some(d) = t.strip_prefix(prefix) {
            if let [c @ b'1'..=b'6'] = d {
                return (c - b'0') as c_int;
            }
        }
    }
    0
}

/// # Safety
/// `text` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn code_outline_heading_new(text: *const c_char, level: c_int, line: c_int) -> *mut CodeOutlineEntry {
    let Some(t) = cstr(text) else { return null_mut() };
    let valid = glib::make_valid(t);
    let mut name = String::new();
    let mut space = false;
    for c in String::from_utf8_lossy(&valid).chars() {
        if g_unichar_isspace(c as u32) != 0 {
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
        return null_mut();
    }
    let e = code_outline_entry_new(cstring(name.as_bytes()).as_ptr(), std::ptr::null(), std::ptr::null(), SYM_MODULE, line, 0);
    (*e).level = level;
    e
}

unsafe fn add_heading(out: *mut GPtrArray, text: &[u8], start: usize, stop: usize, level: c_int, line: c_int) {
    if stop <= start {
        return;
    }
    // g_strndup(): up to a NUL
    let name = cstring(&glib::make_valid(glib::until_nul(&text[start..stop])));
    let line_start = text[..start].iter().rposition(|&c| c == b'\n').map_or(0, |i| i + 1);
    let e = code_outline_entry_new(name.as_ptr(), std::ptr::null(), std::ptr::null(), SYM_MODULE, line, (start - line_start) as c_int);
    (*e).level = level;
    glib::g_ptr_array_add(out, e.cast());
}

/// # Safety
/// `text` is NULL or holds len bytes.
#[no_mangle]
pub unsafe extern "C" fn code_outline_markdown(text: *const c_char, len: usize) -> *mut GPtrArray {
    let out = code_outline_entries_new();
    if text.is_null() {
        return out;
    }
    let t: &[u8] = if len == 0 { &[] } else { std::slice::from_raw_parts(text.cast(), len) };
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
                add_heading(out, t, p + start, p + stop, level, line);
            } else if under > 0 {
                let (ps, pe) = prev.unwrap_or_default();
                let pl = &t[ps..pe];
                let s = ps + (pl.len() - skip_blanks(pl).len());
                let e = s + trim_end_blanks(&t[s..pe]).len();
                add_heading(out, t, s, e, under, line - 1);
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

unsafe extern "C" fn node_free(p: *mut c_void) {
    code_outline_node_free(p.cast());
}

unsafe fn node_new(entry: c_int, group: c_int) -> *mut CodeOutlineNode {
    let n = glib::g_malloc0(std::mem::size_of::<CodeOutlineNode>()) as *mut CodeOutlineNode;
    (*n).entry = entry;
    (*n).group = group;
    (*n).children = glib::g_ptr_array_new_with_free_func(Some(node_free));
    n
}

/// # Safety
/// `node` is NULL or a CodeOutlineNode.
#[no_mangle]
pub unsafe extern "C" fn code_outline_node_free(node: *mut CodeOutlineNode) {
    if node.is_null() {
        return;
    }
    glib::g_ptr_array_unref((*node).children);
    glib::g_free(node.cast());
}

/// Order of the groups
const GROUP_ORDER: [c_int; 12] = [SYM_MODULE, SYM_CLASS, SYM_TYPE, SYM_FUNCTION, SYM_METHOD, SYM_MACRO, SYM_CONSTANT, SYM_VARIABLE, SYM_FIELD, SYM_TARGET, SYM_LABEL, SYM_REFERENCE];

#[no_mangle]
pub extern "C" fn code_outline_group_label(kind: c_int) -> *const c_char {
    match kind {
        SYM_FUNCTION => tr_static("Functions"),
        SYM_METHOD => tr_static("Methods"),
        SYM_MACRO => tr_static("Macros"),
        SYM_TYPE => tr_static("Types"),
        SYM_CLASS => tr_static("Classes"),
        SYM_VARIABLE => tr_static("Variables"),
        SYM_CONSTANT => tr_static("Constants"),
        SYM_FIELD => tr_static("Fields"),
        SYM_MODULE => tr_static("Modules"),
        SYM_TARGET => tr_static("Targets"),
        SYM_LABEL => tr_static("Labels"),
        SYM_REFERENCE => tr_static("Bibliography"),
        _ => tr_static("Symbols"),
    }
}

/// Index of the parent of entry i, or None
unsafe fn parent_of(entries: &[*mut CodeOutlineEntry], i: usize) -> Option<usize> {
    let e = &*entries[i];
    (0..i).rev().find(|&j| {
        let p = &*entries[j];
        if e.level > 0 {
            p.level > 0 && p.level < e.level
        } else if !e.container.is_null() {
            p.level == 0 && cstr(p.name) == cstr(e.container)
        } else {
            p.level > 0 // LaTeX: a label under its section
        }
    })
}

/// # Safety
/// `entries` is NULL or an array of CodeOutlineEntry*.
#[no_mangle]
pub unsafe extern "C" fn code_outline_tree(entries: *const GPtrArray, sort: c_int) -> *mut GPtrArray {
    let roots = glib::g_ptr_array_new_with_free_func(Some(node_free));
    let list: &[*mut CodeOutlineEntry] = glib::ptr_array_items(entries);
    if list.is_empty() {
        return roots;
    }
    // Nodes owned by their parent (or by top until grouped)
    let mut nodes: Vec<*mut CodeOutlineNode> = Vec::with_capacity(list.len());
    let mut top: Vec<*mut CodeOutlineNode> = Vec::new();
    for i in 0..list.len() {
        let node = node_new(i as c_int, 0);
        nodes.push(node);
        match parent_of(list, i) {
            Some(parent) => glib::g_ptr_array_add((*nodes[parent]).children, node.cast()),
            None => top.push(node),
        }
    }
    let entry_of = |node: *mut CodeOutlineNode| &*list[(*node).entry as usize];
    if sort == BY_LINE {
        for &node in &top {
            glib::g_ptr_array_add(roots, node.cast());
        }
    } else {
        // Headings first, as they are (a Markdown file has no symbols)
        for &node in &top {
            if entry_of(node).level > 0 {
                glib::g_ptr_array_add(roots, node.cast());
            }
        }
        for kind in GROUP_ORDER {
            let mut group: *mut CodeOutlineNode = null_mut();
            for &node in &top {
                let e = entry_of(node);
                if e.level > 0 || e.kind != kind {
                    continue;
                }
                if group.is_null() {
                    group = node_new(-1, kind);
                    glib::g_ptr_array_add(roots, group.cast());
                }
                glib::g_ptr_array_add((*group).children, node.cast());
            }
        }
    }
    roots
}

/// # Safety
/// `entries` is NULL or an array of CodeOutlineEntry*, sorted.
#[no_mangle]
pub unsafe extern "C" fn code_outline_entry_at_line(entries: *const GPtrArray, line: c_int) -> c_int {
    let mut best = -1;
    for (i, &e) in glib::ptr_array_items::<CodeOutlineEntry>(entries).iter().enumerate() {
        if (*e).line > line {
            break;
        }
        best = i as c_int;
    }
    best
}
