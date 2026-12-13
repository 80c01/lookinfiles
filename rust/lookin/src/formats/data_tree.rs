//! A data document as a tree of keys and values (src/formats/data_tree.h)

use crate::preview::preview_doc::{
    self as pd, preview_doc_add_fold, preview_doc_add_path, preview_doc_note, preview_fold_is_folded, preview_text_width, PreviewDoc, PreviewFold,
    FOLD_AUTO, FOLD_MARK_CLOSED, FOLD_MARK_OPEN, FOLD_OPEN, STYLE_COMMENT, STYLE_DIM, STYLE_KEY, STYLE_OUTLINE1,
};
use crate::gettext::{ntr, tr};
use crate::glib::{self, cstr, Gboolean};
use std::ffi::{c_char, c_int, c_uint, CString};
use std::ptr::null_mut;

/// DATA_TREE_MAX_LINES
const MAX_LINES: u32 = 10000;
/// Widest key column: longer keys push their value further
const KEY_COLUMN_MAX: u32 = 40;
/// Longest value shown, in characters
const VALUE_MAX_CHARS: u32 = 500;

const OBJECT: c_int = 0;
const VALUE: c_int = 2;

/// DataTreeNode (opaque to C)
pub struct DataTreeNode {
    kind: c_int,
    key: Option<CString>,
    path: Option<CString>,
    /// scalars; containers: the summary that replaces the count
    value: Option<Vec<u8>>,
    style: c_int,
    /// containers
    children: Option<Vec<Box<DataTreeNode>>>,
    cut: bool,
}

/// DataTree (opaque to C)
pub struct DataTree {
    root: Box<DataTreeNode>,
}

fn copy(s: *const c_char) -> Option<CString> {
    // SAFETY: NULL or a C string, by the callers' contracts
    unsafe { cstr(s) }.map(|s| CString::new(s).unwrap_or_default())
}

fn node_new(kind: c_int, key: *const c_char, path: *const c_char) -> Box<DataTreeNode> {
    Box::new(DataTreeNode { kind, key: copy(key), path: copy(path), value: None, style: 0, children: (kind != VALUE).then(Vec::new), cut: false })
}

impl DataTreeNode {
    fn n_children(&self) -> u32 {
        self.children.as_ref().map_or(0, |c| c.len() as u32)
    }

    fn kids(&self) -> &[Box<DataTreeNode>] {
        self.children.as_deref().unwrap_or_default()
    }
}

#[no_mangle]
pub extern "C" fn data_tree_new() -> *mut DataTree {
    Box::into_raw(Box::new(DataTree { root: node_new(OBJECT, std::ptr::null(), std::ptr::null()) }))
}

/// # Safety
/// `tree` is NULL or from data_tree_new().
#[no_mangle]
pub unsafe extern "C" fn data_tree_free(tree: *mut DataTree) {
    if !tree.is_null() {
        drop(Box::from_raw(tree));
    }
}

/// # Safety
/// `tree` is from data_tree_new().
#[no_mangle]
pub unsafe extern "C" fn data_tree_root(tree: *mut DataTree) -> *mut DataTreeNode {
    &mut *(*tree).root
}

/// # Safety
/// `parent` is NULL or a node of a tree; `key` and `path` NULL or C strings.
#[no_mangle]
pub unsafe extern "C" fn data_tree_add(parent: *mut DataTreeNode, kind: c_int, key: *const c_char, path: *const c_char) -> *mut DataTreeNode {
    let Some(children) = parent.as_mut().and_then(|p| p.children.as_mut()) else {
        glib::return_if_fail_warning(c"data_tree_add", c"parent != NULL && parent->children != NULL");
        return null_mut();
    };
    let mut node = node_new(kind, key, path);
    let p: *mut DataTreeNode = &mut *node;
    children.push(node);
    p
}

/// The value shown for a scalar: line breaks as ↵, tabs as spaces, '\r'
/// dropped, VALUE_MAX_CHARS characters at most
pub fn shown_value(text: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len().min(64));
    let mut chars = 0;
    let mut p = 0;
    while p < text.len() {
        if chars >= VALUE_MAX_CHARS {
            out.extend_from_slice("…".as_bytes());
            break;
        }
        chars += 1;
        // g_utf8_next_char(): the length its first byte announces
        let step = match text[p] {
            0xC0..=0xDF => 2,
            0xE0..=0xEF => 3,
            0xF0..=0xF7 => 4,
            0xF8..=0xFB => 5,
            0xFC..=0xFD => 6,
            _ => 1,
        };
        match text[p] {
            b'\n' => out.extend_from_slice("↵".as_bytes()),
            b'\r' => {}
            b'\t' => out.push(b' '),
            _ => out.extend_from_slice(&text[p..(p + step).min(text.len())]),
        }
        p += step;
    }
    // The C string ends at a NUL the text may hold
    glib::until_nul(&out).to_vec()
}

/// # Safety
/// `node` is a node; `text` is a C string (len < 0) or holds len bytes.
#[no_mangle]
pub unsafe extern "C" fn data_tree_set_value(node: *mut DataTreeNode, text: *const c_char, len: isize, style: c_int) {
    let bytes = if len < 0 { cstr(text).unwrap_or_default() } else if len == 0 { &[] } else { std::slice::from_raw_parts(text.cast(), len as usize) };
    (*node).value = Some(shown_value(bytes));
    (*node).style = style;
}

/// # Safety
/// `node` is a node; `summary` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn data_tree_set_summary(node: *mut DataTreeNode, summary: *const c_char) {
    (*node).value = cstr(summary).map(<[u8]>::to_vec);
}

/// # Safety
/// `node` is a node.
#[no_mangle]
pub unsafe extern "C" fn data_tree_set_cut(node: *mut DataTreeNode) {
    (*node).cut = true;
}

/// # Safety
/// `node` is a node.
#[no_mangle]
pub unsafe extern "C" fn data_tree_n_children(node: *const DataTreeNode) -> c_uint {
    (*node).n_children()
}

fn count_depths(node: &DataTreeNode, depth: usize, per_depth: &mut Vec<u64>) {
    for child in node.kids() {
        if per_depth.len() <= depth {
            per_depth.resize(depth + 1, 0);
        }
        per_depth[depth] += 1;
        count_depths(child, depth + 1, per_depth);
    }
}

/// # Safety
/// `tree` is from data_tree_new(); `fold` is NULL or a PreviewFold.
#[no_mangle]
pub unsafe extern "C" fn data_tree_level(tree: *const DataTree, fold: *const PreviewFold) -> c_int {
    if let Some(f) = fold.as_ref().filter(|f| f.level != FOLD_AUTO) {
        return f.level;
    }
    // per_depth[d]: rows at depth d + 1, shown when the level is above d
    let mut per_depth = Vec::new();
    count_depths(&(*tree).root, 0, &mut per_depth);
    if per_depth.iter().sum::<u64>() < MAX_LINES as u64 {
        return FOLD_OPEN;
    }
    let mut level = 1;
    let mut rows = 0u64;
    for (d, n) in per_depth.iter().enumerate() {
        rows += n;
        if rows >= MAX_LINES as u64 {
            break;
        }
        level = d as c_int + 1;
    }
    level
}

struct Printer {
    doc: *mut PreviewDoc,
    fold: *const PreviewFold,
    level: c_int,
    /// width of the indent, twisty and key column
    key_column: u32,
    lines: u32,
    stopped: bool,
}

fn path_ptr(node: &DataTreeNode) -> *const c_char {
    node.path.as_ref().map_or(std::ptr::null(), |p| p.as_ptr())
}

impl Printer {
    fn is_folded(&self, node: &DataTreeNode, depth: c_int) -> bool {
        // SAFETY: the fold is NULL or a PreviewFold; the path a C string
        node.n_children() > 0 && unsafe { preview_fold_is_folded(self.fold, path_ptr(node), depth, self.level) != 0 }
    }

    /// Widest indent and key of the rows shown (capped)
    fn measure(&self, node: &DataTreeNode, depth: c_int, width: &mut u32, rows: &mut u32) {
        for child in node.kids() {
            if *rows >= MAX_LINES {
                break;
            }
            *rows += 1;
            *width = (*width).max(row_width(child, depth + 1).min(KEY_COLUMN_MAX));
            if !self.is_folded(child, depth + 1) {
                self.measure(child, depth + 1, width, rows);
            }
        }
    }
}

/// Indent and twisty: two columns per level, the twisty in the last two
fn row_width(node: &DataTreeNode, depth: c_int) -> u32 {
    // SAFETY: a C string
    (2 * depth as u32).wrapping_add(node.key.as_ref().map_or(0, |k| unsafe { preview_text_width(k.as_ptr()) }))
}

unsafe fn append_styled(doc: *mut PreviewDoc, text: &[u8], style: c_int) {
    let start = pd::preview_doc_offset(doc);
    pd::append(doc, text);
    pd::preview_doc_add_span(doc, start, pd::preview_doc_offset(doc), style);
}

/// "3 keys", "2 items", "{}" / "[]" when empty, or the summary set
unsafe fn append_count(doc: *mut PreviewDoc, node: &DataTreeNode) {
    let n = node.n_children();
    let count = match &node.value {
        Some(v) => v.clone(),
        None if n == 0 => if node.kind == OBJECT { b"{}".to_vec() } else { b"[]".to_vec() },
        None if node.kind == OBJECT => glib::printf_u(&ntr("%u key", "%u keys", n as u64), &[n]),
        None => glib::printf_u(&ntr("%u item", "%u items", n as u64), &[n]),
    };
    append_styled(doc, &count, STYLE_COMMENT);
    if node.cut && !count.is_empty() {
        pd::append(doc, b" ");
    }
    if node.cut {
        append_styled(doc, "…".as_bytes(), STYLE_COMMENT);
    }
}

unsafe fn print_row(pr: &mut Printer, node: &DataTreeNode, depth: c_int) {
    let doc = pr.doc;
    let line_start = pd::preview_doc_offset(doc);
    if let Some(path) = &node.path {
        preview_doc_add_path(doc, line_start, path.as_ptr());
    }
    let container = node.kind != VALUE;
    let folded = pr.is_folded(node, depth);
    if let Some(key) = &node.key {
        for _ in 1..depth {
            pd::append(doc, b"  ");
        }
        if container && node.n_children() > 0 {
            append_styled(doc, if folded { FOLD_MARK_CLOSED } else { FOLD_MARK_OPEN }.as_bytes(), STYLE_DIM);
            pd::append(doc, b" ");
        } else {
            pd::append(doc, b"  ");
        }
        let key_start = pd::preview_doc_offset(doc);
        append_styled(doc, key.as_bytes(), STYLE_KEY);
        if depth == 1 {
            pd::preview_doc_add_span(doc, key_start, pd::preview_doc_offset(doc), STYLE_OUTLINE1);
        }
        let width = row_width(node, depth);
        for _ in width..pr.key_column.wrapping_add(2) {
            pd::append(doc, b" ");
        }
        if width >= pr.key_column.wrapping_add(2) {
            pd::append(doc, b"  ");
        }
    }
    if container {
        append_count(doc, node);
    } else if let Some(v) = &node.value {
        append_styled(doc, v, node.style);
    }
    let mut fold_end = pd::preview_doc_offset(doc);
    pd::append(doc, b"\n");
    pr.lines += 1;
    if pr.lines >= MAX_LINES {
        pr.stopped = true;
    }
    if !container || node.n_children() == 0 {
        return;
    }
    if !folded {
        for child in node.kids() {
            if pr.stopped {
                break;
            }
            print_row(pr, child, depth + 1);
        }
        fold_end = pd::preview_doc_offset(doc) - 1; // the end of the last row, before its line break
    }
    preview_doc_add_fold(doc, line_start, fold_end, path_ptr(node), folded as Gboolean);
}

/// # Safety
/// `tree` is from data_tree_new(); `doc` a PreviewDoc; `fold` NULL or a
/// PreviewFold.
#[no_mangle]
pub unsafe extern "C" fn data_tree_print(tree: *const DataTree, doc: *mut PreviewDoc, fold: *const PreviewFold, level: c_int) -> Gboolean {
    let root = &(*tree).root;
    let mut pr = Printer { doc, fold, level, key_column: 0, lines: 0, stopped: false };
    let (mut width, mut rows) = (0, 0);
    pr.measure(root, 0, &mut width, &mut rows);
    pr.key_column = width;
    for child in root.kids() {
        if pr.stopped {
            break;
        }
        print_row(&mut pr, child, 1);
    }
    if root.cut && !pr.stopped {
        append_styled(doc, "…\n".as_bytes(), STYLE_COMMENT);
    }
    if pr.stopped {
        let note = CString::new(glib::printf_u(&tr("… (stopped after %u lines)"), &[MAX_LINES])).unwrap_or_default();
        preview_doc_note(doc, note.as_ptr());
    }
    pr.stopped as Gboolean
}
